//! Measuring the fan headers: which tachometer belongs to an output, how fast the fan turns at
//! each duty, and the lowest duty it keeps turning at. One header at a time; the others stay as
//! they are. This is only the sequence; [`super::MoboDriver`] does the writing.

use super::MIN_PERCENT;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

/// Duties tried, highest first. Never below [`MIN_PERCENT`].
const STEPS: [u8; 8] = [100, 80, 60, 50, 40, 30, 25, MIN_PERCENT];
/// Time to reach full speed from whatever the BIOS was doing.
const FULL_HOLD: Duration = Duration::from_secs(6);
const STEP_HOLD: Duration = Duration::from_secs(4);
/// Full speed after a stall, before the header is given back.
const RECOVER_HOLD: Duration = Duration::from_secs(3);
/// A tachometer belongs to the output when it slows down at least this much (percent).
const MIN_DROP: u32 = 15;

/// What we learned about one header.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HeaderResult {
    /// Tachometer input (0-based) of the fan; `None` if nothing turns.
    pub tach: Option<usize>,
    /// The fan follows the duty.
    pub responds: bool,
    pub min_percent: u8,
    /// (percent, RPM), highest first.
    pub points: Vec<(u8, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CalibrationFile {
    pub chip: String,
    pub headers: BTreeMap<usize, HeaderResult>,
}

impl CalibrationFile {
    /// Results for `chip`; empty when there are none.
    pub fn load(path: &Path, chip: &str) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|file| file.chip == chip)
            .unwrap_or_else(|| Self {
                chip: chip.to_owned(),
                headers: BTreeMap::new(),
            })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Hold,
    /// Run this header at this percentage.
    Set(usize, u8),
    /// The header is measured and can be given back.
    Measured(usize, HeaderResult),
    Finished,
}

struct Run {
    channel: usize,
    step: usize,
    since: Instant,
    /// Readings at each finished step.
    readings: Vec<Vec<Option<u32>>>,
    stalled: bool,
}

pub(crate) struct Calibration {
    queue: VecDeque<usize>,
    total: usize,
    run: Option<Run>,
}

fn rpm(readings: &[Option<u32>], i: usize) -> u32 {
    readings.get(i).copied().flatten().unwrap_or(0)
}

impl Calibration {
    pub fn new(channels: impl IntoIterator<Item = usize>) -> Self {
        let queue: VecDeque<usize> = channels.into_iter().collect();
        Self {
            total: queue.len(),
            queue,
            run: None,
        }
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn done(&self) -> usize {
        self.total - self.queue.len() - usize::from(self.run.is_some())
    }

    pub fn current(&self) -> Option<usize> {
        self.run.as_ref().map(|r| r.channel)
    }

    /// Advance by one reading of all tachometers. Call about once a second.
    pub fn step(&mut self, rpms: &[Option<u32>], now: Instant) -> Action {
        let Some(run) = &mut self.run else {
            let Some(channel) = self.queue.pop_front() else {
                return Action::Finished;
            };
            self.run = Some(Run {
                channel,
                step: 0,
                since: now,
                readings: Vec::new(),
                stalled: false,
            });
            return Action::Set(channel, STEPS[0]);
        };
        let channel = run.channel;
        let held = now.saturating_duration_since(run.since);

        if run.stalled {
            return if held >= RECOVER_HOLD {
                self.measured()
            } else {
                Action::Hold
            };
        }
        if run.step > 0 && run.has_stopped(rpms) {
            run.stalled = true;
            run.since = now;
            run.readings.push(rpms.to_vec());
            return Action::Set(channel, 100);
        }
        let hold = if run.step == 0 { FULL_HOLD } else { STEP_HOLD };
        if held < hold {
            return Action::Hold;
        }
        run.readings.push(rpms.to_vec());
        let nothing_turns = rpms.iter().all(|r| r.unwrap_or(0) == 0);
        if nothing_turns || run.step + 1 == STEPS.len() {
            return self.measured();
        }
        run.step += 1;
        run.since = now;
        Action::Set(channel, STEPS[run.step])
    }

    fn measured(&mut self) -> Action {
        self.run.take().map_or(Action::Hold, |run| {
            Action::Measured(run.channel, run.result())
        })
    }
}

impl Run {
    /// The header's own tachometer, or without one the tachometer that followed us so far, went
    /// to zero.
    fn has_stopped(&self, rpms: &[Option<u32>]) -> bool {
        let full = &self.readings[0];
        if rpm(full, self.channel) > 0 {
            return rpms.get(self.channel) == Some(&Some(0));
        }
        (0..full.len()).any(|i| rpm(full, i) > 0 && rpms.get(i) == Some(&Some(0)))
    }

    /// How much tachometer `i` slowed down from full speed, in percent.
    fn drop_of(&self, i: usize) -> u32 {
        let (Some(first), Some(last)) = (self.readings.first(), self.readings.last()) else {
            return 0;
        };
        let full = rpm(first, i);
        if full == 0 {
            return 0;
        }
        full.saturating_sub(rpm(last, i)) * 100 / full
    }

    fn result(&self) -> HeaderResult {
        let inputs = self.readings.first().map_or(0, Vec::len);
        let follows = |i: &usize| self.drop_of(*i) >= MIN_DROP;
        let follower = Some(self.channel)
            .filter(follows)
            .or_else(|| (0..inputs).filter(follows).max_by_key(|&i| self.drop_of(i)));
        let Some(tach) = follower else {
            let turns = self
                .readings
                .first()
                .is_some_and(|full| rpm(full, self.channel) > 0);
            return HeaderResult {
                tach: turns.then_some(self.channel),
                min_percent: MIN_PERCENT,
                ..HeaderResult::default()
            };
        };
        let points: Vec<(u8, u32)> = STEPS
            .iter()
            .zip(&self.readings)
            .map(|(&percent, readings)| (percent, rpm(readings, tach)))
            .collect();
        HeaderResult {
            tach: Some(tach),
            responds: true,
            min_percent: points
                .iter()
                .filter(|(_, rpm)| *rpm > 0)
                .map(|(percent, _)| *percent)
                .min()
                .unwrap_or(100),
            points,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run a calibration against fans that turn at `speed(header, percent)` on their tachometer.
    fn simulate(
        channels: &[usize],
        speed: impl Fn(&[u8]) -> Vec<Option<u32>>,
    ) -> Vec<(usize, HeaderResult)> {
        let mut cal = Calibration::new(channels.iter().copied());
        let mut duty = vec![50u8; 3];
        let mut now = Instant::now();
        let mut out = Vec::new();
        for _ in 0..500 {
            match cal.step(&speed(&duty), now) {
                Action::Hold => {}
                Action::Set(ch, percent) => {
                    assert!(percent >= MIN_PERCENT);
                    duty[ch] = percent;
                }
                Action::Measured(ch, result) => {
                    duty[ch] = 50;
                    out.push((ch, result));
                }
                Action::Finished => return out,
            }
            assert!(duty.iter().filter(|&&d| d != 50).count() <= 1);
            now += Duration::from_secs(1);
        }
        panic!("never finished");
    }

    fn turning(duty: u8) -> u32 {
        u32::from(duty) * 20
    }

    #[test]
    fn measures_a_fan_down_to_the_lowest_duty() {
        let got = simulate(&[0], |d| vec![Some(turning(d[0])), Some(900), None]);
        let result = &got[0].1;
        assert_eq!((result.tach, result.responds), (Some(0), true));
        assert_eq!(result.min_percent, MIN_PERCENT);
        assert_eq!(result.points.len(), STEPS.len());
        assert_eq!(result.points[0], (100, 2000));
    }

    #[test]
    fn a_stall_sets_the_minimum() {
        let got = simulate(&[0], |d| {
            vec![Some(if d[0] < 40 { 0 } else { turning(d[0]) })]
        });
        assert_eq!(got[0].1.min_percent, 40);
    }

    #[test]
    fn finds_the_tachometer_of_another_input() {
        let got = simulate(&[1], |d| vec![Some(900), None, Some(turning(d[1]))]);
        assert_eq!(got[0].1.tach, Some(2));
    }

    #[test]
    fn a_fan_that_ignores_us_and_an_empty_header() {
        let got = simulate(&[0, 1], |_| vec![Some(900), Some(0), None]);
        let fixed = &got[0].1;
        assert_eq!((fixed.tach, fixed.responds), (Some(0), false));
        let empty = &got[1].1;
        assert_eq!((empty.tach, empty.responds), (None, false));
    }
}

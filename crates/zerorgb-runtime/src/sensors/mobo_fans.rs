//! `mobo:fanN.rpm` and `mobo:fanN.duty` from the motherboard's Super-IO. Read-only; controlling
//! the fans is up to the [`crate::mobo`] device. Needs PawnIO and Administrator rights on Windows
//! and the kernel's hwmon driver on Linux. Without a backend, or on a board with an unsupported
//! chip, this source stays silent and retries now and then.

use std::time::{Duration, Instant};
use zerorgb_core::sensor::{SensorReading, SensorSnapshot, SensorSource, SensorUnit, SourceStatus};
use zerorgb_transport::{open_fan_controller, FanController, SENSOR_DRIVER};

/// How long to wait before trying to open the reader again after a failure.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// Consecutive failed reads before the reader is dropped and reopened.
const MAX_READ_FAILURES: u32 = 5;

#[derive(Default)]
pub struct MoboFanSource {
    reader: Option<Box<dyn FanController>>,
    next_open: Option<Instant>,
    failures: u32,
    /// Inputs that have reported a non-zero speed since the reader opened. Only these are
    /// published, so unconnected headers do not show up; a seen fan that later stops reads 0.
    seen: Vec<bool>,
    /// Last reason that was logged, so a permanent failure is reported once.
    last_error: Option<String>,
    status: SourceStatus,
}

impl MoboFanSource {
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_open(&mut self, now: Instant) {
        if self.reader.is_some() || self.next_open.is_some_and(|t| now < t) {
            return;
        }
        match open_fan_controller() {
            Ok(r) => {
                tracing::info!("motherboard fans via {SENSOR_DRIVER} ({})", r.chip_name());
                self.reader = Some(r);
                self.failures = 0;
                self.seen.clear();
                self.last_error = None;
                self.status = SourceStatus::Ok;
            }
            Err(e) => {
                self.status = super::status_from_open_error(&e);
                let msg = e.to_string();
                if self.last_error.as_deref() != Some(msg.as_str()) {
                    tracing::info!("motherboard fans unavailable: {msg}");
                    self.last_error = Some(msg);
                }
                self.next_open = Some(now + RETRY_AFTER);
            }
        }
    }
}

/// Key for fan input `index` (0-based); shown as fan 1, 2, ...
fn key(index: usize, field: &str) -> String {
    format!("mobo:fan{}.{field}", index + 1)
}

impl SensorSource for MoboFanSource {
    fn id(&self) -> &'static str {
        "mobo"
    }

    fn label(&self, key: &str) -> String {
        match key.strip_prefix("mobo:fan").and_then(|k| k.split_once('.')) {
            Some((n, "rpm")) => format!("Motherboard fan {n}"),
            Some((n, "duty")) => format!("Motherboard fan {n} duty"),
            _ => key.to_owned(),
        }
    }

    fn status(&self) -> Option<SourceStatus> {
        Some(self.status.clone())
    }

    fn poll(&mut self, out: &mut SensorSnapshot) {
        let now = Instant::now();
        self.ensure_open(now);
        let Some(reader) = &self.reader else { return };
        match reader.read_rpms() {
            Ok(rpms) => {
                self.failures = 0;
                self.seen.resize(rpms.len(), false);
                let duties = reader.read_duties().unwrap_or_default();
                for (i, rpm) in rpms.into_iter().enumerate() {
                    let Some(rpm) = rpm else { continue };
                    self.seen[i] |= rpm > 0;
                    if self.seen[i] {
                        out.readings.insert(
                            key(i, "rpm"),
                            SensorReading {
                                value: rpm as f32,
                                unit: SensorUnit::Rpm,
                                at: now,
                            },
                        );
                        if let Some(duty) = duties.get(i).copied().flatten() {
                            out.readings.insert(
                                key(i, "duty"),
                                SensorReading {
                                    value: f32::from(duty) / 2.55,
                                    unit: SensorUnit::Percent,
                                    at: now,
                                },
                            );
                        }
                    }
                }
            }
            Err(e) => {
                self.failures += 1;
                tracing::debug!("motherboard fan read failed: {e}");
                if self.failures >= MAX_READ_FAILURES {
                    self.status = SourceStatus::Error(e.to_string());
                    self.reader = None;
                    self.next_open = Some(now + RETRY_AFTER);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_fans_from_one() {
        let s = MoboFanSource::new();
        assert_eq!(key(0, "rpm"), "mobo:fan1.rpm");
        assert_eq!(s.label("mobo:fan3.rpm"), "Motherboard fan 3");
        assert_eq!(s.label("mobo:fan3.duty"), "Motherboard fan 3 duty");
        assert_eq!(s.label("mobo:other"), "mobo:other");
    }
}

//! `mobo:fanN.rpm` from the motherboard's Nuvoton Super-IO through PawnIO. Read-only: the
//! BIOS keeps controlling these fans. Needs PawnIO installed and Administrator rights; on Linux
//! the speeds come from the hwmon drivers of the kernel. Without a backend, or on a board with an
//! unsupported chip, this source stays silent and retries now and then.

use std::time::{Duration, Instant};
use zerorgb_core::sensor::{SensorReading, SensorSnapshot, SensorSource, SensorUnit, SourceStatus};
use zerorgb_transport::{MoboFansReader, SENSOR_DRIVER};

/// How long to wait before trying to open the reader again after a failure.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// Consecutive failed reads before the reader is dropped and reopened.
const MAX_READ_FAILURES: u32 = 5;

#[derive(Default)]
pub struct MoboFanSource {
    reader: Option<MoboFansReader>,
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
        match MoboFansReader::open() {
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
fn key(index: usize) -> String {
    format!("mobo:fan{}.rpm", index + 1)
}

impl SensorSource for MoboFanSource {
    fn id(&self) -> &'static str {
        "mobo"
    }

    fn label(&self, key: &str) -> String {
        key.strip_prefix("mobo:fan")
            .and_then(|k| k.strip_suffix(".rpm"))
            .map_or_else(|| key.to_owned(), |n| format!("Motherboard fan {n}"))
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
                for (i, rpm) in rpms.into_iter().enumerate() {
                    let Some(rpm) = rpm else { continue };
                    self.seen[i] |= rpm > 0;
                    if self.seen[i] {
                        out.readings.insert(
                            key(i),
                            SensorReading {
                                value: rpm as f32,
                                unit: SensorUnit::Rpm,
                                at: now,
                            },
                        );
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
        assert_eq!(key(0), "mobo:fan1.rpm");
        assert_eq!(s.label("mobo:fan3.rpm"), "Motherboard fan 3");
        assert_eq!(s.label("mobo:other"), "mobo:other");
    }
}

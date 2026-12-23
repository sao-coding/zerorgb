//! `system:cpu.temp` from the CPU package thermal register through PawnIO (the same signed
//! driver OpenRGB and LibreHardwareMonitor use). Needs PawnIO installed and Administrator
//! rights. On Linux it comes from the hwmon drivers of the kernel. Without a backend this source
//! stays silent and retries now and then.

use std::time::{Duration, Instant};
use zerorgb_core::sensor::{
    keys, SensorReading, SensorSnapshot, SensorSource, SensorUnit, SourceStatus,
};
use zerorgb_transport::{CpuTempReader, SENSOR_DRIVER};

/// How long to wait before trying to open the reader again after a failure.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// Consecutive failed reads before the reader is dropped and reopened.
const MAX_READ_FAILURES: u32 = 5;

#[derive(Default)]
pub struct CpuTempSource {
    reader: Option<CpuTempReader>,
    next_open: Option<Instant>,
    failures: u32,
    /// Last reason that was logged, so a permanent failure is reported once.
    last_error: Option<String>,
    status: SourceStatus,
}

impl CpuTempSource {
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_open(&mut self, now: Instant) {
        if self.reader.is_some() || self.next_open.is_some_and(|t| now < t) {
            return;
        }
        match CpuTempReader::open() {
            Ok(r) => {
                tracing::info!("CPU temperature via {SENSOR_DRIVER} ({})", r.name());
                self.reader = Some(r);
                self.failures = 0;
                self.last_error = None;
                self.status = SourceStatus::Ok;
            }
            Err(e) => {
                self.status = super::status_from_open_error(&e);
                let msg = e.to_string();
                if self.last_error.as_deref() != Some(msg.as_str()) {
                    tracing::info!("CPU temperature unavailable: {msg}");
                    self.last_error = Some(msg);
                }
                self.next_open = Some(now + RETRY_AFTER);
            }
        }
    }
}

impl SensorSource for CpuTempSource {
    fn id(&self) -> &'static str {
        "cpu"
    }

    fn label(&self, key: &str) -> String {
        match key {
            keys::CPU_TEMP => "CPU temperature",
            _ => key,
        }
        .to_owned()
    }

    fn status(&self) -> Option<SourceStatus> {
        Some(self.status.clone())
    }

    fn poll(&mut self, out: &mut SensorSnapshot) {
        let now = Instant::now();
        self.ensure_open(now);
        let Some(reader) = &self.reader else { return };
        match reader.read_celsius() {
            Ok(value) => {
                self.failures = 0;
                out.readings.insert(
                    keys::CPU_TEMP.to_owned(),
                    SensorReading {
                        value,
                        unit: SensorUnit::Celsius,
                        at: now,
                    },
                );
            }
            Err(e) => {
                self.failures += 1;
                tracing::debug!("CPU temperature read failed: {e}");
                if self.failures >= MAX_READ_FAILURES {
                    self.status = SourceStatus::Error(e.to_string());
                    self.reader = None;
                    self.next_open = Some(now + RETRY_AFTER);
                }
            }
        }
    }
}

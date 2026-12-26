//! System sensor layer: one background thread (`zerorgb-sensors`, 1 Hz by default) polls every
//! [`SensorSource`] and publishes the merged result as an immutable `Arc<SensorSnapshot>`.
//! Readers (fan workers, API, future display widgets) clone the `Arc` and never contend with
//! the poller beyond a pointer swap.
//!
//! All providers are in-process (Win32 / procfs / hwmon / NVML / PawnIO); nothing spawns a process.

mod cpu_temp;
mod mobo_fans;
mod nvapi;
mod nvml;
mod system;

pub use cpu_temp::CpuTempSource;
pub use mobo_fans::MoboFanSource;
pub use nvapi::NvapiSource;
pub use nvml::NvmlSource;
pub use system::SystemSource;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::{Mutex, RwLock};
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zerorgb_core::sensor::{
    SensorInfo, SensorKey, SensorSnapshot, SensorSource, SensorSourceStatus, SourceStatus,
};
use zerorgb_core::Error;

pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DemandAction {
    /// No active consumer and never loaded (or already unloaded).
    Idle,
    /// At least one active consumer right now.
    Active,
    /// No active consumer, still within the idle grace window.
    Grace,
    /// Grace window elapsed without any consumer: unload now.
    Unload,
}

/// Tracks whether an expensive optional backend should be loaded, kept warm during a short
/// grace window, or unloaded once no consumer has needed it for `idle_timeout`.
#[derive(Debug, Clone)]
pub(crate) struct DemandGate {
    idle_timeout: Duration,
    last_wanted: Option<Instant>,
}

impl DemandGate {
    pub(crate) fn new(idle_timeout: Duration) -> Self {
        Self {
            idle_timeout,
            last_wanted: None,
        }
    }

    pub(crate) fn update(&mut self, wanted: bool, now: Instant) -> DemandAction {
        if wanted {
            self.last_wanted = Some(now);
            return DemandAction::Active;
        }
        let Some(t) = self.last_wanted else {
            return DemandAction::Idle;
        };
        if now.saturating_duration_since(t) >= self.idle_timeout {
            self.last_wanted = None;
            DemandAction::Unload
        } else {
            DemandAction::Grace
        }
    }
}

/// The providers enabled by default: system load, NVIDIA GPUs (NvAPI with NVML fallback on
/// Windows; NVML on Linux), CPU temperature and motherboard fan speeds.
/// Each one stays silent when its backend is not present.
pub fn default_sources() -> Vec<Box<dyn SensorSource>> {
    vec![
        Box::new(SystemSource::new()),
        #[cfg(windows)]
        Box::new(NvapiSource::new()),
        #[cfg(not(windows))]
        Box::new(NvmlSource::new()),
        Box::new(CpuTempSource::new()),
        Box::new(MoboFanSource::new()),
    ]
}

/// Map a failure to open a PawnIO reader to a status the UI can explain.
pub(crate) fn status_from_open_error(e: &Error) -> SourceStatus {
    match e {
        Error::PermissionDenied(_) => SourceStatus::NotElevated,
        Error::NotFound(m) if m.contains("PawnIOLib.dll not found") => SourceStatus::PawnIoMissing,
        Error::NotFound(_) | Error::Unsupported(_) => SourceStatus::Unsupported,
        other => SourceStatus::Error(other.to_string()),
    }
}

struct Published {
    snapshot: Arc<SensorSnapshot>,
    list: Vec<SensorInfo>,
    statuses: Vec<SensorSourceStatus>,
}

struct Shared {
    published: RwLock<Arc<Published>>,
    wanted: RwLock<(u64, Arc<HashSet<SensorKey>>)>,
    paused: AtomicBool,
}

pub struct SensorHub {
    shared: Arc<Shared>,
    stop_tx: Sender<()>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SensorHub {
    /// Start polling `sources` every `interval`. With no sources no thread is started and
    /// the snapshot stays empty.
    pub fn start(sources: Vec<Box<dyn SensorSource>>, interval: Duration) -> Self {
        let shared = Arc::new(Shared {
            published: RwLock::new(Arc::new(Published {
                snapshot: Arc::new(SensorSnapshot::default()),
                list: vec![],
                statuses: vec![],
            })),
            wanted: RwLock::new((0, Arc::new(HashSet::new()))),
            paused: AtomicBool::new(false),
        });
        let (stop_tx, stop_rx) = crossbeam_channel::bounded(1);
        let thread = if sources.is_empty() {
            None
        } else {
            let sh = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("zerorgb-sensors".into())
                .spawn(move || run(sh, sources, interval, stop_rx))
                .map_err(|e| tracing::error!("cannot spawn sensor thread: {e}"))
                .ok()
        };
        Self {
            shared,
            stop_tx,
            thread: Mutex::new(thread),
        }
    }

    /// Latest merged readings (cheap `Arc` clone).
    pub fn snapshot(&self) -> Arc<SensorSnapshot> {
        Arc::clone(&self.shared.published.read().snapshot)
    }

    /// Latest readings as a sorted list with labels and sources.
    pub fn list(&self) -> Vec<SensorInfo> {
        self.shared.published.read().list.clone()
    }

    /// Status of the sources that can be unavailable (CPU temperature, motherboard fans...).
    pub fn statuses(&self) -> Vec<SensorSourceStatus> {
        self.shared.published.read().statuses.clone()
    }

    /// Update the set of sensor keys currently referenced by active displays and bindings.
    pub fn set_wanted_keys(&self, wanted: HashSet<SensorKey>) {
        let mut guard = self.shared.wanted.write();
        if *guard.1 != wanted {
            guard.0 = guard.0.wrapping_add(1);
            guard.1 = Arc::new(wanted);
        }
    }

    /// Snapshot of the currently wanted sensor keys (for diagnostics/tests).
    #[cfg(test)]
    pub(crate) fn wanted_keys(&self) -> HashSet<SensorKey> {
        (*self.shared.wanted.read().1).clone()
    }

    /// Stop polling (the last snapshot is kept and goes stale).
    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::Relaxed);
    }

    pub fn resume(&self) {
        self.shared.paused.store(false, Ordering::Relaxed);
    }

    /// Stop and join the thread. Idempotent.
    pub fn shutdown(&self) {
        let _ = self.stop_tx.try_send(());
        if let Some(h) = self.thread.lock().take() {
            if h.join().is_err() {
                tracing::error!("sensor thread panicked");
            }
        }
    }
}

impl Drop for SensorHub {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(
    shared: Arc<Shared>,
    mut sources: Vec<Box<dyn SensorSource>>,
    interval: Duration,
    stop: Receiver<()>,
) {
    let mut last_wanted_gen: Option<u64> = None;
    loop {
        if !shared.paused.load(Ordering::Relaxed) {
            let (wanted_gen, wanted) = {
                let g = shared.wanted.read();
                (g.0, Arc::clone(&g.1))
            };
            let wanted_changed = last_wanted_gen != Some(wanted_gen);
            if wanted_changed {
                last_wanted_gen = Some(wanted_gen);
            }
            let mut snapshot = SensorSnapshot::default();
            let mut list = Vec::new();
            let mut statuses = Vec::new();
            for src in &mut sources {
                let mut part = SensorSnapshot::default();
                if catch_unwind(AssertUnwindSafe(|| {
                    if wanted_changed {
                        src.set_wanted_keys(&wanted);
                    }
                    src.poll(&mut part);
                }))
                .is_err()
                {
                    tracing::error!("sensor source {} panicked", src.id());
                    continue;
                }
                if let Some(status) = src.status() {
                    statuses.push(SensorSourceStatus {
                        source: src.id().to_owned(),
                        status,
                    });
                }
                for (key, r) in part.readings {
                    list.push(SensorInfo {
                        label: src.label(&key),
                        source: src.id().to_owned(),
                        unit: r.unit,
                        value: r.value,
                        key: key.clone(),
                    });
                    snapshot.readings.insert(key, r);
                }
            }
            list.sort_by(|a, b| a.key.cmp(&b.key));
            *shared.published.write() = Arc::new(Published {
                snapshot: Arc::new(snapshot),
                list,
                statuses,
            });
        }
        match stop.recv_timeout(interval) {
            Err(RecvTimeoutError::Timeout) => {}
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use zerorgb_core::sensor::{SensorReading, SensorUnit};

    struct One(f32);
    impl SensorSource for One {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn poll(&mut self, out: &mut SensorSnapshot) {
            out.readings.insert(
                "fake:x".into(),
                SensorReading {
                    value: self.0,
                    unit: SensorUnit::Celsius,
                    at: Instant::now(),
                },
            );
        }
    }

    #[test]
    fn publishes_and_shuts_down() {
        let hub = SensorHub::start(vec![Box::new(One(42.0))], Duration::from_millis(20));
        let end = Instant::now() + Duration::from_secs(3);
        while hub.list().is_empty() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hub.snapshot().readings["fake:x"].value, 42.0);
        let l = hub.list();
        assert_eq!(
            (l[0].key.as_str(), l[0].source.as_str()),
            ("fake:x", "fake")
        );
        hub.shutdown();
        hub.shutdown();
    }

    #[test]
    fn classifies_open_errors() {
        use zerorgb_core::Error as E;
        let c = |e| status_from_open_error(&e);
        assert_eq!(
            c(E::PermissionDenied("x".into())),
            SourceStatus::NotElevated
        );
        assert_eq!(
            c(E::NotFound(
                "PawnIOLib.dll not found (is PawnIO installed?)".into()
            )),
            SourceStatus::PawnIoMissing
        );
        assert_eq!(
            c(E::NotFound("no supported Nuvoton Super-IO".into())),
            SourceStatus::Unsupported
        );
        assert!(matches!(c(E::Timeout), SourceStatus::Error(_)));
    }

    #[test]
    fn empty_hub_has_no_thread() {
        let hub = SensorHub::start(vec![], Duration::from_millis(20));
        assert!(hub.snapshot().readings.is_empty());
        hub.shutdown();
    }
}

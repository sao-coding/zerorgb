//! Signals: live inputs (audio spectrum, screen color, later foreground app, ...) that effects
//! can read while rendering.
//!
//! * [`Signals`] is the plain-data snapshot handed to effects through `RenderContext`.
//! * [`SignalSource`] starts and stops the thread / OS resources that produce one signal.
//! * [`SignalHub`] owns the sources. A source runs only while at least one [`Subscription`]
//!   to its [`SignalKind`] is alive; dropping the last one stops it and resets the signal to
//!   its zero value. Nothing here spawns threads itself.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};

pub mod audio;
pub mod screen;

pub use audio::{AudioSpectrum, Smoother, BANDS, BINS, MAX_SMOOTHNESS};
pub use screen::{region_preset_rect, ColorSmoother, ScreenGrid, GRID_CELLS, GRID_COLS, GRID_ROWS};

/// Identifies one kind of signal. Add a variant per new signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignalKind {
    AudioSpectrum,
    /// Average colors of the primary display on a coarse grid.
    ScreenGrid,
}

/// Snapshot of every signal. A signal nobody subscribes to stays at its zero value.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Signals {
    pub audio: AudioSpectrum,
    pub screen: ScreenGrid,
}

/// Choices for the capture sources, set by the active effect (last writer wins). `None` = default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceSettings {
    /// Audio output device id to capture (loopback); default output when `None`.
    pub audio_device: Option<String>,
    /// Monitor id (DXGI device name, X11 output name on Linux) to capture; primary when `None`.
    pub display: Option<String>,
    /// `[x, y, w, h]` in pixels of that monitor; whole monitor when `None`.
    pub region: Option<[u32; 4]>,
    /// Named region (see [`region_preset_rect`]); resolved against the captured monitor's actual
    /// size and taking precedence over `region`.
    pub region_preset: Option<String>,
}

/// Write side of the hub, handed to a running source.
#[derive(Clone)]
pub struct SignalWriter {
    shared: Arc<RwLock<Signals>>,
    settings: Arc<RwLock<SourceSettings>>,
}

impl SignalWriter {
    pub fn set_audio(&self, v: AudioSpectrum) {
        self.shared.write().audio = v;
    }

    pub fn set_screen(&self, v: &ScreenGrid) {
        self.shared.write().screen = *v;
    }

    /// The current [`SourceSettings`].
    pub fn settings(&self) -> SourceSettings {
        self.settings.read().clone()
    }
}

/// Produces one signal. Cheap to construct; does nothing until [`start`](Self::start).
pub trait SignalSource: Send + Sync {
    /// Start the thread / device. Dropping the returned guard must stop everything
    /// (thread joined, device released). `out` receives values while running.
    fn start(&self, out: SignalWriter) -> Box<dyn Send>;
    /// Put this source's field back to its zero value (called after the guard is dropped).
    fn reset(&self, out: &SignalWriter);
}

struct Entry {
    source: Box<dyn SignalSource>,
    /// (subscriber count, running guard)
    state: Mutex<(usize, Option<Box<dyn Send>>)>,
}

struct Inner {
    shared: Arc<RwLock<Signals>>,
    settings: Arc<RwLock<SourceSettings>>,
    sources: HashMap<SignalKind, Entry>,
}

/// Registry of signal sources. Clone freely; clones share state.
#[derive(Clone)]
pub struct SignalHub {
    inner: Arc<Inner>,
}

impl SignalHub {
    pub fn new(sources: Vec<(SignalKind, Box<dyn SignalSource>)>) -> Self {
        let sources = sources
            .into_iter()
            .map(|(k, source)| {
                (
                    k,
                    Entry {
                        source,
                        state: Mutex::new((0, None)),
                    },
                )
            })
            .collect();
        Self {
            inner: Arc::new(Inner {
                shared: Arc::default(),
                settings: Arc::default(),
                sources,
            }),
        }
    }

    /// A hub with no sources: every signal stays zero. Useful for tests and headless runs.
    pub fn empty() -> Self {
        Self::new(Vec::new())
    }

    /// Start `kind` if this is the first subscriber. Returns `None` if no source is
    /// registered for it.
    pub fn subscribe(&self, kind: SignalKind) -> Option<Subscription> {
        let entry = self.inner.sources.get(&kind)?;
        let mut st = entry.state.lock();
        if st.0 == 0 {
            st.1 = Some(entry.source.start(self.writer()));
        }
        st.0 += 1;
        Some(Subscription {
            inner: Arc::clone(&self.inner),
            kind,
        })
    }

    /// Current values of all signals.
    pub fn read(&self) -> Signals {
        *self.inner.shared.read()
    }

    /// Replace the capture-source choices; running sources pick them up on their next tick.
    pub fn set_settings(&self, s: SourceSettings) {
        *self.inner.settings.write() = s;
    }

    /// Current capture-source choices.
    pub fn settings(&self) -> SourceSettings {
        self.inner.settings.read().clone()
    }

    /// Number of live subscriptions to `kind`.
    pub fn subscribers(&self, kind: SignalKind) -> usize {
        self.inner
            .sources
            .get(&kind)
            .map_or(0, |e| e.state.lock().0)
    }

    fn writer(&self) -> SignalWriter {
        SignalWriter {
            shared: Arc::clone(&self.inner.shared),
            settings: Arc::clone(&self.inner.settings),
        }
    }
}

/// RAII handle: the signal keeps running while at least one of these is alive.
#[must_use = "dropping the subscription stops the signal"]
pub struct Subscription {
    inner: Arc<Inner>,
    kind: SignalKind,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let Some(entry) = self.inner.sources.get(&self.kind) else {
            return;
        };
        let mut st = entry.state.lock();
        st.0 -= 1;
        if st.0 == 0 {
            // Dropping the guard joins the thread / releases the device.
            drop(st.1.take());
            entry.source.reset(&SignalWriter {
                shared: Arc::clone(&self.inner.shared),
                settings: Arc::clone(&self.inner.settings),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Counts {
        started: AtomicUsize,
        stopped: AtomicUsize,
    }

    struct Fake(Arc<Counts>);
    struct Guard(Arc<Counts>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.stopped.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl SignalSource for Fake {
        fn start(&self, out: SignalWriter) -> Box<dyn Send> {
            self.0.started.fetch_add(1, Ordering::SeqCst);
            out.set_audio(AudioSpectrum {
                bands: [0.5; BANDS],
                level: 0.5,
                ..AudioSpectrum::default()
            });
            Box::new(Guard(Arc::clone(&self.0)))
        }
        fn reset(&self, out: &SignalWriter) {
            out.set_audio(AudioSpectrum::default());
        }
    }

    fn hub() -> (SignalHub, Arc<Counts>) {
        let c = Arc::new(Counts::default());
        let h = SignalHub::new(vec![(
            SignalKind::AudioSpectrum,
            Box::new(Fake(Arc::clone(&c))) as Box<dyn SignalSource>,
        )]);
        (h, c)
    }

    #[test]
    fn idle_hub_runs_nothing() {
        let (h, c) = hub();
        assert_eq!(c.started.load(Ordering::SeqCst), 0);
        assert_eq!(h.read(), Signals::default());
        assert_eq!(h.subscribers(SignalKind::AudioSpectrum), 0);
    }

    #[test]
    fn first_subscriber_starts_last_stops() {
        let (h, c) = hub();
        let a = h.subscribe(SignalKind::AudioSpectrum).unwrap();
        let b = h.subscribe(SignalKind::AudioSpectrum).unwrap();
        assert_eq!(c.started.load(Ordering::SeqCst), 1);
        assert_eq!(h.subscribers(SignalKind::AudioSpectrum), 2);
        assert_eq!(h.read().audio.level, 0.5);
        drop(a);
        assert_eq!(c.stopped.load(Ordering::SeqCst), 0);
        assert_eq!(h.read().audio.level, 0.5);
        drop(b);
        assert_eq!(c.stopped.load(Ordering::SeqCst), 1);
        assert_eq!(h.read(), Signals::default());
        assert_eq!(h.subscribers(SignalKind::AudioSpectrum), 0);
    }

    #[test]
    fn resubscribe_restarts() {
        let (h, c) = hub();
        drop(h.subscribe(SignalKind::AudioSpectrum));
        drop(h.subscribe(SignalKind::AudioSpectrum));
        assert_eq!(c.started.load(Ordering::SeqCst), 2);
        assert_eq!(c.stopped.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn subscription_outlives_hub_handle_and_unknown_kind_is_none() {
        let (h, c) = hub();
        let s = h.subscribe(SignalKind::AudioSpectrum).unwrap();
        drop(h);
        drop(s);
        assert_eq!(c.stopped.load(Ordering::SeqCst), 1);
        assert!(SignalHub::empty()
            .subscribe(SignalKind::AudioSpectrum)
            .is_none());
    }
}

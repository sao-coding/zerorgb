//! Session lock/unlock watching via logind on the active session of `seat0`.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use futures_util::StreamExt;
use tokio::sync::watch;
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Proxy};

use crate::watchers::SessionLockWatcher;

type LockCallback = Arc<dyn Fn(bool) + Send + Sync>;

struct WatcherThread {
    stop: watch::Sender<bool>,
    thread: JoinHandle<()>,
}

impl WatcherThread {
    fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.thread.join();
    }
}

/// Linux [`SessionLockWatcher`] tracking `LockedHint` and `Lock`/`Unlock` signals for the
/// active `seat0` session in `systemd-logind` / `elogind`.
#[derive(Default)]
pub struct SystemSessionLockWatcher {
    watcher: Mutex<Option<WatcherThread>>,
}

impl SystemSessionLockWatcher {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for SystemSessionLockWatcher {
    fn drop(&mut self) {
        if let Some(w) = self
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            w.stop();
        }
    }
}

impl SessionLockWatcher for SystemSessionLockWatcher {
    fn is_available(&self) -> bool {
        logind_seat0_available()
    }

    fn set_enabled(&self, enabled: bool, on_change: LockCallback) {
        let mut guard = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(prev) = guard.take() {
            prev.stop();
        }
        if !enabled {
            return;
        }
        let (stop, stop_rx) = watch::channel(false);
        let spawned = std::thread::Builder::new()
            .name("zerorgb-session-lock".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread().build() else {
                    tracing::error!("failed to build tokio runtime for session-lock watcher");
                    return;
                };
                if let Err(e) = rt.block_on(run(on_change, stop_rx)) {
                    tracing::warn!("no session lock notifications from logind: {e}");
                }
            });
        match spawned {
            Ok(thread) => *guard = Some(WatcherThread { stop, thread }),
            Err(e) => tracing::error!("failed to spawn session-lock listener thread: {e}"),
        }
    }
}

fn logind_seat0_available() -> bool {
    let Ok(bus) = zbus::blocking::Connection::system() else {
        return false;
    };
    let Ok(seat) = zbus::blocking::Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1/seat/seat0",
        "org.freedesktop.login1.Seat",
    ) else {
        return false;
    };
    seat.get_property::<(String, OwnedObjectPath)>("ActiveSession")
        .is_ok()
}

type ActiveSession = (String, OwnedObjectPath);

enum LoopOutcome {
    Stop,
    Switch(Option<ActiveSession>),
    Done,
}

async fn next_active_session(
    active_sessions: &mut zbus::proxy::PropertyStream<'_, ActiveSession>,
    stop_rx: &mut watch::Receiver<bool>,
) -> Option<ActiveSession> {
    loop {
        tokio::select! {
            res = stop_rx.changed() => {
                if res.is_err() || *stop_rx.borrow() {
                    return None;
                }
            }
            ev = active_sessions.next() => {
                let prop = ev?;
                if let Ok(session) = prop.get().await {
                    return Some(session);
                }
            }
        }
    }
}

async fn watch_session(
    bus: &Connection,
    session_path: &OwnedObjectPath,
    on_change: &LockCallback,
    active_sessions: &mut zbus::proxy::PropertyStream<'_, ActiveSession>,
    stop_rx: &mut watch::Receiver<bool>,
) -> zbus::Result<LoopOutcome> {
    let session = Proxy::new(
        bus,
        "org.freedesktop.login1",
        session_path.clone(),
        "org.freedesktop.login1.Session",
    )
    .await?;
    let mut locked_hint = session.receive_property_changed::<bool>("LockedHint").await;
    let mut lock_sig = session.receive_signal("Lock").await?;
    let mut unlock_sig = session.receive_signal("Unlock").await?;

    loop {
        tokio::select! {
            res = stop_rx.changed() => {
                if res.is_err() || *stop_rx.borrow() {
                    return Ok(LoopOutcome::Stop);
                }
            }
            ev = active_sessions.next() => {
                match ev {
                    Some(prop) => {
                        if let Ok(next) = prop.get().await {
                            if next.1 != *session_path {
                                return Ok(LoopOutcome::Switch(Some(next)));
                            }
                        }
                    }
                    None => return Ok(LoopOutcome::Done),
                }
            }
            ev = locked_hint.next() => {
                match ev {
                    Some(prop) => {
                        if let Ok(locked) = prop.get().await {
                            on_change(locked);
                        }
                    }
                    None => return Ok(LoopOutcome::Switch(None)),
                }
            }
            sig = lock_sig.next() => {
                if sig.is_some() {
                    on_change(true);
                } else {
                    return Ok(LoopOutcome::Switch(None));
                }
            }
            sig = unlock_sig.next() => {
                if sig.is_some() {
                    on_change(false);
                } else {
                    return Ok(LoopOutcome::Switch(None));
                }
            }
        }
    }
}

async fn run(on_change: LockCallback, mut stop_rx: watch::Receiver<bool>) -> zbus::Result<()> {
    let bus = Connection::system().await?;
    let seat = Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1/seat/seat0",
        "org.freedesktop.login1.Seat",
    )
    .await?;
    let mut active_sessions = seat
        .receive_property_changed::<ActiveSession>("ActiveSession")
        .await;
    tracing::info!("session-lock listener started (logind seat0)");

    let mut pending: Option<ActiveSession> = None;
    loop {
        let Some((id, path)) = (match pending.take() {
            Some(next) => Some(next),
            None => next_active_session(&mut active_sessions, &mut stop_rx).await,
        }) else {
            break;
        };

        if id.is_empty() || path.as_str() == "/" {
            on_change(false);
            continue;
        }

        match watch_session(&bus, &path, &on_change, &mut active_sessions, &mut stop_rx).await {
            Ok(LoopOutcome::Stop | LoopOutcome::Done) => break,
            Ok(LoopOutcome::Switch(next)) => {
                if next.is_none() {
                    on_change(false);
                }
                pending = next;
            }
            Err(e) => {
                tracing::debug!("failed to watch logind session {}: {e}", path.as_str());
                on_change(false);
            }
        }
    }

    tracing::info!("session-lock listener stopped (logind seat0)");
    Ok(())
}

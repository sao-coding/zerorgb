//! Sleep / resume through logind's `PrepareForSleep` signal (systemd-logind or elogind).

use std::sync::Arc;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedFd;
use zerorgb_runtime::Runtime;

pub(super) fn spawn(rt: Arc<Runtime>) {
    let spawned = std::thread::Builder::new()
        .name("zerorgb-power".into())
        .spawn(move || {
            if let Err(e) = run(&rt) {
                tracing::warn!("no sleep notifications from logind: {e}");
            }
        });
    if let Err(e) = spawned {
        tracing::error!("failed to spawn power listener thread: {e}");
    }
}

/// Delays sleep until the returned handle is dropped, so the devices can be released first.
fn inhibit(manager: &Proxy<'_>) -> Option<OwnedFd> {
    manager
        .call(
            "Inhibit",
            &("sleep", "zerorgb", "Releasing lighting devices", "delay"),
        )
        .map_err(|e| tracing::info!("cannot delay sleep: {e}"))
        .ok()
}

fn run(rt: &Runtime) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let manager = Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let signals = manager.receive_signal("PrepareForSleep")?;
    let mut delay = inhibit(&manager);
    for signal in signals {
        let going_to_sleep: bool = signal.body().deserialize()?;
        if going_to_sleep {
            tracing::info!("system suspending: releasing device handles");
            rt.suspend();
            delay = None;
        } else {
            tracing::info!("system resumed: rescanning devices");
            rt.resume();
            if delay.is_none() {
                delay = inhibit(&manager);
            }
        }
    }
    Ok(())
}

//! Turns the lighting off with the display, and back to what it was.

use std::sync::Mutex;
use zerorgb_api::{Command, ControlPlane, Origin, Query, Response, Target};
use zerorgb_core::device::DeviceId;
use zerorgb_core::lighting::LightingMode;
use zerorgb_runtime::Runtime;

static SAVED_LIGHTING: Mutex<Option<Vec<(DeviceId, String, LightingMode)>>> = Mutex::new(None);

/// Do not restore anything when the display comes back.
pub(super) fn forget() {
    if let Ok(mut saved) = SAVED_LIGHTING.lock() {
        *saved = None;
    }
}

pub(super) fn display_off(rt: &Runtime) {
    let mut saved = SAVED_LIGHTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if saved.is_some() {
        return;
    }
    let Ok(Response::Devices(devs)) = rt.query(Query::Devices) else {
        return;
    };
    let mut snapshot = Vec::new();
    for d in devs {
        for (zone, st) in d.lighting {
            snapshot.push((d.info.id.clone(), zone, st.mode));
        }
    }
    let count = snapshot.len();
    *saved = Some(snapshot);
    drop(saved);

    if let Err(e) = rt.execute(
        Command::SetLighting {
            target: Target::All,
            mode: LightingMode::Off,
            ttl_secs: None,
        },
        Origin::Ui,
    ) {
        tracing::warn!("display off: failed to turn off lighting: {e}");
    } else {
        tracing::info!("display off: turned off lighting ({count} zone(s))");
    }
}

pub(super) fn display_on(rt: &Runtime) {
    let snapshot = SAVED_LIGHTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    let Some(snapshot) = snapshot else {
        return;
    };
    let count = snapshot.len();
    for (device, zone, mode) in snapshot {
        if let Err(e) = rt.execute(
            Command::SetLighting {
                target: Target::Zone { device, zone },
                mode,
                ttl_secs: None,
            },
            Origin::Ui,
        ) {
            tracing::warn!("display on: failed to restore zone lighting: {e}");
        }
    }
    tracing::info!("display on: restored lighting ({count} zone(s))");
}

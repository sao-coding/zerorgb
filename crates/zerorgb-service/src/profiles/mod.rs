//! Scene profiles: snapshots of the user-layer state of all devices.

pub mod apply;
pub mod capture;
pub mod store;
pub mod types;

pub use store::ProfileStore;
pub use types::{
    AutoProfileRule, ConfigFile, DeviceProfile, Onboarding, OnboardingStep, Profile, ProfileMeta,
};

use tokio::sync::broadcast;
use zerorgb_api::{Command, ControlPlane, Event, Query, Response, Target};
use zerorgb_core::device::DeviceId;
use zerorgb_runtime::Runtime;

use crate::events::AppEvent;

/// Devices a command touches; empty means "all devices".
pub fn affected_devices(cmd: &Command) -> Vec<DeviceId> {
    match cmd {
        Command::SetLighting { target, .. } | Command::ClearOverrides { target } => match target {
            Target::All => vec![],
            Target::Device { device }
            | Target::Zone { device, .. }
            | Target::Display { device, .. } => vec![device.clone()],
        },
        Command::SetFanPolicy { device, .. }
        | Command::CalibrateFans { device, .. }
        | Command::SetDisplay { device, .. }
        | Command::SetDeviceSettings { device, .. }
        | Command::SetColorCorrection { device, .. }
        | Command::SetZoneFlip { device, .. } => vec![device.clone()],
        Command::Rescan | Command::ReloadPlugins => vec![],
    }
}

/// Re-query device snapshots and emit `state_changed` for them (all devices if `ids` is empty).
pub fn emit_device_states(events: &broadcast::Sender<AppEvent>, rt: &Runtime, ids: &[DeviceId]) {
    let Ok(Response::Devices(devs)) = rt.query(Query::Devices) else {
        return;
    };
    for snap in devs {
        if ids.is_empty() || ids.contains(&snap.info.id) {
            let _ = events.send(AppEvent::Runtime(Box::new(Event::StateChanged(snap))));
        }
    }
}

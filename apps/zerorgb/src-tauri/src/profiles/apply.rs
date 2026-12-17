use zerorgb_api::{Command, ControlPlane, Origin, Query, Response, Target};
use zerorgb_core::device::DeviceId;
use zerorgb_runtime::Runtime;

use super::types::{DeviceProfile, Profile};

fn apply_device_profile(rt: &Runtime, profile_name: &str, dp: &DeviceProfile) {
    let run = |cmd: Command| {
        if let Err(e) = rt.execute(cmd, Origin::Ui) {
            tracing::warn!("profile {:?}: command failed: {e}", profile_name);
        }
    };
    let device = dp.device.clone();
    // Settings first: a change recreates the driver, the runtime keeps the other state.
    if !dp.settings.is_empty() {
        run(Command::SetDeviceSettings {
            device: device.clone(),
            values: dp.settings.clone(),
            reset: vec![],
        });
    }
    for (zone, mode) in &dp.lighting {
        run(Command::SetLighting {
            target: Target::Zone {
                device: device.clone(),
                zone: zone.clone(),
            },
            mode: mode.clone(),
            ttl_secs: None,
        });
    }
    for (channel, policy) in &dp.fans {
        run(Command::SetFanPolicy {
            device: device.clone(),
            channel: channel.clone(),
            policy: policy.clone(),
            ttl_secs: None,
        });
    }
    for (display, state) in &dp.displays {
        run(Command::SetDisplay {
            device: device.clone(),
            display: display.clone(),
            state: state.clone(),
            ttl_secs: None,
        });
    }
}

/// Apply a profile via commands (user layer, no TTL). Absent devices are skipped; individual
/// failures are logged and do not abort the rest. Returns the devices that were touched.
pub fn apply(rt: &Runtime, profile: &Profile) -> Vec<DeviceId> {
    let present: Vec<DeviceId> = match rt.query(Query::Devices) {
        Ok(Response::Devices(d)) => d.into_iter().map(|s| s.info.id).collect(),
        _ => vec![],
    };
    let mut touched = Vec::new();
    for dp in &profile.devices {
        if !present.contains(&dp.device) {
            tracing::warn!(
                "profile {:?}: device {} not present, skipped",
                profile.name,
                dp.device
            );
            continue;
        }
        apply_device_profile(rt, &profile.name, dp);
        touched.push(dp.device.clone());
    }
    touched
}

/// Apply only the entry for `device_id` in `profile`, used when a device enumerates after startup.
pub fn apply_device(rt: &Runtime, profile: &Profile, device_id: &DeviceId) -> bool {
    let Some(dp) = profile.devices.iter().find(|d| &d.device == device_id) else {
        return false;
    };
    apply_device_profile(rt, &profile.name, dp);
    true
}

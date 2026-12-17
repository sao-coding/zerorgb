//! Matching index entries against devices that are plugged in.

use crate::index::{IndexEntry, MatchEntry, PidSpec, Transport};
use serde::{Deserialize, Serialize};
use zerorgb_core::transport::TransportInfo;

/// Does `rule` accept `info`? Mirrors the plugin host's selector (`zerorgb-plugin-host`).
pub fn rule_matches(rule: &MatchEntry, info: &TransportInfo) -> bool {
    let kind = match info {
        TransportInfo::Hid(_) => Transport::Hid,
        TransportInfo::Usb(_) => Transport::Usb,
        TransportInfo::I2c(_) => Transport::I2c,
        TransportInfo::Serial(_) => Transport::Serial,
    };
    if kind != rule.transport || info.vendor_id() != rule.vid {
        return false;
    }
    match &rule.pid {
        PidSpec::Exact(p) if *p != info.product_id() => return false,
        PidSpec::Any(s) if s != "*" => return false,
        _ => {}
    }
    match info {
        TransportInfo::Hid(h) => {
            rule.usage_page.is_none_or(|u| u == h.usage_page)
                && rule.usage.is_none_or(|u| u == h.usage)
                && rule.interface.is_none_or(|i| i == h.interface_number)
        }
        TransportInfo::Usb(u) => {
            let wanted = rule
                .interface
                .and_then(|i| u8::try_from(i).ok())
                .unwrap_or(0);
            u.interfaces.is_empty() || u.interfaces.iter().any(|i| i.number == wanted)
        }
        TransportInfo::I2c(b) => {
            rule.subsys_vid == Some(b.subsystem_vendor_id)
                && rule.subsys_pid == Some(b.subsystem_product_id)
                && rule.port.is_none_or(|p| p == b.port)
                && rule.address.is_some()
        }
        // A port reports only vid / pid; the plugin's `probe` confirms the device.
        TransportInfo::Serial(_) => true,
    }
}

/// A present device a plugin would drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceHint {
    pub name: String,
    pub vid: u16,
    pub pid: u16,
}

/// Distinct physical devices (by vid, pid, serial) of `present` that `entry` matches.
pub fn matching_devices(entry: &IndexEntry, present: &[TransportInfo]) -> Vec<DeviceHint> {
    let mut seen: Vec<(u16, u16, Option<String>)> = Vec::new();
    let mut out = Vec::new();
    for info in present {
        let Some(rule) = entry.matches.iter().find(|r| rule_matches(r, info)) else {
            continue;
        };
        let key = (
            info.vendor_id(),
            info.product_id(),
            info.serial_number().map(str::to_owned),
        );
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let name = info
            .product()
            .filter(|p| !p.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| rule.display_name.clone())
            .unwrap_or_else(|| format!("{:04x}:{:04x}", info.vendor_id(), info.product_id()));
        out.push(DeviceHint {
            name,
            vid: info.vendor_id(),
            pid: info.product_id(),
        });
    }
    out
}

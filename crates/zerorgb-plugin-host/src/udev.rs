//! Keeps `packaging/linux/60-zerorgb.rules` in step with the plugin manifests: the test fails when a
//! plugin in this repository matches a device the rules do not cover. Regenerate the file with
//! `UPDATE_UDEV_RULES=1 cargo test -p zerorgb-plugin-host --lib udev`.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use crate::manifest::{Manifest, PidMatch, TransportKind};

const HEADER: &str = r#"# Device access for zerorgb without root: the user of the active login session may open them.
# Generated from plugins/*/plugin.toml (crates/zerorgb-plugin-host/src/udev.rs); do not edit.
#
# Manual install (AppImage, builds from source):
#   sudo cp 60-zerorgb.rules /etc/udev/rules.d/
#   sudo udevadm control --reload-rules && sudo udevadm trigger
# RAM and graphics card lighting also need the i2c-dev module: sudo modprobe i2c-dev

# Graphics card lighting: only port 1 of NVIDIA cards, where board partners attach the lighting
# controller. The other ports carry the monitors and the voltage regulators.
SUBSYSTEM=="i2c-dev", ATTR{name}=="NVIDIA i2c adapter 1 *", ATTRS{vendor}=="0x10de", TAG+="uaccess"

# RAM lighting: the chipset SMBus ports of the memory modules (AMD: port 0 and the auxiliary port 1).
# They also reach the SPD EEPROMs of the modules. zerorgb never writes to those, but delete these
# two lines if you do not want programs to have access.
SUBSYSTEM=="i2c-dev", ATTR{name}=="SMBus PIIX4 adapter port [01] *|SMBus PIIX4 adapter at *", ATTRS{vendor}=="0x1022", ATTRS{device}=="0x790b", TAG+="uaccess"
SUBSYSTEM=="i2c-dev", ATTR{name}=="SMBus I801*", ATTRS{vendor}=="0x8086", TAG+="uaccess"

# Motherboard fans: members of the zerorgb group may set them (the packages create the group; add
# yourself with "sudo usermod -aG zerorgb $USER" and sign in again). Only the duty and the
# automatic/manual switch, and only on Super-IO chips. uaccess does not work for files in /sys.
ACTION=="add|change", SUBSYSTEM=="hwmon", ATTR{name}=="nct6*|nct7*|it8*|it9*|f71*|w83*", RUN+="/bin/sh -c 'cd /sys%p && for f in pwm[1-9] pwm[1-9]_enable; do chgrp zerorgb $$f && chmod g+w $$f; done 2>/dev/null; true'"

# HID: only the interface a plugin uses (its number, or else an interface that is not a boot
# keyboard or mouse), so that other programs cannot read the key presses of a keyboard.
KERNEL=="hidraw*", SUBSYSTEMS=="usb", IMPORT{builtin}="usb_id"
"#;

fn generate(plugins: &Path) -> String {
    let mut rules = BTreeSet::new();
    for dir in std::fs::read_dir(plugins).unwrap().flatten() {
        let Ok(text) = std::fs::read_to_string(dir.path().join("plugin.toml")) else {
            continue;
        };
        // Effect packs have a manifest of another kind and match no device.
        let Ok(m) = Manifest::parse(&text) else {
            continue;
        };
        let endpoints = m
            .matches
            .iter()
            .map(|r| (r.transport, r.vid, r.pid, r.interface))
            .chain(
                m.companions
                    .iter()
                    .map(|c| (c.transport, c.vid, PidMatch::Exact(c.pid), c.interface)),
            );
        for (transport, vid, pid, interface) in endpoints {
            let rule = match transport {
                // hidraw: vendor and product come from the usb_id import of the header, because
                // the ATTRS keys of one rule must all match the same parent device.
                TransportKind::Hid => {
                    let mut rule =
                        format!(r#"KERNEL=="hidraw*", ENV{{ID_VENDOR_ID}}=="{vid:04x}""#);
                    if let PidMatch::Exact(pid) = pid {
                        write!(rule, r#", ENV{{ID_MODEL_ID}}=="{pid:04x}""#).unwrap();
                    }
                    match interface {
                        Some(i) => write!(rule, r#", ENV{{ID_USB_INTERFACE_NUM}}=="{i:02x}""#),
                        None => write!(rule, r#", ATTRS{{bInterfaceProtocol}}=="00""#),
                    }
                    .unwrap();
                    rule
                }
                TransportKind::Usb | TransportKind::Serial => {
                    let (node, attr) = if transport == TransportKind::Usb {
                        (r#"SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device""#, "ATTR")
                    } else {
                        (r#"SUBSYSTEM=="tty""#, "ATTRS")
                    };
                    let mut rule = format!(r#"{node}, {attr}{{idVendor}}=="{vid:04x}""#);
                    if let PidMatch::Exact(pid) = pid {
                        write!(rule, r#", {attr}{{idProduct}}=="{pid:04x}""#).unwrap();
                    }
                    rule
                }
                TransportKind::I2c => continue,
            };
            rules.insert((m.id.clone(), rule + r#", TAG+="uaccess""#));
        }
    }
    let mut out = HEADER.to_owned();
    let mut current = String::new();
    for (plugin, rule) in rules {
        if plugin != current {
            write!(out, "\n# {plugin}\n").unwrap();
            current = plugin;
        }
        writeln!(out, "{rule}").unwrap();
    }
    out
}

#[test]
fn rules_cover_every_plugin_in_the_repository() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let file = root.join("packaging/linux/60-zerorgb.rules");
    let want = generate(&root.join("plugins"));
    if std::env::var_os("UPDATE_UDEV_RULES").is_some() {
        std::fs::write(&file, &want).unwrap();
    }
    let have = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        have == want,
        "packaging/linux/60-zerorgb.rules is out of date; run: \
         UPDATE_UDEV_RULES=1 cargo test -p zerorgb-plugin-host --lib udev"
    );
}

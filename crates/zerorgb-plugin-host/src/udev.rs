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

# Graphics card lighting: I2C adapters of NVIDIA cards
SUBSYSTEM=="i2c-dev", ATTRS{vendor}=="0x10de", TAG+="uaccess"

# RAM lighting: chipset SMBus. This also reaches the SPD EEPROMs of the memory modules. zerorgb
# never writes to those, but delete these two lines if you do not want programs to have access.
SUBSYSTEM=="i2c-dev", ATTRS{vendor}=="0x1022", ATTRS{device}=="0x790b", TAG+="uaccess"
SUBSYSTEM=="i2c-dev", ATTRS{vendor}=="0x8086", ATTR{name}=="SMBus I801*", TAG+="uaccess"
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
        let endpoints = m.matches.iter().map(|r| (r.transport, r.vid, r.pid)).chain(
            m.companions
                .iter()
                .map(|c| (c.transport, c.vid, PidMatch::Exact(c.pid))),
        );
        for (transport, vid, pid) in endpoints {
            let (node, attr) = match transport {
                TransportKind::Hid => (r#"KERNEL=="hidraw*""#, "ATTRS"),
                TransportKind::Usb => (r#"SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device""#, "ATTR"),
                TransportKind::Serial => (r#"SUBSYSTEM=="tty""#, "ATTRS"),
                TransportKind::I2c => continue,
            };
            let mut rule = format!(r#"{node}, {attr}{{idVendor}}=="{vid:04x}""#);
            if let PidMatch::Exact(pid) = pid {
                write!(rule, r#", {attr}{{idProduct}}=="{pid:04x}""#).unwrap();
            }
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

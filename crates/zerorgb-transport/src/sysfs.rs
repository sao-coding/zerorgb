//! Read-only sysfs parsing shared by the Linux backends (`i2c_dev`, `hwmon`). Every function takes
//! the directory to look in, so the logic is unit-tested on any platform.

use std::path::{Path, PathBuf};

/// Trimmed content of a sysfs attribute.
pub(crate) fn read_attr(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned())
}

fn read_hex(path: &Path) -> Option<u16> {
    let s = read_attr(path)?;
    u16::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

/// PCI identity of the function that owns an I2C adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PciOwner {
    /// PCI address, e.g. `0000:01:00.0`; stable across boots, unlike the `i2c-N` number.
    pub slot: String,
    pub vendor: u16,
    pub device: u16,
    pub subsys_vendor: u16,
    pub subsys_device: u16,
}

/// One `i2c-N` adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Adapter {
    pub number: u32,
    pub name: String,
    pub pci: PciOwner,
}

/// PCI adapters below `dir` (`/sys/bus/i2c/devices`), ordered by number. Adapters that do not
/// belong to a PCI function are left out.
pub(crate) fn i2c_adapters(dir: &Path) -> Vec<Adapter> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Adapter> = entries
        .flatten()
        .filter_map(|e| {
            let number = e.file_name().to_str()?.strip_prefix("i2c-")?.parse().ok()?;
            let real = e.path().canonicalize().ok()?;
            Some(Adapter {
                number,
                name: read_attr(&real.join("name"))?,
                pci: pci_owner(&real)?,
            })
        })
        .collect();
    out.sort_by_key(|a| a.number);
    out
}

/// The closest ancestor directory that carries PCI ids.
fn pci_owner(adapter: &Path) -> Option<PciOwner> {
    adapter.ancestors().skip(1).find_map(|d| {
        Some(PciOwner {
            vendor: read_hex(&d.join("vendor"))?,
            device: read_hex(&d.join("device"))?,
            subsys_vendor: read_hex(&d.join("subsystem_vendor"))?,
            subsys_device: read_hex(&d.join("subsystem_device"))?,
            slot: d.file_name()?.to_str()?.to_owned(),
        })
    })
}

/// The number after `prefix` in an adapter name: port 1 of `NVIDIA i2c adapter 1 at 1:00.0`.
pub(crate) fn number_after(name: &str, prefix: &str) -> Option<u8> {
    let rest = &name[name.find(prefix)? + prefix.len()..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// `hwmonN` directories below `dir` (`/sys/class/hwmon`) with their driver name, sorted by path.
fn hwmon_chips(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<_> = entries
        .flatten()
        .filter_map(|e| Some((e.path(), read_attr(&e.path().join("name"))?)))
        .collect();
    out.sort();
    out
}

/// Driver name and `tempN_input` file of the CPU package temperature.
pub(crate) fn cpu_temp_input(dir: &Path) -> Option<(String, PathBuf)> {
    // Preferred labels per driver, best first. `Tdie` is `Tctl` without the fan-control offset
    // that some Ryzen models add.
    const DRIVERS: [(&str, &[&str]); 3] = [
        ("coretemp", &["Package id 0"]),
        ("k10temp", &["Tdie", "Tctl"]),
        ("zenpower", &["Tdie", "Tctl"]),
    ];
    let chips = hwmon_chips(dir);
    for (driver, labels) in DRIVERS {
        let Some((path, _)) = chips.iter().find(|(_, n)| n == driver) else {
            continue;
        };
        for label in labels {
            for i in 1..=16 {
                if read_attr(&path.join(format!("temp{i}_label"))).as_deref() == Some(*label) {
                    return Some((driver.to_owned(), path.join(format!("temp{i}_input"))));
                }
            }
        }
        // Older k10temp (before Zen) has one unlabelled sensor.
        let first = path.join("temp1_input");
        if first.is_file() {
            return Some((driver.to_owned(), first));
        }
    }
    None
}

/// Highest `fanN_input` index looked for.
const MAX_FANS: usize = 16;

/// Super-IO drivers by the start of their name.
const SUPER_IO: [&str; 6] = ["nct6", "nct7", "it8", "it9", "f71", "w83"];

/// A hwmon chip with fans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FanChipDir {
    pub driver: String,
    pub dir: PathBuf,
    /// Highest `fanN_input` or `pwmN` number.
    pub channels: usize,
    pub super_io: bool,
}

/// The motherboard's fan controllers: every Super-IO whose driver is loaded, else the non-GPU
/// chip with the most fans.
pub(crate) fn mobo_fan_chips(dir: &Path) -> Vec<FanChipDir> {
    const GPU: [&str; 5] = ["amdgpu", "radeon", "nouveau", "i915", "xe"];
    let has = |dir: &Path, file: String| dir.join(file).is_file();
    let (super_io, mut others): (Vec<_>, Vec<_>) = hwmon_chips(dir)
        .into_iter()
        .filter(|(_, name)| !GPU.contains(&name.as_str()))
        .filter_map(|(dir, driver)| {
            let fans = |i: &usize| has(&dir, format!("fan{i}_input"));
            let count = (1..=MAX_FANS).filter(fans).count();
            let channels = (1..=MAX_FANS)
                .rev()
                .find(|i| fans(i) || has(&dir, format!("pwm{i}")))?;
            let super_io = SUPER_IO.iter().any(|p| driver.starts_with(p));
            let chip = FanChipDir {
                driver,
                dir,
                channels,
                super_io,
            };
            Some((count, chip)).filter(|(count, _)| *count > 0)
        })
        .partition(|(_, chip)| chip.super_io);
    if super_io.is_empty() {
        others.sort_by_key(|(count, _)| *count);
        return others.pop().map(|(_, chip)| chip).into_iter().collect();
    }
    super_io.into_iter().map(|(_, chip)| chip).collect()
}

/// USB interface (`1-9:1.2`) behind a `/dev/hidraw<N>` node; `None` for Bluetooth, I2C ...
pub(crate) fn hidraw_usb_interface(sys: &Path, node: &str) -> Option<String> {
    let node = Path::new(node).file_name()?;
    // <interface>/<HID device>
    let hid = std::fs::canonicalize(sys.join("class/hidraw").join(node).join("device")).ok()?;
    let interface = hid.parent()?;
    if !interface.join("bInterfaceNumber").exists() {
        return None;
    }
    Some(interface.file_name()?.to_str()?.to_owned())
}

/// The reverse of [`hidraw_usb_interface`].
pub(crate) fn usb_interface_hidraw(sys: &Path, interface: &str) -> Option<String> {
    let children = std::fs::read_dir(sys.join("bus/usb/devices").join(interface)).ok()?;
    children.flatten().find_map(|hid| {
        let node = std::fs::read_dir(hid.path().join("hidraw"))
            .ok()?
            .flatten()
            .next()?;
        Some(format!("/dev/{}", node.file_name().to_str()?))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Scratch directory, removed on drop.
    pub(crate) struct Tree(pub PathBuf);
    impl Tree {
        pub fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("zerorgb-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        pub fn write(&self, path: &str, content: &str) {
            let p = self.0.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, format!("{content}\n")).unwrap();
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn adapters_carry_the_ids_of_their_pci_function() {
        let t = Tree::new("i2c");
        t.write("gpu/vendor", "0x10de");
        t.write("gpu/device", "0x2c05");
        t.write("gpu/subsystem_vendor", "0x1043");
        t.write("gpu/subsystem_device", "0x8a37");
        t.write("gpu/i2c-12/name", "NVIDIA i2c adapter 1 at 1:00.0");
        t.write("gpu/i2c-3/name", "NVIDIA i2c adapter 0 at 1:00.0");
        t.write("gpu/3-0050/name", "a client, not an adapter");
        let got = i2c_adapters(&t.0.join("gpu"));
        assert_eq!(got.iter().map(|a| a.number).collect::<Vec<_>>(), [3, 12]);
        assert_eq!(
            got[1].pci,
            PciOwner {
                slot: "gpu".into(),
                vendor: 0x10DE,
                device: 0x2C05,
                subsys_vendor: 0x1043,
                subsys_device: 0x8A37,
            }
        );
        assert_eq!(i2c_adapters(&t.0.join("missing")).len(), 0);
    }

    #[test]
    fn adapter_without_pci_function_is_left_out() {
        let t = Tree::new("i2c-nopci");
        t.write("i2c-0/name", "i2c-stub");
        assert_eq!(i2c_adapters(&t.0).len(), 0);
    }

    #[test]
    fn port_numbers_from_adapter_names() {
        let nv = "NVIDIA i2c adapter ";
        assert_eq!(number_after("NVIDIA i2c adapter 1 at 1:00.0", nv), Some(1));
        assert_eq!(
            number_after("NVIDIA i2c adapter 11 at 1:00.0", nv),
            Some(11)
        );
        assert_eq!(
            number_after("SMBus PIIX4 adapter port 2 at 0b00", "port "),
            Some(2)
        );
        assert_eq!(number_after("SMBus I801 adapter at efa0", "port "), None);
    }

    #[test]
    fn cpu_temperature_prefers_tdie_over_tctl() {
        let t = Tree::new("cputemp");
        assert_eq!(cpu_temp_input(&t.0), None);
        t.write("hwmon0/name", "nvme");
        t.write("hwmon0/temp1_input", "40000");
        assert_eq!(cpu_temp_input(&t.0), None);
        t.write("hwmon1/name", "k10temp");
        t.write("hwmon1/temp1_label", "Tctl");
        let (driver, path) = cpu_temp_input(&t.0).unwrap_or_default();
        assert_eq!(driver, "k10temp");
        assert!(path.ends_with("hwmon1/temp1_input"));
        t.write("hwmon1/temp2_label", "Tdie");
        assert!(cpu_temp_input(&t.0)
            .unwrap()
            .1
            .ends_with("hwmon1/temp2_input"));
    }

    #[test]
    fn super_io_wins_over_gpu_and_other_chips() {
        let t = Tree::new("fans");
        t.write("hwmon0/name", "amdgpu");
        t.write("hwmon0/fan1_input", "900");
        assert_eq!(mobo_fan_chips(&t.0), []);
        t.write("hwmon1/name", "asusec");
        for i in 1..=4 {
            t.write(&format!("hwmon1/fan{i}_input"), "1");
        }
        t.write("hwmon2/name", "nct6798");
        t.write("hwmon2/fan1_input", "0");
        t.write("hwmon2/fan3_input", "1200");
        t.write("hwmon2/pwm4", "90");
        t.write("hwmon3/name", "it8792");
        t.write("hwmon3/fan1_input", "800");
        let mut chips = mobo_fan_chips(&t.0);
        chips.sort_by(|a, b| a.dir.cmp(&b.dir));
        let found: Vec<_> = chips
            .iter()
            .map(|c| (c.driver.as_str(), c.channels, c.super_io))
            .collect();
        assert_eq!(found, [("nct6798", 4, true), ("it8792", 1, true)]);
    }

    #[test]
    fn hidraw_nodes_are_named_by_usb_interface() {
        use std::os::unix::fs::symlink;
        let t = Tree::new("hidraw");
        t.write("devices/usb1/1-9/1-9:1.2/bInterfaceNumber", "02");
        let hid = "devices/usb1/1-9/1-9:1.2/0003:0B05:19AF.0007";
        t.write(&format!("{hid}/hidraw/hidraw4/dev"), "241:4");
        t.write(
            "devices/i2c/0018:04F3:3091.0001/hidraw/hidraw0/dev",
            "241:0",
        );
        for (node, dev) in [
            ("hidraw4", hid),
            ("hidraw0", "devices/i2c/0018:04F3:3091.0001"),
        ] {
            std::fs::create_dir_all(t.0.join("class/hidraw").join(node)).unwrap();
            symlink(
                t.0.join(dev),
                t.0.join("class/hidraw").join(node).join("device"),
            )
            .unwrap();
        }
        std::fs::create_dir_all(t.0.join("bus/usb/devices")).unwrap();
        symlink(
            t.0.join("devices/usb1/1-9/1-9:1.2"),
            t.0.join("bus/usb/devices/1-9:1.2"),
        )
        .unwrap();
        assert_eq!(
            hidraw_usb_interface(&t.0, "/dev/hidraw4").as_deref(),
            Some("1-9:1.2")
        );
        assert_eq!(hidraw_usb_interface(&t.0, "/dev/hidraw0"), None);
        assert_eq!(
            usb_interface_hidraw(&t.0, "1-9:1.2").as_deref(),
            Some("/dev/hidraw4")
        );
        assert_eq!(usb_interface_hidraw(&t.0, "1-1:1.0"), None);
    }
}

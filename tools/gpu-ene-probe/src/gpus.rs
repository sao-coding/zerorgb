//! GPU discovery and selection by PCI ids. Everything here is enumeration only: listing GPUs
//! never opens an I2C device.

use std::fmt::Write as _;

use crate::table::targets;
use crate::{
    Error, I2cBus, PciIds, ProbeReport, Result, TargetCard, KNOWN_GPU_VERSIONS, LED_COUNT_OFFSET,
};

/// One GPU as reported by the driver; `pci` is the error text when the ids could not be read.
#[derive(Debug, Clone)]
pub struct GpuInfo {
    pub index: usize,
    pub pci: std::result::Result<PciIds, String>,
}

/// Boxed bus so real NvAPI devices and test fakes share the probe code.
pub struct DynBus<'a>(pub Box<dyn I2cBus + 'a>);

impl I2cBus for DynBus<'_> {
    fn i2c_write(&mut self, reg: Option<u8>, data: &[u8]) -> Result<()> {
        self.0.i2c_write(reg, data)
    }
    fn i2c_read(&mut self, reg: Option<u8>, buf: &mut [u8]) -> Result<()> {
        self.0.i2c_read(reg, buf)
    }
}

/// Where GPUs come from. `gpus` must not generate I2C traffic; `open` binds one device.
pub trait GpuSource {
    fn gpus(&self) -> Result<Vec<GpuInfo>>;
    fn open(&self, index: usize, port: u8, address: u8) -> Result<DynBus<'_>>;
}

impl GpuSource for zerorgb_nvapi_i2c::NvApi {
    fn gpus(&self) -> Result<Vec<GpuInfo>> {
        Ok(zerorgb_nvapi_i2c::NvApi::gpus(self)?
            .into_iter()
            .map(|g| GpuInfo {
                index: g.index,
                pci: g.pci.map_err(|e| e.to_string()),
            })
            .collect())
    }
    fn open(&self, index: usize, port: u8, address: u8) -> Result<DynBus<'_>> {
        let gpu = zerorgb_nvapi_i2c::NvApi::gpus(self)?
            .into_iter()
            .find(|g| g.index == index)
            .ok_or_else(|| Error::Refused(format!("GPU #{index} is gone")))?;
        Ok(DynBus(Box::new(self.device(&gpu, port, address)?)))
    }
}

/// Four PCI ids `vid:pid:subvid:subpid`, hex, case-insensitive, optional `0x` prefixes.
pub fn parse_pci_arg(s: &str) -> std::result::Result<[u16; 4], String> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() != 4 {
        return Err(format!(
            "expected vid:pid:subvid:subpid (four hex numbers), got `{s}`"
        ));
    }
    let mut out = [0u16; 4];
    for (o, p) in out.iter_mut().zip(&parts) {
        let h = p.trim();
        let h = h
            .strip_prefix("0x")
            .or_else(|| h.strip_prefix("0X"))
            .unwrap_or(h);
        *o = u16::from_str_radix(h, 16).map_err(|_| format!("`{p}` is not a 16-bit hex number"))?;
    }
    Ok(out)
}

pub fn ids_of(p: &PciIds) -> [u16; 4] {
    [p.vendor, p.device, p.subsys_vendor, p.subsys_device]
}

pub fn fmt_ids(ids: [u16; 4]) -> String {
    format!(
        "{:04x}:{:04x}:{:04x}:{:04x}",
        ids[0], ids[1], ids[2], ids[3]
    )
}

/// The table entry for exactly these four ids.
pub fn table_entry(ids: [u16; 4]) -> Option<&'static TargetCard> {
    targets().iter().find(|t| t.ids() == ids)
}

/// Listing of every GPU with its ids and table membership (no I2C traffic).
pub fn render_listing(gpus: &[GpuInfo]) -> String {
    let mut o = String::new();
    for g in gpus {
        match &g.pci {
            Ok(p) => {
                let ids = ids_of(p);
                let _ = writeln!(
                    o,
                    "  GPU #{}: {}  (rev {:02X})",
                    g.index,
                    fmt_ids(ids),
                    p.revision
                );
                match table_entry(ids) {
                    Some(t) => {
                        let _ = writeln!(
                            o,
                            "    in plugin match table: YES, {} ({})",
                            t.name,
                            if t.verified {
                                "verified on hardware"
                            } else {
                                "from OpenRGB, unverified"
                            }
                        );
                        let _ = writeln!(o, "    probe it:  gpu-ene-probe --pci {}", fmt_ids(ids));
                    }
                    None => {
                        let _ = writeln!(o, "    in plugin match table: no (not touched)");
                    }
                }
            }
            Err(e) => {
                let _ = writeln!(
                    o,
                    "  GPU #{}: PCI ids unavailable ({e}); not touched",
                    g.index
                );
            }
        }
    }
    o
}

/// GPUs that are present and have exactly `ids`, each with its table entry. Refuses (with an
/// explanation) when no present GPU has these ids, or when the ids are not in the plugin table.
pub fn select(
    gpus: &[GpuInfo],
    ids: [u16; 4],
) -> std::result::Result<Vec<(&GpuInfo, &'static TargetCard)>, String> {
    let present: Vec<&GpuInfo> = gpus
        .iter()
        .filter(|g| g.pci.as_ref().is_ok_and(|p| ids_of(p) == ids))
        .collect();
    if present.is_empty() {
        return Err(format!(
            "no GPU with ids {} is present; run without --pci to list them",
            fmt_ids(ids)
        ));
    }
    let Some(card) = table_entry(ids) else {
        return Err(format!(
            "GPU {} is present but not in the asus-ene-gpu match table; refusing to touch it",
            fmt_ids(ids)
        ));
    };
    Ok(present.into_iter().map(|g| (g, card)).collect())
}

/// `[[match]]` block for the plugin manifest.
pub fn match_block(ids: [u16; 4], name: &str, port: u8, address: u8, note: &str) -> String {
    let name = toml::Value::String(name.to_owned());
    format!(
        "# Verified on hardware{note}\n[[match]]\ndisplay_name = {name}\ntransport = \"i2c\"\nvid = 0x{:04X}\npid = 0x{:04X}\nsubsys_vid = 0x{:04X}\nsubsys_pid = 0x{:04X}\nport = {port}\naddress = 0x{address:02X}\n",
        ids[0], ids[1], ids[2], ids[3]
    )
}

/// Version / known-list / LED count and a ready-to-paste `[[match]]` block.
pub fn render_summary(report: &ProbeReport, ids: [u16; 4], card: Option<&TargetCard>) -> String {
    let mut o = String::from("  Summary:\n");
    let version = report.version.as_deref();
    let _ = writeln!(
        o,
        "    version string        : {}",
        version.map_or("(not read)".into(), |v| format!("{v:?}"))
    );
    let known = version.map(|v| KNOWN_GPU_VERSIONS.iter().any(|k| k.version == v));
    let _ = writeln!(
        o,
        "    in KNOWN_VERSIONS     : {}",
        match known {
            Some(true) => "yes (plugin will drive it)",
            Some(false) => "NO (plugin declines this card)",
            None => "(unknown)",
        }
    );
    let leds = report.config.map(|c| c[LED_COUNT_OFFSET]);
    let _ = writeln!(
        o,
        "    LED count (cfg 0x{LED_COUNT_OFFSET:02X}) : {}",
        leds.map_or("(not read)".into(), |n| n.to_string())
    );
    let ready =
        report.passed() && known == Some(true) && leds.is_some_and(|n| (1..=10).contains(&n));
    if ready {
        let name = card.map_or("GPU", |c| c.name.as_str());
        let (port, address) = card.map_or((1, 0x67), |c| (c.port, c.address));
        let note = format!(
            " (version {}, {} LEDs)",
            version.unwrap_or("?"),
            leds.unwrap_or(0)
        );
        let _ = writeln!(
            o,
            "    [[match]] block to submit (plugins/asus-ene-gpu/plugin.toml):\n"
        );
        for l in match_block(ids, name, port, address, &note).lines() {
            let _ = writeln!(o, "      {l}");
        }
    } else {
        let _ = writeln!(o, "    (nothing to submit: the probe did not pass with a known version and a plausible LED count)");
    }
    o
}

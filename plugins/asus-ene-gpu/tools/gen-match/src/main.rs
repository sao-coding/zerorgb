//! gen-match: regenerates the OpenRGB-derived `[[match]]` block of `plugins/asus-ene-gpu`.
//!
//!   gen-match <openrgb-checkout> <plugin-dir> [--check]
//!
//! Reads two files of an OpenRGB checkout (GPL-2.0-or-later, see the plugin's NOTICE):
//!   * `Controllers/ENESMBusController/ENESMBusControllerDetect.cpp` (REGISTER_I2C_PCI_DETECTOR lines)
//!   * `pci_ids/pci_ids.h` (the `#define` constants those lines refer to)
//!
//! It rewrites the text between the BEGIN/END markers in `<plugin-dir>/plugin.toml` and
//! `<plugin-dir>/README.md`. Hand-verified entries (above the markers) are never touched and are
//! skipped if OpenRGB lists the same four ids. Only NVIDIA (vendor 0x10DE) cards at address 0x67
//! are emitted: they are reached through NvAPI's GPU I2C port 1. AMD cards use ADL, a bus layer
//! zerorgb's i2c transport does not have, so they are listed on stdout as skipped.
//! With `--check` nothing is written and the exit code says whether the files are up to date.

mod toml_string;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;

const DETECT: &str = "Controllers/ENESMBusController/ENESMBusControllerDetect.cpp";
const PCI_IDS: &str = "pci_ids/pci_ids.h";
const TOML_BEGIN: &str = "# BEGIN gen-match (generated from OpenRGB, do not edit by hand)";
const TOML_END: &str = "# END gen-match";
const MD_BEGIN: &str = "<!-- BEGIN gen-match -->";
const MD_END: &str = "<!-- END gen-match -->";
const NVIDIA: u32 = 0x10DE;
const ADDRESS: u32 = 0x67;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub sub_vendor: u32,
    pub sub_device: u32,
    pub address: u32,
}

impl Entry {
    fn key(&self) -> (u32, u32, u32, u32) {
        (self.vendor, self.device, self.sub_vendor, self.sub_device)
    }
}

/// `#define NAME 0x1234` constants (value may itself be another constant).
pub fn parse_defines(text: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for line in text.lines() {
        let mut it = line.split_whitespace();
        if it.next() != Some("#define") {
            continue;
        }
        let (Some(name), Some(val)) = (it.next(), it.next()) else { continue };
        if name.contains('(') {
            continue;
        }
        m.insert(name.to_string(), val.to_string());
    }
    m
}

fn resolve(defs: &HashMap<String, String>, tok: &str) -> Option<u32> {
    let mut t = tok.trim();
    for _ in 0..8 {
        if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            return u32::from_str_radix(h, 16).ok();
        }
        t = defs.get(t)?;
    }
    None
}

/// All active `REGISTER_I2C_PCI_DETECTOR(name, func, ven, dev, subven, subdev, addr)` lines.
pub fn parse_registrations(detect: &str, defs: &HashMap<String, String>) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for line in detect.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix("REGISTER_I2C_PCI_DETECTOR(") else { continue };
        let q1 = rest.find('"').ok_or("missing name")?;
        let q2 = rest[q1 + 1..].find('"').ok_or("unterminated name")? + q1 + 1;
        let name = rest[q1 + 1..q2].trim().to_string();
        let args: Vec<&str> = rest[q2 + 1..].trim_start_matches(',').split(')').next().unwrap_or("").split(',').collect();
        if args.len() != 6 {
            return Err(format!("unexpected argument count in: {line}"));
        }
        let v = |i: usize| resolve(defs, args[i]).ok_or_else(|| format!("cannot resolve `{}` in: {line}", args[i].trim()));
        out.push(Entry {
            name,
            vendor: v(1)?,
            device: v(2)?,
            sub_vendor: v(3)?,
            sub_device: v(4)?,
            address: v(5)?,
        });
    }
    Ok(out)
}

/// Series label for the summary ("RTX 30", "RTX 40", "RTX 50", "other").
pub fn series(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let Some(i) = words.iter().position(|w| *w == "RTX") else { return "other".into() };
    for w in &words[i + 1..] {
        let digits: String = w.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() == 4 {
            return format!("RTX {}", &digits[..2]);
        }
    }
    "other".into()
}

/// Verified (hand-written) four-way ids already in plugin.toml above the BEGIN marker.
pub fn verified_keys(toml_text: &str) -> HashSet<(u32, u32, u32, u32)> {
    let head = toml_text.split(TOML_BEGIN).next().unwrap_or("");
    let (mut set, mut cur) = (HashSet::new(), [None::<u32>; 4]);
    for line in head.lines() {
        let line = line.trim();
        if line == "[[match]]" {
            cur = [None; 4];
            continue;
        }
        for (i, key) in ["vid", "pid", "subsys_vid", "subsys_pid"].iter().enumerate() {
            if let Some(v) = line.strip_prefix(key).and_then(|r| r.trim_start().strip_prefix('=')) {
                cur[i] = resolve(&HashMap::new(), v.split('#').next().unwrap_or("").trim());
            }
        }
        if let [Some(a), Some(b), Some(c), Some(d)] = cur {
            set.insert((a, b, c, d));
        }
    }
    set
}

fn splice(text: &str, begin: &str, end: &str, body: &str) -> Result<String, String> {
    let b = text.find(begin).ok_or(format!("marker `{begin}` not found"))?;
    let e = text.find(end).ok_or(format!("marker `{end}` not found"))?;
    if e < b {
        return Err("END before BEGIN".into());
    }
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let body = body.replace('\n', nl);
    Ok(format!("{}{nl}{body}{nl}{}", &text[..b + begin.len()], &text[e..]))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check = args.iter().any(|a| a == "--check");
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if pos.len() != 2 {
        eprintln!("usage: gen-match <openrgb-checkout> <plugin-dir> [--check]");
        std::process::exit(2);
    }
    if let Err(e) = run(Path::new(pos[0]), Path::new(pos[1]), check) {
        eprintln!("gen-match: {e}");
        std::process::exit(1);
    }
}

fn run(orgb: &Path, plugin: &Path, check: bool) -> Result<(), String> {
    let rd = |p: &Path| fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let detect = rd(&orgb.join(DETECT))?;
    let pci = rd(&orgb.join(PCI_IDS))?;
    for (n, t) in [(DETECT, &detect), (PCI_IDS, &pci)] {
        if !t.contains("SPDX-License-Identifier: GPL-2.0-or-later") {
            return Err(format!("{n}: no `GPL-2.0-or-later` SPDX header, refusing to use it"));
        }
    }
    let defs = parse_defines(&pci);
    let entries = parse_registrations(&detect, &defs)?;
    let toml_path = plugin.join("plugin.toml");
    let toml_text = rd(&toml_path)?;
    let verified = verified_keys(&toml_text);

    let mut seen = HashSet::new();
    let (mut keep, mut amd, mut other, mut dup, mut already) = (Vec::new(), Vec::new(), Vec::new(), 0, 0);
    for e in entries {
        if e.vendor != NVIDIA {
            if e.vendor == 0x1002 { amd.push(e) } else { other.push(e) }
            continue;
        }
        if e.address != ADDRESS {
            other.push(e);
            continue;
        }
        if verified.contains(&e.key()) {
            already += 1;
            continue;
        }
        if !seen.insert(e.key()) {
            dup += 1;
            continue;
        }
        keep.push(e);
    }

    let mut t = String::new();
    for e in &keep {
        t += &format!(
            "\n[[match]]\ndisplay_name = {}\ntransport = \"i2c\"\nvid = 0x{:04X}\npid = 0x{:04X}\nsubsys_vid = 0x{:04X}\nsubsys_pid = 0x{:04X}\nport = 1\naddress = 0x{:02X}\n",
            toml_string::toml_str(&e.name), e.vendor, e.device, e.sub_vendor, e.sub_device, e.address
        );
    }
    let mut md = String::from("| Card (OpenRGB name) | PCI | Subsystem |\n|---|---|---|\n");
    for e in &keep {
        md += &format!("| {} | `{:04X}:{:04X}` | `{:04X}:{:04X}` |\n", e.name, e.vendor, e.device, e.sub_vendor, e.sub_device);
    }
    let toml_new = splice(&toml_text, TOML_BEGIN, TOML_END, t.trim_end_matches('\n'))?;
    let md_path = plugin.join("README.md");
    let md_new = splice(&rd(&md_path)?, MD_BEGIN, MD_END, md.trim_end_matches('\n'))?;

    let mut by_series: BTreeMap<String, usize> = BTreeMap::new();
    for e in &keep {
        *by_series.entry(series(&e.name)).or_default() += 1;
    }
    println!("emitted {} NVIDIA entries ({} already hand-verified, {} duplicate id sets dropped)", keep.len(), already, dup);
    for (s, n) in &by_series {
        println!("  {s}: {n}");
    }
    println!("skipped {} AMD (ADL I2C, no zerorgb transport):", amd.len());
    for e in &amd {
        println!("  {:04X}:{:04X} sub {:04X}:{:04X} {}", e.vendor, e.device, e.sub_vendor, e.sub_device, e.name);
    }
    if !other.is_empty() {
        println!("skipped {} other (vendor/address not supported):", other.len());
        for e in &other {
            println!("  {:04X}:{:04X} @0x{:02X} {}", e.vendor, e.device, e.address, e.name);
        }
    }
    if check {
        let ok = fs::read_to_string(&toml_path).map_err(|e| e.to_string())? == toml_new
            && fs::read_to_string(&md_path).map_err(|e| e.to_string())? == md_new;
        if !ok {
            return Err("plugin.toml / README.md are out of date; re-run without --check".into());
        }
        println!("up to date");
    } else {
        fs::write(&toml_path, toml_new).map_err(|e| e.to_string())?;
        fs::write(&md_path, md_new).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_resolves() {
        let defs = parse_defines("#define NVIDIA_VEN 0x10DE\n#define A 0x1\n#define B A\n#define F(x) x\n");
        assert_eq!(resolve(&defs, "B"), Some(1));
        assert!(!defs.contains_key("F(x)"));
        let det = "REGISTER_I2C_PCI_DETECTOR(\"ASUS TUF GeForce RTX 5070 Gaming OC \", DetectX,   NVIDIA_VEN,     A, NVIDIA_VEN, B, 0x67);\n// REGISTER_I2C_PCI_DETECTOR(\"no\", X, A, A, A, A, 0x67);\n";
        let e = parse_registrations(det, &defs).unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].name, "ASUS TUF GeForce RTX 5070 Gaming OC");
        assert_eq!(e[0].key(), (0x10DE, 1, 0x10DE, 1));
        assert_eq!(series(&e[0].name), "RTX 50");
    }

    #[test]
    fn unresolved_constant_is_an_error() {
        let defs = HashMap::new();
        assert!(parse_registrations("REGISTER_I2C_PCI_DETECTOR(\"n\", f, X, Y, Z, W, 0x67);", &defs).is_err());
    }

    #[test]
    fn verified_entries_are_read_from_above_the_marker() {
        let t = format!("[[match]]\nvid = 0x10DE\npid = 0x2C05\nsubsys_vid = 0x1043\nsubsys_pid = 0x8A37\n{TOML_BEGIN}\n[[match]]\nvid = 1\npid = 2\nsubsys_vid = 3\nsubsys_pid = 4\n{TOML_END}\n");
        let v = verified_keys(&t);
        assert_eq!(v.len(), 1);
        assert!(v.contains(&(0x10DE, 0x2C05, 0x1043, 0x8A37)));
    }

    #[test]
    fn splice_replaces_between_markers() {
        let out = splice("a\nBEGIN\nold\nEND\nz\n", "BEGIN", "END", "new").unwrap();
        assert_eq!(out, "a\nBEGIN\nnew\nEND\nz\n");
    }
}

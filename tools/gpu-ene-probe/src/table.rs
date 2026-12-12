//! The plugin's `[[match]]` table, embedded at build time from `plugins/asus-ene-gpu/plugin.toml`
//! (single source of truth for which GPUs this tool may touch).

use std::sync::OnceLock;

use crate::TargetCard;

const PLUGIN_TOML: &str = include_str!("../../../plugins/asus-ene-gpu/plugin.toml");

/// `0x10DE` (hex) or plain decimal, with an optional trailing `# comment`.
fn parse_num(v: &str) -> Option<u32> {
    let v = v.split('#').next()?.trim();
    match v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => v.parse().ok(),
    }
}

/// Card name from the comment line directly above a `[[match]]` line: the generator writes
/// `# NAME (OpenRGB)`, hand-verified entries `# NAME -- verified on hardware`.
fn name_from_comment(c: &str) -> (String, bool) {
    let c = c.trim_start_matches('#').trim();
    if let Some(n) = c.strip_suffix("-- verified on hardware") {
        return (n.trim().to_string(), true);
    }
    (
        c.strip_suffix("(OpenRGB)").unwrap_or(c).trim().to_string(),
        false,
    )
}

/// Parse every `[[match]]` block of an asus-ene-gpu `plugin.toml`.
pub fn parse_table(text: &str) -> Result<Vec<TargetCard>, String> {
    #[derive(Default)]
    struct Cur {
        name: (String, bool),
        v: [Option<u32>; 6],
    }
    fn finish(cur: Cur, out: &mut Vec<TargetCard>) -> Result<(), String> {
        let [Some(vid), Some(pid), Some(sv), Some(sp), Some(port), Some(addr)] = cur.v else {
            return Err(format!("incomplete [[match]] block for {:?}", cur.name.0));
        };
        out.push(TargetCard {
            vendor: vid as u16,
            device: pid as u16,
            subsys_vendor: sv as u16,
            subsys_device: sp as u16,
            name: cur.name.0,
            verified: cur.name.1,
            port: port as u8,
            address: addr as u8,
        });
        Ok(())
    }
    const KEYS: [&str; 6] = ["vid", "pid", "subsys_vid", "subsys_pid", "port", "address"];
    let mut out = Vec::new();
    let mut cur: Option<Cur> = None;
    let mut comment: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if line == "[[match]]" {
            if let Some(c) = cur.take() {
                finish(c, &mut out)?;
            }
            cur = Some(Cur {
                name: comment
                    .take()
                    .map(|c| name_from_comment(&c))
                    .unwrap_or_default(),
                ..Default::default()
            });
            continue;
        }
        if line.starts_with('#') {
            comment = Some(line.to_string());
            continue;
        }
        comment = None;
        if let (Some(c), Some((k, v))) = (cur.as_mut(), line.split_once('=')) {
            if let Some(i) = KEYS.iter().position(|key| *key == k.trim()) {
                c.v[i] = Some(parse_num(v).ok_or_else(|| format!("bad number in `{line}`"))?);
            }
        }
    }
    if let Some(c) = cur {
        finish(c, &mut out)?;
    }
    Ok(out)
}

/// The embedded plugin table. Panics only if the checked-in plugin.toml is malformed
/// (a unit test parses it).
pub fn targets() -> &'static [TargetCard] {
    static T: OnceLock<Vec<TargetCard>> = OnceLock::new();
    T.get_or_init(|| {
        parse_table(PLUGIN_TOML).expect("plugins/asus-ene-gpu/plugin.toml [[match]] table")
    })
}

/// `KNOWN_VERSIONS` of the plugin's main.luau, for the equality test.
pub fn plugin_known_versions() -> Vec<String> {
    const SRC: &str = include_str!("../../../plugins/asus-ene-gpu/main.luau");
    let start = SRC
        .find("local KNOWN_VERSIONS = {")
        .expect("KNOWN_VERSIONS table")
        + 1;
    let body = &SRC[start..start + SRC[start..].find("\n}").expect("end of table")];
    body.lines()
        .filter_map(|l| l.split('"').nth(1).map(str::to_string))
        .collect()
}

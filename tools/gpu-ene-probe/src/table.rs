//! The plugin's `[[match]]` table, embedded at build time from `plugins/asus-ene-gpu/plugin.toml`
//! (single source of truth for which GPUs this tool may touch).

use std::sync::OnceLock;

use crate::TargetCard;

const PLUGIN_TOML: &str = include_str!("../../../plugins/asus-ene-gpu/plugin.toml");

/// Parse every [[match]] block of the ASUS GPU plugin manifest.
pub fn parse_table(text: &str) -> Result<Vec<TargetCard>, String> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        #[serde(rename = "match")]
        cards: Vec<toml::Spanned<TargetCard>>,
    }

    let manifest: Manifest = toml::from_str(text).map_err(|e| e.to_string())?;
    Ok(manifest
        .cards
        .into_iter()
        .map(|entry| {
            // TOML omits comments. Check the last nonblank line before this table.
            let before = &text[..entry.span().start];
            let mut card = entry.into_inner();
            card.verified = before
                .trim_end()
                .lines()
                .next_back()
                .is_some_and(|line| line.trim_start().starts_with("# Verified on hardware"));
            card
        })
        .collect())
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

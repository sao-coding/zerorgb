//! Tray menu labels. Built-in strings for the bundled languages; a user locale file
//! (`<config dir>/locales/<tag>.json`, keys `tray.open` / `tray.profiles` / `tray.noProfiles` /
//! `tray.quit`, flat or nested) wins.

use std::path::Path;

use serde_json::Value;
use zerorgb_core::AppPaths;

struct BuiltinTray {
    tag: &'static str,
    open: &'static str,
    profiles: &'static str,
    no_profiles: &'static str,
    quit: &'static str,
}

const BUILTIN: &[BuiltinTray] = &[
    BuiltinTray {
        tag: "zh-TW",
        open: "開啟 zerorgb",
        profiles: "情境",
        no_profiles: "尚無已儲存的情境",
        quit: "結束",
    },
    BuiltinTray {
        tag: "zh-CN",
        open: "打开 zerorgb",
        profiles: "场景",
        no_profiles: "暂无已保存的场景",
        quit: "退出",
    },
    BuiltinTray {
        tag: "ja",
        open: "zerorgb を開く",
        profiles: "プロファイル",
        no_profiles: "保存済みのプロファイルはありません",
        quit: "終了",
    },
    BuiltinTray {
        tag: "en",
        open: "Open zerorgb",
        profiles: "Profiles",
        no_profiles: "No saved profiles",
        quit: "Quit",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLabels {
    pub open: String,
    pub profiles: String,
    pub no_profiles: String,
    pub quit: String,
}

#[derive(Clone, Copy)]
enum TrayKey {
    Open,
    Profiles,
    NoProfiles,
    Quit,
}

impl TrayKey {
    fn json_key(self) -> &'static str {
        match self {
            Self::Open => "tray.open",
            Self::Profiles => "tray.profiles",
            Self::NoProfiles => "tray.noProfiles",
            Self::Quit => "tray.quit",
        }
    }

    fn pick(self, b: &BuiltinTray) -> &'static str {
        match self {
            Self::Open => b.open,
            Self::Profiles => b.profiles,
            Self::NoProfiles => b.no_profiles,
            Self::Quit => b.quit,
        }
    }
}

/// Fallback chain: tag -> base language (`zh-TW` -> `zh`) -> `en`.
fn chain(tag: &str) -> Vec<String> {
    let mut out = vec![tag.to_owned()];
    if let Some(base) = tag.split(['-', '_']).next() {
        if base != tag {
            out.push(base.to_owned());
        }
    }
    if !out.iter().any(|t| t == "en") {
        out.push("en".into());
    }
    out
}

fn lookup(v: &Value, key: &str) -> Option<String> {
    if let Some(s) = v.get(key).and_then(Value::as_str) {
        return Some(s.to_owned());
    }
    key.split('.')
        .try_fold(v, |cur, part| cur.get(part))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn user_file(tag: &str, locales_dir: Option<&Path>) -> Option<Value> {
    let dir = locales_dir?;
    if !crate::i18n::valid_tag(tag) {
        return None;
    }
    let path = dir.join(format!("{tag}.json"));
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn builtin(tag: &str, key: TrayKey) -> Option<String> {
    BUILTIN
        .iter()
        .find(|b| b.tag.eq_ignore_ascii_case(tag))
        .or_else(|| {
            // `zh` alone: prefer Traditional, matching the app's source language.
            (tag == "zh").then(|| &BUILTIN[0])
        })
        .map(|b| key.pick(b).to_owned())
}

fn resolve(tag: &str, key: TrayKey, locales_dir: Option<&Path>) -> String {
    let json_key = key.json_key();
    for t in chain(tag) {
        if let Some(s) = user_file(&t, locales_dir).and_then(|v| lookup(&v, json_key)) {
            return s;
        }
        if let Some(s) = builtin(&t, key) {
            return s;
        }
    }
    unreachable!("en is always in the chain")
}

/// Resolve tray labels for `tag` (`None` = `"en"`), checking `<locales_dir>/<tag>.json` first.
pub fn labels_in(tag: Option<&str>, locales_dir: Option<&Path>) -> TrayLabels {
    let tag = tag.unwrap_or("en");
    TrayLabels {
        open: resolve(tag, TrayKey::Open, locales_dir),
        profiles: resolve(tag, TrayKey::Profiles, locales_dir),
        no_profiles: resolve(tag, TrayKey::NoProfiles, locales_dir),
        quit: resolve(tag, TrayKey::Quit, locales_dir),
    }
}

/// Resolve tray labels for `tag` (`None` = `"en"`) using the default user locales directory.
pub fn labels(tag: Option<&str>) -> TrayLabels {
    let dir = AppPaths::default_for_user().locales_dir;
    labels_in(tag, Some(&dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_through_chain() {
        assert_eq!(builtin("zh-TW", TrayKey::Quit).as_deref(), Some("結束"));
        assert_eq!(
            builtin("zh-TW", TrayKey::Profiles).as_deref(),
            Some("情境")
        );
        assert_eq!(chain("pt-BR"), vec!["pt-BR", "pt", "en"]);
        let l = labels_in(Some("xx-YY"), None);
        assert_ne!(l.open, "");
        assert_eq!(l.profiles, "Profiles");
        assert_eq!(l.no_profiles, "No saved profiles");
    }

    #[test]
    fn nested_and_flat_keys() {
        let flat = serde_json::json!({"tray.open": "A"});
        let nested = serde_json::json!({"tray": {"open": "B"}});
        assert_eq!(lookup(&flat, "tray.open").as_deref(), Some("A"));
        assert_eq!(lookup(&nested, "tray.open").as_deref(), Some("B"));
    }

    #[test]
    fn user_locale_file_overrides_builtin() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("fr.json"),
            r#"{"tray":{"open":"Ouvrir zerorgb","profiles":"Profils","noProfiles":"Aucun profil","quit":"Quitter"}}"#,
        )
        .unwrap();
        let l = labels_in(Some("fr-FR"), Some(dir.path()));
        assert_eq!(l.open, "Ouvrir zerorgb");
        assert_eq!(l.profiles, "Profils");
        assert_eq!(l.no_profiles, "Aucun profil");
        assert_eq!(l.quit, "Quitter");
    }
}

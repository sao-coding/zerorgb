//! Generic effect parameters: the schema an effect publishes ([`ParamSpec`]) and the values a
//! lighting mode stores (`EffectParams::values`).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Text per locale (`en`, `zh-TW`, `zh-CN`, ...). Readers fall back to `en`.
pub type Localized = BTreeMap<String, String>;

/// Stored values of generic parameters, keyed by [`ParamSpec::key`].
pub type ParamValues = BTreeMap<String, serde_json::Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    /// Number in `min..=max` stepping by `step`.
    Slider,
    /// Two numbers `[low, high]` within `min..=max`.
    Range,
    Toggle,
    /// One of `options` (the stored value is the option's `value`).
    Select,
    /// One color, stored as `"#rrggbb"`.
    Color,
    /// A list of colors (`"#rrggbb"`), `min_count..=max_count` long.
    Colors,
    /// A monitor id of the screen source (`null` = primary). Choices come from `Query::Sources`.
    Display,
    /// A capture rectangle `{x, y, w, h}` in pixels of the chosen monitor; `w == 0` = whole screen.
    Rect,
    /// An audio device id (`null` = default output). Choices come from `Query::Sources`.
    AudioSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamOption {
    pub value: serde_json::Value,
    pub label: Localized,
}

/// Show this parameter only while another parameter equals `equals`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamDependency {
    pub key: String,
    pub equals: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamSpec {
    pub key: String,
    pub kind: ParamKind,
    pub label: Localized,
    /// Section header; parameters of one group are adjacent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Localized>,
    pub default: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ParamOption>,
    /// `Colors`: fewest / most entries (equal when the count is fixed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<ParamDependency>,
}

/// Extra descriptor data of a plugin effect.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct EffectMeta {
    /// Plugin id that provides the effect.
    pub plugin: String,
    pub names: Localized,
    pub descriptions: Localized,
    pub categories: Localized,
    /// Icon name (lucide) suggested by the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Built-in effect ids this effect supersedes; they are hidden from lists while it is loaded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
    pub params: Vec<ParamSpec>,
}

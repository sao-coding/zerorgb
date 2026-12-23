use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zerorgb_api::DeviceSnapshot;
use zerorgb_core::color_correction::ColorCorrection;
use zerorgb_core::device::DeviceId;
use zerorgb_core::display::DisplayState;
use zerorgb_core::fan::FanPolicy;
use zerorgb_core::lighting::{LightingMode, ZoneFlip};
use zerorgb_core::settings::DeviceSettings;

pub const PROFILE_FORMAT: &str = "zerorgb.profile";
pub const CONFIG_FORMAT: &str = "zerorgb.config";
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceProfile {
    pub device: DeviceId,
    /// Lighting mode per zone id.
    #[serde(default)]
    pub lighting: BTreeMap<String, LightingMode>,
    #[serde(default)]
    pub fans: BTreeMap<String, FanPolicy>,
    #[serde(default)]
    pub displays: BTreeMap<String, DisplayState>,
    #[serde(default)]
    pub settings: DeviceSettings,
    #[serde(default, skip_serializing_if = "ColorCorrection::is_identity")]
    pub color_correction: ColorCorrection,
    #[serde(default, skip_serializing_if = "ZoneFlip::is_identity")]
    pub flip: ZoneFlip,
}

impl DeviceProfile {
    pub fn from_snapshot(d: &DeviceSnapshot) -> Self {
        Self {
            device: d.info.id.clone(),
            lighting: d
                .lighting
                .iter()
                .map(|(k, v)| (k.clone(), v.mode.clone()))
                .collect(),
            fans: d
                .fans
                .iter()
                .map(|(k, v)| (k.clone(), v.policy.clone()))
                .collect(),
            displays: d
                .displays
                .iter()
                .map(|(k, v)| (k.clone(), v.state.clone()))
                .collect(),
            settings: d.settings.clone(),
            color_correction: d.color_correction,
            flip: d.flip,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub name: String,
    /// Unix milliseconds.
    pub updated_at: u64,
    pub devices: Vec<DeviceProfile>,
}

impl Profile {
    pub fn validate(&self) -> Result<(), String> {
        if self.format != PROFILE_FORMAT {
            return Err(format!("not a zerorgb profile (format {:?})", self.format));
        }
        if self.version != VERSION {
            return Err(format!("unsupported profile version {}", self.version));
        }
        Ok(())
    }
    pub fn meta(&self) -> ProfileMeta {
        ProfileMeta {
            id: self.id.clone(),
            name: self.name.clone(),
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileMeta {
    pub id: String,
    pub name: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoProfileRule {
    pub exe: String,
    pub profile_id: String,
}

/// The first-run guide: the step to resume at and whether it was finished or skipped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Onboarding {
    pub completed: bool,
    pub step: OnboardingStep,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStep {
    #[default]
    Detect,
    Plugins,
    Finish,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigFile {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub active_profile: Option<String>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    /// UI language tag chosen by the user (absent in files written before i18n).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    /// External MQTT device configuration (password stored in Windows Credential Manager).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mqtt: Option<zerorgb_mqtt::MqttConfig>,
    /// Local HTTP API settings (the token lives in Windows Credential Manager).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_api: Option<zerorgb_http::HttpConfig>,
    /// Only used when Credential Manager is unavailable; never exported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_token: Option<String>,
    /// OpenRGB SDK compatible server settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openrgb: Option<zerorgb_openrgb::OpenRgbConfig>,
    /// Colours the user saved in the colour picker (`#rrggbb`, at most 16). Never exported.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_colors: Vec<String>,
    /// Recently used colours, newest first (`#rrggbb`, at most 8). Never exported.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_colors: Vec<String>,
    /// Foreground-executable to profile auto-switch rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_profile_rules: Vec<AutoProfileRule>,
    /// Turn off all lighting when the display turns off, and restore when it turns back on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off_on_display_sleep: bool,
    /// Automatically relaunch with administrator privileges on startup.
    #[serde(default, skip_serializing_if = "is_false")]
    pub run_as_admin: bool,
    /// App update version skipped by the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_update_version: Option<String>,
    /// One-time migration marker for auto-saving into the active profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles_autosave: Option<u32>,
    /// First-run guide state. Filled on load: pending on a fresh install, completed otherwise.
    /// Never imported from another config file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onboarding: Option<Onboarding>,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if requires &T"
)]
fn is_false(b: &bool) -> bool {
    !*b
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self {
            format: CONFIG_FORMAT.into(),
            version: VERSION,
            active_profile: None,
            profiles: vec![],
            locale: None,
            mqtt: None,
            http_api: None,
            http_token: None,
            openrgb: None,
            saved_colors: vec![],
            recent_colors: vec![],
            auto_profile_rules: vec![],
            off_on_display_sleep: false,
            run_as_admin: false,
            skipped_update_version: None,
            profiles_autosave: None,
            onboarding: None,
        }
    }
}

impl ConfigFile {
    pub fn validate(&self) -> Result<(), String> {
        if self.format != CONFIG_FORMAT {
            return Err(format!("not a zerorgb config (format {:?})", self.format));
        }
        if self.version != VERSION {
            return Err(format!("unsupported config version {}", self.version));
        }
        self.profiles.iter().try_for_each(Profile::validate)
    }
}

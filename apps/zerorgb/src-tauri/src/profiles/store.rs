//! Persistence (`config.json`, atomic writes), import and export.
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use super::types::{
    AutoProfileRule, ConfigFile, DeviceProfile, Onboarding, Profile, ProfileMeta, PROFILE_FORMAT,
    VERSION,
};
use crate::error::{internal_key, invalid_key, not_found_key, Result};

pub const DEFAULT_PROFILE_ID: &str = "p_default";
pub const DEFAULT_PROFILE_NAME: &str = "Default";
pub const PROFILES_AUTOSAVE_VERSION: u32 = 1;

/// Payload of the `zerorgb://profiles` event.
#[derive(Debug, Clone, Serialize)]
pub struct ProfilesChanged {
    pub active: Option<String>,
    pub profiles: Vec<ProfileMeta>,
}

pub struct ProfileStore {
    path: Option<PathBuf>,
    cfg: Mutex<ConfigFile>,
    needs_seed_from_live: AtomicBool,
    dirty: AtomicBool,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn new_id(taken: &dyn Fn(&str) -> bool) -> String {
    let mut n = now_ms();
    loop {
        let id = format!("p{n:x}");
        if !taken(&id) {
            return id;
        }
        n += 1;
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| {
            internal_key(
                "errors.config.ioFailed",
                format!("create {}: {e}", dir.display()),
            )
            .with_param("detail", e.to_string())
        })?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| {
        internal_key(
            "errors.config.ioFailed",
            format!("write {}: {e}", tmp.display()),
        )
        .with_param("detail", e.to_string())
    })?;
    std::fs::rename(&tmp, path).map_err(|e| {
        internal_key(
            "errors.config.ioFailed",
            format!("rename to {}: {e}", path.display()),
        )
        .with_param("detail", e.to_string())
    })
}

fn to_json<T: Serialize>(v: &T) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(v).map_err(|e| {
        internal_key("errors.config.ioFailed", e.to_string()).with_param("detail", e.to_string())
    })
}

fn read_cfg(p: &Path) -> Option<ConfigFile> {
    let bytes = std::fs::read(p).ok()?;
    match serde_json::from_slice::<ConfigFile>(&bytes)
        .map_err(|e| e.to_string())
        .and_then(|c| c.validate().map(|()| c))
    {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::error!("invalid {}: {e}", p.display());
            let _ = std::fs::copy(p, p.with_extension("json.bad"));
            None
        }
    }
}

fn ensure_default(cfg: &mut ConfigFile) -> (bool, bool) {
    let mut created = false;
    let mut changed = false;
    if !cfg.profiles.iter().any(|p| p.id == DEFAULT_PROFILE_ID) {
        cfg.profiles.insert(
            0,
            Profile {
                format: PROFILE_FORMAT.into(),
                version: VERSION,
                id: DEFAULT_PROFILE_ID.into(),
                name: DEFAULT_PROFILE_NAME.into(),
                updated_at: now_ms(),
                devices: vec![],
            },
        );
        created = true;
        changed = true;
    }
    let active_valid = cfg
        .active_profile
        .as_deref()
        .is_some_and(|id| cfg.profiles.iter().any(|p| p.id == id));
    if !active_valid {
        cfg.active_profile = Some(DEFAULT_PROFILE_ID.into());
        changed = true;
    }
    (created, changed)
}

impl ProfileStore {
    /// Load `config.json`; a missing or broken file yields a config with the built-in Default
    /// profile (broken files are kept aside as `config.json.bad`).
    pub fn load(path: Option<PathBuf>) -> Self {
        let existed = path.as_deref().is_some_and(Path::exists);
        let mut cfg = path.as_deref().and_then(read_cfg).unwrap_or_default();
        let (_created_default, mut changed) = ensure_default(&mut cfg);
        // A config file written before the guide existed belongs to an upgrading user.
        if cfg.onboarding.is_none() {
            cfg.onboarding = Some(Onboarding {
                completed: existed,
                ..Onboarding::default()
            });
            changed = true;
        }
        let needs_seed = cfg.profiles_autosave != Some(PROFILES_AUTOSAVE_VERSION);
        let store = Self {
            path,
            cfg: Mutex::new(cfg),
            needs_seed_from_live: AtomicBool::new(needs_seed),
            dirty: AtomicBool::new(false),
        };
        if changed && existed {
            let c = store.lock();
            let _ = store.persist(&c);
        }
        store
    }

    pub fn needs_seed_from_live(&self) -> bool {
        self.needs_seed_from_live.load(Ordering::Acquire)
    }

    pub fn clear_seed_from_live(&self) {
        self.needs_seed_from_live.store(false, Ordering::Release);
    }

    /// Merge live device states into the active profile (live devices overwrite, absent devices
    /// stay) and set the one-time `profiles_autosave` marker.
    pub fn seed_active_from_live(&self, devices: Vec<DeviceProfile>) -> Result<()> {
        let mut c = self.lock();
        let active_id = c
            .active_profile
            .clone()
            .unwrap_or_else(|| DEFAULT_PROFILE_ID.to_owned());
        if let Some(p) = c.profiles.iter_mut().find(|p| p.id == active_id) {
            for dp in devices {
                if let Some(existing) = p.devices.iter_mut().find(|d| d.device == dp.device) {
                    *existing = dp;
                } else {
                    p.devices.push(dp);
                }
            }
            p.updated_at = now_ms();
        }
        c.profiles_autosave = Some(PROFILES_AUTOSAVE_VERSION);
        self.persist(&c)
    }

    pub fn has_device(&self, profile_id: &str, device_id: &zerorgb_core::device::DeviceId) -> bool {
        self.lock()
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .is_some_and(|p| p.devices.iter().any(|d| &d.device == device_id))
    }

    /// Update a device in-memory without writing `config.json` yet; call `flush()` after debounce.
    pub fn upsert_device_deferred(&self, profile_id: &str, dp: DeviceProfile) -> bool {
        let mut c = self.lock();
        let Some(p) = c.profiles.iter_mut().find(|p| p.id == profile_id) else {
            return false;
        };
        if let Some(existing) = p.devices.iter_mut().find(|d| d.device == dp.device) {
            if *existing == dp {
                return false;
            }
            *existing = dp;
        } else {
            p.devices.push(dp);
        }
        p.updated_at = now_ms();
        self.dirty.store(true, Ordering::Release);
        true
    }

    /// Persist `config.json` atomically if any deferred auto-save is pending.
    pub fn flush(&self) -> Result<()> {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let c = self.lock();
        self.persist(&c)
    }

    pub fn upsert_device(&self, profile_id: &str, dp: DeviceProfile) -> Result<bool> {
        if !self.upsert_device_deferred(profile_id, dp) {
            return Ok(false);
        }
        self.flush()?;
        Ok(true)
    }

    fn lock(&self) -> MutexGuard<'_, ConfigFile> {
        self.cfg
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn persist(&self, cfg: &ConfigFile) -> Result<()> {
        match &self.path {
            Some(p) => write_atomic(p, &to_json(cfg)?),
            None => Ok(()),
        }
    }

    pub fn list(&self) -> Vec<ProfileMeta> {
        self.lock().profiles.iter().map(Profile::meta).collect()
    }
    pub fn active(&self) -> Option<String> {
        self.lock().active_profile.clone()
    }
    pub fn locale(&self) -> Option<String> {
        self.lock().locale.clone()
    }
    pub fn set_locale(&self, locale: Option<String>) -> Result<()> {
        let mut c = self.lock();
        c.locale = locale;
        self.persist(&c)
    }
    pub fn onboarding(&self) -> Onboarding {
        self.lock().onboarding.unwrap_or_default()
    }
    pub fn set_onboarding(&self, onboarding: Onboarding) -> Result<()> {
        let mut c = self.lock();
        c.onboarding = Some(onboarding);
        self.persist(&c)
    }
    /// Always off where it means nothing: a config from Windows may have it set.
    pub fn run_as_admin(&self) -> bool {
        crate::platform::CAPABILITIES.elevation && self.lock().run_as_admin
    }
    pub fn set_run_as_admin(&self, enabled: bool) -> Result<()> {
        let mut c = self.lock();
        c.run_as_admin = enabled;
        self.persist(&c)
    }
    pub fn skipped_update_version(&self) -> Option<String> {
        self.lock().skipped_update_version.clone()
    }
    pub fn set_skipped_update_version(&self, version: Option<String>) -> Result<()> {
        let mut c = self.lock();
        c.skipped_update_version = version;
        self.persist(&c)
    }
    /// Saved and recent picker colours.
    pub fn colors(&self) -> (Vec<String>, Vec<String>) {
        let c = self.lock();
        (c.saved_colors.clone(), c.recent_colors.clone())
    }
    /// Replace the picker colours (invalid entries dropped, lists capped).
    pub fn set_colors(&self, saved: &[String], recent: &[String]) -> Result<()> {
        let mut c = self.lock();
        c.saved_colors = clean_colors(saved, MAX_SAVED_COLORS);
        c.recent_colors = clean_colors(recent, MAX_RECENT_COLORS);
        self.persist(&c)
    }
    pub fn auto_profile_config(&self) -> (Vec<AutoProfileRule>, bool) {
        let c = self.lock();
        (c.auto_profile_rules.clone(), c.off_on_display_sleep)
    }
    pub fn set_auto_profile_config(
        &self,
        rules: &[AutoProfileRule],
        off_on_display_sleep: bool,
    ) -> Result<(Vec<AutoProfileRule>, bool)> {
        let mut c = self.lock();
        c.auto_profile_rules = clean_auto_rules(rules);
        c.off_on_display_sleep = off_on_display_sleep;
        let out = (c.auto_profile_rules.clone(), c.off_on_display_sleep);
        self.persist(&c)?;
        Ok(out)
    }
    pub fn mqtt_config(&self) -> zerorgb_mqtt::MqttConfig {
        let mut cfg = self.lock().mqtt.clone().unwrap_or_default().migrated();
        if cfg.password.is_none() && self.path.is_some() {
            cfg.password = crate::mqtt::load_password();
        }
        if cfg.builtin.password.is_none() && self.path.is_some() {
            cfg.builtin.password = crate::mqtt::load_builtin_password();
        }
        cfg
    }
    pub fn set_mqtt_config(&self, cfg: &zerorgb_mqtt::MqttConfig) -> Result<()> {
        let mut persisted = cfg.clone();
        if self.path.is_some() && crate::mqtt::save_password(persisted.password.as_deref()) {
            persisted.password = None;
        }
        if self.path.is_some()
            && crate::mqtt::save_builtin_password(persisted.builtin.password.as_deref())
        {
            persisted.builtin.password = None;
        }
        let mut c = self.lock();
        c.mqtt = Some(persisted);
        self.persist(&c)
    }
    pub fn http_config(&self) -> zerorgb_http::HttpConfig {
        self.lock().http_api.clone().unwrap_or_default()
    }
    pub fn set_http_config(&self, cfg: &zerorgb_http::HttpConfig) -> Result<()> {
        let mut c = self.lock();
        c.http_api = Some(cfg.clone());
        self.persist(&c)
    }
    /// The API bearer token, if one exists.
    pub fn http_token(&self) -> Option<String> {
        if self.path.is_some() {
            if let Some(t) = crate::http_api::load_token() {
                return Some(t);
            }
        }
        self.lock().http_token.clone().filter(|t| !t.is_empty())
    }
    /// Store a new token (Credential Manager first, `config.json` only as a fallback).
    pub fn set_http_token(&self, token: &str) -> Result<()> {
        let in_keyring = self.path.is_some() && crate::http_api::save_token(Some(token));
        let mut c = self.lock();
        c.http_token = if in_keyring {
            None
        } else {
            Some(token.to_owned())
        };
        self.persist(&c)
    }
    /// The existing token, or a freshly generated one.
    pub fn ensure_http_token(&self) -> Result<String> {
        if let Some(t) = self.http_token() {
            return Ok(t);
        }
        let t = zerorgb_http::generate_token();
        self.set_http_token(&t)?;
        Ok(t)
    }
    pub fn openrgb_config(&self) -> zerorgb_openrgb::OpenRgbConfig {
        self.lock().openrgb.clone().unwrap_or_default()
    }
    pub fn set_openrgb_config(&self, cfg: &zerorgb_openrgb::OpenRgbConfig) -> Result<()> {
        let mut c = self.lock();
        c.openrgb = Some(cfg.clone());
        self.persist(&c)
    }
    pub fn changed_payload(&self) -> ProfilesChanged {
        let c = self.lock();
        ProfilesChanged {
            active: c.active_profile.clone(),
            profiles: c.profiles.iter().map(Profile::meta).collect(),
        }
    }
    pub fn get(&self, id: &str) -> Result<Profile> {
        self.lock()
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| {
                not_found_key("errors.profile.notFound", format!("no such profile: {id}"))
                    .with_param("id", id)
            })
    }

    pub fn save(
        &self,
        name: String,
        id: Option<String>,
        devices: Vec<DeviceProfile>,
    ) -> Result<ProfileMeta> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(invalid_key(
                "errors.profile.emptyName",
                "profile name is empty",
            ));
        }
        let mut c = self.lock();
        let meta = if let Some(id) = id {
            let p = c.profiles.iter_mut().find(|p| p.id == id).ok_or_else(|| {
                not_found_key("errors.profile.notFound", format!("no such profile: {id}"))
                    .with_param("id", id.clone())
            })?;
            p.name = name;
            p.devices = devices;
            p.updated_at = now_ms();
            p.meta()
        } else {
            let id = new_id(&|i| c.profiles.iter().any(|p| p.id == i));
            let p = Profile {
                format: PROFILE_FORMAT.into(),
                version: VERSION,
                id,
                name,
                updated_at: now_ms(),
                devices,
            };
            let m = p.meta();
            c.profiles.push(p);
            c.active_profile = Some(m.id.clone());
            m
        };
        self.persist(&c)?;
        Ok(meta)
    }

    pub fn set_active(&self, id: Option<String>) -> Result<()> {
        let mut c = self.lock();
        c.active_profile = id;
        self.persist(&c)
    }

    pub fn rename(&self, id: &str, name: String) -> Result<ProfileMeta> {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(invalid_key(
                "errors.profile.emptyName",
                "profile name is empty",
            ));
        }
        let mut c = self.lock();
        let p = c.profiles.iter_mut().find(|p| p.id == id).ok_or_else(|| {
            not_found_key("errors.profile.notFound", format!("no such profile: {id}"))
                .with_param("id", id)
        })?;
        p.name = name;
        p.updated_at = now_ms();
        let m = p.meta();
        self.persist(&c)?;
        Ok(m)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        if id == DEFAULT_PROFILE_ID {
            return Err(invalid_key(
                "errors.profile.cannotDeleteDefault",
                "cannot delete the built-in Default profile",
            ));
        }
        let mut c = self.lock();
        let before = c.profiles.len();
        c.profiles.retain(|p| p.id != id);
        if c.profiles.len() == before {
            return Err(
                not_found_key("errors.profile.notFound", format!("no such profile: {id}"))
                    .with_param("id", id),
            );
        }
        if c.active_profile.as_deref() == Some(id) {
            c.active_profile = Some(DEFAULT_PROFILE_ID.into());
        }
        c.auto_profile_rules.retain(|r| r.profile_id != id);
        self.persist(&c)
    }

    /// Add a profile, assigning a fresh id on collision.
    fn insert(c: &mut ConfigFile, mut p: Profile) -> ProfileMeta {
        if p.id.is_empty() || c.profiles.iter().any(|x| x.id == p.id) {
            p.id = new_id(&|i| c.profiles.iter().any(|x| x.id == i));
        }
        let m = p.meta();
        c.profiles.push(p);
        m
    }

    pub fn import_profile(&self, path: &Path) -> Result<ProfileMeta> {
        let bytes = std::fs::read(path).map_err(|e| {
            invalid_key(
                "errors.profile.invalidFormat",
                format!("read {}: {e}", path.display()),
            )
            .with_param("detail", e.to_string())
        })?;
        let p = parse_profile(&bytes)?;
        let mut c = self.lock();
        let m = Self::insert(&mut c, p);
        self.persist(&c)?;
        Ok(m)
    }

    pub fn export_profile(&self, id: &str, path: &Path) -> Result<()> {
        write_atomic(path, &to_json(&self.get(id)?)?)
    }

    /// Merge profiles from another config file; the current active profile is kept.
    pub fn import_config(&self, path: &Path) -> Result<()> {
        let bytes = std::fs::read(path).map_err(|e| {
            invalid_key(
                "errors.config.invalidFormat",
                format!("read {}: {e}", path.display()),
            )
            .with_param("detail", e.to_string())
        })?;
        let cfg: ConfigFile = serde_json::from_slice(&bytes).map_err(|e| {
            invalid_key(
                "errors.config.invalidFormat",
                format!("invalid config: {e}"),
            )
            .with_param("detail", e.to_string())
        })?;
        cfg.validate().map_err(|e| {
            invalid_key("errors.config.invalidFormat", e.clone()).with_param("detail", e)
        })?;
        let mut c = self.lock();
        for p in cfg.profiles {
            Self::insert(&mut c, p);
        }
        if cfg.locale.is_some() {
            c.locale = cfg.locale;
        }
        if let Some(mut mqtt) = cfg.mqtt {
            if self.path.is_some() && crate::mqtt::save_password(mqtt.password.as_deref()) {
                mqtt.password = None;
            }
            if self.path.is_some()
                && crate::mqtt::save_builtin_password(mqtt.builtin.password.as_deref())
            {
                mqtt.builtin.password = None;
            }
            c.mqtt = Some(mqtt);
        }
        self.persist(&c)
    }

    pub fn export_config(&self, path: &Path) -> Result<()> {
        let mut cfg = self.lock().clone();
        cfg.http_token = None;
        cfg.saved_colors.clear();
        cfg.recent_colors.clear();
        write_atomic(path, &to_json(&cfg)?)
    }
}

pub const MAX_SAVED_COLORS: usize = 16;
pub const MAX_RECENT_COLORS: usize = 8;

fn clean_auto_rules(rules: &[AutoProfileRule]) -> Vec<AutoProfileRule> {
    let mut out: Vec<AutoProfileRule> = Vec::new();
    for r in rules {
        let exe = r.exe.trim();
        let pid = r.profile_id.trim();
        if exe.is_empty() || pid.is_empty() {
            continue;
        }
        if out.iter().any(|x| x.exe.eq_ignore_ascii_case(exe)) {
            continue;
        }
        out.push(AutoProfileRule {
            exe: exe.to_owned(),
            profile_id: pid.to_owned(),
        });
    }
    out
}

fn clean_colors(colors: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in colors {
        let c = c.to_ascii_lowercase();
        let ok =
            c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
        if ok && !out.contains(&c) {
            out.push(c);
        }
        if out.len() == max {
            break;
        }
    }
    out
}

pub fn parse_profile(bytes: &[u8]) -> Result<Profile> {
    let p: Profile = serde_json::from_slice(bytes).map_err(|e| {
        invalid_key(
            "errors.profile.invalidFormat",
            format!("invalid profile: {e}"),
        )
        .with_param("detail", e.to_string())
    })?;
    p.validate().map_err(|e| {
        invalid_key("errors.profile.invalidFormat", e.clone()).with_param("detail", e)
    })?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::types::OnboardingStep;

    fn sample() -> Profile {
        Profile {
            format: PROFILE_FORMAT.into(),
            version: VERSION,
            id: "a".into(),
            name: "Night".into(),
            updated_at: 1796353564765,
            devices: vec![DeviceProfile {
                device: zerorgb_core::device::DeviceId("p/x".into()),
                lighting: Default::default(),
                fans: Default::default(),
                displays: Default::default(),
                settings: Default::default(),
                color_correction: Default::default(),
                flip: Default::default(),
            }],
        }
    }

    #[test]
    fn picker_colors_round_trip_and_stay_out_of_exports() {
        let old: ConfigFile =
            serde_json::from_str(r#"{"format":"zerorgb.config","version":1}"#).unwrap();
        assert!(old.saved_colors.is_empty() && old.recent_colors.is_empty());
        assert!(!serde_json::to_string(&old)
            .unwrap()
            .contains("saved_colors"));

        let dir = std::env::temp_dir().join(format!("zerorgb-colors-{}", now_ms()));
        let store = ProfileStore::load(Some(dir.join("config.json")));
        store
            .set_colors(
                &[
                    "#FF0000".into(),
                    "bogus".into(),
                    "#ff0000".into(),
                    "#00ff00".into(),
                ],
                &["#0000ff".into()],
            )
            .unwrap();
        let again = ProfileStore::load(Some(dir.join("config.json")));
        assert_eq!(
            again.colors(),
            (
                vec!["#ff0000".to_string(), "#00ff00".into()],
                vec!["#0000ff".to_string()]
            )
        );
        let out = dir.join("export.json");
        again.export_config(&out).unwrap();
        assert!(!std::fs::read_to_string(&out).unwrap().contains("_colors"));
    }

    #[test]
    fn config_locale_is_optional_and_persisted() {
        let old = r#"{"format":"zerorgb.config","version":1}"#;
        let cfg: ConfigFile = serde_json::from_str(old).unwrap();
        assert_eq!(cfg.locale, None);
        assert!(!String::from_utf8(to_json(&cfg).unwrap())
            .unwrap()
            .contains("locale"));
        let with: ConfigFile =
            serde_json::from_str(r#"{"format":"zerorgb.config","version":1,"locale":"ja"}"#)
                .unwrap();
        assert_eq!(with.locale.as_deref(), Some("ja"));

        let dir = std::env::temp_dir().join(format!("zerorgb-locale-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = ProfileStore::load(Some(dir.join("config.json")));
        assert_eq!(store.locale(), None);
        store.set_locale(Some("zh-TW".into())).unwrap();
        assert_eq!(
            ProfileStore::load(Some(dir.join("config.json")))
                .locale()
                .as_deref(),
            Some("zh-TW")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn onboarding_is_pending_on_fresh_install_and_resumes() {
        let dir = std::env::temp_dir().join(format!("zerorgb-onboard-new-{}", now_ms()));
        let path = dir.join("config.json");
        let store = ProfileStore::load(Some(path.clone()));
        assert_eq!(store.onboarding(), Onboarding::default());
        assert!(!store.onboarding().completed);
        // Loading alone never creates the file, so an untouched install stays fresh.
        assert!(!path.exists());
        store
            .set_onboarding(Onboarding {
                completed: false,
                step: OnboardingStep::Plugins,
            })
            .unwrap();
        let again = ProfileStore::load(Some(path));
        assert_eq!(again.onboarding().step, OnboardingStep::Plugins);
        assert!(!again.onboarding().completed);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn onboarding_is_completed_for_upgrading_users() {
        let dir = std::env::temp_dir().join(format!("zerorgb-onboard-up-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"format":"zerorgb.config","version":1}"#).unwrap();
        assert!(
            ProfileStore::load(Some(path.clone()))
                .onboarding()
                .completed
        );
        // The marker is written back.
        let saved: ConfigFile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved.onboarding.is_some_and(|o| o.completed));
        // A broken file is not a fresh install either.
        std::fs::write(&path, "{").unwrap();
        assert!(ProfileStore::load(Some(path)).onboarding().completed);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn onboarding_fields_default_when_absent() {
        let o: Onboarding = serde_json::from_str("{}").unwrap();
        assert_eq!(o, Onboarding::default());
        let cfg: ConfigFile =
            serde_json::from_str(r#"{"format":"zerorgb.config","version":1}"#).unwrap();
        assert_eq!(cfg.onboarding, None);
    }

    #[test]
    fn round_trip() {
        let p = sample();
        let back = parse_profile(&to_json(&p).unwrap()).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn import_validates_and_remaps_ids() {
        let mut bad = sample();
        bad.format = "other".into();
        assert!(parse_profile(&to_json(&bad).unwrap()).is_err());
        bad = sample();
        bad.version = 9;
        assert!(parse_profile(&to_json(&bad).unwrap()).is_err());

        let dir = std::env::temp_dir().join(format!("zerorgb-test-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.json");
        std::fs::write(&file, to_json(&sample()).unwrap()).unwrap();
        let store = ProfileStore::load(Some(dir.join("config.json")));
        let a = store.import_profile(&file).unwrap();
        let b = store.import_profile(&file).unwrap();
        assert_eq!(a.id, "a");
        assert_ne!(b.id, "a");
        let reloaded = ProfileStore::load(Some(dir.join("config.json")));
        assert_eq!(reloaded.list().len(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mqtt_config_migrates_legacy_config_json() {
        let dir = std::env::temp_dir().join(format!("zerorgb-mqtt-mig-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        std::fs::write(
            &cfg_path,
            r#"{
                "format": "zerorgb.config",
                "version": 1,
                "mqtt": {
                    "enabled": true,
                    "mode": "built_in",
                    "builtin": { "port": 1885, "lan": false, "username": "legacy_user" },
                    "lights": [
                        { "id": "strip1", "name": "Strip 1", "command_topic": "wled/strip1/api", "max_hz": 15 }
                    ]
                }
            }"#,
        )
        .unwrap();
        let store = ProfileStore::load(Some(cfg_path));
        let mqtt = store.mqtt_config();
        assert_eq!(
            mqtt.version,
            zerorgb_mqtt::config::CURRENT_MQTT_CONFIG_VERSION
        );
        assert!(mqtt.enabled);
        assert!(mqtt.builtin.enabled);
        assert_eq!(mqtt.builtin.port, 1885);
        assert!(!mqtt.builtin.lan);
        assert_eq!(mqtt.builtin.username, "legacy_user");
        assert_eq!(mqtt.lights.len(), 1);
        assert!(mqtt.lights[0].enabled);
        assert_eq!(mqtt.lights[0].max_hz, 15);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn default_profile_is_always_present_cannot_be_deleted_and_migrates() {
        let dir = std::env::temp_dir().join(format!("zerorgb-default-mig-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        // Legacy config with one custom profile ("Gaming") and no p_default.
        std::fs::write(
            &cfg_path,
            serde_json::to_vec_pretty(&ConfigFile {
                profiles: vec![sample()],
                active_profile: None,
                ..ConfigFile::default()
            })
            .unwrap(),
        )
        .unwrap();

        let store = ProfileStore::load(Some(cfg_path.clone()));
        assert!(store.needs_seed_from_live());
        assert_eq!(store.active().as_deref(), Some(DEFAULT_PROFILE_ID));
        // Existing custom profile is kept, plus built-in Default.
        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, DEFAULT_PROFILE_ID);
        assert_eq!(list[1].id, "a");

        // Built-in Default cannot be deleted.
        assert!(store.delete(DEFAULT_PROFILE_ID).is_err());

        // Seeding Default on first start populates it from live state and sets the marker.
        store
            .seed_active_from_live(vec![DeviceProfile {
                device: zerorgb_core::device::DeviceId("p/live".into()),
                lighting: Default::default(),
                fans: Default::default(),
                displays: Default::default(),
                settings: Default::default(),
                color_correction: Default::default(),
                flip: Default::default(),
            }])
            .unwrap();
        store.clear_seed_from_live();
        assert!(!store.needs_seed_from_live());
        assert_eq!(store.get(DEFAULT_PROFILE_ID).unwrap().devices.len(), 1);

        let reloaded = ProfileStore::load(Some(cfg_path));
        assert!(!reloaded.needs_seed_from_live());
        assert_eq!(reloaded.get(DEFAULT_PROFILE_ID).unwrap().devices.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deferred_upsert_batches_in_memory_and_flushes_atomically() {
        let dir = std::env::temp_dir().join(format!("zerorgb-debounce-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        let store = ProfileStore::load(Some(cfg_path.clone()));
        store.seed_active_from_live(vec![]).unwrap();
        let before = std::fs::read_to_string(&cfg_path).unwrap();

        // Simulate rapid color-picker drags: in-memory state updates immediately, disk does not.
        for r in [10u8, 20, 30, 40] {
            let mut lighting = std::collections::BTreeMap::new();
            lighting.insert(
                "argb0".to_owned(),
                zerorgb_core::lighting::LightingMode::Static {
                    color: zerorgb_core::Rgb::new(r, 0, 0),
                },
            );
            assert!(store.upsert_device_deferred(
                DEFAULT_PROFILE_ID,
                DeviceProfile {
                    device: zerorgb_core::device::DeviceId("p/drag".into()),
                    lighting,
                    fans: Default::default(),
                    displays: Default::default(),
                    settings: Default::default(),
                    color_correction: Default::default(),
                    flip: Default::default(),
                },
            ));
        }
        assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), before);

        store.flush().unwrap();
        let reloaded = ProfileStore::load(Some(cfg_path));
        let dp = reloaded
            .get(DEFAULT_PROFILE_ID)
            .unwrap()
            .devices
            .into_iter()
            .find(|d| d.device.as_str() == "p/drag")
            .unwrap();
        assert_eq!(
            dp.lighting.get("argb0"),
            Some(&zerorgb_core::lighting::LightingMode::Static {
                color: zerorgb_core::Rgb::new(40, 0, 0),
            })
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}

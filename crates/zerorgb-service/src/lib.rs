//! GUI-free application service skeleton for zerorgb.
//!
//! Defines shared host abstractions ([`SecretStore`], [`PlatformCapabilities`],
//! [`ForegroundWatcher`], [`DisplayPowerWatcher`]), filesystem paths ([`AppPaths`]),
//! and service events ([`AppEvent`]) used by both the desktop shell and headless daemon.

pub mod capabilities;
pub mod events;
pub mod secrets;
pub mod watchers;

pub use capabilities::PlatformCapabilities;
pub use events::{
    AppEvent, AvailableUpdatePayload, DownloadProgress, ProfilesChanged, StoreSummaryPayload,
};
pub use secrets::{
    FileSecretStore, KeyringWithFileFallback, MemorySecretStore, SecretKey, SecretStore,
};
pub use watchers::{
    DisplayPowerWatcher, ForegroundHook, ForegroundWatcher, NoopDisplayPowerWatcher,
    NoopForegroundWatcher,
};
pub use zerorgb_core::AppPaths;

//! GUI-free application service for zerorgb.
//!
//! Defines shared host abstractions ([`SecretStore`], [`PlatformCapabilities`],
//! [`ForegroundWatcher`], [`DisplayPowerWatcher`]), filesystem paths ([`AppPaths`]),
//! service events ([`AppEvent`]), asset/widget/canvas services, profiles ([`ProfileStore`]),
//! auto-profile switching ([`AutoProfileManager`]), power management ([`PowerManager`]),
//! and [`ProfileService`] used by both the desktop shell and headless daemon.

pub mod assets;
pub mod auto_profile;
pub mod canvases;
pub mod capabilities;
pub mod error;
pub mod events;
#[cfg(feature = "desktop")]
pub mod foreground;
pub mod html_widgets;
pub mod http_api;
pub mod i18n;
pub mod mqtt;
pub mod openrgb;
mod platform;
pub mod power;
pub mod profiles;
pub mod rpc;
pub mod secrets;
pub mod service;
pub mod store;
pub mod tray_i18n;
pub mod watchers;
pub mod window;

pub use auto_profile::{AutoProfileContext, AutoProfileManager, AutoSwitchState, SwitchAction};
pub use capabilities::PlatformCapabilities;
pub use error::Result;
pub use events::{
    AppEvent, AvailableUpdatePayload, DaemonStatusPayload, DownloadProgress, ProfilesChanged,
    StoreSummaryPayload,
};
#[cfg(feature = "desktop")]
pub use foreground::DesktopForegroundWatcher;
pub use http_api::{HttpApiInfo, HttpControl};
pub use openrgb::OpenRgbInfo;
#[cfg(feature = "desktop")]
pub use power::{DesktopDisplayPowerWatcher, DesktopSessionLockWatcher};
pub use power::{PowerManager, SystemDisplayPowerWatcher, SystemSessionLockWatcher};
pub use profiles::{
    affected_devices, emit_device_states, AutoProfileRule, ConfigFile, DeviceProfile, Onboarding,
    OnboardingStep, Profile, ProfileMeta, ProfileStore,
};
pub use secrets::{
    FileSecretStore, KeyringWithFileFallback, MemorySecretStore, SecretKey, SecretStore,
};
pub use service::{
    AppService, AppSettings, AutoProfileConfig, DaemonElevationStatus, DisplayPreviewRequest,
    OnboardingView, ProfileService, ServiceOptions,
};
pub use watchers::{
    DisplayPowerWatcher, ForegroundHelper, ForegroundHook, ForegroundWatcher,
    NoopDisplayPowerWatcher, NoopForegroundWatcher, NoopSessionLockWatcher, SessionLockWatcher,
};
pub use zerorgb_core::AppPaths;

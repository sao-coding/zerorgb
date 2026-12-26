//! Service-level broadcast events and mapping to Tauri event names/payloads.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Payload of `zerorgb://profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilesChanged {
    pub active: Option<String>,
    pub profiles: Vec<zerorgb_http::ProfileMeta>,
}

/// Payload of `zerorgb://store`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSummaryPayload {
    pub updates: usize,
    pub recommendations: usize,
}

/// Payload of `zerorgb://html-engine` and `zerorgb://app-update`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

/// Payload of `zerorgb://app-update-available` (desktop-only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableUpdatePayload {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
    pub release_url: String,
    pub downloaded: bool,
}

/// Payload of `zerorgb://daemon-ready` and `daemon_status` RPC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatusPayload {
    pub ready: bool,
    pub starting: bool,
    pub startup_error: Option<String>,
}

/// Service-level broadcast events emitted by `AppService` (plus desktop update events).
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    /// Forwarded runtime event (`zerorgb://event`: `device_added`, `device_removed`,
    /// `state_changed`, `fan_telemetry`, `alert`).
    Runtime(Box<zerorgb_api::Event>),
    /// Emitted when profiles list or active profile changes (`zerorgb://profiles`).
    ProfilesChanged(ProfilesChanged),
    /// MQTT client connection state (`zerorgb://mqtt-status`).
    MqttStatus(zerorgb_mqtt::MqttStatus),
    /// Built-in MQTT broker status (`zerorgb://mqtt-broker`).
    MqttBroker(zerorgb_mqtt::BrokerStatus),
    /// Discovered MQTT lights (`zerorgb://mqtt-discovered`).
    MqttDiscovered(Vec<zerorgb_mqtt::DiscoveredMqttLight>),
    /// Local HTTP API server status (`zerorgb://http-status`).
    HttpStatus(zerorgb_http::HttpStatus),
    /// OpenRGB SDK server status (`zerorgb://openrgb-status`).
    OpenRgbStatus(zerorgb_openrgb::OpenRgbStatus),
    /// Connected OpenRGB SDK clients (`zerorgb://openrgb-clients`).
    OpenRgbClients(Vec<zerorgb_openrgb::ClientInfo>),
    /// Startup store check summary (`zerorgb://store`).
    StoreUpdates(StoreSummaryPayload),
    /// HTML renderer download progress (`zerorgb://html-engine`).
    HtmlEngineProgress(DownloadProgress),
    /// Desktop app updater download progress (`zerorgb://app-update`, desktop-only).
    AppUpdateProgress(DownloadProgress),
    /// Desktop app update available (`zerorgb://app-update-available`, desktop-only).
    AppUpdateAvailable(AvailableUpdatePayload),
    /// Daemon finished runtime initialization (`zerorgb://daemon-ready`).
    DaemonReady(DaemonStatusPayload),
    /// Daemon tray requests an already-connected UI to show and focus its window (`zerorgb://open-window`).
    OpenWindow,
    /// Daemon is shutting down cleanly (`zerorgb://daemon-shutdown`, e.g. tray Quit / Shutdown).
    DaemonShutdown,
}

impl AppEvent {
    /// True for events produced only by the desktop Tauri shell (never by headless daemon).
    pub fn is_desktop_only(&self) -> bool {
        matches!(
            self,
            Self::AppUpdateProgress(_) | Self::AppUpdateAvailable(_)
        )
    }

    /// Maps an [`AppEvent`] to the existing Tauri event name and JSON payload expected by the
    /// desktop frontend.
    pub fn to_tauri_event(&self) -> (&'static str, Value) {
        let ser = |v: Value| v;
        match self {
            Self::Runtime(ev) => (
                "zerorgb://event",
                ser(serde_json::to_value(ev).expect("Event serializes to JSON")),
            ),
            Self::ProfilesChanged(p) => (
                "zerorgb://profiles",
                ser(serde_json::to_value(p).expect("ProfilesChanged serializes to JSON")),
            ),
            Self::MqttStatus(st) => (
                "zerorgb://mqtt-status",
                ser(serde_json::to_value(st).expect("MqttStatus serializes to JSON")),
            ),
            Self::MqttBroker(st) => (
                "zerorgb://mqtt-broker",
                ser(serde_json::to_value(st).expect("BrokerStatus serializes to JSON")),
            ),
            Self::MqttDiscovered(list) => (
                "zerorgb://mqtt-discovered",
                ser(serde_json::to_value(list).expect("DiscoveredMqttLight list serializes")),
            ),
            Self::HttpStatus(st) => (
                "zerorgb://http-status",
                ser(serde_json::to_value(st).expect("HttpStatus serializes to JSON")),
            ),
            Self::OpenRgbStatus(st) => (
                "zerorgb://openrgb-status",
                ser(serde_json::to_value(st).expect("OpenRgbStatus serializes to JSON")),
            ),
            Self::OpenRgbClients(list) => (
                "zerorgb://openrgb-clients",
                ser(serde_json::to_value(list).expect("ClientInfo list serializes to JSON")),
            ),
            Self::StoreUpdates(s) => (
                "zerorgb://store",
                ser(serde_json::to_value(s).expect("StoreSummaryPayload serializes to JSON")),
            ),
            Self::HtmlEngineProgress(p) => (
                "zerorgb://html-engine",
                ser(serde_json::to_value(p).expect("DownloadProgress serializes to JSON")),
            ),
            Self::AppUpdateProgress(p) => (
                "zerorgb://app-update",
                ser(serde_json::to_value(p).expect("DownloadProgress serializes to JSON")),
            ),
            Self::AppUpdateAvailable(u) => (
                "zerorgb://app-update-available",
                ser(serde_json::to_value(u).expect("AvailableUpdatePayload serializes to JSON")),
            ),
            Self::DaemonReady(st) => (
                "zerorgb://daemon-ready",
                ser(serde_json::to_value(st).expect("DaemonStatusPayload serializes to JSON")),
            ),
            Self::OpenWindow => ("zerorgb://open-window", Value::Null),
            Self::DaemonShutdown => ("zerorgb://daemon-shutdown", Value::Null),
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
enum TaggedRef<'a> {
    ProfilesChanged(&'a ProfilesChanged),
    MqttStatus(&'a zerorgb_mqtt::MqttStatus),
    MqttBroker(&'a zerorgb_mqtt::BrokerStatus),
    MqttDiscovered(&'a [zerorgb_mqtt::DiscoveredMqttLight]),
    HttpStatus(&'a zerorgb_http::HttpStatus),
    #[serde(rename = "openrgb_status")]
    OpenRgbStatus(&'a zerorgb_openrgb::OpenRgbStatus),
    #[serde(rename = "openrgb_clients")]
    OpenRgbClients(&'a [zerorgb_openrgb::ClientInfo]),
    StoreUpdates(&'a StoreSummaryPayload),
    HtmlEngineProgress(&'a DownloadProgress),
    AppUpdateProgress(&'a DownloadProgress),
    AppUpdateAvailable(&'a AvailableUpdatePayload),
    DaemonReady(&'a DaemonStatusPayload),
    OpenWindow(&'a ()),
    DaemonShutdown(&'a ()),
}

#[derive(Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
enum TaggedOwned {
    ProfilesChanged(ProfilesChanged),
    MqttStatus(zerorgb_mqtt::MqttStatus),
    MqttBroker(zerorgb_mqtt::BrokerStatus),
    MqttDiscovered(Vec<zerorgb_mqtt::DiscoveredMqttLight>),
    HttpStatus(zerorgb_http::HttpStatus),
    #[serde(rename = "openrgb_status")]
    OpenRgbStatus(zerorgb_openrgb::OpenRgbStatus),
    #[serde(rename = "openrgb_clients")]
    OpenRgbClients(Vec<zerorgb_openrgb::ClientInfo>),
    StoreUpdates(StoreSummaryPayload),
    HtmlEngineProgress(DownloadProgress),
    AppUpdateProgress(DownloadProgress),
    AppUpdateAvailable(AvailableUpdatePayload),
    DaemonReady(DaemonStatusPayload),
    OpenWindow(()),
    DaemonShutdown(()),
}

impl Serialize for AppEvent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Runtime(ev) => ev.serialize(serializer),
            Self::ProfilesChanged(v) => TaggedRef::ProfilesChanged(v).serialize(serializer),
            Self::MqttStatus(v) => TaggedRef::MqttStatus(v).serialize(serializer),
            Self::MqttBroker(v) => TaggedRef::MqttBroker(v).serialize(serializer),
            Self::MqttDiscovered(v) => TaggedRef::MqttDiscovered(v).serialize(serializer),
            Self::HttpStatus(v) => TaggedRef::HttpStatus(v).serialize(serializer),
            Self::OpenRgbStatus(v) => TaggedRef::OpenRgbStatus(v).serialize(serializer),
            Self::OpenRgbClients(v) => TaggedRef::OpenRgbClients(v).serialize(serializer),
            Self::StoreUpdates(v) => TaggedRef::StoreUpdates(v).serialize(serializer),
            Self::HtmlEngineProgress(v) => TaggedRef::HtmlEngineProgress(v).serialize(serializer),
            Self::AppUpdateProgress(v) => TaggedRef::AppUpdateProgress(v).serialize(serializer),
            Self::AppUpdateAvailable(v) => TaggedRef::AppUpdateAvailable(v).serialize(serializer),
            Self::DaemonReady(v) => TaggedRef::DaemonReady(v).serialize(serializer),
            Self::OpenWindow => TaggedRef::OpenWindow(&()).serialize(serializer),
            Self::DaemonShutdown => TaggedRef::DaemonShutdown(&()).serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for AppEvent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let event_name = value
            .get("event")
            .and_then(Value::as_str)
            .ok_or_else(|| serde::de::Error::missing_field("event"))?;
        if matches!(
            event_name,
            "device_added" | "device_removed" | "state_changed" | "fan_telemetry" | "alert"
        ) {
            let ev: zerorgb_api::Event =
                serde_json::from_value(value).map_err(serde::de::Error::custom)?;
            return Ok(Self::Runtime(Box::new(ev)));
        }
        let tagged: TaggedOwned =
            serde_json::from_value(value).map_err(serde::de::Error::custom)?;
        Ok(match tagged {
            TaggedOwned::ProfilesChanged(v) => Self::ProfilesChanged(v),
            TaggedOwned::MqttStatus(v) => Self::MqttStatus(v),
            TaggedOwned::MqttBroker(v) => Self::MqttBroker(v),
            TaggedOwned::MqttDiscovered(v) => Self::MqttDiscovered(v),
            TaggedOwned::HttpStatus(v) => Self::HttpStatus(v),
            TaggedOwned::OpenRgbStatus(v) => Self::OpenRgbStatus(v),
            TaggedOwned::OpenRgbClients(v) => Self::OpenRgbClients(v),
            TaggedOwned::StoreUpdates(v) => Self::StoreUpdates(v),
            TaggedOwned::HtmlEngineProgress(v) => Self::HtmlEngineProgress(v),
            TaggedOwned::AppUpdateProgress(v) => Self::AppUpdateProgress(v),
            TaggedOwned::AppUpdateAvailable(v) => Self::AppUpdateAvailable(v),
            TaggedOwned::DaemonReady(v) => Self::DaemonReady(v),
            TaggedOwned::OpenWindow(()) => Self::OpenWindow,
            TaggedOwned::DaemonShutdown(()) => Self::DaemonShutdown,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use zerorgb_api::{AlertLevel, Event};
    use zerorgb_core::device::DeviceId;
    use zerorgb_http::{HttpStatus, ProfileMeta};
    use zerorgb_mqtt::{
        BrokerStatus, DiscoveredMqttLight, DiscoverySource, MqttLightPreset, MqttStatus,
    };
    use zerorgb_openrgb::{ClientInfo, OpenRgbStatus};

    #[test]
    fn maps_all_13_events_to_tauri_names_and_payloads() {
        let cases: Vec<(AppEvent, &str, Value, bool, &str)> = vec![
            (
                AppEvent::Runtime(Box::new(Event::DeviceRemoved {
                    id: DeviceId("p/1".into()),
                })),
                "zerorgb://event",
                json!({ "event": "device_removed", "data": { "id": "p/1" } }),
                false,
                "device_removed",
            ),
            (
                AppEvent::ProfilesChanged(ProfilesChanged {
                    active: Some("p1".into()),
                    profiles: vec![ProfileMeta {
                        id: "p1".into(),
                        name: "Night".into(),
                        updated_at: 42,
                    }],
                }),
                "zerorgb://profiles",
                json!({
                    "active": "p1",
                    "profiles": [{ "id": "p1", "name": "Night", "updated_at": 42 }]
                }),
                false,
                "profiles_changed",
            ),
            (
                AppEvent::MqttStatus(MqttStatus::Connected),
                "zerorgb://mqtt-status",
                json!({ "state": "connected" }),
                false,
                "mqtt_status",
            ),
            (
                AppEvent::MqttBroker(BrokerStatus {
                    listening: true,
                    port: Some(1883),
                    lan: false,
                    clients: vec![],
                    error: None,
                    error_key: None,
                    error_params: None,
                }),
                "zerorgb://mqtt-broker",
                json!({
                    "listening": true,
                    "port": 1883,
                    "lan": false,
                    "clients": [],
                    "error": null
                }),
                false,
                "mqtt_broker",
            ),
            (
                AppEvent::MqttDiscovered(vec![DiscoveredMqttLight {
                    id: "light1".into(),
                    name: "Desk".into(),
                    command_topic: "cmnd/desk/POWER".into(),
                    state_topic: None,
                    preset: MqttLightPreset::Tasmota,
                    source: DiscoverySource::MqttDiscovery,
                    effects: vec![],
                    brightness_scale: None,
                    origin: "tasmota/discovery".into(),
                }]),
                "zerorgb://mqtt-discovered",
                json!([{
                    "id": "light1",
                    "name": "Desk",
                    "command_topic": "cmnd/desk/POWER",
                    "preset": "tasmota",
                    "source": "mqtt_discovery",
                    "origin": "tasmota/discovery"
                }]),
                false,
                "mqtt_discovered",
            ),
            (
                AppEvent::HttpStatus(HttpStatus::Listening {
                    addr: "127.0.0.1:6743".into(),
                }),
                "zerorgb://http-status",
                json!({ "state": "listening", "addr": "127.0.0.1:6743" }),
                false,
                "http_status",
            ),
            (
                AppEvent::OpenRgbStatus(OpenRgbStatus::Disabled),
                "zerorgb://openrgb-status",
                json!({ "state": "disabled" }),
                false,
                "openrgb_status",
            ),
            (
                AppEvent::OpenRgbClients(vec![ClientInfo {
                    id: 1,
                    name: "SDK".into(),
                    addr: "127.0.0.1:50000".into(),
                    protocol_version: 4,
                }]),
                "zerorgb://openrgb-clients",
                json!([{
                    "id": 1,
                    "name": "SDK",
                    "addr": "127.0.0.1:50000",
                    "protocol_version": 4
                }]),
                false,
                "openrgb_clients",
            ),
            (
                AppEvent::StoreUpdates(StoreSummaryPayload {
                    updates: 2,
                    recommendations: 1,
                }),
                "zerorgb://store",
                json!({ "updates": 2, "recommendations": 1 }),
                false,
                "store_updates",
            ),
            (
                AppEvent::HtmlEngineProgress(DownloadProgress {
                    downloaded: 512,
                    total: Some(1024),
                }),
                "zerorgb://html-engine",
                json!({ "downloaded": 512, "total": 1024 }),
                false,
                "html_engine_progress",
            ),
            (
                AppEvent::AppUpdateProgress(DownloadProgress {
                    downloaded: 2048,
                    total: None,
                }),
                "zerorgb://app-update",
                json!({ "downloaded": 2048, "total": null }),
                true,
                "app_update_progress",
            ),
            (
                AppEvent::AppUpdateAvailable(AvailableUpdatePayload {
                    version: "0.4.0".into(),
                    current_version: "0.3.2".into(),
                    notes: Some("Release notes".into()),
                    date: Some("2026-12-26".into()),
                    release_url: "https://example.invalid/release".into(),
                    downloaded: false,
                }),
                "zerorgb://app-update-available",
                json!({
                    "version": "0.4.0",
                    "current_version": "0.3.2",
                    "notes": "Release notes",
                    "date": "2026-12-26",
                    "release_url": "https://example.invalid/release",
                    "downloaded": false
                }),
                true,
                "app_update_available",
            ),
            (
                AppEvent::DaemonReady(DaemonStatusPayload {
                    ready: true,
                    starting: false,
                    startup_error: None,
                }),
                "zerorgb://daemon-ready",
                json!({
                    "ready": true,
                    "starting": false,
                    "startup_error": null
                }),
                false,
                "daemon_ready",
            ),
            (
                AppEvent::OpenWindow,
                "zerorgb://open-window",
                Value::Null,
                false,
                "open_window",
            ),
            (
                AppEvent::DaemonShutdown,
                "zerorgb://daemon-shutdown",
                Value::Null,
                false,
                "daemon_shutdown",
            ),
        ];

        assert_eq!(cases.len(), 15);
        let mut seen_names = std::collections::HashSet::new();
        for (ev, expected_name, expected_payload, desktop_only, expected_wire_tag) in cases {
            let (name, payload) = ev.to_tauri_event();
            assert_eq!(name, expected_name);
            assert_eq!(payload, expected_payload, "payload mismatch for {name}");
            assert_eq!(ev.is_desktop_only(), desktop_only);
            assert!(seen_names.insert(name), "duplicate Tauri event name {name}");

            let wire = serde_json::to_value(&ev).unwrap();
            assert_eq!(wire["event"], expected_wire_tag);
            let roundtrip: AppEvent = serde_json::from_value(wire).unwrap();
            assert_eq!(roundtrip, ev);
        }

        // Also check another Runtime variant serializes with its inner event tag.
        let alert = AppEvent::Runtime(Box::new(Event::alert(AlertLevel::Warning, "test")));
        assert_eq!(
            serde_json::to_value(&alert).unwrap(),
            json!({ "event": "alert", "data": { "level": "warning", "message": "test" } })
        );

        let keyed_alert = AppEvent::Runtime(Box::new(
            Event::alert_with_key(AlertLevel::Warning, "alerts.device.inUseWindows", "busy")
                .with_param("plugin", "p")
                .with_param("path", "usb:1"),
        ));
        assert_eq!(
            serde_json::to_value(&keyed_alert).unwrap(),
            json!({
                "event": "alert",
                "data": {
                    "level": "warning",
                    "message": "busy",
                    "key": "alerts.device.inUseWindows",
                    "params": { "path": "usb:1", "plugin": "p" }
                }
            })
        );
    }
}

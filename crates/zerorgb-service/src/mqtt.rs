//! MQTT client, built-in broker child process, and discovery management for `zerorgb-service`.

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast;
use zerorgb_api::ControlPlane;
use zerorgb_core::device::DeviceId;
use zerorgb_core::driver::DeviceDriver;
use zerorgb_mqtt::DriverHost;
use zerorgb_runtime::Runtime;

pub use zerorgb_mqtt::broker::{run_child as run_broker_child, CHILD_ARG as BROKER_CHILD_ARG};
pub use zerorgb_mqtt::{
    BrokerStatus, DiscoveredMqttLight, MqttConfig, MqttManagerHandle, MqttStatus,
};

use crate::error::{internal_key, invalid_key, Result};
use crate::events::AppEvent;

/// Bridges `zerorgb_mqtt::DriverHost` directly to [`Runtime`].
pub struct RuntimeDriverHost(pub Arc<Runtime>);

impl DriverHost for RuntimeDriverHost {
    fn register_driver(&self, driver: Box<dyn DeviceDriver>) {
        self.0.add_driver(driver);
    }

    fn unregister_driver(&self, id: &DeviceId) {
        self.0.remove_driver(id);
    }
}

/// Normalize and validate an [`MqttConfig`], returning a localized [`ApiError`](zerorgb_api::ApiError)
/// on invalid settings.
pub fn validate_config(config: MqttConfig) -> Result<MqttConfig> {
    config
        .normalized_and_validated()
        .map_err(|e| invalid_key("errors.mqtt.invalidConfig", e.clone()).with_param("detail", e))
}

/// Prepare a configuration for one-step MQTT scan: migrate legacy fields, enable client (and
/// built-in broker when selected), and validate.
pub fn prepare_scan_config(mut config: MqttConfig) -> Result<MqttConfig> {
    config = config.migrated();
    config.enabled = true;
    if config.is_builtin() {
        config.builtin.enabled = true;
    }
    validate_config(config)
}

/// Start [`MqttManagerHandle`] wired to `runtime` and emitting status/discovery/broker changes
/// onto `events`.
pub fn start_manager(
    config: MqttConfig,
    runtime: Arc<Runtime>,
    events: broadcast::Sender<AppEvent>,
    broker_executable: Option<PathBuf>,
) -> MqttManagerHandle {
    let tx_status = events.clone();
    let tx_disc = events.clone();
    let on_status: zerorgb_mqtt::StatusCallback = Arc::new(move |st| {
        let _ = tx_status.send(AppEvent::MqttStatus(st));
    });
    let on_disc: zerorgb_mqtt::DiscoveredCallback = Arc::new(move |list| {
        let _ = tx_disc.send(AppEvent::MqttDiscovered(list));
    });
    let cp: Arc<dyn ControlPlane> = runtime.clone();
    let host: Arc<dyn DriverHost> = Arc::new(RuntimeDriverHost(runtime));
    let mgr = MqttManagerHandle::start_with_broker_executable(
        config,
        cp,
        host,
        Some(on_status),
        Some(on_disc),
        broker_executable,
    );
    let tx_broker = events;
    mgr.on_broker_change(Arc::new(move |st| {
        let _ = tx_broker.send(AppEvent::MqttBroker(st));
    }));
    mgr
}

/// Test MQTT broker connectivity with a 5-second timeout without affecting the active session.
pub async fn test_connection(config: MqttConfig) -> Result<()> {
    let cfg = validate_config(config)?;
    zerorgb_mqtt::test_connection(cfg).await.map_err(|detail| {
        internal_key("errors.mqtt.connectionFailed", detail.clone()).with_param("detail", detail)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerorgb_api::ErrorCode;
    use zerorgb_mqtt::MqttMode;

    #[test]
    fn validate_config_maps_errors_to_api_error_with_key_and_detail() {
        let cfg = MqttConfig {
            port: 0,
            ..Default::default()
        };
        let err = validate_config(cfg).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(err.key.as_deref(), Some("errors.mqtt.invalidConfig"));
        assert!(err
            .params
            .as_ref()
            .and_then(|p| p.get("detail"))
            .is_some_and(|d| !d.is_empty()));
    }

    #[test]
    fn prepare_scan_config_enables_client_and_builtin_when_selected() {
        let cfg = MqttConfig {
            enabled: false,
            mode: MqttMode::BuiltIn,
            ..Default::default()
        };
        let prepared = prepare_scan_config(cfg).unwrap();
        assert!(prepared.enabled);
        assert!(prepared.builtin.enabled);
        assert!(prepared.builtin.password.is_some());
    }

    #[tokio::test]
    async fn test_connection_maps_empty_host_and_unreachable_broker_to_api_error() {
        let missing_host = MqttConfig {
            host: String::new(),
            ..Default::default()
        };
        let err = test_connection(missing_host).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert_eq!(err.key.as_deref(), Some("errors.mqtt.connectionFailed"));
        assert!(err
            .params
            .as_ref()
            .and_then(|p| p.get("detail"))
            .is_some_and(|d| !d.is_empty()));

        let bad_port = MqttConfig {
            port: 0,
            ..Default::default()
        };
        let err = test_connection(bad_port).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(err.key.as_deref(), Some("errors.mqtt.invalidConfig"));
    }
}

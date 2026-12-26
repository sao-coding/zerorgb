use tauri::State;
use zerorgb_api::ApiError;
use zerorgb_service::mqtt::{BrokerStatus, DiscoveredMqttLight, MqttConfig, MqttStatus};

use crate::state::AppState;

#[tauri::command]
pub fn get_mqtt_config(state: State<'_, AppState>) -> MqttConfig {
    state.service.get_mqtt_config()
}

#[tauri::command]
pub fn set_mqtt_config(
    state: State<'_, AppState>,
    config: MqttConfig,
) -> Result<MqttConfig, ApiError> {
    state.service.set_mqtt_config(config)
}

#[tauri::command]
pub fn get_mqtt_status(state: State<'_, AppState>) -> MqttStatus {
    state.service.get_mqtt_status()
}

#[tauri::command]
pub async fn test_mqtt_connection(
    state: State<'_, AppState>,
    config: MqttConfig,
) -> Result<(), ApiError> {
    state.service.test_mqtt_connection(config).await
}

#[tauri::command]
pub fn get_discovered_mqtt_lights(state: State<'_, AppState>) -> Vec<DiscoveredMqttLight> {
    state.service.get_discovered_mqtt_lights()
}

#[tauri::command]
pub fn scan_mqtt_mdns(state: State<'_, AppState>) {
    state.service.scan_mqtt_mdns();
}

/// One-step scan: the entered settings are validated, enabled, saved and connected (if not
/// already), then retained discovery messages and mDNS are requested again.
#[tauri::command]
pub fn scan_mqtt(
    state: State<'_, AppState>,
    config: MqttConfig,
) -> Result<MqttConfig, ApiError> {
    state.service.scan_mqtt(config)
}

/// Topic filters the MQTT connection is subscribed to (shown as a hint when a scan finds nothing).
#[tauri::command]
pub fn get_mqtt_subscriptions(state: State<'_, AppState>) -> Vec<String> {
    state.service.get_mqtt_subscriptions()
}

/// State of the built-in broker (listening, connected devices, bind error).
#[tauri::command]
pub fn get_mqtt_broker_status(state: State<'_, AppState>) -> BrokerStatus {
    state.service.get_mqtt_broker_status()
}

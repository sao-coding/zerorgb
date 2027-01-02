//! OpenRGB SDK compatible server lifecycle and configuration helpers for `zerorgb-service`.

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;
use zerorgb_api::ControlPlane;

pub use zerorgb_openrgb::{
    ClientInfo, OpenRgbConfig, OpenRgbServerHandle, OpenRgbStatus, ProfileProvider,
};

use crate::error::{invalid_key, Result};
use crate::events::AppEvent;

/// Combined OpenRGB server settings, live status, and connected clients snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRgbInfo {
    pub config: OpenRgbConfig,
    pub status: OpenRgbStatus,
    pub clients: Vec<ClientInfo>,
}

/// Normalize and validate an [`OpenRgbConfig`], returning a localized
/// [`ApiError`](zerorgb_api::ApiError) on invalid settings.
pub fn validate_config(config: OpenRgbConfig) -> Result<OpenRgbConfig> {
    config
        .normalized_and_validated()
        .map_err(|e| invalid_key("errors.openrgb.invalidConfig", e.clone()).with_param("detail", e))
}

/// Start [`OpenRgbServerHandle`] emitting status and client list changes onto `events`.
pub fn start_server(
    config: OpenRgbConfig,
    cp: Arc<dyn ControlPlane>,
    profiles: Option<Arc<dyn ProfileProvider>>,
    events: broadcast::Sender<AppEvent>,
) -> OpenRgbServerHandle {
    let tx_status = events.clone();
    let tx_clients = events;
    let on_status: zerorgb_openrgb::StatusCallback = Arc::new(move |st| {
        let _ = tx_status.send(AppEvent::OpenRgbStatus(st));
    });
    let on_clients: zerorgb_openrgb::ClientsCallback = Arc::new(move |list| {
        let _ = tx_clients.send(AppEvent::OpenRgbClients(list));
    });
    OpenRgbServerHandle::start(config, cp, profiles, Some(on_status), Some(on_clients))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use zerorgb_api::{ApiError, Command, ErrorCode, Event, Origin, Query, Response};

    struct DummyCp;
    impl ControlPlane for DummyCp {
        fn execute(&self, _cmd: Command, _origin: Origin) -> std::result::Result<(), ApiError> {
            Ok(())
        }
        fn query(&self, q: Query) -> std::result::Result<Response, ApiError> {
            match q {
                Query::Devices => Ok(Response::Devices(Vec::new())),
                Query::Effects => Ok(Response::Effects(Vec::new())),
                Query::Plugins => Ok(Response::Plugins(Vec::new())),
                Query::Sensors => Ok(Response::Sensors(Vec::new())),
                Query::SensorStatus => Ok(Response::SensorStatus(Vec::new())),
                Query::MotherboardFans => Ok(Response::MotherboardFans(Default::default())),
                Query::Sources => Ok(Response::Sources(Default::default())),
                Query::Status => Ok(Response::Status(zerorgb_api::StatusInfo {
                    version: "0.0.0".into(),
                    uptime_secs: 0,
                    device_count: 0,
                    plugin_count: 0,
                    plugin_dirs: Vec::new(),
                })),
            }
        }
        fn subscribe(&self) -> broadcast::Receiver<Event> {
            broadcast::channel(4).1
        }
    }

    #[test]
    fn validate_config_rejects_port_zero_with_key() {
        let err = validate_config(OpenRgbConfig {
            port: 0,
            ..Default::default()
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(err.key.as_deref(), Some("errors.openrgb.invalidConfig"));
        assert!(err
            .params
            .as_ref()
            .and_then(|p| p.get("detail"))
            .is_some_and(|d| !d.is_empty()));
    }

    #[tokio::test]
    async fn start_server_emits_openrgb_status_and_shuts_down() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let (events, mut rx) = broadcast::channel(16);
        let handle = start_server(
            OpenRgbConfig {
                enabled: true,
                port,
                allow_lan: false,
                keep_last_colors: false,
            },
            Arc::new(DummyCp),
            None,
            events,
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut saw_listening = false;
        while tokio::time::Instant::now() < deadline && !saw_listening {
            if let Ok(Ok(AppEvent::OpenRgbStatus(OpenRgbStatus::Listening { addr }))) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
            {
                assert!(addr.ends_with(&format!(":{port}")));
                saw_listening = true;
            }
        }
        assert!(saw_listening);
        handle.shutdown();
    }
}

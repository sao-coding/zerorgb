//! Local HTTP API server lifecycle, configuration, and self-lockout guard for `zerorgb-service`.

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;
use zerorgb_api::{ControlPlane, Origin};

pub use zerorgb_http::{
    generate_token, AssetProvider, HttpConfig, HttpServerHandle, HttpStatus, ProfileProvider,
    ServerInfo,
};

use crate::error::{invalid_key, Result};
use crate::events::AppEvent;

/// Combined HTTP API settings, live status, and bearer token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpApiInfo {
    pub config: HttpConfig,
    pub status: HttpStatus,
    /// Present once the API has been enabled at least once.
    pub token: Option<String>,
}

/// Host control interface for the local HTTP API server (`zerorgb-http`).
pub trait HttpControl: Send + Sync {
    fn update_config(&self, config: HttpConfig);
    fn set_token(&self, token: String);
    fn status(&self) -> HttpStatus;
    fn shutdown(&self);
}

impl HttpControl for HttpServerHandle {
    fn update_config(&self, config: HttpConfig) {
        Self::update_config(self, config);
    }

    fn set_token(&self, token: String) {
        Self::set_token(self, token);
    }

    fn status(&self) -> HttpStatus {
        Self::status(self)
    }

    fn shutdown(&self) {
        Self::shutdown(self);
    }
}

/// Validate an [`HttpConfig`] update, rejecting requests over HTTP (`Origin::Api`) that try to
/// disable the HTTP API itself.
pub fn validate_config(config: HttpConfig, origin: Origin) -> Result<HttpConfig> {
    if origin == Origin::Api && !config.enabled {
        return Err(invalid_key(
            "errors.http.cannotDisableOverHttp",
            "HTTP API cannot be disabled over HTTP",
        ));
    }
    config
        .normalized_and_validated()
        .map_err(|e| invalid_key("errors.http.invalidConfig", e.clone()).with_param("detail", e))
}

/// Start [`HttpServerHandle`] emitting status changes onto `events`.
pub fn start_server(
    config: HttpConfig,
    token: String,
    cp: Arc<dyn ControlPlane>,
    profiles: Option<Arc<dyn ProfileProvider>>,
    assets: Option<Arc<dyn AssetProvider>>,
    info: ServerInfo,
    events: broadcast::Sender<AppEvent>,
) -> HttpServerHandle {
    let on_status: zerorgb_http::StatusCallback = Arc::new(move |st| {
        let _ = events.send(AppEvent::HttpStatus(st));
    });
    HttpServerHandle::start_with_assets(config, token, cp, profiles, assets, info, Some(on_status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use zerorgb_api::{ApiError, Command, ErrorCode, Event, Query, Response};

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
    fn validate_config_rejects_disabling_over_http_and_invalid_port() {
        let err = validate_config(
            HttpConfig {
                enabled: false,
                ..Default::default()
            },
            Origin::Api,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(
            err.key.as_deref(),
            Some("errors.http.cannotDisableOverHttp")
        );

        // Local UI and CLI are allowed to disable HTTP.
        assert!(validate_config(
            HttpConfig {
                enabled: false,
                ..Default::default()
            },
            Origin::Ui,
        )
        .is_ok());
        assert!(validate_config(
            HttpConfig {
                enabled: false,
                ..Default::default()
            },
            Origin::Cli,
        )
        .is_ok());

        let bad_port = validate_config(
            HttpConfig {
                enabled: true,
                port: 0,
                ..Default::default()
            },
            Origin::Api,
        )
        .unwrap_err();
        assert_eq!(bad_port.code, ErrorCode::InvalidArgument);
        assert_eq!(bad_port.key.as_deref(), Some("errors.http.invalidConfig"));
    }

    #[tokio::test]
    async fn start_server_emits_http_status_and_shuts_down() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);

        let (events, mut rx) = broadcast::channel(16);
        let handle = start_server(
            HttpConfig {
                enabled: true,
                port,
                allow_lan: false,
                allowed_origins: vec![],
            },
            generate_token(),
            Arc::new(DummyCp),
            None,
            None,
            ServerInfo::detect("0.3.2"),
            events,
        );

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut saw_listening = false;
        while tokio::time::Instant::now() < deadline && !saw_listening {
            if let Ok(Ok(AppEvent::HttpStatus(HttpStatus::Listening { addr }))) =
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

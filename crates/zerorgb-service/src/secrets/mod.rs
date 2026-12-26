//! Secret storage abstraction (`SecretStore`) with keyring, 0600 file fallback, and in-memory
//! implementations.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(windows)]
use self::windows as platform;

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use zerorgb_api::{ApiError, ErrorCode};
use zerorgb_core::AppPaths;

const DEFAULT_KEYRING_SERVICE: &str = "zerorgb";

/// Logical keys stored by [`SecretStore`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    HttpToken,
    MqttPassword,
    MqttBuiltinPassword,
}

impl SecretKey {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HttpToken => "http_api_token",
            Self::MqttPassword => "mqtt_password",
            Self::MqttBuiltinPassword => "mqtt_builtin_password",
        }
    }
}

/// Persists sensitive credentials outside `config.json`.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: SecretKey) -> Result<Option<String>, ApiError>;
    fn set(&self, key: SecretKey, value: Option<&str>) -> Result<(), ApiError>;
}

/// In-memory [`SecretStore`] for unit tests.
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    values: Mutex<HashMap<SecretKey, String>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, key: SecretKey) -> Result<Option<String>, ApiError> {
        let guard = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(guard.get(&key).cloned())
    }

    fn set(&self, key: SecretKey, value: Option<&str>) -> Result<(), ApiError> {
        let mut guard = self.values.lock().unwrap_or_else(PoisonError::into_inner);
        match value.filter(|s| !s.is_empty()) {
            Some(v) => {
                guard.insert(key, v.to_owned());
            }
            None => {
                guard.remove(&key);
            }
        }
        Ok(())
    }
}

/// JSON-backed [`SecretStore`] writing atomically with `0600` permissions on Unix.
#[derive(Debug)]
pub struct FileSecretStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl FileSecretStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lock: Mutex::new(()),
        }
    }

    pub fn from_paths(paths: &AppPaths) -> Self {
        Self::new(paths.secrets_file())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read_map(&self) -> Result<BTreeMap<String, String>, ApiError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                ApiError::new(
                    ErrorCode::Internal,
                    format!("failed to parse secrets file: {e}"),
                )
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(ApiError::new(
                ErrorCode::Internal,
                format!("failed to read secrets file: {e}"),
            )),
        }
    }
}

impl SecretStore for FileSecretStore {
    fn get(&self, key: SecretKey) -> Result<Option<String>, ApiError> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let map = self.read_map()?;
        Ok(map.get(key.as_str()).filter(|s| !s.is_empty()).cloned())
    }

    fn set(&self, key: SecretKey, value: Option<&str>) -> Result<(), ApiError> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut map = self.read_map()?;
        match value.filter(|s| !s.is_empty()) {
            Some(v) => {
                map.insert(key.as_str().to_owned(), v.to_owned());
            }
            None => {
                map.remove(key.as_str());
            }
        }
        let bytes = serde_json::to_vec_pretty(&map).map_err(|e| {
            ApiError::new(
                ErrorCode::Internal,
                format!("failed to serialize secrets: {e}"),
            )
        })?;
        platform::write_secret_file_atomic(&self.path, &bytes).map_err(|e| {
            ApiError::new(
                ErrorCode::Internal,
                format!("failed to write secrets file: {e}"),
            )
        })
    }
}

/// [`SecretStore`] backed by the OS keyring with transparent fallback to [`FileSecretStore`].
#[derive(Debug)]
pub struct KeyringWithFileFallback {
    service: String,
    fallback: FileSecretStore,
}

impl KeyringWithFileFallback {
    pub fn new(service: impl Into<String>, fallback: FileSecretStore) -> Self {
        Self {
            service: service.into(),
            fallback,
        }
    }

    pub fn from_paths(paths: &AppPaths) -> Self {
        Self::new(DEFAULT_KEYRING_SERVICE, FileSecretStore::from_paths(paths))
    }

    pub fn fallback(&self) -> &FileSecretStore {
        &self.fallback
    }
}

impl SecretStore for KeyringWithFileFallback {
    fn get(&self, key: SecretKey) -> Result<Option<String>, ApiError> {
        match keyring::Entry::new(&self.service, key.as_str()) {
            Ok(entry) => match entry.get_password() {
                Ok(v) if !v.is_empty() => Ok(Some(v)),
                Ok(_) => Ok(None),
                Err(keyring::Error::NoEntry) => self.fallback.get(key),
                Err(e) => {
                    tracing::warn!(
                        key = key.as_str(),
                        "keyring read unavailable ({e}); reading from file fallback"
                    );
                    self.fallback.get(key)
                }
            },
            Err(e) => {
                tracing::warn!(
                    key = key.as_str(),
                    "keyring entry unavailable ({e}); reading from file fallback"
                );
                self.fallback.get(key)
            }
        }
    }

    fn set(&self, key: SecretKey, value: Option<&str>) -> Result<(), ApiError> {
        let normalized = value.filter(|s| !s.is_empty());
        match keyring::Entry::new(&self.service, key.as_str()) {
            Ok(entry) => {
                let res = match normalized {
                    Some(v) => entry.set_password(v),
                    None => match entry.delete_credential() {
                        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                        Err(e) => Err(e),
                    },
                };
                match res {
                    Ok(()) => {
                        if self.fallback.path().exists() {
                            let _ = self.fallback.set(key, None);
                        }
                        Ok(())
                    }
                    Err(e) => {
                        tracing::warn!(
                            key = key.as_str(),
                            "keyring write unavailable ({e}); using file fallback"
                        );
                        self.fallback.set(key, normalized)
                    }
                }
            }
            Err(e) => {
                tracing::warn!(
                    key = key.as_str(),
                    "keyring entry unavailable ({e}); using file fallback"
                );
                self.fallback.set(key, normalized)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_secret_store_round_trip() {
        let store = MemorySecretStore::new();
        assert_eq!(store.get(SecretKey::HttpToken).unwrap(), None);
        store.set(SecretKey::HttpToken, Some("tok-123")).unwrap();
        assert_eq!(
            store.get(SecretKey::HttpToken).unwrap().as_deref(),
            Some("tok-123")
        );
        store.set(SecretKey::HttpToken, Some("")).unwrap();
        assert_eq!(store.get(SecretKey::HttpToken).unwrap(), None);
        store.set(SecretKey::MqttPassword, Some("pw-456")).unwrap();
        store.set(SecretKey::MqttPassword, None).unwrap();
        assert_eq!(store.get(SecretKey::MqttPassword).unwrap(), None);
    }

    #[test]
    fn file_secret_store_round_trip_and_isolation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("secrets.json");
        let store = FileSecretStore::new(&path);

        assert_eq!(store.get(SecretKey::HttpToken).unwrap(), None);
        assert_eq!(store.get(SecretKey::MqttPassword).unwrap(), None);
        assert_eq!(store.get(SecretKey::MqttBuiltinPassword).unwrap(), None);

        store
            .set(SecretKey::HttpToken, Some("http-secret"))
            .unwrap();
        store
            .set(SecretKey::MqttPassword, Some("mqtt-secret"))
            .unwrap();
        store
            .set(SecretKey::MqttBuiltinPassword, Some("builtin-secret"))
            .unwrap();

        let reloaded = FileSecretStore::new(&path);
        assert_eq!(
            reloaded.get(SecretKey::HttpToken).unwrap().as_deref(),
            Some("http-secret")
        );
        assert_eq!(
            reloaded.get(SecretKey::MqttPassword).unwrap().as_deref(),
            Some("mqtt-secret")
        );
        assert_eq!(
            reloaded
                .get(SecretKey::MqttBuiltinPassword)
                .unwrap()
                .as_deref(),
            Some("builtin-secret")
        );

        // Removing one key preserves the others; empty string deletes.
        store.set(SecretKey::MqttPassword, None).unwrap();
        store.set(SecretKey::HttpToken, Some("")).unwrap();
        assert_eq!(reloaded.get(SecretKey::HttpToken).unwrap(), None);
        assert_eq!(reloaded.get(SecretKey::MqttPassword).unwrap(), None);
        assert_eq!(
            reloaded
                .get(SecretKey::MqttBuiltinPassword)
                .unwrap()
                .as_deref(),
            Some("builtin-secret")
        );
    }

    #[cfg(all(test, unix))]
    #[test]
    fn file_secret_store_sets_0600_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sec").join("secrets.json");
        let store = FileSecretStore::new(&path);
        store.set(SecretKey::HttpToken, Some("secret")).unwrap();

        let file_mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
    }
}

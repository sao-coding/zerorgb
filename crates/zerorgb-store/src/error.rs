use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The embedded index public key is still the placeholder.
    #[error("the plugin store is not configured (no index signing key embedded in this build)")]
    NotConfigured,
    #[error("network: {0}")]
    Network(String),
    #[error("index signature: {0}")]
    Signature(String),
    #[error("index: {0}")]
    Index(String),
    #[error("version: {0}")]
    Version(String),
    #[error("package: {0}")]
    Package(String),
    #[error("checksum mismatch: {0}")]
    Checksum(String),
    #[error("{0}")]
    Incompatible(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Stable machine readable kind for the UI (it translates these).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    NotConfigured,
    Network,
    Signature,
    Index,
    Package,
    Checksum,
    Incompatible,
    NotFound,
    Io,
}

impl StoreError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            StoreError::NotConfigured => ErrorKind::NotConfigured,
            StoreError::Network(_) => ErrorKind::Network,
            StoreError::Signature(_) => ErrorKind::Signature,
            StoreError::Index(_) | StoreError::Version(_) => ErrorKind::Index,
            StoreError::Package(_) => ErrorKind::Package,
            StoreError::Checksum(_) => ErrorKind::Checksum,
            StoreError::Incompatible(_) => ErrorKind::Incompatible,
            StoreError::NotFound(_) => ErrorKind::NotFound,
            StoreError::Io(_) => ErrorKind::Io,
        }
    }
}

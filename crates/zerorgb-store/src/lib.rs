//! zerorgb plugin store: a signed index of plugins (published by CI), download / install /
//! uninstall into `%APPDATA%\zerorgb\plugins`, updates and device recommendations.
//! See `docs/plugin-store.md`.

mod error;
mod index;
mod install;
mod recommend;
mod store;

pub use error::{ErrorKind, StoreError};
pub use index::*;
pub use install::{
    extract_zip, install_package, uninstall_package, write_atomic, InstalledFile, InstalledRecord,
};
pub use recommend::{matching_devices, rule_matches, DeviceHint};
pub use store::*;

/// Where CI publishes the index (rolling release `plugins-index`).
pub const DEFAULT_INDEX_URL: &str =
    "https://github.com/sao-coding/zerorgb/releases/download/plugins-index/index.json";

/// Directory URL the plugin zips are published under.
pub const DEFAULT_BASE_URL: &str =
    "https://github.com/sao-coding/zerorgb/releases/download/plugins-index";

/// Placeholder of [`INDEX_PUBKEY`] until the owner generates the signing key pair
/// (`plugin-index keygen`, see docs/plugin-store.md).
pub const PUBKEY_PLACEHOLDER: &str = "REPLACE_WITH_INDEX_PUBLIC_KEY";

/// Minisign (Ed25519) public key the index signature is checked against: the base64 line of
/// the `.pub` file. The private half lives only in the CI secret `ZERORGB_INDEX_SIGNING_KEY`.
pub const INDEX_PUBKEY: &str = "RWR8e3j7SR0aNiVSautH7tfuRew/BGfVYPe6zEnHOg8bEju05ZCtxRIK";

#[cfg(test)]
mod tests;

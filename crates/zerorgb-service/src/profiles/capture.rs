//! Captures live device states from the runtime into profile snapshots.

use zerorgb_api::{ControlPlane, Query, Response};
use zerorgb_runtime::Runtime;

use super::types::DeviceProfile;
use crate::error::{internal_key, Result};

/// Snapshot the current state of every device.
pub fn capture(rt: &Runtime) -> Result<Vec<DeviceProfile>> {
    let Response::Devices(devs) = rt.query(Query::Devices)? else {
        return Err(internal_key(
            "errors.runtime.unexpectedResponse",
            "unexpected response",
        ));
    };
    Ok(devs
        .into_iter()
        .map(|d| DeviceProfile::from_snapshot(&d))
        .collect())
}

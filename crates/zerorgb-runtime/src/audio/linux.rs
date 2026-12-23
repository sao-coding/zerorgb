//! Not supported yet: the signal reads silence.

use super::Capture;

pub struct Stream;

pub fn list_devices() -> Vec<zerorgb_api::AudioDeviceOption> {
    Vec::new()
}

pub fn wanted_id(_wanted: Option<&str>) -> Option<String> {
    None
}

pub fn open(_wanted: Option<&str>) -> Result<Capture, String> {
    Err("not supported on this platform".into())
}

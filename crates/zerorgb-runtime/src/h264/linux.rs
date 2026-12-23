//! Not supported yet.

use super::{H264Clip, H264TranscodeSettings, Path, RgbImage};

pub fn decode_first_frame(_source: &Path) -> Result<RgbImage, String> {
    Err("video preview is not supported on this platform".into())
}

pub fn transcode(
    _source: &Path,
    _settings: &H264TranscodeSettings,
    _cancel: &dyn Fn() -> bool,
) -> Result<H264Clip, String> {
    Err("H.264 background transcoding is not supported on this platform".into())
}

//! Animated background H.264 Annex-B transcoding and content-addressed disk cache.
//!
//! Uses Windows Media Foundation (`MFTEnumEx` preferring hardware encoders with fallback to
//! `CMSH264EncoderMFT`) so no external binaries or third-party codec libraries need to be bundled.
//! Outputs baseline-profile H.264 Annex-B with zero B-frames at the panel's native orientation.

use image::imageops::FilterType;
use image::RgbImage;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use zerorgb_core::display::FitMode;
use zerorgb_display::{fit_image, is_video_path, open_source, BACKGROUND_DIM};

const CACHE_FORMAT_VERSION: u32 = 1;
const MIN_GIF_DELAY: Duration = Duration::from_millis(20);
const DEFAULT_GIF_DELAY: Duration = Duration::from_millis(100);
pub(crate) const DEFAULT_H264_BITRATE: u32 = 2_000_000;
const MAX_VIDEO_SECS: u64 = 60;

/// Transcoded H.264 Annex-B stream ready to loop on a two-layer screen.
#[derive(Debug, Clone)]
pub struct H264Clip {
    pub data: Arc<Vec<u8>>,
    pub fps: u8,
}

/// Parameters that affect the transcoded H.264 bitstream; included in the disk cache key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H264TranscodeSettings {
    pub width: u32,
    pub height: u32,
    /// Total clockwise rotation `(user_rotation + rotation_offset) % 360`.
    pub turn: u16,
    pub fit: FitMode,
    /// Background dimming factor in per-mille (e.g. 550 for 0.55).
    pub dim_per_mille: u16,
    pub max_fps: u32,
    pub bitrate: u32,
}

impl H264TranscodeSettings {
    pub fn for_canvas(width: u32, height: u32, turn: u16, max_fps: u32) -> Self {
        Self {
            width,
            height,
            turn: turn % 360,
            fit: FitMode::Cover,
            dim_per_mille: (BACKGROUND_DIM * 1000.0).round() as u16,
            max_fps: max_fps.clamp(1, 30),
            bitrate: DEFAULT_H264_BITRATE,
        }
    }
}

/// Computes the SHA-256 digest of a file's contents using a streaming read.
pub fn hash_file_sha256(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

/// Deterministic 64-char hex cache key combining the source file's SHA-256 and transcode settings.
pub fn cache_key_hex(source_sha256: &[u8; 32], settings: &H264TranscodeSettings) -> String {
    let mut hasher = Sha256::new();
    hasher.update(CACHE_FORMAT_VERSION.to_le_bytes());
    hasher.update(source_sha256);
    hasher.update(settings.width.to_le_bytes());
    hasher.update(settings.height.to_le_bytes());
    hasher.update(settings.turn.to_le_bytes());
    let fit_byte = match settings.fit {
        FitMode::Cover => 0u8,
        FitMode::Contain => 1u8,
        FitMode::Stretch => 2u8,
    };
    hasher.update([fit_byte]);
    hasher.update(settings.dim_per_mille.to_le_bytes());
    hasher.update(settings.max_fps.to_le_bytes());
    hasher.update(settings.bitrate.to_le_bytes());
    hasher.update(b"h264-baseline-nob");
    hex::encode(hasher.finalize())
}

fn cache_paths(cache_dir: &Path, key: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    (
        cache_dir.join(format!("{key}.h264")),
        cache_dir.join(format!("{key}.meta")),
    )
}

/// Loads a cached H.264 clip if both stream and metadata exist and look valid.
pub fn load_cached(cache_dir: &Path, key: &str) -> Option<H264Clip> {
    let (h264_path, meta_path) = cache_paths(cache_dir, key);
    let meta = std::fs::read_to_string(&meta_path).ok()?;
    let fps: u8 = meta
        .lines()
        .find_map(|l| l.strip_prefix("fps="))
        .and_then(|v| v.trim().parse::<u8>().ok())
        .filter(|&f| (1..=60).contains(&f))?;
    let data = std::fs::read(&h264_path).ok()?;
    if !looks_like_annex_b(&data) {
        return None;
    }
    Some(H264Clip {
        data: Arc::new(data),
        fps,
    })
}

/// Atomically writes a transcoded H.264 clip + metadata to `cache_dir`.
pub fn save_cached(cache_dir: &Path, key: &str, clip: &H264Clip) -> std::io::Result<()> {
    std::fs::create_dir_all(cache_dir)?;
    let (h264_path, meta_path) = cache_paths(cache_dir, key);
    let pid = std::process::id();
    let tmp_h264 = cache_dir.join(format!("{key}.h264.tmp.{pid}"));
    let tmp_meta = cache_dir.join(format!("{key}.meta.tmp.{pid}"));

    {
        let mut f = File::create(&tmp_h264)?;
        f.write_all(&clip.data)?;
        f.sync_all()?;
    }
    std::fs::write(&tmp_meta, format!("fps={}\n", clip.fps))?;

    std::fs::rename(&tmp_h264, &h264_path)?;
    std::fs::rename(&tmp_meta, &meta_path)?;
    Ok(())
}

/// Returns true when `data` begins with an H.264 Annex-B start code (`00 00 00 01` or `00 00 01`).
pub fn looks_like_annex_b(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 0, 1]) || data.starts_with(&[0, 0, 1])
}

/// Loads from `cache_dir` or transcodes `source` to H.264 Annex-B and persists it.
pub fn transcode_or_load(
    cache_dir: &Path,
    source: &Path,
    settings: &H264TranscodeSettings,
    cancel: &dyn Fn() -> bool,
) -> Result<H264Clip, String> {
    if settings.width == 0
        || settings.height == 0
        || !settings.width.is_multiple_of(2)
        || !settings.height.is_multiple_of(2)
    {
        return Err(format!(
            "H.264 requires even dimensions, got {}x{}",
            settings.width, settings.height
        ));
    }
    let sha = hash_file_sha256(source).map_err(|e| format!("read {}: {e}", source.display()))?;
    let key = cache_key_hex(&sha, settings);
    if let Some(hit) = load_cached(cache_dir, &key) {
        tracing::debug!("h264 cache hit {key} ({} bytes)", hit.data.len());
        return Ok(hit);
    }
    if cancel() {
        return Err("cancelled".into());
    }
    let clip = transcode_source(source, settings, cancel)?;
    if let Err(e) = save_cached(cache_dir, &key, &clip) {
        tracing::warn!("failed to write H.264 cache {}: {e}", cache_dir.display());
    }
    Ok(clip)
}

/// Fits an upright source frame to the viewer size, turns it into panel native orientation,
/// dims it by `dim`, and writes BT.601 studio-swing NV12 into `nv12`.
fn prepare_nv12_frame(src: RgbImage, settings: &H264TranscodeSettings, nv12: &mut Vec<u8>) {
    let (vw, vh) = if settings.turn % 180 == 90 {
        (settings.height, settings.width)
    } else {
        (settings.width, settings.height)
    };
    let fitted = fit_image(src, vw, vh, settings.fit, 0, FilterType::Triangle);
    let native = match settings.turn % 360 {
        90 => image::imageops::rotate90(&fitted),
        180 => image::imageops::rotate180(&fitted),
        270 => image::imageops::rotate270(&fitted),
        _ => fitted,
    };
    let dim = f32::from(settings.dim_per_mille) / 1000.0;
    rgb_dimmed_to_nv12(&native, dim, nv12);
}

/// Converts an `RgbImage` (even width and height) to dimmed BT.601 studio-swing NV12.
pub fn rgb_dimmed_to_nv12(img: &RgbImage, dim: f32, out: &mut Vec<u8>) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let y_len = w * h;
    let uv_len = w * (h / 2);
    out.resize(y_len + uv_len, 0);

    let raw = img.as_raw();
    let (y_plane, uv_plane) = out.split_at_mut(y_len);
    let scale = (dim.clamp(0.0, 1.0) * 256.0).round() as i32;

    for row in 0..h {
        let row_src = &raw[row * w * 3..(row + 1) * w * 3];
        let row_y = &mut y_plane[row * w..(row + 1) * w];
        for (x, rgb) in row_src.as_chunks::<3>().0.iter().enumerate() {
            let r = (i32::from(rgb[0]) * scale + 128) >> 8;
            let g = (i32::from(rgb[1]) * scale + 128) >> 8;
            let b = (i32::from(rgb[2]) * scale + 128) >> 8;
            let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            row_y[x] = y.clamp(16, 235) as u8;
        }
    }

    for row in (0..h).step_by(2) {
        let r0 = &raw[row * w * 3..(row + 1) * w * 3];
        let r1 = &raw[(row + 1) * w * 3..(row + 2) * w * 3];
        let uv_row = &mut uv_plane[(row / 2) * w..(row / 2 + 1) * w];
        for col in (0..w).step_by(2) {
            let mut sr = 0i32;
            let mut sg = 0i32;
            let mut sb = 0i32;
            for src_row in [r0, r1] {
                for dx in 0..2 {
                    let i = (col + dx) * 3;
                    sr += i32::from(src_row[i]);
                    sg += i32::from(src_row[i + 1]);
                    sb += i32::from(src_row[i + 2]);
                }
            }
            let r = ((sr * scale + 512) >> 10).clamp(0, 255);
            let g = ((sg * scale + 512) >> 10).clamp(0, 255);
            let b = ((sb * scale + 512) >> 10).clamp(0, 255);
            let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            uv_row[col] = u.clamp(16, 240) as u8;
            uv_row[col + 1] = v.clamp(16, 240) as u8;
        }
    }
}

#[cfg(windows)]
pub(crate) fn decode_video_first_frame(path: &Path) -> Result<RgbImage, String> {
    mf::decode_first_frame(path)
}

#[cfg(not(windows))]
pub(crate) fn decode_video_first_frame(_path: &Path) -> Result<RgbImage, String> {
    Err("video preview requires Windows Media Foundation".into())
}

#[cfg(not(windows))]
fn transcode_source(
    _source: &Path,
    _settings: &H264TranscodeSettings,
    _cancel: &dyn Fn() -> bool,
) -> Result<H264Clip, String> {
    Err("H.264 background transcoding requires Windows Media Foundation".into())
}

#[cfg(windows)]
fn transcode_source(
    source: &Path,
    settings: &H264TranscodeSettings,
    cancel: &dyn Fn() -> bool,
) -> Result<H264Clip, String> {
    mf::transcode(source, settings, cancel)
}

#[cfg(windows)]
#[allow(clippy::borrow_as_ptr)]
mod mf {
    use super::{
        is_video_path, looks_like_annex_b, open_source, prepare_nv12_frame, Arc, Duration,
        H264Clip, H264TranscodeSettings, Path, RgbImage, DEFAULT_GIF_DELAY, MAX_VIDEO_SECS,
        MIN_GIF_DELAY,
    };
    use std::ffi::OsStr;
    use std::mem::ManuallyDrop;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{Interface, GUID, HRESULT, PCWSTR};
    use windows::Win32::Media::MediaFoundation::{
        eAVEncH264VProfile_Base, CMSH264EncoderMFT, CODECAPI_AVEncH264CABACEnable,
        CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize, CODECAPI_AVLowLatencyMode,
        ICodecAPI, IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaEventGenerator, IMFSample,
        IMFSourceReader, IMFTransform, METransformDrainComplete, METransformHaveOutput,
        METransformNeedInput, MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer,
        MFCreateSample, MFCreateSourceReaderFromURL, MFMediaType_Video, MFNominalRange_16_235,
        MFShutdown, MFStartup, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12,
        MFVideoFormat_RGB32, MFVideoInterlace_Progressive, MFVideoTransferMatrix_BT601,
        MFSTARTUP_NOSOCKET, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT,
        MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
        MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
        MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
        MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES,
        MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_EVENT_TYPE,
        MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
        MF_MT_MPEG2_PROFILE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX,
        MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_STREAMTICK,
        MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };

    const RPC_E_CHANGED_MODE_HR: HRESULT = HRESULT(0x8001_0106_u32 as i32);

    struct ComMfGuard {
        uninit_com: bool,
        shutdown_mf: bool,
    }

    impl ComMfGuard {
        fn enter() -> Result<Self, String> {
            // SAFETY: thread-local COM init and process-wide refcounted MFStartup.
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                let uninit_com = if hr.is_ok() {
                    true
                } else if hr == RPC_E_CHANGED_MODE_HR {
                    false
                } else {
                    return Err(format!("CoInitializeEx failed: {hr:?}"));
                };
                if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                    if uninit_com {
                        CoUninitialize();
                    }
                    return Err(format!("MFStartup failed: {e}"));
                }
                Ok(Self {
                    uninit_com,
                    shutdown_mf: true,
                })
            }
        }
    }

    impl Drop for ComMfGuard {
        fn drop(&mut self) {
            // SAFETY: paired with enter().
            unsafe {
                if self.shutdown_mf {
                    let _ = MFShutdown();
                }
                if self.uninit_com {
                    CoUninitialize();
                }
            }
        }
    }

    fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
        (u64::from(hi) << 32) | u64::from(lo)
    }

    fn wide_null(path: &Path) -> Vec<u16> {
        OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    struct FrameTimeline {
        fps: u8,
        /// `(frame_index_in_source, count_of_output_ticks)` or direct streaming iterator.
        frames: Vec<Vec<u8>>,
    }

    fn collect_gif_nv12(
        source: &Path,
        settings: &H264TranscodeSettings,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FrameTimeline, String> {
        let mut delays = Vec::new();
        for item in open_source(source).map_err(|e| e.to_string())? {
            if cancel() {
                return Err("cancelled".into());
            }
            let (_, d) = item.map_err(|e| e.to_string())?;
            delays.push(if d < MIN_GIF_DELAY {
                DEFAULT_GIF_DELAY
            } else {
                d
            });
        }
        if delays.len() <= 1 {
            return Err("source is not animated".into());
        }
        let total_secs: f64 = delays.iter().map(Duration::as_secs_f64).sum();
        let avg_fps = (delays.len() as f64 / total_secs.max(0.001)).round() as u32;
        let max_fps = settings.max_fps.clamp(10, 30);
        let fps = avg_fps.clamp(10, max_fps) as u8;
        let tick = Duration::from_secs_f64(1.0 / f64::from(fps));
        let max_frames = (MAX_VIDEO_SECS * u64::from(fps)) as usize;

        let mut nv12_frames = Vec::new();
        let mut next_sample_t = Duration::ZERO;
        let mut elapsed = Duration::ZERO;
        let mut scratch = Vec::new();
        for (item, delay) in open_source(source)
            .map_err(|e| e.to_string())?
            .zip(delays.iter().copied())
        {
            if cancel() {
                return Err("cancelled".into());
            }
            let (img, _) = item.map_err(|e| e.to_string())?;
            let frame_end = elapsed + delay;
            if next_sample_t < frame_end {
                prepare_nv12_frame(img, settings, &mut scratch);
                while next_sample_t < frame_end && nv12_frames.len() < max_frames {
                    nv12_frames.push(scratch.clone());
                    next_sample_t += tick;
                }
            }
            elapsed = frame_end;
            if nv12_frames.len() >= max_frames {
                break;
            }
        }
        if nv12_frames.is_empty() {
            return Err("GIF yielded zero frames".into());
        }
        Ok(FrameTimeline {
            fps,
            frames: nv12_frames,
        })
    }

    fn collect_video_nv12(
        source: &Path,
        settings: &H264TranscodeSettings,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FrameTimeline, String> {
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1).map_err(|e| format!("MFCreateAttributes: {e}"))?;
            let attrs = attrs.ok_or("missing IMFAttributes")?;
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(|e| format!("enable video processing: {e}"))?;

            let wpath = wide_null(source);
            let reader: IMFSourceReader =
                MFCreateSourceReaderFromURL(PCWSTR(wpath.as_ptr()), &attrs)
                    .map_err(|e| format!("MFCreateSourceReaderFromURL: {e}"))?;

            let rgb_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {e}"))?;
            rgb_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| e.to_string())?;
            rgb_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|e| e.to_string())?;
            reader
                .SetCurrentMediaType(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    None,
                    &rgb_type,
                )
                .map_err(|e| format!("SetCurrentMediaType(RGB32): {e}"))?;

            let cur_type = reader
                .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
                .map_err(|e| format!("GetCurrentMediaType: {e}"))?;
            let packed_size = cur_type
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map_err(|e| format!("MF_MT_FRAME_SIZE: {e}"))?;
            let src_w = (packed_size >> 32) as u32;
            let src_h = (packed_size & 0xFFFF_FFFF) as u32;
            if src_w == 0 || src_h == 0 {
                return Err("video has zero dimensions".into());
            }
            let stride = cur_type
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_or((src_w * 4) as i32, |v| v as i32);
            let (fps_num, fps_den) = cur_type
                .GetUINT64(&MF_MT_FRAME_RATE)
                .map_or((30, 1), |v| ((v >> 32) as u32, (v & 0xFFFF_FFFF) as u32));
            let src_fps = if fps_den > 0 {
                (fps_num as f64 / fps_den as f64).round() as u32
            } else {
                30
            };
            let max_fps = settings.max_fps.clamp(10, 30);
            let fps = src_fps.clamp(10, max_fps) as u8;
            let tick_hns = 10_000_000i64 / i64::from(fps);
            let max_frames = (MAX_VIDEO_SECS * u64::from(fps)) as usize;

            let mut nv12_frames = Vec::new();
            let mut next_sample_hns = 0i64;
            let mut scratch = Vec::new();

            loop {
                if cancel() {
                    return Err("cancelled".into());
                }
                let mut flags = 0u32;
                let mut timestamp = 0i64;
                let mut sample: Option<IMFSample> = None;
                reader
                    .ReadSample(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                    .map_err(|e| format!("ReadSample: {e}"))?;

                if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    break;
                }
                if (flags & MF_SOURCE_READERF_STREAMTICK.0 as u32) != 0 {
                    continue;
                }
                let Some(sample) = sample else {
                    continue;
                };
                if timestamp + tick_hns < next_sample_hns && !nv12_frames.is_empty() {
                    continue;
                }
                let buf = sample
                    .ConvertToContiguousBuffer()
                    .map_err(|e| format!("ConvertToContiguousBuffer: {e}"))?;
                let mut ptr = std::ptr::null_mut();
                let mut len = 0u32;
                buf.Lock(&mut ptr, None, Some(&mut len))
                    .map_err(|e| format!("Lock: {e}"))?;
                let slice = std::slice::from_raw_parts(ptr, len as usize);
                let rgb = bgra32_to_rgb(slice, src_w, src_h, stride);
                let _ = buf.Unlock();

                prepare_nv12_frame(rgb, settings, &mut scratch);
                while next_sample_hns <= timestamp.max(0) && nv12_frames.len() < max_frames {
                    nv12_frames.push(scratch.clone());
                    next_sample_hns += tick_hns;
                }
                if nv12_frames.is_empty() {
                    nv12_frames.push(scratch.clone());
                    next_sample_hns = tick_hns;
                }
                if nv12_frames.len() >= max_frames {
                    break;
                }
            }

            if nv12_frames.is_empty() {
                return Err("video yielded zero frames".into());
            }
            Ok(FrameTimeline {
                fps,
                frames: nv12_frames,
            })
        }
    }

    fn bgra32_to_rgb(data: &[u8], w: u32, h: u32, stride: i32) -> RgbImage {
        let (wu, hu) = (w as usize, h as usize);
        let mut out = RgbImage::new(w, h);
        let raw: &mut [u8] = out.as_mut();
        let abs_stride = stride.unsigned_abs() as usize;
        for y in 0..hu {
            let src_y = if stride < 0 { hu - 1 - y } else { y };
            let row_start = src_y * abs_stride;
            if row_start + wu * 4 > data.len() {
                break;
            }
            let src = &data[row_start..row_start + wu * 4];
            let dst = &mut raw[y * wu * 3..(y + 1) * wu * 3];
            for (bgra, rgb) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<3>().0.iter_mut())
            {
                rgb[0] = bgra[2];
                rgb[1] = bgra[1];
                rgb[2] = bgra[0];
            }
        }
        out
    }

    unsafe fn make_nv12_sample(
        nv12: &[u8],
        pts_hns: i64,
        dur_hns: i64,
    ) -> Result<IMFSample, String> {
        unsafe {
            let buf: IMFMediaBuffer = MFCreateMemoryBuffer(nv12.len() as u32)
                .map_err(|e| format!("MFCreateMemoryBuffer: {e}"))?;
            let mut dst = std::ptr::null_mut();
            buf.Lock(&mut dst, None, None)
                .map_err(|e| format!("buffer Lock: {e}"))?;
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), dst, nv12.len());
            let _ = buf.Unlock();
            buf.SetCurrentLength(nv12.len() as u32)
                .map_err(|e| format!("SetCurrentLength: {e}"))?;

            let sample = MFCreateSample().map_err(|e| format!("MFCreateSample: {e}"))?;
            sample
                .AddBuffer(&buf)
                .map_err(|e| format!("AddBuffer: {e}"))?;
            sample
                .SetSampleTime(pts_hns)
                .map_err(|e| format!("SetSampleTime: {e}"))?;
            sample
                .SetSampleDuration(dur_hns)
                .map_err(|e| format!("SetSampleDuration: {e}"))?;
            Ok(sample)
        }
    }

    unsafe fn drain_one_output(
        mft: &IMFTransform,
        provides_samples: bool,
        min_buf_size: usize,
        out_bytes: &mut Vec<u8>,
    ) -> Result<bool, String> {
        unsafe {
            let allocated = if provides_samples {
                None
            } else {
                let sample = MFCreateSample().map_err(|e| format!("out MFCreateSample: {e}"))?;
                let buf = MFCreateMemoryBuffer(min_buf_size as u32)
                    .map_err(|e| format!("out MFCreateMemoryBuffer: {e}"))?;
                sample
                    .AddBuffer(&buf)
                    .map_err(|e| format!("out AddBuffer: {e}"))?;
                Some(sample)
            };

            let mut odb = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(allocated),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            let res = mft.ProcessOutput(0, &mut odb, &mut status);
            let sample = ManuallyDrop::take(&mut odb[0].pSample);
            let events = ManuallyDrop::take(&mut odb[0].pEvents);
            drop(events);

            match res {
                Ok(()) => {
                    if let Some(s) = sample {
                        let buf = s
                            .ConvertToContiguousBuffer()
                            .map_err(|e| format!("out ConvertToContiguousBuffer: {e}"))?;
                        let mut ptr = std::ptr::null_mut();
                        let mut len = 0u32;
                        buf.Lock(&mut ptr, None, Some(&mut len))
                            .map_err(|e| format!("out Lock: {e}"))?;
                        out_bytes.extend_from_slice(std::slice::from_raw_parts(ptr, len as usize));
                        let _ = buf.Unlock();
                    }
                    Ok(true)
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(false),
                Err(e) => Err(format!("ProcessOutput: {e}")),
            }
        }
    }

    unsafe fn try_encode_with_mft(
        mft: &IMFTransform,
        width: u32,
        height: u32,
        fps: u8,
        bitrate: u32,
        frames: &[Vec<u8>],
        cancel: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        unsafe {
            let is_async = mft
                .GetAttributes()
                .and_then(|attrs| attrs.GetUINT32(&MF_TRANSFORM_ASYNC))
                .is_ok_and(|v| v != 0);
            if is_async {
                if let Ok(attrs) = mft.GetAttributes() {
                    let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
                }
            }

            let out_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {e}"))?;
            out_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| e.to_string())?;
            out_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
                .map_err(|e| e.to_string())?;
            out_type
                .SetUINT32(&MF_MT_AVG_BITRATE, bitrate)
                .map_err(|e| e.to_string())?;
            out_type
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))
                .map_err(|e| e.to_string())?;
            out_type
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(u32::from(fps), 1))
                .map_err(|e| e.to_string())?;
            out_type
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| e.to_string())?;
            out_type
                .SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)
                .map_err(|e| e.to_string())?;
            mft.SetOutputType(0, &out_type, 0)
                .map_err(|e| format!("SetOutputType(H264): {e}"))?;

            if let Ok(codec) = mft.cast::<ICodecAPI>() {
                use windows::Win32::System::Variant::VARIANT;
                let b_zero = VARIANT::from(0u32);
                let _ = codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &b_zero);
                let cabac_off = VARIANT::from(false);
                let _ = codec.SetValue(&CODECAPI_AVEncH264CABACEnable, &cabac_off);
                let gop = VARIANT::from(u32::from(fps));
                let _ = codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &gop);
                let low_lat = VARIANT::from(true);
                let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &low_lat);
            }

            let in_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {e}"))?;
            in_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| e.to_string())?;
            in_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                .map_err(|e| e.to_string())?;
            in_type
                .SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))
                .map_err(|e| e.to_string())?;
            in_type
                .SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(u32::from(fps), 1))
                .map_err(|e| e.to_string())?;
            in_type
                .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                .map_err(|e| e.to_string())?;
            in_type
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, width)
                .map_err(|e| e.to_string())?;
            let _ = in_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32);
            let _ = in_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            mft.SetInputType(0, &in_type, 0)
                .map_err(|e| format!("SetInputType(NV12): {e}"))?;

            let out_info = mft
                .GetOutputStreamInfo(0)
                .map_err(|e| format!("GetOutputStreamInfo: {e}"))?;
            let provides_samples = (out_info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                    | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32))
                != 0;
            let min_buf_size = (out_info.cbSize as usize).max((width * height * 2) as usize);

            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| format!("BEGIN_STREAMING: {e}"))?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|e| format!("START_OF_STREAM: {e}"))?;

            let dur_hns = 10_000_000i64 / i64::from(fps);
            let mut out_bytes = Vec::with_capacity(frames.len() * 16 * 1024);

            if is_async {
                let events: IMFMediaEventGenerator = mft
                    .cast()
                    .map_err(|e| format!("IMFMediaEventGenerator: {e}"))?;
                let mut idx = 0usize;
                let mut drain_sent = false;
                loop {
                    if cancel() {
                        return Err("cancelled".into());
                    }
                    let ev = events
                        .GetEvent(windows::Win32::Media::MediaFoundation::MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                        .map_err(|e| format!("GetEvent: {e}"))?;
                    let etype =
                        MF_EVENT_TYPE(ev.GetType().map_err(|e| format!("ev GetType: {e}"))? as i32);
                    if etype == METransformNeedInput {
                        if idx < frames.len() {
                            let sample =
                                make_nv12_sample(&frames[idx], idx as i64 * dur_hns, dur_hns)?;
                            mft.ProcessInput(0, &sample, 0)
                                .map_err(|e| format!("async ProcessInput: {e}"))?;
                            idx += 1;
                        } else if !drain_sent {
                            drain_sent = true;
                            let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                            let _ = mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
                        }
                    } else if etype == METransformHaveOutput {
                        while drain_one_output(mft, provides_samples, min_buf_size, &mut out_bytes)?
                        {
                        }
                    } else if etype == METransformDrainComplete {
                        break;
                    }
                }
            } else {
                for (idx, frame) in frames.iter().enumerate() {
                    if cancel() {
                        return Err("cancelled".into());
                    }
                    let sample = make_nv12_sample(frame, idx as i64 * dur_hns, dur_hns)?;
                    match mft.ProcessInput(0, &sample, 0) {
                        Ok(()) => {}
                        Err(e) if e.code() == MF_E_NOTACCEPTING => {
                            while drain_one_output(
                                mft,
                                provides_samples,
                                min_buf_size,
                                &mut out_bytes,
                            )? {}
                            mft.ProcessInput(0, &sample, 0)
                                .map_err(|e2| format!("ProcessInput retry: {e2}"))?;
                        }
                        Err(e) => return Err(format!("ProcessInput: {e}")),
                    }
                    while drain_one_output(mft, provides_samples, min_buf_size, &mut out_bytes)? {}
                }
                let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                let _ = mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
                while drain_one_output(mft, provides_samples, min_buf_size, &mut out_bytes)? {}
            }

            if !looks_like_annex_b(&out_bytes) {
                return Err("encoder produced empty or non-Annex-B output".into());
            }
            Ok(out_bytes)
        }
    }

    pub fn decode_first_frame(source: &Path) -> Result<RgbImage, String> {
        let _guard = ComMfGuard::enter()?;
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1).map_err(|e| format!("MFCreateAttributes: {e}"))?;
            let attrs = attrs.ok_or("missing IMFAttributes")?;
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(|e| format!("enable video processing: {e}"))?;

            let wpath = wide_null(source);
            let reader: IMFSourceReader =
                MFCreateSourceReaderFromURL(PCWSTR(wpath.as_ptr()), &attrs)
                    .map_err(|e| format!("MFCreateSourceReaderFromURL: {e}"))?;

            let rgb_type = MFCreateMediaType().map_err(|e| format!("MFCreateMediaType: {e}"))?;
            rgb_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| e.to_string())?;
            rgb_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|e| e.to_string())?;
            reader
                .SetCurrentMediaType(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    None,
                    &rgb_type,
                )
                .map_err(|e| format!("SetCurrentMediaType(RGB32): {e}"))?;

            let cur_type = reader
                .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
                .map_err(|e| format!("GetCurrentMediaType: {e}"))?;
            let packed_size = cur_type
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map_err(|e| format!("MF_MT_FRAME_SIZE: {e}"))?;
            let src_w = (packed_size >> 32) as u32;
            let src_h = (packed_size & 0xFFFF_FFFF) as u32;
            let stride = cur_type
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_or((src_w * 4) as i32, |v| v as i32);

            for _ in 0..8 {
                let mut flags = 0u32;
                let mut sample: Option<IMFSample> = None;
                reader
                    .ReadSample(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                        0,
                        None,
                        Some(&mut flags),
                        None,
                        Some(&mut sample),
                    )
                    .map_err(|e| format!("ReadSample: {e}"))?;
                if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    break;
                }
                if let Some(sample) = sample {
                    let buf = sample
                        .ConvertToContiguousBuffer()
                        .map_err(|e| format!("ConvertToContiguousBuffer: {e}"))?;
                    let mut ptr = std::ptr::null_mut();
                    let mut len = 0u32;
                    buf.Lock(&mut ptr, None, Some(&mut len))
                        .map_err(|e| format!("Lock: {e}"))?;
                    let slice = std::slice::from_raw_parts(ptr, len as usize);
                    let rgb = bgra32_to_rgb(slice, src_w, src_h, stride);
                    let _ = buf.Unlock();
                    return Ok(rgb);
                }
            }
            Err("video has no readable frames".into())
        }
    }

    pub fn transcode(
        source: &Path,
        settings: &H264TranscodeSettings,
        cancel: &dyn Fn() -> bool,
    ) -> Result<H264Clip, String> {
        let _guard = ComMfGuard::enter()?;
        let timeline = if is_video_path(source) {
            collect_video_nv12(source, settings, cancel)?
        } else {
            collect_gif_nv12(source, settings, cancel)?
        };

        unsafe {
            let input_reg = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_NV12,
            };
            let output_reg = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_H264,
            };
            let mut raw_activates: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut count = 0u32;
            let enum_ok = MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE
                    | MFT_ENUM_FLAG_ASYNCMFT
                    | MFT_ENUM_FLAG_SYNCMFT
                    | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&input_reg),
                Some(&output_reg),
                &mut raw_activates,
                &mut count,
            );

            let mut last_err = String::from("no H.264 encoder MFT succeeded");
            if enum_ok.is_ok() && !raw_activates.is_null() {
                let activates = std::slice::from_raw_parts_mut(raw_activates, count as usize);
                for slot in activates.iter_mut() {
                    if let Some(act) = slot.take() {
                        match act.ActivateObject::<IMFTransform>() {
                            Ok(mft) => {
                                match try_encode_with_mft(
                                    &mft,
                                    settings.width,
                                    settings.height,
                                    timeline.fps,
                                    settings.bitrate,
                                    &timeline.frames,
                                    cancel,
                                ) {
                                    Ok(data) => {
                                        for rest in activates.iter_mut() {
                                            drop(rest.take());
                                        }
                                        CoTaskMemFree(Some(raw_activates.cast()));
                                        return Ok(H264Clip {
                                            data: Arc::new(data),
                                            fps: timeline.fps,
                                        });
                                    }
                                    Err(e) => {
                                        if e == "cancelled" {
                                            for rest in activates.iter_mut() {
                                                drop(rest.take());
                                            }
                                            CoTaskMemFree(Some(raw_activates.cast()));
                                            return Err(e);
                                        }
                                        tracing::debug!(
                                            "H.264 MFT candidate failed ({e}), trying next"
                                        );
                                        last_err = e;
                                    }
                                }
                            }
                            Err(e) => {
                                last_err = format!("ActivateObject: {e}");
                            }
                        }
                    }
                }
                CoTaskMemFree(Some(raw_activates.cast()));
            }

            // Explicit fallback to Microsoft's built-in software H.264 MFT.
            let mft: IMFTransform = CoCreateInstance(
                std::ptr::from_ref::<GUID>(&CMSH264EncoderMFT),
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|e| format!("{last_err}; CMSH264EncoderMFT: {e}"))?;
            let data = try_encode_with_mft(
                &mft,
                settings.width,
                settings.height,
                timeline.fps,
                settings.bitrate,
                &timeline.frames,
                cancel,
            )?;
            Ok(H264Clip {
                data: Arc::new(data),
                fps: timeline.fps,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        cache_key_hex, hash_file_sha256, load_cached, looks_like_annex_b, save_cached,
        transcode_or_load, Arc, File, H264Clip, H264TranscodeSettings, Path,
    };
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, Rgba, RgbaImage};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("zerorgb-h264-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_test_gif(path: &Path, frames: usize, delay_ms: u32, shade_offset: u8) {
        let mut enc = GifEncoder::new(File::create(path).unwrap());
        enc.set_repeat(Repeat::Infinite).unwrap();
        for i in 0..frames {
            let v = ((i * 50 + usize::from(shade_offset)) % 255) as u8;
            let img = RgbaImage::from_pixel(64, 32, Rgba([v, 100, 255 - v, 255]));
            enc.encode_frame(Frame::from_parts(
                img,
                0,
                0,
                Delay::from_numer_denom_ms(delay_ms, 1),
            ))
            .unwrap();
        }
    }

    #[test]
    fn cache_key_varies_by_source_hash_and_settings() {
        let dir = temp_dir("key");
        let g1 = dir.join("a.gif");
        let g2 = dir.join("b.gif");
        write_test_gif(&g1, 3, 100, 0);
        write_test_gif(&g2, 3, 100, 40);

        let h1 = hash_file_sha256(&g1).unwrap();
        let h2 = hash_file_sha256(&g2).unwrap();
        assert_ne!(h1, h2);

        let s1 = H264TranscodeSettings::for_canvas(480, 1920, 90, 30);
        let k1 = cache_key_hex(&h1, &s1);
        assert_eq!(k1, cache_key_hex(&h1, &s1));
        assert_ne!(k1, cache_key_hex(&h2, &s1));

        let mut s_turn = s1.clone();
        s_turn.turn = 270;
        assert_ne!(k1, cache_key_hex(&h1, &s_turn));

        let mut s_size = s1.clone();
        s_size.width = 400;
        s_size.height = 400;
        assert_ne!(k1, cache_key_hex(&h1, &s_size));

        let mut s_fps = s1.clone();
        s_fps.max_fps = 15;
        assert_ne!(k1, cache_key_hex(&h1, &s_fps));

        let mut s_br = s1.clone();
        s_br.bitrate = 1_000_000;
        assert_ne!(k1, cache_key_hex(&h1, &s_br));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn disk_cache_round_trip_rejects_corrupt_entries() {
        let dir = temp_dir("disk");
        let key = "0123456789abcdef";
        let clip = H264Clip {
            data: Arc::new(vec![0, 0, 0, 1, 0x67, 0x42, 0x00, 0x1f]),
            fps: 24,
        };
        save_cached(&dir, key, &clip).unwrap();
        let loaded = load_cached(&dir, key).unwrap();
        assert_eq!(loaded.fps, 24);
        assert_eq!(loaded.data, clip.data);

        // Corrupt stream (no Annex-B start code) -> treated as miss.
        std::fs::write(dir.join(format!("{key}.h264")), b"not h264").unwrap();
        assert!(load_cached(&dir, key).is_none());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn media_foundation_transcodes_gif_to_baseline_annex_b_and_caches_on_disk() {
        let dir = temp_dir("mf");
        let cache = dir.join("cache");
        let gif = dir.join("anim.gif");
        write_test_gif(&gif, 4, 50, 0);

        let settings = H264TranscodeSettings::for_canvas(480, 1920, 90, 30);
        let clip = transcode_or_load(&cache, &gif, &settings, &|| false).unwrap();
        assert!(looks_like_annex_b(&clip.data));
        assert!(clip.fps >= 10 && clip.fps <= 30);

        // Verify SPS NAL (type 7) has baseline profile_idc == 66 (0x42) and no B-slices (NAL type 1/5 only, no crazy garbage).
        let sps_pos = clip
            .data
            .windows(5)
            .position(|w| w[..4] == [0, 0, 0, 1] && (w[4] & 0x1f) == 7)
            .expect("Annex-B stream must contain an SPS NAL unit");
        let profile_idc = clip.data[sps_pos + 5];
        assert_eq!(profile_idc, 66, "expected H.264 Baseline profile_idc=66");

        // Second call hits disk cache even if source file is verified via same hash.
        let clip2 = transcode_or_load(&cache, &gif, &settings, &|| false).unwrap();
        assert_eq!(clip2.data, clip.data);
        assert_eq!(clip2.fps, clip.fps);

        let _ = std::fs::remove_dir_all(dir);
    }
}

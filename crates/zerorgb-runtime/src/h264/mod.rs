//! Animated background H.264 Annex-B transcoding and content-addressed disk cache.
//!
//! Outputs baseline-profile H.264 Annex-B with zero B-frames at the panel's native orientation.

#[cfg(feature = "video-transcode")]
use image::imageops::FilterType;
#[cfg(feature = "video-transcode")]
use image::RgbImage;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::sync::Arc;
#[cfg(feature = "video-transcode")]
use std::time::Duration;
use zerorgb_core::display::FitMode;
use zerorgb_display::BACKGROUND_DIM;
#[cfg(feature = "video-transcode")]
use zerorgb_display::{fit_image, open_source};

#[cfg(feature = "video-transcode")]
#[cfg(target_os = "linux")]
mod linux;
#[cfg(feature = "video-transcode")]
#[cfg(windows)]
mod windows;

#[cfg(feature = "video-transcode")]
#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(feature = "video-transcode")]
#[cfg(windows)]
use self::windows as platform;

#[cfg(feature = "video-transcode")]
mod backend {
    use super::{platform, H264Clip, H264TranscodeSettings, Path, RgbImage};

    pub(super) fn is_supported() -> bool {
        platform::is_available()
    }

    pub(super) fn decode_first_frame(path: &Path) -> Result<RgbImage, String> {
        platform::decode_first_frame(path)
    }

    pub(super) fn transcode(
        source: &Path,
        settings: &H264TranscodeSettings,
        cancel: &dyn Fn() -> bool,
    ) -> Result<H264Clip, String> {
        platform::transcode(source, settings, cancel)
    }
}

#[cfg(not(feature = "video-transcode"))]
mod backend {
    use super::{H264Clip, H264TranscodeSettings, Path};

    pub(super) fn is_supported() -> bool {
        false
    }

    pub(super) fn transcode(
        _source: &Path,
        _settings: &H264TranscodeSettings,
        _cancel: &dyn Fn() -> bool,
    ) -> Result<H264Clip, String> {
        Err("video transcoding is not enabled in this build".into())
    }
}

const CACHE_FORMAT_VERSION: u32 = 1;
/// Limit of the clip cache on disk; the clips not used for the longest time go first.
pub(crate) const MAX_CACHE_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(feature = "video-transcode")]
const MIN_GIF_DELAY: Duration = Duration::from_millis(20);
#[cfg(feature = "video-transcode")]
const DEFAULT_GIF_DELAY: Duration = Duration::from_millis(100);
pub(crate) const DEFAULT_H264_BITRATE: u32 = 2_000_000;
#[cfg(feature = "video-transcode")]
const MAX_VIDEO_SECS: u64 = 60;

/// Returns `true` when H.264 video transcoding is compiled in and available on this host.
pub fn is_supported() -> bool {
    backend::is_supported()
}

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

/// Deletes the clips used longest ago until the rest fits in `max_bytes`.
pub(crate) fn prune_cache(cache_dir: &Path, max_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return;
    };
    let mut clips: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().extension().is_none_or(|x| x != "meta"))
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    clips.sort_by_key(|(used, ..)| std::cmp::Reverse(*used));
    let mut total = 0;
    for (_, len, path) in clips {
        total += len;
        if total > max_bytes {
            let _ = std::fs::remove_file(path.with_extension("meta"));
            let _ = std::fs::remove_file(path);
        }
    }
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
        // The time of the last use decides what `prune_cache` keeps.
        let _ = File::options()
            .write(true)
            .open(cache_paths(cache_dir, &key).0)
            .and_then(|f| f.set_modified(std::time::SystemTime::now()));
        return Ok(hit);
    }
    if cancel() {
        return Err("cancelled".into());
    }
    let clip = transcode_source(source, settings, cancel)?;
    if let Err(e) = save_cached(cache_dir, &key, &clip) {
        tracing::warn!("failed to write H.264 cache {}: {e}", cache_dir.display());
    }
    prune_cache(cache_dir, MAX_CACHE_BYTES);
    Ok(clip)
}

/// Fits an upright source frame to the viewer size, turns it into panel native orientation,
/// dims it by `dim`, and writes BT.601 studio-swing NV12 into `nv12`.
#[cfg(feature = "video-transcode")]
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
#[cfg(feature = "video-transcode")]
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

#[cfg(feature = "video-transcode")]
pub(crate) fn decode_video_first_frame(path: &Path) -> Result<image::RgbImage, String> {
    backend::decode_first_frame(path)
}

#[cfg(not(feature = "video-transcode"))]
pub(crate) fn decode_video_first_frame(_path: &Path) -> Result<image::RgbImage, String> {
    Err("video transcoding is not enabled in this build".into())
}

fn transcode_source(
    source: &Path,
    settings: &H264TranscodeSettings,
    cancel: &dyn Fn() -> bool,
) -> Result<H264Clip, String> {
    backend::transcode(source, settings, cancel)
}

/// Takes the frame rate of the clip and the next NV12 frame.
#[cfg(feature = "video-transcode")]
type Emit<'a, E> = dyn FnMut(u8, &[u8]) -> Result<(), E> + 'a;

/// Calls `emit(fps, nv12)` for every frame of a GIF clip, at an even rate. `source_error` turns a
/// problem with the file, or a cancel, into the error type of `emit`.
#[cfg(feature = "video-transcode")]
fn resample_gif<E>(
    source: &Path,
    settings: &H264TranscodeSettings,
    cancel: &dyn Fn() -> bool,
    source_error: impl Fn(String) -> E,
    emit: &mut Emit<'_, E>,
) -> Result<(), E> {
    let open = || open_source(source).map_err(|e| source_error(e.to_string()));
    let mut delays = Vec::new();
    for item in open()? {
        if cancel() {
            return Err(source_error("cancelled".into()));
        }
        let (_, d) = item.map_err(|e| source_error(e.to_string()))?;
        delays.push(if d < MIN_GIF_DELAY {
            DEFAULT_GIF_DELAY
        } else {
            d
        });
    }
    if delays.len() <= 1 {
        return Err(source_error("source is not animated".into()));
    }
    let total_secs: f64 = delays.iter().map(Duration::as_secs_f64).sum();
    let avg_fps = (delays.len() as f64 / total_secs.max(0.001)).round() as u32;
    let max_fps = settings.max_fps.clamp(10, 30);
    let fps = avg_fps.clamp(10, max_fps) as u8;
    let tick = Duration::from_secs_f64(1.0 / f64::from(fps));
    let max_frames = MAX_VIDEO_SECS * u64::from(fps);

    let mut sent = 0u64;
    let mut next_sample_t = Duration::ZERO;
    let mut elapsed = Duration::ZERO;
    let mut nv12 = Vec::new();
    for (item, delay) in open()?.zip(delays.iter().copied()) {
        if cancel() {
            return Err(source_error("cancelled".into()));
        }
        let (img, _) = item.map_err(|e| source_error(e.to_string()))?;
        let frame_end = elapsed + delay;
        if next_sample_t < frame_end {
            prepare_nv12_frame(img, settings, &mut nv12);
            while next_sample_t < frame_end && sent < max_frames {
                emit(fps, &nv12)?;
                sent += 1;
                next_sample_t += tick;
            }
        }
        elapsed = frame_end;
        if sent >= max_frames {
            break;
        }
    }
    if sent == 0 {
        return Err(source_error("GIF yielded zero frames".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        cache_key_hex, hash_file_sha256, load_cached, prune_cache, save_cached, Arc, File,
        H264Clip, H264TranscodeSettings, Path,
    };
    #[cfg(feature = "video-transcode")]
    use super::{looks_like_annex_b, transcode_or_load};
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame, Rgba, RgbaImage};

    pub(super) fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("zerorgb-h264-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn prune_removes_the_clips_used_longest_ago() {
        let dir = temp_dir("prune");
        let clip = H264Clip {
            data: Arc::new([&[0, 0, 0, 1][..], &[7; 96][..]].concat()),
            fps: 30,
        };
        let now = std::time::SystemTime::now();
        for (key, age) in [("old", 300), ("mid", 200), ("new", 100)] {
            save_cached(&dir, key, &clip).unwrap();
            File::options()
                .write(true)
                .open(dir.join(format!("{key}.h264")))
                .unwrap()
                .set_modified(now - std::time::Duration::from_secs(age))
                .unwrap();
        }
        prune_cache(&dir, 300);
        assert!(load_cached(&dir, "old").is_some());
        prune_cache(&dir, 250);
        assert!(load_cached(&dir, "old").is_none());
        assert!(!dir.join("old.meta").exists());
        assert!(load_cached(&dir, "mid").is_some());
        assert!(load_cached(&dir, "new").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    pub(super) fn write_test_gif(path: &Path, frames: usize, delay_ms: u32, shade_offset: u8) {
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

    /// Checks what the panels need and returns the number of frames.
    #[cfg(feature = "video-transcode")]
    pub(super) fn assert_plain_baseline(data: &[u8]) -> usize {
        assert!(looks_like_annex_b(data));
        let nals: Vec<&[u8]> = data
            .windows(3)
            .enumerate()
            .filter(|(_, w)| *w == [0, 0, 1])
            .map(|(i, _)| &data[i + 3..])
            .collect();
        let sps = nals
            .iter()
            .find(|n| n[0] & 0x1f == 7)
            .expect("the stream must contain an SPS");
        assert_eq!(sps[1], 66, "expected H.264 Baseline profile_idc=66");
        let mut frames = 0;
        for nal in nals.iter().filter(|n| matches!(n[0] & 0x1f, 1 | 5)) {
            // first_mb_in_slice and slice_type, both Exp-Golomb.
            let bits = u32::from_be_bytes([nal[1], nal[2], nal[3], nal[4]]);
            let mut at = 0;
            let mut golomb = || {
                let zeros = (bits << at).leading_zeros();
                let value = (bits << (at + zeros)) >> (31 - zeros);
                at += 2 * zeros + 1;
                value - 1
            };
            frames += usize::from(golomb() == 0);
            assert_ne!(golomb() % 5, 1, "B-slices are not allowed");
        }
        frames
    }

    #[cfg(not(feature = "video-transcode"))]
    #[test]
    fn transcode_reports_unsupported_when_feature_disabled() {
        let dir = temp_dir("disabled");
        let gif = dir.join("anim.gif");
        write_test_gif(&gif, 2, 50, 0);
        let settings = H264TranscodeSettings::for_canvas(480, 1920, 90, 30);
        let err =
            super::transcode_or_load(&dir.join("cache"), &gif, &settings, &|| false).unwrap_err();
        assert!(err.contains("not enabled"), "{err}");
        assert!(!super::is_supported());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(feature = "video-transcode")]
    #[test]
    fn transcodes_gif_to_baseline_annex_b_and_caches_on_disk() {
        let dir = temp_dir("mf");
        let cache = dir.join("cache");
        let gif = dir.join("anim.gif");
        write_test_gif(&gif, 4, 50, 0);

        let settings = H264TranscodeSettings::for_canvas(480, 1920, 90, 30);
        let clip = transcode_or_load(&cache, &gif, &settings, &|| false).unwrap();
        assert_eq!(clip.fps, 20);
        assert_eq!(assert_plain_baseline(&clip.data), 4);

        // Second call hits disk cache even if source file is verified via same hash.
        let clip2 = transcode_or_load(&cache, &gif, &settings, &|| false).unwrap();
        assert_eq!(clip2.data, clip.data);
        assert_eq!(clip2.fps, clip.fps);

        let _ = std::fs::remove_dir_all(dir);
    }
}

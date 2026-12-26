//! Windows Media Foundation (`MFTEnumEx` preferring hardware encoders with fallback to
//! `CMSH264EncoderMFT`), so no external binaries or third-party codec libraries need to be bundled.

#![allow(clippy::borrow_as_ptr)]

use super::{
    looks_like_annex_b, prepare_nv12_frame, resample_gif, Arc, H264Clip, H264TranscodeSettings,
    Path, RgbImage, MAX_VIDEO_SECS,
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
    MFShutdown, MFStartup, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoFormat_RGB32,
    MFVideoInterlace_Progressive, MFVideoTransferMatrix_BT601, MFSTARTUP_NOSOCKET,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_MESSAGE_COMMAND_DRAIN,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MF_EVENT_TYPE, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_SUBTYPE,
    MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_STREAMTICK, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED,
};
use zerorgb_display::is_video_path;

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
    let mut timeline = FrameTimeline {
        fps: 0,
        frames: Vec::new(),
    };
    resample_gif(source, settings, cancel, |e| e, &mut |fps, nv12| {
        timeline.fps = fps;
        timeline.frames.push(nv12.to_vec());
        Ok(())
    })?;
    Ok(timeline)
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
        let reader: IMFSourceReader = MFCreateSourceReaderFromURL(PCWSTR(wpath.as_ptr()), &attrs)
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

unsafe fn make_nv12_sample(nv12: &[u8], pts_hns: i64, dur_hns: i64) -> Result<IMFSample, String> {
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
                        let sample = make_nv12_sample(&frames[idx], idx as i64 * dur_hns, dur_hns)?;
                        mft.ProcessInput(0, &sample, 0)
                            .map_err(|e| format!("async ProcessInput: {e}"))?;
                        idx += 1;
                    } else if !drain_sent {
                        drain_sent = true;
                        let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                        let _ = mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
                    }
                } else if etype == METransformHaveOutput {
                    while drain_one_output(mft, provides_samples, min_buf_size, &mut out_bytes)? {}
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
                        while drain_one_output(mft, provides_samples, min_buf_size, &mut out_bytes)?
                        {
                        }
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
        let reader: IMFSourceReader = MFCreateSourceReaderFromURL(PCWSTR(wpath.as_ptr()), &attrs)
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

pub fn is_available() -> bool {
    ComMfGuard::enter().is_ok()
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

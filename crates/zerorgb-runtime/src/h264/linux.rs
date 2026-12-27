//! GStreamer decodes the source and encodes the clip.
//!
//! The encoder comes from the plugins the distribution packages. The packages of the app depend on
//! one software encoder; the hardware encoders only cover systems without it.

use super::{
    looks_like_annex_b, prepare_nv12_frame, resample_gif, Arc, Duration, Emit, H264Clip,
    H264TranscodeSettings, Path, RgbImage, MAX_VIDEO_SECS,
};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSrc};
use gstreamer_video as gst_video;
use zerorgb_display::is_video_path;

/// How long one wait for GStreamer lasts before `cancel` is looked at again.
const POLL: gst::ClockTime = gst::ClockTime::from_mseconds(100);
/// No decoder output for this long means that the file cannot be decoded.
const DECODE_STALL: Duration = Duration::from_secs(20);
/// The same for the encoder; it only has to take small frames.
const ENCODE_STALL: Duration = Duration::from_secs(20);
/// Raw frames that may wait in front of the encoder.
const QUEUED_FRAMES: u64 = 4;

const CANCELLED: &str = "cancelled";

/// `(element, properties)`, best first. Every entry gives one IDR per second, no B-frames and no
/// CABAC. `{fps}`, `{bps}` and `{kbps}` are filled in; an older version of an element may lack a
/// property.
const ENCODERS: [(&str, &[(&str, &str)]); 5] = [
    (
        "x264enc",
        &[
            ("bitrate", "{kbps}"),
            ("key-int-max", "{fps}"),
            ("bframes", "0"),
            ("cabac", "false"),
            ("speed-preset", "medium"),
        ],
    ),
    (
        "openh264enc",
        &[
            ("bitrate", "{bps}"),
            ("gop-size", "{fps}"),
            ("rate-control", "bitrate"),
        ],
    ),
    (
        "vah264enc",
        &[
            ("bitrate", "{kbps}"),
            ("key-int-max", "{fps}"),
            ("b-frames", "0"),
            ("cabac", "false"),
        ],
    ),
    (
        "vaapih264enc",
        &[
            ("bitrate", "{kbps}"),
            ("keyframe-period", "{fps}"),
            ("max-bframes", "0"),
            ("cabac", "false"),
        ],
    ),
    (
        "nvh264enc",
        &[
            ("bitrate", "{kbps}"),
            ("gop-size", "{fps}"),
            ("bframes", "0"),
            ("cabac", "false"),
        ],
    ),
];

enum Fail {
    /// The source is the problem, or the user cancelled: another encoder does not help.
    Source(String),
    Encoder(String),
}

/// A pipeline that stops when it goes out of scope.
struct Pipeline(gst::Pipeline);

impl Pipeline {
    fn parse(description: &str) -> Result<Self, String> {
        gst::init().map_err(|e| format!("GStreamer: {e}"))?;
        gst::parse_launch(description)
            .map_err(|e| format!("GStreamer: {e}"))?
            .downcast::<gst::Pipeline>()
            .map(Self)
            .map_err(|_| "GStreamer: not a pipeline".into())
    }

    fn element<T: IsA<gst::Element>>(&self, name: &str) -> Result<T, String> {
        self.0
            .by_name(name)
            .and_then(|e| e.downcast::<T>().ok())
            .ok_or_else(|| format!("GStreamer: no element {name}"))
    }

    fn play(&self) -> Result<(), String> {
        match self.0.set_state(gst::State::Playing) {
            Ok(_) => Ok(()),
            Err(e) => Err(self.error().unwrap_or_else(|| format!("GStreamer: {e}"))),
        }
    }

    /// The first error on the bus. A missing codec is named, because installing it is the fix.
    fn error(&self) -> Option<String> {
        let bus = self.0.bus()?;
        let mut missing = None;
        while let Some(message) = bus.pop() {
            match message.view() {
                gst::MessageView::Element(e) => {
                    if let Some(s) = e.structure().filter(|s| s.name() == "missing-plugin") {
                        missing = s.get::<String>("name").ok().or(missing);
                    }
                }
                gst::MessageView::Error(e) => {
                    return Some(match missing {
                        Some(name) => format!(
                            "no GStreamer plugin for {name}; install the GStreamer \"libav\" plugin"
                        ),
                        None => format!("GStreamer: {}", e.error()),
                    });
                }
                _ => {}
            }
        }
        None
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

/// Decodes the first video stream of a file to upright RGB frames.
struct Decoder {
    pipeline: Pipeline,
    sink: AppSink,
}

struct Decoded {
    image: RgbImage,
    /// Position from the start of the video.
    at: Duration,
    /// Frames per second the file states; 0 when it varies.
    fps: u32,
}

impl Decoder {
    fn open(path: &Path) -> Result<Self, String> {
        let pipeline = Pipeline::parse(
            "filesrc name=src ! decodebin name=dec caps=video/x-raw(ANY) expose-all-streams=false \
             ! videoconvert ! videoflip video-direction=auto ! videoconvert \
             ! appsink name=sink sync=false max-buffers=2 caps=video/x-raw,format=RGB",
        )?;
        pipeline
            .element::<gst::Element>("src")?
            .set_property("location", path);
        let sink = pipeline.element("sink")?;
        pipeline.play()?;
        Ok(Self { pipeline, sink })
    }

    /// `None` at the end of the video.
    fn next(&self, cancel: &dyn Fn() -> bool) -> Result<Option<Decoded>, String> {
        let started = std::time::Instant::now();
        loop {
            if cancel() {
                return Err(CANCELLED.into());
            }
            if let Some(sample) = self.sink.try_pull_sample(POLL) {
                return decoded(&sample).map(Some);
            }
            if let Some(e) = self.pipeline.error() {
                return Err(e);
            }
            if self.sink.is_eos() {
                return Ok(None);
            }
            if started.elapsed() > DECODE_STALL {
                return Err("the video decoder does not answer".into());
            }
        }
    }
}

fn decoded(sample: &gst::Sample) -> Result<Decoded, String> {
    let buffer = sample.buffer().ok_or("video sample without data")?;
    let caps = sample.caps().ok_or("video sample without a format")?;
    let info = gst_video::VideoInfo::from_caps(caps).map_err(|e| e.to_string())?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info)
        .map_err(|e| e.to_string())?;
    let (w, h) = (info.width(), info.height());
    // From the frame: a decoder with GstVideoMeta may lay out its rows unlike the caps say.
    let stride = usize::try_from(frame.plane_stride()[0]).unwrap_or(0);
    let row = w as usize * 3;
    if row == 0 || stride < row {
        return Err(format!("video row stride {stride} is below {row}"));
    }
    let data = frame.plane_data(0).map_err(|e| e.to_string())?;
    let mut raw = Vec::with_capacity(row * h as usize);
    for line in data.chunks(stride).take(h as usize) {
        raw.extend_from_slice(line.get(..row).ok_or("video frame is too short")?);
    }
    if raw.len() != row * h as usize {
        return Err("video frame is too short".into());
    }
    let at = buffer
        .pts()
        .and_then(|pts| {
            sample
                .segment()
                .and_then(|s| s.downcast_ref::<gst::ClockTime>()?.to_stream_time(pts))
                .or(Some(pts))
        })
        .map_or(Duration::ZERO, Duration::from);
    let rate = info.fps();
    let fps = if rate.numer() > 0 && rate.denom() > 0 {
        (f64::from(rate.numer()) / f64::from(rate.denom())).round() as u32
    } else {
        0
    };
    Ok(Decoded {
        image: RgbImage::from_raw(w, h, raw).ok_or("video frame is too short")?,
        at,
        fps,
    })
}

pub fn decode_first_frame(path: &Path) -> Result<RgbImage, String> {
    Decoder::open(path)?
        .next(&|| false)?
        .map(|f| f.image)
        .ok_or_else(|| "video has no readable frames".into())
}

/// Calls `emit(fps, frame)` for every frame of the clip, at an even rate.
fn resample_video(
    source: &Path,
    settings: &H264TranscodeSettings,
    cancel: &dyn Fn() -> bool,
    emit: &mut Emit<'_, Fail>,
) -> Result<(), Fail> {
    let decoder = Decoder::open(source).map_err(Fail::Source)?;
    let mut nv12 = Vec::new();
    let mut fps = 0u8;
    let mut sent = 0u64;
    while let Some(frame) = decoder.next(cancel).map_err(Fail::Source)? {
        if fps == 0 {
            let stated = if frame.fps == 0 { 30 } else { frame.fps };
            fps = stated.clamp(10, settings.max_fps.clamp(10, 30)) as u8;
        }
        let due = |n: u64| Duration::from_secs_f64(n as f64 / f64::from(fps));
        // Half a tick early still counts as on time: container timestamps are rounded.
        let at = frame.at + due(1) / 2;
        if sent > 0 && at < due(sent) {
            continue;
        }
        prepare_nv12_frame(frame.image, settings, &mut nv12);
        loop {
            emit(fps, &nv12)?;
            sent += 1;
            if sent >= MAX_VIDEO_SECS * u64::from(fps) {
                return Ok(());
            }
            if at < due(sent) {
                break;
            }
        }
    }
    if sent == 0 {
        return Err(Fail::Source("video yielded zero frames".into()));
    }
    Ok(())
}

struct Encoder {
    pipeline: Pipeline,
    src: AppSrc,
    sink: AppSink,
    fps: u8,
    sent: u64,
    frame_bytes: u64,
    out: Vec<u8>,
}

impl Encoder {
    fn open(
        (name, properties): (&str, &[(&str, &str)]),
        settings: &H264TranscodeSettings,
        fps: u8,
    ) -> Result<Self, String> {
        let pipeline = Pipeline::parse(&format!(
            "appsrc name=src format=time ! videoconvert ! {name} name=enc \
             ! video/x-h264,stream-format=byte-stream,alignment=au,profile=constrained-baseline \
             ! appsink name=sink sync=false"
        ))?;
        let encoder: gst::Element = pipeline.element("enc")?;
        for (key, value) in properties {
            if encoder.has_property(key, None) {
                let value = value
                    .replace("{fps}", &fps.to_string())
                    .replace("{bps}", &settings.bitrate.to_string())
                    .replace("{kbps}", &(settings.bitrate / 1000).to_string());
                encoder.set_property_from_str(key, &value);
            }
        }
        let caps = gst_video::VideoCapsBuilder::new()
            .format(gst_video::VideoFormat::Nv12)
            .width(settings.width as i32)
            .height(settings.height as i32)
            .framerate(gst::Fraction::new(i32::from(fps), 1))
            .pixel_aspect_ratio(gst::Fraction::new(1, 1))
            .field("colorimetry", "bt601")
            .build();
        let src: AppSrc = pipeline.element("src")?;
        src.set_caps(Some(&caps));
        let sink = pipeline.element("sink")?;
        pipeline.play()?;
        Ok(Self {
            pipeline,
            src,
            sink,
            fps,
            sent: 0,
            frame_bytes: u64::from(settings.width) * u64::from(settings.height) * 3 / 2,
            out: Vec::new(),
        })
    }

    /// Takes the finished output, waiting up to `wait` for the first piece.
    fn drain(&mut self, mut wait: gst::ClockTime) -> Result<bool, String> {
        let mut any = false;
        while let Some(sample) = self.sink.try_pull_sample(wait) {
            let buffer = sample.buffer().ok_or("encoder output without data")?;
            let map = buffer.map_readable().map_err(|e| e.to_string())?;
            self.out.extend_from_slice(&map);
            any = true;
            wait = gst::ClockTime::ZERO;
        }
        match self.pipeline.error() {
            Some(e) => Err(e),
            None => Ok(any),
        }
    }

    fn push(&mut self, nv12: &[u8], cancel: &dyn Fn() -> bool) -> Result<(), Fail> {
        self.drain(gst::ClockTime::ZERO).map_err(Fail::Encoder)?;
        // Waiting here instead of in `appsrc`, which would never return after an encoder error.
        let started = std::time::Instant::now();
        while self.src.current_level_bytes() >= QUEUED_FRAMES * self.frame_bytes {
            if cancel() {
                return Err(Fail::Source(CANCELLED.into()));
            }
            self.drain(gst::ClockTime::from_mseconds(5))
                .map_err(Fail::Encoder)?;
            if started.elapsed() > ENCODE_STALL {
                return Err(Fail::Encoder("the encoder does not answer".into()));
            }
        }
        let second = gst::ClockTime::SECOND.nseconds();
        let time = |n: u64| gst::ClockTime::from_nseconds(n * second / u64::from(self.fps));
        let mut buffer = gst::Buffer::from_slice(nv12.to_vec());
        {
            let buffer = buffer.get_mut().expect("the buffer is new");
            buffer.set_pts(time(self.sent));
            buffer.set_duration(time(self.sent + 1) - time(self.sent));
        }
        self.sent += 1;
        self.src
            .push_buffer(buffer)
            .map(|_| ())
            .map_err(|e| Fail::Encoder(self.pipeline.error().unwrap_or_else(|| e.to_string())))
    }

    fn finish(mut self, cancel: &dyn Fn() -> bool) -> Result<H264Clip, Fail> {
        self.src
            .end_of_stream()
            .map_err(|e| Fail::Encoder(e.to_string()))?;
        let mut last = std::time::Instant::now();
        while !self.sink.is_eos() {
            if cancel() {
                return Err(Fail::Source(CANCELLED.into()));
            }
            if self.drain(POLL).map_err(Fail::Encoder)? {
                last = std::time::Instant::now();
            } else if last.elapsed() > ENCODE_STALL {
                return Err(Fail::Encoder("the encoder does not answer".into()));
            }
        }
        if !looks_like_annex_b(&self.out) {
            return Err(Fail::Encoder("the encoder gave no H.264 stream".into()));
        }
        Ok(H264Clip {
            data: Arc::new(std::mem::take(&mut self.out)),
            fps: self.fps,
        })
    }
}

fn transcode_with(
    candidate: (&str, &[(&str, &str)]),
    source: &Path,
    settings: &H264TranscodeSettings,
    cancel: &dyn Fn() -> bool,
) -> Result<H264Clip, Fail> {
    let mut encoder: Option<Encoder> = None;
    let mut emit = |fps: u8, nv12: &[u8]| {
        if encoder.is_none() {
            encoder = Some(Encoder::open(candidate, settings, fps).map_err(Fail::Encoder)?);
        }
        encoder
            .as_mut()
            .map_or(Ok(()), |encoder| encoder.push(nv12, cancel))
    };
    if is_video_path(source) {
        resample_video(source, settings, cancel, &mut emit)?;
    } else {
        resample_gif(source, settings, cancel, Fail::Source, &mut emit)?;
    }
    encoder
        .ok_or_else(|| Fail::Source("source yielded zero frames".into()))?
        .finish(cancel)
}

pub fn is_available() -> bool {
    gst::init().is_ok()
}

pub fn transcode(
    source: &Path,
    settings: &H264TranscodeSettings,
    cancel: &dyn Fn() -> bool,
) -> Result<H264Clip, String> {
    gst::init().map_err(|e| format!("GStreamer: {e}"))?;
    let mut last = None;
    for candidate in ENCODERS {
        let name = candidate.0;
        if gst::ElementFactory::find(name).is_none() {
            continue;
        }
        match transcode_with(candidate, source, settings, cancel) {
            Ok(clip) => {
                tracing::debug!(
                    "{name}: {} bytes at {} fps from {}",
                    clip.data.len(),
                    clip.fps,
                    source.display()
                );
                return Ok(clip);
            }
            Err(Fail::Source(e)) => return Err(e),
            Err(Fail::Encoder(e)) => {
                tracing::debug!("{name} failed ({e}), trying the next encoder");
                last = Some(format!("{name}: {e}"));
            }
        }
    }
    Err(last.unwrap_or_else(|| {
        "no H.264 encoder; install the GStreamer \"ugly\" plugins (x264) or the OpenH264 plugin"
            .into()
    }))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{assert_plain_baseline, temp_dir, write_test_gif};
    use super::*;

    fn make_video(path: &Path, encoder: &str, sound: &str) {
        let pipeline = Pipeline::parse(&format!(
            "videotestsrc num-buffers=50 pattern=smpte ! video/x-raw,width=320,height=180,framerate=25/1 \
             ! {encoder} ! filesink name=out audiotestsrc num-buffers=80 ! {sound} ! mux."
        ))
        .unwrap();
        pipeline
            .element::<gst::Element>("out")
            .unwrap()
            .set_property("location", path);
        pipeline.play().unwrap();
        let end = pipeline.0.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(20),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        assert!(
            matches!(end.unwrap().view(), gst::MessageView::Eos(_)),
            "test video was not written"
        );
    }

    #[test]
    fn video_with_sound_becomes_a_clip_of_the_same_length() {
        let dir = temp_dir("video");
        gst::init().unwrap();
        for (file, encoder, sound) in [
            (
                "a.mp4",
                "x264enc ! mp4mux name=mux",
                "audioconvert ! lamemp3enc",
            ),
            (
                "b.webm",
                "vp8enc deadline=1 ! webmmux name=mux",
                "audioconvert ! vorbisenc",
            ),
        ] {
            let path = dir.join(file);
            make_video(&path, encoder, sound);

            let first = decode_first_frame(&path).unwrap();
            assert_eq!(first.dimensions(), (320, 180));
            // SMPTE bars start with light grey on the left.
            let [r, g, b] = first.get_pixel(10, 40).0;
            assert!(r > 150 && g > 150 && b > 150, "{file}: {r},{g},{b}");

            let settings = H264TranscodeSettings::for_canvas(160, 640, 90, 30);
            let clip = transcode(&path, &settings, &|| false).unwrap();
            assert_eq!(clip.fps, 25, "{file}");
            let frames = assert_plain_baseline(&clip.data);
            assert!((49..=51).contains(&frames), "{file}: {frames} frames");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_installed_encoder_gives_the_same_kind_of_stream() {
        let dir = temp_dir("encoders");
        let gif = dir.join("a.gif");
        write_test_gif(&gif, 30, 50, 0);
        gst::init().unwrap();
        let settings = H264TranscodeSettings::for_canvas(160, 640, 90, 30);
        let mut tried = 0;
        for candidate in ENCODERS {
            // Only the software encoders run on every machine.
            if !["x264enc", "openh264enc"].contains(&candidate.0)
                || gst::ElementFactory::find(candidate.0).is_none()
            {
                continue;
            }
            let Ok(clip) = transcode_with(candidate, &gif, &settings, &|| false) else {
                panic!("{} failed", candidate.0);
            };
            assert_eq!(clip.fps, 20);
            assert_eq!(assert_plain_baseline(&clip.data), 30, "{}", candidate.0);
            tried += 1;
        }
        assert!(tried > 0, "no H.264 encoder is installed");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn broken_file_and_cancel_end_with_an_error() {
        let dir = temp_dir("broken");
        let path = dir.join("a.mp4");
        std::fs::write(&path, b"this is not a video").unwrap();
        assert!(decode_first_frame(&path).is_err());
        let settings = H264TranscodeSettings::for_canvas(480, 480, 0, 30);
        assert!(transcode(&path, &settings, &|| false).is_err());
        assert!(decode_first_frame(&dir.join("missing.mp4")).is_err());

        let gif = dir.join("a.gif");
        write_test_gif(&gif, 30, 50, 0);
        assert_eq!(transcode(&gif, &settings, &|| true).unwrap_err(), CANCELLED);
        let _ = std::fs::remove_dir_all(dir);
    }
}

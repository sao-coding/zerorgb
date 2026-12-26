//! Capture of an output device's monitor source over the PulseAudio protocol (PulseAudio itself or
//! PipeWire's `pipewire-pulse`). Pure Rust client: no libpulse or ALSA needed.

use futures::executor::block_on;
use parking_lot::Mutex;
use pulseaudio::protocol::{self, SinkInfo};
use pulseaudio::{Client, ClientError, RecordStream};
use std::ffi::{CStr, CString};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use super::{Capture, Samples};

pub type Stream = RecordStream;

const SAMPLE_RATE: u32 = 48_000;
/// Bytes per delivery: 10 ms of mono f32.
const FRAGMENT: u32 = SAMPLE_RATE / 100 * 4;

/// Runs `f` on the shared connection. A failed request drops the connection, so the next call
/// reconnects (the sound server may have been restarted).
fn with_client<R>(f: impl FnOnce(&Client) -> Result<R, ClientError>) -> Result<R, String> {
    static CLIENT: Mutex<Option<Client>> = Mutex::new(None);
    let mut slot = CLIENT.lock();
    let client = match &*slot {
        Some(c) => c.clone(),
        None => slot
            .insert(Client::from_env(c"zerorgb").map_err(|e| e.to_string())?)
            .clone(),
    };
    f(&client).map_err(|e| {
        *slot = None;
        e.to_string()
    })
}

fn text(s: &CStr) -> String {
    s.to_string_lossy().into_owned()
}

fn default_sink(c: &Client) -> Result<SinkInfo, ClientError> {
    block_on(c.sink_info_by_name(protocol::DEFAULT_SINK.to_owned()))
}

pub fn is_available() -> bool {
    with_client(|_| Ok(())).is_ok()
}

pub fn list_devices() -> Vec<zerorgb_api::AudioDeviceOption> {
    let Ok((sinks, default)) =
        with_client(|c| Ok((block_on(c.list_sinks())?, default_sink(c).ok())))
    else {
        return Vec::new();
    };
    sinks
        .into_iter()
        .map(|s| zerorgb_api::AudioDeviceOption {
            default: default.as_ref().is_some_and(|d| d.index == s.index),
            id: text(&s.name),
            name: text(s.description.as_ref().unwrap_or(&s.name)),
        })
        .collect()
}

/// The sink with this name, or the default sink when `wanted` is `None` or gone.
fn find_sink(wanted: Option<&str>) -> Result<SinkInfo, String> {
    with_client(|c| {
        if let Some(name) = wanted {
            let sinks = block_on(c.list_sinks())?;
            if let Some(s) = sinks.into_iter().find(|s| text(&s.name) == name) {
                return Ok(s);
            }
        }
        default_sink(c)
    })
}

pub fn wanted_id(wanted: Option<&str>) -> Option<String> {
    find_sink(wanted).ok().map(|s| text(&s.name))
}

pub fn open(wanted: Option<&str>) -> Result<Capture, String> {
    let sink = find_sink(wanted)?;
    let monitor: CString = sink
        .monitor_source_name
        .ok_or("the output device has no monitor source")?;
    let samples = Samples::default();
    let buf = samples.clone();
    // The server converts and mixes down to this format.
    let params = protocol::RecordStreamParams {
        sample_spec: protocol::SampleSpec {
            format: protocol::SampleFormat::Float32Le,
            channels: 1,
            sample_rate: SAMPLE_RATE,
        },
        channel_map: protocol::ChannelMap::mono(),
        source_name: Some(monitor),
        buffer_attr: protocol::stream::BufferAttr {
            fragment_size: FRAGMENT,
            ..Default::default()
        },
        flags: protocol::stream::StreamFlags {
            adjust_latency: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let stream = with_client(|c| {
        block_on(c.create_record_stream(params, move |data: &[u8]| {
            buf.push(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            );
        }))
    })?;
    Ok(Capture {
        stream,
        device_id: text(&sink.name),
        sample_rate: SAMPLE_RATE,
        samples,
        // A dead server is noticed by `wanted_id`, which is asked once a second.
        failed: Arc::new(AtomicBool::new(false)),
    })
}

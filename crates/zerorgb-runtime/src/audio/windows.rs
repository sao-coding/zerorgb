//! WASAPI loopback capture through cpal.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{Capture, Samples};

pub use cpal::Stream;

fn default_id() -> Option<String> {
    let dev = cpal::default_host().default_output_device()?;
    dev.id().ok().map(|i| i.to_string())
}

pub fn is_available() -> bool {
    cpal::default_host().default_output_device().is_some()
}

pub fn list_devices() -> Vec<zerorgb_api::AudioDeviceOption> {
    let host = cpal::default_host();
    let default = default_id();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let name = d
                .description()
                .map_or_else(|_| id.clone(), |desc| desc.name().to_owned());
            Some(zerorgb_api::AudioDeviceOption {
                default: default.as_deref() == Some(id.as_str()),
                id,
                name,
            })
        })
        .collect()
}

/// The output device with this id, or the default output when `wanted` is `None` or gone.
fn find_device(wanted: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(id) = wanted {
        if let Some(d) = host
            .output_devices()
            .ok()
            .and_then(|mut it| it.find(|d| d.id().is_ok_and(|i| i.to_string() == id)))
        {
            return Some(d);
        }
    }
    host.default_output_device()
}

pub fn wanted_id(wanted: Option<&str>) -> Option<String> {
    find_device(wanted)?.id().ok().map(|i| i.to_string())
}

pub fn open(wanted: Option<&str>) -> Result<Capture, String> {
    let dev = find_device(wanted).ok_or("no default output device")?;
    let device_id = dev.id().map(|i| i.to_string()).unwrap_or_default();
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    let channels = usize::from(cfg.channels().max(1));
    let sample_rate = cfg.sample_rate();
    let config = cfg.config();
    let samples = Samples::default();
    let failed = Arc::new(AtomicBool::new(false));
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => build::<f32>(&dev, config, channels, &samples, &failed),
        SampleFormat::I16 => build::<i16>(&dev, config, channels, &samples, &failed),
        SampleFormat::I32 => build::<i32>(&dev, config, channels, &samples, &failed),
        other => Err(format!("unsupported sample format {other:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Capture {
        stream,
        device_id,
        sample_rate,
        samples,
        failed,
    })
}

fn build<T>(
    dev: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    samples: &Samples,
    failed: &Arc<AtomicBool>,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let buf = samples.clone();
    let failed = Arc::clone(failed);
    // Output device + input stream = loopback on WASAPI.
    dev.build_input_stream(
        config,
        move |data: &[T], _| {
            buf.push(data.chunks(channels).map(|frame| {
                let sum: f32 = frame.iter().map(|s| f32::from_sample_(*s)).sum();
                sum / frame.len() as f32
            }));
        },
        move |e| {
            if e.kind() != cpal::ErrorKind::DeviceChanged {
                failed.store(true, Ordering::Release);
            }
        },
        None,
    )
    .map_err(|e| e.to_string())
}

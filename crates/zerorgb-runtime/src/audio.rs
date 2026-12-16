//! System audio capture for the `AudioSpectrum` signal: WASAPI loopback of the default render
//! device (via cpal). The capture thread exists only while the signal has subscribers (see
//! `zerorgb_engine::signals`). With no device, or after a device change, the signal reads zero
//! and opening is retried once a second.

use zerorgb_engine::signals::{SignalHub, SignalKind, SignalSource};

/// Hub with every signal source this build supports.
pub fn default_hub() -> SignalHub {
    #[allow(unused_mut)]
    let mut sources: Vec<(SignalKind, Box<dyn SignalSource>)> = Vec::new();
    #[cfg(windows)]
    sources.push((SignalKind::AudioSpectrum, Box::new(imp::Loopback)));
    crate::screen::register(&mut sources);
    SignalHub::new(sources)
}

/// Monitors and audio devices the capture sources can use.
pub fn list_sources() -> zerorgb_api::SourceList {
    zerorgb_api::SourceList {
        displays: crate::screen::list_displays(),
        #[cfg(windows)]
        audio_devices: imp::list_devices(),
        #[cfg(not(windows))]
        audio_devices: Vec::new(),
    }
}

#[cfg(windows)]
mod imp {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample, Stream};
    use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
    use parking_lot::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use zerorgb_engine::signals::audio::{SpectrumAnalyzer, FFT_LEN};
    use zerorgb_engine::signals::{AudioSpectrum, SignalSource, SignalWriter};

    const TICK: Duration = Duration::from_millis(20);
    const RETRY: Duration = Duration::from_secs(1);

    pub struct Loopback;

    impl SignalSource for Loopback {
        fn start(&self, out: SignalWriter) -> Box<dyn Send> {
            let (stop_tx, stop_rx) = crossbeam_channel::bounded::<()>(0);
            let join = std::thread::Builder::new()
                .name("zerorgb-audio".into())
                .spawn(move || run(&out, &stop_rx))
                .map_err(|e| tracing::warn!("audio: cannot spawn capture thread: {e}"))
                .ok();
            Box::new(Guard {
                stop: Some(stop_tx),
                join,
            })
        }

        fn reset(&self, out: &SignalWriter) {
            out.set_audio(AudioSpectrum::default());
        }
    }

    struct Guard {
        stop: Option<Sender<()>>,
        join: Option<JoinHandle<()>>,
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            drop(self.stop.take());
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
        }
    }

    struct Capture {
        _stream: Stream,
        device_id: String,
        sample_rate: u32,
        samples: Arc<Mutex<Vec<f32>>>,
        failed: Arc<AtomicBool>,
    }

    fn default_id() -> Option<String> {
        let dev = cpal::default_host().default_output_device()?;
        dev.id().ok().map(|i| i.to_string())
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

    fn wanted_id(wanted: Option<&str>) -> Option<String> {
        find_device(wanted)?.id().ok().map(|i| i.to_string())
    }

    fn open(wanted: Option<&str>) -> Result<Capture, String> {
        let dev = find_device(wanted).ok_or("no default output device")?;
        let device_id = dev.id().map(|i| i.to_string()).unwrap_or_default();
        let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
        let channels = usize::from(cfg.channels().max(1));
        let sample_rate = cfg.sample_rate();
        let config = cfg.config();
        let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
        let failed = Arc::new(AtomicBool::new(false));
        let stream = match cfg.sample_format() {
            SampleFormat::F32 => build::<f32>(&dev, config, channels, &samples, &failed),
            SampleFormat::I16 => build::<i16>(&dev, config, channels, &samples, &failed),
            SampleFormat::I32 => build::<i32>(&dev, config, channels, &samples, &failed),
            other => Err(format!("unsupported sample format {other:?}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Capture {
            _stream: stream,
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
        samples: &Arc<Mutex<Vec<f32>>>,
        failed: &Arc<AtomicBool>,
    ) -> Result<Stream, String>
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        let buf = Arc::clone(samples);
        let failed = Arc::clone(failed);
        // Output device + input stream = loopback on WASAPI.
        dev.build_input_stream(
            config,
            move |data: &[T], _| {
                let mut b = buf.lock();
                for frame in data.chunks(channels) {
                    let sum: f32 = frame.iter().map(|s| f32::from_sample_(*s)).sum();
                    b.push(sum / frame.len() as f32);
                }
                // The analyser drains this every tick; cap it if it ever stalls.
                if b.len() > FFT_LEN * 4 {
                    let cut = b.len() - FFT_LEN * 4;
                    b.drain(..cut);
                }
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

    fn run(out: &SignalWriter, stop: &Receiver<()>) {
        let mut cap: Option<Capture> = None;
        let mut analyzer: Option<SpectrumAnalyzer> = None;
        let mut next_check = Instant::now();
        let mut last_tick = Instant::now();
        let mut warned = false;
        let mut wanted = out.settings().audio_device;
        loop {
            let now = Instant::now();
            // A different device was chosen: reopen right away.
            let chosen = out.settings().audio_device;
            if chosen != wanted {
                wanted = chosen;
                cap = None;
                analyzer = None;
                next_check = now;
            }
            if now >= next_check {
                next_check = now + RETRY;
                let stale = cap
                    .as_ref()
                    .is_some_and(|c| c.failed.load(Ordering::Acquire))
                    || (cap.is_some()
                        && wanted_id(wanted.as_deref()).as_deref()
                            != cap.as_ref().map(|c| c.device_id.as_str()));
                if stale {
                    cap = None;
                    analyzer = None;
                }
                if cap.is_none() {
                    match open(wanted.as_deref()) {
                        Ok(c) => {
                            tracing::info!("audio: capturing loopback of default output device");
                            analyzer = Some(SpectrumAnalyzer::new(c.sample_rate));
                            cap = Some(c);
                            warned = false;
                        }
                        Err(e) => {
                            if !warned {
                                tracing::warn!("audio: loopback unavailable ({e}); retrying");
                                warned = true;
                            }
                        }
                    }
                }
            }
            match stop.recv_timeout(TICK) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => break,
            }
            let now = Instant::now();
            let elapsed = now.saturating_duration_since(last_tick);
            last_tick = now;
            match (&cap, &mut analyzer) {
                (Some(c), Some(a)) => {
                    let chunk: Vec<f32> = std::mem::take(&mut *c.samples.lock());
                    if chunk.is_empty() {
                        // WASAPI delivers nothing while the device is silent.
                        let n =
                            ((elapsed.as_secs_f32() * c.sample_rate as f32) as usize).min(FFT_LEN);
                        a.push(&vec![0.0; n]);
                    } else {
                        a.push(&chunk);
                    }
                    out.set_audio(a.analyze());
                }
                _ => out.set_audio(AudioSpectrum::default()),
            }
        }
        out.set_audio(AudioSpectrum::default());
    }
}

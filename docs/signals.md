# Signals

A signal is a live input that effects can read while rendering (today: the audio spectrum; later screen color, foreground app, sensors). Code lives in `crates/zerorgb-engine/src/signals.rs`; sources are registered by the runtime (`crates/zerorgb-runtime/src/audio.rs`).

Rule: a signal is produced only while something subscribes to it. The first subscriber starts the source (thread, device); dropping the last `Subscription` joins the thread, releases the device and resets the value to zero. With no signal-using effect active, nothing runs.

## How it flows

1. An `Effect` lists what it reads in `fn signals(&self) -> &'static [SignalKind]`.
2. The device worker subscribes to those kinds when it builds the zone's renderer and keeps the `Subscription`s in the zone; replacing or dropping the zone drops them.
3. Each frame the worker takes one `SignalHub::read()` snapshot and passes it to `Effect::render` as `RenderContext { time, signals }`. Signals nobody subscribed to read as zero.

## Adding a signal

1. Add a variant to `SignalKind` and a field (plain `Copy` data, zero = `Default`) to `Signals`, plus a setter on `SignalWriter`.
2. Implement `SignalSource`: `start` spawns the thread and returns a guard whose `Drop` stops it; `reset` zeroes the field.
3. Register it in `audio::default_hub` (or a sibling constructor) with its `SignalKind`.
4. Have the effect return the kind from `signals()` and read `ctx.signals.<field>`.

## AudioSpectrum

16 log-spaced bands (about 40 Hz to 16 kHz) plus an overall level, all 0..1, from WASAPI loopback of the default render device (`cpal`, FFT via `realfft`). The capture thread retries once a second when there is no device and follows default-device changes; meanwhile the signal reads zero. The built-in `music` effect uses `speed` as sensitivity (input gain) and `colors` as a low-to-high gradient across the LEDs.

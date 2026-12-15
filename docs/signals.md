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

Contract of `Signals::audio` (all values 0..1, zero when nothing is playing or no effect subscribes):

| Field | Meaning |
| --- | --- |
| `bands[16]` | log-spaced bands, about 40 Hz to 16 kHz |
| `level` | overall loudness (RMS, dB-mapped) |
| `bins[256]` | linear-frequency magnitudes: bin `i` covers `[i, i+1) * nyquist / 256` Hz (about 94 Hz each at 48 kHz). Each is the peak of the FFT bins it spans, dB-mapped (-75..-10 dB) like the bands, so already normalized |
| `amplitude` | peak sample of the 2048-sample analysis window, dB-mapped (-60..0 dB) |

Source: WASAPI loopback of the default render device (`cpal`, FFT via `realfft`). The capture thread retries once a second when there is no device and follows default-device changes; meanwhile the signal reads zero. The hub's values are raw (instant attack, short release); effects never see each other's smoothing.

### Smoothing

Smoothing is per effect, not per hub. Audio effects take a `smoothness` param (1..16, default 8): a rolling average over that many rendered frames, kept in the effect's own `Smoother` (`signals/audio.rs`). 1 means no averaging. Two zones running audio effects with different smoothness do not affect each other. This mirrors the `audio.capture(avg_size)` host call of Skydimo / OpenRGBEffectsPlugin (GPL-2.0-or-later), whose effects map the 256 bins themselves.

### Built-in audio effects

- `music`: spectrum bars. `speed` is sensitivity (input gain), `colors` is a low-to-high gradient across the LEDs.
- `vu_meter`: level bar mirrored from the center of a strip, with a peak marker that falls slowly. `speed` is the peak decay rate, `colors` is a gradient from center (or bottom) to edge (or top), `reverse` makes the bar grow from the edges inward. On `ZoneKind::Matrix` zones it draws one bar per column, bottom to top, each column fed by the spectrum band at that position (`RenderContext::matrix`). Other zones are linear.

### Future effect plugins

There is no effect-plugin API yet. When there is one, access to `bins`/`amplitude` should be gated behind an `audio:capture` permission in the plugin manifest, and the host should subscribe to `AudioSpectrum` only for plugins that declare it. Not implemented.

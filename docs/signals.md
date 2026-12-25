# Signals

A signal is a live input that effects can read while rendering (today: the audio spectrum and the screen colors; later foreground app, sensors). Code lives in `crates/zerorgb-engine/src/signals.rs`; sources are registered by the runtime (`crates/zerorgb-runtime/src/audio/`).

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

## ScreenGrid

Contract of `Signals::screen` (`signals/screen.rs`): a `64 x 36` grid (`GRID_COLS` x `GRID_ROWS`) of
sRGB average colors of the primary display, row-major, row 0 at the top. All black while nothing
captures. `ScreenGrid::region(x0, y0, x1, y1)` averages a
normalized screen rectangle, weighting cells by coverage.

Source (`zerorgb-runtime/src/screen/windows.rs`, Windows): DXGI Desktop Duplication of the primary output
(the one at the desktop origin). The capture thread runs only while subscribed and at most 60 times
a second. Full frames never leave the GPU: each frame is copied into a texture with a mip chain, the
GPU box-filters it to the largest level that still has at least one pixel per cell (120 x 67 on a
1080p or 4K screen), and only that level is read back and averaged into the 64 x 36 grid. A lost
duplication (display mode change, UAC / secure desktop, fullscreen switch, GPU reset: `ACCESS_LOST`
or any other error) is recreated with a backoff of 0.25 s doubling up to 5 s; the last grid stays
for one second, then the signal reads black until capture is back. `cargo run -p zerorgb-runtime
--example screen_probe` prints the signal for five seconds.

Source (`zerorgb-runtime/src/screen/linux.rs`, Linux): the ScreenCast desktop portal with PipeWire
(GStreamer's `pipewiresrc`) when `WAYLAND_DISPLAY` is set, otherwise MIT-SHM images of the X server.
Full frames are read back at most 30 times a second and averaged on the CPU, skipping rows on large
screens. Retries work as above, except that a declined or stopped screen share is not asked for
again. See `docs/linux.md` for what the user sees.

### Built-in screen effect

- `screen_mirror`: ambient lighting. A zone that declares `positions` (see `docs/plugin-api.md`)
  shows on each LED the average of a screen region next to it: its nearest screen edge picks the
  side, the region reaches 12 % of the screen inward from that edge and spans the spacing to the
  nearest neighbouring LED along the edge, centered on the LED. A zone without `positions` shows
  the whole-screen average on every LED. `smoothness` (1..16, default 8) is the same per-effect
  rolling average as for audio, here over the LED colors (`ColorSmoother`); `brightness` scales
  the result. There is no saturation boost and no black-bar detection yet.

### Future effect plugins

There is no effect-plugin API yet. When there is one, access to `bins`/`amplitude` should be gated behind an `audio:capture` permission in the plugin manifest, and the host should subscribe to `AudioSpectrum` only for plugins that declare it. Not implemented.

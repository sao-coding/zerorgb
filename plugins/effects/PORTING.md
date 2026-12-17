# Porting notes

Source: https://github.com/Skydimo-Team/OpenRGBEffectsPlugin at commit
`3ab72f0beac41b5dfb0127b1913822b759267e19`, plus the installed Skydimo ScreenMirror 1.0.1.
License of the originals: GPL-2.0-or-later (see `LICENSE`, `NOTICE`).

54 effects are ported and bundled. The scripts run on zerorgb's Luau host (`crates/zerorgb-plugin-host/src/effect`),
which provides the Skydimo API (`on_init`, `on_params`, `on_tick(t, buffer, width, height)`,
`on_shutdown`; `buffer:len/set/set_hsv`; `host.hsv_to_rgb`; `audio.capture`; `screen.capture`;
`media.album_art`; `os.time/clock/date`; `require("lib/x")` and `require("lib.x")`), so **54 of 54
scripts run unmodified except for the edits below**. Edits are marked with `(edited ...)` comments.

## Language edits (Luau has no `goto`, no bitwise operators)

| Effect | File | Edit |
| --- | --- | --- |
| AudioParty, AudioSine, AudioStar, AudioSync, AudioVuMeter | `lib/palette.lua` | `goto continue_grid` / `goto continue_segment` replaced by wrapping the rest of the loop body in an `if` |
| MovingPanes | `main.lua` | `goto done` replaced by a `done` flag and `break` out of both loops |
| Swap, Zigzag | `main.lua` | `goto done_render` replaced by a flag and `break` |
| SwirlCirclesAudio | `main.lua` | `goto done` replaced by a flag and `break` |
| NoiseMap | `lib/simplex_noise.lua` | `h & 15`, `h & 1`, `h & 2` replaced by `bit32.band` |

## Behaviour edits

| Effect | Edit |
| --- | --- |
| ScreenMirror | Taken from the installed 1.0.1 plugin (blur 0..10, manifest of that version). Its Lua sources lack the per-channel calibration (the installed plugin does it in native code), so `redCalibration`/`greenCalibration`/`blueCalibration` gains were added to `lib/renderer.lua` using the existing `color.apply_color_temperature`. The extra offset and gamma calibration of the GitHub version is not ported (not in the installed manifest). The native DLL is not used; `manifest.json` now says `language: lua`, `entry: main.lua`. |

## Performance edits

Measured on the 71-LED SK0134 zone (43x16 sparse matrix), release build, 60 fps. The host side
(Luau native codegen, optimization level 2, a cheap time-budget check, cached `screen.capture` /
`audio.capture` tables) accounts for most of the gain; these edits cut work the scripts did for
cells no LED shows or repeated per pixel:

| Effect | Edit |
| --- | --- |
| AudioVisualizer | Draws only the grid columns / rows the LED mapping reads (the full 256x64 grid for single-LED zones); the single-colour row is only built for single-LED zones |
| AudioBubbles | Per-bubble hue / saturation / fade computed once per tick instead of per pixel; skips inactive cells |
| AudioSine | Sine computed once per column instead of per cell; `hex_to_rgb` results cached |
| NoiseMap, ScreenMirror | Skip inactive cells (ScreenMirror only while blur is 0) |

They use `buffer:is_active(i)`, a zerorgb extension: false for cells of the virtual grid that no
LED reads (the gaps of a sparse matrix).

## Manifest additions (all effects keep their upstream `manifest.json`)

* `replaces`: built-in effect ids hidden from the effect list while the effect is loaded
  (Breathing -> `breathing`, Comet -> `comet`, RainbowWave -> `rainbow_wave`, GradientWave ->
  `gradient_wave`, SpectrumCycling -> `color_cycle`, SingleColor -> `static`, AudioVuMeter ->
  `vu_meter`, AudioVisualizer -> `music`, ScreenMirror -> `screen_mirror`). The Rust effects remain
  as the fallback when the plugin cannot load.
* The loader adds source parameters by permission: `screen:capture` effects get `display` and
  `region`, `audio:capture` effects get `audioSource`. They are handled by the host and are not
  passed to `on_params`.

## Host differences to know about

* Ticks run at 60 Hz of effect time; several per rendered frame when the frame rate is lower
  (at most 6), none when it is higher. The scripts count frames.
* `screen.capture(w, h)` resamples the 64x36 screen grid (nearest cell) to the requested size.
* `audio.capture(n)` averages the last `n` spectrum frames; `bins` are the engine's 256 linear
  magnitudes (0..1) and `amplitude` its peak.
* `media.album_art` returns `nil` (effects fall back to their non-album-art behaviour).
* The virtual matrix of a zone with per-LED `positions` is built from the positions (see
  `docs/effect-plugins.md`).

## Original effects (not ported)

Four more effects are bundled that are not ports: `Plasma`, `ColorfulV1`, `MarqueeV1` and
`MusicV1`. They were written from scratch for zerorgb and are licensed AGPL-3.0-or-later (see
`NOTICE`). `ColorfulV1`, `MarqueeV1` and `MusicV1` follow the parameter shapes and labels of the
Skydimo V1 effects but not their code; the `range` and `colors` parameters of `ColorfulV1` are
always shown (the Skydimo manifest hides them in one mode), because several modes use them.
Each carries a `lib/layout.lua` that orders the lit cells along the strip (LED order for strips,
perimeter order for frame-shaped zones, columns for plain matrices). With these, 58 effects are
bundled.

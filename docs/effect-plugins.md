# Effect plugins

An effect plugin is a directory with a `manifest.json` (`"type": "effect"`) and a Luau script. It
draws one zone; every zone running the effect gets its own VM. The first-party effects live in
`plugins/effects` and are compiled into the app; a directory of the same effect id under
`<plugin dir>/effects/` (or directly in a plugin dir) overrides the built-in one. The format and
the script API follow the Skydimo effect plugins; `plugins/effects/PORTING.md` lists what had to be
changed to run them.

```
MyEffect/
  manifest.json     id, name keys, permissions, params
  main.lua          returns the plugin table
  lib/*.lua         modules for require("lib/x") or require("lib.x")
  locales/*.json    en-US, zh-TW, zh-CN, ... (nested keys such as "params.speed")
```

The effect id is `fx.<manifest id>`. Effects use `LightingMode::Effect { effect: "fx.Comet", params }`;
the parameter values go in `params.values` (a JSON object by parameter key; missing keys use the
manifest default).

## Manifest

`id`, `type: "effect"`, `entry` (default `main.lua`), `permissions`, `params`, plus display strings
(`name`, `description`, `category` are locale keys), `icon` and the optional `replaces` (built-in
effect ids hidden while this effect is loaded).

Permissions: `log`, `audio:capture` (audio spectrum, starts the audio source while active),
`screen:capture` (screen source), `media:album_art` (the function exists, always returns `nil`).

Parameter kinds: `slider` (`min`, `max`, `step`), `range-slider` (two values), `toggle`, `select`
(`options: [{label, value}]`), `color` (`"#rrggbb"`), `multi-color` (`minCount`, `maxCount`,
`fixedCount`). Each has `key`, `label`, `group`, `default` and an optional
`dependency: {key, equals, behavior: "hide"}`. The loader adds the host-handled kinds
`display` (monitor id), `rect` (`{x, y, w, h}` in pixels, `w = 0` = whole monitor) and
`audio_source` (device id) to effects that capture the screen or audio. Labels reach the UI as
`Localized` maps (`EffectDescriptor.meta`, see `zerorgb-core::params`).

## Script API

```lua
local plugin = {}
function plugin.on_init() end
function plugin.on_params(p) end                    -- keys of the manifest params; colors as "#rrggbb"
function plugin.on_tick(t, buffer, width, height) end
function plugin.on_shutdown() end
return plugin
```

* `buffer:len()`, `buffer:set(i, r, g, b)` (1-based, 0..255), `buffer:set_hsv(i, h, s, v)`
  (h 0..360, s and v 0..1), `buffer:get(i)`, and `buffer:is_active(i)` (extension: false for cells
  of a sparse matrix that no LED shows, so the script can skip them).
* `host.hsv_to_rgb(h, s, v)` returns integer r, g, b.
* `audio.capture(avg)` returns `{ bins = {256 floats}, amplitude }`; `screen.capture(w, h)` returns
  `{ width, height, pixels }` with `pixels[i] = r * 65536 + g * 256 + b`; `media.album_art(w, h)`
  returns `nil`.
* `os.time()`, `os.clock()`, `os.date(fmt, t)`, `math.pow`, `math.atan2`, `unpack`; no `io`, no
  other `os` functions. `print` and `host.log` write to the log.
* The sandbox is the plugin sandbox of docs/plugin-api.md (32 MiB, time budget per frame).
* `on_tick` is called at 60 Hz of effect time (see PORTING.md).

## Width and height

* Matrix zone: `width x height` as declared.
* Zone with `positions` (per-LED screen positions): a sparse matrix. LEDs on the screen edges form
  the frame of a grid: top/bottom LEDs fill the columns between the side columns, side LEDs fill the
  rows between the top and bottom rows. Skydimo SK0134 (15 + 41 + 15 LEDs) becomes 43 x 16. LEDs
  not near an edge are rasterised on a square grid. The effect draws the whole grid; each LED shows
  its cell.
* Any other zone: `n x 1`.

## Capture sources

Parameters of kind `display`, `rect` and `audio_source` select what the capture sources use. The
runtime applies the values of the effect that was started last (the sources are shared by all
zones). `Query::Sources` lists monitors (id, name, size) and audio output devices. The screen source
crops the chosen rectangle on the GPU before reducing it to the 64x36 grid.

## Device layout flip

`Command::SetZoneFlip { device, flip: { horizontal, vertical } }` mirrors the matrix output and the
per-LED positions of a device for every effect; it is persisted per device (`DeviceSnapshot.flip`).

# zerorgb-keychron-qmk

zerorgb plugin (host API 1, AGPL-3.0-or-later) for Keychron QMK/ZMK keyboards supporting the Keychron
VIA RGB extension (`KC_KEYCHRON_RGB`, command `0xA8`).

## Provenance

Protocol knowledge, USB VID/PID matching, VIA/Keychron command layouts, and hardware effect IDs
were ported from OpenRGB (`QMKKeychronController`, commit `dd35cb8cbfeb37481cceb4bb1bbf90311074ae2a`)
and Keychron's QMK firmware fork (`2025q3`, commit `70fbd1e4455be497b522813261a6956c3c642b14`), both
licensed under `GPL-2.0-or-later` (compatible with `AGPL-3.0-or-later`). See [`NOTICE`](NOTICE).

## Supported hardware

### Scope

Matches any Keychron (`VID 0x3434`, `pid = "*"`) HID interface with `usage_page = 0xFF60` and
`usage = 0x61` (VIA/QMK Raw HID). This follows OpenRGB's `QMKKeychronControllerDetect.cpp` selector
and covers Keychron Q / K Pro / K Max / K HE / K QMK / V / V Max / C Pro / J / P / Z / Ultra
series keyboards running stock Keychron RGB (`0xA8`) firmware.

* Non-RGB Keychron peripherals (such as mice) are not expected to match; if a VIA-capable
  peripheral does expose `0xFF60:0x61`, `probe()` declines it without mutating writes.
* Older Keychron QMK keyboards without the `0xA8` extension are declined read-only in `probe()`
  without mutating writes.
* Legacy non-QMK Keychron keyboards (e.g., K3 V2 Optical RGB `05AC:024F`) and boards running custom
  OpenRGB or VialRGB firmware use different protocols and are not supported by this plugin.

### Verified on hardware

| VID:PID | Model | Interface | Status |
|---|---|---|---|
| `3434:0230` | Keychron K3 Pro (ANSI RGB, 84 LEDs) | `usage_page = 0xFF60`, `usage = 0x61`, `interface = 1` | Verified on real hardware (`v1.1.0 2025-10-15-17:52:06`) |

Other Keychron QMK/ZMK models matching `3434:*` (`0xFF60:0x61`) are protocol-supported via dynamic
`probe()` queries, but remain unverified on physical hardware here.

### Reference hardware capture notes (`3434:0230`)

Captured read-only on a wired Keychron K3 Pro running firmware `v1.1.0 2025-10-15-17:52:06`:

* VIA protocol version (`0x01`): `0x000C` (v12)
* Keychron protocol version (`0xA0`): `2`
* Keychron supported features (`0xA2`): `0x00E3` (bit 7 `0x0080` = `KC_FEATURE_KEYCHRON_RGB`)
* Keychron RGB protocol version (`0xA8 0x01`): `0x0001` (status byte `0x00`, little-endian version)
* LED count (`0xA8 0x05`): `84` (`0x54`)

## What works

* `probe`: strictly read-only queries (`0x01`, `0xA0`, `0xA1`, `0xA2`, `0xA8 0x01`, `0xA8 0x05`,
  plus initial VIA RGB Matrix state `0x08 0x03 0x01..0x04`). Declines devices without
  `KC_FEATURE_KEYCHRON_RGB` or a non-zero Keychron RGB protocol version.
* `apply_mode`:
  * `off` -> VIA RGB Matrix effect `0` (`rgb_matrix_disable_noeeprom`)
  * `static` -> VIA RGB Matrix effect `1` (`Solid Color`) with HSV color & brightness (or `0` when black)
  * 21 built-in `hw:*` animations (`hw:breathing` .. `hw:solid_splash`) honoring speed, brightness,
    and palette color where supported by the firmware
  * Software effects & `Direct` -> returns `false` so zerorgb streams per-LED frames via `render`
* `render`:
  * **Uniform frames** (`breathing`, `color_cycle`, single-color `Direct`): uses VIA
    `Solid Color` (`effect = 1`) with delta `H/S` and `brightness` (`0..255`) packets (1 packet
    per frame for dimming), avoiding Keychron's `per_key_rgb_solid` firmware override of per-LED
    `V` (observed on `v1.1.0`, which otherwise prevents dimming and flashes white when `v = 0`).
  * **Non-uniform frames** (`rainbow_wave`, `gradient_wave`, per-key `Direct`): switches to
    `PER_KEY_RGB` (`effect = 23`, `0xA8 0x08 0x00`), tracks the frame's peak `V` in global
    brightness, normalizes per-LED `V` against `max_v`, and uploads changed 9-LED chunks via
    `0xA8 0x0A` (`max_fps = 20`, 10 packets max for an 84-LED keyboard).
* `shutdown`: if the keyboard was left in software streaming mode (`"solid"` or `"direct"`),
  restores the last applied hardware mode, or the initial VIA RGB Matrix state captured during
  `probe`, or falls back to `Cycle Left Right` (effect `5`).

## No EEPROM writes, ever

This plugin **never sends** VIA `0x09` (`CUSTOM_SAVE`) or Keychron `0xA8 0x02` (`KEYCHRON_RGB_SAVE`).
All mode, color, brightness, speed, and per-key updates use QMK's volatile RAM / `*_noeeprom()` paths,
preventing flash wear and leaving the keyboard's saved onboard preset intact across power cycles.

## Usage notes

* **USB cable verified; 2.4GHz wireless dongles untested**: Wired USB is hardware-verified.
  `0x3434` 2.4GHz wireless dongles share the `0xFF60:0x61` selector, but remain untested on
  hardware and each frame currently waits synchronously for per-chunk echo replies (~10-12 round
  trips per frame for 84-108 LEDs), so wireless latency may not sustain 20 fps. Bluetooth does
  not expose the QMK Raw HID interface.
* **Single host controller**: Raw HID (`0xFF60:0x61`) is a shared single-queue request/reply channel.
  Do not run OpenRGB, VIA, or Keychron Launcher against the same keyboard at the same time as zerorgb,
  or replies will collide.
* **Linear zone layout**: The keyboard's LEDs (queried dynamically via `0xA8 0x05`) are exposed as
  one `linear` zone (`keyboard`), because zerorgb's `matrix` zone kind currently requires a dense
  `width * height == leds` grid.
* **Firmware per-key brightness behavior (observed on `v1.1.0`)**: Keychron's `per_key_rgb_solid`
  firmware (`per_key_rgb.c`) replaces each LED's `V` with global `rgb_matrix_config.hsv.v`. Uniform
  software effects (`breathing`, `color_cycle`) dim cleanly via global brightness on `Solid Color`,
  and globally dimmed non-uniform effects still track `max_v` in global brightness. However, in
  mixed bright/dark per-key frames (such as `comet`, where non-comet LEDs are sent as black
  `0, 0, 0`), black keys light up white when `max_v > 0` on stock `v1.1.0` firmware (same wire
  behavior as OpenRGB).

## Tests

Run golden packet tests with:

```bash
PLUGIN_RUN=/path/to/plugin_run tools/run_all.sh check
```

See [`tests/README.md`](tests/README.md) for fixture details and byte-level verification notes.

# Royuan keyboard (POJUN / Epomaker TH80 Pro class)

Hardware effects and one whole-keyboard colour for Royuan (樂源) keyboards that speak the
"legacy" profile, plus per-key lighting for models with a layout file (PK02). **Not verified on
hardware yet** (the PK02 protocol pieces were checked with `royuan-probe`).

| | |
|---|---|
| Wired | `3151:4010` |
| 2.4 GHz dongle | `3151:4011` (every packet is relayed through the receiver handshake, see docs/hardware/royuan-keyboard.md) |
| Lighting interface | HID interface 2 (MI_02, vendor defined) |
| Never opened | interfaces 0 and 1 (keyboard / consumer / mouse) |

Other Royuan products (Akko `0x4003`, `0x4015`, `0x5029`, ...) use different profiles and are
deliberately **not** matched.

## Provenance

`protocol_provenance = "gpl:OpenRGB@8e12f5b645977b1445a01595d0fe9942b04d8e0e"`: ported from
OpenRGB's `RoyuanKeyboardController` (`EpomakerLegacy` profile) and the Epomaker controller by
Alvaro Munoz; see [NOTICE](NOTICE). Background and open questions:
[docs/hardware/royuan-keyboard.md](../../docs/hardware/royuan-keyboard.md).

## Matching interface 2

`[[match]]` uses `interface = 2` (the HID interface number the OS reports; hidapi derives it
from `&MI_02` in the Windows path). The plugin API supports this key directly (`docs/plugin-api.md`,
`[[match]]`), so no usage page is needed. The usage page of MI_02 has not been read from a
report descriptor on real hardware; if a future capture shows one it can be added as an extra
constraint.

## Protocol (SET_LED_PARAMS only)

One HID **feature report**, report id `0x00` + 64 data bytes (65 bytes). Offsets are after the
report id:

| byte | value |
|---|---|
| 1 | `0x07` SET_LED_PARAMS |
| 2 | mode |
| 3 | speed 0..5 (not reversed) |
| 4 | brightness 0..4 |
| 5 | option \| dazzle (`0x07` = single colour, `0x08` = random / rainbow) |
| 6, 7, 8 | R, G, B |
| 9 | checksum over bytes 1..8 |
| 10.. | 0 |

Checksum (NextPowerOfTwo): `sum = bytes[1..=8]`, `p` = smallest power of two >= sum (starting at
1), `checksum = (p - sum - 1) & 0xFF`.

Modes: `0x00` off, `0x01` always on (the host's *static*), `0x02` breathing, `0x03` spectrum
cycle, `0x04` drift, `0x05` waves ripple, `0x06` stars twinkle, `0x07` steady stream, `0x08`
reactive, `0x09` peaks rising, `0x0A` sine wave, `0x0B` caispring surging, `0x0C` flowers
blooming, `0x0E` laser, `0x0F` peak turn, `0x10` inclined rain, `0x11` snow, `0x12` meteor,
`0x13` through the snow. Speed maximum is 4 for spectrum cycle, peak turn, snow, meteor and
through the snow, 5 for the others; waves ripple and always-on have no speed. Options
(`byte 5` high nibble): drift right / left / down / up = `0x00 / 0x10 / 0x20 / 0x30`; steady
stream zig-zag / return, caispring out / in, flowers right / left, peak turn anticlockwise /
clockwise = `0x00 / 0x10`. Each option is its own effect (`hw:drift_left`, ...).

The **legacy profile** sends nothing else. The **per-key profile** (a model with a layout file, the
PK02 first) adds (the picture write, slot map and ones checksum are verified on a PK02 with
`royuan-probe`; the plugin path itself and realtime are not):

* The model is chosen by hand: setting `model` = `pk02` "POJUN PK02" (default `generic`, built-in
  effects only; the old key `layout` is read as an alias). Auto-detection is off
  (the vendor device id is not in `GET_REV`; its source is unknown). The plugin reads `0x87` (state) and `0x8C` (stored picture, compared before a flash write).
* Per-key static colours: `SET_USERPIC` (`0x0C`, 7 frames) + SET_LED_PARAMS mode 13, only on change
  and at least 2 s apart (assumed flash).
* Realtime colour: mode 21 selected once + `SET_DIRECT` (`0x0E`) stream with the colour of the central key
  of software effects. On by default for the PK02 (verified: smooth stream, stored picture
  untouched), off for the generic model; setting `realtime_direct` overrides. On entry the plugin
  restores the last state the user applied through the app (hardware state or picture mode; a BIT7
  `0x87` read only when none) on shutdown. The picture itself is in flash and stays.
* The stored picture is read (`GET_USERPIC`) before a write and flash is only written when it
  differs; writes skipped while the receiver's keyboard is asleep stay pending and are retried by
  `tick`, and the current state is applied again once after every wake. Wired and receiver share one
  device id (`state_key`), old path based state is adopted.
* The checksum is per model (`checksum` in `layouts/<name>.meta.toml`): `pk02` = ones complement
  (verified on hardware); generic = NextPowerOfTwo (`CHECKSUM_PROFILES.legacy`).

Details, the vendor protocol table, how to add a model and the verified / unverified table:
[docs/hardware/royuan-keyboard.md](../../docs/hardware/royuan-keyboard.md). Layout files are
generated: `cargo run --manifest-path tools/gen-layout/Cargo.toml [-- --check]` (CSV + meta ->
`layouts/<name>.toml` and `layouts.luau`). Never sent by any profile: `0x7F`, `0x30`, `0x31`.

## Safety: never stream

OpenRGB marks this device `@save`: the keyboard stores every SET_LED_PARAMS, probably in flash.
Therefore:

1. `apply_mode` only records the requested state; `flush` (called once per host pass) writes it
   **only if it differs** from the last state this plugin sent, and never closer than 500 ms to
   the previous write (it sleeps the remainder, inside the 5 s call budget). The plugin API has no
   timer callback, so it cannot hold a state back and merge a burst into one write: every
   *distinct* state the host offers is written, 500 ms apart. Merging bursts (for example a slider
   being dragged) has to happen in the host / UI before `apply_mode`.
2. Software effects and per-frame (direct) rendering are **refused** (`apply_mode` returns
   `false`, `render` does nothing). Only the keyboard's own effects and a static colour work. A
   host zone running a software effect leaves the keyboard unchanged.
3. Only command `0x07` is ever sent, only to interface 2. `probe`, `init` and `shutdown` write
   nothing, and nothing is ever read.

Limits that follow: the keyboard has no readback, so the first change after the plugin starts
always writes once (the plugin cannot know what is stored), and the host re-applies the saved
mode on every start. Brightness and speed are the host's 0..100 scaled to 0..4 / 0..max.

## Mapping from the host

| Host | Keyboard |
|---|---|
| static colour | mode `0x01`, speed 0, brightness 4, colour |
| off | mode `0x00` |
| `hw:<effect>` | its mode, scaled speed and brightness, first palette colour (white if none) |
| device setting *Random colours* | dazzle `0x08` for modes that support it (colour ignored) |

Not mapped from OpenRGB: the "Direct" mode of the *Always on* effect with random colours
(use *Random colours* with any other effect), and light shadow (`0x15`), which the header lists
but OpenRGB never exposes as a mode.

## Tests

`tools/run_all.sh check` (golden IO logs, see `tests/README.md`) and
`cargo test -p zerorgb-plugin-host --test royuan_keyboard`.

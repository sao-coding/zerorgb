# Royuan keyboard (POJUN / Epomaker TH80 Pro class)

Status: the `plugins/royuan-keyboard` plugin is **not verified on hardware**. It has the legacy
profile (effects + one whole-keyboard colour) and, for a model with a layout file (first: the PK02,
vendor `yc500_kg039_24_2m`), a per-key profile built from the vendor software's protocol
(see [PK02 per-key profile](#pk02-per-key-profile-vendor-protocol-yc500_kg039_24_2m) and the
[verified / unverified table](#verified--unverified)). Hardware results are produced with
`tools/royuan-probe`.

## Device

| | |
|---|---|
| Vendor | Royuan (樂源), USB VID `0x3151` |
| Wired | `3151:4010` |
| 2.4 GHz dongle | `3151:4011` |
| Interfaces (Windows) | `MI_00`, `MI_01`: keyboard / consumer / mouse, **never open**. `MI_02`: vendor defined HID, lighting |

OpenRGB (GPL-2.0-or-later, commit `8e12f5b645977b1445a01595d0fe9942b04d8e0e`) registers both
PIDs as "Epomaker TH80 Pro (USB Cable / Dongle)" through `DetectRoyuanLegacyKeyboardControllers`,
HID interface 2, profile `RoyuanKeyboardProfile::EpomakerLegacy()`. Other Royuan PIDs (Akko
`0x4003`, `0x4015`, `0x5029`) use other profiles and are not covered.

## Legacy protocol (from OpenRGB)

All writes are HID feature reports: report id `0x00` + 64 data bytes = 65 bytes.

SET_LED_PARAMS (`0x07`), byte offsets after the report id:

| byte | value |
|---|---|
| 1 | `0x07` |
| 2 | mode |
| 3 | speed 0..5 (not reversed) |
| 4 | brightness 0..4 |
| 5 | option \| dazzle (`0x07` single colour, `0x08` random) |
| 6-8 | R, G, B |
| 9 | checksum over bytes 1..8 |
| rest | 0 |

NextPowerOfTwo checksum: `sum = bytes[1..=8]`, `p` = smallest power of two >= sum (from 1),
`(p - sum - 1) & 0xFF`. Example: `07 01 00 04 07 ff 80 00` sums to 402, p = 512, checksum `0x6d`.
(The other Royuan profiles use OnesComplement: `0xFF - (sum & 0xFF)`. The two are equal when
the sum is 257..512, so a single capture does not always tell them apart.)

The legacy profile has no readback (`0x87`) and no direct mode (`0x0E`). The mode table (values,
speed ranges, options) is in [the plugin README](../../plugins/royuan-keyboard/README.md).

**Persistence.** OpenRGB flags the device `@save` (every SET_LED_PARAMS is stored by the
keyboard). The plugin therefore never streams: change-only writes, 500 ms apart, command `0x07`
only, software effects refused.

## Hypotheses for other profiles (GK68HE Pro in OpenRGB) - superseded for the PK02 by the vendor protocol below

* `0x0E` SET_DIRECT_COLOR: `cmd, r, g, b, 0, 0, 0, checksum` (one colour for the board).
* `0x0C` SET_USERPIC: 7 frames; per frame `0x0C, layer, 0xFF, frame, len lo, len hi, 0, checksum`
  then up to 56 bytes of slot colours; frames 0..5 carry 56 bytes, frame 6 carries 48 (128
  slots x 3 bytes = 384). Checksum OnesComplement over the first 7 bytes.

Sending unknown commands can write flash or break the configuration, so they are **not** probed
blindly. The vendor software is captured instead.

## PK02 per-key profile (vendor protocol, `yc500_kg039_24_2m`)

Source: the vendor's "PK02 KEYBOARD Driver" (Electron app + a Rust helper that does the HID I/O),
read by hand. **No vendor code is in this repository**, only the protocol facts below and the LED
map (`plugins/royuan-keyboard/layouts/pk02.csv`: slot, HID usage, key name, vendor UI rectangle).
Everything here is **unverified on hardware** until the Phase A probe (below) has run.

Device identity in the vendor app: name `yc500_kg039_24_2m`, "PK02 KEYBOARD", wired `3151:4010`
(vendor device id `1034` = `0x040A`), dongle `3151:4011` (id `-2147484682`), HID usage page
`0xFFFF`, usage 2, interface 2.

Each command is a 64-byte feature report (report id 0 added by the OS layer). The vendor's helper
fills a checksum according to `BIT7` (byte 7 over bytes 0..6), `BIT8` (byte 8 over bytes 0..7) or
none. The algorithm is assumed to be ones complement `0xFF - (sum & 0xFF)`; OpenRGB's legacy
profile uses NextPowerOfTwo (see the checksum section).

| cmd | name | checksum | layout (bytes after the report id) |
|---|---|---|---|
| `0x07` | SET_LEDPARAM | BIT8 | `[1]` mode, `[2]` speed raw (vendor sends `4 - speed`), `[3]` brightness, `[4]` option, `[5..7]` RGB |
| `0x87` | GET_LEDPARAM | none | reply: `[0]=0x87`, then the same fields as above |
| `0x80` | GET_REV | none | reply: `[1..2]` firmware version u16 LE (vendor); the model id is hypothesised to be in here |
| `0x0C` | SET_USERPIC | BIT7 | 7 frames: `[0]=0x0C [1]=0 (layer) [2..3]=0x80,0x01 (u16 LE 384) [4]=frame 0..6 [5..6]=0 [7]=checksum [8..63]` = 56 data bytes |
| `0x8C` | GET_USERPIC | none | request `[0]=0x8C [1]=0 [2]=page 0..5`; six replies |
| `0x14` | SET_USERPIC_SIMPLE | BIT7 | `[1]` layer, `[2]` slot, `[8..10]` RGB (one key; not used) |
| `0x0E` | SET_WINDOS (screen colour) | BIT7 | `[1..3]` R, G, B. The vendor streams it every ~40 ms in mode 21 |
| `0x0D` | SET_AUDIO | BIT7 | music bands; not used |

SET_USERPIC data: 3 bytes R, G, B per matrix slot, slot order = the `slot` column of the layout
(128 slots = 384 bytes, zero padded to 7 x 56 = 392). The vendor waits a short delay between
frames and 1000 ms after the last one (`BIGCMDDELAY`).

LED modes (SET_LEDPARAM `[1]`): `13` = user picture (option = picture number 1..5 -> `0x00`,
`0x10`, `0x20`, `0x30`, `0x40`; the vendor writes colour `0,200,200` with it); `21` = screen
colour (brightness 4; the mode in which `0x0E` colours show); `66` = user colour.

### Mode ids: vendor table versus the legacy (OpenRGB) table

The ids line up one to one; only the names differ. Differences found (the legacy table in the
plugin is **not** changed):

| | vendor (`setLightSetting`) | legacy table in the plugin |
|---|---|---|
| `0x03` | "Neon" | `spectrum_cycle` |
| `0x04` | "Wave" (option `WAVEOP`) | `drift` |
| `0x05` | "Ripple", option 0 = full, 1 = single | `waves_ripple`, no option |
| `0x06` | "Raindrop" | `stars_twinkle` |
| `0x07` | "Snake" (zigzag / return) | `steady_stream` |
| `0x08` / `0x09` | "Press action" / "Converge" | `reactive` / `peaks_rising` |
| `0x0B` | "Kaleidoscope" | `caispring_surging` |
| `0x0C` | "Line wave" | `flowers_blooming` |
| `0x0D` | **user picture** | not offered |
| `0x0F` | "Circle wave" | `peak_turn` |
| `0x10` | "Dazzling" | `inclined_rain` |
| `0x11` | "Rain down" | `snow` |
| `0x12` | "Meteor" | `meteor` |
| `0x13` | "Press action off" | `through_the_snow` |
| `0x14`, `0x16` | music follow 3 / 2 | not offered |
| `0x15` | screen colour | not offered ("light shadow" in OpenRGB) |
| `0x17`, `0x18` | "Train", "Fireworks" | not offered |
| speed byte | vendor sends `4 - speed`, i.e. **higher raw value = slower**, range 0..4 | plugin sends the scaled value directly, range up to 5 for most modes, so host speed 100 % is the slowest setting if the vendor's direction is right |

(The vendor ids are decimal in the JS: 13 = `0x0D`, 21 = `0x15`; the table above uses hex.) The
speed direction and range mismatch is the one that matters; both are unverified.

### Checksum algorithm (single constant per profile)

`R.CHECKSUM_PROFILES` in `plugins/royuan-keyboard/royuan.luau` holds one value per profile
(`legacy`, `pk02`): `"npot"` (OpenRGB NextPowerOfTwo, the default) or `"ones"` (`0xFF - (sum &
0xFF)`). The two only agree when the byte sum is 129..512, so a packet with a larger sum can pass with the
wrong algorithm, and an all-small packet (sum < 129) tells them apart. `royuan-probe checksum-test` settles it on the PK02; change `pk02 = "ones"` if it
says so. Until then **NextPowerOfTwo stays the default**.

### What the plugin does with a recognised model

* The model is read at `probe()`: a read-only `GET_REV` (`0x80`) is sent and the reply is searched
  for the 16-bit base of each layout's `device_ids` (`1034` -> `0x040A`; the dongle id
  `-2147484682` has the same low 16 bits), little or big endian. **This location is a
  hypothesis**. If nothing matches, the plugin logs the raw reply and falls back to the legacy
  single-colour profile. The device setting `layout` forces a model (`pk02`) or turns the
  per-key profile off (`none`).
* One zone `keyboard` with one LED per key of the layout (100 for the PK02: the two ISO slots
  `10` and `75` have no drawn key). The plugin API has no per-LED positions yet, so the zone is
  `linear`; LED `i` is the `i`-th row of the layout in slot order, and `x, y, w, h` of every key
  are in `layouts/<name>.toml` for a UI that wants to draw them.
* **Per-key static colours** (the host's Direct mode, held until replaced) -> SET_USERPIC to
  picture layer 0 then SET_LEDPARAM mode 13 / option picture 1. Assumed to write flash: only when
  the picture changed, at least 2 s between pictures (a picture requested sooner is held and
  written on the next pass that is allowed to; if nothing triggers another pass the last one can
  stay unwritten). Writes take ~1.5 s (7 frames, the 1 s settle delay).
* **Software per-frame effects are refused** for pictures (same rule as the legacy profile).
* **Realtime whole-keyboard colour**: setting `realtime_direct` (default **off**). When on,
  software effects drive the keyboard with their average colour: SET_LEDPARAM mode 21 once, then
  `0x0E` per frame (max_fps 25). Per-key Direct frames still go to the picture.
* Static / off / hardware effects behave exactly as in the legacy profile (SET_LEDPARAM only).

### Adding a model

Royuan boards share the PIDs `0x4010` / `0x4011` between dozens of models with different key
counts, so the layout is per model and picked by a firmware device id, not by the PID.

1. On the PC with the keyboard (vendor software closed): `royuan-probe ident` sends `GET_REV` and
   prints the raw reply, searching it for a value (`--id`, default 1034). Note the bytes that
   identify the model; compare with the id the vendor software lists for the model.
2. Put the LED map in `plugins/royuan-keyboard/layouts/<name>.csv` with the PK02 columns
   (`slot,matrix_bytes,hid_usage,key,x,y,w,h`; y is negative downwards, empty rect = no key).
3. Add `layouts/<name>.meta.toml` with `name`, `display_name`, `device_ids = [wired, dongle]` and
   `slot_count`.
4. `cargo run --manifest-path plugins/royuan-keyboard/tools/gen-layout/Cargo.toml` writes
   `layouts/<name>.toml` and `layouts.luau` (`--check` fails when they are out of date). Add
   `<name>` to the per-profile checksum table if it differs from the default.
5. Verify with `royuan-probe pic --walk` that every slot lights the key the CSV names.

## Hardware probe (`royuan-probe`)

`tools/royuan-probe`, a static exe (`RUSTFLAGS="-C target-feature=+crt-static" cargo build
--release -p royuan-probe`, output `target/release/royuan-probe.exe`). It only opens VID `3151`,
PID `4010` / `4011`, interface 2; never sends `0x7F`, `0x30`, `0x31`; writes are at least 100 ms
apart (the `direct` stream uses 40 ms, as the vendor does). Global options: `--pid`,
`--checksum ones|npot` (default `ones`).

| command | what it does |
|---|---|
| `list` | enumerate matching devices and interfaces, no traffic |
| `ident` | `GET_REV`, print the reply, search it for the device id (LE / BE) |
| `read-ledparam` | `0x87` with a BIT8 checksum and with none; prints both replies and which is valid |
| `checksum-test` | two static SET_LEDPARAMs with byte sum < 128 (ones vs npot), reads each back, prints which was accepted, restores the original |
| `direct --rgb RRGGBB --secs N [--cycle]` | mode 21, `0x0E` every 40 ms, restores LEDPARAM |
| `pic --slot S --rgb RRGGBB` / `--all` / `--walk [--from --to]` | writes picture 1 (backup of the old one to `--backup` first), selects mode 13. `--walk` is one flash write per key |
| `pic --restore FILE` | writes the backup (picture and LEDPARAM) back |

A reply counts as valid only when byte 0 echoes the command **and** differs from the request
(a keyboard that ignores a bad request may hand the request buffer back). The picture backup keeps
the six raw replies; `--restore` refuses a backup whose replies start with the `0x8C` echo
(header layout unknown) rather than write a shifted picture to flash.

## Verified / unverified

Nothing below has run against a real PK02 yet; "verified" means checked against the vendor
software's own code or by unit tests of the byte layout.

| Item | Status |
|---|---|
| Legacy SET_LED_PARAMS layout and mode table (OpenRGB) | ported, byte layout unit-tested; **not run on hardware** |
| `0x07` / `0x0C` / `0x0E` / `0x87` / `0x8C` / `0x80` byte layouts | read from the vendor software, unit-tested; **unverified on hardware** |
| Checksum algorithm for the PK02 (ones vs npot) | **unverified**; plugin default npot; `royuan-probe checksum-test` decides |
| `0x87` readback works on the PK02 | likely (vendor reads it); **unverified**, `read-ledparam` |
| Model id in the `GET_REV` reply (`0x040A`) | **hypothesis**; `royuan-probe ident`; `layout = pk02` forces it |
| Slot -> key map of `pk02.csv` | from the vendor UI; **unverified**, `pic --walk` |
| R, G, B byte order per slot in the picture | assumed R, G, B; **unverified** |
| Picture write only to layer 0 / picture 1 and mode 13 shows it | from the vendor code; **unverified** |
| Pictures and LEDPARAM are stored in flash | **assumed** (hence 2 s spacing, change-only) |
| `0x0E` in mode 21 is RAM-only (safe to stream) | **unverified**; `realtime_direct` stays off; `royuan-probe direct` |
| Speed direction (`4 - speed`) and range 0..4 | vendor code; legacy table sends the other way; **unverified** |
| Wired versus dongle: same protocol | assumed |
| Per-LED positions in the host UI | not supported by the plugin API yet; layout positions are data only |

## Per-key research procedure

Goal: see what the original POJUN / Epomaker software writes when it sets per-key colours.

1. On the PC that has the vendor software and the keyboard, install
   [USBPcap](https://desowin.org/usbpcap/) (and Wireshark with the USBPcap interface). Capturing
   is passive; it does not talk to the keyboard.
2. Start a Wireshark capture on the USBPcap root hub the keyboard hangs on (the keyboard
   appears as `3151:4010` in the device list; use the wired connection). Save as `.pcapng`.
3. In the vendor software change **one** thing, e.g. set key `Esc` to pure red, then stop.
   Name the capture accordingly (`esc-red.pcapng`).
4. Repeat from a clean state for a second capture that differs in exactly one thing (e.g. `A`
   in red instead of `Esc`, or `Esc` in green).
5. Decode: `royuan-capture-decode esc-red.pcapng` prints each SET_REPORT to interface 2 with
   command byte, header bytes, checksum validity (both algorithms), the payload, and groups
   multi-frame transfers (`0x0C` frames 0..N).
6. Diff: `royuan-capture-decode --diff esc-red.pcapng a-red.pcapng` shows which payload offsets
   differ (key index, RGB offsets). Diffs of the reassembled group data print the hypothetical
   slot/channel (`offset / 3`, `offset % 3`).
7. Keep the captures out of the repository unless the owner agrees; they contain keyboard
   traffic of that session (the tool only decodes interface 2 of VID 3151).

The tool (`tools/royuan-capture-decode`, no install needed):

```
cargo build --release -p royuan-capture-decode          # for a fully static exe on Windows:
set RUSTFLAGS=-C target-feature=+crt-static & cargo build --release -p royuan-capture-decode
royuan-capture-decode capture.pcapng
royuan-capture-decode --diff a.pcapng b.pcapng
```

Options: `--vid <hex>` (default 3151), `--interface <n>` (default 2), `--any-vendor`,
`--known-only`. Details it relies on: USBPcap link type 249; control transfers `0x21 / 0x09`
(HID SET_REPORT) with `wIndex` = interface; the device is identified from a GET_DESCRIPTOR
response in the same capture (start capturing before replugging, or the device shows as "vid:pid
unknown" and is kept unless `--known-only`). Interrupt OUT writes are not decoded.

## Open questions

* Everything marked unverified in the table above; first run `royuan-probe ident`, `read-ledparam`,
  `checksum-test`, `direct` and `pic --walk` on the PK02.
* Layouts for other Royuan models (see [Adding a model](#adding-a-model)); the TH80 Pro / POJUN
  legacy profile stays a single colour until someone captures or documents its per-key protocol.
* USB usage page / usage of MI_02: the vendor lists `0xFFFF` / 2 for the PK02, the plugin matches
  by interface number only.
* Per-LED positions need plugin API support (zones are `linear`/`single`/`matrix` only).

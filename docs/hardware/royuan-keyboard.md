# Royuan keyboard (POJUN / Epomaker TH80 Pro class)

Status: the `plugins/royuan-keyboard` plugin has not itself run on hardware (the PK02 protocol pieces
have, via `royuan-probe`; see the verified table). It has the legacy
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
none. The algorithm is ones complement `0xFF - (sum & 0xFF)` (verified on a PK02, see below);
OpenRGB's legacy profile uses NextPowerOfTwo (see the checksum section).

| cmd | name | checksum | layout (bytes after the report id) |
|---|---|---|---|
| `0x07` | SET_LEDPARAM | BIT8 | `[1]` mode, `[2]` speed raw (vendor sends `4 - speed`), `[3]` brightness, `[4]` option, `[5..7]` RGB |
| `0x87` | GET_LEDPARAM | BIT7 (required) | reply: `[0]=0x87`, then the same fields as above |
| `0x80` | GET_REV | BIT7 (required) | reply: `[1..2]` firmware version u16 LE (PK02: `0x0501`). The vendor model id (1034) is **not** in it |
| `0x0C` | SET_USERPIC | BIT7 | 7 frames: `[0]=0x0C [1]=0 (layer) [2..3]=0x80,0x01 (u16 LE 384) [4]=frame 0..6 [5..6]=0 [7]=checksum [8..63]` = 56 data bytes |
| `0x8C` | GET_USERPIC | BIT7 (required) | request `[0]=0x8C [1]=0 [2]=page 0..5`; six replies, each 64 raw data bytes with no echo header |
| `0x14` | SET_USERPIC_SIMPLE | BIT7 | `[1]` layer, `[2]` slot, `[8..10]` RGB (one key; not used) |
| `0x0E` | SET_WINDOS (screen colour) | BIT7 | `[1..3]` R, G, B. The vendor streams it every ~40 ms in mode 21 |
| `0x0D` | SET_AUDIO | BIT7 | music bands; not used |

SET_USERPIC data: 3 bytes R, G, B per matrix slot, slot order = the `slot` column of the layout
(128 slots = 384 bytes, zero padded to 7 x 56 = 392).

**GET requests need the BIT7 checksum.** On a PK02 a GET request without it returns all zeros, and
later requests then just return the stale previous reply, so a probe that does not check this can
think BIT8 / no checksum "worked". `royuan-probe` therefore sends BIT7 and polls up to 5 times, 80 ms
apart, for a reply whose byte 0 echoes the command. The vendor waits a short delay between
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

### Checksum algorithm (one constant per profile / model)

The generic profile's value is `R.CHECKSUM_PROFILES.legacy` in `plugins/royuan-keyboard/royuan.luau`;
each model carries its own in `layouts/<name>.meta.toml` (`checksum`). Values:
`"npot"` (OpenRGB NextPowerOfTwo) or `"ones"` (`0xFF - (sum & 0xFF)`). The two only agree when the
byte sum is 129..512, so ordinary packets can pass with the wrong algorithm.

* model `pk02` (yc500) = **`ones`**. Verified on a PK02: `royuan-probe checksum-test` (sum 37 case)
  showed SET_LEDPARAM accepted with ones complement and rejected with NextPowerOfTwo.
* generic (`legacy`; OpenRGB / TH80 Pro class) = `npot`, unchanged, until another board proves
  otherwise.

### What the plugin does with a chosen layout

* **The model is chosen by hand**: device setting `model` (display name "Model") = `pk02` "POJUN PK02" (default
  `generic` = "Generic (built-in effects only)": legacy single colour). The option list comes from the
  layout files; the old key `layout` is still read as an alias. Auto-detection is **off**: the vendor software identifies the model by a numeric device id
  (PK02 wired = 1034) that its helper reads from the firmware, but **where that id comes from is
  unknown**. `GET_REV` (`0x80`) does not contain it (PK02: bytes 1..2 = `0x0501`, firmware
  version). The plugin sends no read at probe time (its only read is the realtime-exit state below). The `device_ids` in the layout files are kept as
  data for when the source is found.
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
* **Realtime whole-keyboard colour** (software effects): on by default for models whose layout
  has `realtime = true` (PK02: `0x0E` verified); the setting `realtime_direct` can turn it off. The
  generic model has no realtime (0x0E unverified there) and refuses software effects. Mode 21 is
  selected once on entry, then one `0x0E` with the average colour per frame (max_fps 25). On entry
  the plugin remembers what to put back: the **last state the user applied through the app** (hardware
  effect / static colour, or the picture mode), not the state the keyboard had before the app; only
  when nothing was applied this session, the LEDPARAM read with `0x87` (BIT7). Only that RAM-only
  mode is undone on exit: the per-key picture is in flash and stays, and nothing is written on exit
  otherwise. Switching to a hardware effect, static or a picture overwrites mode 21 anyway. Per-key
  Direct frames still go to the picture (change-only, 2 s apart).
* **Picture upload (plugin 0.3.1).** The keyboard's stored picture is read once after start / wake
  (`GET_USERPIC`, 6 pages) and kept as a cache; a write goes out only when the new picture differs
  from it (if the keyboard is not in picture mode only the mode is selected, after a `0x87` read).
  An upload is 7 `SET_USERPIC` frames. Over the receiver each frame is acknowledged (the drained
  reply echoes `0x0C`; a reply that carries another frame number is a stale ack): a missing or wrong
  ack re-sends that frame, up to 3 tries. Then the picture is read back and only the frames whose 56
  bytes differ are written again (3 repair rounds); mode 13 is selected and the cache updated **only
  when the readback matches** (wired: a second read 300 ms later before rewriting anything). There is
  no fixed settle delay: over the receiver the readback is the next pass (~1 s later), wired it
  follows at once. If the readback never matches in two uploads in a row, or cannot be read at all,
  the plugin trusts the acks instead of rewriting flash for ever. The first edit is written at once;
  further edits are held back until 2 s after the previous upload ended and only the newest is
  written. Every upload logs one line: frames sent, re-sent, unacked, readback result, mode select,
  total ms. Whether the frame number is really echoed in the ack is **unverified** (the plugin accepts
  an ack without a number); the readback is the authority.
* **Per key edits (plugin 0.3.2).** `SET_USERPIC_SIMPLE` (`0x14`, `[0x14, layer 0, slot, 0, 0, 0, 0,
  checksum, r, g, b]`, BIT7) is **verified on a PK02 over the receiver**: it changes exactly that
  slot's 3 bytes of the stored picture, shows at once in mode 13, survives a power cycle, is never
  acknowledged, ~280 ms per key over the receiver. When the new picture differs from the cached
  keyboard picture in at most 12 keys (`KEY_BURST_MAX`) the plugin sends one `0x14` per changed
  key (no ack wait, relay gap kept, no 2 s spacing), then reads the picture back once, updates the
  cache and selects mode 13 only if the keyboard is not in it. More keys, or a readback that
  disagrees with what was sent: the full acked `0x0C` upload. Over the receiver the readback is the
  next pass (call budget). Wired `0x14` is covered by tests only so far, not hardware-verified. Over the receiver the compare and the
  write are separate passes (call budget). A write skipped while the keyboard is unreachable stays pending
  (nothing is marked as sent; a half written picture is treated as unknown) and the plugin's `tick`
  (once a second) retries it. Two consecutive "not reachable" status polls mark the keyboard asleep;
  when it answers again the current request is applied once more (hardware state rewritten, picture
  compared / written), because it may have been changed meanwhile.
* **Identity.** Wired (`4010`) and receiver (`4011`) share the device id
  `community.royuan-keyboard/keyboard` (`state_key` in plugin.toml), so the per-key colours and
  settings are the same for both. State saved under the old path based ids is adopted on first start
  (best entry with visible colours, then most recent). The per-key editor seeds from the keyboard's
  stored picture (plugin `read_direct`) when no per-key colours are saved.
* Static / off / hardware effects behave exactly as in the legacy profile (SET_LEDPARAM only).

### Adding a model

Royuan boards share the PIDs `0x4010` / `0x4011` between dozens of models with different key
counts, so the layout is per model. It cannot be chosen by PID; until the vendor's device id source is
found it is chosen by hand with the `model` setting.

1. Note the model's vendor device id from the vendor software if it shows one (`royuan-probe ident`
   prints the `GET_REV` reply and searches it for `--id`, but on the PK02 it is not there).
2. Put the LED map in `plugins/royuan-keyboard/layouts/<name>.csv` with the PK02 columns
   (`slot,matrix_bytes,hid_usage,key,x,y,w,h`; y is negative downwards, empty rect = no key).
3. Add `layouts/<name>.meta.toml` with `name`, `display_name` (shown in the Model setting),
   `checksum` (`ones` / `npot`), `device_ids = [wired, dongle]` and `slot_count`.
4. `cargo run --manifest-path plugins/royuan-keyboard/tools/gen-layout/Cargo.toml` writes
   `layouts/<name>.toml` and `layouts.luau` (`--check` fails when they are out of date). Add
   `<name>` to the per-profile checksum table if it differs from the default.
5. Verify with `royuan-probe pic --walk` that every slot lights the key the CSV names, then add
   the model to the `model` choice (automatic from `layouts.luau`).

## 2.4 GHz receiver (`3151:4011`)

Observed on hardware: a keyboard on the receiver shows up as PID `0x4011`, HID interface 2, usage
`ffff:0002`, product "2.4G Wireless Keyboard". Direct GET_LEDPARAM (BIT7, BIT8, none) returns
only zeros: **the receiver does not pass packets through without the relay handshake below**. The
vendor helper (`iot_driver`) marks this device `dongle_common`; its JS never builds relay packets
itself (the helper takes "device type behind the receiver": 1 keyboard, 2 mouse).

Protocol facts (from the sharkfin `PROTOCOL.md`, licence unknown: used as a reference for facts
only, no code copied; marked hardware-verified there on a yc500 board). Same 64-byte feature
reports, report id 0. Receiver opcodes carry the BIT7 ones-complement checksum; their replies do
not echo the opcode.

| opcode | meaning |
|---|---|
| `0xF7` status | reply byte 0 = 1 when a relayed reply waits; 1 = battery %; 3 = keyboard flag (doc: 0 = online, **unverified**); 5 = 1 when the receiver accepts a command to relay; 6 = 1 keyboard / 2 mouse / 3 both |
| `0xF6 0x0A` | select the keyboard as relay target for the next packet |
| `0xFC` (bare) | release a relayed reply for reading |
| `0xFB` link | `00 64 00 01 00` offline, `00 64 01 01 00` online |
| `0xF0` / `0xF1` | unsupported on `0x4011` (replay the previous reply) |
| `0xF8` / reset | RF bootloader: **never sent** |
| `0xFE n` | next packet length, only before audio frames: not used |

Relayed exchange (what the plugin and the probe do for every packet):

1. poll `0xF7` until byte 5 = 1 (5 polls, 100 ms apart);
2. send `[0xF6, 10]`;
3. send the keyboard packet with its usual checksum (BIT7 for GETs, the model's SET checksum);
4. GET: poll `0xF7` until byte 0 = 1 (5 x 100 ms), send `0xFC`, then `get_feature` returns the
   keyboard's reply with the opcode echoed (bulk reads such as USERPIC are raw pages as wired);
   SET: the receiver **also keeps an acknowledgement for a SET** (hardware observation on 3151:4011:
   after a relayed SET_LEDPARAM `0xF7` byte 0 stays 1 with no GET pending; a later GET then fails or
   reads the stale reply). So after every SET the plugin / probe polls `0xF7`, and on byte 0 = 1
   sends `0xFC` and reads the reply (expected to echo the SET opcode); before every exchange any
   waiting reply is drained first. The probe prints what it drains (`--rf-trace`, `raw-set`).
   Delays are tunable in the probe: `--rf-gap-ms` (default 70), `--rf-settle-ms` (extra wait after a
   SET before polling for the acknowledgement, default 0), `--rf-ack-polls` (default 3).

Without step 2 the packet is dropped. Timing defaults in the plugin (relay path): 70 ms after every
relayed packet, +800 ms after a mode change and 400 ms after entering realtime colour, 5 ms between
picture frames (vendor app over 2.4 GHz, from its JS), the usual 2 s between pictures. One relayed
SET costs at least ~150 ms, so realtime colour is capped at 5 fps (`RF_REALTIME_FPS`) and a colour
is only sent when it changed.

Plugin behaviour (`pid == 0x4011`):

* every send / get goes through `royuan.relay_set` / `relay_get` (shared helper, unit-tested with a
  receiver simulator in `crates/zerorgb-plugin-host/tests/royuan_dongle.rs`);
* offline / asleep keyboard: the receiver never reports "accepts a command" within 5 polls, the
  write is skipped without an error, logged once, and retried by the next flush after 2 s (the
  requested state is kept, the latest one wins). The status flag (byte 3) is **not** used until
  verified (`RF_TRUST_ONLINE_FLAG`); `royuan-probe rf-status` prints it so it can be checked;
* `call_budget_ms = 4000`: a picture upload over the receiver needs ~3 s (8 handshakes + settle).

| Item (receiver) | Status |
|---|---|
| Direct GET_LEDPARAM on `0x4011` returns zeros (no relay) | **verified** (hardware) |
| Relay handshake, SET_LEDPARAM / SET_USERPIC / reads over the relay | from the sharkfin doc (hardware-verified there); **not yet run by us** |
| Status byte 3 as "keyboard online" | unverified; not used |
| `0x0E` realtime over the relay, and the 5 fps cap | **unmeasured** |
| Offline detection through "receiver does not accept a command" | unverified (behaviour of the receiver with a sleeping keyboard unknown) |
| Picture upload over RF (the vendor app does it, 5 ms frame delay, +800 ms after a mode change) | follows the vendor timing; **not run on hardware** |

## Hardware probe (`royuan-probe`)

`tools/royuan-probe`, a static exe (`RUSTFLAGS="-C target-feature=+crt-static" cargo build
--release -p royuan-probe`, output `target/release/royuan-probe.exe`). It only opens VID `3151`,
PID `4010` / `4011`, interface 2; never sends `0x7F`, `0x30`, `0x31`; writes are at least 100 ms
apart (the `direct` stream uses 40 ms, as the vendor does). Global options: `--pid`,
`--checksum ones|npot` (default `ones`), `--relay auto|on|off` (default `auto`: on for the
receiver, PID `0x4011` and every dongle rule of `plugin.toml`; then every command below goes
through the relay exchange; `0xF8` is refused).

| command | what it does |
|---|---|
| `list` | enumerate matching devices and interfaces, no traffic |
| `rf-status` | receiver only, read-only: `0xF7` and `0xFB` printed raw and decoded (check the keyboard-online flag with the keyboard on / asleep) |
| `raw-set` | one SET_LEDPARAM static colour (`--rgb`, `--brightness`, `--secs` hold), prints every `0xF7` status and drained reply, reads the state back, restores the original |
| `ident` | `GET_REV` (BIT7), print the reply, search it for the device id (LE / BE) |
| `read-ledparam` | `0x87` with BIT7, BIT8 and no checksum; prints the replies and which is valid (only BIT7 is on a PK02) |
| `checksum-test` | two static SET_LEDPARAMs with byte sum < 128 (ones vs npot), reads each back, prints which was accepted, restores the original |
| `direct --rgb RRGGBB --secs N [--cycle]` | mode 21, `0x0E` every 40 ms (through the relay on the receiver, slower), prints the achieved packets/s, restores LEDPARAM |
| `key-set --slot S --rgb RRGGBB [--select] [--secs N] [--no-restore]` | tests `SET_USERPIC_SIMPLE` (`0x14`, unverified, not used by the plugin): reads the stored picture, sets ONE key, reads it again (stored? other keys untouched?), holds N s so you can see whether it shows at once, then writes the old colour back. `--no-restore` leaves it for a power cycle test |
| `pic --slot S --rgb RRGGBB` / `--all` / `--walk [--from --to]` | writes picture 1 (backup of the old one to `--backup` first), selects mode 13. `--walk` is one flash write per key |
| `pic --restore FILE` | writes the backup (picture and LEDPARAM) back |

A reply counts as valid only when byte 0 echoes the command **and** differs from the request
(a keyboard that ignores a bad request may hand the request buffer back). The picture backup keeps
the six raw 64-byte replies (verified: no echo header); `--restore` still refuses a backup whose
replies start with the `0x8C` echo rather than write a shifted picture to flash.

## Verified / unverified

Hardware results are from a PK02 (`3151:4010`, wired, GET_REV firmware `0x0501`) driven with
`royuan-probe`. Everything else is from the vendor software's code or OpenRGB and only unit-tested.

| Item | Status |
|---|---|
| GET requests (`0x87`, `0x80`, `0x8C`) need the BIT7 ones-complement checksum; without it replies are zeros / stale | **verified** |
| `0x87` GET_LEDPARAM readback; the keyboard was in mode 13, option 0, rgb `00c8c8` (what the vendor writes with mode 13) | **verified** |
| SET_LEDPARAM checksum on the PK02: ones complement accepted, NextPowerOfTwo rejected | **verified** |
| SET_USERPIC picture write, slot map of `pk02.csv` (`pic --slot 0` lit exactly Esc, `--walk` order confirmed) | **verified** |
| USERPIC byte order is R, G, B per slot (`ff0000` lit Esc red; the restored `e6 08 89` picture showed the original pink) | **verified** |
| GET_USERPIC: six raw 64-byte pages, no echo header; `pic --restore` restores the picture | **verified** |
| Vendor model id (1034) in the `GET_REV` reply | **verified absent**; source of the id unknown, auto-detect stays off |
| Plugin per-key path end to end (host Direct frames -> picture -> mode 13) | not run on hardware (byte layout unit-tested) |
| Pictures and LEDPARAM are stored in flash | **assumed** (hence 2 s spacing, change-only) |
| `0x0E` in mode 21 (`direct --cycle --secs 10`: 238 packets, ~42 ms apart): smooth rainbow on the whole keyboard; the stored picture was intact after restoring LEDPARAM mode 13, so `0x0E` does not touch it | **verified** on a PK02 (generic model: unverified) |
| Plugin realtime path (mode 21 once, `0x0E` per frame, restore on exit) | unit-tested; **not run on hardware** |
| Speed direction (`4 - speed`) and range 0..4 vs the legacy table | vendor code; **unverified** |
| Legacy profile (OpenRGB TH80 Pro class) incl. npot checksum | ported, unit-tested; **not run on hardware** |
| Wired versus dongle: same protocol | **no**: the receiver needs the relay handshake (see "2.4 GHz receiver") |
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

* Everything marked unverified in the table above; next on the PK02: `royuan-probe direct`.
* Where the vendor's numeric device id (PK02 wired = 1034) comes from; without it models cannot
  be auto-detected.
* Layouts for other Royuan models (see [Adding a model](#adding-a-model)); the TH80 Pro / POJUN
  legacy profile stays a single colour until someone captures or documents its per-key protocol.
* USB usage page / usage of MI_02: the vendor lists `0xFFFF` / 2 for the PK02, the plugin matches
  by interface number only.
* Per-LED positions need plugin API support (zones are `linear`/`single`/`matrix` only).

## References

* sharkfin `PROTOCOL.md` (receiver opcodes `0xF6` / `0xF7` / `0xFB` / `0xFC` and the relay sequence).
  Licence unknown: only the protocol facts are used, no code.
* The vendor app's JS and its helper's device table (the helper hides the handshake; timings above).

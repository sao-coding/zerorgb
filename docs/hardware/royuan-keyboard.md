# Royuan keyboard (POJUN / Epomaker TH80 Pro class)

Status: the `plugins/royuan-keyboard` plugin (effects + one whole-keyboard colour) is **not
verified on hardware**. Per-key lighting is **unknown** and only researched with a capture tool
(below); nothing per-key is in the plugin.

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

## Hypotheses for other profiles (GK68HE Pro in OpenRGB) - NOT confirmed for this keyboard

* `0x0E` SET_DIRECT_COLOR: `cmd, r, g, b, 0, 0, 0, checksum` (one colour for the board).
* `0x0C` SET_USERPIC: 7 frames; per frame `0x0C, layer, 0xFF, frame, len lo, len hi, 0, checksum`
  then up to 56 bytes of slot colours; frames 0..5 carry 56 bytes, frame 6 carries 48 (128
  slots x 3 bytes = 384). Checksum OnesComplement over the first 7 bytes.

Sending unknown commands can write flash or break the configuration, so they are **not** probed
blindly. The vendor software is captured instead.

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

* Per-key command: does this keyboard have `0x0E` / `0x0C` like the GK68HE Pro, or something else?
* Key -> LED index map (and layer / slot layout) of the TH80 Pro / POJUN layout.
* Do writes persist across power cycles (flash), and how often may they be sent? Speed and
  brightness direction (is a higher speed value faster?) is also unchecked.
* USB usage page / usage of MI_02 (the plugin matches by interface number only).
* Wired versus dongle: identical protocol assumed (OpenRGB treats both the same).

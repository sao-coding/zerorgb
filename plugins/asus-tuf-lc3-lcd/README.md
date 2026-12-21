# zerorgb-asus-tuf-lc3-lcd

zerorgb plugin (host API 1, AGPL-3.0-or-later) for the screen of the **ASUS TUF GAMING LC III 360 ARGB LCD**
pump head (USB `0b05:1c7b`). LCD only; the pump-head ARGB lighting is not covered by the spec
and not implemented.

## Provenance

This plugin was originally implemented (history, no license consequence) **solely from the specification**
`docs/protocols/asus-tuf-lc3-lcd.md` (in the zerorgb main repository, not in this directory),
written by a separate person. The implementer did not read, fetch or search any other
implementation of this device, the vendor software, or the source repositories the spec was
derived from. Where the spec was silent or inconsistent, the plugin takes the conservative choice
and exposes it as a setting (below). Exception (0.1.2): the frame and control *timing* (frame
stream instead of control refresh, 100 ms pause after control commands, one retry of a failed
report) comes from inspecting the vendor app InfoHub's binary; no code from it was used. The manifest says
`protocol_provenance = "cleanroom-spec:docs/protocols/asus-tuf-lc3-lcd.md"`.

## Hardware model

| Role | USB interface | Report | Used for |
|---|---|---|---|
| primary (`[[match]]`) | 0 (usage page 0xFF06, OUT 0x01 / IN 0x82) | 440 bytes | control commands |
| companion `data` (required) | 1 (OUT 0x03 / IN 0x84) | 1024 bytes | frame data |

Both are written with a leading `0x00` report-id byte (441 / 1025 bytes through `dev:write`); the
spec warns that omitting it can wedge the device until re-plug. Nothing is ever read. The device
id comes from the HID serial.

## What works (by the spec; nothing here has been verified on hardware yet)

* One display `lcd`: 320x320, `rect`, JPEG, `max_fps = 10`, `max_bytes = 260100` (255 packets x
  1020 bytes), `brightness = true`. The host re-encodes the user's image; its JPEG is baseline
  4:4:4, which is what the spec describes (spec quality 95/80 is not controllable from a plugin).
* Rotation: the plugin declares no rotation offset, so 0 degrees is the panel's own orientation.
  How the pump head is mounted differs per machine (the spec's author: 180; the reference machine:
  turned 90 degrees left, which needs 270), so set it with the screen's rotation in the zerorgb UI
  (or `...:cover:<deg>` with `plugin_run`).
* Keeping the screen: the panel falls back to its built-in screen when the frame stream pauses.
  The vendor app InfoHub never re-sends control commands; its LCD worker wakes every ~12 ms and
  uploads the current frame whenever no command is queued, also for a still image. Control commands
  (power / brightness / screen type) go out only when a setting changes, each followed by a 100 ms
  pause. The plugin now does the same within the host's limits: still images are re-sent every
  `keepalive_ms` (default 100, the host's minimum), and the host's once-a-second `tick` re-sends
  the last frame (frame data only) after 500 ms without one, covering the time the host spends
  preparing new content. 0.1.1 re-sent the control sequence every second, also from `tick` with
  no frame behind it, and the panel flashed its built-in screen now and then. Periodic control
  refresh is now off by default (`control_refresh_ms`); when enabled it is only sent right before
  a frame.
* `display`: sends the pre-frame control sequence on interface 0 (`10 01 00 80 <power on>`,
  `12 01 00 80 <brightness>`, `1f 01 00 80 <screen type>`), then the frame on interface 1 as
  1020-byte chunks in 1024-byte reports: `08 <count|index> <flags LE: 00 80 on packet 0, 00 00
  otherwise> <data>`. Last chunk zero padded. Each control report is followed by a
  `control_delay_ms` pause (default 100, as InfoHub). A failed frame report is retried once after
  100 ms (as InfoHub); a second failure sends the abort report `ff 01` and re-raises the error.
* `set_display_brightness`: sends only `12 01 00 80 <level>` (0..100 % mapped per
  `brightness_scale`). Until the host sets one, frames use the spec's default argument 100.
* A screen the user never configured is left alone: `init` sends nothing.
* `shutdown`: does nothing on purpose. The spec has no release command and does not say the
  commands are non-persistent, so the panel keeps its last frame / brightness.
* Refuses frames needing more than 255 packets (the count is one byte; wrap-around is untested).

Never sent: firmware / boot-mode commands, the `30 01 00 80` size command, data command `0x09`,
raw RGB565 frames, any other opcode.

## Settings (device settings in the UI, or `--setting key=value` with `plugin_run`)

| Key | Default | Meaning |
|---|---|---|
| `screen_type` | `1` | argument of `1f`: 1 (final code path) or 2 (vendor analysis) |
| `screen_type_timing` | `before` | `before` / `after` / `both` / `never`: where `1f` goes relative to the frame data |
| `power_on_value` | `0` | argument of `10` that means "on" (0 per code and tests; 1 per one probe sequence); off is the opposite |
| `resend_controls_each_frame` | `false` | `false` sends the control sequence only before the first frame after start |
| `brightness_scale` | `percent` | `percent`: argument 0..100; `byte`: 0..255 (the spec's assumed range) |
| `brightness_zero_powers_off` | `false` | host brightness 0 additionally sends power off (and the next brightness > 0 power on); while "off", frames are sent without controls |
| `control_delay_ms` | `100` | sleep after each control report (0..120 ms) |
| `keepalive_ms` | `100` | re-send the current frame every N ms (100..60000, 0 = off); resets per driver start |
| `control_refresh_ms` | `0` (off) | re-send the control commands before a frame at most every N ms (0..10000) |
| `control_refresh_commands` | `all` | `all`: power, brightness, screen type; `screen_type`: only `1f` |

Out-of-range or unknown values fall back to the defaults.

## Uncertainties (see also the spec section 12)

1. Screen type value (1 or 2) and whether it must come before or after the data.
2. Power polarity.
3. Brightness range (0..100 vs 0..255) and whether 0 turns the panel off.
4. Whether the control sequence is needed per frame, and whether delays are needed.
5. Whether the panel holds the last frame or reverts to its built-in animation when the host stops
   sending. Seen on hardware: it reverts when the frame stream stops, hence `keepalive_ms` = 100.
6. Frame sizes above 255 packets are rejected rather than tried.
7. Whether the host-side JPEG (quality, any chroma subsampling choice) is accepted for every
   frame; the spec only reports quality 95 / 80, 4:4:4, baseline, non-optimized Huffman.
8. The abort path (`ff 01` after a failed write) is unexercised: the fixture backend cannot fail
   a write.
9. Persistence: the spec does not say whether brightness / screen type are stored by the firmware.

## Trying it on real hardware

```
plugin_run plugins/asus-tuf-lc3-lcd --real --do image:lcd:some.png:cover:180
plugin_run plugins/asus-tuf-lc3-lcd --real --setting screen_type=2 --setting screen_type_timing=after --do image:lcd:some.png:cover:180
plugin_run plugins/asus-tuf-lc3-lcd --real --setting power_on_value=1 --do image:lcd:some.png:cover:180
plugin_run plugins/asus-tuf-lc3-lcd --real --setting brightness_scale=byte --do brightness:lcd:100 --do brightness:lcd:20
```

Close the zerorgb app first. Tests: `tests/README.md`. License: AGPL-3.0-or-later (`LICENSE`).

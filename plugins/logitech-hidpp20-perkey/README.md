# zerorgb-logitech-hidpp20-perkey

zerorgb plugin (host API 1, AGPL-3.0-or-later) for Logitech keyboards with per-key RGB
(HID++ 2.0 features `0x8071` + `0x8081`) connected through a LIGHTSPEED receiver.

## Provenance

The protocol knowledge comes from OpenRGB (GPL-2.0-or-later, compatible with this plugin's
AGPL-3.0-or-later): `Controllers/LogitechController/LogitechHIDPP20Controller` at commit
`672e0667ef4ade3f3683af014200b13b6049e9aa`. The Luau code is a new implementation; details are in
[NOTICE](NOTICE). Manifest: `protocol_provenance = "gpl:OpenRGB@672e0667..."`.

## Supported hardware

| VID:PID | Device | Status |
|---|---|---|
| `046D:C547` | LIGHTSPEED receiver with a **PRO X TKL** (slot 1) | **run on the real keyboard**: probe, claim, Static red on `keys` and green on `extras`, colours confirmed by eye, shutdown hands the lighting back; ran for two days in the app; the golden tests replay its answers |

Other keyboards on the same receiver (G915 TKL, G915 X, G515 ...) should work if they have
`0x8071` and `0x8081`: the zones come from the keyboard's own bitmap, not from a table. A wired
connection (other PID, no receiver) is not matched yet.

The receiver's HID++ interface (interface 2, usage page `0xFF00`) shows up on Windows as two
collections: usage 1 (short reports, refuses long writes) and usage 2 (long reports). The
`[[match]]` rule takes usage 2 only.

## Zones

| Zone id | Kind | Content |
|---|---|---|
| `keys` | linear with `led_info` | the keys of a tenkeyless board (87 ANSI / 88 ISO), in rows from Esc to Right; key names and rectangles give the app's per-key editor |
| `extras` | linear | every other zone the keyboard reports (PRO X TKL: 150, 152, 153, 154, 155) |

Per-key zone ids follow Solaar's `KEYCODES` (`A` = 1 ... `Z` = 26, `Esc` = 38, `F1` = 55, ...).
A key whose id the keyboard does not report is left out. The firmware reports the keys of both
physical layouts (ANSI backslash 46, ISO `#` 47 and ISO backslash 97), so the `layout` setting
(`ansi`, default, or `iso`) picks the ones in `keys`; the others are not driven. Zones 99..103
(keys no current board has) are ignored.

## What works

* `probe`: finds the keyboard's slot (1..6), looks up the features, reads the name, the
  `0x8071` clusters and effects, the effect-card probe and the `0x8081` zone bitmap.
* `init` (claim): `SetSWControl(3, 6)`, the `0x4522` handshake when present,
  `SetRGBPowerMode(1)`, host mode (`0x8101` fn6 `05` or `0x8100` fn1 `02`).
  `WritePowerConfig` is **not** sent: the keyboard keeps its own sleep timers.
* First frame after the claim: the per-key prep OpenRGB uses (keyboard family when `0x4522`
  exists, the effect-card variant when cards answer, otherwise Static black per cluster;
  the PRO X TKL answers the card query with template `ff ff` and takes the card variant),
  then `SetSWControl(3, 5)` once a frame was acknowledged.
* `render` / `apply_mode` (Off, Static) / per-key editor (`Direct`): only keys whose colour
  changed are sent. Same-colour runs of 3+ zones use fn5 ranges, other same-colour keys fn6
  lists, lone colours fn1 entries; then FrameEnd (fn7), polled again while the keyboard answers
  BUSY. Effects are rendered by the host (`apply_mode` returns false). `max_fps = 20`.
* A frame the keyboard rejects or does not fully acknowledge is not an error: every key is
  resent next time, and the log gets at most one line a minute with the reason and the count.
* **Sleep**: when a frame gets no answer at all (the keyboard sleeps or is switched off), the
  plugin stops streaming and pings the keyboard every 2 s (`tick` keeps doing this while nothing
  renders). When it answers, the plugin claims it again and resends every key, so a static colour
  comes back too. In a two-day run before this existed, a sleeping keyboard cost about 39,000
  failed frames and log lines per hour.
* `shutdown`: `SetSWControl(0, 0)` and back to onboard mode (`0x8101` `03` or `0x8100` fn1 `01`);
  the keyboard shows its own lighting again. Skipped while the keyboard sleeps.

Not implemented: the firmware effects as `hw:` effects, onboard profile editing, battery /
idle settings, the wired PIDs, `read_direct`.

## Timing

Writes are pipelined like OpenRGB: up to 8 unacknowledged writes, 60 ms per ACK, 250 ms for
the FrameEnd tail. A full frame (every key in a different colour) is about 25 writes, so the
manifest raises the render budget to `call_budget_ms = 500`. On the PRO X TKL 30 full rainbow
frames alternating with black took 2 s in total, all acknowledged.

The plugin uses software id `0x0D`. Answers with another id (G HUB, OpenRGB) are ignored, but
two programs writing per-key frames at the same time will fight: close G HUB first.

## Tests

```
PLUGIN_RUN=target/release/examples/plugin_run tools/run_all.sh check
```

| Case | Covers |
|---|---|
| `real_pro_x_tkl` | answers of the real PRO X TKL: discovery, claim, effect-card prep (the same packets as the hardware run), ranges + single-value lists, extras zone, change-only render, Off, software effect, shutdown |
| `iso_layout` | `layout=iso`: keys 47 and 97 instead of 46 |
| `both_collections` | both collections of the receiver interface: only usage 2 is matched |
| `frame_end_rejected` | FrameEnd error 0x02: no SW-control upgrade, next frame resends every key |
| `asleep` | no answer to per-key writes: streaming paused, next frame sends nothing, no release on shutdown |
| `no_effect_cards` | card query answered with an error: Static-black prep per cluster |

## Trying it on real hardware

Quit G HUB (also the tray icon) first. Then:

```
cargo run -p zerorgb-plugin-host --example plugin_run -- plugins/logitech-hidpp20-perkey --real \
  --do static:keys:#ff0000 --do static:extras:#00ff00 --do shutdown
```

The keyboard has to be awake: press a key if the probe says no slot answered.

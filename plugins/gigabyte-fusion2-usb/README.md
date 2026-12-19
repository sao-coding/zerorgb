# zerorgb-gigabyte-fusion2-usb

zerorgb plugin (host API 1, AGPL-3.0-or-later) for Gigabyte RGB Fusion 2 USB mainboard lighting
controllers (ITE IT8297 / IT5702).

## Provenance

The protocol knowledge comes from OpenRGB (GPL-2.0-or-later, compatible with this plugin's
AGPL-3.0-or-later): `Controllers/GigabyteRGBFusion2USBController` at commit
`672e0667ef4ade3f3683af014200b13b6049e9aa`. The Luau code is a new implementation; authors and
details are in [NOTICE](NOTICE). Manifest: `protocol_provenance = "gpl:OpenRGB@672e0667..."`.

## Supported hardware

| VID:PID | Chip | Status |
|---|---|---|
| `048D:8297` | IT8297 (e.g. X570 AORUS ELITE / ELITE WIFI / PRO) | **run on an X570 AORUS ELITE WIFI** (firmware 1.0.6.0): probe, init, Static on D_LED1 (red) and I/O Cover (green), colours confirmed by eye; ran for two days in the app |
| `048D:5702` | IT5702 | same protocol and layout as IT8297, not run on hardware |

Matched on usage page `0xFF89`, usage `0xCC` (the controller collection, as OpenRGB detects it).
Windows also lists a usage `0x10` collection on the same page; it has no `0xCC` feature report and
is not matched.

Not supported on purpose: `048D:8950`, `048D:5711` (IT5711: four headers, on-board ARGB
zones, a second calibration report) and `0414:A100` (GC-USB). They use other layouts. A
controller that reports `device_num = 1` (the second MCU of dual-controller boards) is declined.

The controller is shared with other lighting software (RGB Fusion, GIGABYTE Control Center,
OpenRGB, ...): with two programs driving it, the last write wins. While another program talks to
it, reading the info report can fail with "A device attached to the system is not functioning"
(os error 31); the probe then declines and the runtime tries again later.

## Zones

| Zone id | Name | Kind | Register |
|---|---|---|---|
| `dled1` | D_LED1 | linear, 1..=1024 LEDs | effect index 5, direct header `0x58` |
| `dled2` | D_LED2 | linear, 1..=1024 LEDs | effect index 6, direct header `0x59` |
| `led<n>` | on-board LED | single | effect index `n - 1` |

Which on-board LEDs exist depends on the board, and OpenRGB picks the layout by the DMI board
name, which a plugin cannot read. The `layout` setting chooses it:

* `generic` (default): `led1`..`led5` and `led8`, named "LED n" (OpenRGB's generic
  IT8297/IT5702 layout). LEDs the board does not have simply stay dark.
* `x570_aorus_elite`: `led1` I/O Cover, `led2` LED_CPU, `led4` PCI-E Accent,
  `led5` LED_C1/LED_C2 (OpenRGB layout 9, used by X570 AORUS ELITE / ELITE WIFI / PRO).

## Settings

| Key | Type | Default | Meaning |
|---|---|---|---|
| `layout` | choice | `generic` | see above |
| `dled1_leds`, `dled2_leds` | int 1..=1024 | 60 | LEDs on the header (the board cannot detect them) |
| `dled1_order`, `dled2_order` | choice | `auto` | wire byte order; `auto` uses the board's calibration word, or plain RGB when it is unset |

## What works

* `probe`: info report (`cc 60`, feature GET), name, firmware, calibration, settings.
* `init`: LampArray off when the board supports it (`cc 48 00`), effect-register reset
  (`cc 20`..`cc 27`, fast apply `cc 28 ff`), beat mode off (`cc 31 00`), LED-count classes
  (`cc 34`, only when they differ from the board), both headers to streaming (`cc 32 03`).
* `apply_mode`: Off (static black), Static, and the hardware effects `hw:breathing`,
  `hw:flashing`, `hw:double_flash`, `hw:color_cycle`, `hw:random`. Speed and brightness are
  honoured (zerorgb speed 0..100 maps to Gigabyte speed 9..0). Effects that take a colour use
  the first palette colour (white if none). On a header the whole strip shows the effect.
* `render`: headers stream per-LED colours, 19 LEDs per packet. Single LEDs get a static effect
  plus one apply, only when their colour changed. `max_fps = 30`, `call_budget_ms = 300` (the
  first switch of a header to streaming waits 50 ms; with the default 100 ms budget a two-day run
  logged a "time budget exceeded" every few seconds).
* `shutdown`: a header that was streaming is handed back to its last hardware mode, or Color
  Cycle if it never had one.

Never sent: calibration write (`cc 33`), persistent lighting (`cc 47`), save to flash
(`cc 5e`). The plugin never changes what the board shows after a reboot.

Not implemented: the wave modes (they need the whole device and a layout with wave support),
Gen2 strip auto-detection (`cc 38`..`cc 3b`), random colour for effects.

## Tests

Golden packet tests run the plugin against the info report of a real X570 AORUS ELITE WIFI
(`real_*`) and against synthetic info reports (the other cases):

```
PLUGIN_RUN=target/release/examples/plugin_run tools/run_all.sh check
```

| Case | Covers |
|---|---|
| `real_x570_elite_wifi` | real info report (GRB calibration, classes `0x33`), X570 layout, static, render, shutdown |
| `real_x570_both_collections` | both real collections enumerated: only usage `0xCC` is matched |
| `static_effects` | static / off / hardware effects on headers and single LEDs, period formulas |
| `render` | X570 layout, GRB calibration, 40-LED chunking, 1024-LED clamp, BGR override, unchanged single LED not resent, fallback shutdown |
| `lamp_array_it5702` | IT5702 match, LampArray off, LED counts already right (no `cc 34`), unset calibration |
| `second_mcu` | `device_num = 1` is declined |

## Trying it on real hardware

Close RGB Fusion / GIGABYTE Control Center (and OpenRGB) first. Then:

```
cargo run -p zerorgb-plugin-host --example plugin_run -- plugins/gigabyte-fusion2-usb --real \
  --setting layout=x570_aorus_elite --do static:dled1:#ff0000 --do static:led1:#00ff00
```

The `# candidate` line shows the real PID, and the first `feature_get` line is the info report.
Please add reports from other boards as fixtures.

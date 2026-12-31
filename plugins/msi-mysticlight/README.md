# zerorgb-msi-mysticlight

zerorgb plugin (host API 1, AGPL-3.0-or-later) for the MSI Mystic Light USB lighting controller of
MSI mainboards: the JRGB (12 V RGB) and JRAINBOW (5 V ARGB) headers, which is where CPU coolers and
case fans are usually plugged in.

## Provenance

The protocol knowledge comes from OpenRGB (GPL-2.0-or-later, compatible with this plugin's
AGPL-3.0-or-later): `Controllers/MSIMotherboardController` at commit
`a4244aba79073d6f41990194dec41807824fab24`. The Luau code is a new implementation; see `NOTICE` and
`docs/protocols/msi-mysticlight-usb.md`. Manifest: `protocol_provenance = "gpl:OpenRGB@a4244aba..."`.

## Supported hardware

| PID | Board (OpenRGB table) | Status |
|---|---|---|
| `0x7D46` | PRO H610M-G DDR4 (MS-7D46) | Detected and decoded on real hardware (read-only); no write has been tested |
| `0x7D42`, `0x7D43`, `0x7D59`, `0x7D67`, `0x7D90` | same zone set in OpenRGB's table | Not verified |
| `0x7D75`, `0x7D76`, `0x7D77`, `0x7D78`, `0x7D96`, `0x7E12`, `0x0076`, `0x7E16`, `0x7E24`, `0x7E26`, `0x7E27`, `0x7E30` | zone set with JRGB2 (e.g. MAG B650 TOMAHAWK WIFI, MS-7D75) | Not verified |

Variant detection: the plugin reads feature report `0x52` with a 200 byte buffer; only a 185 byte
answer is accepted. The 162 / 112 byte variants (older boards) and the 761 byte variant (newest
AMD 800 / Intel 800 boards, needs the DMI board name and a magic setup table) are **not
implemented**: the plugin declines them and logs the length. VID `0x0DB0` devices are unrelated and
are not matched.

## What works

* Zones: `jrgb1` (12 V RGB header, one colour), `jrainbow1`, `jrainbow2` (5 V ARGB headers).
* Off and static colour, through the configuration report (RAM only, never flash).
* Hardware effects (`hw:` ids): breathing, flashing, double flashing, lightning, meteor, color ring,
  planetary, double meteor, energy, blink, clock, color pulse, color shift, color wave, marquee,
  rainbow wave, visor, rainbow flashing, color ring double flashing, stack, fire. Speed
  (`low / medium / high`) and brightness (0..10) are honoured; effects that take a colour use the
  first palette colour, or the device's own colours when none is given.
* Software effects on a header are shown as one colour for the whole header (`realtime_whole`),
  with writes only when the colour changes (`max_fps = 20`).
* Per-LED (direct) streaming for JRAINBOW headers: set the setting `jrainbow1_leds` /
  `jrainbow2_leds` to the number of LEDs (2..40). Default is 1 (whole header, hardware modes).
  Mixing a hardware effect on one zone with per-LED streaming on another leaves the per-LED mode
  (it is re-entered on the next frame). While streaming, JRGB headers that have a slot in the
  per-LED layout and JRAINBOW headers set to 1 LED keep their colour inside the per-LED report;
  JRGB1 has no slot in the per-LED layout of 7D46.
* Every write starts from the last configuration read from the device and changes only the target
  zone, so unknown fields (and the user's other zones) are preserved.
* `shutdown` returns a streaming device to its last configuration. Flash is written only when the
  setting `save_on_shutdown` is on (off by default).

## Not implemented / open questions

* 761, 162 and 112 byte variants, JCORSAIR, JPIPE and on-board zones, JRGB2, non-synchronised
  per-LED layout (headers above 40 LEDs), firmware version query.
* The on-board record of the reference board has the JRAINBOW sync bits set; whether a JRAINBOW zone
  written with a normal mode follows its own record or that master must be confirmed on a real
  strip (see the protocol document, 3.4).
* The JRGB1 handling of the enable message in direct mode is a deviation from OpenRGB.

## Testing

`tests/` holds golden IO logs of `plugin_run` (fixtures built from the real 185-byte report read
from a 1462:7D46 board, with writes only recorded). Run `tools/run_all.sh` as described in
`tests/README.md`.

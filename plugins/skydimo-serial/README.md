# zerorgb-skydimo-serial

zerorgb plugin (host API 1, AGPL-3.0-or-later) for Skydimo monitor backlight strips that connect
over a USB-serial (CH340) port. Needs zerorgb 0.3.0 or newer (the `serial` permission).

## Provenance

Protocol and model table are ported from the MIT-licensed Skydimo controller; see `NOTICE`.
The manifest says `protocol_provenance = "permissive:skydimo-controller (MIT)"`.

## Supported hardware

The strip appears as a COM port with the CH340 ids `1A86:7523`. Reference unit: Skydimo
**SK0134** (71 LEDs). Many unrelated devices use the same CH340 chip, so the plugin does not
trust the ids: `probe` clears the input, writes the ASCII command `Moni-A` and reads the reply
(up to 10 reads of 50 ms, at most 63 bytes, ended by CR or LF). Only a reply that starts with
`SK` is accepted; anything else makes the plugin decline, the port is released and zerorgb asks
again only every five minutes. The reply is `SK<4 characters>`, optionally followed by `,` and a
serial id (logged hex-encoded). The first six characters, upper-cased, are the model.

Line settings: 115200 baud, 8N1 (`baud_rate` / `timeout_ms` in the manifest).

## Protocol

One frame sets every LED: `0x41 0x64 0x61 0x00`, the LED count as a big-endian u16, then one RGB
triplet per LED (6 + 3 * LEDs bytes). On shutdown the plugin sends an all-black frame. Strips
have no brightness or hardware effects, so everything is software-rendered. `max_fps` is the
most the serial link carries, at most 30 (a 71-LED strip needs about 19 ms per frame).

## Models and layout

The model decides how many LEDs each hardware zone has. The plugin exposes **one** zone
(`leds`) with all LEDs in wire order, so effects flow around the monitor without a seam.

| Layout | Models (LEDs per zone) |
| --- | --- |
| Perimeter3 (right, top, left) | SK0121 13,25,13 / SK0124 14,26,14 / SK0127 17,31,17 / SK0132 20,37,20 / SK0134 15,41,15 / SK0149 19,69,19 / SKA124 18,34,18 / SKA127 20,41,20 / SKA132 25,45,25 / SKA134 21,51,21 |
| Perimeter4 (right, top, left, bottom) | SK0L21 13,25,13,25 / SK0L24 14,26,14,26 / SK0L27 17,31,17,31 / SK0L32 20,37,20,37 / SK0L34 15,41,15,41 / SKB124 18,34,18,34 / SKB127 20,41,20,41 / SKB132 25,44,25,44 / SKB134 21,50,21,50 |
| Sides2 (left, right) | SK0201 20,20 / SK0202 30,30 / SK0204 25,25 / SK0F01 29,29 / SK0F02 25,25 |
| Strip1 (one strip) | SK0402 72 / SK0403 96 / SK0404 144 / SK0801 2 / SK0802 18 / SK0803 10 / SK0901 14 / SK0E01 16 / SK0H01 2 / SK0H02 4 / SK0K01 120 / SK0K02 15 / SK0M01 24 / SK0N01 256 / SK0N02 1024 / SK0N03 253 / SK0S01 32 |

**Unknown models** (a reply that starts with `SK` but is not in the table) are driven as one
linear strip of **60 LEDs** without positions. Report the model so it can be added.

### LED order and screen positions

Seen from the front of the monitor:

* Perimeter3 / Perimeter4: Z1 is the right side bottom to top, Z2 the top edge right to left,
  Z3 the left side top to bottom, Z4 (Perimeter4 only) the bottom edge left to right.
* Sides2: Z1 is the left side bottom to top, Z2 the right side top to bottom.

For these layouts the zone declares `positions` (one `{x, y}` per LED, 0..1, x right, y down):
LEDs are evenly spaced along their edge (`(i + 0.5) / n`), sides at x = 0 / 1, top at y = 0,
bottom at y = 1, corners skipped. The **Screen Mirror** effect uses them to show on each LED the
screen region next to it. SK0134: LED 0 is bottom right, LED 15 top right, LED 56 top left and
LED 70 bottom left. Strip1 models have no positions (Screen Mirror then shows the whole-screen
average).

## Tests

`crates/zerorgb-plugin-host/tests/skydimo_serial.rs` drives the plugin against a virtual serial
port: identify parsing, declining foreign devices, frame bytes, model layouts and positions.

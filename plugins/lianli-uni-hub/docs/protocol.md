# Lian Li UNI HUB SL / SL V2 (wired)

USB `0CF2:A100` (SL), `0CF2:A103` and `0CF2:A105` (SL V2). HID collection with usage page `0xFF72`,
usage `0xA1`. Four ports `p` = 0..3; every report starts with report id `E0`. Commands are feature
reports, colours are output reports. The vendor software waits 20 ms after each command.

| Purpose | Bytes | SL | SL V2 |
|---|---|---|---|
| Fans per port | `E0 10 RR (p<<4 \| n) 00 00` | `RR=32`, n up to 4 | `RR=60`, n up to 6 |
| ARGB from the motherboard | `E0 10 RR on 00 00` | `RR=30` | `RR=61` |
| Colours | `E0 (30+p)` + R, **B, G** per entry | 4 fans | 6 fans |
| Effect | `E0 (10+p) mode speed direction brightness` | same | same |
| Frame latch | `E0 60 00 vv` | `vv=01` | `vv=04` |

* Colour entries: 16 per fan for static (`01`) and breathing (`02`), 4 palette slots per fan for all
  other effects.
* Speed: `02 01 00 FF FE` from slowest to fastest. Brightness: `00` (full) `01 02 03`, `08` = off.
* The hub cannot tell how many fans a port has.
* `0CF2:7750`, the first UNI HUB, refuses these reports. It takes vendor control transfers on its
  WinUSB interface and is not supported by this plugin.

## Not verified on hardware

No hub was available while writing this plugin. The SL V2 bytes come from a published USB capture;
the SL bytes agree between two independent implementations. Open points: whether the SL (V1) firmware
shows a different colour on each LED of a fan, and the real frame rate of streamed effects.

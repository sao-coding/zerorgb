# MSI Mystic Light USB lighting protocol (mainboard controllers, 185-byte variant)

## 1. Scope and provenance

This document describes the HID protocol of the MSI "Mystic Light" lighting controller found on
MSI mainboards (VID `0x1462`, PID = the board's `MS-7Dxx` number). The knowledge comes from the
OpenRGB project, which is licensed GPL-2.0-or-later (see `NOTICE`):

* `Controllers/MSIMotherboardController/MSIMotherboardCommon.h` (zone / mode enums, report layouts)
* `Controllers/MSIMotherboardController/MSIMotherboard185Controller/MSIMotherboard185Controller.{h,cpp}`
* `Controllers/MSIMotherboardController/MSIMotherboardControllerDetect.cpp` (PID registration and
  variant detection by feature report length)
* `Controllers/MSIMotherboardController/MSIMotherboard761Controller/*` and `...162Controller`,
  `...112Controller` (read only, to decide that these variants are out of scope)

Commit `a4244aba79073d6f41990194dec41807824fab24` of
https://gitlab.com/CalcProgrammer1/OpenRGB (master on 2026-12-15). Nothing is copied
verbatim: the plugin is a new implementation of the byte layouts below.

Verified on real hardware (read-only, `plugin_run --real`): an MSI PRO H610M-G DDR4 (MS-7D46),
`1462:7D46`, HID usage page `0x0001`, usage `0`, product string `MYSTIC LIGHT `: the feature
report `0x52` is 185 bytes long and its content decodes with the layout of section 3. No write
was ever sent to that device while this document was written; everything in sections 4 to 6 is
taken from OpenRGB and is **untested against real hardware**.

## 2. Transport and variants

* HID, one interface per device (usage page `0x0001`, usage `0`). All configuration goes through
  **feature reports**; output reports and input reports are not used for lighting.
* The controller family has four variants with different configuration reports. OpenRGB tells them
  apart by the length returned for a GET of feature report `0x52` with a 200 byte buffer:

| Returned length | Variant | Notes |
|---|---|---|
| 185 (or 186) | "185" | Intel 600/700 and AMD 600/700 era boards, this document. Implemented. |
| 162 (or 163) | "162" | Older boards, 10-byte zone records, different zone order. Not implemented. |
| 112 (or 113) | "112" | Oldest boards. Not implemented. |
| anything else | "761" | Newest boards (AMD 800 / Intel 800 series). OpenRGB first sends a "read enable" GET of report `0x50` (290 bytes) and then a SET of report `0x51` (761 bytes) and picks board data by the DMI board name; it also pushes a 290 byte configuration table. Not implemented. |

The 761 variant needs the board's DMI name (not available to a plugin), a 290 byte magic setup
table and a per-board table, and OpenRGB documents a past bricking risk for this controller
family. The plugin therefore **declines** every device whose report `0x52` is not 185 bytes long
(it logs the observed length) instead of guessing.

PID `0x7D46` is registered by OpenRGB for the detector above and sits in the 185-byte board table
(`{ 0x7D46, 0 onboard, 1 pipe1, 1 pipe2, 0 JRGB, zones {JRGB1, JRAINBOW1, JRAINBOW2}, per-LED }`
labelled "PRO H610M-G DDR4"). On the real board the length is 185, confirming that.

### 2.1 Reading

`GET feature 0x52` with a buffer of 200 bytes returns 185 bytes (`0x52` + 184 bytes of
configuration). The plugin accepts 185 or 186 and uses the first 185.

## 3. Configuration report 0x52 (185 bytes)

Byte 0 is the report id `0x52`. The rest is a list of 10-byte zone records (`ZoneData`), where the
JRAINBOW zones have an 11th byte and the JCORSAIR zone has its own layout.

```
offset  size  zone
1       10    JRGB1
11      10    JPIPE1
21      10    JPIPE2
31      11    JRAINBOW1   (zone + cycle_or_led_num)
42      11    JRAINBOW2
53      11    JCORSAIR    (own layout, see 3.2)
64      10    JCORSAIR_OUTERLL120
74      10    on-board LED 0 (sync master)
84..164 10x9  on-board LED 1..9
174     10    JRGB2
184     1     save flag
```

### 3.1 Zone record

```
+0  effect         0 = off, 1 = static, other values see section 4
+1  R1 G1 B1       colour 1
+4  speed/bright   bits 0-1 speed (0 low, 1 medium, 2 high), bits 2-6 brightness 0..10
                   (10 = 100 %), bit 7 = "sync with JRGB" (on-board zone)
+5  R2 G2 B2       colour 2 (OpenRGB always writes the same colour as colour 1)
+8  colour flags   bit 7 = use the custom colour (0 = the device picks random / rainbow colours)
                   bit 0 sync on-board, bit 1 sync JRAINBOW1, bit 2 sync JRAINBOW2,
                   bit 3 sync JCORSAIR, bit 4 sync JPIPE1, bit 5 sync JPIPE2
+9  padding        0
+10 (JRAINBOW only) cycle_or_led_num: LED count used by per-LED modes (20 on the reference board)
```

### 3.2 JCORSAIR record (11 bytes)

`effect, R, G, B, fan_flags, corsair_quantity, padding[4], is_individual`.

### 3.3 Real example (MS-7D46)

`52 | 01 ff0000 28 00ff00 80 00 | ... | 1a ff0000 a8 00ff00 87 00 | ...`: JRGB1 static red
at brightness 10, JRAINBOW1/2 static red with `cycle_or_led_num = 20`, the on-board record at
offset 74 is in mode 26 (rainbow wave) with the sync bit and flags `0x87`.

### 3.4 Boards without on-board LEDs

OpenRGB treats a board without on-board LEDs (the "no_onboards" case) specially: when the JRGB or
JPIPE zones are written, the on-board record (offset 74) receives the same effect and colour and
`flags |= 0x01`. For modes above lightning (5) it also sets bit 7 of the on-board speed byte and
`flags |= 0x30`; for the others it clears them. The plugin reproduces exactly this for each zone
write, because the on-board record seems to be the master of the JRGB/JPIPE group.

Open question: the real board has `0x06` in the sync flags of the on-board record, meaning its
JRAINBOW1/2 are flagged as synchronised to that master. OpenRGB never clears those bits when it
writes a JRAINBOW zone; whether JRAINBOW follows the master or its own record on a board in that
state has to be checked on a real strip.

## 4. Writing a mode

1. `GET 0x52` (current state).
2. Modify only the zone records that change (fields of 3.1; the other bytes, including the unknown
   ones, are preserved).
3. `SET 0x52` with the byte 184 (save flag) = 0.

OpenRGB (mimicking the Windows software) sends the current state unchanged once and then the new
state; the plugin does the same. Writes with the save flag 0 only change the controller's RAM.

### 4.1 Effect ids

Used by the plugin (the others of OpenRGB's enum are hidden by OpenRGB itself):

| id | name | colour | | id | name | colour |
|---|---|---|---|---|---|---|
| 1 | static | custom | | 22 | color shift | random |
| 2 | breathing | custom | | 23 | color wave | custom or random |
| 3 | flashing | custom or random | | 24 | marquee | custom |
| 4 | double flashing | custom or random | | 26 | rainbow wave | random |
| 5 | lightning | custom | | 27 | visor | custom or random |
| 7 | meteor | custom or random | | 29 | rainbow flashing | random |
| 15 | color ring | random | | 35 | color ring double flashing | random |
| 16 | planetary | random | | 36 | stack | custom or random |
| 17 | double meteor | random | | 38 | fire | random |
| 18 | energy | random | | 19 | blink | custom or random |
| 20 | clock | random | | 21 | color pulse | custom or random |

"custom or random": bit 7 of the colour flags selects the user colour (set) or the device's own
colours (cleared). "random" effects always have the bit cleared, "custom" effects always set.
Effect 0 (off) exists in the enum; the plugin switches a zone off with static black instead.

## 5. Saving to flash

Byte 184 of the SET report is the save flag. OpenRGB sets it only for effects flagged as
"automatic save" (the direct mode) and for an explicit "save" action. The plugin never sets it
during normal operation. If the user enables the `save_on_shutdown` setting, the last hardware
configuration is sent once more with the flag 1 on shutdown. OpenRGB notes that this controller
family had a bricking issue in the past; that is the reason for the opt-in.

## 6. Per-LED ("direct") mode, synchronised layout

Supported by boards flagged `PER_LED` in OpenRGB's table, including 7D46.

1. Enable message: SET `0x52` with a full 185-byte record where, besides defaults (static, black),
   these bytes are set (offsets are the zone offsets of section 3, `speed/flags` = +4 / +8):

| zone | speed/bright | colour flags | other |
|---|---|---|---|
| JRGB1 | 0x08 | 0x80 | |
| JPIPE1, JPIPE2 | 0x2A | 0x80 | |
| JRAINBOW1, JRAINBOW2 | 0x29 | 0x80 | +10 = 40 (LED count) |
| JCORSAIR | | | fan_flags (+4) 0x29, +8 = 0x82, is_individual (+10) = 120 |
| JCORSAIR_OUTERLL120 | 0x28 | 0x80 | |
| on-board 0 | 0xA9 | 0xBF | effect = 0x25 (direct) |
| on-board 1..9 | 0x28 | 0x80 | |
| JRGB2 | 0x2A | 0x80 | |

2. Colour report: SET feature report `0x53`, 725 bytes: `53 25 06 00 00` followed by 240 RGB
   triples. LED slots, in order: on-board LEDs (board dependent), JPIPE1 (n1), JPIPE2 (n2),
   JRGB headers (nj), then 40 LEDs for JRAINBOW1, 40 for JRAINBOW2 and 120 for JCORSAIR. For the
   reference board (0 on-board, 1 pipe1, 1 pipe2, 0 JRGB) JRAINBOW1 starts at LED 2 and JRAINBOW2
   at LED 42.
3. Every frame is one `0x53` report. OpenRGB uses a non-synchronised layout (separate `0x53`
   reports with header byte 1 = 4 / 5 and more than 40 LEDs per header) when a header is configured
   beyond 40 LEDs; the plugin does not implement it.
4. Leaving direct mode: SET a normal `0x52` configuration again. The plugin keeps the last known
   configuration and re-sends it on shutdown or when a hardware mode is requested.

On a board with 0 JRGB headers in its table (7D46) JRGB1 has no slot in the per-LED layout, so
the enable message would blank it; the plugin copies the JRGB1 record of the last known
configuration into the enable message (deviation from OpenRGB, untested).

## 7. Supported PIDs

OpenRGB's detector registers many PIDs (`0x1720`, `0x7B12`, ..., `0x7E??`). The plugin lists only
the 185-byte boards of its table whose zone set is {JRGB1, JRAINBOW1, JRAINBOW2} and no on-board
LEDs: `0x7D42`, `0x7D43`, `0x7D46`, `0x7D59`, `0x7D67`, `0x7D90`. Of these only `0x7D46` was seen
on real hardware, and only read-only.

Boards whose table entry uses the zone set {JRGB1, JRGB2, JRAINBOW1, JRAINBOW2} with no
on-board LEDs (0 pipe1, 0 pipe2, 2 JRGB) are also listed: `0x7D75`, `0x7D76`, `0x7D77`, `0x7D78`, `0x7D96`, `0x7E12`, `0x0076`, `0x7E16`, `0x7E24`, `0x7E26`, `0x7E27`, `0x7E30`. The plugin adds a JRGB2 zone
there (offset 174, written like JRGB1, including the copy to the on-board zone OpenRGB does for
both JRGB headers). None of these boards has been seen on real hardware.

While the per-LED mode is active the plugin writes headers that do not stream into their slots
of the `0x53` report (JRGB1 at `pipe1 + pipe2`, JRGB2 one after it, a 1-LED JRAINBOW header across
all 40 of its slots), taking the colour from the last configuration when the mode is entered.
A static colour set while streaming is also stored in that configuration, so it survives leaving
the mode.

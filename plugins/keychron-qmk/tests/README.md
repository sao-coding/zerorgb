# Golden tests

Run: `PLUGIN_RUN=/path/to/plugin_run tools/run_all.sh check` (or `update` to regenerate).
`plugin_run` is the example binary of `zerorgb-plugin-host`. Each case is a fixture
(`fixtures/NAME.json`), a list of actions (`fixtures/NAME.actions`), and the expected IO log
(`expected/NAME.txt`).

All fixtures use the **real** probe replies captured read-only from a wired Keychron K3 Pro
(`3434:0230`, HID `interface = 1`, `usage_page = 0xFF60`, `usage = 0x61`, firmware
`v1.1.0 2025-10-15-17:52:06`, 84 LEDs, initial VIA RGB Matrix state: effect `24`
`RGB_MATRIX_CUSTOM_MIXED_RGB`, brightness `255`, speed `127`, color `H=0, S=255`).

## How the expected outputs were verified

All HID writes are 33 bytes (Report ID `0x00` + 32-byte QMK Raw HID payload). Reads return
32 payload bytes starting with the echoed command byte.

* `probe_real`: verifies strictly read-only probe (`0x01`, `0xA0`, `0xA1`, `0xA2`, `0xA8 0x01`,
  `0xA8 0x05`, and `0x08 0x03 0x01..0x04`) followed by `shutdown` when idle (no writes emitted
  because the keyboard never entered software streaming mode).
* `hw_effects`:
  * `static:keyboard:#ff0000`: sets effect `1` (`0007030201...`), color `H=0, S=255` (`0007030400ff...`),
    brightness `255` (`00070301ff...`).
  * `off:keyboard`: sets effect `0` (`0007030200...`).
  * `effect:keyboard:hw:breathing`: sets effect `2`, default white `H=0, S=0`, brightness `255`,
    speed `128` (`50%` rounded).
  * `effect:keyboard:hw:cycle_left_right:80`: sets effect `5`, brightness `255`, speed `204` (`80%`),
    no color packet (`colors = 0`).
  * `effect:keyboard:hw:typing_heatmap`: sets effect `16` (`0x10`), brightness `255`, no color or
    speed packet (`speed = false`).
  * `shutdown`: no writes because the keyboard is already in a hardware effect.
* `uniform_render`:
  * `render:keyboard:#ff0000`: enters `"solid"` fast-path via `EFFECT = 1` (`0007030201`),
    `COLOR(0, 255)` (`0007030400ff`), `BRIGHTNESS(255)` (`00070301ff`).
  * `render:keyboard:#800000`: dims via a single `BRIGHTNESS(128)` (`0007030180`) packet.
  * `render:keyboard:#000000`: dims via a single `BRIGHTNESS(0)` (`0007030100`) packet with no
    color reset (`000703040000` is never sent, preventing white flashes).
  * `render:keyboard:#0000ff`: sends `COLOR(171, 255)` (`00070304abff`) BEFORE `BRIGHTNESS(255)`
    (`00070301ff`).
  * `shutdown`: restores the initial state captured during `probe` (`effect = 24` = `0x18`,
    `H=0, S=255`, `brightness = 255`, `speed = 127`).
* `direct_render`:
  * `effect:keyboard:rainbow_wave`: `apply_hardware_mode` returns `false`, then `render` enters
    `"direct"` mode once (`EFFECT = 23` = `0x17`, `BRIGHTNESS = 255` = `0xff`,
    `0xA8 0x08 0x00` = solid per-key type), and uploads 84 non-uniform rainbow LEDs across 10
    chunks (`0xA8 0x0A`): 9 chunks of 9 LEDs (`start = 0, 9, ..., 72`, `count = 9`) and 1 final
    chunk of 3 LEDs (`start = 81`, `count = 3`).
  * `shutdown`: leaves Direct mode by restoring the initial state captured during `probe`
    (`effect = 24` = `0x18`, `H=0, S=255`, `brightness = 255`, `speed = 127`).
* `direct_black_keys`:
  * `effect:keyboard:comet`: enters `"direct"` mode with peak `BRIGHTNESS = 255` (`0xff`) and
    uploads chunks where active comet head/tail LEDs carry cyan hues and non-comet background LEDs
    carry `(0, 0, 0)` (black). Documents the exact wire packets (on stock Keychron `v1.1.0`
    `per_key_rgb_solid`, `(0, 0, 0)` entries still inherit global brightness and render white).
  * `shutdown`: restores the initial state captured during `probe` (`effect = 24` = `0x18`).
* No `0009` (`QMK_VIA_CMD_CUSTOM_SAVE`) or `00a802` (`KEYCHRON_RGB_SAVE`) packet appears anywhere.

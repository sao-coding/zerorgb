# Golden tests

Run: `PLUGIN_RUN=/path/to/plugin_run tools/run_all.sh check` (or `update` to regenerate).
`plugin_run` is the example binary of `zerorgb-plugin-host`
(`cargo build --release -p zerorgb-plugin-host --example plugin_run`; `tools/check-plugins.sh` at
the repository root does both for every plugin). Each case is a fixture (`fixtures/NAME.json`), a
list of actions (`fixtures/NAME.actions`) and the expected IO log (`expected/NAME.txt`).
`NAME.settings` (one `key=value` per line, passed as `--setting`) sets host settings.

All fixtures except `unsupported_len` serve the **real** 185-byte configuration report read
(`get feature 0x52`, read-only) from an MSI PRO H610M-G DDR4 (`1462:7D46`, usage page `0x0001`,
usage `0`). The fixture backend answers every GET with that same report, so a "read, modify, write"
sequence in the logs always starts from the original state (a real device would return the state
written before).

## How the expected outputs were checked

Checked by hand against `docs/protocols/msi-mysticlight-usb.md`:

* `probe_real`: detection from the 185-byte length, three zones, no write.
* `jrgb2_7d75`: the same report under PID 7D75: four zones including JRGB2; a JRGB2 write sets
* `jrgb_direct_7d75` (`jrainbow1_leds=3`): streaming JRAINBOW1 puts JRGB1 (slot 0) and JRGB2
  (slot 1) into the 0x53 report instead of leaving the per-LED mode; shutdown restores a
  configuration that holds the JRGB2 colour set while streaming.
  bytes 174..183 and copies the colour to the on-board zone (offset 74).
* `static_off`: per write one `feature_get 0x52`, one unchanged `feature_set` (the vendor
  sequence), then the new report: effect 1, colour at zone offset +1 and +5, speed/brightness
  `0x28` (brightness 10), colour flags bit 7 set, zone offsets 1 (JRGB1), 31 / 42 (JRAINBOW1/2),
  save byte (offset 184) 0. JRGB1 writes are mirrored into the on-board record (offset 74).
* `hw_effects`: effect ids 2 / 26 / 3 / 38 / 21, speed `0..2` from the 0..100 parameter, brightness
  10, colour flag bit 7 cleared for the random-colour effects.
* `render_whole`: software frames on a single zone: one write per colour change only, no write for
  the repeated frame, no extra "unchanged" report.
* `direct_20` (`jrainbow1_leds=20`, `jrainbow2_leds=3`): the enable message once (on-board record
  effect `0x25`, flags `0xBF`, JRAINBOW LED count `0x28`, JRGB1 copied from the device), then
  `0x53` reports `53 25 06 00 00` + LEDs; JRAINBOW1 colours start at LED 2 (bytes 11..), JRAINBOW2 at
  LED 42; a hardware effect leaves direct mode and the next frame enters it again; shutdown
  restores the configuration.
* `save_on_shutdown`: the last configuration is sent once more with byte 184 = 1.
* `unsupported_len`: a report of another length (101 bytes) makes the plugin decline the device
  (`plugin_run` exits non-zero, the log shows the single GET and nothing else).

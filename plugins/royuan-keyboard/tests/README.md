# Golden tests

Run: `PLUGIN_RUN=/path/to/plugin_run tools/run_all.sh check` (or `update` to regenerate), as for
the other plugins; `tools/check-plugins.sh` runs it for every plugin. The fixtures are
**synthetic** (a `3151:4010` HID endpoint on interface 2): no capture from real hardware exists
yet, and the legacy profile has no readback to record.

* `modes` - static, an identical static (must NOT be written again), off, and a selection of
  hardware effects with option variants and speed / brightness scaling. A software `render`
  produces no write.
* `random` - `random_colors=true`: the dazzle byte is `0x08` only for modes that support random
  colours (not breathing / spectrum cycle).

* `pk02` - `layout=pk02`: the per-key zone (100 LEDs); static still a hardware write, a frame
  after it is not a write. The picture / realtime byte layouts are in the Rust test.

Hand check of one line: `static #ff8000` = `00 07 01 00 04 07 ff 80 00 6d`: bytes 1..8 sum to
7+1+0+4+7+255+128+0 = 402, next power of two 512, checksum (512-402-1) & 0xFF = 0x6d.

The exhaustive byte-layout test of every mode, the checksum vectors and the safety rules (no
repeat writes, 500 ms spacing, only command 0x07, no reads / output reports) are in
`crates/zerorgb-plugin-host/tests/royuan_keyboard.rs`; its expected values are written down
independently of the Luau code, from the OpenRGB sources.

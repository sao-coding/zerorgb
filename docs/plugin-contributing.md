# Contributing Device Plugins

([繁體中文](plugin-contributing.zh-TW.md))

zerorgb does not take hardware support requests. Every device is driven by a plugin: a
`plugin.toml` manifest plus a [Luau](https://luau.org) script. If your device is not supported,
you can write the plugin yourself. This page covers how to start one, what a pull request needs,
and how it gets to the store. The technical reference is [docs/plugin-api.md](plugin-api.md).
Lighting effects (not devices) are covered in [docs/effect-plugins.md](effect-plugins.md).

---

## Two Ways to Ship a Plugin

| | Bundled (in this repo) | Your own |
|---|---|---|
| Where | `plugins/<dir>/` in a pull request | anywhere: your repo, a zip |
| Store | published to the in-app store after merge | users copy it to `%APPDATA%\zerorgb\plugins\<id>` |
| License | compatible with AGPL-3.0-or-later | your choice |
| Review | yes (checklist below) | none |

Both use the same plugin API. You can start with your own copy and send a pull request later.

---

## Start a Plugin

1. Copy one of the examples in `examples/plugins/`:
   - `zerorgb-demo-strip`: HID, device settings, two screens.
   - `zerorgb-demo-usb`: USB bulk, a TX/RX companion pair, hardware effects.
   The plugins in `plugins/` are real, tested drivers for HID, USB, serial and I2C devices, and
   are good references too.
2. Set `id` (reverse-DNS style, e.g. `community.vendor-model`), `name`, `version = "0.1.0"`,
   `license`, `protocol_provenance`, `permissions` and the `[[match]]` rules in `plugin.toml`
   ([manifest reference](plugin-api.md#plugintoml)).
3. Implement `probe`, `init`, then what the device can do: `render` for lighting, `display` for
   screens, `set_fan` / `read_fans` for fans, `tick` for periodic housekeeping
   ([module table](plugin-api.md#the-module-table)).
4. Run it without the GUI against a fixture, then against the real device, with `plugin_run`
   ([testing](plugin-api.md#testing-a-plugin)):
   ```
   cargo run -p zerorgb-plugin-host --example plugin_run -- path/to/plugin --fixture fixture.json
   cargo run -p zerorgb-plugin-host --example plugin_run -- path/to/plugin --real --do "render:<zone>:#ff0000"
   ```
5. To try it in the app, put the folder in `%APPDATA%\zerorgb\plugins\` (or set
   `ZERORGB_PLUGIN_DIRS`) and restart zerorgb.

---

## Device Quirks Belong in the Plugin

The core stays device-neutral. Firmware timing, keep-alive commands, packet sizes, buffer
thresholds and similar details go in your plugin. Use what the API offers: device settings,
`tick`, `keepalive_ms` and the display capabilities. If the plugin API really cannot express what
your device needs, open an issue that describes the missing generic capability rather than
patching vendor-specific behaviour into the core. Changes to the core are accepted only when a
plugin cannot do the job, or when the fix is genuinely generic.

---

## How to Submit a Pull Request

1. Fork the repository and create a branch from `main`.
2. Add your plugin under `plugins/<dir>/`:
   - `plugin.toml`, `main.luau`, `README.md`, `LICENSE`, and `NOTICE` when you used other sources.
   - `locales/` for user-facing names, if the plugin has settings or zones with names.
   - `tests/` with golden packet tests and `tools/run_all.sh` (see below).
3. Run the checks CI runs:
   ```
   bash tools/check-plugins.sh
   cargo run -p plugin-index -- build --plugins plugins --out target/test-index
   ```
4. Open a pull request. The `plugins-index` workflow runs on every pull request that touches
   `plugins/**`.

### Golden packet tests

Each bundled plugin has `tests/fixtures/` (a virtual device `dev.json` and one `NAME.actions` file
per case, optional `NAME.settings`), `tests/expected/NAME.txt` (the IO log `plugin_run` prints)
and `tools/run_all.sh` with `gen` and `check` modes. Copy the setup from an existing plugin, for
example `plugins/asus-tuf-lc3-lcd/`. Check the generated logs against the protocol by hand
before you commit them: they are the proof that the plugin sends what the device expects.

### Updating an existing plugin

Bump `version` in `plugin.toml` whenever any file of the plugin changes; versions never go
backwards (CI enforces this). Regenerate the golden tests and review the diff.

---

## Review Checklist

- [ ] **Tested on real hardware:** say which device and firmware version in the pull request.
- [ ] **Golden tests pass:** `bash tools/check-plugins.sh` is green; expected logs were checked
      against the protocol, not just generated.
- [ ] **Safe writes only:** no firmware update, bootloader or flash-erase commands; nothing that
      can brick the device. Unknown opcodes are not sent.
- [ ] **Minimal permissions:** only the transports the plugin uses (`hid`, `usb`, `serial`, `i2c`).
- [ ] **No core changes for device quirks:** see above.
- [ ] **Version bumped** for any change to an existing plugin.
- [ ] **README:** supported devices (VID:PID), what works, what is untested, settings.
- [ ] **License and provenance:** see below.

---

## License and Provenance

- Bundled plugins must be compatible with zerorgb's AGPL-3.0-or-later (MIT, Apache-2.0,
  GPL-2.0-or-later, GPL-3.0, AGPL-3.0, ...).
- Set `protocol_provenance` in `plugin.toml` and explain in your README where the protocol
  knowledge came from: your own USB captures, a public specification, or an open-source project
  (name it, and list it in `NOTICE`).
- Do not copy code or captures from sources whose license is incompatible with yours.

Details: [plugin-api.md → Licensing and provenance](plugin-api.md#licensing-and-provenance).

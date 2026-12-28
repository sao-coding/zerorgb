<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>Lightweight Windows RGB lighting control, with fan and LCD support on some devices. Hardware support is written as sandboxed Luau plugins.</strong></p>
  <p><strong>English</strong> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
    <img src="https://img.shields.io/badge/Linux-x64-FCC624?style=flat-square&logo=linux&logoColor=black" alt="Linux x64" />
  </p>
</div>

zerorgb is lighting-first. Which devices it controls depends on the plugins; the ones available today are listed below. When you close the window the WebView is destroyed and only a tray process of about 25 MB remains (more while LCD screens are running), which keeps lighting, fan curves and LCD gauges running and restores them after sleep.

<p align="center"><img src="docs/images/demo.gif" alt="Switching effects, per-device settings and the LCD designer" width="100%" /></p>

## Install

Download from [Releases](https://github.com/sao-coding/zerorgb/releases):

| File | What it is |
|---|---|
| `zerorgb-*-setup.exe` | Installer |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (background service, tray and CLI) |
| `zerorgb-*-windows-x64-cli.zip` | `zerorgb.exe` only |

No admin rights or drivers are needed, except for RAM RGB, the CPU temperature and motherboard fan speeds, which need PawnIO and admin. See [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md). For custom LCD screens, HTML widgets and sharing designs, see [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md)) and [docs/widgets-contributing.md](docs/widgets-contributing.md).

### Linux

[Releases](https://github.com/sao-coding/zerorgb/releases) also has a deb, an rpm and an AppImage for x64. [docs/linux.md](docs/linux.md) covers device permissions and what is set up differently.

## Features

### LCD screen designer

Lay out gauges, text, images and HTML widgets on fan, cooler and case screens.

<img src="docs/images/ui-displays.png" alt="LCD screen designer" width="100%" />

### Per-key keyboard lighting

Paint individual keys on supported keyboards.

<img src="docs/images/ui-perkey.png" alt="Per-key keyboard lighting" width="100%" />

### Plugin store

Install hardware and effect plugins from inside the app; it recommends the ones for detected devices.

<img src="docs/images/ui-store.png" alt="Plugin store" width="100%" />

### Home Assistant and MQTT

A built-in MQTT broker for ESP32, Tasmota and WLED, discovery of MQTT lights, and a Home Assistant integration in [`integrations/home-assistant`](integrations/home-assistant). See [docs/mqtt.md](docs/mqtt.md).

<img src="docs/images/ui-mqtt.png" alt="Home Assistant and MQTT" width="100%" />

### HTTP API

HTTP and WebSocket API for scripts and other apps, with a token, local only unless LAN access is on. An OpenRGB SDK compatible server is also available. See [docs/api.md](docs/api.md) and [docs/openrgb.md](docs/openrgb.md).

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### Automation

Switch profiles when an app is in the foreground, and turn lighting off when the display sleeps.

<img src="docs/images/ui-automation.png" alt="Automation" width="100%" />

### CLI

`zerorgb.exe` controls the running app: lighting, fans, screens, sensors. See [CLI](#cli).

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## Effects

55 built-in effects, including audio-reactive effects and screen sync (ScreenMirror). The audio and screen capture only run while an effect that uses them is active. Effects are Luau scripts too, so you can add your own: see [docs/effect-plugins.md](docs/effect-plugins.md) and [docs/signals.md](docs/signals.md).

## Supported hardware

| Plugin | Hardware | Features |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li wireless TX/RX, TL V2 / SL V3 LCD fans | Lighting, fan curves, RPM, 400×400 LCD |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB (wired), SL120 / SL V2 fans | Lighting, hardware effects |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | 480×1920 LCD, 60-LED ring |
| [`asus-aura`](plugins/asus-aura) | ASUS Aura USB motherboards | Multi-zone lighting |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Gigabyte RGB Fusion 2 USB motherboards (IT8297 / IT5702) | Multi-zone lighting, D_LED headers per LED, hardware effects |
| [`msi-mysticlight`](plugins/msi-mysticlight) | MSI Mystic Light USB motherboards (JRGB / JRAINBOW headers) | Multi-zone lighting, hardware effects |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | ASUS graphics cards (ENE over GPU I2C) | Lighting |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | 320×320 LCD |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | Logitech per-key keyboards on a LIGHTSPEED receiver (PRO X TKL, G915 TKL ...) | Per-key lighting |
| [`keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK keyboards | Per-key lighting, hardware effects |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Royuan keyboards (POJUN PK02, Epomaker TH80 Pro), wired and 2.4G | Hardware effects, per-key lighting |
| [`skydimo-serial`](plugins/skydimo-serial) | Skydimo USB-serial monitor backlight strips | Lighting |
| built-in `zerorgb-ram` | DDR4/DDR5 RAM (ENE / Kingston / Corsair) | Lighting, needs PawnIO |

The app ships with no plugins: install them from the plugin store (Plugins → Store), which recommends the ones for detected devices. They go to `%APPDATA%\zerorgb\plugins`; a `plugins` folder next to the exe is also loaded, for manual installs. Devices are not added on request: to write a plugin, see [docs/plugin-contributing.md](docs/plugin-contributing.md) and [docs/plugin-api.md](docs/plugin-api.md).

## CLI

`zerorgb` talks to the running desktop app or headless daemon over `\\.\pipe\zerorgb` (Windows) or `$XDG_RUNTIME_DIR/zerorgb.sock` / `/run/zerorgb/zerorgb.sock` (Linux):

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

When built with the default `daemon` feature (for example in the Linux `zerorgb-headless` package or from source), `zerorgb daemon [--config-dir <dir>]` runs the hardware runtime, pipe server, HTTP API, MQTT, and OpenRGB server without a GUI. The desktop packages ship it with the `desktop` feature, which adds the tray icon and screen and audio capture; the app starts it when needed, and `zerorgb daemon-stop` stops it.

If you get a permission error connecting on Windows while the app or daemon runs elevated, run the CLI from an elevated terminal; on Linux with `zerorgb-headless`, add your user to the `zerorgb` group.

## Development

### 1. Prerequisites

- Windows 10/11 x64 (for Linux, see [docs/linux.md](docs/linux.md))
- [Rust](https://rustup.rs/) via rustup. `rust-toolchain.toml` selects stable with the MSVC target.
- Visual Studio Build Tools with the "Desktop development with C++" workload. Rust needs it to link on Windows.
- Node.js 20+
- Git Bash, only to run `tools/check-plugins.sh`

### 2. Run the app

All commands run from the repo root in PowerShell.

```powershell
cd apps/zerorgb
npm install
cd ../..

# Load the plugins from this repo. Without this, a dev build finds no plugins,
# because it only looks next to the exe (target\debug) and in %APPDATA%.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` starts Vite on `localhost:5173`, then builds and opens the app. The first build takes several minutes. Frontend edits hot-reload; Rust edits rebuild the app.

Only one instance can run at a time. Quit an installed zerorgb from the tray first.

### No hardware?

Add virtual devices (an LED strip, a fan and two LCDs):

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### Other environment variables

| Variable | Effect |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | Extra plugin folders, separated by `;` (`:` on Linux) |
| `ZERORGB_DEMO=1` | Enable virtual demo devices |
| `ZERORGB_SMBUS_RAM=0` | Skip RAM SMBus scanning |
| `ZERORGB_GPU_I2C=0` | Skip GPU I2C scanning |

### 3. CLI and headless daemon from source

With the app (or `cargo run -p zerorgb-cli -- daemon`) running:

```powershell
cargo run -p zerorgb-cli -- devices
```

`npx tauri build` builds the desktop variant (`--features desktop`) by itself and puts it into the installer. Pass `--no-default-features` to build the thin client without the `daemon` subcommand.

### 4. Checks (same as CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

If you change a plugin, bump `version` in its `plugin.toml`, or CI fails.

### 5. Release build

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

Copy `plugins/` next to the exe, or set `ZERORGB_PLUGIN_DIRS`.

### Repo layout

| Path | Contents |
|---|---|
| `apps/zerorgb` | Tauri 2 app: React UI in `src/`, Rust in `src-tauri/` |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | Device model and driver contracts |
| `crates/zerorgb-runtime` | Device registry, sensors, sleep/resume |
| `crates/zerorgb-plugin-host` | Luau plugin sandbox and test harness |
| `crates/zerorgb-transport` | HID, USB, GPU I2C, SMBus |
| `crates/zerorgb-engine` | Effects and fan curves |
| `crates/zerorgb-display` | LCD rendering |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | Control API and integrations |
| `plugins/` | Bundled hardware plugins |
| `widgets/` | Built-in & Store HTML widgets |
| `designs/` | Built-in & Store screen designs |
| `examples/plugins/` | Virtual demo devices |

More: [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [OpenRGB server](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [Sensors and displays](docs/sensors-and-displays.md) · [Effect plugins](docs/effect-plugins.md) · [Signals](docs/signals.md) · [Plugin store](docs/plugin-store.md)

## Acknowledgements

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): device protocols in several plugins are ported from it

Thanks to the [LinuxDo](https://linux.do/) community for its support.

## License

The whole repo, including every plugin in `plugins/`, is [AGPL-3.0-or-later](LICENSE).

Some plugins port protocol knowledge from other projects, such as MIT-licensed lian-li-linux. The original copyright notices for that code are kept in the plugin's `NOTICE` file.

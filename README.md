<div align="center">
  <img src="apps/zerorgb/logo.svg" alt="zerorgb logo" width="84" height="84" />
  <h1>zerorgb</h1>
  <p>
    <strong>~5 MB idle tray footprint · Sandboxed Luau hardware plugins · Zero-bloat Windows RGB, fan &amp; LCD control</strong>
  </p>
  <p>
    <a href="#screenshots">Screenshots</a> •
    <a href="#why-zerorgb">Why zerorgb</a> •
    <a href="#supported-hardware">Hardware</a> •
    <a href="#installation">Install</a> •
    <a href="#documentation">Docs</a>
  </p>
  <p>
    <strong>English</strong> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.zh-TW.md">繁體中文</a>
  </p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

---

**zerorgb** is a lightweight, open-source Rust alternative to heavy vendor RGB suites (Armoury Crate, L-Connect 3). Close the window and the WebView is destroyed—leaving only a **~5 MB** background tray process that keeps your lighting, fan curves, and live LCD gauges running, with automatic recovery after Windows sleep.

> [!NOTE]
> **v0.1 (Active Development)** — All bundled plugins below are verified on real hardware, alongside built-in RAM SMBus lighting and virtual demo devices (`ZERORGB_DEMO=1`) for testing without hardware.

---

## Screenshots

<table>
  <tr>
    <td align="center" width="33%">
      <img src="docs/images/ui-lighting.png" alt="Lighting control" />
      <br /><sub><b>Lighting</b> — Per-device &amp; synced effects</sub>
    </td>
    <td align="center" width="33%">
      <img src="docs/images/ui-displays.png" alt="Live LCD gauge preview" />
      <br /><sub><b>Live LCD Displays</b> — 360° vector gauges &amp; panels</sub>
    </td>
    <td align="center" width="33%">
      <img src="docs/images/ui-fans.png" alt="Fan control" />
      <br /><sub><b>Fan Control</b> — Curves, fail-safes &amp; live RPM</sub>
    </td>
  </tr>
</table>

---

## Why zerorgb

`zerorgb` doesn't try to reinvent everything—it even includes a built-in [OpenRGB SDK server](docs/openrgb.md). Here is how it differs from **OpenRGB** for Windows builds:

| | **zerorgb** | **OpenRGB** |
|---|---|---|
| **Scope** | **RGB + Fan Curves + Live LCD Displays** (360° gauges, panels, images) | **RGB lighting** only |
| **Adding Hardware** | **Sandboxed Luau plugins** (`plugin.toml` + script, no recompile) | C++ controllers compiled into the binary |
| **Idle Memory** | **~5 MB** tray process (WebView unloads when closed) | Qt desktop process |
| **Fan Safety** | Host-enforced min duty clamp &amp; stale-sensor fail-safe | — |
| **Sleep / Resume** | `WM_POWERBROADCAST` clean release &amp; auto-restore | Manual re-apply / varies by device |
| **Ecosystem** | Built-in **OpenRGB SDK server**, CLI, HTTP + WS API, MQTT, Home Assistant | OpenRGB SDK |

---

## Supported Hardware

| Plugin / Module | Hardware | Capabilities |
|---|---|---|
| [`plugins/lianli-wireless`](plugins/lianli-wireless) | Lian Li Wireless TX/RX dongles, TL V2 / SL V3 LCD fans | RGB lighting, fan curves, RPM readout, 400×400 LCD |
| [`plugins/lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" (`1cbe:a088` / `0416:8050`) | 480×1920 wide LCD + 60-LED light ring |
| [`plugins/asus-aura`](plugins/asus-aura) | ASUS Aura USB motherboards | Multi-zone RGB lighting |
| [`plugins/asus-ene-gpu`](plugins/asus-ene-gpu) | ASUS graphics cards (ENE over NVIDIA GPU I2C) | GPU RGB lighting |
| [`plugins/royuan-keyboard`](plugins/royuan-keyboard) | Royuan keyboards: POJUN / Epomaker TH80 Pro (`3151:4010` wired, `3151:4011` dongle) — unverified on hardware | Built-in effects + whole-keyboard colour (no per-key, no software effects) |
| [`plugins/asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD (`0b05:1c7b`) | 320×320 HID LCD display |
| [`plugins/keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK keyboards (`3434:*`, VIA Keychron RGB) | Per-key RGB lighting &amp; hardware effects |
| Built-in `zerorgb-ram` | DDR4 / DDR5 RAM over SMBus (ENE / Kingston / Corsair) | RGB lighting (opt-in via [PawnIO](docs/pawnio-and-ram.md)) |
| [`examples/plugins`](examples/plugins) | Virtual demo strip, fan &amp; dual LCDs | Full-stack testing without hardware (`ZERORGB_DEMO=1`) |

> [!TIP]
> User plugins placed in `%APPDATA%\zerorgb\plugins` automatically override bundled plugins with the same ID—no recompilation needed. See [`docs/plugin-api.md`](docs/plugin-api.md).

---

## Installation

Download the latest Windows x64 release from **[GitHub Releases](https://github.com/sao-coding/zerorgb/releases)**:

| Package | Contents | Best For |
|---|---|---|
| `zerorgb-*-setup.exe` | Windows NSIS installer | Standard desktop installation |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (CLI) + `plugins/` | Portable / zero-install setup |
| `zerorgb-*-windows-x64-cli.zip` | Standalone `zerorgb.exe` CLI | Headless / scripted control |

> [!IMPORTANT]
> **Only motherboard RAM RGB requires PawnIO &amp; Administrator privileges.**
> USB, HID, and GPU devices run completely in user mode with **no PawnIO** and **no admin rights**.
> If you want RAM RGB control, see [`docs/pawnio-and-ram.md`](docs/pawnio-and-ram.md) for PawnIO setup, UAC-free Task Scheduler autostart, and `ZERORGB_SMBUS_RAM=0`.

---

## CLI Quick Reference

`zerorgb.exe` talks to the running tray app over `\\.\pipe\zerorgb`:

```powershell
zerorgb devices
zerorgb sensors
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> image path\to\image.png --fit contain --brightness 80
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU --accent ff66ff
zerorgb display <TARGET> panel --layout dashboard --sensors gpu0:temp,gpu0:load,system:cpu.load,system:ram.load
zerorgb display <TARGET> off
```

---

## Documentation

| Topic | Guide |
|---|---|
| **Plugins &amp; Protocols** | [Plugin API Reference](docs/plugin-api.md) · [Protocol Notes](docs/protocols) · [GPU ENE Probe](docs/hardware/gpu-ene-probe.md) |
| **Displays &amp; Sensors** | [System Sensors &amp; Live LCD Displays](docs/sensors-and-displays.md) · [i18n Localization](docs/i18n.md) |
| **Integrations** | [HTTP + WebSocket API](docs/api.md) · [MQTT Devices](docs/mqtt.md) · [OpenRGB Server](docs/openrgb.md) · [Home Assistant](integrations/home-assistant/README.md) |
| **RAM &amp; Privileges** | [PawnIO &amp; RAM RGB Privileges](docs/pawnio-and-ram.md) |
| **Contributing** | [Contributing &amp; Release Flow](CONTRIBUTING.md) · [Security Policy](SECURITY.md) |

---

## Development &amp; Architecture

Requirements: **Rust (stable 1.85+)**, **Node.js 20+**, **WebView2 runtime** (preinstalled on Windows 10/11).

```powershell
# Run full stack with virtual demo devices (no hardware required)
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\examples\plugins"
cd apps/zerorgb; npm install; npx tauri dev

# Verify tests & plugin golden packet tests
cargo test --workspace --lib --bins
bash tools/check-plugins.sh
```

<details>
<summary><b>Repository Layout (13 Rust crates + Tauri UI + HACS integration)</b></summary>

| Path | Purpose |
|---|---|
| `crates/zerorgb-core` | Device/capability model, transport &amp; driver contracts (no IO) |
| `crates/zerorgb-api` | Control plane: commands, queries, events, wire format |
| `crates/zerorgb-display` | Screen rendering &amp; encoding (`tiny-skia` + `ab_glyph` 360° gauges &amp; panels, SIMD `jpeg-encoder`) |
| `crates/zerorgb-engine` | Lighting effects and fan-curve evaluation with fail-safes |
| `crates/zerorgb-transport` | HID (`hidapi`), USB bulk (`nusb`), GPU I2C (`NvAPI`), SMBus (`PawnIO`), and virtual backends |
| `crates/zerorgb-ram` | Built-in RAM RGB drivers over SMBus (ENE / Kingston / Corsair) |
| `crates/zerorgb-plugin-host` | Sandboxed Luau plugin loader &amp; `plugin_run` test harness |
| `crates/zerorgb-runtime` | Device registry, `SensorHub` (Win32 / NVML / HWiNFO SM2), display playback, sleep/resume lifecycle |
| `crates/zerorgb-pipe` | Named-pipe server (`\\.\pipe\zerorgb`) |
| `crates/zerorgb-http` | Native HTTP + WebSocket API server (`zerorgb-http`) |
| `crates/zerorgb-mqtt` | External MQTT broker device adapter (`mqtt_light`) |
| `crates/zerorgb-openrgb` | OpenRGB-compatible SDK server |
| `crates/zerorgb-nvapi-i2c` | NvAPI GPU I2C wrapper |
| `apps/zerorgb` | Tauri v2 desktop app (`zerorgb-app.exe` — tray, `WM_POWERBROADCAST`, React + shadcn UI) |
| `apps/zerorgb-cli` | `zerorgb.exe` CLI client |
| `integrations/home-assistant` | Home Assistant HACS custom integration |
| `plugins/` &amp; `examples/plugins/` | Official bundled hardware plugins &amp; virtual demo plugins |

</details>

---

## License

`zerorgb` is licensed under the [GNU Affero General Public License v3.0 or later](LICENSE) (`AGPL-3.0-or-later`).

Because the project is GPL-compatible, code and protocol knowledge from GPL-2.0-or-later projects (such as OpenRGB) may be ported with original copyright notices and provenance recorded in the component's `NOTICE` / `protocol_provenance`. GPL-2.0-only code is **not** compatible with AGPL-3.0 and must not be copied. Bundled plugins are also licensed `AGPL-3.0-or-later`; where they incorporate permissively licensed work (e.g. MIT), the original notices are kept in the plugin's `NOTICE`.

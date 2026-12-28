<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>Leichtgewichtige Windows-RGB-Beleuchtungssteuerung, mit Lüfter- und LCD-Unterstützung auf ausgewählten Geräten. Hardware-Unterstützung wird in Form von Sandbox-Luau-Plugins geschrieben.</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <strong>Deutsch</strong> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

zerorgb stellt die Beleuchtung in den Mittelpunkt. Welche Geräte gesteuert werden können, hängt von den installierten Plugins ab; die derzeit verfügbaren sind unten aufgeführt. Beim Schließen des Fensters wird die WebView beendet und es bleibt nur ein etwa 25 MB großer Tray-Prozess übrig (etwas mehr, solange LCD-Displays laufen), der Beleuchtung, Lüfterkurven und LCD-Anzeigen weiterbetreibt und nach dem Ruhezustand wiederherstellt.

<p align="center"><img src="docs/images/demo.gif" alt="Effekte wechseln, gerätespezifische Einstellungen und LCD-Designer" width="100%" /></p>

## Installation

Lade das Paket unter [Releases](https://github.com/sao-coding/zerorgb/releases) herunter:

| Datei | Beschreibung |
|---|---|
| `zerorgb-*-setup.exe` | Installationsprogramm |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (Hintergrunddienst, Tray und CLI) |
| `zerorgb-*-windows-x64-cli.zip` | Nur `zerorgb.exe` |

Es sind weder Administratorrechte noch Treiber erforderlich – außer für RAM-RGB, CPU-Temperatur und Mainboard-Lüfterdrehzahlen, die PawnIO und Adminrechte benötigen. Siehe [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md). Für eigene LCD-Bildschirme, HTML-Widgets und das Teilen von Designs siehe [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md)) und [docs/widgets-contributing.md](docs/widgets-contributing.md).

## Funktionen

### LCD-Bildschirmdesigner

Ordne Anzeigen, Text, Bilder und HTML-Widgets auf Lüfter-, Kühler- und Gehäusebildschirmen an.

<img src="docs/images/ui-displays.png" alt="LCD-Bildschirmdesigner" width="100%" />

### Einzeltasten-Beleuchtung für Tastaturen

Lege die Farbe jeder einzelnen Taste auf unterstützten Tastaturen fest.

<img src="docs/images/ui-perkey.png" alt="Einzeltasten-Beleuchtung" width="100%" />

### Plugin-Store

Installiere Hardware- und Effekt-Plugins direkt aus der App; für erkannte Geräte werden passende Plugins empfohlen.

<img src="docs/images/ui-store.png" alt="Plugin-Store" width="100%" />

### Home Assistant und MQTT

Ein integrierter MQTT-Broker für ESP32, Tasmota und WLED, automatische Erkennung von MQTT-Leuchten und eine Home-Assistant-Integration unter [`integrations/home-assistant`](integrations/home-assistant). Siehe [docs/mqtt.md](docs/mqtt.md).

<img src="docs/images/ui-mqtt.png" alt="Home Assistant und MQTT" width="100%" />

### HTTP API

HTTP- und WebSocket-API für Skripte und andere Apps, mit Token geschützt und standardmäßig nur lokal erreichbar, sofern kein LAN-Zugriff aktiviert ist. Ein OpenRGB-SDK-kompatibler Server ist ebenfalls enthalten. Siehe [docs/api.md](docs/api.md) und [docs/openrgb.md](docs/openrgb.md).

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### Automatisierung

Wechsle Profile automatisch, wenn eine bestimmte App im Vordergrund ist, und schalte die Beleuchtung aus, sobald sich der Bildschirm abschaltet.

<img src="docs/images/ui-automation.png" alt="Automatisierung" width="100%" />

### CLI

`zerorgb.exe` steuert die laufende App: Beleuchtung, Lüfter, Displays und Sensoren. Siehe [CLI](#cli).

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## Effekte

55 integrierte Effekte, einschließlich audioreaktiver Effekte und Bildschirmsynchronisation (ScreenMirror). Audio- und Bildschirmaufnahme laufen nur, solange ein entsprechender Effekt aktiv ist. Auch Effekte sind Luau-Skripte, sodass du eigene hinzufügen kannst: siehe [docs/effect-plugins.md](docs/effect-plugins.md) und [docs/signals.md](docs/signals.md).

## Unterstützte Hardware

| Plugin | Hardware | Funktionen |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li Wireless TX/RX, TL V2 / SL V3 LCD-Lüfter | Beleuchtung, Lüfterkurven, RPM, 400×400 LCD |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB (kabelgebunden), SL120 / SL V2-Lüfter | Beleuchtung, Hardware-Effekte |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | 480×1920 LCD, 60-LED-Ring |
| [`asus-aura`](plugins/asus-aura) | ASUS Aura USB-Mainboards | Mehrzonen-Beleuchtung |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Gigabyte RGB Fusion 2 USB-Mainboards (IT8297 / IT5702) | Mehrzonen-Beleuchtung, D_LED-Header je LED, Hardware-Effekte |
| [`msi-mysticlight`](plugins/msi-mysticlight) | MSI Mystic Light USB-Mainboards (JRGB / JRAINBOW-Header) | Mehrzonen-Beleuchtung, Hardware-Effekte |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | ASUS-Grafikkarten (ENE über GPU-I2C) | Beleuchtung |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | 320×320 LCD |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | Logitech Einzeltasten-Tastaturen über LIGHTSPEED-Empfänger (PRO X TKL, G915 TKL ...) | Einzeltasten-Beleuchtung |
| [`keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK-Tastaturen | Einzeltasten-Beleuchtung, Hardware-Effekte |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Royuan-Tastaturen (POJUN PK02, Epomaker TH80 Pro), kabelgebunden und 2.4G | Hardware-Effekte, Einzeltasten-Beleuchtung |
| [`skydimo-serial`](plugins/skydimo-serial) | Skydimo USB-Seriell-Monitor-Hintergrundbeleuchtung | Beleuchtung |
| integriert `zerorgb-ram` | DDR4/DDR5-RAM (ENE / Kingston / Corsair) | Beleuchtung, benötigt PawnIO |

Die App wird ohne Plugins ausgeliefert: Installiere sie über den Plugin-Store (Plugins → Store), der passende Plugins für erkannte Geräte vorschlägt. Sie landen in `%APPDATA%\zerorgb\plugins`; für manuelle Installationen wird auch ein `plugins`-Ordner neben der EXE geladen. Zum Schreiben eigener Plugins siehe [docs/plugin-api.md](docs/plugin-api.md).

## CLI

`zerorgb.exe` spricht über `\\.\pipe\zerorgb` mit der laufenden App:

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## Entwicklung

### 1. Voraussetzungen

- Windows 10/11 x64
- [Rust](https://rustup.rs/) über rustup. `rust-toolchain.toml` wählt stable mit dem MSVC-Target.
- Visual Studio Build Tools mit dem Workload „Desktopentwicklung mit C++“. Rust benötigt ihn zum Linken unter Windows.
- Node.js 20+
- Git Bash, nur zum Ausführen von `tools/check-plugins.sh`

### 2. App starten

Alle Befehle werden im Repo-Stammverzeichnis in PowerShell ausgeführt.

```powershell
cd apps/zerorgb
npm install
cd ../..

# Plugins aus diesem Repo laden. Ohne diese Variable findet ein Dev-Build keine Plugins,
# da nur neben der EXE (target\debug) und in %APPDATA% gesucht wird.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` startet Vite auf `localhost:5173`, kompiliert dann die App und öffnet sie. Der erste Build dauert einige Minuten. Änderungen am Frontend laden per Hot-Reload neu; Änderungen in Rust bauen die App neu.

Es kann immer nur eine Instanz laufen. Beende zuvor ein installiertes zerorgb über das Tray-Symbol.

### Keine Hardware?

Virtuelle Geräte hinzufügen (ein LED-Streifen, ein Lüfter und zwei LCDs):

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### Weitere Umgebungsvariablen

| Variable | Wirkung |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | Zusätzliche Plugin-Ordner, mit `;` getrennt |
| `ZERORGB_DEMO=1` | Virtuelle Demo-Geräte aktivieren |
| `ZERORGB_SMBUS_RAM=0` | RAM-SMBus-Scan überspringen |
| `ZERORGB_GPU_I2C=0` | GPU-I2C-Scan überspringen |

### 3. CLI aus dem Quellcode starten

Bei laufender App:

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. Prüfungen (wie in der CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

Wenn du ein Plugin änderst, erhöhe `version` in seiner `plugin.toml`, sonst schlägt die CI fehl.

### 5. Release-Build

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

Kopiere `plugins/` neben die EXE oder setze `ZERORGB_PLUGIN_DIRS`.

### Repo-Struktur

| Pfad | Inhalt |
|---|---|
| `apps/zerorgb` | Tauri-2-App: React-UI in `src/`, Rust in `src-tauri/` |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | Gerätemodell und Treiberverträge |
| `crates/zerorgb-runtime` | Geräteverwaltung, Sensoren, Ruhezustand/Aufwachen |
| `crates/zerorgb-plugin-host` | Luau-Plugin-Sandbox und Test-Harness |
| `crates/zerorgb-transport` | HID, USB, GPU-I2C, SMBus |
| `crates/zerorgb-engine` | Effekte und Lüfterkurven |
| `crates/zerorgb-display` | LCD-Rendering |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | Steuerungs-API und Integrationen |
| `plugins/` | Mitgelieferte Hardware-Plugins |
| `widgets/` | Integrierte und Store-HTML-Widgets |
| `designs/` | Integrierte und Store-Bildschirmdesigns |
| `examples/plugins/` | Virtuelle Demo-Geräte |

Mehr: [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [OpenRGB-Server](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [Sensoren und Displays](docs/sensors-and-displays.md) · [Effekt-Plugins](docs/effect-plugins.md) · [Signale](docs/signals.md) · [Plugin-Store](docs/plugin-store.md)

## Danksagungen

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): Geräteprotokolle in mehreren Plugins wurden daraus portiert

Vielen Dank an die [LinuxDo](https://linux.do/)-Community für ihre Unterstützung.

## Lizenz

Das gesamte Repo, einschließlich jedes Plugins in `plugins/`, steht unter [AGPL-3.0-or-later](LICENSE).

Einige Plugins portieren Protokollwissen aus anderen Projekten, etwa dem MIT-lizenzierten lian-li-linux. Die ursprünglichen Copyright-Hinweise für diesen Code bleiben in der `NOTICE`-Datei des jeweiligen Plugins erhalten.

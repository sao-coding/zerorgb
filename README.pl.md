<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>Lekkie sterowanie podświetleniem RGB dla systemu Windows, z obsługą wentylatorów i ekranów LCD na wybranych urządzeniach. Obsługa sprzętu jest tworzona jako odizolowane wtyczki Luau.</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <strong>Polski</strong></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

zerorgb stawia na pierwszym miejscu podświetlenie. Obsługiwane urządzenia zależą od wtyczek; obecnie dostępne zostały wymienione poniżej. Po zamknięciu okna WebView jest niszczone i pozostaje tylko proces w zasobniku o wielkości około 25 MB (nieco więcej, gdy działają ekrany LCD), który podtrzymuje działanie podświetlenia, krzywych wentylatorów i wskaźników LCD oraz przywraca je po wybudzeniu ze snu.

<p align="center"><img src="docs/images/demo.gif" alt="Przełączanie efektów, ustawienia urządzeń i edytor ekranu LCD" width="100%" /></p>

## Instalacja

Pobierz z zakładki [Releases](https://github.com/sao-coding/zerorgb/releases):

| Plik | Zawartość |
|---|---|
| `zerorgb-*-setup.exe` | Instalator |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (usługa w tle, zasobnik i CLI) |
| `zerorgb-*-windows-x64-cli.zip` | Tylko `zerorgb.exe` |

Uprawnienia administratora ani sterowniki nie są wymagane — z wyjątkiem RGB pamięci RAM, temperatury CPU i prędkości wentylatorów płyty głównej, które wymagają PawnIO oraz uprawnień administratora. Zobacz [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md). Informacje o własnych ekranach LCD, widżetach HTML i udostępnianiu projektów znajdziesz w [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md)) oraz [docs/widgets-contributing.md](docs/widgets-contributing.md).

## Funkcje

### Edytor ekranów LCD

Rozmieszczaj wskaźniki, tekst, obrazy i widżety HTML na ekranach wentylatorów, chłodzeń i obudów.

<img src="docs/images/ui-displays.png" alt="Edytor ekranów LCD" width="100%" />

### Podświetlenie poszczególnych klawiszy

Maluj pojedyncze klawisze na obsługiwanych klawiaturach.

<img src="docs/images/ui-perkey.png" alt="Podświetlenie poszczególnych klawiszy" width="100%" />

### Sklep z wtyczkami

Instaluj wtyczki sprzętowe i efektów bezpośrednio w aplikacji; sklep poleca wtyczki dla wykrytych urządzeń.

<img src="docs/images/ui-store.png" alt="Sklep z wtyczkami" width="100%" />

### Home Assistant i MQTT

Wbudowany broker MQTT dla urządzeń ESP32, Tasmota i WLED, wykrywanie świateł MQTT oraz integracja z Home Assistant w [`integrations/home-assistant`](integrations/home-assistant). Zobacz [docs/mqtt.md](docs/mqtt.md).

<img src="docs/images/ui-mqtt.png" alt="Home Assistant i MQTT" width="100%" />

### HTTP API

API HTTP i WebSocket dla skryptów oraz innych aplikacji, zabezpieczone tokenem, domyślnie lokalne (chyba że włączono dostęp z sieci LAN). Dostępny jest również serwer zgodny z OpenRGB SDK. Zobacz [docs/api.md](docs/api.md) i [docs/openrgb.md](docs/openrgb.md).

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### Automatyzacja

Przełączaj profile, gdy wybrane aplikacje znajdują się na pierwszym planie, i wyłączaj podświetlenie po uśpieniu ekranu.

<img src="docs/images/ui-automation.png" alt="Automatyzacja" width="100%" />

### CLI

`zerorgb.exe` steruje działającą aplikacją: podświetleniem, wentylatorami, ekranami i czujnikami. Zobacz [CLI](#cli).

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## Efekty

55 wbudowanych efektów, w tym efekty reagujące na dźwięk i synchronizacja z ekranem (ScreenMirror). Przechwytywanie dźwięku i ekranu działa tylko wtedy, gdy aktywny jest korzystający z nich efekt. Efekty są również skryptami Luau, więc możesz dodawać własne: zobacz [docs/effect-plugins.md](docs/effect-plugins.md) i [docs/signals.md](docs/signals.md).

## Obsługiwany sprzęt

| Wtyczka | Sprzęt | Funkcje |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Bezprzewodowe Lian Li TX/RX, wentylatory TL V2 / SL V3 LCD | Podświetlenie, krzywe wentylatorów, RPM, LCD 400×400 |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB (przewodowy), wentylatory SL120 / SL V2 | Podświetlenie, efekty sprzętowe |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | LCD 480×1920, pierścień 60 diod LED |
| [`asus-aura`](plugins/asus-aura) | Płyty główne ASUS Aura USB | Podświetlenie wielostrefowe |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Płyty główne Gigabyte RGB Fusion 2 USB (IT8297 / IT5702) | Podświetlenie wielostrefowe, złącza D_LED na każdą diodę, efekty sprzętowe |
| [`msi-mysticlight`](plugins/msi-mysticlight) | Płyty główne MSI Mystic Light USB (złącza JRGB / JRAINBOW) | Podświetlenie wielostrefowe, efekty sprzętowe |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | Karty graficzne ASUS (ENE przez GPU I2C) | Podświetlenie |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | LCD 320×320 |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | Klawiatury Logitech z podświetleniem poszczególnych klawiszy przez odbiornik LIGHTSPEED (PRO X TKL, G915 TKL ...) | Podświetlenie poszczególnych klawiszy |
| [`keychron-qmk`](plugins/keychron-qmk) | Klawiatury Keychron QMK/ZMK | Podświetlenie poszczególnych klawiszy, efekty sprzętowe |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Klawiatury Royuan (POJUN PK02, Epomaker TH80 Pro), przewodowe i 2.4G | Efekty sprzętowe, podświetlenie poszczególnych klawiszy |
| [`skydimo-serial`](plugins/skydimo-serial) | Taśmy podświetlenia monitora USB-szeregowe Skydimo | Podświetlenie |
| wbudowana `zerorgb-ram` | Pamięć DDR4/DDR5 RAM (ENE / Kingston / Corsair) | Podświetlenie, wymaga PawnIO |

Aplikacja nie zawiera domyślnie wtyczek: zainstaluj je ze sklepu z wtyczkami (Wtyczki → Sklep), który poleca wtyczki dla wykrytych urządzeń. Trafiają one do `%APPDATA%\zerorgb\plugins`; ładowany jest także folder `plugins` obok pliku exe do instalacji ręcznych. Aby napisać własną wtyczkę, zobacz [docs/plugin-api.md](docs/plugin-api.md).

## CLI

`zerorgb.exe` komunikuje się z działającą aplikacją przez potok `\\.\pipe\zerorgb`:

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## Rozwój projektu

### 1. Wymagania wstępne

- Windows 10/11 x64
- [Rust](https://rustup.rs/) przez rustup. `rust-toolchain.toml` wybiera kanał stable z celem MSVC.
- Visual Studio Build Tools z obciążeniem „Programowanie aplikacji klasycznych w języku C++”. Rust potrzebuje go do linkowania w systemie Windows.
- Node.js 20+
- Git Bash, tylko do uruchamiania `tools/check-plugins.sh`

### 2. Uruchamianie aplikacji

Wszystkie polecenia wykonuje się z katalogu głównego repozytorium w programie PowerShell.

```powershell
cd apps/zerorgb
npm install
cd ../..

# Załaduj wtyczki z tego repozytorium. Bez tego kompilacja deweloperska nie znajdzie
# wtyczek, ponieważ szuka ich tylko obok pliku exe (target\debug) oraz w %APPDATA%.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` uruchamia Vite pod adresem `localhost:5173`, a następnie kompiluje i otwiera aplikację. Pierwsza kompilacja trwa kilka minut. Zmiany we frontendzie przeładowują się na gorąco; zmiany w kodzie Rust przebudowują aplikację.

Jednocześnie może działać tylko jedna instancja. Najpierw zamknij zainstalowany zerorgb z zasobnika systemowego.

### Brak sprzętu?

Dodaj wirtualne urządzenia (taśmę LED, wentylator i dwa ekrany LCD):

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### Inne zmienne środowiskowe

| Zmienna | Działanie |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | Dodatkowe foldery wtyczek, rozdzielone znakiem `;` |
| `ZERORGB_DEMO=1` | Włącz wirtualne urządzenia demonstracyjne |
| `ZERORGB_SMBUS_RAM=0` | Pomiń skanowanie pamięci RAM przez SMBus |
| `ZERORGB_GPU_I2C=0` | Pomiń skanowanie GPU I2C |

### 3. CLI ze źródeł

Gdy aplikacja działa:

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. Sprawdzenia (takie jak w CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

Jeśli zmienisz wtyczkę, zwiększ `version` w jej pliku `plugin.toml`, w przeciwnym razie CI zakończy się błędem.

### 5. Kompilacja wydania

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

Skopiuj `plugins/` obok pliku exe lub ustaw zmienną `ZERORGB_PLUGIN_DIRS`.

### Struktura repozytorium

| Ścieżka | Zawartość |
|---|---|
| `apps/zerorgb` | Aplikacja Tauri 2: interfejs React w `src/`, Rust w `src-tauri/` |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | Model urządzeń i kontrakty sterowników |
| `crates/zerorgb-runtime` | Rejestr urządzeń, czujniki, uśpienie/wybudzenie |
| `crates/zerorgb-plugin-host` | Piaskownica wtyczek Luau i środowisko testowe |
| `crates/zerorgb-transport` | HID, USB, GPU I2C, SMBus |
| `crates/zerorgb-engine` | Efekty i krzywe wentylatorów |
| `crates/zerorgb-display` | Renderowanie LCD |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | API sterujące i integracje |
| `plugins/` | Wbudowane wtyczki sprzętowe |
| `widgets/` | Wbudowane i sklepowe widżety HTML |
| `designs/` | Wbudowane i sklepowe projekty ekranów |
| `examples/plugins/` | Wirtualne urządzenia demonstracyjne |

Więcej: [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [Serwer OpenRGB](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [Czujniki i ekrany](docs/sensors-and-displays.md) · [Wtyczki efektów](docs/effect-plugins.md) · [Sygnały](docs/signals.md) · [Sklep z wtyczkami](docs/plugin-store.md)

## Podziękowania

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): protokoły urządzeń w kilku wtyczkach zostały przeniesione z tego projektu

Podziękowania dla społeczności [LinuxDo](https://linux.do/) za wsparcie.

## Licencja

Całe repozytorium, w tym każda wtyczka w `plugins/`, podlega licencji [AGPL-3.0-or-later](LICENSE).

Niektóre wtyczki przenoszą wiedzę o protokołach z innych projektów, takich jak lian-li-linux na licencji MIT. Oryginalne informacje o prawach autorskich do tego kodu są zachowane w pliku `NOTICE` danej wtyczki.

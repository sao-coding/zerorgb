<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>Contrôle léger de l'éclairage RGB sous Windows, avec prise en charge des ventilateurs et des écrans LCD sur certains appareils. La prise en charge matérielle est écrite sous forme de plugins Luau isolés.</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <strong>Français</strong> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

zerorgb est centré sur l'éclairage. Les appareils contrôlés dépendent des plugins ; ceux disponibles aujourd'hui sont listés ci-dessous. Lorsque vous fermez la fenêtre, la WebView est détruite et seul un processus en zone de notification d'environ 25 Mo reste actif (un peu plus lorsque des écrans LCD sont en marche), maintenant l'éclairage, les courbes de ventilateurs et les jauges LCD et les restaurant après la mise en veille.

<p align="center"><img src="docs/images/demo.gif" alt="Changement d'effets, paramètres par appareil et concepteur LCD" width="100%" /></p>

## Installation

Téléchargez depuis [Releases](https://github.com/sao-coding/zerorgb/releases) :

| Fichier | Description |
|---|---|
| `zerorgb-*-setup.exe` | Programme d'installation |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (service en arrière-plan, zone de notification et CLI) |
| `zerorgb-*-windows-x64-cli.zip` | `zerorgb.exe` uniquement |

Aucun droit administrateur ni pilote n'est nécessaire, sauf pour le RGB de la RAM, la température CPU et les vitesses des ventilateurs de carte mère, qui requièrent PawnIO et les droits administrateur. Voir [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md). Pour les écrans LCD personnalisés, les widgets HTML et le partage de designs, voir [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md)) et [docs/widgets-contributing.md](docs/widgets-contributing.md).

## Fonctionnalités

### Concepteur d'écran LCD

Disposez jauges, textes, images et widgets HTML sur les écrans de ventilateurs, refroidisseurs et boîtiers.

<img src="docs/images/ui-displays.png" alt="Concepteur d'écran LCD" width="100%" />

### Éclairage touche par touche du clavier

Peignez chaque touche individuellement sur les claviers pris en charge.

<img src="docs/images/ui-perkey.png" alt="Éclairage touche par touche" width="100%" />

### Boutique de plugins

Installez des plugins matériels et d'effets directement depuis l'application ; elle recommande ceux adaptés aux appareils détectés.

<img src="docs/images/ui-store.png" alt="Boutique de plugins" width="100%" />

### Home Assistant et MQTT

Un broker MQTT intégré pour ESP32, Tasmota et WLED, la découverte d'éclairages MQTT et une intégration Home Assistant dans [`integrations/home-assistant`](integrations/home-assistant). Voir [docs/mqtt.md](docs/mqtt.md).

<img src="docs/images/ui-mqtt.png" alt="Home Assistant et MQTT" width="100%" />

### HTTP API

API HTTP et WebSocket pour les scripts et d'autres applications, avec jeton, locale uniquement sauf si l'accès LAN est activé. Un serveur compatible OpenRGB SDK est également disponible. Voir [docs/api.md](docs/api.md) et [docs/openrgb.md](docs/openrgb.md).

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### Automatisation

Changez de profil lorsqu'une application est au premier plan et éteignez l'éclairage lorsque l'écran se met en veille.

<img src="docs/images/ui-automation.png" alt="Automatisation" width="100%" />

### CLI

`zerorgb.exe` contrôle l'application en cours d'exécution : éclairage, ventilateurs, écrans et capteurs. Voir [CLI](#cli).

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## Effets

55 effets intégrés, dont des effets réactifs à l'audio et la synchronisation d'écran (ScreenMirror). La capture audio et d'écran ne s'exécute que lorsqu'un effet qui les utilise est actif. Les effets sont également des scripts Luau, vous pouvez donc ajouter les vôtres : voir [docs/effect-plugins.md](docs/effect-plugins.md) et [docs/signals.md](docs/signals.md).

## Matériel pris en charge

| Plugin | Matériel | Fonctionnalités |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li sans fil TX/RX, ventilateurs TL V2 / SL V3 LCD | Éclairage, courbes de ventilateurs, RPM, LCD 400×400 |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB (filaire), ventilateurs SL120 / SL V2 | Éclairage, effets matériels |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | LCD 480×1920, anneau de 60 LED |
| [`asus-aura`](plugins/asus-aura) | Cartes mères USB ASUS Aura | Éclairage multizone |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Cartes mères USB Gigabyte RGB Fusion 2 (IT8297 / IT5702) | Éclairage multizone, connecteurs D_LED par LED, effets matériels |
| [`msi-mysticlight`](plugins/msi-mysticlight) | Cartes mères USB MSI Mystic Light (connecteurs JRGB / JRAINBOW) | Éclairage multizone, effets matériels |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | Cartes graphiques ASUS (ENE via GPU I2C) | Éclairage |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | LCD 320×320 |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | Claviers Logitech touche par touche sur récepteur LIGHTSPEED (PRO X TKL, G915 TKL ...) | Éclairage touche par touche |
| [`keychron-qmk`](plugins/keychron-qmk) | Claviers Keychron QMK/ZMK | Éclairage touche par touche, effets matériels |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Claviers Royuan (POJUN PK02, Epomaker TH80 Pro), filaire et 2.4G | Effets matériels, éclairage touche par touche |
| [`skydimo-serial`](plugins/skydimo-serial) | Rubans de rétroéclairage d'écran USB-série Skydimo | Éclairage |
| intégré `zerorgb-ram` | RAM DDR4/DDR5 (ENE / Kingston / Corsair) | Éclairage, nécessite PawnIO |

L'application est livrée sans plugins : installez-les depuis la boutique de plugins (Plugins → Boutique), qui recommande ceux adaptés aux appareils détectés. Ils vont dans `%APPDATA%\zerorgb\plugins` ; un dossier `plugins` à côté de l'exécutable est aussi chargé pour les installations manuelles. Pour en écrire un, voir [docs/plugin-api.md](docs/plugin-api.md).

## CLI

`zerorgb.exe` communique avec l'application en cours via `\\.\pipe\zerorgb` :

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## Développement

### 1. Prérequis

- Windows 10/11 x64
- [Rust](https://rustup.rs/) via rustup. `rust-toolchain.toml` sélectionne stable avec la cible MSVC.
- Visual Studio Build Tools avec la charge de travail « Développement Desktop en C++ ». Rust en a besoin pour l'édition de liens sous Windows.
- Node.js 20+
- Git Bash, uniquement pour exécuter `tools/check-plugins.sh`

### 2. Lancer l'application

Toutes les commandes s'exécutent depuis la racine du dépôt dans PowerShell.

```powershell
cd apps/zerorgb
npm install
cd ../..

# Charge les plugins de ce dépôt. Sans cela, une build de développement ne trouve aucun
# plugin, car elle ne cherche qu'à côté de l'exe (target\debug) et dans %APPDATA%.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` démarre Vite sur `localhost:5173`, puis compile et ouvre l'application. La première compilation prend plusieurs minutes. Les modifications frontend se rechargent à chaud ; les modifications Rust recompilent l'application.

Une seule instance peut s'exécuter à la fois. Quittez d'abord un zerorgb installé depuis la zone de notification.

### Pas de matériel ?

Ajoutez des appareils virtuels (un ruban LED, un ventilateur et deux écrans LCD) :

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### Autres variables d'environnement

| Variable | Effet |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | Dossiers de plugins supplémentaires, séparés par `;` |
| `ZERORGB_DEMO=1` | Activer les appareils virtuels de démonstration |
| `ZERORGB_SMBUS_RAM=0` | Ignorer l'analyse SMBus de la RAM |
| `ZERORGB_GPU_I2C=0` | Ignorer l'analyse GPU I2C |

### 3. CLI depuis les sources

Avec l'application en cours d'exécution :

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. Vérifications (identiques à la CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

Si vous modifiez un plugin, incrémentez `version` dans son `plugin.toml`, sinon la CI échouera.

### 5. Compilation release

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

Copiez `plugins/` à côté de l'exe ou définissez `ZERORGB_PLUGIN_DIRS`.

### Structure du dépôt

| Chemin | Contenu |
|---|---|
| `apps/zerorgb` | Application Tauri 2 : interface React dans `src/`, Rust dans `src-tauri/` |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | Modèle d'appareils et contrats de pilotes |
| `crates/zerorgb-runtime` | Registre d'appareils, capteurs, veille/reprise |
| `crates/zerorgb-plugin-host` | Sandbox de plugins Luau et harnais de test |
| `crates/zerorgb-transport` | HID, USB, GPU I2C, SMBus |
| `crates/zerorgb-engine` | Effets et courbes de ventilateurs |
| `crates/zerorgb-display` | Rendu LCD |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | API de contrôle et intégrations |
| `plugins/` | Plugins matériels inclus |
| `widgets/` | Widgets HTML intégrés et de la boutique |
| `designs/` | Designs d'écran intégrés et de la boutique |
| `examples/plugins/` | Appareils virtuels de démonstration |

Plus : [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [Serveur OpenRGB](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [Capteurs et écrans](docs/sensors-and-displays.md) · [Plugins d'effets](docs/effect-plugins.md) · [Signaux](docs/signals.md) · [Boutique de plugins](docs/plugin-store.md)

## Remerciements

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB) : les protocoles d'appareils de plusieurs plugins en sont portés

Merci à la communauté [LinuxDo](https://linux.do/) pour son soutien.

## Licence

L'ensemble du dépôt, y compris chaque plugin dans `plugins/`, est sous licence [AGPL-3.0-or-later](LICENSE).

Certains plugins portent des connaissances de protocole d'autres projets, comme lian-li-linux sous licence MIT. Les mentions de droits d'auteur d'origine pour ce code sont conservées dans le fichier `NOTICE` du plugin concerné.

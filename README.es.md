<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>Control ligero de iluminación RGB para Windows, con soporte para ventiladores y pantallas LCD en algunos dispositivos. El soporte de hardware se escribe como plugins Luau en entorno aislado (sandbox).</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <strong>Español</strong> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

zerorgb está centrado en la iluminación. Los dispositivos que controla dependen de los plugins; los disponibles actualmente se enumeran a continuación. Al cerrar la ventana, el WebView se destruye y solo permanece un proceso en la bandeja de unos 25 MB (algo más mientras las pantallas LCD están en uso), que mantiene en funcionamiento la iluminación, las curvas de ventiladores y los medidores LCD, y los restaura tras la suspensión.

<p align="center"><img src="docs/images/demo.gif" alt="Cambio de efectos, ajustes por dispositivo y diseñador de LCD" width="100%" /></p>

## Instalación

Descárgalo desde [Releases](https://github.com/sao-coding/zerorgb/releases):

| Archivo | Qué es |
|---|---|
| `zerorgb-*-setup.exe` | Instalador |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (servicio en segundo plano, bandeja y CLI) |
| `zerorgb-*-windows-x64-cli.zip` | Solo `zerorgb.exe` |

No se necesitan permisos de administrador ni controladores, salvo para el RGB de la memoria RAM, la temperatura de la CPU y las velocidades de los ventiladores de la placa base, que requieren PawnIO y administrador. Consulta [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md). Para pantallas LCD personalizadas, widgets HTML y compartir diseños, consulta [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md)) y [docs/widgets-contributing.md](docs/widgets-contributing.md).

## Funciones

### Diseñador de pantallas LCD

Coloca medidores, texto, imágenes y widgets HTML en pantallas de ventiladores, refrigeraciones líquidas y cajas.

<img src="docs/images/ui-displays.png" alt="Diseñador de pantallas LCD" width="100%" />

### Iluminación por tecla del teclado

Asigna colores a teclas individuales en los teclados compatibles.

<img src="docs/images/ui-perkey.png" alt="Iluminación por tecla del teclado" width="100%" />

### Tienda de plugins

Instala plugins de hardware y efectos desde dentro de la aplicación; recomienda los adecuados para los dispositivos detectados.

<img src="docs/images/ui-store.png" alt="Tienda de plugins" width="100%" />

### Home Assistant y MQTT

Un broker MQTT integrado para ESP32, Tasmota y WLED, detección de luces MQTT y una integración con Home Assistant en [`integrations/home-assistant`](integrations/home-assistant). Consulta [docs/mqtt.md](docs/mqtt.md).

<img src="docs/images/ui-mqtt.png" alt="Home Assistant y MQTT" width="100%" />

### HTTP API

API HTTP y WebSocket para scripts y otras aplicaciones, con token y solo local salvo que se active el acceso LAN. También incluye un servidor compatible con OpenRGB SDK. Consulta [docs/api.md](docs/api.md) y [docs/openrgb.md](docs/openrgb.md).

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### Automatización

Cambia de perfil cuando una aplicación está en primer plano y apaga la iluminación cuando la pantalla entra en suspensión.

<img src="docs/images/ui-automation.png" alt="Automatización" width="100%" />

### CLI

`zerorgb.exe` controla la aplicación en ejecución: iluminación, ventiladores, pantallas y sensores. Consulta [CLI](#cli).

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## Efectos

55 efectos integrados, incluidos efectos reactivos al audio y sincronización de pantalla (ScreenMirror). La captura de audio y pantalla solo se ejecuta mientras está activo un efecto que las utiliza. Los efectos también son scripts Luau, así que puedes añadir los tuyos: consulta [docs/effect-plugins.md](docs/effect-plugins.md) y [docs/signals.md](docs/signals.md).

## Hardware compatible

| Plugin | Hardware | Funciones |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li inalámbrico TX/RX, ventiladores TL V2 / SL V3 LCD | Iluminación, curvas de ventiladores, RPM, LCD 400×400 |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB (con cable), ventiladores SL120 / SL V2 | Iluminación, efectos de hardware |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | LCD 480×1920, anillo de 60 LED |
| [`asus-aura`](plugins/asus-aura) | Placas base USB ASUS Aura | Iluminación multizona |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Placas base USB Gigabyte RGB Fusion 2 (IT8297 / IT5702) | Iluminación multizona, conectores D_LED por LED, efectos de hardware |
| [`msi-mysticlight`](plugins/msi-mysticlight) | Placas base USB MSI Mystic Light (conectores JRGB / JRAINBOW) | Iluminación multizona, efectos de hardware |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | Tarjetas gráficas ASUS (ENE sobre GPU I2C) | Iluminación |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | LCD 320×320 |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | Teclados Logitech por tecla en receptor LIGHTSPEED (PRO X TKL, G915 TKL ...) | Iluminación por tecla |
| [`keychron-qmk`](plugins/keychron-qmk) | Teclados Keychron QMK/ZMK | Iluminación por tecla, efectos de hardware |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Teclados Royuan (POJUN PK02, Epomaker TH80 Pro), por cable y 2.4G | Efectos de hardware, iluminación por tecla |
| [`skydimo-serial`](plugins/skydimo-serial) | Tiras de retroiluminación de monitor USB-serie Skydimo | Iluminación |
| integrado `zerorgb-ram` | Memoria RAM DDR4/DDR5 (ENE / Kingston / Corsair) | Iluminación, requiere PawnIO |

La aplicación no incluye plugins de serie: instálalos desde la tienda de plugins (Plugins → Tienda), que recomienda los adecuados para los dispositivos detectados. Se guardan en `%APPDATA%\zerorgb\plugins`; también se carga una carpeta `plugins` junto al ejecutable para instalaciones manuales. Para escribir uno, consulta [docs/plugin-api.md](docs/plugin-api.md).

## CLI

`zerorgb.exe` se comunica con la aplicación en ejecución a través de `\\.\pipe\zerorgb`:

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## Desarrollo

### 1. Requisitos previos

- Windows 10/11 x64
- [Rust](https://rustup.rs/) mediante rustup. `rust-toolchain.toml` selecciona stable con el objetivo MSVC.
- Visual Studio Build Tools con la carga de trabajo "Desarrollo para el escritorio con C++". Rust lo necesita para enlazar en Windows.
- Node.js 20+
- Git Bash, solo para ejecutar `tools/check-plugins.sh`

### 2. Ejecutar la aplicación

Todos los comandos se ejecutan desde la raíz del repositorio en PowerShell.

```powershell
cd apps/zerorgb
npm install
cd ../..

# Carga los plugins de este repositorio. Sin esto, una compilación de desarrollo no
# encuentra plugins, porque solo busca junto al exe (target\debug) y en %APPDATA%.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` inicia Vite en `localhost:5173`, luego compila y abre la aplicación. La primera compilación tarda varios minutos. Los cambios en el frontend se recargan en caliente; los cambios en Rust recompilan la aplicación.

Solo puede ejecutarse una instancia a la vez. Cierra primero un zerorgb instalado desde la bandeja del sistema.

### ¿Sin hardware?

Añade dispositivos virtuales (una tira LED, un ventilador y dos pantallas LCD):

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### Otras variables de entorno

| Variable | Efecto |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | Carpetas adicionales de plugins, separadas por `;` |
| `ZERORGB_DEMO=1` | Activar dispositivos virtuales de demostración |
| `ZERORGB_SMBUS_RAM=0` | Omitir escaneo SMBus de RAM |
| `ZERORGB_GPU_I2C=0` | Omitir escaneo GPU I2C |

### 3. CLI desde el código fuente

Con la aplicación en ejecución:

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. Comprobaciones (iguales que en CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

Si modificas un plugin, incrementa `version` en su `plugin.toml`, o la CI fallará.

### 5. Compilación de lanzamiento

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

Copia `plugins/` junto al exe o define `ZERORGB_PLUGIN_DIRS`.

### Estructura del repositorio

| Ruta | Contenido |
|---|---|
| `apps/zerorgb` | App Tauri 2: interfaz React en `src/`, Rust en `src-tauri/` |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | Modelo de dispositivos y contratos de controladores |
| `crates/zerorgb-runtime` | Registro de dispositivos, sensores, suspensión/reanudación |
| `crates/zerorgb-plugin-host` | Sandbox de plugins Luau y entorno de pruebas |
| `crates/zerorgb-transport` | HID, USB, GPU I2C, SMBus |
| `crates/zerorgb-engine` | Efectos y curvas de ventiladores |
| `crates/zerorgb-display` | Renderizado LCD |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | API de control e integraciones |
| `plugins/` | Plugins de hardware incluidos |
| `widgets/` | Widgets HTML integrados y de la tienda |
| `designs/` | Diseños de pantalla integrados y de la tienda |
| `examples/plugins/` | Dispositivos virtuales de demostración |

Más: [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [Servidor OpenRGB](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [Sensores y pantallas](docs/sensors-and-displays.md) · [Plugins de efectos](docs/effect-plugins.md) · [Señales](docs/signals.md) · [Tienda de plugins](docs/plugin-store.md)

## Agradecimientos

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): los protocolos de dispositivos de varios plugins se han portado de él

Gracias a la comunidad [LinuxDo](https://linux.do/) por su apoyo.

## Licencia

Todo el repositorio, incluido cada plugin en `plugins/`, está bajo la licencia [AGPL-3.0-or-later](LICENSE).

Algunos plugins portan conocimientos de protocolo de otros proyectos, como lian-li-linux bajo licencia MIT. Los avisos de derechos de autor originales de ese código se conservan en el archivo `NOTICE` del plugin correspondiente.

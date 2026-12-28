<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>Controle leve de iluminação RGB para Windows, com suporte a ventoinhas e LCD em alguns dispositivos. O suporte de hardware é escrito como plugins Luau em sandbox.</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <strong>Português (Brasil)</strong> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

O zerorgb tem foco na iluminação. Quais dispositivos ele controla depende dos plugins; os disponíveis hoje estão listados abaixo. Quando você fecha a janela, o WebView é destruído e apenas um processo de bandeja de cerca de 25 MB permanece (um pouco mais enquanto telas LCD estão em uso), mantendo a iluminação, as curvas de ventoinhas e os medidores de LCD em execução e restaurando-os após a suspensão.

<p align="center"><img src="docs/images/demo.gif" alt="Alternando efeitos, configurações por dispositivo e o designer de LCD" width="100%" /></p>

## Instalação

Baixe em [Releases](https://github.com/sao-coding/zerorgb/releases):

| Arquivo | O que é |
|---|---|
| `zerorgb-*-setup.exe` | Instalador |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (serviço em segundo plano, bandeja e CLI) |
| `zerorgb-*-windows-x64-cli.zip` | Somente `zerorgb.exe` |

Não são necessários privilégios de administrador nem drivers, exceto para RGB da memória RAM, temperatura da CPU e velocidades das ventoinhas da placa-mãe, que exigem PawnIO e administrador. Veja [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md). Para telas LCD personalizadas, widgets HTML e compartilhamento de designs, veja [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md)) e [docs/widgets-contributing.md](docs/widgets-contributing.md).

## Recursos

### Designer de tela LCD

Organize medidores, textos, imagens e widgets HTML em telas de ventoinhas, coolers e gabinetes.

<img src="docs/images/ui-displays.png" alt="Designer de tela LCD" width="100%" />

### Iluminação por tecla no teclado

Pinte teclas individuais nos teclados compatíveis.

<img src="docs/images/ui-perkey.png" alt="Iluminação por tecla no teclado" width="100%" />

### Loja de plugins

Instale plugins de hardware e de efeitos de dentro do aplicativo; ele recomenda os plugins para os dispositivos detectados.

<img src="docs/images/ui-store.png" alt="Loja de plugins" width="100%" />

### Home Assistant e MQTT

Um broker MQTT integrado para ESP32, Tasmota e WLED, descoberta de luzes MQTT e uma integração com o Home Assistant em [`integrations/home-assistant`](integrations/home-assistant). Veja [docs/mqtt.md](docs/mqtt.md).

<img src="docs/images/ui-mqtt.png" alt="Home Assistant e MQTT" width="100%" />

### HTTP API

API HTTP e WebSocket para scripts e outros aplicativos, com token, apenas local a menos que o acesso pela LAN esteja ativado. Um servidor compatível com o OpenRGB SDK também está disponível. Veja [docs/api.md](docs/api.md) e [docs/openrgb.md](docs/openrgb.md).

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### Automação

Alterne perfis quando um aplicativo estiver em primeiro plano e desligue a iluminação quando a tela suspender.

<img src="docs/images/ui-automation.png" alt="Automação" width="100%" />

### CLI

O `zerorgb.exe` controla o aplicativo em execução: iluminação, ventoinhas, telas e sensores. Veja [CLI](#cli).

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## Efeitos

55 efeitos integrados, incluindo efeitos reativos a áudio e sincronização de tela (ScreenMirror). A captura de áudio e tela só funciona enquanto um efeito que as utiliza estiver ativo. Os efeitos também são scripts Luau, então você pode adicionar os seus: veja [docs/effect-plugins.md](docs/effect-plugins.md) e [docs/signals.md](docs/signals.md).

## Hardware compatível

| Plugin | Hardware | Recursos |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li sem fio TX/RX, ventoinhas TL V2 / SL V3 LCD | Iluminação, curvas de ventoinhas, RPM, LCD 400×400 |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB (com fio), ventoinhas SL120 / SL V2 | Iluminação, efeitos de hardware |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | LCD 480×1920, anel de 60 LEDs |
| [`asus-aura`](plugins/asus-aura) | Placas-mãe USB ASUS Aura | Iluminação multizona |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Placas-mãe USB Gigabyte RGB Fusion 2 (IT8297 / IT5702) | Iluminação multizona, conectores D_LED por LED, efeitos de hardware |
| [`msi-mysticlight`](plugins/msi-mysticlight) | Placas-mãe USB MSI Mystic Light (conectores JRGB / JRAINBOW) | Iluminação multizona, efeitos de hardware |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | Placas de vídeo ASUS (ENE via GPU I2C) | Iluminação |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | LCD 320×320 |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | Teclados Logitech por tecla em um receptor LIGHTSPEED (PRO X TKL, G915 TKL ...) | Iluminação por tecla |
| [`keychron-qmk`](plugins/keychron-qmk) | Teclados Keychron QMK/ZMK | Iluminação por tecla, efeitos de hardware |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Teclados Royuan (POJUN PK02, Epomaker TH80 Pro), com fio e 2.4G | Efeitos de hardware, iluminação por tecla |
| [`skydimo-serial`](plugins/skydimo-serial) | Fitas de retroiluminação de monitor USB-serial Skydimo | Iluminação |
| integrado `zerorgb-ram` | RAM DDR4/DDR5 (ENE / Kingston / Corsair) | Iluminação, requer PawnIO |

O aplicativo vem sem plugins: instale-os pela loja de plugins (Plugins → Loja), que recomenda os adequados aos dispositivos detectados. Eles ficam em `%APPDATA%\zerorgb\plugins`; uma pasta `plugins` ao lado do executável também é carregada para instalações manuais. Para escrever um plugin, veja [docs/plugin-api.md](docs/plugin-api.md).

## CLI

O `zerorgb.exe` conversa com o aplicativo em execução via `\\.\pipe\zerorgb`:

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## Desenvolvimento

### 1. Pré-requisitos

- Windows 10/11 x64
- [Rust](https://rustup.rs/) via rustup. `rust-toolchain.toml` seleciona stable com o target MSVC.
- Visual Studio Build Tools com a carga de trabalho "Desenvolvimento para desktop com C++". O Rust precisa disso para vincular no Windows.
- Node.js 20+
- Git Bash, apenas para executar `tools/check-plugins.sh`

### 2. Executar o aplicativo

Todos os comandos são executados a partir da raiz do repositório no PowerShell.

```powershell
cd apps/zerorgb
npm install
cd ../..

# Carrega os plugins deste repositório. Sem isso, uma compilação de desenvolvimento não
# encontra plugins, pois só procura ao lado do exe (target\debug) e em %APPDATA%.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` inicia o Vite em `localhost:5173` e então compila e abre o aplicativo. A primeira compilação leva vários minutos. Alterações no frontend recarregam na hora; alterações em Rust recompilam o aplicativo.

Apenas uma instância pode ser executada por vez. Feche primeiro um zerorgb instalado pela bandeja do sistema.

### Sem hardware?

Adicione dispositivos virtuais (uma fita LED, uma ventoinha e dois LCDs):

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### Outras variáveis de ambiente

| Variável | Efeito |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | Pastas extras de plugins, separadas por `;` |
| `ZERORGB_DEMO=1` | Ativar dispositivos virtuais de demonstração |
| `ZERORGB_SMBUS_RAM=0` | Pular a varredura SMBus de RAM |
| `ZERORGB_GPU_I2C=0` | Pular a varredura GPU I2C |

### 3. CLI a partir do código-fonte

Com o aplicativo em execução:

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. Verificações (iguais às da CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

Se você alterar um plugin, incremente `version` no seu `plugin.toml`, ou a CI falhará.

### 5. Build de lançamento

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

Copie `plugins/` para o lado do exe ou defina `ZERORGB_PLUGIN_DIRS`.

### Estrutura do repositório

| Caminho | Conteúdo |
|---|---|
| `apps/zerorgb` | Aplicativo Tauri 2: interface React em `src/`, Rust em `src-tauri/` |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | Modelo de dispositivos e contratos de driver |
| `crates/zerorgb-runtime` | Registro de dispositivos, sensores, suspensão/retomada |
| `crates/zerorgb-plugin-host` | Sandbox de plugins Luau e estrutura de testes |
| `crates/zerorgb-transport` | HID, USB, GPU I2C, SMBus |
| `crates/zerorgb-engine` | Efeitos e curvas de ventoinhas |
| `crates/zerorgb-display` | Renderização de LCD |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | API de controle e integrações |
| `plugins/` | Plugins de hardware incluídos |
| `widgets/` | Widgets HTML integrados e da loja |
| `designs/` | Designs de tela integrados e da loja |
| `examples/plugins/` | Dispositivos virtuais de demonstração |

Mais: [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [Servidor OpenRGB](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [Sensores e telas](docs/sensors-and-displays.md) · [Plugins de efeitos](docs/effect-plugins.md) · [Sinais](docs/signals.md) · [Loja de plugins](docs/plugin-store.md)

## Agradecimentos

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): os protocolos de dispositivos em vários plugins foram portados dele

Agradecimentos à comunidade [LinuxDo](https://linux.do/) pelo apoio.

## Licença

Todo o repositório, incluindo cada plugin em `plugins/`, está sob a licença [AGPL-3.0-or-later](LICENSE).

Alguns plugins portam conhecimentos de protocolo de outros projetos, como o lian-li-linux sob licença MIT. Os avisos de direitos autorais originais desse código são mantidos no arquivo `NOTICE` do respectivo plugin.

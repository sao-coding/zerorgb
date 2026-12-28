<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>轻量的 Windows RGB 灯光控制工具，部分设备也支持风扇与 LCD，硬件支持以沙箱化的 Luau 插件编写。</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <strong>简体中文</strong> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

zerorgb 以灯光为主，支持哪些设备由插件决定，目前支持的列在下方。关闭窗口后 WebView 会被释放，只留下约 25 MB 的托盘进程（LCD 屏幕运行时会再多一些），继续维持灯效、风扇曲线和 LCD 仪表，并在睡眠唤醒后自动恢复。

<p align="center"><img src="docs/images/demo.gif" alt="切换灯效、单个设备设置与 LCD 画面设计" width="100%" /></p>

## 安装

到 [Releases](https://github.com/sao-coding/zerorgb/releases) 下载：

| 文件 | 内容 |
|---|---|
| `zerorgb-*-setup.exe` | 安装程序 |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe`（GUI）+ `zerorgb.exe`（后台服务、托盘和 CLI）|
| `zerorgb-*-windows-x64-cli.zip` | 只有 `zerorgb.exe` |

不需要管理员权限或驱动程序。例外是内存 RGB、CPU 温度和主板风扇转速，需要 PawnIO 和管理员权限，见 [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md)。自定义 LCD 屏幕与 HTML 小组件请看 [docs/widgets.md](docs/widgets.md)（[繁體中文](docs/widgets.zh-TW.md)），投稿请看 [docs/widgets-contributing.md](docs/widgets-contributing.md)。

## 功能

### LCD 屏幕设计

在风扇、水冷和机箱屏幕上排版仪表、文字、图片与 HTML 小组件。

<img src="docs/images/ui-displays.png" alt="LCD 屏幕设计" width="100%" />

### 键盘逐键灯光

在支持的键盘上逐键设置颜色。

<img src="docs/images/ui-perkey.png" alt="键盘逐键灯光" width="100%" />

### 插件商店

在 App 内安装硬件与灯效插件，会推荐检测到的设备需要的插件。

<img src="docs/images/ui-store.png" alt="插件商店" width="100%" />

### Home Assistant 与 MQTT

内置 MQTT broker，可让 ESP32、Tasmota、WLED 直接连接，也能发现 MQTT 灯具；Home Assistant 集成在 [`integrations/home-assistant`](integrations/home-assistant)。详见 [docs/mqtt.md](docs/mqtt.md)。

<img src="docs/images/ui-mqtt.png" alt="Home Assistant 与 MQTT" width="100%" />

### HTTP API

供脚本和其他程序使用的 HTTP 与 WebSocket API，需要 token，默认只监听本机。另有兼容 OpenRGB SDK 的服务器。详见 [docs/api.md](docs/api.md)、[docs/openrgb.md](docs/openrgb.md)。

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### 自动化

指定程序在前台时自动切换配置文件，屏幕休眠时关灯。

<img src="docs/images/ui-automation.png" alt="自动化" width="100%" />

### CLI

`zerorgb.exe` 可控制运行中的 App：灯光、风扇、屏幕、传感器。见 [CLI](#cli)。

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## 灯效

内置 55 种灯效，包括随音乐变化的灯效和屏幕同步（ScreenMirror）。只有在用到它们的灯效开着时，才会采集音频或屏幕。灯效也是 Luau 脚本，可以自己写，见 [docs/effect-plugins.md](docs/effect-plugins.md) 和 [docs/signals.md](docs/signals.md)。

## 支持的硬件

| 插件 | 硬件 | 功能 |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li 无线 TX/RX、TL V2 / SL V3 LCD 风扇 | 灯效、风扇曲线、转速、400×400 LCD |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB（有线），SL120 / SL V2 风扇 | 灯效、硬件灯效 |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | 480×1920 LCD、60 颗 LED 灯环 |
| [`asus-aura`](plugins/asus-aura) | ASUS Aura USB 主板 | 多区灯效 |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | 技嘉 RGB Fusion 2 USB 主板（IT8297 / IT5702） | 多区灯效、D_LED 接口逐颗灯珠、硬件灯效 |
| [`msi-mysticlight`](plugins/msi-mysticlight) | MSI Mystic Light USB 主板（JRGB / JRAINBOW 接口） | 多区灯效、硬件灯效 |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | ASUS 显卡（ENE，经 GPU I2C） | 灯效 |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | 320×320 LCD |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | 使用 LIGHTSPEED 接收器的罗技逐键灯光键盘（PRO X TKL、G915 TKL…） | 逐键灯效 |
| [`keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK 键盘 | 逐键灯效、硬件效果 |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Royuan 键盘（POJUN PK02、Epomaker TH80 Pro），有线与 2.4G | 硬件效果、逐键灯效 |
| [`skydimo-serial`](plugins/skydimo-serial) | Skydimo USB 串口显示器背光灯条 | 灯效 |
| 内置 `zerorgb-ram` | DDR4/DDR5 内存（ENE / Kingston / Corsair） | 灯效，需要 PawnIO |

app 本身不附插件，请从插件商店（插件 → 商店）安装，商店会推荐检测到的设备需要的插件。插件装在 `%APPDATA%\zerorgb\plugins`，exe 旁边的 `plugins` 文件夹也会加载，供手动安装。不接受新增硬件的请求；要自己编写插件，请看 [docs/plugin-contributing.md](docs/plugin-contributing.md)（[繁體中文](docs/plugin-contributing.zh-TW.md)）和 [docs/plugin-api.md](docs/plugin-api.md)。

## CLI

`zerorgb.exe` 通过 `\\.\pipe\zerorgb` 和运行中的 app 通信：

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## 开发

### 1. 需要的工具

- Windows 10/11 x64
- 用 rustup 安装的 [Rust](https://rustup.rs/)。`rust-toolchain.toml` 会自动选择 stable 和 MSVC target。
- Visual Studio Build Tools，勾选“使用 C++ 的桌面开发”。Rust 在 Windows 上链接时需要它。
- Node.js 20+
- Git Bash，只有运行 `tools/check-plugins.sh` 时需要

### 2. 启动 app

以下命令都在 repo 根目录、PowerShell 中执行。

```powershell
cd apps/zerorgb
npm install
cd ../..

# 加载 repo 里的插件。不设置的话开发版会找不到任何插件，
# 因为它只会找 exe 旁边（target\debug）和 %APPDATA%。
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` 会先在 `localhost:5173` 启动 Vite，再编译并打开 app。第一次编译要几分钟。改前端会热更新，改 Rust 会重新编译。

同时只能运行一个实例，请先从托盘退出已安装的 zerorgb。

### 没有硬件？

加上虚拟设备（一条灯带、一个风扇、两块 LCD）：

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### 其他环境变量

| 变量 | 作用 |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | 额外的插件文件夹，用 `;` 分隔 |
| `ZERORGB_DEMO=1` | 启用虚拟演示设备 |
| `ZERORGB_SMBUS_RAM=0` | 不扫描内存 SMBus |
| `ZERORGB_GPU_I2C=0` | 不扫描 GPU I2C |

### 3. 从源码运行 CLI

app 运行时：

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. 检查（与 CI 相同）

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

改了插件就要升级该插件 `plugin.toml` 的 `version`，否则 CI 会失败。

### 5. 正式版编译

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # 生成 target\release\zerorgb-app.exe
```

把 `plugins/` 复制到 exe 旁边，或设置 `ZERORGB_PLUGIN_DIRS`。

### 目录结构

| 路径 | 内容 |
|---|---|
| `apps/zerorgb` | Tauri 2 app：`src/` 是 React UI，`src-tauri/` 是 Rust |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | 设备模型与驱动接口 |
| `crates/zerorgb-runtime` | 设备管理、传感器、睡眠唤醒 |
| `crates/zerorgb-plugin-host` | Luau 插件沙箱与测试工具 |
| `crates/zerorgb-transport` | HID、USB、GPU I2C、SMBus |
| `crates/zerorgb-engine` | 灯效与风扇曲线 |
| `crates/zerorgb-display` | LCD 绘制 |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | 控制 API 与集成 |
| `plugins/` | 内置硬件插件 |
| `widgets/` | 内置与商店 HTML 小组件 |
| `designs/` | 内置与商店屏幕设计 |
| `examples/plugins/` | 虚拟演示设备 |

更多：[CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [OpenRGB 服务器](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [传感器与屏幕](docs/sensors-and-displays.md) · [灯效插件](docs/effect-plugins.md) · [信号](docs/signals.md) · [插件商店](docs/plugin-store.md)

## 致谢

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB)：多个插件的设备协议移植自 OpenRGB

感谢 [LinuxDo](https://linux.do/) 社区的支持。

## 许可证

整个 repo，包括 `plugins/` 里的每个插件，都采用 [AGPL-3.0-or-later](LICENSE)。

有些插件移植了其他项目的协议知识，例如 MIT 许可的 lian-li-linux，这部分的原始版权声明保留在该插件的 `NOTICE` 文件中。

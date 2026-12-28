<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>輕量的 Windows RGB 燈光控制工具，部分裝置也支援風扇與 LCD，硬體支援以沙箱化的 Luau 外掛撰寫。</strong></p>
  <p><a href="README.md">English</a> | <strong>繁體中文</strong> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
    <img src="https://img.shields.io/badge/Linux-x64-FCC624?style=flat-square&logo=linux&logoColor=black" alt="Linux x64" />
  </p>
</div>

zerorgb 以燈光為主，支援哪些裝置由外掛決定，目前支援的列在下方。關閉視窗後 WebView 會被釋放，只留下約 25 MB 的系統匣程序（LCD 螢幕運作時會再多一些），繼續維持燈效、風扇曲線和 LCD 儀表，並在睡眠喚醒後自動恢復。

<p align="center"><img src="docs/images/demo.gif" alt="切換燈效、單一裝置設定與 LCD 畫面設計" width="100%" /></p>

## 安裝

到 [Releases](https://github.com/sao-coding/zerorgb/releases) 下載：

| 檔案 | 內容 |
|---|---|
| `zerorgb-*-setup.exe` | 安裝程式 |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe`（GUI）+ `zerorgb.exe`（背景服務、系統匣和 CLI）|
| `zerorgb-*-windows-x64-cli.zip` | 只有 `zerorgb.exe` |

不需要系統管理員權限或驅動程式。例外是記憶體 RGB、CPU 溫度和主機板風扇轉速，需要 PawnIO 和系統管理員權限，見 [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md)。自訂 LCD 螢幕與 HTML 小工具請看 [docs/widgets.zh-TW.md](docs/widgets.zh-TW.md)（[English](docs/widgets.md)），投稿請看 [docs/widgets-contributing.zh-TW.md](docs/widgets-contributing.zh-TW.md)。

### Linux

[Releases](https://github.com/sao-coding/zerorgb/releases) 也有 x64 的 deb、rpm 和 AppImage。裝置權限和 Linux 上不同的設定方式見 [docs/linux.md](docs/linux.md)（英文）。

## 功能

### LCD 螢幕設計

在風扇、水冷和機殼螢幕上排版儀表、文字、圖片與 HTML 小工具。

<img src="docs/images/ui-displays.png" alt="LCD 螢幕設計" width="100%" />

### 鍵盤逐鍵燈光

在支援的鍵盤上逐鍵設定顏色。

<img src="docs/images/ui-perkey.png" alt="鍵盤逐鍵燈光" width="100%" />

### 外掛商店

在 App 內安裝硬體與燈效外掛，會推薦偵測到的裝置需要的外掛。

<img src="docs/images/ui-store.png" alt="外掛商店" width="100%" />

### Home Assistant 與 MQTT

內建 MQTT broker，可讓 ESP32、Tasmota、WLED 直接連線，也能探索 MQTT 燈具；Home Assistant 整合在 [`integrations/home-assistant`](integrations/home-assistant)。詳見 [docs/mqtt.md](docs/mqtt.md)。

<img src="docs/images/ui-mqtt.png" alt="Home Assistant 與 MQTT" width="100%" />

### HTTP API

給腳本和其他程式用的 HTTP 與 WebSocket API，需要 token，預設只監聽本機。另有相容 OpenRGB SDK 的伺服器。詳見 [docs/api.md](docs/api.md)、[docs/openrgb.md](docs/openrgb.md)。

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### 自動化

指定程式在前景時自動切換設定檔，螢幕休眠時關燈。

<img src="docs/images/ui-automation.png" alt="自動化" width="100%" />

### CLI

`zerorgb.exe` 可控制執行中的 App：燈光、風扇、螢幕、感測器。見 [CLI](#cli)。

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## 燈效

內建 55 種燈效，包含跟著音樂變化的燈效和螢幕同步（ScreenMirror）。只有在用到它們的燈效開著時，才會擷取音訊或螢幕。燈效也是 Luau 腳本，可以自己寫，見 [docs/effect-plugins.md](docs/effect-plugins.md) 和 [docs/signals.md](docs/signals.md)。

## 支援硬體

| 外掛 | 硬體 | 功能 |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li 無線 TX/RX、TL V2 / SL V3 LCD 風扇 | 燈效、風扇曲線、轉速、400×400 LCD |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB（有線），SL120 / SL V2 風扇 | 燈效、硬體燈效 |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | 480×1920 LCD、60 顆 LED 燈環 |
| [`asus-aura`](plugins/asus-aura) | ASUS Aura USB 主機板 | 多區燈效 |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | 技嘉 RGB Fusion 2 USB 主機板（IT8297 / IT5702） | 多區燈效、D_LED 接頭逐顆燈珠、硬體燈效 |
| [`msi-mysticlight`](plugins/msi-mysticlight) | MSI Mystic Light USB 主機板（JRGB / JRAINBOW 接頭） | 多區燈效、硬體燈效 |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | ASUS 顯示卡（ENE，經 GPU I2C） | 燈效 |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | 320×320 LCD |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | 使用 LIGHTSPEED 接收器的羅技逐鍵燈光鍵盤（PRO X TKL、G915 TKL…） | 逐鍵燈效 |
| [`keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK 鍵盤 | 逐鍵燈效、硬體效果 |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Royuan 鍵盤（POJUN PK02、Epomaker TH80 Pro），有線與 2.4G | 硬體效果、逐鍵燈效 |
| [`skydimo-serial`](plugins/skydimo-serial) | Skydimo USB 序列埠螢幕背光燈條 | 燈效 |
| 內建 `zerorgb-ram` | DDR4/DDR5 記憶體（ENE / Kingston / Corsair） | 燈效，需要 PawnIO |

app 本身不附外掛，請從外掛商店（外掛 → 商店）安裝，商店會推薦偵測到的裝置需要的外掛。外掛裝在 `%APPDATA%\zerorgb\plugins`，exe 旁邊的 `plugins` 資料夾也會載入，供手動安裝。不接受新增硬體的請求；要自己寫外掛，請看 [docs/plugin-contributing.zh-TW.md](docs/plugin-contributing.zh-TW.md) 和 [docs/plugin-api.md](docs/plugin-api.md)。

## CLI

`zerorgb.exe` 透過 `\\.\pipe\zerorgb` 和執行中的 app 溝通：

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## 開發

### 1. 需要的工具

- Windows 10/11 x64（Linux 請看 [docs/linux.md](docs/linux.md)）
- 用 rustup 安裝的 [Rust](https://rustup.rs/)。`rust-toolchain.toml` 會自動選 stable 和 MSVC target。
- Visual Studio Build Tools，勾選「使用 C++ 的桌面開發」。Rust 在 Windows 上連結時需要它。
- Node.js 20+
- Git Bash，只有跑 `tools/check-plugins.sh` 時需要

### 2. 啟動 app

以下指令都從 repo 根目錄、在 PowerShell 執行。

```powershell
cd apps/zerorgb
npm install
cd ../..

# 載入 repo 裡的外掛。不設的話開發版會找不到任何外掛，
# 因為它只會找 exe 旁邊（target\debug）和 %APPDATA%。
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` 會先在 `localhost:5173` 起 Vite，再編譯並開啟 app。第一次編譯要幾分鐘。改前端會熱更新，改 Rust 會重新編譯。

同時只能跑一個實例，請先從系統匣關掉已安裝的 zerorgb。

### 沒有硬體？

加上虛擬裝置（一條燈條、一顆風扇、兩塊 LCD）：

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### 其他環境變數

| 變數 | 作用 |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | 額外的外掛資料夾，用 `;` 分隔 |
| `ZERORGB_DEMO=1` | 啟用虛擬示範裝置 |
| `ZERORGB_SMBUS_RAM=0` | 不掃描記憶體 SMBus |
| `ZERORGB_GPU_I2C=0` | 不掃描 GPU I2C |

### 3. 從原始碼跑 CLI

app 執行中時：

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. 檢查（和 CI 相同）

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

改了外掛就要升該外掛 `plugin.toml` 的 `version`，不然 CI 會擋。

### 5. 正式版編譯

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # 產出 target\release\zerorgb-app.exe
```

把 `plugins/` 複製到 exe 旁邊，或設定 `ZERORGB_PLUGIN_DIRS`。

### 目錄結構

| 路徑 | 內容 |
|---|---|
| `apps/zerorgb` | Tauri 2 app：`src/` 是 React UI，`src-tauri/` 是 Rust |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | 裝置模型與驅動介面 |
| `crates/zerorgb-runtime` | 裝置管理、感測器、睡眠喚醒 |
| `crates/zerorgb-plugin-host` | Luau 外掛沙箱與測試工具 |
| `crates/zerorgb-transport` | HID、USB、GPU I2C、SMBus |
| `crates/zerorgb-engine` | 燈效與風扇曲線 |
| `crates/zerorgb-display` | LCD 繪製 |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | 控制 API 與整合 |
| `plugins/` | 內建硬體外掛 |
| `widgets/` | 內建與商店 HTML 小工具 |
| `designs/` | 內建與商店螢幕設計 |
| `examples/plugins/` | 虛擬示範裝置 |

更多：[CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [OpenRGB 伺服器](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [感測器與螢幕](docs/sensors-and-displays.md) · [燈效外掛](docs/effect-plugins.md) · [訊號](docs/signals.md) · [外掛商店](docs/plugin-store.md)

## 致謝

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB)：多個外掛的裝置協定移植自 OpenRGB

感謝 [LinuxDo](https://linux.do/) 社群的支持。

## 授權

整個 repo，包含 `plugins/` 裡的每個外掛，都採用 [AGPL-3.0-or-later](LICENSE)。

有些外掛移植了其他專案的協定知識，例如 MIT 授權的 lian-li-linux，這部分的原始版權聲明保留在該外掛的 `NOTICE` 檔。

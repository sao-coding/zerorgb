<div align="center">
  <img src="apps/zerorgb/logo.svg" alt="zerorgb logo" width="84" height="84" />
  <h1>zerorgb</h1>
  <p>
    <strong>約 5 MB 背景待機記憶體 · 沙盒化 Luau 硬體外掛 · 輕量無綁定的 Windows RGB、風扇與 LCD 控制中心</strong>
  </p>
  <p>
    <a href="#介面截圖">介面截圖</a> •
    <a href="#為什麼選擇-zerorgb">為什麼選擇 zerorgb</a> •
    <a href="#支援硬體">支援硬體</a> •
    <a href="#下載安裝">下載安裝</a> •
    <a href="#文件導覽">文件導覽</a>
  </p>
  <p>
    <a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <strong>繁體中文</strong>
  </p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

---

**zerorgb** 是以 Rust 開發的輕量級開源方案，用來取代肥大的原廠控制軟體（Armoury Crate、L-Connect 3）。關閉主視窗後即釋放 WebView，僅保留約 **5 MB** 的系統匣背景程序持續驅動燈效、風扇曲線與 LCD 即時儀表板，並在 Windows 睡眠喚醒後自動恢復狀態。

> [!NOTE]
> **v0.1（積極開發中）** — 下方所有官方內建硬體外掛皆已於實機驗證，並內建主機板記憶體 SMBus 燈效與免硬體虛擬演示模式（`ZERORGB_DEMO=1`）。

---

## 介面截圖

<table>
  <tr>
    <td align="center" width="33%">
      <img src="docs/images/ui-lighting.png" alt="燈效控制" />
      <br /><sub><b>燈效控制</b> — 單裝置與全域同步特效</sub>
    </td>
    <td align="center" width="33%">
      <img src="docs/images/ui-displays.png" alt="LCD 即時儀表板預覽" />
      <br /><sub><b>LCD 即時顯示</b> — 360° 向量儀表與資訊面板</sub>
    </td>
    <td align="center" width="33%">
      <img src="docs/images/ui-fans.png" alt="風扇控制" />
      <br /><sub><b>風扇控制</b> — 溫控曲線、斷線保護與即時轉速</sub>
    </td>
  </tr>
</table>

---

## 為什麼選擇 zerorgb

`zerorgb` 並非要與開源生態割裂——它甚至內建了 [OpenRGB SDK 相容伺服器](docs/openrgb.md)。以下是它在 Windows 情境下與 **OpenRGB** 的主要差異：

| | **zerorgb** | **OpenRGB** |
|---|---|---|
| **控制範圍** | **RGB 燈效＋風扇曲線＋LCD 即時螢幕**（360° 儀表、面板、圖片） | 僅 **RGB 燈效** |
| **硬體擴充** | **沙盒化 Luau 外掛**（放入 `plugin.toml` + 腳本即可，無需重編譯） | 需以 C++ 編寫並重新編譯主程式 |
| **背景待機記憶體** | **約 5 MB** 系統匣程序（關閉視窗即釋放 WebView） | Qt 桌面程序 |
| **風扇安全保護** | 主程式強制最低轉速限制與感測器逾時保護 | — |
| **睡眠 / 喚醒** | 監聽 `WM_POWERBROADCAST` 釋放句柄並自動復原 | 依裝置而異／常需手動重套 |
| **生態與整合** | 內建 **OpenRGB SDK 伺服器**、CLI、HTTP + WS API、MQTT、Home Assistant | OpenRGB SDK |

---

## 支援硬體

| 外掛 / 模組 | 硬體裝置 | 支援能力 |
|---|---|---|
| [`plugins/lianli-wireless`](plugins/lianli-wireless) | 聯力無線 TX/RX 接收器、TL V2 / SL V3 LCD 風扇 | RGB 燈效、風扇調速、RPM 轉速讀取、400×400 LCD |
| [`plugins/lianli-universal-screen`](plugins/lianli-universal-screen) | 聯力 8.8 吋通用副螢幕（`1cbe:a088` / `0416:8050`） | 480×1920 寬螢幕 LCD＋60 顆燈珠環形燈條 |
| [`plugins/asus-aura`](plugins/asus-aura) | 華碩 Aura USB 主機板 | 多區域 RGB 燈效（潔淨室協議規範） |
| [`plugins/asus-ene-gpu`](plugins/asus-ene-gpu) | 華碩顯示卡（NVIDIA GPU I2C ENE 控制器） | 顯示卡 RGB 燈效（潔淨室協議規範） |
| [`plugins/royuan-keyboard`](plugins/royuan-keyboard) | 樂源 Royuan 鍵盤：POJUN / Epomaker TH80 Pro（`3151:4010` 有線、`3151:4011` 接收器）— 尚未在硬體上驗證 | 內建燈效＋整把鍵盤單色（不支援逐鍵、不支援軟體燈效） |
| [`plugins/asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | 華碩 TUF GAMING LC III 360 ARGB LCD 水冷（`0b05:1c7b`） | 320×320 HID LCD 螢幕 |
| [`plugins/keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK 鍵盤（`3434:*`，VIA Keychron RGB） | 逐鍵 RGB 燈效與硬體內建燈效 |
| 內建 `zerorgb-ram` | DDR4 / DDR5 記憶體 SMBus（ENE / Kingston / Corsair） | 記憶體 RGB 燈效（需啟用 [PawnIO](docs/pawnio-and-ram.md)） |
| [`examples/plugins`](examples/plugins) | 虛擬燈條、風扇與雙 LCD 演示裝置 | 免硬體全端測試（`ZERORGB_DEMO=1`） |

> [!TIP]
> 放到 `%APPDATA%\zerorgb\plugins` 的使用者外掛會自動覆蓋同 ID 的內建外掛，無需重新編譯主程式。詳見 [`docs/plugin-api.md`](docs/plugin-api.md)。

---

## 下載安裝

前往 **[GitHub Releases](https://github.com/sao-coding/zerorgb/releases)** 下載最新 Windows x64 版本：

| 發行檔案 | 內容物 | 適用情境 |
|---|---|---|
| `zerorgb-*-setup.exe` | Windows NSIS 安裝包 | 一般桌面安裝 |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe`（桌面端）＋ `zerorgb.exe`（CLI）＋ `plugins/` | 免安裝可攜版 |
| `zerorgb-*-windows-x64-cli.zip` | 獨立 `zerorgb.exe` CLI 用戶端 | 指令碼 / 無頭自動化控制 |

> [!IMPORTANT]
> **只有控制主機板記憶體（RAM）RGB 時才需要 PawnIO 與系統管理員權限。**
> 所有 USB、HID 與顯示卡裝置皆於使用者模式運作，**不需安裝 PawnIO**、**不需管理員權限**。
> 若需控制記憶體燈效，請參閱 [`docs/pawnio-and-ram.md`](docs/pawnio-and-ram.md) 了解 PawnIO 安裝、免 UAC 開機自啟設定與停用探測參數（`ZERORGB_SMBUS_RAM=0`）。

---

## CLI 快速參考

`zerorgb.exe` 透過具名管道 `\\.\pipe\zerorgb` 與執行中的系統匣主程式通訊：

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

## 文件導覽

| 分類 | 文件 |
|---|---|
| **外掛與協議** | [外掛 API 參考](docs/plugin-api.md) · [協議逆向筆記](docs/protocols) · [GPU ENE 探測工具](docs/hardware/gpu-ene-probe.md) |
| **螢幕與感測器** | [系統感測器與 LCD 即時顯示](docs/sensors-and-displays.md) · [多國語系在地化 (i18n)](docs/i18n.md) |
| **外部整合** | [原生 HTTP + WebSocket API](docs/api.md) · [MQTT 裝置串接](docs/mqtt.md) · [OpenRGB 相容伺服器](docs/openrgb.md) · [Home Assistant 整合](integrations/home-assistant/README.md) |
| **記憶體與權限** | [PawnIO 與記憶體 RGB 權限說明](docs/pawnio-and-ram.md) |
| **參與貢獻** | [貢獻與發版流程](CONTRIBUTING.md) · [安全政策](SECURITY.md) |

---

## 本地開發與專案架構

環境需求：**Rust（stable 1.85+）**、**Node.js 20+**、**WebView2 執行階段**（Windows 10/11 已內建）。

```powershell
# 使用虛擬演示裝置啟動完整介面（不需實體硬體）
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\examples\plugins"
cd apps/zerorgb; npm install; npx tauri dev

# 執行單元測試與外掛黃金封包驗證
cargo test --workspace --lib --bins
bash tools/check-plugins.sh
```

<details>
<summary><b>儲存庫結構一覽（13 個 Rust Crates + Tauri 桌面端 + HACS 整合）</b></summary>

| 路徑 | 職責說明 |
|---|---|
| `crates/zerorgb-core` | 裝置與能力模型、傳輸與驅動契約（無 IO 依賴） |
| `crates/zerorgb-api` | 控制平面：指令、查詢、事件與線協議格式 |
| `crates/zerorgb-display` | 螢幕繪製與編碼（`tiny-skia` + `ab_glyph` 360° 儀表與面板、SIMD `jpeg-encoder`） |
| `crates/zerorgb-engine` | 燈效引擎與含安全保護的風扇曲線計算 |
| `crates/zerorgb-transport` | HID（`hidapi`）、USB Bulk（`nusb`）、GPU I2C（`NvAPI`）、SMBus（`PawnIO`）與虛擬後端 |
| `crates/zerorgb-ram` | 內建 SMBus 記憶體燈效驅動（ENE / Kingston / Corsair） |
| `crates/zerorgb-plugin-host` | 沙盒化 Luau 外掛載入器與 `plugin_run` 測試框架 |
| `crates/zerorgb-runtime` | 裝置註冊表、`SensorHub`（Win32 / NVML / HWiNFO SM2）、螢幕播放排程與睡眠復原 |
| `crates/zerorgb-pipe` | Windows 具名管道伺服器（`\\.\pipe\zerorgb`） |
| `crates/zerorgb-http` | 原生 HTTP + WebSocket API 伺服器（`zerorgb-http`） |
| `crates/zerorgb-mqtt` | 外部 MQTT Broker 裝置轉接器（`mqtt_light`） |
| `crates/zerorgb-openrgb` | OpenRGB 相容 SDK 伺服器 |
| `crates/zerorgb-nvapi-i2c` | NvAPI GPU I2C 封裝 |
| `apps/zerorgb` | Tauri v2 桌面應用（`zerorgb-app.exe` — 系統匣、`WM_POWERBROADCAST`、React + shadcn UI） |
| `apps/zerorgb-cli` | `zerorgb.exe` 命令列用戶端 |
| `integrations/home-assistant` | Home Assistant HACS 自訂整合 |
| `plugins/` 與 `examples/plugins/` | 官方內建硬體外掛與虛擬演示外掛 |

</details>

---

## 開源授權

`zerorgb` 採用 [GNU Affero General Public License v3.0 or later](LICENSE)（`AGPL-3.0-or-later`）授權開源。

由於本授權條款相容 GPL，來自 GPL-2.0-or-later 專案（例如 OpenRGB）的程式碼與協議知識可在保留原始版權聲明及於元件 `NOTICE` / `protocol_provenance` 中標註出處的前提下進行移植；GPL-2.0-only 程式碼與 AGPL-3.0 **不相容**，嚴禁複製。內建外掛同樣採用 `AGPL-3.0-or-later`；若納入寬鬆授權（如 `MIT`）的程式碼，原始聲明保留於該外掛的 `NOTICE`。

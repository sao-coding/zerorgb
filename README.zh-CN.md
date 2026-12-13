<div align="center">
  <img src="apps/zerorgb/logo.svg" alt="zerorgb logo" width="84" height="84" />
  <h1>zerorgb</h1>
  <p>
    <strong>约 5 MB 后台待机内存 · 沙盒化 Luau 硬件插件 · 轻量无捆绑的 Windows RGB、风扇与 LCD 控制中心</strong>
  </p>
  <p>
    <a href="#界面截图">界面截图</a> •
    <a href="#为什么选择-zerorgb">为什么选择 zerorgb</a> •
    <a href="#支持硬件">支持硬件</a> •
    <a href="#下载安装">下载安装</a> •
    <a href="#文档导航">文档导航</a>
  </p>
  <p>
    <a href="README.md">English</a> | <strong>简体中文</strong> | <a href="README.zh-TW.md">繁體中文</a>
  </p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

---

**zerorgb** 是基于 Rust 编写的轻量级开源方案，旨在替代臃肿的厂商控制套件（如 Armoury Crate、L-Connect 3）。关闭主窗口后自动销毁 WebView，仅保留约 **5 MB** 的系统托盘进程持续驱动灯效、风扇曲线与 LCD 实时仪表盘，并在 Windows 睡眠唤醒后自动恢复状态。

> [!NOTE]
> **v0.1（积极开发中）** — 下方所有官方内置硬件插件均已通过实机验证，并内置主板内存 SMBus 灯效及免硬件虚拟演示模式（`ZERORGB_DEMO=1`）。

---

## 界面截图

<table>
  <tr>
    <td align="center" width="33%">
      <img src="docs/images/ui-lighting.png" alt="灯效控制" />
      <br /><sub><b>灯效控制</b> — 单设备与全局同步特效</sub>
    </td>
    <td align="center" width="33%">
      <img src="docs/images/ui-displays.png" alt="LCD 实时仪表盘预览" />
      <br /><sub><b>LCD 实时显示</b> — 360° 矢量仪表与信息面板</sub>
    </td>
    <td align="center" width="33%">
      <img src="docs/images/ui-fans.png" alt="风扇控制" />
      <br /><sub><b>风扇控制</b> — 温控曲线、失联保护与实时转速</sub>
    </td>
  </tr>
</table>

---

## 为什么选择 zerorgb

`zerorgb` 并非要与开源生态割裂——它甚至内置了 [OpenRGB SDK 兼容服务端](docs/openrgb.md)。以下是它在 Windows 场景下与 **OpenRGB** 的主要差异：

| | **zerorgb** | **OpenRGB** |
|---|---|---|
| **控制范围** | **RGB 灯效 + 风扇曲线 + LCD 实时屏幕**（360° 仪表、面板、图片） | 仅 **RGB 灯效** |
| **硬件扩展** | **沙盒化 Luau 插件**（放入 `plugin.toml` + 脚本即可，无需重编译） | 需以 C++ 编写并重新编译主程序 |
| **后台待机内存** | **约 5 MB** 托盘进程（关闭窗口即释放 WebView） | Qt 桌面进程 |
| **风扇安全保护** | 宿主机强制最低转速钳制与传感器超时保护 | — |
| **睡眠 / 唤醒** | 监听 `WM_POWERBROADCAST` 释放句柄并自动恢复 | 依设备而异 / 常需手动重套 |
| **生态与集成** | 内置 **OpenRGB SDK 服务端**、CLI、HTTP + WS API、MQTT、Home Assistant | OpenRGB SDK |

---

## 支持硬件

| 插件 / 模块 | 硬件设备 | 支持能力 |
|---|---|---|
| [`plugins/lianli-wireless`](plugins/lianli-wireless) | 联力无线 TX/RX 接收器、TL V2 / SL V3 LCD 风扇 | RGB 灯效、风扇调速、RPM 转速读取、400×400 LCD |
| [`plugins/lianli-universal-screen`](plugins/lianli-universal-screen) | 联力 8.8 寸通用副屏（`1cbe:a088` / `0416:8050`） | 480×1920 宽屏 LCD + 60 颗灯珠环形灯带 |
| [`plugins/asus-aura`](plugins/asus-aura) | 华硕 Aura USB 主板 | 多区域 RGB 灯效（净室协议规范） |
| [`plugins/asus-ene-gpu`](plugins/asus-ene-gpu) | 华硕显卡（NVIDIA GPU I2C ENE 控制器） | 显卡 RGB 灯效（净室协议规范） |
| [`plugins/royuan-keyboard`](plugins/royuan-keyboard) | 乐源 Royuan 键盘：POJUN / Epomaker TH80 Pro（`3151:4010` 有线、`3151:4011` 接收器）— 尚未在硬件上验证 | 内置灯效 + 整把键盘单色（不支持逐键、不支持软件灯效） |
| [`plugins/asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | 华硕 TUF GAMING LC III 360 ARGB LCD 水冷（`0b05:1c7b`） | 320×320 HID LCD 屏幕 |
| [`plugins/keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK 键盘（`3434:*`，VIA Keychron RGB） | 逐键 RGB 灯效与硬件内置灯效 |
| 内置 `zerorgb-ram` | DDR4 / DDR5 内存 SMBus（ENE / Kingston / Corsair） | 内存 RGB 灯效（需启用 [PawnIO](docs/pawnio-and-ram.md)） |
| [`examples/plugins`](examples/plugins) | 虚拟灯带、风扇与双 LCD 演示设备 | 无硬件全栈测试（`ZERORGB_DEMO=1`） |

> [!TIP]
> 放到 `%APPDATA%\zerorgb\plugins` 的用户插件会自动覆盖同 ID 的内置插件，无需重新编译主程序。详见 [`docs/plugin-api.md`](docs/plugin-api.md)。

---

## 下载安装

前往 **[GitHub Releases](https://github.com/sao-coding/zerorgb/releases)** 下载最新 Windows x64 版本：

| 安装包 | 包含内容 | 适用场景 |
|---|---|---|
| `zerorgb-*-setup.exe` | Windows NSIS 安装包 | 标准桌面安装 |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe`（桌面端）+ `zerorgb.exe`（CLI）+ `plugins/` | 免安装便携版 |
| `zerorgb-*-windows-x64-cli.zip` | 独立 `zerorgb.exe` CLI 客户端 | 无头脚本 / 命令行控制 |

> [!IMPORTANT]
> **仅控制主板内存（RAM）RGB 时才需要 PawnIO 与管理员权限。**
> 所有 USB、HID 与显卡设备均在用户态运行，**无需 PawnIO**、**无需管理员权限**。
> 如需控制内存灯效，请参阅 [`docs/pawnio-and-ram.md`](docs/pawnio-and-ram.md) 了解 PawnIO 安装、免 UAC 开机自启配置与禁用探测参数（`ZERORGB_SMBUS_RAM=0`）。

---

## CLI 快速参考

`zerorgb.exe` 通过命名管道 `\\.\pipe\zerorgb` 与运行中的托盘主程序通信：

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

## 文档导航

| 分类 | 文档 |
|---|---|
| **插件与协议** | [插件 API 参考](docs/plugin-api.md) · [协议逆向笔记](docs/protocols) · [GPU ENE 探测工具](docs/hardware/gpu-ene-probe.md) |
| **屏幕与传感器** | [系统传感器与 LCD 实时显示](docs/sensors-and-displays.md) · [国际化本地化 (i18n)](docs/i18n.md) |
| **外部集成** | [原生 HTTP + WebSocket API](docs/api.md) · [MQTT 设备接入](docs/mqtt.md) · [OpenRGB 兼容服务端](docs/openrgb.md) · [Home Assistant 集成](integrations/home-assistant/README.md) |
| **内存与权限** | [PawnIO 与内存 RGB 权限说明](docs/pawnio-and-ram.md) |
| **参与贡献** | [贡献与发版流程](CONTRIBUTING.md) · [安全策略](SECURITY.md) |

---

## 本地开发与项目结构

环境需求：**Rust（stable 1.85+）**、**Node.js 20+**、**WebView2 运行时**（Windows 10/11 已预装）。

```powershell
# 使用虚拟演示设备启动完整界面（无需真实硬件）
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\examples\plugins"
cd apps/zerorgb; npm install; npx tauri dev

# 运行单元测试与插件黄金封包校验
cargo test --workspace --lib --bins
bash tools/check-plugins.sh
```

<details>
<summary><b>仓库结构一览（13 个 Rust Crates + Tauri 桌面端 + HACS 集成）</b></summary>

| 路径 | 职责说明 |
|---|---|
| `crates/zerorgb-core` | 设备与能力模型、传输与驱动契约（无 IO 依赖） |
| `crates/zerorgb-api` | 控制平面：命令、查询、事件与线协议格式 |
| `crates/zerorgb-display` | 屏幕渲染与编码（`tiny-skia` + `ab_glyph` 360° 仪表与面板、SIMD `jpeg-encoder`） |
| `crates/zerorgb-engine` | 灯效引擎与带安全保护的风扇曲线求值 |
| `crates/zerorgb-transport` | HID（`hidapi`）、USB Bulk（`nusb`）、GPU I2C（`NvAPI`）、SMBus（`PawnIO`）与虚拟后端 |
| `crates/zerorgb-ram` | 内置 SMBus 内存灯效驱动（ENE / Kingston / Corsair） |
| `crates/zerorgb-plugin-host` | 沙盒化 Luau 插件加载器与 `plugin_run` 测试框架 |
| `crates/zerorgb-runtime` | 设备注册表、`SensorHub`（Win32 / NVML / HWiNFO SM2）、屏幕播放调度与睡眠恢复 |
| `crates/zerorgb-pipe` | Windows 命名管道服务端（`\\.\pipe\zerorgb`） |
| `crates/zerorgb-http` | 原生 HTTP + WebSocket API 服务端（`zerorgb-http`） |
| `crates/zerorgb-mqtt` | 外部 MQTT Broker 设备适配器（`mqtt_light`） |
| `crates/zerorgb-openrgb` | OpenRGB 兼容 SDK 服务端 |
| `crates/zerorgb-nvapi-i2c` | NvAPI GPU I2C 封装 |
| `apps/zerorgb` | Tauri v2 桌面应用（`zerorgb-app.exe` — 托盘、`WM_POWERBROADCAST`、React + shadcn UI） |
| `apps/zerorgb-cli` | `zerorgb.exe` 命令行客户端 |
| `integrations/home-assistant` | Home Assistant HACS 自定义集成 |
| `plugins/` 与 `examples/plugins/` | 官方内置硬件插件与虚拟演示插件 |

</details>

---

## 开源协议

`zerorgb` 采用 [GNU Affero General Public License v3.0 or later](LICENSE)（`AGPL-3.0-or-later`）开源。

由于本协议兼容 GPL，来自 GPL-2.0-or-later 项目（如 OpenRGB）的代码与协议知识可在保留原始版权声明及在组件 `NOTICE` / `protocol_provenance` 中注明来源的前提下进行移植；GPL-2.0-only 代码与 AGPL-3.0 **不兼容**，严禁复制。内置插件同样采用 `AGPL-3.0-or-later`；若纳入宽松协议（如 `MIT`）的代码，原始声明保留于该插件的 `NOTICE`。

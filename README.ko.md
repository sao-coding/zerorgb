<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>가벼운 Windows용 RGB 조명 제어 도구로, 일부 장치에서는 팬과 LCD도 지원합니다. 하드웨어 지원은 샌드박스화된 Luau 플러그인으로 작성됩니다.</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <a href="README.ru.md">Русский</a> | <strong>한국어</strong> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

zerorgb는 조명 제어에 초점을 맞추고 있습니다. 제어할 수 있는 장치는 플러그인에 따라 달라지며, 현재 지원하는 장치는 아래 목록에서 확인할 수 있습니다. 창을 닫으면 WebView가 해제되어 약 25 MB의 트레이 프로세스만 남고(LCD 화면이 작동 중일 때는 조금 더 사용), 조명·팬 곡선·LCD 게이지를 계속 유지하며 절전 모드 해제 후에도 상태를 복원합니다.

<p align="center"><img src="docs/images/demo.gif" alt="효과 전환, 장치별 설정 및 LCD 디자이너" width="100%" /></p>

## 설치

[Releases](https://github.com/sao-coding/zerorgb/releases)에서 다운로드하세요:

| 파일 | 설명 |
|---|---|
| `zerorgb-*-setup.exe` | 설치 프로그램 |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (백그라운드 서비스, 트레이, CLI) |
| `zerorgb-*-windows-x64-cli.zip` | `zerorgb.exe`만 포함 |

RAM RGB, CPU 온도 및 메인보드 팬 속도를 제외한 기능에는 관리자 권한이나 별도 드라이버가 필요하지 않습니다(해당 기능에는 PawnIO와 관리자 권한 필요, [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md) 참고). 사용자 지정 LCD 화면, HTML 위젯 및 디자인 공유는 [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md))와 [docs/widgets-contributing.md](docs/widgets-contributing.md)를 참고하세요.

## 기능

### LCD 화면 디자이너

팬, 쿨러 및 케이스 화면에 게이지, 텍스트, 이미지 및 HTML 위젯을 배치할 수 있습니다.

<img src="docs/images/ui-displays.png" alt="LCD 화면 디자이너" width="100%" />

### 키보드 키별 조명

지원되는 키보드에서 개별 키마다 색상을 지정할 수 있습니다.

<img src="docs/images/ui-perkey.png" alt="키보드 키별 조명" width="100%" />

### 플러그인 스토어

앱 내부에서 하드웨어 및 효과 플러그인을 설치할 수 있으며, 감지된 장치에 맞는 플러그인을 추천합니다.

<img src="docs/images/ui-store.png" alt="플러그인 스토어" width="100%" />

### Home Assistant 및 MQTT

ESP32, Tasmota, WLED용 내장 MQTT 브로커, MQTT 조명 자동 검색, 그리고 [`integrations/home-assistant`](integrations/home-assistant)의 Home Assistant 연동을 제공합니다. [docs/mqtt.md](docs/mqtt.md)를 참고하세요.

<img src="docs/images/ui-mqtt.png" alt="Home Assistant 및 MQTT" width="100%" />

### HTTP API

스크립트와 다른 앱을 위한 토큰 기반 HTTP 및 WebSocket API로, LAN 액세스를 켜지 않으면 로컬에서만 동작합니다. OpenRGB SDK 호환 서버도 제공합니다. [docs/api.md](docs/api.md) 및 [docs/openrgb.md](docs/openrgb.md)를 참고하세요.

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### 자동화

특정 앱이 포그라운드에 있을 때 프로필을 전환하고, 디스플레이가 절전 모드로 들어가면 조명을 끕니다.

<img src="docs/images/ui-automation.png" alt="자동화" width="100%" />

### CLI

`zerorgb.exe`로 실행 중인 앱의 조명, 팬, 화면, 센서를 제어할 수 있습니다. [CLI](#cli)를 참고하세요.

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## 효과

오디오 반응형 효과와 화면 동기화(ScreenMirror)를 포함한 55개의 내장 효과를 제공합니다. 오디오 및 화면 캡처는 해당 효과를 사용 중일 때만 실행됩니다. 효과 역시 Luau 스크립트로 작성되어 직접 추가할 수 있습니다: [docs/effect-plugins.md](docs/effect-plugins.md) 및 [docs/signals.md](docs/signals.md)를 참고하세요.

## 지원 하드웨어

| 플러그인 | 하드웨어 | 기능 |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Lian Li 무선 TX/RX, TL V2 / SL V3 LCD 팬 | 조명, 팬 곡선, RPM, 400×400 LCD |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB(유선), SL120 / SL V2 팬 | 조명, 하드웨어 효과 |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | 480×1920 LCD, 60-LED 링 |
| [`asus-aura`](plugins/asus-aura) | ASUS Aura USB 메인보드 | 다중 영역 조명 |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Gigabyte RGB Fusion 2 USB 메인보드 (IT8297 / IT5702) | 다중 영역 조명, D_LED 헤더 개별 LED, 하드웨어 효과 |
| [`msi-mysticlight`](plugins/msi-mysticlight) | MSI Mystic Light USB 메인보드 (JRGB / JRAINBOW 헤더) | 다중 영역 조명, 하드웨어 효과 |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | ASUS 그래픽 카드 (GPU I2C 기반 ENE) | 조명 |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | 320×320 LCD |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | LIGHTSPEED 수신기 연결 로지텍 키별 조명 키보드 (PRO X TKL, G915 TKL ...) | 키별 조명 |
| [`keychron-qmk`](plugins/keychron-qmk) | Keychron QMK/ZMK 키보드 | 키별 조명, 하드웨어 효과 |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Royuan 키보드 (POJUN PK02, Epomaker TH80 Pro), 유선 및 2.4G | 하드웨어 효과, 키별 조명 |
| [`skydimo-serial`](plugins/skydimo-serial) | Skydimo USB 직렬 모니터 백라이트 스트립 | 조명 |
| 내장 `zerorgb-ram` | DDR4/DDR5 RAM (ENE / Kingston / Corsair) | 조명, PawnIO 필요 |

앱 자체에는 플러그인이 포함되어 있지 않으므로, 플러그인 스토어(플러그인 → 스토어)에서 설치하세요(감지된 장치에 필요한 플러그인을 추천합니다). 플러그인은 `%APPDATA%\zerorgb\plugins`에 설치되며, 수동 설치를 위해 exe 옆의 `plugins` 폴더도 함께 불러옵니다. 플러그인 작성법은 [docs/plugin-api.md](docs/plugin-api.md)를 참고하세요.

## CLI

`zerorgb.exe`는 `\\.\pipe\zerorgb`를 통해 실행 중인 앱과 통신합니다:

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## 개발

### 1. 사전 요구 사항

- Windows 10/11 x64
- rustup으로 설치한 [Rust](https://rustup.rs/). `rust-toolchain.toml`이 MSVC 대상의 stable 툴체인을 선택합니다.
- "C++를 사용한 데스크톱 개발" 워크로드가 포함된 Visual Studio Build Tools. Windows에서 Rust 링크에 필요합니다.
- Node.js 20+
- Git Bash (`tools/check-plugins.sh` 실행 시에만 필요)

### 2. 앱 실행

모든 명령은 저장소 루트의 PowerShell에서 실행합니다.

```powershell
cd apps/zerorgb
npm install
cd ../..

# 이 저장소의 플러그인을 불러옵니다. 설정하지 않으면 개발 빌드는 exe 옆(target\debug)과
# %APPDATA%만 탐색하므로 플러그인을 찾지 못합니다.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev`는 `localhost:5173`에서 Vite를 시작한 뒤 앱을 빌드하여 실행합니다. 첫 빌드는 몇 분 정도 걸립니다. 프론트엔드 수정은 핫 리로드되며, Rust 수정 시 앱을 다시 빌드합니다.

한 번에 하나의 인스턴스만 실행할 수 있습니다. 설치된 zerorgb가 있다면 트레이에서 먼저 종료하세요.

### 하드웨어가 없다면?

가상 장치(LED 스트립 1개, 팬 1개, LCD 2개)를 추가하세요:

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### 기타 환경 변수

| 변수 | 효과 |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | 추가 플러그인 폴더 (`;`로 구분) |
| `ZERORGB_DEMO=1` | 가상 데모 장치 활성화 |
| `ZERORGB_SMBUS_RAM=0` | RAM SMBus 스캔 건너뛰기 |
| `ZERORGB_GPU_I2C=0` | GPU I2C 스캔 건너뛰기 |

### 3. 소스에서 CLI 실행

앱이 실행 중인 상태에서:

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. 검사 (CI와 동일)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

플러그인을 수정했다면 해당 플러그인의 `plugin.toml`에서 `version`을 올려야 하며, 그렇지 않으면 CI가 실패합니다.

### 5. 릴리스 빌드

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

`plugins/`를 exe 옆에 복사하거나 `ZERORGB_PLUGIN_DIRS`를 설정하세요.

### 저장소 구조

| 경로 | 내용 |
|---|---|
| `apps/zerorgb` | Tauri 2 앱: `src/`의 React UI, `src-tauri/`의 Rust |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | 장치 모델 및 드라이버 계약 |
| `crates/zerorgb-runtime` | 장치 레지스트리, 센서, 절전/복귀 |
| `crates/zerorgb-plugin-host` | Luau 플러그인 샌드박스 및 테스트 도구 |
| `crates/zerorgb-transport` | HID, USB, GPU I2C, SMBus |
| `crates/zerorgb-engine` | 조명 효과 및 팬 곡선 |
| `crates/zerorgb-display` | LCD 렌더링 |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | 제어 API 및 연동 |
| `plugins/` | 내장 하드웨어 플러그인 |
| `widgets/` | 내장 및 스토어 HTML 위젯 |
| `designs/` | 내장 및 스토어 화면 디자인 |
| `examples/plugins/` | 가상 데모 장치 |

더 보기: [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [OpenRGB 서버](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [센서 및 디스플레이](docs/sensors-and-displays.md) · [효과 플러그인](docs/effect-plugins.md) · [신호](docs/signals.md) · [플러그인 스토어](docs/plugin-store.md)

## 감사의 말

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): 여러 플러그인의 장치 프로토콜이 이 프로젝트에서 포팅되었습니다

[LinuxDo](https://linux.do/) 커뮤니티의 지원에 감사드립니다.

## 라이선스

`plugins/`의 모든 플러그인을 포함한 전체 저장소는 [AGPL-3.0-or-later](LICENSE) 라이선스를 따릅니다.

일부 플러그인은 MIT 라이선스의 lian-li-linux 등 다른 프로젝트의 프로토콜 지식을 포팅했습니다. 해당 코드의 원본 저작권 고지는 각 플러그인의 `NOTICE` 파일에 보관되어 있습니다.

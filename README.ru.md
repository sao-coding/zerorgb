<div align="center">
  <img src="docs/images/hero.png" alt="zerorgb" width="100%" />
  <p><strong>Лёгкое управление RGB-подсветкой для Windows, а также вентиляторами и ЖК-экранами на поддерживаемых устройствах. Поддержка оборудования реализована в виде изолированных плагинов на Luau.</strong></p>
  <p><a href="README.md">English</a> | <a href="README.zh-TW.md">繁體中文</a> | <a href="README.zh-CN.md">简体中文</a> | <strong>Русский</strong> | <a href="README.ko.md">한국어</a> | <a href="README.de.md">Deutsch</a> | <a href="README.pt-BR.md">Português (Brasil)</a> | <a href="README.es.md">Español</a> | <a href="README.fr.md">Français</a> | <a href="README.pl.md">Polski</a></p>
  <p>
    <a href="https://github.com/sao-coding/zerorgb/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/sao-coding/zerorgb/ci.yml?branch=main&style=flat-square&label=CI" alt="CI" /></a>
    <a href="https://github.com/sao-coding/zerorgb/releases"><img src="https://img.shields.io/github/v/release/sao-coding/zerorgb?include_prereleases&style=flat-square&color=blue" alt="Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-orange?style=flat-square" alt="License" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078D6?style=flat-square&logo=windows" alt="Windows 10/11 x64" />
  </p>
</div>

В основе zerorgb лежит управление подсветкой; перечень поддерживаемых устройств зависит от установленных плагинов (доступные на сегодня перечислены ниже). При закрытии окна WebView уничтожается, а в трее остаётся лишь процесс объёмом около 25 МБ (чуть больше, пока работают ЖК-экраны), который продолжает управлять подсветкой, кривыми вентиляторов и датчиками на ЖК-экранах и восстанавливает их после выхода из спящего режима.

<p align="center"><img src="docs/images/demo.gif" alt="Переключение эффектов, настройки отдельных устройств и редактор ЖК-экранов" width="100%" /></p>

## Установка

Скачайте со страницы [Releases](https://github.com/sao-coding/zerorgb/releases):

| Файл | Назначение |
|---|---|
| `zerorgb-*-setup.exe` | Установщик |
| `zerorgb-*-windows-x64-portable.zip` | `zerorgb-app.exe` (GUI) + `zerorgb.exe` (фоновая служба, трей и CLI) |
| `zerorgb-*-windows-x64-cli.zip` | Только `zerorgb.exe` |

Права администратора и драйверы не требуются — за исключением RGB-подсветки ОЗУ, температуры ЦП и оборотов вентиляторов материнской платы, которым нужны PawnIO и запуск от имени администратора. Подробнее см. [docs/pawnio-and-ram.md](docs/pawnio-and-ram.md). О создании пользовательских экранов, HTML-виджетах и публикации макетов читайте в [docs/widgets.md](docs/widgets.md) ([繁體中文](docs/widgets.zh-TW.md)) и [docs/widgets-contributing.md](docs/widgets-contributing.md).

## Возможности

### Конструктор ЖК-экранов

Размещайте шкалы, текст, изображения и HTML-виджеты на экранах вентиляторов, СЖО и корпусов.

<img src="docs/images/ui-displays.png" alt="Конструктор ЖК-экранов" width="100%" />

### Поклавишная подсветка клавиатуры

Настраивайте цвет каждой отдельной клавиши на поддерживаемых клавиатурах.

<img src="docs/images/ui-perkey.png" alt="Поклавишная подсветка клавиатуры" width="100%" />

### Магазин плагинов

Устанавливайте плагины оборудования и эффектов прямо из приложения; оно само рекомендует нужные для обнаруженных устройств.

<img src="docs/images/ui-store.png" alt="Магазин плагинов" width="100%" />

### Home Assistant и MQTT

Встроенный брокер MQTT для ESP32, Tasmota и WLED, автообнаружение MQTT-светильников и интеграция Home Assistant в [`integrations/home-assistant`](integrations/home-assistant). См. [docs/mqtt.md](docs/mqtt.md).

<img src="docs/images/ui-mqtt.png" alt="Home Assistant и MQTT" width="100%" />

### HTTP API

API по HTTP и WebSocket для скриптов и сторонних приложений с токеном доступа — работает только локально, если не включён доступ из локальной сети. Также доступен сервер, совместимый с OpenRGB SDK. См. [docs/api.md](docs/api.md) и [docs/openrgb.md](docs/openrgb.md).

<img src="docs/images/ui-api.png" alt="HTTP API" width="100%" />

### Автоматизация

Переключайте профили при выходе выбранного приложения на передний план и выключайте подсветку при засыпании экрана.

<img src="docs/images/ui-automation.png" alt="Автоматизация" width="100%" />

### CLI

Утилита `zerorgb.exe` управляет запущенным приложением: подсветкой, вентиляторами, экранами и датчиками. См. раздел [CLI](#cli).

<img src="docs/images/ui-cli.png" alt="CLI" width="100%" />

## Эффекты

55 встроенных эффектов, включая аудиореактивные и синхронизацию с экраном (ScreenMirror). Захват звука и экрана работает только пока активен использующий их эффект. Эффекты тоже представляют собой скрипты Luau, поэтому вы можете добавлять собственные: см. [docs/effect-plugins.md](docs/effect-plugins.md) и [docs/signals.md](docs/signals.md).

## Поддерживаемое оборудование

| Плагин | Оборудование | Возможности |
|---|---|---|
| [`lianli-wireless`](plugins/lianli-wireless) | Беспроводной передатчик/приёмник Lian Li, вентиляторы TL V2 / SL V3 LCD | Подсветка, кривые вентиляторов, RPM, ЖК-экран 400×400 |
| [`lianli-uni-hub`](plugins/lianli-uni-hub) | Lian Li UNI HUB (проводной), вентиляторы SL120 / SL V2 | Подсветка, аппаратные эффекты |
| [`lianli-universal-screen`](plugins/lianli-universal-screen) | Lian Li Universal Screen 8.8" | ЖК-экран 480×1920, кольцо из 60 светодиодов |
| [`asus-aura`](plugins/asus-aura) | Материнские платы ASUS Aura с USB-контроллером | Многозонная подсветка |
| [`gigabyte-fusion2-usb`](plugins/gigabyte-fusion2-usb) | Материнские платы Gigabyte RGB Fusion 2 USB (IT8297 / IT5702) | Многозонная подсветка, попиксельные разъёмы D_LED, аппаратные эффекты |
| [`msi-mysticlight`](plugins/msi-mysticlight) | Материнские платы MSI Mystic Light USB (разъёмы JRGB / JRAINBOW) | Многозонная подсветка, аппаратные эффекты |
| [`asus-ene-gpu`](plugins/asus-ene-gpu) | Видеокарты ASUS (ENE через GPU I2C) | Подсветка |
| [`asus-tuf-lc3-lcd`](plugins/asus-tuf-lc3-lcd) | ASUS TUF GAMING LC III 360 ARGB LCD | ЖК-экран 320×320 |
| [`logitech-hidpp20-perkey`](plugins/logitech-hidpp20-perkey) | Клавиатуры Logitech с поклавишной подсветкой через приёмник LIGHTSPEED (PRO X TKL, G915 TKL ...) | Поклавишная подсветка |
| [`keychron-qmk`](plugins/keychron-qmk) | Клавиатуры Keychron QMK/ZMK | Поклавишная подсветка, аппаратные эффекты |
| [`royuan-keyboard`](plugins/royuan-keyboard) | Клавиатуры Royuan (POJUN PK02, Epomaker TH80 Pro), по проводу и 2.4G | Аппаратные эффекты, поклавишная подсветка |
| [`skydimo-serial`](plugins/skydimo-serial) | Светодиодные ленты подсветки монитора Skydimo (USB-serial) | Подсветка |
| встроенный `zerorgb-ram` | Модули памяти DDR4/DDR5 (ENE / Kingston / Corsair) | Подсветка, требуется PawnIO |

Само приложение поставляется без плагинов: установите нужные из магазина плагинов (Плагины → Магазин), который рекомендует подходящие для обнаруженных устройств. Они сохраняются в `%APPDATA%\zerorgb\plugins`; папка `plugins` рядом с исполняемым файлом также загружается для ручной установки. О разработке плагинов см. [docs/plugin-api.md](docs/plugin-api.md).

## CLI

`zerorgb.exe` общается с запущенным приложением через `\\.\pipe\zerorgb`:

```powershell
zerorgb devices
zerorgb light set all --effect rainbow_wave --speed 70
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU
```

## Разработка

### 1. Предварительные требования

- Windows 10/11 x64
- [Rust](https://rustup.rs/) через rustup. `rust-toolchain.toml` выбирает ветку stable с целевой платформой MSVC.
- Visual Studio Build Tools с рабочей нагрузкой «Разработка классических приложений на C++» (нужно для компоновки Rust в Windows).
- Node.js 20+
- Git Bash — только для запуска `tools/check-plugins.sh`

### 2. Запуск приложения

Все команды выполняются из корня репозитория в PowerShell.

```powershell
cd apps/zerorgb
npm install
cd ../..

# Загрузить плагины из этого репозитория. Без этой переменной сборка для разработки
# не найдёт плагины, так как ищет их только рядом с exe (target\debug) и в %APPDATA%.
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins"

cd apps/zerorgb
npx tauri dev
```

`npx tauri dev` запускает Vite на `localhost:5173`, затем собирает и открывает приложение. Первая сборка занимает несколько минут. Изменения во фронтенде применяются горячей перезагрузкой; изменения в Rust пересобирают приложение.

Одновременно может работать только один экземпляр приложения. Сначала закройте установленный zerorgb из системного трея.

### Нет оборудования?

Добавьте виртуальные устройства (светодиодную ленту, вентилятор и два ЖК-экрана):

```powershell
$env:ZERORGB_DEMO = "1"
$env:ZERORGB_PLUGIN_DIRS = "$PWD\plugins;$PWD\examples\plugins"
```

### Другие переменные среды

| Переменная | Эффект |
|---|---|
| `ZERORGB_PLUGIN_DIRS` | Дополнительные папки плагинов, разделённые `;` |
| `ZERORGB_DEMO=1` | Включить виртуальные демо-устройства |
| `ZERORGB_SMBUS_RAM=0` | Пропустить сканирование ОЗУ по SMBus |
| `ZERORGB_GPU_I2C=0` | Пропустить сканирование GPU I2C |

### 3. Запуск CLI из исходного кода

При запущенном приложении:

```powershell
cargo run -p zerorgb-cli -- devices
```

### 4. Проверки (как в CI)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/zerorgb; npm run check; cd ../..
bash tools/check-plugins.sh
```

Если вы изменили плагин, увеличьте `version` в его `plugin.toml`, иначе CI завершится ошибкой.

### 5. Релизная сборка

```powershell
cd apps/zerorgb
npx tauri build --no-bundle   # target\release\zerorgb-app.exe
```

Скопируйте `plugins/` рядом с исполняемым файлом или задайте `ZERORGB_PLUGIN_DIRS`.

### Структура репозитория

| Путь | Содержимое |
|---|---|
| `apps/zerorgb` | Приложение Tauri 2: React UI в `src/`, Rust в `src-tauri/` |
| `apps/zerorgb-cli` | CLI |
| `crates/zerorgb-core` | Модель устройств и контракты драйверов |
| `crates/zerorgb-runtime` | Реестр устройств, датчики, сон/пробуждение |
| `crates/zerorgb-plugin-host` | Песочница плагинов Luau и тестовый стенд |
| `crates/zerorgb-transport` | HID, USB, GPU I2C, SMBus |
| `crates/zerorgb-engine` | Эффекты и кривые вентиляторов |
| `crates/zerorgb-display` | Рендеринг ЖК-экранов |
| `crates/zerorgb-{api,pipe,http,mqtt,openrgb}` | API управления и интеграции |
| `plugins/` | Встроенные аппаратные плагины |
| `widgets/` | Встроенные и магазинные HTML-виджеты |
| `designs/` | Встроенные и магазинные макеты экранов |
| `examples/plugins/` | Виртуальные демо-устройства |

Подробнее: [CONTRIBUTING.md](CONTRIBUTING.md) · [HTTP/WS API](docs/api.md) · [Сервер OpenRGB](docs/openrgb.md) · [MQTT](docs/mqtt.md) · [Home Assistant](integrations/home-assistant/README.md) · [Датчики и экраны](docs/sensors-and-displays.md) · [Плагины эффектов](docs/effect-plugins.md) · [Сигналы](docs/signals.md) · [Магазин плагинов](docs/plugin-store.md)

## Благодарности

- [OpenRGB](https://gitlab.com/CalcProgrammer1/OpenRGB): протоколы устройств в ряде плагинов портированы из этого проекта

Спасибо сообществу [LinuxDo](https://linux.do/) за поддержку.

## Лицензия

Весь репозиторий, включая каждый плагин в `plugins/`, распространяется под лицензией [AGPL-3.0-or-later](LICENSE).

Некоторые плагины портируют знания о протоколах из других проектов, например lian-li-linux под лицензией MIT. Исходные уведомления об авторских правах для этого кода сохранены в файле `NOTICE` соответствующего плагина.

# Changelog

All notable changes to `zerorgb` will be documented in this file.
## 0.5.0 (2027-01-02)

### Features

- [#56](https://github.com/sao-coding/zerorgb/pull/56) [`b98f1d1`](https://github.com/sao-coding/zerorgb/commit/b98f1d1) Thanks [@sao-coding](https://github.com/sao-coding)! - Add the bundled `lianli-uni-hub` plugin for the wired Lian Li UNI HUB of SL120 / SL140 and SL V2 fans (USB `0CF2:A100`, `A103`, `A105`): lighting and hardware effects. Fan speed is not controlled. Not tested on real hardware yet.

- [#60](https://github.com/sao-coding/zerorgb/pull/60) [`5268948`](https://github.com/sao-coding/zerorgb/commit/5268948) Thanks [@sao-coding](https://github.com/sao-coding)! - Experimental motherboard fan control, on Windows through PawnIO (as Administrator) and on Linux through hwmon. Off by default: turn it on in the settings of the "Motherboard fans" device, then give a header a fixed speed or a curve. The BIOS gets the fans back on exit, before sleep, and on the next start after a crash. Tested on an ASUS TUF GAMING B560-PLUS WIFI (NCT6798D); other Nuvoton chips, MSI (NCT6687D) and Gigabyte (ITE) boards are supported but not verified yet.

- [#59](https://github.com/sao-coding/zerorgb/pull/59) [`f2091e4`](https://github.com/sao-coding/zerorgb/commit/f2091e4) Thanks [@sao-coding](https://github.com/sao-coding)! - The `msi-mysticlight` plugin now supports MSI boards with a second JRGB header (JRGB2), such as the MAG B650 TOMAHAWK WIFI (MS-7D75, #58), MAG B650M MORTAR WIFI, PRO B650M-A / B650-P WIFI, MAG B760 TOMAHAWK WIFI DDR5, MAG X670E TOMAHAWK WIFI, X670E / B650 / B650M GAMING PLUS WIFI, PRO B650M-P and B650M GAMING WIFI. Not tested on real hardware yet.

## 0.4.0 (2026-12-27)

### Features

- [#44](https://github.com/sao-coding/zerorgb/pull/44) [`ff4618c`](https://github.com/sao-coding/zerorgb/commit/ff4618c) Thanks [@sao-coding](https://github.com/sao-coding)! - First-run setup guide: detect devices, install the recommended plugins and light them up. It can be run again from Settings > General.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - Add the headless `zerorgb daemon` subcommand (`zerorgb-cli`), feature-gate desktop capture and media dependencies in `zerorgb-runtime`, add Windows named pipe DACL support so unelevated interactive users can connect to an elevated daemon, add `DELETE /v1/assets/{id}` to the HTTP API, and ship `zerorgb-headless` Linux `.deb` and `.rpm` packages with a `systemd` unit.
- [#43](https://github.com/sao-coding/zerorgb/pull/43) [`388f08e`](https://github.com/sao-coding/zerorgb/commit/388f08e) Thanks [@sao-coding](https://github.com/sao-coding)! - Complete the Japanese and Chinese translations and add Russian, Korean, German, Brazilian Portuguese, Spanish, French and Polish to the app, plugins and READMEs.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - The Windows installer now includes the background service. It stops the service before an update. Updating from 0.3.2 or earlier switches "Launch at login" to the background service, so no window opens at sign-in.
- [#49](https://github.com/sao-coding/zerorgb/pull/49) [`530f442`](https://github.com/sao-coding/zerorgb/commit/530f442) Thanks [@sao-coding](https://github.com/sao-coding)! - Add Linux support (x64: deb, rpm and AppImage) with the features of the Windows version. See docs/linux.md for device permissions and setup.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - The Linux deb and rpm now include the background service as a systemd user unit (`zerorgb.service`), and all desktop packages include the `zerorgb` command.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - Add an option to turn off lighting and device screens when the session is locked (and restore them on unlock), and include device LCD screens in the display-sleep off/restore behaviour.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - Store the HTTP API token and the MQTT password in the system keyring (Windows Credential Manager, Secret Service on Linux) instead of `config.json`, with a file only your user can read as the fallback. After updating, the HTTP API gets a new token, so update it in your integrations, and enter the MQTT password again.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - The Windows portable and CLI downloads now contain the full `zerorgb.exe`: background service, tray icon and command line.

### Fixes

- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - The background service uses about 10 MB less memory: it no longer keeps a hidden console host alive, runs fewer idle threads, and returns freed memory to Windows sooner.
- [#48](https://github.com/sao-coding/zerorgb/pull/48) [`d6b86b2`](https://github.com/sao-coding/zerorgb/commit/d6b86b2) Thanks [@sao-coding](https://github.com/sao-coding)! - Links to websites, such as those in Settings > About, now open in the browser.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - A HID device that stops answering no longer freezes device detection: scans give up after a few seconds and keep the last device list.
- [#52](https://github.com/sao-coding/zerorgb/pull/52) [`b2db0c6`](https://github.com/sao-coding/zerorgb/commit/b2db0c6) Thanks [@sao-coding](https://github.com/sao-coding)! - Check the background image of a canvas display sent through the HTTP API the same way as other media paths.
- [#50](https://github.com/sao-coding/zerorgb/pull/50) [`534f817`](https://github.com/sao-coding/zerorgb/commit/534f817) Thanks [@sao-coding](https://github.com/sao-coding)! - Lazy-load and memory-map system fonts, and release display caches and Luau VM buffers when LCD streams go idle.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - Use about 4 MB less memory per installed plugin: plugin scripts now run on the Luau interpreter instead of the JIT, which reserved a code buffer for every plugin. CPU use stays the same.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - zerorgb no longer leaves files behind. Uninstalling on Windows also removes the autostart entries, the logs, the caches, the window data and the downloaded HTML widget renderer; tick "Delete app data" to remove your settings, plugins and stored passwords too. Downloaded update installers are deleted, and the cache of converted videos is limited to 256 MB.
- [#51](https://github.com/sao-coding/zerorgb/pull/51) [`f120cc5`](https://github.com/sao-coding/zerorgb/commit/f120cc5) Thanks [@sao-coding](https://github.com/sao-coding)! - Read NVIDIA GPU temp, load, and fan sensors through NvAPI on Windows instead of loading NVML at startup, and load NVML on demand only while an active display or binding consumes `gpu*:power` (unloading after 30 s idle).
- [#49](https://github.com/sao-coding/zerorgb/pull/49) [`530f442`](https://github.com/sao-coding/zerorgb/commit/530f442) Thanks [@sao-coding](https://github.com/sao-coding)! - Fix the page showing the old settings after a change, most often after selecting a capture region.
- [#54](https://github.com/sao-coding/zerorgb/pull/54) [`6332142`](https://github.com/sao-coding/zerorgb/commit/6332142) Thanks [@sao-coding](https://github.com/sao-coding)! - The background service and the HTML renderer now show the ZeroRGB icon and a readable name in Task Manager.

## 0.3.2 (2026-12-21)

### Fixes

- [#37](https://github.com/sao-coding/zerorgb/pull/37) [`dc73349`](https://github.com/sao-coding/zerorgb/commit/dc73349) Thanks [@sao-coding](https://github.com/sao-coding)! - Move the Lian Li 8.8" screen H.264 flow-control values (chunk size, buffer thresholds) from core into its plugin; core now only waits for a generic ready signal.
- [#36](https://github.com/sao-coding/zerorgb/pull/36) [`5dc96ea`](https://github.com/sao-coding/zerorgb/commit/5dc96ea) Thanks [@sao-coding](https://github.com/sao-coding)! - ASUS TUF GAMING LC III LCD: keep streaming frames so the pump-head screen no longer flashes back to its built-in screen.

## 0.3.1 (2026-12-20)

### Fixes

- Preserve saved device lighting/fan/display state across app restarts and improve ASUS Aura shutdown restore.
- Prefer the higher plugin version when the same plugin ID exists across multiple plugin directories.

## 0.3.0 (2026-12-20)

### Features

- Add two plugins ported from OpenRGB: Gigabyte RGB Fusion 2 USB motherboard lighting (IT8297 / IT5702: D_LED headers per LED, on-board LEDs, hardware effects, board layout and LED count settings) and Logitech HID++ 2.0 per-key keyboards on a LIGHTSPEED receiver (PRO X TKL tested; per-key editor with ANSI / ISO layouts, pauses while the keyboard sleeps and takes the lighting back when it wakes).
- Add a Custom Canvas mode for LCD screens (AIO pump heads, Lian Li fan and 8.8" screens). You build the screen from layers you can drag, resize and reorder: images and GIFs, text, sensor numbers, rings, progress bars, value cards, a clock and a date. The editor preview is the real rendered output. It also ships starter templates for wide, square and round screens, saves your designs with thumbnails, and can apply a design to every screen of the same size. Sensor values on gauges, panels and canvases now glide to the new value instead of jumping, digits no longer shift sideways when they change, and temperatures are shown as ℃.
- Lighting page polish: effects now sit in an even grid below the Off / Static / Effect tabs, and a device's zones (and fan groups) can be picked straight from the device list. Colors use a new picker with a saturation/brightness area, hue slider, hex input and presets, and you can save your own colors (up to 16). Saved and recent colors are kept in `config.json`, and Settings shows where that file lives with a button to open the folder.
- Add the Music effect, which makes lights react to whatever your PC is playing (spectrum bars from the default output device). It adds a SignalHub: audio capture runs only while a Music effect is active, and nothing audio-related runs otherwise. Also adds a VU Meter effect (mirrored level bar with a slowly falling peak; per-column bars on matrix zones) and a per-effect Smoothness setting for both audio effects.
- Read the CPU temperature and motherboard fan speeds through PawnIO, and remove the HWiNFO sensor reader. `system:cpu.temp` now comes from the CPU itself (AMD Zen and Intel), and `mobo:fan<N>.rpm` reads fans on Nuvoton NCT6779D–NCT6799D Super-IO chips (read-only; the BIOS keeps controlling them). Both need PawnIO and Administrator. The fan curve mode is hidden in the UI for now.
- Add the Screen Mirror effect: ambient lighting that follows the colors of your primary display (DXGI Desktop Duplication, reduced to a 64x36 grid on the GPU; capture runs only while a Screen Mirror effect is active). Add serial (USB-to-COM) device support for plugins, and a Skydimo plugin for monitor backlight strips (tested layout: SK0134), which tells Screen Mirror where each LED sits around the screen. Zones can now declare per-LED screen positions.
- Explain why the CPU temperature and motherboard fan speed sensors are unavailable (PawnIO not installed, not running as administrator, or unsupported hardware) in the gauge and panel sensor pickers.
- Add effect plugins and bundle the Skydimo effect set (54 effects, ported from the Skydimo effect plugins, GPL-2.0-or-later): scripts run on a Skydimo-compatible Luau API, with generic parameters (sliders, toggles, selects, colors and color lists, grouped, with dependencies and "restore defaults") rendered by the lighting editor and stored per effect. Zones with per-LED positions are drawn as a sparse matrix. Screen Mirror (now the ported one, with black-bar crop, gamma, color temperature, RGB calibration, blur and saturation) can pick the monitor and a capture region, audio effects can pick the audio output device, and devices get "flip horizontal / vertical" for matrix and positioned zones.

#### Show effect names, parameter labels and group titles in the app language, and render the effect parameters in the lighting workspace. The monitor list uses the EDID monitor names. Screen Mirror gets a "select area" button that opens a drag overlay over the chosen monitor (DPI aware) to fill in the capture region. New bundled effect: Hypnotic Plasma (original implementation).

Screen Mirror also gets capture-region presets (full screen, 21:9, 2.39:1, 16:9, 4:3, and a 21:9 film inside a centred 16:9 picture) that are resolved against the monitor's real resolution while capturing.

### Fixes

- Fix two lighting devices. A Skydimo strip with a static colour no longer turns off after a moment: the colour is now sent again every half second while nothing else changes. ENE Aura RAM (for example TeamGroup T-Force DDR5) can be controlled again after the app was closed or killed while a software effect was running: the sticks stay in a "direct" state that ignored static colours and hardware effects, and the driver now reads that state when it starts.
- Move the "App updates" section from Settings → General to Settings → About.

## 0.3.0-rc.0 (2026-12-19)

### Features

- Add two plugins ported from OpenRGB: Gigabyte RGB Fusion 2 USB motherboard lighting (IT8297 / IT5702: D_LED headers per LED, on-board LEDs, hardware effects, board layout and LED count settings) and Logitech HID++ 2.0 per-key keyboards on a LIGHTSPEED receiver (PRO X TKL tested; per-key editor with ANSI / ISO layouts, pauses while the keyboard sleeps and takes the lighting back when it wakes).
- Add a Custom Canvas mode for LCD screens (AIO pump heads, Lian Li fan and 8.8" screens). You build the screen from layers you can drag, resize and reorder: images and GIFs, text, sensor numbers, rings, progress bars, value cards, a clock and a date. The editor preview is the real rendered output. It also ships starter templates for wide, square and round screens, saves your designs with thumbnails, and can apply a design to every screen of the same size. Sensor values on gauges, panels and canvases now glide to the new value instead of jumping, digits no longer shift sideways when they change, and temperatures are shown as ℃.
- Lighting page polish: effects now sit in an even grid below the Off / Static / Effect tabs, and a device's zones (and fan groups) can be picked straight from the device list. Colors use a new picker with a saturation/brightness area, hue slider, hex input and presets, and you can save your own colors (up to 16). Saved and recent colors are kept in `config.json`, and Settings shows where that file lives with a button to open the folder.
- Add the Music effect, which makes lights react to whatever your PC is playing (spectrum bars from the default output device). It adds a SignalHub: audio capture runs only while a Music effect is active, and nothing audio-related runs otherwise. Also adds a VU Meter effect (mirrored level bar with a slowly falling peak; per-column bars on matrix zones) and a per-effect Smoothness setting for both audio effects.
- Read the CPU temperature and motherboard fan speeds through PawnIO, and remove the HWiNFO sensor reader. `system:cpu.temp` now comes from the CPU itself (AMD Zen and Intel), and `mobo:fan<N>.rpm` reads fans on Nuvoton NCT6779D–NCT6799D Super-IO chips (read-only; the BIOS keeps controlling them). Both need PawnIO and Administrator. The fan curve mode is hidden in the UI for now.
- Add the Screen Mirror effect: ambient lighting that follows the colors of your primary display (DXGI Desktop Duplication, reduced to a 64x36 grid on the GPU; capture runs only while a Screen Mirror effect is active). Add serial (USB-to-COM) device support for plugins, and a Skydimo plugin for monitor backlight strips (tested layout: SK0134), which tells Screen Mirror where each LED sits around the screen. Zones can now declare per-LED screen positions.
- Explain why the CPU temperature and motherboard fan speed sensors are unavailable (PawnIO not installed, not running as administrator, or unsupported hardware) in the gauge and panel sensor pickers.
- Add effect plugins and bundle the Skydimo effect set (54 effects, ported from the Skydimo effect plugins, GPL-2.0-or-later): scripts run on a Skydimo-compatible Luau API, with generic parameters (sliders, toggles, selects, colors and color lists, grouped, with dependencies and "restore defaults") rendered by the lighting editor and stored per effect. Zones with per-LED positions are drawn as a sparse matrix. Screen Mirror (now the ported one, with black-bar crop, gamma, color temperature, RGB calibration, blur and saturation) can pick the monitor and a capture region, audio effects can pick the audio output device, and devices get "flip horizontal / vertical" for matrix and positioned zones.

#### Show effect names, parameter labels and group titles in the app language, and render the effect parameters in the lighting workspace. The monitor list uses the EDID monitor names. Screen Mirror gets a "select area" button that opens a drag overlay over the chosen monitor (DPI aware) to fill in the capture region. New bundled effect: Hypnotic Plasma (original implementation).

Screen Mirror also gets capture-region presets (full screen, 21:9, 2.39:1, 16:9, 4:3, and a 21:9 film inside a centred 16:9 picture) that are resolved against the monitor's real resolution while capturing.

### Fixes

- Move the "App updates" section from Settings → General to Settings → About.

## 0.2.0 (2026-12-15)

### Features

- Add the bundled `keychron-qmk` plugin for Keychron QMK/ZMK keyboards supporting the VIA Keychron RGB (`0xA8`) extension, with per-key RGB streaming, 21 built-in hardware effects, smooth uniform dimming, and HID wildcard `pid` / `usage` manifest matching in `zerorgb-plugin-host`.
- Add the bundled `msi-mysticlight` plugin for the MSI Mystic Light USB controller of MSI mainboards (JRGB and JRAINBOW headers, 185-byte configuration variant, reference board MS-7D46): static colour, hardware effects and per-LED streaming for JRAINBOW headers.
- The installer and the portable zip no longer ship any plugins: a fresh install starts empty and plugins are installed from the in-app plugin store, which recommends the ones matching detected devices.
- The per-key editor no longer writes while you edit: changes stay on screen until you press Apply (Revert goes back to the keyboard's colours), and a per-key layout can be exported to and imported from a JSON file (keys are matched by name).
- Add the bundled `royuan-keyboard` plugin for Royuan PK02 keyboards (wired and 2.4 GHz receiver) with a per-key colour editor, a plugin store that installs signed plugin packages and recommends plugins for detected devices, and in-app updates. Mode and tab switches no longer wait for the device.
- Show the log folder path in Settings with a button to open it, so users can attach logs when devices or plugins fail to load.

### Fixes

- Fix SMBus errors when setting a static color or turning off Corsair Vengeance RGB DDR5 lighting by waiting for the controller to finish processing each configuration before sending the next one.
- Show the model name of supported ASUS graphics cards in the device list instead of the RGB controller firmware version.
- Royuan PK02 over USB: a keyboard busy writing its flash (Windows error 31) is no longer treated as unplugged, so the device stops disappearing and the view no longer jumps back to all devices; picture readbacks wait for the flash to settle, and a static software effect now lights the keyboard.

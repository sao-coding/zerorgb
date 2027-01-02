# System Sensors & Live LCD Displays

This document describes the host-side system sensor hub (`SensorHub`) and live display rendering pipeline (`DisplayMode::Gauge` and `DisplayMode::Panel`) implemented in `zerorgb`.

## 1. System Sensor Hub (`zerorgb-runtime/src/sensors`)

`SensorHub` runs a single background thread (`zerorgb-sensors`, 1 Hz) that polls all registered `SensorSource` providers and publishes an immutable `Arc<SensorSnapshot>` for lock-free reads by fan curves, live LCD screens, and API clients (`Query::Sensors` / `zerorgb sensors`).

### Built-in Providers

| Provider | Source ID | Keys | Notes |
|---|---|---|---|
| **Win32 System** | `system` | `system:cpu.load`, `system:ram.load`, `system:ram.used_mb` | Pure Win32 `GetSystemTimes` + `GlobalMemoryStatusEx`, zero subprocesses |
| **NVIDIA NVML** | `nvml` | `gpu<N>:temp`, `gpu<N>:load`, `gpu<N>:fan`, `gpu<N>:power` | Dynamically loads `nvml.dll` via `libloading`; silently skipped if absent |
| **CPU temperature (PawnIO)** | `cpu` | `system:cpu.temp` | AMD Zen: Tctl/Tdie from SMN `0x59800`; Intel: TjMax minus the package thermal MSR (read-only). **Needs PawnIO installed and Administrator**; silently idle (retried every 30 s) otherwise. No third-party monitoring software is required or read. |
| **Motherboard fans (PawnIO)** | `mobo` | `mobo:fan<N>.rpm`, `mobo:fan<N>.duty` | Speed and current duty of the fans on a Nuvoton or ITE Super-IO through the PawnIO `LpcIO` module ([supported chips](pawnio-and-ram.md#supported-chips)). Reading never changes anything; to control these fans see [Motherboard fan control](pawnio-and-ram.md#motherboard-fan-control-experimental). Only inputs that have reported a non-zero speed are listed. Numbers are the chip's inputs, not the header names printed on the board. **Needs PawnIO installed and Administrator.** |
| **Device-native** | `device` | `device:<device_id>:<sensor>` | Merged per device worker from `driver.read_sensors()` (e.g. coolant temp, fan RPM) |

### CLI Usage

```powershell
zerorgb sensors
zerorgb sensors --json
```

Fan curves (`FanCurve.sensor`) can directly bind to any key above (e.g. `gpu0:temp`, `system:cpu.temp`) and automatically fall back to `fallback_percent` if a reading becomes stale.

---

## 2. Live LCD Rendering (`zerorgb-display` + `zerorgb-runtime/src/display.rs`)

Both `DisplayMode::Gauge` and `DisplayMode::Panel` render on the host using `tiny-skia` (anti-aliased vector graphics), `ab_glyph` (system sans-serif fonts on Windows such as Segoe UI / Arial with a built-in vector fallback), and SIMD-accelerated `jpeg-encoder`, delivering ready-to-send `EncodedImage` frames to device drivers.

### `DisplayMode::Gauge` (Round / Square Screens)
- **Styles**:
  - `ring` (default): 360° bold rounded-cap sweep-gradient ring starting at 12 o'clock over a deep tinted track, with a 3-tier centered layout (top label, large value, bottom sublabel).
  - `minimal`: clean large value + horizontal progress bar.
- **Customization**: `sensor`, `label`, `sublabel`, `min`, `max`, `accent`, `accent_end` (gradient end color), `text_color`, `background_color`, and optional `background` (still image or animated GIF).
- **Performance**:
  - Static backgrounds use a 128-entry quantized LRU cache shared across identically configured screens on the same device (e.g. 5 TL V2 LCD fans) and skip USB writes when the rounded value is unchanged.
  - GIF backgrounds are pre-scaled and dimmed on load (capped at 60 frames, 12 fps, 96 MB budget).

```powershell
zerorgb display <TARGET> gauge --sensor gpu0:temp --style ring --label GPU --accent ff66ff
```

### `DisplayMode::Panel` (8.8" Universal Screen & Wide Displays)
- Automatically accounts for `DisplayInfo.rotation_offset` (e.g. `480×1920` native panel with `rotation_offset = 90` renders as `1920×480` landscape before rotating for the panel).
- **Multi-widget support (`widgets: Vec<PanelWidget>`)**: freely add, remove, and reorder 1–6 (up to 8) widgets in the UI (`ring`, `bar`, `clock`, `value`), each with its own sensor binding, label, sublabel, and accent gradient.
- **Legacy / CLI presets**: `layout` (`dashboard` or `minimal_bar`) + `sensors` list automatically expands into a clock + widget cards when `widgets` is empty.

```powershell
zerorgb display <TARGET> panel --layout dashboard --sensors gpu0:temp,gpu0:load,system:cpu.load,system:ram.load --accent 00e5ff
```

---

## 3. Windows Sleep / Resume Self-Healing

- `apps/zerorgb/src-tauri/src/system/power.rs` spawns a hidden top-level Win32 window (`ZeroRgbPowerListener`) that stays alive while the app is minimized to the tray and intercepts `WM_POWERBROADCAST`:
  - `PBT_APMSUSPEND` → calls `Runtime::suspend()` to cleanly run `driver.shutdown()`, release WinUSB/HID handles, and pause device scans.
  - `PBT_APMRESUMEAUTOMATIC` → calls `Runtime::resume()` (idempotent) to rescan and rebuild drivers, re-activating RF video mode and re-pushing static images, gauges, panels, lighting, and fan policies.
- `Manager::open_plan` wraps USB/HID/I2C handles with disconnect tracking (`ClaimedEndpoint.dead`), allowing `replan_companions` to self-heal same-port re-enumerated companions even when a plugin catches `Error::Disconnected` in `pcall`.
- `zerorgb-transport/src/hid.rs` inspects `HidError::IoError` `raw_os_error()` (`1167`, `31`, `433`, `2` on Windows) before English string matching so localized Windows installs reliably detect HID disconnects.

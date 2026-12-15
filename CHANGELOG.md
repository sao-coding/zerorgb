# Changelog

All notable changes to `zerorgb` will be documented in this file.
## 0.2.1 (2026-12-15)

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

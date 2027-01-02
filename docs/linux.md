# zerorgb on Linux

zerorgb runs on x64 distributions with WebKitGTK 4.1 and glibc 2.35 or newer: Ubuntu 22.04+, Debian 12+, Fedora 37+ or similar. It has the same features as on Windows; this page covers what is set up differently.

## Install

Download from [Releases](https://github.com/sao-coding/zerorgb/releases):

| File | For |
|---|---|
| `zerorgb-<version>-linux-x64.deb` | Debian, Ubuntu (desktop): `sudo apt install ./zerorgb-*.deb` |
| `zerorgb-<version>-linux-x64.rpm` | Fedora (desktop): `sudo dnf install ./zerorgb-*.rpm` |
| `zerorgb-<version>-linux-x64.AppImage` | Other distributions (desktop): make it executable and run it. Needs the [udev rules](#device-permissions) |
| `zerorgb-headless-<version>-linux-x64.deb` | Debian, Ubuntu (headless daemon + CLI, no GUI/GStreamer deps; conflicts with `zerorgb`) |
| `zerorgb-headless-<version>-linux-x64.rpm` | Fedora (headless daemon + CLI, no GUI/GStreamer deps; conflicts with `zerorgb`) |
| `zerorgb-<version>-linux-x64-cli.tar.gz` | For servers: `zerorgb` without packages (CLI and headless daemon, no tray icon or capture) |

The desktop packages update themselves in the app; deb and rpm ask for the administrator password. Only one process may own the devices at a time, so `zerorgb-headless` conflicts with the desktop `zerorgb` package.

## Background service

Lighting, fans and screens are controlled by `zerorgb daemon`, which also shows the tray icon; the window can be closed. The deb and rpm install it as the systemd user unit `zerorgb.service`. The app starts it when needed, and **Settings → Launch at login** enables the unit:

```bash
systemctl --user status zerorgb
journalctl --user -u zerorgb
```

The AppImage has no unit and starts the service itself. The unit starts with `graphical-session.target`; on a desktop that does not reach that target, start the app or `zerorgb daemon` from its autostart.

## Headless daemon (`zerorgb-headless`)

For servers or machines without a desktop environment, install `zerorgb-headless`:

```bash
sudo apt install ./zerorgb-headless-*.deb   # or sudo dnf install ./zerorgb-headless-*.rpm
sudo usermod -aG zerorgb "$USER"           # log out and back in to reach the control socket
sudo systemctl enable --now zerorgb
```

The `zerorgb.service` unit runs `/usr/bin/zerorgb daemon` as the dedicated `zerorgb` user and group with udev rules granting `0660` group access to supported devices.

- **Service directories**: `/etc/zerorgb` (`config.json`, `secrets.json`), `/var/lib/zerorgb` (plugins, widgets, designs, canvases, `state.json`), `/var/cache/zerorgb`, `/var/log/zerorgb`, and `/run/zerorgb/zerorgb.sock` (group-accessible control socket).
- **Manual / user-session run**: run `zerorgb daemon` (uses `~/.config/zerorgb` and `$XDG_RUNTIME_DIR/zerorgb.sock`) or `zerorgb daemon --config-dir <dir>` to isolate all configuration and state into one directory. `--json` is not valid on `daemon`.
- **Plugins**: `/usr/bin/zerorgb daemon` loads plugins from `<state_dir>/plugins` and `ZERORGB_PLUGIN_DIRS`; it never looks next to `/usr/bin`.
- **Display-off lighting**: polls `/sys/class/drm/card*-*/dpms` directly (no X11/Wayland session needed) and reports unsupported when no connected display exposes DPMS.

## Build from source

Install Rust (rustup), Node.js 20+ and the system packages. On Debian and Ubuntu:

```bash
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev \
  libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev libdbus-1-dev \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev gstreamer1.0-pipewire \
  gstreamer1.0-plugins-good gstreamer1.0-plugins-ugly gstreamer1.0-libav
```

For other distributions, see the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/#linux).

```bash
cd apps/zerorgb
npm install
# deb, rpm or appimage; updater signing is only for releases
npx tauri build --bundles deb --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

The package is in `target/release/bundle/`. To run a development build instead:

```bash
export ZERORGB_PLUGIN_DIRS="$PWD/../../plugins"   # several folders are separated by ":"
npx tauri dev
```

The CLI + headless daemon is `cargo build --release -p zerorgb-cli` (`target/release/zerorgb`, built without GStreamer, GTK, or WebKitGTK). Add `--no-default-features` for a client-only binary without `zerorgb daemon`.

## Device permissions

zerorgb does not run as root. The deb and rpm packages install udev rules that let the user of the active login session open supported devices. With an AppImage or a development build, install them once:

```bash
sudo curl -fsSL -o /etc/udev/rules.d/60-zerorgb.rules \
  https://raw.githubusercontent.com/sao-coding/zerorgb/main/packaging/linux/60-zerorgb.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
```

The rules cover the plugins in this repository. For other plugins, add a line with the USB IDs of the device in the same form.

For HID devices the rules open only the interface a plugin names with `interface`, or else every interface that is not a boot keyboard or mouse, so that other programs cannot read what you type. Name the interface in a keyboard plugin when its lighting has an interface of its own.

If you change the USB IDs or interfaces in a `plugin.toml`, regenerate the file, or CI fails:

```bash
UPDATE_UDEV_RULES=1 cargo test -p zerorgb-plugin-host --lib udev
```

### RAM and graphics card lighting

Both use the `i2c-dev` kernel module instead of PawnIO. RAM detection also needs systemd 248 or newer, which publishes the module names that zerorgb reads. The packages load it at boot; otherwise run `sudo modprobe i2c-dev`.

The rules also give your user access to the chipset SMBus, which reaches the SPD EEPROMs of the memory modules. zerorgb refuses to write to those (`0x50`–`0x57`), but other programs running as your user could. If you do not want that, delete the two SMBus lines from the rules; only RAM lighting stops working. `ZERORGB_SMBUS_RAM=0` and `ZERORGB_GPU_I2C=0` turn the scanning off, as on Windows.

## Sensors

CPU temperature and motherboard fan speeds come from the kernel's hwmon drivers (`k10temp`, `coretemp`, `nct6775`, `it87` ...), without root. If the fan speeds are missing, the driver for your board's chip is probably not loaded; `sensors-detect` from lm-sensors finds it. GPU sensors work for NVIDIA cards with the proprietary driver.

### Motherboard fans

Controlling the fans works through the same hwmon drivers, so it supports the chips they support. Load the driver for your chip (`sudo modprobe nct6775`; `it87` for most Gigabyte boards; `nct6687`, which is not part of the kernel, for most MSI boards).

The udev rules give the `zerorgb` group write access to the duty and the automatic/manual switch of each fan. The packages create the group; add yourself and sign in again:

```sh
sudo groupadd --system zerorgb    # only without the deb or rpm package
sudo usermod -aG zerorgb "$USER"
```

The headless service runs as that group already. How to turn the control on and what it does is described in [Motherboard fan control](pawnio-and-ram.md#motherboard-fan-control-experimental).

## Screen sync

On X11, ScreenMirror captures the monitor chosen in the effect.

On Wayland the desktop controls screen capture. When the effect starts, it asks which monitor to share, and shows its screen sharing indicator while the effect runs. Leave "Remember this selection" on, or it asks at every start. This needs PipeWire, its GStreamer plugin and a desktop portal with screen casting (GNOME, KDE Plasma, or xdg-desktop-portal-wlr for wlroots compositors). Tested on GNOME 42, GNOME 50 and KDE Plasma 6.

- The monitor list of the effect only decides which stored answer is used. Choosing another monitor for the first time makes the desktop ask again; pick the same one there.
- After "Cancel" or "Stop sharing", zerorgb does not ask again until you switch the effect or the monitor.
- The lights are black while the screen is locked and continue after unlocking.
- To forget the answers, turn the effect off and delete `~/.config/zerorgb/screencast.json`.

## Automatic profiles

X11 sessions, KDE Plasma and wlroots compositors (Sway, Hyprland, labwc ...) report the active window without any setup.

GNOME on Wayland only reports X11 windows. For the others, install the small GNOME Shell extension that Settings → Automation offers, then log out and back in once. It is installed for your user in `~/.local/share/gnome-shell/extensions/foreground@zerorgb.dev` and only tells zerorgb which program is in front.

## Videos and GIFs on screens that take H.264

They are converted with GStreamer. The deb and rpm packages install the codecs, the AppImage contains them. On a system without them, install `x264enc` or `openh264enc` (Debian: `gstreamer1.0-plugins-ugly`, Fedora: `gstreamer1-plugin-openh264`) and `gst-libav`.

Fedora only ships an H.264 decoder for common videos. For the others, install `libavcodec-freeworld` from RPM Fusion.

## Files

| Path | Contents |
|---|---|
| `~/.config/zerorgb` | Settings, plugins, widgets, designs (`%APPDATA%\zerorgb` in the other docs) |
| `$XDG_RUNTIME_DIR/zerorgb.sock` | Control socket of the CLI (`\\.\pipe\zerorgb` in the other docs), only for your user |
| `/run/zerorgb/zerorgb.sock` | Control socket of the `zerorgb-headless` systemd service (accessible to the `zerorgb` group) |

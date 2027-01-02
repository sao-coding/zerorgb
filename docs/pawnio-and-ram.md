# PawnIO & RAM RGB Privileges on Windows

`zerorgb` is designed to run **without kernel drivers or administrator privileges** for almost all supported hardware:

- **No PawnIO / No Admin required**: USB HID devices, WinUSB bulk displays, NVIDIA GPU I2C (`nvml.dll` / NvAPI), and built-in system sensors (`system:cpu.load`, `gpu0:temp`).
- **PawnIO + Admin required**: Motherboard **DDR4 / DDR5 RAM RGB** over SMBus (`zerorgb-ram` + `PawnioSmbusBackend`), the **CPU temperature** (`system:cpu.temp`, read-only AMD SMN / Intel MSR through `PawnioCpuTemp`), and **motherboard fan speeds** (`mobo:fan<N>.rpm`, Super-IO chip through the `LpcIO` module; control is opt-in, see [below](#motherboard-fan-control-experimental)).

---

## Why does RAM RGB need PawnIO and Administrator privileges?

1. **Why PawnIO?**  
   On Windows, motherboard SMBus controllers (Intel I801 / Skylake IMC, AMD PIIX4, Nuvoton NCT6793) are only accessible from kernel mode. Older RGB tools relied on `WinRing0`, which is unsigned/vulnerable and blocked by Windows Defender and anti-cheat software. `zerorgb` uses [PawnIO](https://pawnio.eu/) (the same signed bytecode kernel driver adopted by OpenRGB 1.0+), dynamically loading `PawnIOLib.dll` and executing signed `PawnIO.Modules` SMBus bytecode.
2. **Why Administrator privileges?**  
   `PawnIO.sys` restricts access to `\Device\PawnIO` to the `Administrators` group. `zerorgb` runs the PawnIO backends in-process, so `zerorgb-app.exe` (and `zerorgb.exe` CLI when talking to an elevated instance over `\\.\pipe\zerorgb`) must run as Administrator for RAM lighting, the CPU temperature and motherboard fan speeds.

> **Note on Elevated GUI Limitations (Windows UIPI):**  
> When running `zerorgb` as Administrator, Windows blocks dragging files from an unelevated File Explorer window onto the app (use the **Choose file** button for LCD images/GIFs instead).

---

## Setup for RAM RGB

1. Install **PawnIO**. The installer offers it after setup, and **Settings → Sensors → Install PawnIO** downloads the latest signed release from [PawnIO.Setup](https://github.com/namazso/PawnIO.Setup/releases) and checks its checksum and signature. You can also install it yourself from [pawnio.eu](https://pawnio.eu/).
2. Turn on **Settings → Startup & permissions → Run as administrator**. The app restarts elevated.
3. *(Optional)* Turn on **Launch at login** on the same page. With Run as administrator on, it uses a Task Scheduler task with highest privileges, so sign-in starts the app elevated without a UAC prompt.

---

## Disabling SMBus RAM Probing

If you have PawnIO installed for other tools (such as FanControl or LibreHardwareMonitor) and do **not** want `zerorgb` to probe RAM over SMBus or warn about missing admin privileges, set:

```powershell
$env:ZERORGB_SMBUS_RAM = "0"
```

---

## Motherboard Fan Control (experimental)

Boards with a supported Super-IO chip get a **Motherboard fans** device. It is off by default and the BIOS keeps control until you turn it on and give a header a speed or a curve. On Windows it needs PawnIO and Administrator; for Linux see [docs/linux.md](linux.md#motherboard-fans).

```powershell
zerorgb settings motherboard set control=true
zerorgb fan calibrate motherboard            # which header is which, and how slow each fan can turn
zerorgb fan set motherboard fan1 --percent 60
zerorgb fan set motherboard fan1 --curve 40:30,60:60,80:100 --sensor system:cpu.temp
zerorgb fan set motherboard fan1 --hardware   # back to the BIOS
```

- `fan<N>` is the chip's output number, not the header name printed on the board. Measure the fans first (*Measure fans* in the app, `zerorgb fan calibrate`), watch which fan reacts, and give the headers names in the device settings. Leave a header that powers a pump with the BIOS.
- Measuring runs one header at a time at 100% and then slower in steps down to 20%, about half a minute per fan. It stops at once when the CPU reaches 85 °C. Headers known to be for a pump are skipped.
- Speeds below 20%, or below the slowest speed measured for a fan, are raised to it. If the temperature sensor fails, a curve goes to 100%. A fan that stops while it should turn is run at 100% until you hand it back to the BIOS.
- The BIOS settings of a header are put back when you hand it back, when ZeroRGB exits, and before sleep. They are also saved to `mobo-fans.json`: if ZeroRGB is **killed**, the fans stay at their last speed until it starts again (as Administrator) or the PC reboots.
- Do not run another fan control program for the same headers.
- Set `ZERORGB_MOBO_FANS=0` to not open the fan controller at all.

### Supported chips

| Chip | Typical boards | Fan control |
|---|---|---|
| Nuvoton NCT6798D | ASUS, ASRock | **Verified** on an ASUS TUF GAMING B560-PLUS WIFI |
| Nuvoton NCT6779D, NCT6791D – NCT6797D, NCT6799D | ASUS, ASRock | Same registers, not verified |
| Nuvoton NCT6687D, NCT6686D, NCT6683D | MSI | Not verified. Boards of other makers are read-only |
| ITE IT86xx, IT87xx | Gigabyte | Not verified |
| Fintek, older chips | | Not supported |

"Not verified" means the code follows the Linux drivers but nobody has confirmed it on a real board. If you have one, measure the fans and send the output of `zerorgb fan report` (*Copy report* in the app) with the [motherboard fan report](https://github.com/sao-coding/zerorgb/issues/new?template=motherboard_fans.yml) form.

Some Gigabyte boards drive part of their headers with a second firmware (Smart Fan). Those headers are only offered after you turn on *Pause the board's own fan firmware*; while it is paused, its headers you do not control run at full speed.

---

## DDR5 SPD Safety & Safeguards

Motherboard DDR5 DIMM RGB controllers share the SMBus with SPD EEPROMs (`0x50–0x57`). Improper SMBus probing on DDR5 has been known to corrupt SPD pages or cause warm-boot POST failures. `zerorgb` applies the following safeguards:

- **No blind bus scanning**: DIMM models are read via **SMBIOS Type 17** (`Win32_PhysicalMemory`), and SMBus writes are only issued to allowlisted RGB addresses for matched modules.
- **SPD write guard**: Writes to `0x50–0x57` are blocked (except restoring page 0).
- **Global SMBus mutex**: Transactions acquire `Global\Access_SMBUS.HTP.Method` to coordinate with other hardware monitors such as CPU-Z and AIDA64.
- **BIOS tip**: If your motherboard BIOS offers an **SPD Write Disable** option, keeping it enabled provides extra hardware-level protection.

---

## Vendor Software Conflicts

Do **not** run vendor RGB suites (such as **Armoury Crate Lighting Service** or **L-Connect 3**) at the same time as `zerorgb`. Running multiple tools against the same USB, RF dongle, or SMBus hardware causes flickering, overwritten frames, or device disconnects.

---

## Anti-Cheat Compatibility

Some strict kernel-level anti-cheat systems (for example, FACEIT) list `PawnIO.sys` in their blocked driver list even when idle. If you play games protected by those anti-cheats, do not install PawnIO (or uninstall it when not needed); USB/HID/GPU devices in `zerorgb` continue to work normally without PawnIO.

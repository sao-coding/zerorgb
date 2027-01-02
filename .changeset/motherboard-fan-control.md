---
default: minor
---

Experimental motherboard fan control, on Windows through PawnIO (as Administrator) and on Linux through hwmon. Off by default: turn it on in the settings of the "Motherboard fans" device, then give a header a fixed speed or a curve. The BIOS gets the fans back on exit, before sleep, and on the next start after a crash. Tested on an ASUS TUF GAMING B560-PLUS WIFI (NCT6798D); other Nuvoton chips, MSI (NCT6687D) and Gigabyte (ITE) boards are supported but not verified yet.

"Measure fans" finds out which header is which and how slow each fan can turn, and headers can be named. `zerorgb fan calibrate`, `zerorgb fan report` and `zerorgb fan set --curve 40:30,60:60,80:100 --sensor <key>` do the same from the command line.

Fan curves are available in the app and can follow system temperatures such as the CPU. `mobo:fan<N>.duty` sensors show the current duty of motherboard fans.

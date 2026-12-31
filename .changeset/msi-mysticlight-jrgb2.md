---
default: minor
---

The `msi-mysticlight` plugin now supports MSI boards with a second JRGB header (JRGB2), such as the MAG B650 TOMAHAWK WIFI (MS-7D75, #58), MAG B650M MORTAR WIFI, PRO B650M-A / B650-P WIFI, MAG B760 TOMAHAWK WIFI DDR5, MAG X670E TOMAHAWK WIFI, X670E / B650 / B650M GAMING PLUS WIFI, PRO B650M-P and B650M GAMING WIFI. Not tested on real hardware yet.

While JRAINBOW headers stream per-LED colours, JRGB headers (and JRAINBOW headers set to 1 LED) now keep their colour instead of going dark, and a static colour set during streaming is kept when streaming ends.

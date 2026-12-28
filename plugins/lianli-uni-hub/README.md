# Lian Li UNI HUB (wired)

Lighting for the wired USB controller of the Lian Li UNI FAN SL120 / SL140 and
SL V2. For the wireless fans use `lianli-wireless`.

| USB id | Controller | |
|---|---|---|
| `0CF2:A100` | UNI HUB SL | supported, up to 4 fans per port |
| `0CF2:A103`, `0CF2:A105` | UNI HUB SL V2 | supported, up to 6 fans per port |
| `0CF2:7750` | first UNI HUB | not supported (another protocol) |

**Not tested on real hardware yet.** Please report how it works, with the USB id of your hub.

* Set the number of fans on each port in the device settings. The hub cannot detect it; the default
  is 3, and 0 hides the port.
* Close L-Connect and its background service (also OpenRGB or SignalRGB). They write to the hub all the time.
* Fan speed control and RPM are not implemented; the plugin never changes the fan speed.

Protocol: [docs/protocol.md](docs/protocol.md). Sources: [NOTICE](NOTICE).

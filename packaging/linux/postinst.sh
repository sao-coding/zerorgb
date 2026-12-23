#!/bin/sh
# Apply the udev rules to devices that are already plugged in. Never fails the installation.
modprobe i2c-dev 2>/dev/null || true
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=hidraw --subsystem-match=usb --subsystem-match=tty --subsystem-match=i2c-dev || true
fi
exit 0

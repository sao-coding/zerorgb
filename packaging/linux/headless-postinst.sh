#!/bin/sh
# Create the zerorgb system user/group, load i2c-dev, apply udev rules, and reload systemd.
set -e

if ! getent group zerorgb >/dev/null 2>&1; then
  groupadd --system zerorgb 2>/dev/null || addgroup --system zerorgb 2>/dev/null || true
fi
if ! getent passwd zerorgb >/dev/null 2>&1; then
  nologin=$(command -v nologin || echo /bin/false)
  useradd --system --gid zerorgb --home-dir /var/lib/zerorgb --no-create-home --shell "$nologin" zerorgb 2>/dev/null \
    || adduser --system --ingroup zerorgb --home /var/lib/zerorgb --no-create-home --shell "$nologin" zerorgb 2>/dev/null \
    || true
fi

modprobe i2c-dev 2>/dev/null || true
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=hidraw --subsystem-match=usb --subsystem-match=tty --subsystem-match=i2c-dev --subsystem-match=hwmon || true
fi

if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
  systemctl daemon-reload || true
  systemctl try-restart zerorgb.service || true
fi
exit 0

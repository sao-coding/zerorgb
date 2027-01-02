#!/bin/sh
# Apply the udev rules to devices that are already plugged in, and restart the user service of
# signed-in users when it runs. Never fails the installation.

# Members of this group may control the motherboard fans (see 60-zerorgb.rules).
if ! getent group zerorgb >/dev/null 2>&1; then
  groupadd --system zerorgb 2>/dev/null || addgroup --system zerorgb 2>/dev/null || true
fi

modprobe i2c-dev 2>/dev/null || true
if command -v udevadm >/dev/null 2>&1; then
  udevadm control --reload-rules || true
  udevadm trigger --subsystem-match=hidraw --subsystem-match=usb --subsystem-match=tty --subsystem-match=i2c-dev --subsystem-match=hwmon || true
fi

# `--machine=<user>@.host` needs systemd 248 or later; older ones pick the new unit up at the next login.
if [ -d /run/systemd/system ] && command -v loginctl >/dev/null 2>&1; then
  for user in $(loginctl list-users --no-legend 2>/dev/null | awk '{ print $2 }'); do
    timeout 10 systemctl --machine="$user@.host" --user daemon-reload >/dev/null 2>&1 || true
    timeout 30 systemctl --machine="$user@.host" --user try-restart zerorgb.service >/dev/null 2>&1 || true
  done
fi
exit 0

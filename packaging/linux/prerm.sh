#!/bin/sh
# Stop the user service of signed-in users and turn its autostart off when the package is removed,
# not when it is updated (deb: "upgrade", rpm: 1). Never fails the removal.
case "${1:-}" in
  remove | 0) ;;
  *) exit 0 ;;
esac

if [ -d /run/systemd/system ] && command -v loginctl >/dev/null 2>&1; then
  for user in $(loginctl list-users --no-legend 2>/dev/null | awk '{ print $2 }'); do
    timeout 30 systemctl --machine="$user@.host" --user disable --now zerorgb.service >/dev/null 2>&1 || true
  done
fi
exit 0

#!/bin/sh
# Make signed-in users' systemd forget the removed user service. Never fails the removal.
case "${1:-}" in
  remove | 0) ;;
  *) exit 0 ;;
esac

if [ -d /run/systemd/system ] && command -v loginctl >/dev/null 2>&1; then
  for user in $(loginctl list-users --no-legend 2>/dev/null | awk '{ print $2 }'); do
    timeout 10 systemctl --machine="$user@.host" --user daemon-reload >/dev/null 2>&1 || true
  done
fi
exit 0

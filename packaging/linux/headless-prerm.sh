#!/bin/sh
# Stop and disable the zerorgb daemon before package removal.
set -e

if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
  case "${1:-}" in
    remove|purge|0)
      systemctl stop zerorgb.service 2>/dev/null || true
      systemctl disable zerorgb.service 2>/dev/null || true
      ;;
  esac
fi
exit 0

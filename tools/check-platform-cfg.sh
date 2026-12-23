#!/usr/bin/env bash
# Platform checks (`#[cfg(windows)]`, `cfg!(target_os = ...)`) belong in one place per feature:
# a folder with `mod.rs`, `windows.rs` and `linux.rs`, where `mod.rs` picks the file and everything
# else calls it without asking which system it runs on. The frontend asks the backend what it can do.
# This fails when a check shows up anywhere else. Tests and examples are free to use them.
set -euo pipefail
cd "$(dirname "$0")/.."

# Files that are small or special enough to keep their own checks.
allowed='
apps/zerorgb/src-tauri/src/system/admin/mod.rs   Windows only; the other systems share one fallback
crates/zerorgb-api/src/wire.rs                   default address: named pipe or Unix socket
crates/zerorgb-display/src/font.rs               fontconfig lookup, which only Linux has
crates/zerorgb-mqtt/src/broker.rs                ties the broker process to this one
crates/zerorgb-nvapi-i2c/src/lib.rs              NvAPI only exists on Windows
crates/zerorgb-pipe/src/lib.rs                   named pipe or Unix socket, side by side
crates/zerorgb-runtime/src/sensors/system.rs     two short readers of the same three values
crates/zerorgb-transport/src/lib.rs              PawnIO is Windows only; sysfs and i2c-dev Linux only
'

rust=$(git ls-files --cached --others --exclude-standard -- 'apps/*.rs' 'crates/*.rs' |
  grep -vE '/(tests|examples)/|/(tests|build|windows|linux)\.rs$|/linux/' |
  grep -vxF "$(awk 'NF { print $1 }' <<<"$allowed")" | while read -r f; do [ -f "$f" ] && echo "$f"; done)

# A check is fine when it picks a platform file or guards a test.
found=$(awk '
  function report() { if (held != "") print held; held = "" }
  FNR == 1 { report() }
  held != "" {
    if ($0 !~ /^[[:space:]]*(pub(\([a-z]+\))? )?(mod (windows|linux);|use self::(windows|linux)( as |::))/ && $0 !~ /#\[test\]/) report()
    held = ""
  }
  /cfg(_attr)?!?\(.*(windows|unix|target_os|target_family)/ && !/windows_subsystem/ && !/cfg\(all\(test,/ {
    held = FILENAME ":" FNR ":" $0
    if ($0 !~ /^[[:space:]]*#\[cfg\(/) report()
  }
  END { report() }
' $rust /dev/null)

frontend=$(git ls-files --cached --others --exclude-standard -- 'apps/zerorgb/src/*.ts' 'apps/zerorgb/src/*.tsx' |
  xargs grep -nE 'navigator\.(userAgent|platform)|IS_(LINUX|WINDOWS)' || true)

if [ -n "$found$frontend" ]; then
  printf '%s\n' "$found" "$frontend" | grep .
  echo "error: move these platform checks into a platform file (see tools/check-platform-cfg.sh)" >&2
  exit 1
fi
echo "platform checks are where they belong"

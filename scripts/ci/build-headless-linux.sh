#!/bin/bash
# Build and stage the headless Linux packages (zerorgb-headless .deb and .rpm) from a release
# build of zerorgb (with the default `daemon` feature).
#
#   scripts/ci/build-headless-linux.sh <version>
set -euo pipefail
cd "$(dirname "$0")/../.."

ver=${1:?usage: build-headless-linux.sh <version>}
base="zerorgb-headless-$ver-linux-x64"
target=${CARGO_TARGET_DIR:-target}
bin="$target/release/zerorgb"

cargo build --locked --release -p zerorgb-cli

echo "Checking dynamic library dependencies of $bin:"
ldd "$bin"
if ldd "$bin" | grep -qiE 'libgstreamer|libglib|libgtk|libwebkit'; then
  echo "::error::headless zerorgb binary unexpectedly links desktop/media libraries" >&2
  exit 1
fi

mkdir -p dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Generate headless udev rules granting access to the `zerorgb` group instead of desktop `uaccess`.
rules="$work/60-zerorgb.rules"
sed 's/TAG+="uaccess"/GROUP="zerorgb", MODE="0660"/g' packaging/linux/60-zerorgb.rules > "$rules"
# `udevadm verify` needs systemd 255 or later; the release container (Ubuntu 22.04) has 249.
if command -v udevadm >/dev/null 2>&1 && udevadm verify --help >/dev/null 2>&1; then
  # The group is created by postinst, so it does not exist on the build machine.
  udevadm verify --no-summary --resolve-names=never "$rules"
fi

# ---- .deb ----
deb_ver=${ver//-/\~}
deb_root="$work/deb"
mkdir -p \
  "$deb_root/DEBIAN" \
  "$deb_root/usr/bin" \
  "$deb_root/usr/lib/systemd/system" \
  "$deb_root/usr/lib/udev/rules.d" \
  "$deb_root/usr/lib/modules-load.d"

cp "$bin" "$deb_root/usr/bin/zerorgb"
strip "$deb_root/usr/bin/zerorgb" 2>/dev/null || true
chmod 0755 "$deb_root/usr/bin/zerorgb"

install -m 0644 packaging/linux/zerorgb.service "$deb_root/usr/lib/systemd/system/zerorgb.service"
install -m 0644 "$rules" "$deb_root/usr/lib/udev/rules.d/60-zerorgb.rules"
install -m 0644 packaging/linux/modules-load.conf "$deb_root/usr/lib/modules-load.d/zerorgb.conf"

cat > "$deb_root/DEBIAN/control" <<EOF
Package: zerorgb-headless
Version: $deb_ver
Architecture: amd64
Maintainer: sao-coding <https://github.com/sao-coding/zerorgb>
Depends: libc6, systemd, udev
Recommends: ca-certificates
Conflicts: zerorgb
Section: utils
Priority: optional
Homepage: https://github.com/sao-coding/zerorgb
Description: Headless RGB lighting, fan and LCD daemon for zerorgb
 Runs the zerorgb hardware daemon and control API without desktop or GUI dependencies.
EOF

install -m 0755 packaging/linux/headless-postinst.sh "$deb_root/DEBIAN/postinst"
install -m 0755 packaging/linux/headless-prerm.sh "$deb_root/DEBIAN/prerm"
install -m 0755 packaging/linux/headless-postrm.sh "$deb_root/DEBIAN/postrm"

dpkg-deb --build --root-owner-group "$deb_root" "dist/$base.deb"

# ---- .rpm ----
if command -v rpmbuild >/dev/null 2>&1; then
  rpm_ver=${ver%%-*}
  if [ "$rpm_ver" = "$ver" ]; then
    rpm_rel="1"
  else
    rpm_rel="0.${ver#*-}"
    rpm_rel=${rpm_rel//-/.}
  fi
  rpm_top="$work/rpmbuild"
  mkdir -p "$rpm_top"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
  cp "$deb_root/usr/bin/zerorgb" "$rpm_top/SOURCES/zerorgb"
  cp packaging/linux/zerorgb.service "$rpm_top/SOURCES/zerorgb.service"
  cp "$rules" "$rpm_top/SOURCES/60-zerorgb.rules"
  cp packaging/linux/modules-load.conf "$rpm_top/SOURCES/zerorgb.conf"

  cat > "$rpm_top/SPECS/zerorgb-headless.spec" <<EOF
%global debug_package %{nil}
%define _build_id_links none

Name:           zerorgb-headless
Version:        $rpm_ver
Release:        $rpm_rel
Summary:        Headless RGB lighting, fan and LCD daemon for zerorgb
License:        AGPL-3.0-or-later
URL:            https://github.com/sao-coding/zerorgb
Conflicts:      zerorgb
Requires:       systemd, udev

%description
Runs the zerorgb hardware daemon and control API without desktop or GUI dependencies.

%install
install -D -m 0755 %{_sourcedir}/zerorgb %{buildroot}/usr/bin/zerorgb
install -D -m 0644 %{_sourcedir}/zerorgb.service %{buildroot}/usr/lib/systemd/system/zerorgb.service
install -D -m 0644 %{_sourcedir}/60-zerorgb.rules %{buildroot}/usr/lib/udev/rules.d/60-zerorgb.rules
install -D -m 0644 %{_sourcedir}/zerorgb.conf %{buildroot}/usr/lib/modules-load.d/zerorgb.conf

%post
$(tail -n +2 packaging/linux/headless-postinst.sh)

%preun
$(tail -n +2 packaging/linux/headless-prerm.sh)

%postun
$(tail -n +2 packaging/linux/headless-postrm.sh)

%files
/usr/bin/zerorgb
/usr/lib/systemd/system/zerorgb.service
/usr/lib/udev/rules.d/60-zerorgb.rules
/usr/lib/modules-load.d/zerorgb.conf
EOF

  rpmbuild -bb \
    --define "_topdir $rpm_top" \
    --define "_sourcedir $rpm_top/SOURCES" \
    --target x86_64 \
    "$rpm_top/SPECS/zerorgb-headless.spec"
  rpm_file=$(find "$rpm_top/RPMS" -name '*.rpm' | head -n 1)
  cp "$rpm_file" "dist/$base.rpm"
fi

ls -l dist/"$base".*

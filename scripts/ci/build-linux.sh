#!/bin/bash
# Build and stage the Linux downloads of a release: dist/ gets the signed packages, the CLI, the
# HTML renderer and SHA256SUMS.linux. Runs in release.yml, on the oldest distribution we support
# (Ubuntu 22.04), because the binaries need at least the glibc they are built with.
#
#   scripts/ci/build-linux.sh <version>
#
# Needs TAURI_SIGNING_PRIVATE_KEY and ZERORGB_INDEX_SIGNING_KEY (+ _PASSWORD), as on Windows.
set -euo pipefail
cd "$(dirname "$0")/../.."

ver=${1:?usage: build-linux.sh <version>}
base="zerorgb-$ver-linux-x64"
target=${CARGO_TARGET_DIR:-target}

for key in TAURI_SIGNING_PRIVATE_KEY ZERORGB_INDEX_SIGNING_KEY; do
  [ -n "${!key:-}" ] || { echo "::error::secret $key is not set (docs/plugin-store.md)"; exit 1; }
done

rm -rf "$target/release/bundle" dist
mkdir -p dist

# The AppImage tools are AppImages themselves; containers have no FUSE to mount them.
(cd apps/zerorgb && APPIMAGE_EXTRACT_AND_RUN=1 npx tauri build -- --locked)
cargo build --locked --release -p zerorgb-cli -p zerorgb-html-renderer -p plugin-index

for pair in deb/deb rpm/rpm appimage/AppImage; do
  ext=${pair#*/}
  files=("$target/release/bundle/${pair%/*}"/*."$ext")
  [ ${#files[@]} -eq 1 ] && [ -f "${files[0]}" ] || { echo "::error::expected one .$ext package"; exit 1; }
  [ -f "${files[0]}.sig" ] || { echo "::error::${files[0]} has no updater signature"; exit 1; }
  cp "${files[0]}" "dist/$base.$ext"
  cp "${files[0]}.sig" "dist/$base.$ext.sig"
done

tar --owner=0 --group=0 -czf "dist/$base-cli.tar.gz" LICENSE -C "$target/release" zerorgb

renderer="dist/zerorgb-html-renderer-$ver-linux-x64"
cp "$target/release/zerorgb-html-renderer" "$renderer"
strip "$renderer"
"$target/release/plugin-index" sign --index "$renderer"
"$target/release/plugin-index" verify --index "$renderer" ${ZERORGB_VERIFY_ARGS:---raw}

(cd dist && find . -maxdepth 1 -type f ! -name '*sig' ! -name 'SHA256SUMS*' -printf '%f\n' | sort | xargs sha256sum > SHA256SUMS.linux)
ls -l dist

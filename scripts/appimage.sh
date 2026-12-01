#!/bin/sh
# Builds target/spotifly-<arch>.AppImage.
set -eu
cd "$(dirname -- "$0")/.."
sh scripts/setup-gpui.sh
cargo build --release --locked
arch=$(uname -m)
case $arch in
  x86_64) sum=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d ;;
  aarch64) sum=620095110d693282b8ebeb244a95b5e911cf8f65f76c88b4b47d16ae6346fcff ;;
  *) echo "no AppImage support for $arch" >&2; exit 1 ;;
esac
bin=${CARGO_TARGET_DIR:-target}/release/spotifly
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tool=$work/linuxdeploy
curl -fsSL -o "$tool" "https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-$arch.AppImage"
echo "$sum  $tool" | sha256sum -c -
chmod +x "$tool"
mkdir -p target
# Extracting avoids needing FUSE to build.
APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1 ARCH=$arch LDAI_OUTPUT="target/spotifly-$arch.AppImage" \
  "$tool" --appdir "$work/AppDir" --executable "$bin" \
  --desktop-file packaging/spotifly.desktop --icon-file packaging/spotifly.png --output appimage

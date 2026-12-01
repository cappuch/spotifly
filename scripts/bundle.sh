#!/bin/sh
# Builds target/spotifly.app. macOS only grants audio access (for
# visualizers) to an app bundle that explains why it wants it.
set -eu
cd "$(dirname -- "$0")/.."
sh scripts/setup-gpui.sh
cargo build --release --locked
bin=${CARGO_TARGET_DIR:-target}/release/spotifly
app=target/spotifly.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/spotifly"
icons=$(mktemp -d)/spotifly.iconset
mkdir "$icons"
for n in 16 32 128 256; do
  sips -z $n $n packaging/spotifly.png --out "$icons/icon_${n}x$n.png" >/dev/null
  sips -z $((n * 2)) $((n * 2)) packaging/spotifly.png --out "$icons/icon_${n}x$n@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/spotifly.icns"
rm -r "$(dirname "$icons")"
cat > "$app/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.spotifly</string>
<key>CFBundleName</key><string>spotifly</string>
<key>CFBundleExecutable</key><string>spotifly</string>
<key>CFBundleIconFile</key><string>spotifly</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAudioCaptureUsageDescription</key><string>Lets visualizers react to the music spotifly is playing. Nothing is recorded.</string>
<key>NSLocalNetworkUsageDescription</key><string>Lets you pair with Spotify on your phone.</string>
<key>NSBonjourServices</key><array><string>_spotify-connect._tcp</string></array>
</dict></plist>
P
codesign --force --sign - "$app"
echo "$app"

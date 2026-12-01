#!/bin/sh
# Builds target/gpui-spot.app. macOS only grants audio access (for the equalizer
# and visualizers) to an app bundle that explains why it wants it.
set -eu
cd "$(dirname -- "$0")/.."
sh scripts/setup-gpui.sh
cargo build --release
bin=${CARGO_TARGET_DIR:-target}/release/gpui-spot
app=target/gpui-spot.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$bin" "$app/Contents/MacOS/gpui-spot"
cat > "$app/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.gpui-spot</string>
<key>CFBundleName</key><string>gpui-spot</string>
<key>CFBundleExecutable</key><string>gpui-spot</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAudioCaptureUsageDescription</key><string>Lets the equalizer and visualizers work on the music gpui-spot is playing. Nothing is recorded.</string>
<key>NSLocalNetworkUsageDescription</key><string>Lets you pair with Spotify on your phone.</string>
<key>NSBonjourServices</key><array><string>_spotify-connect._tcp</string></array>
</dict></plist>
P
codesign --force --sign - "$app"
echo "$app"

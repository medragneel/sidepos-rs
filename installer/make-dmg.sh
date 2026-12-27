#!/bin/bash
# Builds sidePos.app and a drag-to-Applications .dmg. Run on macOS from the repo root, after
#   cargo build --release -p sidepos-app
# Usage: installer/make-dmg.sh [arch-label] [binary]
#   arch-label  default: output of `uname -m` (x86_64 or arm64)
#   binary      default: target/release/sidepos (for a cross build: target/aarch64-apple-darwin/release/sidepos)
set -euo pipefail

arch="${1:-$(uname -m)}"
bin="${2:-target/release/sidepos}"
version=$(grep -m1 '^version' crates/sidepos-app/Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
out="dist"
app="$out/sidePos.app"
dmg="$out/sidePos-$version-macos-$arch.dmg"

rm -rf "$app" "$dmg" "$out/dmg-root" "$out/sidepos.iconset"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out"

[ -f "$bin" ] || { echo "binary not found: $bin" >&2; exit 1; }
cp "$bin" "$app/Contents/MacOS/sidepos"

# Icon: build an .icns from the 512 px logo.
iconset="$out/sidepos.iconset"
mkdir -p "$iconset"
src=packaging/sidepos-512.png
for s in 16 32 128 256 512; do
  sips -z $s $s "$src" --out "$iconset/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  if [ $d -le 512 ]; then sips -z $d $d "$src" --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null; fi
done
cp "$src" "$iconset/icon_256x256@2x.png"   # 512 px
sips -z 512 512 "$src" --out "$iconset/icon_512x512.png" >/dev/null
iconutil -c icns "$iconset" -o "$app/Contents/Resources/sidepos.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>sidePos</string>
  <key>CFBundleDisplayName</key><string>sidePos</string>
  <key>CFBundleIdentifier</key><string>com.sidepos.app</string>
  <key>CFBundleExecutable</key><string>sidepos</string>
  <key>CFBundleIconFile</key><string>sidepos</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.business</string>
</dict>
</plist>
PLIST

# Ad-hoc signature (no paid Apple account): lets the app run, but Gatekeeper still asks on first launch.
# Set MACOS_SIGN_IDENTITY to a "Developer ID Application: ..." identity to sign properly.
codesign --force --deep --sign "${MACOS_SIGN_IDENTITY:--}" "$app"

# The disk image: the app plus an Applications shortcut to drag it onto.
root="$out/dmg-root"
mkdir -p "$root"
cp -R "$app" "$root/"
ln -s /Applications "$root/Applications"
hdiutil create -volname "sidePos $version" -srcfolder "$root" -ov -format UDZO "$dmg"
rm -rf "$root" "$iconset"
echo "Built $dmg"

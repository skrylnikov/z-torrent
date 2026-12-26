#!/bin/sh
set -eu
cd "$(dirname "$0")"
profile=${1:-release}
case "$profile" in
  release) cargo build --locked --release ;;
  debug) cargo build --locked ;;
  *) exit 2 ;;
esac
out="${CARGO_TARGET_DIR:-../../target}/$profile"
app="${ZT_STAGE:-$out}/Z-Torrent.app"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
echo "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'
mkdir -p "$app/Contents/MacOS"
mkdir -p "$app/Contents/Resources"
cp icons/app.icns "$app/Contents/Resources/app.icns"
cp "$out/z-torrent-desktop" "$app/Contents/MacOS/.new"
mv "$app/Contents/MacOS/.new" "$app/Contents/MacOS/z-torrent-desktop"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIconFile</key><string>app.icns</string>
<key>CFBundleExecutable</key><string>z-torrent-desktop</string>
<key>CFBundleName</key><string>Z-Torrent</string>
<key>CFBundleIdentifier</key><string>dev.dskr.z-torrent</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleURLTypes</key><array><dict>
<key>CFBundleURLName</key><string>BitTorrent Magnet</string>
<key>CFBundleURLSchemes</key><array><string>magnet</string></array>
<key>CFBundleTypeRole</key><string>Viewer</string>
</dict></array>
<key>CFBundleDocumentTypes</key><array><dict>
<key>CFBundleTypeName</key><string>BitTorrent</string>
<key>CFBundleTypeRole</key><string>Viewer</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>org.bittorrent.torrent</string></array>
<key>CFBundleTypeExtensions</key><array><string>torrent</string></array>
</dict></array>
<key>UTImportedTypeDeclarations</key><array><dict>
<key>UTTypeIdentifier</key><string>org.bittorrent.torrent</string>
<key>UTTypeConformsTo</key><array><string>public.data</string></array>
<key>UTTypeTagSpecification</key><dict>
<key>public.filename-extension</key><array><string>torrent</string></array>
<key>public.mime-type</key><string>application/x-bittorrent</string>
</dict></dict></array>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
if [ -n "${ZT_IDENTITY:-}" ]; then
  : "${ZT_STAGE:?use dist-macos.sh}" "${ZT_PUBLIC_KEY:?}" "${ZT_SPARKLE:?}"
  plist="$app/Contents/Info.plist"
  plutil -insert SUPublicEDKey -string "$ZT_PUBLIC_KEY" "$plist"
  plutil -insert SUFeedURL -string https://github.com/skrylnikov/z-torrent/releases/download/desktop-updates/appcast.xml "$plist"
  plutil -insert SUEnableAutomaticChecks -bool YES "$plist"
  plutil -insert SUAllowsAutomaticUpdates -bool NO "$plist"
  fw="$app/Contents/Frameworks/Sparkle.framework"
  mkdir -p "$app/Contents/Frameworks"
  ditto "$ZT_SPARKLE/Sparkle.framework" "$fw"
  mkdir -p "$app/Contents/Resources"
  cp "$ZT_SPARKLE/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE.txt"
  sign() { codesign --force --timestamp --options runtime --sign "$ZT_IDENTITY" "$1"; }
  base="$fw/Versions/B"
  for helper in "$base"/XPCServices/*.xpc "$base/Autoupdate" "$base/Updater.app"; do
    sign "$helper"
  done
  sign "$fw"
  sign "$app"
else
  codesign --force --sign - "$app"
fi
plutil -lint "$app/Contents/Info.plist"
codesign --verify --deep --strict "$app"

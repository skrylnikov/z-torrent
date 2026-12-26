#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p target/dist
work=$(mktemp -d "$PWD/target/dist-work.XXXXXX")
trap 'rm -rf "$work"' EXIT
export ZT_STAGE="$work/image"
if [[ -n ${ZT_IDENTITY:-} ]]; then
  : "${ZT_NOTARY_PROFILE:?}" "${ZT_PUBLIC_KEY:?}"
  [[ $(uname -m) == arm64 && $ZT_IDENTITY == "Developer ID Application: "* ]]
  export ZT_SPARKLE="$work/sparkle"
  ./fetch-sparkle.sh "$ZT_SPARKLE"
  ./smoke-sparkle.sh "$ZT_SPARKLE"
  [[ $("$ZT_SPARKLE/bin/generate_keys" -p) == "$ZT_PUBLIC_KEY" ]]
fi
./bundle-macos.sh release
app="$ZT_STAGE/Z-Torrent.app"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
name="Z-Torrent-$version-macos-$(uname -m)"
mkdir "$work/out"
cd "$work/out"
notarize() {
  xcrun notarytool submit "$1" --keychain-profile "$ZT_NOTARY_PROFILE" --wait
  xcrun stapler staple "$2"
  xcrun stapler validate "$2"
}
if [[ -n ${ZT_IDENTITY:-} ]]; then
  ditto -c -k --keepParent "$app" "$work/submit.zip"
  notarize "$work/submit.zip" "$app"
  spctl --assess --type execute "$app"
else
  name="$name-local"
fi
ditto -c -k --keepParent "$app" "$name.zip"
ln -s /Applications "$ZT_STAGE/Applications"
hdiutil create -quiet -volname Z-Torrent -srcfolder "$ZT_STAGE" -format UDZO "$name.dmg"
if [[ -n ${ZT_IDENTITY:-} ]]; then
  codesign --timestamp --sign "$ZT_IDENTITY" "$name.dmg"
  notarize "$name.dmg" "$name.dmg"
  mkdir "$work/feed"
  cp "$name.zip" "$work/feed/"
  "$ZT_SPARKLE/bin/generate_appcast" --download-url-prefix "https://github.com/skrylnikov/z-torrent/releases/download/desktop-v$version/" "$work/feed"
  cp "$work/feed/appcast.xml" .
  xmllint --noout appcast.xml
  grep -q 'sparkle:edSignature=' appcast.xml
fi
hdiutil verify -quiet "$name.dmg"
unzip -tq "$name.zip"
shasum -a 256 "$name.zip" "$name.dmg" > "$name.sha256"
dest="../../dist/$name"
mkdir -p "$dest"
mv ./* "$dest/"
ls -lh "$dest"

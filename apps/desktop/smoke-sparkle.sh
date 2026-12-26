#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
sparkle=${1:?pass the extracted Sparkle release directory}
cargo build --locked --example sparkle_smoke
work=$(mktemp -d "$PWD/target/smoke.XXXXXX")
trap 'rm -rf "$work"' EXIT
contents="$work/Smoke.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Frameworks"
ditto "$sparkle/Sparkle.framework" "$contents/Frameworks/Sparkle.framework"
cp "${CARGO_TARGET_DIR:-../../target}/debug/examples/sparkle_smoke" "$contents/MacOS/Smoke"
plist="$contents/Info.plist"
plutil -create xml1 "$plist"
plutil -insert CFBundleExecutable -string Smoke "$plist"
plutil -insert CFBundleIdentifier -string dev.dskr.ztorrent.smoke "$plist"
plutil -insert CFBundleVersion -string 1 "$plist"
plutil -insert SUFeedURL -string https://example.invalid/appcast.xml "$plist"
plutil -insert SUPublicEDKey -string AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA= "$plist"
plutil -insert SUEnableAutomaticChecks -bool NO "$plist"
codesign --force --sign - "$work/Smoke.app"
"$contents/MacOS/Smoke"

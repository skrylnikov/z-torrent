#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --release --locked -p ztorrent-extension-host
cargo build --release --locked -p transmission -p queue-panel -p media-player -p disk-analyzer -p ratio-monitor -p torrent-dashboard -p auto-cleaner -p watch-folder --target wasm32-unknown-unknown
for package in transmission queue-panel media-player disk-analyzer ratio-monitor torrent-dashboard auto-cleaner watch-folder; do
    module=$(echo "$package" | tr '-' '_')
    "${PYTHON:-python3}" sdk/pack.py "$package/manifest.json" \
        "target/wasm32-unknown-unknown/release/$module.wasm" "target/release/$package.zext"
done
"${PYTHON:-python3}" package.py

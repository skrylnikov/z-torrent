#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --release --locked -p ztorrent-extension-host
official=$("${PYTHON:-python3}" catalog.py)
packages="$official queue-panel"
set --
for package in $packages; do
    set -- "$@" -p "$package"
done
cargo build --release --locked "$@" --target wasm32-unknown-unknown
for package in $packages; do
    module=$(echo "$package" | tr '-' '_')
    "${PYTHON:-python3}" sdk/pack.py "$package/manifest.json" \
        "target/wasm32-unknown-unknown/release/$module.wasm" "target/release/$package.zext"
done
"${PYTHON:-python3}" -B package.py

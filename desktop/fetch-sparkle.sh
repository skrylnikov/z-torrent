#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p target
work=$(mktemp -d "$PWD/target/fetch.XXXXXX")
trap 'rm -rf "$work"' EXIT
ZT_SPARKLE=${1:?pass an unused destination directory}
mkdir "$ZT_SPARKLE"
archive=target/Sparkle-2.11.1.tar.xz
if [[ ! -f $archive ]]; then
  curl -fLSs --retry 3 https://github.com/sparkle-project/Sparkle/releases/download/2.11.1/Sparkle-2.11.1.tar.xz -o "$work/archive"
  mv "$work/archive" "$archive"
fi
echo "d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98  $archive" | shasum -a 256 -c -
tar xf "$archive" -C "$ZT_SPARKLE"

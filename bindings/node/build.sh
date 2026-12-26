#!/usr/bin/env bash
# Run from the repository root with the pinned libdatachannel checkout in native/.deps/rtc.
set -euo pipefail
prefix="$PWD/native/.deps"
args=()
if [[ "$(uname -s)" == Darwin ]]; then
  args+=("-DOPENSSL_ROOT_DIR=$(brew --prefix openssl@3)" -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0)
fi
cmake -S "$prefix/rtc" -B "$prefix/build" -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib \
  -DNO_TESTS=ON -DNO_EXAMPLES=ON -DNO_MEDIA=ON -DCMAKE_POLICY_VERSION_MINIMUM=3.5 "${args[@]}"
cmake --build "$prefix/build" --parallel 3 --target install
cp "$prefix/rtc/LICENSE" "$prefix/libdatachannel-LICENSE"
make -C native node
python3 bindings/node/pack.py --expected "@z-torrent/native-$1"

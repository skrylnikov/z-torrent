#!/usr/bin/env bash
set -euo pipefail
make -C native node
python3 bindings/node/pack.py --expected "@z-torrent/native-$1"

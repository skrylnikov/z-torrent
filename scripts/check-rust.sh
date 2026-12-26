#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

for manifest in Cargo.toml crates/engine/Cargo.toml extensions/Cargo.toml; do
  cargo fmt --manifest-path "$manifest" --all --check
  cargo clippy --manifest-path "$manifest" --locked --workspace --all-targets -- \
    -D warnings \
    -W clippy::assigning_clones \
    -W clippy::format_collect \
    -W clippy::format_push_string \
    -W clippy::inefficient_to_string \
    -W clippy::naive_bytecount
done

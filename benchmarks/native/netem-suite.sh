#!/usr/bin/env bash
set -euo pipefail
dest=${1:?provide a new results directory}
mkdir "$dest"
profile() {
    local name=$1
    shift
    echo "Running $name"
    bash "$(dirname "$0")/netem.sh" "$@" --piece-kib 256 --json "$dest/$name.json"
}

clients=(--receivers native rasterbar transmission)
profile medium 50 44 0 --mib 16 --runs 3 "${clients[@]}"
profile slow 5 150 0 --mib 3 --runs 1 "${clients[@]}"
profile fast 1000 2 0 --mib 64 --runs 1 "${clients[@]}"
profile gig 10000 1 0 --mib 128 --runs 1 --receivers native rasterbar
profile lossy 20 80 0.5 --mib 4 --runs 1 "${clients[@]}"
profile swarm 50 44 0 --mib 8 --runs 1 --seeds 4 --seed-mbps 10 5 20 25 --drop-ms 700
profile stall 50 44 0 --mib 8 --runs 1 --seeds 3 --seed-mbps 0.132 15 35 --drop-ms 1000
profile seek 50 44 0 --mib 16 --runs 1 --seeds 4 --seek-percent 80
profile crowd 100 30 0 --mib 32 --runs 1 --seeds 100
profile edge 5 300 5 --mib 1 --runs 1

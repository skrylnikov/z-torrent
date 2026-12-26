#!/usr/bin/env bash
set -euo pipefail
dest=${1:?provide a new results directory}
receivers=(native)
if [[ $# == 2 && $2 == --compare ]]; then
    export ZT_DISTINCT_IPS=1
    receivers+=(rasterbar transmission)
elif [[ $# != 1 ]]; then
    echo "Usage: bash netem-swarm.sh directory [--compare]" >&2
    exit 2
fi
mkdir "$dest"
profile() {
    echo "100 Mbit/s receiver, $1 seeds, $2 MiB"
    bash "$(dirname "$0")/netem.sh" 100 44 0 --seeds "$1" \
        --seed-mbps 6 2 9 4 1 8 3 10 5 7 --mib "$2" --runs "$3" --piece-kib 256 \
        --receivers "${receivers[@]}" --json "$dest/$4.json"
}
for count in 10 20 40 80; do
    profile "$count" 32 3 "$count"
done
profile 40 128 1 long

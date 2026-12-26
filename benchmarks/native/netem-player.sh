#!/usr/bin/env bash
# Independent network namespaces share the host CPU and disk.
set -euo pipefail
dest=${1:?provide a new results directory}
if (( $# > 3 )) || [[ -n ${3:-} && $3 != --parallel ]]; then
    echo "Usage: bash netem-player.sh output-directory [seconds [--parallel]]" >&2
    exit 2
fi
mkdir "$dest"
profiles=(hd uhd remux deficit churn seek partial loss)
pids=()
for i in "${!profiles[@]}"; do
    name=${profiles[i]}
    link=(100 44 0)
    if [[ $name == loss ]]; then link=(100 150 1); fi
    order=()
    if (( i % 2 )); then order=(--reverse); fi
    bash "$(dirname "$0")/netem.sh" "${link[@]}" --player --profile "$name" \
        --seconds "${2:-120}" "${order[@]}" --json "$dest/$name.json" >"$dest/$name.log" 2>&1 &
    pid=$!
    if [[ ${3:-} == --parallel ]]; then
        pids+=("$pid")
    else
        wait "$pid" || { cat "$dest/$name.log"; exit 1; }
    fi
done
status=0
for pid in "${pids[@]}"; do wait "$pid" || status=1; done
if (( status )); then
    cat "$dest"/*.log
    exit "$status"
fi
"${PYTHON:-python3}" "$(dirname "$0")/player_report.py" "$dest"

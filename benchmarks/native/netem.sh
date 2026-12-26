#!/usr/bin/env bash
# Only the loopback interface in a fresh network namespace is modified.
set -euo pipefail
if [[ $# -lt 3 || $EUID == 0 ]]; then
    echo "Run as a regular user: bash netem.sh MBIT RTT_MS LOSS_PERCENT [wan.py options]" >&2
    exit 2
fi
rate=$1 rtt=$2 loss=$3
shift 3
[[ $rate =~ ^[1-9][0-9]{0,4}$ && $rtt =~ ^[0-9]{1,4}$ && $loss =~ ^[0-9]{1,2}([.][0-9]+)?$ ]] || exit 2
runner=wan.py
stress=0
if [[ ${1:-} == --player ]]; then
    runner=player.py
    export ZT_DISTINCT_IPS=1
    shift
elif [[ ${1:-} == --rotation || ${1:-} == --stress ]]; then
    if [[ $1 == --stress ]]; then stress=1; fi
    runner=rotation.py
    export ZT_ROTATION=1
    shift
fi
delay=$((10#$rtt * 500))
python=$(command -v "${PYTHON:-python3}")
exec sudo -n unshare --net -- bash -ec '
    ip link set lo mtu 1500 up
    if [[ $7 == 1 ]]; then
        ip addr add 10.77.0.1/32 dev lo
        ip route add local 10.77.0.0/16 dev lo src 10.77.0.1
    fi
    if [[ $6 == 1 ]]; then
        # Give each simultaneous seed a distinct address inside this namespace.
        nft add table ip swarm
        nft "add chain ip swarm post { type nat hook postrouting priority srcnat; }"
        map=""
        for i in {0..127}; do map+="${map:+, }$i : 127.1.0.$((i+1))"; done
        nft "add rule ip swarm post oifname lo tcp dport 51419 snat to numgen inc mod 128 map { $map }"
    fi
    ethtool -K lo tso off gso off gro off >/dev/null
    tc qdisc add dev lo root handle 1: prio bands 3 priomap 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
    for band in 2 3; do
        field=dst_port
        if [[ $band == 3 ]]; then field=src_port; fi
        tc filter add dev lo parent 1: protocol ip pref "$band" flower ip_proto tcp "$field" 51419 classid "1:$band"
        tc qdisc add dev lo parent "1:$band" netem limit 50000 delay "${1}us" loss random "${2}%" rate "${3}mbit"
    done
    uid=$4 gid=$5 profile="$3 $(($1 / 500)) $2"
    distinct=$6
    stress=$8
    delay=$1 loss=$2 rate=$3
    shift 8
    run() {
        exec setpriv --reuid="$uid" --regid="$gid" --init-groups --no-new-privs --reset-env env ZT_DISTINCT_IPS="$distinct" ZT_NETEM="$profile" ZT_STRESS="$stress" "$@"
    }
    if [[ $stress == 0 ]]; then run "$@"; fi

    # Only these fixed changes are accepted from the unprivileged runner.
    change() {
        for band in 2 3; do
            tc qdisc change dev lo parent "1:$band" netem limit 50000 delay "${1}us" loss random "${2}%" rate "${3}mbit"
        done
    }
    coproc BENCH { run "$@"; }
    pid=$BENCH_PID
    exec 3<&"${BENCH[0]}" 4>&"${BENCH[1]}"
    while IFS= read -r line <&3; do
        case "$line" in
            ZT:loss) change "$delay" 1 "$rate" ;;
            ZT:latency) change 120000 "$loss" "$rate" ;;
            ZT:bandwidth) change "$delay" "$loss" 25 ;;
            ZT:restore) change "$delay" "$loss" "$rate" ;;
            *) echo "$line"; continue ;;
        esac
        echo applied >&4
    done
    wait "$pid"
' netem "$delay" "$loss" "$rate" "$(id -u)" "$(id -g)" "${ZT_DISTINCT_IPS:-0}" "${ZT_ROTATION:-0}" "$stress" "$python" \
    "$(dirname "$0")/$runner" --loopback "$@" --port 51419

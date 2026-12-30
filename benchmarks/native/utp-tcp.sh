#!/usr/bin/env bash
# All traffic stays on loopback in a disposable Linux network namespace.
set -euo pipefail
if [[ $EUID == 0 || $# -lt 2 || ! $2 =~ ^[1-9][0-9]*$ ]]; then
    echo "Usage as a regular user: bash utp-tcp.sh TRANSFER ROUNDS [CONTROLLER ...]" >&2
    exit 2
fi
exec sudo -n unshare --net -- bash -ec '
    ip link set lo mtu 1500 up
    ethtool -K lo tso off gso off gro off >/dev/null
    tc qdisc add dev lo root handle 1: prio bands 3 priomap 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0
    for band in 2 3; do
        port=51419 rate=20 field=src_port
        if [[ $band == 3 ]]; then port=51418 rate=5 field=dst_port; fi
        tc filter add dev lo parent 1: protocol ip pref 1 flower ip_proto udp src_port "$port" classid "1:$band"
        tc filter add dev lo parent 1: protocol ip pref 2 flower ip_proto tcp "$field" 51419 classid "1:$band"
        tc qdisc add dev lo parent "1:$band" netem limit 256 delay 30ms rate "${rate}mbit"
    done
    exec setpriv --reuid="$1" --regid="$2" --init-groups --no-new-privs --reset-env "$3" "$4" "${@:5}"
' utp-tcp "$(id -u)" "$(id -g)" "$(command -v python3)" "$(dirname "$0")/utp-tcp.py" "$@"

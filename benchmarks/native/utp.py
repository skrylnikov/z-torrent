"""Compare µTP binaries through the same seeded relay, alternating run order."""
import argparse
import json
import math
from pathlib import Path
import subprocess

from lte import HOST, relay

CONTROLLERS = ["cubic", "paced", "bbr", "ledbat", "hybrid"]


def retries(data):
    # One 1 MiB transfer fits in a single 16-bit sequence space, even at the initial MSS.
    sent = {}
    delays = []
    for seq, elapsed in data:
        if seq in sent:
            delays.append(round((elapsed - sent[seq]) * 1000))
        sent[seq] = elapsed
    return delays


def percentiles(samples):
    ordered = sorted(samples)
    return {f"p{p}": round(ordered[math.ceil(len(ordered) * p / 100) - 1], 2)
            for p in (50, 95, 99)}


def transfer(binary, profile, seed, controller=None, ports=(0, 0)):
    extra = [controller] if controller else []
    with relay(profile, seed, ports) as link, subprocess.Popen(
            [binary, str(link.ports[1]), *extra], text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        try:
            link.links[0].utp_data = []
            link.links[0].queue_ms = []
            link.peers[0] = (HOST, int(proc.stdout.readline()))
            output = proc.communicate("\n", timeout=30)[0]
        finally:
            if proc.poll() is None:
                proc.kill()
        if proc.returncode:
            raise RuntimeError(f"{binary} failed with {proc.returncode}")
        small, medium, full = map(int, output.split())
        return dict(binary=Path(binary).name, ms_32k=small, ms_256k=medium,
                    ms_1m=full, controller=controller, queue_ms=percentiles(link.links[0].queue_ms),
                    retry_ms=retries(link.links[0].utp_data), network=link.report())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rounds", type=int)
    parser.add_argument("profiles")
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--controllers", nargs="+", choices=CONTROLLERS)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("rounds must be positive")
    cases = [(path, kind) for path in args.binaries for kind in args.controllers or [None]]
    for name in args.profiles.split(","):
        for trial in range(1, args.rounds + 1):
            for path, kind in cases:
                print(json.dumps(transfer(path, name, trial, kind)), flush=True)
            cases.append(cases.pop(0))

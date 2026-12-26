"""WebRTC-only session throughput with a private WebSocket tracker."""
import argparse
import json
import os
from pathlib import Path
import sys
import tempfile
import time

root = Path(__file__).resolve().parents[2]
sys.path.extend([str(root / "bindings/python"), str(root / "tests/native")])
from session import Session
from metainfo import fixture

options = dict(engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False,
               tcp=False, webrtc=True, ice_servers=[], trackers=True, utp=False,
               local_discovery=False, nat_pmp=False, upnp=False)


def trial(url, mib, backend):
    settings = dict(options)
    if backend == "rtc":
        settings["rtc_host"] = "127.0.0.1"
    data = os.urandom((mib << 20) + 17)
    meta, _ = fixture(data, 256 << 10)
    meta = b"d8:announce%d:" % len(url) + url + meta[1:]
    with tempfile.TemporaryDirectory() as src, tempfile.TemporaryDirectory() as dst, \
            Session(src, **settings) as seed, Session(dst, **settings) as receiver:
        for peer in (seed, receiver):
            if peer.call("info").get("webrtc_backend", "libdatachannel") != backend:
                raise RuntimeError("wrong WebRTC backend")
        Path(src, "x").write_bytes(data)
        seed.call("add", meta, overwrite=True)
        time.sleep(0.5)
        start = time.monotonic()
        tid = receiver.call("add", meta)["id"]
        first = None
        while True:
            stats = receiver.call("status", id=tid)["stats"]
            now = time.monotonic()
            if stats["error"] or now - start > 20 + mib:
                raise RuntimeError(stats)
            if first is None and stats["received_bytes"]:
                first = now, stats["received_bytes"], time.process_time()
            if stats["finished"]:
                break
            time.sleep(0.005)
        cpu = time.process_time()
        if Path(dst, "x").read_bytes() != data or not first or now == first[0]:
            raise RuntimeError("incorrect or insufficient WebRTC payload")
        active = (len(data) - first[1]) / (1 << 20)
        return dict(backend=backend, mib=mib, startup_ms=round((first[0]-start)*1000),
                    total_s=round(now-start, 3), active_mib_s=round(active/(now-first[0]), 2),
                    cpu_ms_mib=round((cpu-first[2])*1000/active, 2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("url")
    parser.add_argument("--mib", type=int, default=64)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--backend", choices=["libdatachannel", "rtc", "both"], default="libdatachannel")
    args = parser.parse_args()
    order = ["libdatachannel", "rtc"] if args.backend == "both" else [args.backend]
    for _ in range(args.runs):
        for backend in order:
            print(json.dumps(trial(args.url.encode(), args.mib, backend)), flush=True)
        order.reverse()

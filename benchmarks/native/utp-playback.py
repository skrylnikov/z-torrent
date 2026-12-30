"""Measure µTP prefetch while consuming verified pieces at a fixed media rate."""
import argparse
import json
from pathlib import Path
import tempfile
import time

from lte import HOST, PROFILES, relay
from player import PIECE, fixture, piece_bytes, play
from rtc import Session, options


def trial(root, profile, seed, rate):
    count = 128
    meta = fixture(root, count, False)
    local = dict(options, utp=True, webrtc=False, trackers=False, utp_fast_start=True)
    with Session(root / "0", **local, utp_hybrid=True) as source, \
            Session(root / "down", **local, playback_bps=rate) as receiver, \
            relay(profile, seed) as link:
        source.call("add", meta, overwrite=True)
        link.peers[0] = (HOST, int(source.call("info")["listen"].split(":")[1]))
        start = time.monotonic()
        tid = receiver.call("add", meta, peers=[f"{HOST}:{link.ports[1]}"])["id"]

        def read(i, seek, refresh):
            return receiver.call("read", id=tid, file=0, offset=i * PIECE,
                                 length=PIECE, timeout_ms=15000)

        result = play(read, rate, count, 8, False, start)
        stats = receiver.call("status", id=tid)["stats"]
        assert not stats["error"] and stats["progress_bytes"] >= result["verified_bytes"]
        seek = time.monotonic()
        if read(count - 2, True, False) != piece_bytes(count - 2):
            raise ValueError("incorrect data after seek")
        return dict(result, received_bytes=stats["received_bytes"], playback_bps=rate,
                    seek_ms=(time.monotonic() - seek) * 1000, network=link.report())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile", choices=PROFILES)
    parser.add_argument("seed", type=int)
    parser.add_argument("--rate", type=int, default=2 * PIECE, help="bytes per second")
    args = parser.parse_args()
    if not 0 < args.rate <= 8 * PIECE:
        parser.error("rate must be positive and leave room for the seek")
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(trial(Path(tmp), args.profile, args.seed, args.rate)))

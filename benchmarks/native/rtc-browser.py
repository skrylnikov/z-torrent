"""One private tracker per Rust session isolates each browser connection."""
from contextlib import ExitStack
from pathlib import Path
import json
import os
import sys
import time

from rtc import Session, options


def run(root, host, direction, urls):
    source = (root / "payload").read_bytes()
    meta = (root / "meta").read_bytes()
    seed = direction == "download"
    adaptive = os.getenv("ZT_RTC_WINDOW") == "adaptive"
    settings = dict(options, rtc_host=host)
    if adaptive:
        settings["rtc_adaptive"] = True
    with ExitStack() as stack:
        jobs = []
        for i, url in enumerate(urls):
            path = root / str(i)
            path.mkdir()
            if seed:
                (path / "file.bin").write_bytes(source)
            client = stack.enter_context(Session(path, **settings))
            if client.call("info")["webrtc_backend"] != "rtc":
                raise RuntimeError("rtc backend required")
            jobs.append((client, path, url.encode()))
        ids = []
        for client, _, url in jobs:
            torrent = b"d8:announce%d:" % len(url) + url + meta[1:]
            ids.append(client.call("add", torrent, overwrite=seed)["id"])
        if seed:
            # The browser validates the hash before releasing all seeders.
            if sys.stdin.readline().strip() != "done":
                raise RuntimeError("browser stopped early")
            if adaptive:
                print(json.dumps([client.call("info")["rtc_window"] for client, _, _ in jobs]))
            return
        start = None
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline:
            stats = [c.call("status", id=tid)["stats"] for (c, _, _), tid in zip(jobs, ids)]
            now = time.monotonic()
            if any(s["error"] for s in stats):
                raise RuntimeError(stats)
            received = sum(s["received_bytes"] for s in stats)
            if start is None and received:
                start, initial = now, received
            if all(s["finished"] for s in stats):
                if start is None or now <= start:
                    raise RuntimeError("Not enough samples, increase the payload size")
                rate = (len(source) * len(jobs) - initial) / (now - start) / 2**20
                for _, path, _ in jobs:
                    if (path / "file.bin").read_bytes() != source:
                        raise ValueError("payload mismatch")
                print(round(rate, 2))
                return
            time.sleep(0.005)
        raise TimeoutError(stats)


if __name__ == "__main__":
    run(Path(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4:])

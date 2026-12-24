"""A small ctypes host. All peer and tracker traffic stays inside the library."""
import ctypes as c
import hashlib
import os
from pathlib import Path
import sys
import time

from abi import connect, inspect, ip, tracker, tracker_accept, transfer, worker


def main():
    _, mode, endpoint, path, role = sys.argv
    source = mode == "seed"
    torrent = Path(path, "meta.torrent").read_bytes()
    size = inspect(torrent, len(torrent), c.create_string_buffer(20), 20)
    assert size
    data = Path(path, "payload").read_bytes() if source else c.create_string_buffer(size)
    peer_id = os.urandom(20)
    if endpoint.isdecimal():
        h = connect(ip, len(ip), int(endpoint))
    else:
        url = endpoint.encode()
        join = tracker_accept if role == "accept" else tracker
        h = join(url, len(url), torrent, len(torrent), peer_id, 20, int(source))
    start, cpu = time.monotonic(), time.process_time()
    transfer(h, source, torrent, data, peer_id)
    print(mode, "wall", round(time.monotonic() - start, 4), "cpu", round(time.process_time() - cpu, 4))
    if not source:
        print(hashlib.sha256(data).hexdigest())


if __name__ == "__main__":
    with worker():
        main()


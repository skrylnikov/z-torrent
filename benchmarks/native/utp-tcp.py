"""One real TCP download sharing the netem queue with the µTP relay."""
from concurrent.futures import ThreadPoolExecutor
import json
import select
import socket
import subprocess
import sys
import threading
import time

from utp import CONTROLLERS, HOST, transfer


def download(sender, receiver, stop):
    payload = bytes(65536)
    received = 0
    sender.setblocking(False)
    start = time.monotonic()
    while not stop.is_set():
        readable, writable, _ = select.select([receiver], [sender], [], 0.05)
        if readable:
            received += len(receiver.recv(len(payload)))
        if writable:
            sender.send(payload)
    return received * 8 / (time.monotonic() - start) / 1e6


def compete(binary, kind, seed):
    stop = threading.Event()
    with socket.create_server((HOST, 51419)) as listener, \
            socket.create_connection(listener.getsockname(), timeout=5) as receiver, \
            listener.accept()[0] as sender, ThreadPoolExecutor(1) as pool:
        flow = pool.submit(download, sender, receiver, stop)
        try:
            row = transfer(binary, "loopback", seed, kind, (51418, 51419))
        except subprocess.TimeoutExpired as exc:
            row = dict(controller=kind, timeout_ms=exc.timeout * 1000)
        else:
            # Only the kernel sees the queues and drops here.
            del row["queue_ms"], row["network"]
        finally:
            stop.set()
        row["tcp_mbps"] = round(flow.result(), 2)
        assert row["tcp_mbps"] > 0
        return dict(round=seed, **row)


if __name__ == "__main__":
    binary, rounds, *controllers = sys.argv[1:]
    controllers = controllers or CONTROLLERS.copy()
    if not set(controllers) <= set(CONTROLLERS):
        raise SystemExit(f"expected controllers from {CONTROLLERS}")
    for seed in range(1, int(rounds) + 1):
        for kind in controllers:
            print(json.dumps(compete(binary, kind, seed)), flush=True)
        controllers.append(controllers.pop(0))

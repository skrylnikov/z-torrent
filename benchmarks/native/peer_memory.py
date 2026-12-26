"""Measure the native receiver separately from loopback peers, one peer per job."""
import argparse
from contextlib import ExitStack
import ctypes
import hashlib
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

BLOCK = bytes(range(256)) * 64
HELLO = b"\x13BitTorrent protocol" + bytes(8)


def simulate():
    with ExitStack() as stack:
        listener = stack.enter_context(socket.socket())
        listener.bind(("127.0.0.1", 0))
        listener.listen(256)
        listener.settimeout(20)
        print(listener.getsockname()[1], flush=True)
        peers = []
        for line in sys.stdin:
            command = line.strip()
            if command == "finish":
                for sock, stream in peers:
                    size, = struct.unpack(">I", stream.read(4))
                    if size != 13 or stream.read(size) != struct.pack(">BIII", 6, 0, 0, len(BLOCK)):
                        raise ValueError("unexpected block request")
                    sock.sendall(struct.pack(">IBII", 9 + len(BLOCK), 7, 0, 0) + BLOCK)
                return
            if command == "unchoke":
                for sock, _ in peers:
                    sock.sendall(b"\0\0\0\2\5\x80\0\0\0\1\1")
            else:
                while len(peers) < int(command):
                    sock = stack.enter_context(listener.accept()[0])
                    sock.settimeout(15)
                    stream = stack.enter_context(sock.makefile("rb"))
                    hello = stream.read(68)
                    if len(hello) != 68 or hello[:20] != HELLO[:20]:
                        raise ValueError("invalid handshake")
                    sock.sendall(HELLO + hello[28:48] + os.urandom(20))
                    if stream.read(11) != b"\0\0\0\2\5\0\0\0\0\1\2":
                        raise ValueError("expected bitfield and interested")
                    peers.append((sock, stream))
            print("ready", flush=True)


def allocated():
    libc = ctypes.CDLL(None)
    if sys.platform == "linux" and hasattr(libc, "mallinfo2"):
        class MallInfo(ctypes.Structure):
            _fields_ = [(name, ctypes.c_size_t) for name in (
                "arena", "ordblks", "smblks", "hblks", "hblkhd", "usmblks",
                "fsmblks", "uordblks", "fordblks", "keepcost",
            )]

        libc.mallinfo2.argtypes = []
        libc.mallinfo2.restype = MallInfo
        info = libc.mallinfo2()
        # glibc accounts for large mmap allocations separately from arena usage.
        return info.uordblks + info.hblkhd
    if sys.platform == "darwin":
        class Stats(ctypes.Structure):
            _fields_ = [("blocks", ctypes.c_uint), ("used", ctypes.c_size_t),
                        ("peak", ctypes.c_size_t), ("allocated", ctypes.c_size_t)]
        stats = Stats()
        libc.malloc_zone_statistics.restype = None
        libc.malloc_zone_statistics(None, ctypes.byref(stats))
        return stats.used
    return None


def measure(stages, cycles):
    os.environ["ZT_RUST_NATIVE_ONLY"] = "1"
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
    from session import Session
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        client = stack.enter_context(Session(root, engine="native", listen="127.0.0.1:0",
                                              ipv4_only=True, dht=False, trackers=False, ut_pex=False))
        for cycle in range(1, cycles + 1):
            run_cycle(client, root, stages, cycle)


def run_cycle(client, root, stages, cycle):
    with subprocess.Popen([sys.executable, __file__, "--simulate"], text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as peers:
        address = "127.0.0.1:" + peers.stdout.readline().strip()
        jobs = []

        def sample(stage, count):
            time.sleep(.2)
            memory = client.call("info")["memory"]
            rss = int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(os.getpid())]))
            if stage == "removed" and (memory["active_bytes"] or memory["cache_bytes"]):
                raise RuntimeError("active buffers or cached pages remain after removal")
            print(json.dumps(dict(cycle=cycle, stage=stage, jobs=len(jobs), peers=count, rss_bytes=rss * 1024,
                                  malloc_bytes=allocated(), memory=memory)), flush=True)

        def command(value, batch=()):
            print(value, file=peers.stdin, flush=True)
            for tid in batch:
                client.call("add_peer", id=tid, addr=address)
            if peers.stdout.readline().strip() != "ready":
                raise RuntimeError("loopback peers failed")

        sample("empty", 0)
        for count in stages:
            for i in range(len(jobs), count):
                name = str(i).encode()
                meta = (b"d4:infod6:lengthi16384e4:name%d:" % len(name) + name
                        + b"12:piece lengthi16384e6:pieces20:" + hashlib.sha1(BLOCK).digest() + b"ee")
                jobs.append(client.call("add", meta)["id"])
            sample("active", 0)
        previous = 0
        for count in stages:
            while previous < count:
                end = min(previous + 32, count)
                command(end, jobs[previous:end])
                previous = end
            sample("connected", count)
        command("unchoke")
        deadline = time.monotonic() + 10
        while client.call("info")["memory"]["active_bytes"] != len(jobs) * len(BLOCK):
            if time.monotonic() > deadline:
                raise TimeoutError("not all peers received requests")
            time.sleep(.01)
        sample("requested", len(jobs))
        print("finish", file=peers.stdin, flush=True)
        if peers.wait(timeout=30):
            raise RuntimeError("transfer failed")
        for i, tid in enumerate(jobs):
            client.call("wait", id=tid, timeout_ms=5000)
            if (root / str(i)).read_bytes() != BLOCK:
                raise ValueError("payload mismatch")
        sample("finished", 0)
        for i, tid in enumerate(jobs):
            client.call("remove", id=tid)
            (root / str(i)).unlink()
        jobs.clear()
        sample("removed", 0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--simulate", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--jobs", type=int, nargs="+", default=[100, 500, 1000])
    parser.add_argument("--cycles", type=int, default=1)
    args = parser.parse_args()
    if args.simulate:
        simulate()
    elif args.cycles < 1:
        parser.error("use a positive cycle count")
    elif min(args.jobs) < 1 or max(args.jobs) > 2048:
        parser.error("use 1–2048 jobs")
    else:
        measure(sorted(set(args.jobs)), args.cycles)

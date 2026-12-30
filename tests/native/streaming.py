"""Piece scheduling, read-ahead and non-file storage via the public ABI."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import tempfile
from threading import Event
import time
from urllib.request import Request, urlopen
from urllib.error import HTTPError

from scheduler import BLOCK, LOCAL, Peer, Session, SessionError, fixture, msg, swarm


def ranges(root):
    data = os.urandom(12 * BLOCK)
    meta, digest = fixture(data, BLOCK)
    opts = dict(**LOCAL, state_dir=str(root / "state"))
    with Session(root / "files", **opts) as client:
        tid = client.call("add", meta, paused=True, only_files=[])["id"]
        client.call("select_pieces", id=tid, start=2, end=9, priority=2)
        client.call("deselect_pieces", id=tid, start=4, end=6)
        client.call("select_pieces", id=tid, start=7, end=8, priority=9)
        try:
            client.call("critical", id=tid, start=9, end=12)
            raise AssertionError("invalid index")
        except SessionError:
            pass
    with Session(root / "files", **opts, http_listen="127.0.0.1:0") as client, ExitStack() as stack:
        tid = client.call("list")[0]["id"]
        status = client.call("status", id=tid)
        assert status["stats"]["remaining_bytes"] == 5 * BLOCK, status
        assert len(status["piece_ranges"]) == 4
        client.call("critical", id=tid, start=8, end=9)
        client.call("critical", id=tid, start=8, end=8, enabled=False)
        client.call("resume", id=tid)
        addr = client.call("info")["listen"]
        peer = Peer(stack, socket.create_connection(("127.0.0.1", int(addr.split(":")[1]))),
                    digest, True)
        peer.socket.sendall(msg(5, b"\xff\xf0") + msg(1))
        requests = [peer.request() for _ in range(5)]
        assert [req[0] for req in requests] == [9, 7, 8, 2, 3], requests
        for req in requests:
            peer.reply(req, data)
        client.call("wait", id=tid, timeout_ms=3000)
        url = status["files"][0]["stream_url"]
        with urlopen(Request(url, headers={"Range": f"bytes={2*BLOCK}-{4*BLOCK-1}"}), timeout=3) as r:
            assert r.read() == data[2*BLOCK:4*BLOCK]
        try:
            urlopen(url, timeout=3)
            raise AssertionError("unselected HTTP gap exposed")
        except HTTPError as err:
            assert err.code == 404
        client.call("select", id=tid, files=[0])
        status = client.call("status", id=tid)
        assert not status["critical"] and not status["piece_ranges"]
        assert status["stats"]["remaining_bytes"] == 7*BLOCK
    print("Persistent piece ranges, overlap, critical order, HTTP selection passed", flush=True)


class Store:
    def __init__(self):
        self.data = {}

    def read(self, swarm, index, offset, length):
        data = self.data.get((swarm, index))
        return None if data is None else data[offset:offset+length]

    def write(self, swarm, index, data):
        self.data[swarm, index] = data


def seek(root):
    with swarm(root, 12, peers=1) as (client, tid, peers, data), ThreadPoolExecutor(1) as pool:
        peer, = peers
        try:
            client.call("read", id=tid, file=0, offset=BLOCK, length=BLOCK, timeout_ms=40)
            raise AssertionError("unexpected read")
        except SessionError as err:
            assert err.code == -5
        assert client.call("status", id=tid)["read_ahead"] is None
        pending = pool.submit(client.call, "read", id=tid, file=0, offset=7*BLOCK,
                              length=BLOCK, timeout_ms=3000)
        deadline = time.monotonic() + 2
        while client.call("status", id=tid)["read_ahead"] != [8, 8]:
            assert time.monotonic() < deadline
            time.sleep(0.005)
        peer.socket.sendall(msg(5, b"\xff\xf0") + msg(1))
        first = [peer.request() for _ in range(3)]
        assert [r[0] for r in first] == [7, 8, 0], first
        peer.reply(first[0], data)
        assert pending.result() == data[7*BLOCK:8*BLOCK]
    print("Seek and read-ahead wire order, timeout cleanup passed", flush=True)


def ogg_start(root, piece):
    data = os.urandom(10 * piece)
    with Session(root / "seed", **LOCAL) as seed:
        (root / "seed/track.opus").write_bytes(data)
        job = seed.call("seed", path="track.opus", piece_length=piece)
        meta = seed.call("metainfo", id=job["id"])
    tail = 10 - (64 << 10) // piece
    for dest, start, expected in (("audio", 0, [tail, 9]), ("empty", 0, [1, 1]),
                                  ("audio", tail - 1, [tail, 9])):
        with Session(root / f"{dest}-{start}", **LOCAL, http_listen="127.0.0.1:0") as client, ExitStack() as stack:
            tid = client.call("add", meta)["id"]
            addr = client.call("info")["listen"]
            peer = Peer(stack, socket.create_connection(("127.0.0.1", int(addr.split(":")[1]))),
                        bytes.fromhex(job["hash"]), True)
            peer.socket.sendall(msg(5, b"\xff\xc0") + msg(1))
            first = [peer.request() for _ in range(piece // BLOCK)]
            assert all(req[0] == 0 for req in first)
            url = client.call("status", id=tid)["files"][0]["stream_url"]
            req = Request(url, headers={"Range": f"bytes={start*piece}-", "Sec-Fetch-Dest": dest})
            pool = stack.enter_context(ThreadPoolExecutor(1))
            response = pool.submit(urlopen, req, timeout=4)
            deadline = time.monotonic() + 2
            while client.call("status", id=tid)["read_ahead"] != expected:
                assert time.monotonic() < deadline
                time.sleep(0.005)
            for block in first:
                peer.reply(block, data, piece)
            if start:
                for _ in first:
                    block = peer.request()
                    assert block[0] == start
                    peer.reply(block, data, piece)
            assert peer.request()[0] == expected[0]
            with response.result() as stream:
                assert stream.read(piece) == data[start*piece:(start+1)*piece]
    print("Ogg duration probe and sequential HTTP read order passed", flush=True)


def playback_deadlines(root):
    # Piece 2 stays unassigned, so endgame cannot explain the backup.
    with swarm(root, 3, peers=3, playback_bps=2 * BLOCK) as (client, tid, wires, data):
        primary, backup, source = wires
        primary.socket.sendall(msg(5, b"\x40") + msg(1))
        missing = primary.request()
        assert missing[0] == 1
        backup.socket.sendall(msg(5, b"\x40") + msg(1))
        source.socket.sendall(msg(5, b"\x80") + msg(1))
        source.reply(source.request(), data)
        first = client.call("read", id=tid, file=0, offset=0, length=BLOCK, timeout_ms=2000)
        assert first == data[:BLOCK]
        assert client.call("status", id=tid)["read_ahead"] == [1, 2]
        backup.socket.settimeout(0.65)
        assert backup.request() == missing
        backup.reply(missing, data)
        assert client.call("read", id=tid, file=0, offset=BLOCK, length=BLOCK,
                           timeout_ms=1000) == data[BLOCK:2 * BLOCK]
    print("Playback rescued a future piece before an explicit read or endgame", flush=True)


def playback_deficit(root):
    with swarm(root, 4, peers=3, playback_bps=4 * BLOCK) as (client, tid, wires, data):
        primary, backup, source = wires
        primary.socket.sendall(msg(5, b"\x40") + msg(1))
        missing = primary.request()
        assert missing[0] == 1
        source.socket.sendall(msg(5, b"\x80") + msg(1))
        source.reply(source.request(), data)
        assert client.call("read", id=tid, file=0, offset=0, length=BLOCK,
                           timeout_ms=2000) == data[:BLOCK]
        # Piece 1 is overdue. Use spare capacity for piece 2 before racing it.
        time.sleep(0.3)
        backup.socket.sendall(msg(5, b"\x60") + msg(1))
        fresh = backup.request()
        assert fresh[0] == 2, fresh
        backup.reply(fresh, data)
        assert backup.request() == missing
        backup.reply(missing, data)
        assert client.call("read", id=tid, file=0, offset=BLOCK, length=2 * BLOCK,
                           timeout_ms=2000) == data[BLOCK:3 * BLOCK]
    print("Constrained playback preferred fresh data and retained stall recovery", flush=True)


def playback_refill(root):
    for case in ("contiguous", "timeout", "seek", "recovery"):
        with swarm(root / case, 8, peers=1, playback_bps=4 * BLOCK,
                   rebuffer_ms=500) as (client, tid, wires, data), ThreadPoolExecutor(1) as pool:
            peer, = wires
            peer.socket.sendall(msg(5, b"\xff") + msg(1))
            requests = {req[0]: req for req in (peer.request() for _ in range(8))}
            peer.reply(requests[0], data)
            assert client.call("read", id=tid, file=0, offset=0, length=BLOCK,
                               timeout_ms=400) == data[:BLOCK]
            time.sleep(1.05)  # Let the one-second rate window fill.
            start = time.monotonic()
            pending = pool.submit(client.call, "read", id=tid, file=0, offset=BLOCK,
                                  length=BLOCK, timeout_ms=2000)
            while client.call("status", id=tid)["read_ahead"] != [2, 7]:
                assert time.monotonic() - start < 1
                time.sleep(0.005)
            peer.reply(requests[1], data)
            peer.reply(requests[3], data)
            time.sleep(0.08)
            assert not pending.done(), "a gap in the buffer must delay resumption"
            if case == "contiguous":
                peer.reply(requests[2], data)
            elif case == "recovery":
                peer.reply(requests[4], data)
                peer.reply(requests[5], data)
                peer.reply(requests[6], data)
            elif case == "seek":
                assert client.call("read", id=tid, file=0, offset=3 * BLOCK,
                                   length=BLOCK, timeout_ms=300) == data[3 * BLOCK:4 * BLOCK]
            assert pending.result() == data[BLOCK:2 * BLOCK]
            elapsed = time.monotonic() - start
            if case == "timeout":
                assert 0.45 <= elapsed < 1, elapsed
            else:
                assert elapsed < 0.4, elapsed
    print("Adaptive refill waits for contiguous data, respects its budget and yields to seeks", flush=True)


def playback_order(root):
    with swarm(root, 14, peers=1, playback_bps=BLOCK) as (client, tid, wires, data), ThreadPoolExecutor(1) as pool:
        peer, = wires
        client.call("select_pieces", id=tid, start=12, end=12, priority=9)
        client.call("deselect_pieces", id=tid, start=3, end=3)
        pending = pool.submit(client.call, "read", id=tid, file=0, offset=0,
                              length=BLOCK, timeout_ms=3000)
        deadline = time.monotonic() + 2
        while client.call("status", id=tid)["read_ahead"] != [1, 13]:
            assert time.monotonic() < deadline
            time.sleep(0.005)
        peer.socket.sendall(msg(5, b"\xff\xfc") + msg(1))
        requests = [peer.request() for _ in range(13)]
        assert [r[0] for r in requests] == [0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 12, 11, 13], requests
        peer.reply(requests[0], data)
        assert pending.result() == data[:BLOCK]
    print("Near playback, explicit priorities, distant playback and gaps passed", flush=True)


def playback_pacing(root):
    with swarm(root, 32, playback_bps=BLOCK) as (client, tid, wires, data), ThreadPoolExecutor(1) as pool:
        source, peer = wires
        source.socket.sendall(msg(5, b"\xff\xe0\x00\x00") + msg(1))
        for _ in range(11):
            source.reply(source.request(), data)
        assert client.call("read", id=tid, file=0, offset=0, length=11*BLOCK,
                           timeout_ms=3000) == data[:11*BLOCK]
        assert client.call("read", id=tid, file=0, offset=0, length=BLOCK) == data[:BLOCK]
        peer.socket.sendall(msg(5, b"\x00\x1f\xff\xff") + msg(1))
        first = peer.request()
        assert first[0] == 11
        start = time.monotonic()
        peer.reply(first, data)
        second = peer.request()
        elapsed = time.monotonic() - start
        assert second[0] == 12 and 0.6 < elapsed < 1.6, (second, elapsed)
        peer.reply(second, data)
        seek = pool.submit(client.call, "read", id=tid, file=0, offset=29*BLOCK,
                           length=BLOCK, timeout_ms=600)
        urgent = peer.request()
        assert urgent[0] == 29, urgent
        peer.reply(urgent, data)
        assert seek.result() == data[29*BLOCK:30*BLOCK]
    print("Verified buffer slows prefetch and a seek bypasses the timer", flush=True)


def playback_buffer_retry(root):
    with swarm(root, 32, playback_bps=BLOCK, buffer_bytes=BLOCK) as (client, tid, wires, data):
        source, peer = wires
        source.socket.sendall(msg(5, b"\xff\xf0\x00\x00") + msg(1))
        for _ in range(11):
            source.reply(source.request(), data)
        pending = source.request()
        assert pending[0] == 11
        assert client.call("read", id=tid, file=0, offset=0, length=BLOCK) == data[:BLOCK]
        waits = client.call("info")["memory"]["waits"]
        peer.socket.sendall(msg(5, b"\x00\x0f\xff\xff") + msg(1))
        deadline = time.monotonic() + 2
        while client.call("info")["memory"]["waits"] == waits:
            assert time.monotonic() < deadline
            time.sleep(0.005)
        # Releasing the sole buffer must not cost an extra 800 ms prefetch interval.
        peer.socket.settimeout(0.5)
        source.reply(pending, data)
        assert peer.request()[0] == 12
    print("A failed buffer reservation leaves the prefetch slot available", flush=True)


def playback_seek(root):
    data = os.urandom(300 * BLOCK)
    meta, _ = fixture(data, BLOCK)
    with Session(root, **LOCAL, playback_bps=4 * BLOCK) as client:
        (root / "x").write_bytes(data)
        tid = client.call("add", meta, overwrite=True)["id"]
        assert client.call("info")["read_ahead_bytes"] == 240 * BLOCK
        for index, expected in [(0, [1, 240]), (280, [281, 299]), (4, [5, 244]), (299, None)]:
            client.call("read", id=tid, file=0, offset=index * BLOCK, length=BLOCK)
            assert client.call("status", id=tid)["read_ahead"] == expected
    for cap, expected in [(0, None), (6 * BLOCK, [1, 6])]:
        with Session(root, **LOCAL, playback_bps=4 * BLOCK, read_ahead_bytes=cap) as client:
            tid = client.call("add", meta, overwrite=True)["id"]
            client.call("read", id=tid, file=0, offset=0, length=BLOCK)
            assert client.call("status", id=tid)["read_ahead"] == expected
    print("Playback deadline horizon resets on seek and stops at EOF", flush=True)


def multi(root, version):
    store = Store()
    with Session(root / "up", **LOCAL) as up, Session(root / "down", **LOCAL, store=store) as down:
        bundle = root / "up/bundle"
        bundle.mkdir()
        data = [os.urandom(BLOCK+11), os.urandom(BLOCK*2+37)]
        for i, payload in enumerate(data):
            (bundle / str(i)).write_bytes(payload)
        seed = up.call("seed", path="bundle", version=version, piece_length=BLOCK)
        meta = up.call("metainfo", id=seed["id"])
        job = down.call("add", meta, peers=[up.call("info")["listen"]])
        down.call("wait", id=job["id"], timeout_ms=5000)
    with Session(root / "check", **LOCAL, store=store, read_ahead_bytes=0) as check:
        job = check.call("add", meta, overwrite=True)
        assert job["stats"]["finished"]
        for i, expected in enumerate(data):
            assert check.call("read", id=job["id"], file=i, offset=0, length=len(expected)) == expected
        assert check.call("status", id=job["id"])["read_ahead"] is None
    print(version, "custom multi-file storage, short pieces and disabled read-ahead passed", flush=True)


def large_pieces(root):
    piece = 4 << 20
    data = os.urandom(2 * piece + 17)
    meta, digest = fixture(data, piece)
    writing, release = Event(), Event()

    class SlowStore(Store):
        def write(self, swarm, index, block):
            if not writing.is_set():
                writing.set()
                if not release.wait(5):
                    raise TimeoutError("write never released")
            super().write(swarm, index, block)

    with Session(root / "up", **LOCAL) as up:
        (root / "up/x").write_bytes(data)
        up.call("add", meta, overwrite=True)
        peers = [up.call("info")["listen"]]
        store = SlowStore()
        with Session(root / "overlap", **LOCAL, store=store, buffer_bytes=2 * piece) as down:
            tid = down.call("add", meta, peers=peers, strategy="sequential")["id"]
            try:
                assert writing.wait(3)
                deadline = time.monotonic() + 3
                while True:
                    stats = down.call("status", id=tid)["stats"]
                    assert stats["progress_bytes"] == 0, stats
                    if stats["received_bytes"] > piece:
                        break
                    assert time.monotonic() < deadline, stats
                    time.sleep(.01)
            finally:
                release.set()
            down.call("wait", id=tid, timeout_ms=5000)
            assert b"".join(store.data[digest, i] for i in range(3)) == data
        with Session(root / "limited", **LOCAL, buffer_bytes=piece) as down:
            tid = down.call("add", meta, peers=peers)["id"]
            down.call("wait", id=tid, timeout_ms=5000)
            assert down.call("info")["memory"]["peak_active_bytes"] == piece
            assert (root / "limited/x").read_bytes() == data
    print("Large pieces overlap writes, respect buffer limits and preserve the tail", flush=True)


def errors(root):
    class RejectWrites(Store):
        def write(self, swarm, index, data):
            raise OSError("test write error")

    data = os.urandom(BLOCK)
    meta, digest = fixture(data, BLOCK)
    store = RejectWrites()
    store.data[digest, 0] = bytes(BLOCK)
    with Session(root / "up", **LOCAL) as up, Session(root / "custom", **LOCAL, store=store) as down:
        (root / "up/x").write_bytes(data)
        up.call("add", meta, overwrite=True)
        job = down.call("add", meta, overwrite=True, peers=[up.call("info")["listen"]])
        assert job["stats"]["checked_pieces"] == 1
        try:
            down.call("wait", id=job["id"], timeout_ms=3000)
            raise AssertionError("corrupt store accepted or callback failure ignored")
        except SessionError as err:
            assert "custom store write failed" in str(err), err
        stats = down.call("status", id=job["id"])["stats"]
        assert stats["state"] == "error" and not stats["progress_bytes"]
    print("Corrupt custom piece rejected and failed write never published", flush=True)


def stores(root):
    data = os.urandom(12 * BLOCK + 5)
    meta, digest = fixture(data, BLOCK)
    store = Store()
    with Session(root / "seed", **LOCAL) as up, Session(root / "custom", **LOCAL, store=store) as down:
        (root / "seed/x").write_bytes(data)
        up.call("add", meta, overwrite=True)
        job = down.call("add", meta, peers=[up.call("info")["listen"]])
        down.call("wait", id=job["id"], timeout_ms=4000)
        assert not (root / "custom/x").exists()
        assert b"".join(store.data[digest, i] for i in range(13)) == data
    with Session(root / "reopen", **LOCAL, store=store, cache_bytes=0) as up, Session(
        root / "ram", **LOCAL, ram_bytes=len(data), read_ahead_bytes=4*BLOCK
    ) as down:
        job = up.call("add", meta, overwrite=True)
        assert job["stats"]["finished"]
        tid = down.call("add", meta, peers=[up.call("info")["listen"]])["id"]
        down.call("wait", id=tid, timeout_ms=4000)
        assert down.call("info")["storage"]["used"] == len(data)
        assert not (root / "ram/x").exists()
        for i, ahead in [(0, [1, 1]), (1, [2, 3]), (2, [3, 6]), (3, [4, 7]), (9, [10, 10])]:
            chunk = down.call("read", id=tid, file=0, offset=i*BLOCK, length=BLOCK)
            assert chunk == data[i*BLOCK:(i+1)*BLOCK]
            assert down.call("status", id=tid)["read_ahead"] == ahead
        assert down.call("read", id=tid, file=0, offset=123, length=len(data)) == data[123:]
        with Session(root / "limited", **LOCAL, ram_bytes=BLOCK) as small:
            tid = small.call("add", meta, peers=[up.call("info")["listen"]])["id"]
            try:
                small.call("wait", id=tid, timeout_ms=3000)
                raise AssertionError("RAM limit ignored")
            except SessionError as err:
                assert "RAM store full" in str(err), err
    print("Custom callbacks, verified reopen, RAM budget and adaptive read-ahead passed", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        ranges(Path(tmp) / "ranges")
        stores(Path(tmp) / "stores")
        seek(Path(tmp) / "seek")
        for piece in (32 << 10, 64 << 10):
            ogg_start(Path(tmp) / f"ogg-{piece}", piece)
        playback_deadlines(Path(tmp) / "deadlines")
        playback_deficit(Path(tmp) / "deficit")
        playback_refill(Path(tmp) / "refill")
        playback_order(Path(tmp) / "playback-order")
        playback_pacing(Path(tmp) / "playback-pacing")
        playback_buffer_retry(Path(tmp) / "buffer-retry")
        playback_seek(Path(tmp) / "playback-seek")
        errors(Path(tmp) / "errors")
        large_pieces(Path(tmp) / "large")
        for version in ("v1", "v2", "hybrid"):
            multi(Path(tmp) / version, version)

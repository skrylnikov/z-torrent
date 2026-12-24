"""Piece scheduling, read-ahead and non-file storage via the public ABI."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import tempfile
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
        errors(Path(tmp) / "errors")
        for version in ("v1", "v2", "hybrid"):
            multi(Path(tmp) / version, version)

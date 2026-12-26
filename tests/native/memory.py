"""Small loopback regressions for native disk and memory policies."""
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import struct
import tempfile

from scheduler import BLOCK, LOCAL, Peer, Session, fixture, msg


def resume(root, version):
    files = root / "files"
    folder = files / "bundle"
    folder.mkdir(parents=True)
    (folder / "a").write_bytes(os.urandom(BLOCK + 10))
    (folder / "b").write_bytes(os.urandom(BLOCK * 2))
    state = root / "state"
    options = dict(**LOCAL, fast_resume=True, state_dir=str(state))
    with Session(files, **options) as client:
        client.call("seed", path="bundle", version=version, piece_length=BLOCK)
    with Session(files, **options) as client:
        job, = client.call("list")
        stats = job["stats"]
        assert stats["finished"] and stats["checked_pieces"] == 0, stats
        assert stats["resumed_pieces"] == 4, stats
        # A same-size edit before shutdown must not be blessed by shutdown.
        (folder / "b").write_bytes(os.urandom(BLOCK * 2))
    with Session(files, **options) as client:
        job, = client.call("list")
        stats = job["stats"]
        assert not stats["finished"]
        expected = 1 if version == "v1" else 2
        assert stats["resumed_pieces"] == expected and stats["checked_pieces"] == 4-expected, stats
    snapshot, = state.glob("*.ztresume")
    snapshot.write_bytes(snapshot.read_bytes()[:-1])
    with Session(files, **options) as client:
        job, = client.call("list")
        assert job["stats"]["checked_pieces"] == 4
        client.call("remove", id=job["id"])
    assert not list(state.glob("*.ztresume"))
    print(version, "resume, selective verification and damaged snapshot fallback passed", flush=True)


def partial(root):
    data = os.urandom(BLOCK * 3)
    meta, _ = fixture(data, BLOCK)
    opts = dict(**LOCAL, fast_resume=True, state_dir=str(root / "state"), cache_bytes=0)
    with Session(root / "files", **opts) as client:
        (root / "files/x").write_bytes(data[:BLOCK])
        client.call("add", meta, overwrite=True, paused=True)
    with Session(root / "files", **opts) as client:
        job, = client.call("list")
        stats = job["stats"]
        assert stats["resumed_pieces"] == 1 and not stats["checked_pieces"], stats
        assert stats["state"] == "paused" and stats["progress_bytes"] == BLOCK
        assert client.call("read", id=job["id"], file=0, offset=0, length=BLOCK) == data[:BLOCK]
        assert not client.call("info")["memory"]["cache_bytes"]
    (root / "files/x").write_bytes(data)
    with Session(root / "files", **opts) as client:
        job, = client.call("list")
        assert job["stats"]["finished"] and job["stats"]["checked_pieces"] == 3
    print("Partial restart, disabled cache and external completion passed", flush=True)


def contention(root):
    piece = 65536
    with Session(root / "up", **LOCAL) as up, Session(
        root / "down", **LOCAL, buffer_bytes=piece, download_bps=4 << 20
    ) as down:
        endpoint = up.call("info")["listen"]
        jobs = []
        for name, count in (("a", 128), ("b", 8)):
            block = os.urandom(piece)
            with (root / "up" / name).open("wb") as stream:
                for _ in range(count):
                    stream.write(block)
            seed = up.call("seed", path=name, piece_length=piece)
            job = down.call("add", up.call("metainfo", id=seed["id"]), peers=[endpoint])
            jobs.append((job["id"], name, count, block))
        for tid, name, count, block in jobs:
            down.call("wait", id=tid, timeout_ms=10000)
            with (root / "down" / name).open("rb") as stream:
                for _ in range(count):
                    assert stream.read(piece) == block
        stats = down.call("info")["memory"]
        assert stats["peak_active_bytes"] == piece and stats["waits"] > 0, stats
    print("Two torrents shared one buffer including background verification", flush=True)


def memory(root):
    data = os.urandom(8 * BLOCK + 5)
    opts = dict(**LOCAL, fast_resume=True, state_dir=str(root / "state"), buffer_bytes=BLOCK)
    with Session(root / "up", **LOCAL, cache_bytes=65536) as up, ExitStack() as stack:
        (root / "up/x").write_bytes(data)
        seed = up.call("seed", path="x", piece_length=BLOCK)
        tid = seed["id"]
        endpoint = up.call("info")["listen"]
        digest = bytes.fromhex(seed["hash"])
        for _ in range(2):
            peer = Peer(stack, socket.create_connection(("127.0.0.1", int(endpoint.split(":")[1]))),
                        digest, True)
            peer.socket.sendall(msg(2))
            peer.receive(1)
            peer.socket.sendall(msg(6, struct.pack(">III", 0, 0, BLOCK)))
            assert peer.receive(7)[8:] == data[:BLOCK]
        assert up.call("read", id=tid, file=0, offset=0, length=10) == data[:10]
        stats = up.call("info")["memory"]
        assert stats["hits"] == 2 and stats["misses"] == 1, stats
        with Session(root / "down", **opts) as down:
            job = down.call("add", up.call("metainfo", id=tid), peers=[endpoint])
            down.call("wait", id=job["id"], timeout_ms=5000)
            assert (root / "down/x").read_bytes() == data
            stats = down.call("info")["memory"]
            assert stats["peak_active_bytes"] == BLOCK and stats["waits"] > 0, stats
        stats = up.call("info")["memory"]
        assert stats["evictions"] and stats["cache_bytes"] <= 65536, stats
        up.call("remove", id=tid)
        assert not up.call("info")["memory"]["cache_bytes"]
    with Session(root / "down", **opts) as down:
        job, = down.call("list")
        assert job["stats"]["resumed_pieces"] == 9, job
    print("Shared reads, eviction, one-piece download budget and resume passed", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        for version in ("v1", "v2", "hybrid"):
            resume(Path(tmp) / version, version)
        partial(Path(tmp) / "partial")
        memory(Path(tmp))
        contention(Path(tmp) / "shared")

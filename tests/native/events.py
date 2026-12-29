"""Live session telemetry and IP peer controls on loopback."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import tempfile

from scheduler import BLOCK, LOCAL, Peer, Session, SessionError, fixture, msg


def until(client, kind, after=0):
    while True:
        page = client.call("events", after=after, wait=True, timeout_ms=3000)
        assert not page["lost"]
        for event in page["events"]:
            if event["type"] == kind:
                return event["seq"]
        after = page["cursor"]


def native_only(root):
    opts = LOCAL.copy()
    opts.pop("engine")
    with Session(root, **opts) as client:
        assert client.call("info")["engine"] == "native"
    try:
        with Session(root, engine="rqbit", **opts):
            raise AssertionError("accepted removed engine")
    except SessionError as error:
        assert error.code == -1 and "rqbit" in str(error), error

    state = root.parent / "legacy"
    state.mkdir()
    marker = state / "session.json"
    marker.write_bytes(b"{}")
    for config in (opts, LOCAL):
        try:
            with Session(root, state_dir=str(state), **config):
                raise AssertionError("opened legacy state")
        except SessionError as error:
            assert error.code == -2 and "session.json" in str(error), error
    assert list(state.iterdir()) == [marker] and marker.read_bytes() == b"{}"


def control(root):
    data = os.urandom(BLOCK * 4)
    meta, digest = fixture(data, BLOCK)
    opts = dict(**LOCAL, state_dir=str(root / "state"))
    with socket.socket() as listener, ExitStack() as stack:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(4)
        addr = "127.0.0.1:" + str(listener.getsockname()[1])
        with Session(root / "files", **opts) as client:
            with ThreadPoolExecutor(1) as pool:
                waiting = pool.submit(client.call, "events", wait=True, timeout_ms=3000)
                job = client.call("add", meta)
                tid = job["id"]
                page = waiting.result()
            assert page["events"][0]["type"] == "added"
            assert job["stats"]["eta_seconds"] is None
            assert client.call("add_peer", id=tid, addr=addr)["changed"]
            assert not client.call("add_peer", id=tid, addr=addr)["changed"]
            first = Peer(stack, listener.accept()[0], digest)
            first.socket.sendall(msg(5, b"\xf0") + msg(1))
            first.reply(first.request(), data)
            progress = until(client, "progress")
            stats = client.call("status", id=tid)["stats"]
            assert stats["download_bps"] > 0 and stats["received_bytes"] == BLOCK, stats
            assert stats["remaining_bytes"] == 3*BLOCK and stats["eta_seconds"] > 0, stats
            assert stats["num_peers"] == 1
            assert client.call("remove_peer", id=tid, addr=addr)["changed"]
            disconnected = until(client, "peer_disconnected", progress)
            summary = client.call("peers", id=tid)
            assert not summary["peers"] and not summary["manual"]
            assert summary["suppressed"] == [addr]
            client.call("pause", id=tid)
            client.call("add_peer", id=tid, addr=addr)
            client.call("resume", id=tid)
            second = Peer(stack, listener.accept()[0], digest)
            second.socket.sendall(msg(5, b"\xf0") + msg(1))
            for _ in range(3):
                second.reply(second.request(), data)
            until(client, "done", disconnected)
            stats = client.call("wait", id=tid, timeout_ms=2000)["stats"]
            assert stats["eta_seconds"] == 0 and stats["received_bytes"] == len(data), stats
            assert (root / "files/x").read_bytes() == data
            page = client.call("events")
            kinds = [event["type"] for event in page["events"]]
            assert kinds.count("done") == 1 and kinds.count("peer_added") == 2, kinds
            assert "paused" in kinds and "resumed" in kinds and "peer_removed" in kinds
            first_page = client.call("events", limit=2)
            assert client.call("events", after=first_page["cursor"])["events"][:1] == page["events"][2:3]
        with Session(root / "files", **opts) as client:
            job, = client.call("list")
            tid = job["id"]
            assert client.call("peers", id=tid)["manual"] == [addr]
            assert job["stats"]["received_bytes"] == 0
            client.call("remove_peer", id=tid, addr=addr)
            try:
                client.call("add_peer", id=tid, addr="0.0.0.0:0")
                raise AssertionError("invalid peer accepted")
            except SessionError:
                pass
        with Session(root / "files", **opts) as client:
            job, = client.call("list")
            assert not client.call("peers", id=job["id"])["manual"]
            client.call("remove", id=job["id"])
            until(client, "removed")
    print("Event cursors, live IP peer changes, ETA, resume and persistence passed", flush=True)


def selection(root):
    with Session(root / "up", **LOCAL) as up, Session(root / "down", **LOCAL) as down:
        bundle = root / "up/bundle"
        bundle.mkdir()
        (bundle / "a").write_bytes(os.urandom(BLOCK + 10))
        (bundle / "b").write_bytes(os.urandom(BLOCK))
        seed = up.call("seed", path="bundle", piece_length=BLOCK)
        meta = up.call("metainfo", id=seed["id"])
        job = down.call("add", meta, only_files=[1], paused=True)
        tid = job["id"]
        assert job["stats"]["remaining_bytes"] == BLOCK + 10
        down.call("select", id=tid, files=[])
        assert down.call("status", id=tid)["stats"]["eta_seconds"] == 0
        cursor = until(down, "done")
        try:
            down.call("events", after=cursor, wait=True, timeout_ms=40)
            raise AssertionError("event wait returned before a change")
        except SessionError as err:
            assert err.code == -5
        down.call("select", id=tid, files=[0])
        assert down.call("status", id=tid)["stats"]["remaining_bytes"] == 2*BLOCK
        assert until(down, "selection_changed", cursor) == cursor + 1
        with ThreadPoolExecutor(1) as pool:
            future = pool.submit(down.call, "events", after=cursor+1, wait=True, timeout_ms=2000)
            down.cancel()
            try:
                future.result()
                raise AssertionError("wait was not cancelled")
            except SessionError as err:
                assert err.code == -6
    print("Selected boundary pieces, event timeout and cancellation passed", flush=True)


def ratios(root):
    with Session(root / "up", **LOCAL) as up, Session(root / "down", **LOCAL) as down:
        data = os.urandom(BLOCK*5)
        (root / "up/file").write_bytes(data)
        seed = up.call("seed", path="file", piece_length=BLOCK)
        tid = seed["id"]
        job = down.call("add", up.call("metainfo", id=tid))
        down.call("add_peer", id=job["id"], addr=up.call("info")["listen"])
        down.call("wait", id=job["id"], timeout_ms=4000)
        until(up, "peer_disconnected")
        stats = up.call("status", id=tid)["stats"]
        assert stats["ratio"] == 1 and stats["upload_bps"] > 0, stats
        assert stats["uploaded_bytes"] == len(data) and stats["received_bytes"] == 0
        assert down.call("list")[0]["stats"]["ratio"] == 0
    print("Live addition without pause, seeding ratio and upload speed passed", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        native_only(Path(tmp) / "native")
        control(Path(tmp) / "control")
        ratios(Path(tmp) / "ratio")
        selection(Path(tmp) / "selection")

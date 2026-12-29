"""Use the public C ABI against an isolated DHT served by the workspace client."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import struct
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
from session import Session, SessionError, lib
from metainfo import fixture

for symbol in ("zt_download", "zt_seed", "zt_tcp_connect", "zt_rtc_create", "zt_tracker_connect"):
    assert not hasattr(lib, symbol), f"unexpected direct export {symbol}"

LOCAL = dict(ipv4_only=True, dht=False, listen="127.0.0.1:0", trackers=False)


def local_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def multiple_addresses(root):
    addresses = ["127.0.0.1", "::1"]
    cfg = dict(trackers=False, dht_bind=addresses, listen="[::]:0")
    state = root / "multi-state"

    def sockets(client):
        dht = client.call("info")["dht"]
        nodes = dht["sockets"]
        assert dht["addr"] == nodes[0]["addr"] and dht["stats"] == nodes[0]["stats"]
        assert len(nodes) == 2 and nodes[0]["stats"]["id"] != nodes[1]["stats"]["id"]
        return {node["addr"]: node["stats"]["id"] for node in nodes}

    with Session(root / "multi-router", bootstrap=["127.0.0.1:1", "[::1]:1"], **cfg) as router:
        cfg["bootstrap"] = list(sockets(router))
        with Session(root / "multi-source", state_dir=str(state), **cfg) as seed, \
                Session(root / "multi-reader", dht_read_only=True, **cfg) as reader:
            before = sockets(seed)
            port = seed.call("info")["listen"].rsplit(":", 1)[1]
            (root / "multi-source/data").write_bytes(b"multi")
            job = seed.call("seed", path="data")
            expected = {f"127.0.0.1:{port}", f"[::1]:{port}"}
            for _ in range(5):
                try:
                    peers = reader.call("discover", hash=job["hash"], timeout_ms=1500)["peers"]
                    if set(peers) == expected:
                        break
                except SessionError as e:
                    if e.code != -5:
                        raise
            else:
                raise AssertionError("missing IPv4 or IPv6 announcement")
        assert not (state / "dht.json").exists()
        with Session(root / "multi-source", state_dir=str(state),
                     **dict(cfg, dht_bind=addresses[::-1])) as restored:
            assert sockets(restored) == before
    with Session(root / "v4-router", **dict(cfg, bootstrap=["127.0.0.1:1", "[::1]:1"])) as router:
        cfg["bootstrap"] = list(sockets(router))
        with Session(root / "multi-v4", **dict(cfg, listen="127.0.0.1:0")) as seed, \
                Session(root / "multi-check", dht_read_only=True, **cfg) as reader:
            (root / "multi-v4/v4").write_bytes(b"v4")
            job = seed.call("seed", path="v4")
            time.sleep(0.6)
            peers = reader.call("discover", hash=job["hash"], timeout_ms=3000)["peers"]
            assert peers == [seed.call("info")["listen"]], peers
    for invalid in (["127.0.0.1"] * 2, ["::"], ["0.0.0.0"], ["224.0.0.1"]):
        try:
            with Session(root / "invalid-dht", **dict(cfg, dht_bind=invalid)):
                raise AssertionError(f"invalid DHT addresses accepted: {invalid}")
        except SessionError as e:
            assert "dht_bind" in str(e)
    print("BEP 45 dual-address announcements, discovery and restart passed")


def run(root, info_hash, port):
    source = (root / "seed/test.bin").read_bytes()
    meta = (root / "test.torrent").read_bytes()
    config = dict(ipv4_only=True, bootstrap=[f"127.0.0.1:{port}"], trackers=False)
    tcp = local_port()
    state = root / "down-state"
    with Session(root / "seed", listen=f"127.0.0.1:{tcp}", announce_port=tcp, **config) as up, \
            Session(root / "down", listen="127.0.0.1:0", state_dir=str(state), **config) as down:
        seed = up.call("add", meta, overwrite=True)
        assert up.call("info")["engine"] == down.call("info")["engine"] == "native"
        assert seed["hash"] == info_hash
        assert up.call("wait", id=seed["id"], timeout_ms=5000)["stats"]["finished"]
        end = time.monotonic() + 6
        while time.monotonic() < end:
            try:
                peers = down.call("discover", hash=info_hash, timeout_ms=750)["peers"]
                break
            except SessionError as e:
                if e.code != -5:
                    raise
        else:
            raise AssertionError((up.call("info"), down.call("info")))
        assert f"127.0.0.1:{tcp}" in peers
        magnet = "magnet:?xt=urn:btih:" + info_hash
        resolved = down.call("resolve", magnet=magnet, timeout_ms=7000)
        assert down.call("inspect", resolved)["hash"] == info_hash
        assert not down.call("list")
        with Session(root / "resolved", **LOCAL) as client:
            job = client.call("add", resolved, peers=[f"127.0.0.1:{tcp}"])
            client.call("wait", id=job["id"], timeout_ms=7000)
            assert (root / "resolved/test.bin").read_bytes() == source
        down.call("limits", download_bps=262144)
        t = down.call("add", magnet=magnet, timeout_ms=7000)
        assert t["hash"] == info_hash
        tid = t["id"]
        assert down.call("read", id=tid, file=0, offset=32766, length=100, timeout_ms=6000) == source[32766:32866]
        assert not down.call("status", id=tid)["stats"]["finished"]
        assert down.call("peers", id=tid)["peers"]
        down.call("limits")
        assert down.call("wait", id=tid, timeout_ms=6000)["stats"]["finished"]
        assert (root / "down/test.bin").read_bytes() == source
        assert down.call("read", id=tid, file=0, offset=len(source)-3, length=10) == source[-3:]
        assert down.call("metainfo", id=tid)
        down.call("pause", id=tid)
        assert down.call("status", id=tid)["stats"]["state"] == "paused"
        down.call("resume", id=tid)
        down.call("remove", id=tid)
        assert not down.call("list")
        assert (root / "down/test.bin").read_bytes() == source
        before = down.call("info")["dht"]

    snapshot = (state / "dht.json").read_bytes()
    with Session(root / "down", state_dir=str(state), dht_read_only=True, **config) as mobile_client:
        assert mobile_client.call("info")["dht"]["stats"]["routing_table_size"] == 0
    assert (state / "dht.json").read_bytes() == snapshot
    with Session(root / "down", state_dir=str(state), **config) as restored:
        after = restored.call("info")["dht"]
        assert after["stats"]["id"] == before["stats"]["id"]
        assert after["addr"] == before["addr"]
        assert after["stats"]["routing_table_size"] > 0
    print("DHT announce, lookup, restart, magnet resolution, file streaming and control passed")


def transfer(root, tracker=None):
    mode = tracker.split(":")[0] if tracker else "utp"
    config = dict(LOCAL, trackers=bool(tracker), tcp=bool(tracker), utp=not tracker)
    port = local_port()
    path = root / mode
    listen = dict(config, listen=f"127.0.0.1:{port}", announce_port=port)
    if mode == "http":
        config["state_dir"] = str(path / "state")
    with Session(path / "seed", **listen) as up, Session(path / "down", **config) as down:
        assert up.call("info")["engine"] == down.call("info")["engine"] == "native"
        source = os.urandom(262151)
        (path / "seed/file").write_bytes(source)
        seed = up.call("seed", path="file", piece_length=32768, trackers=[tracker] if tracker else [])
        up.call("wait", id=seed["id"], timeout_ms=5000)
        if tracker:
            assert "tr=" in seed["magnet"], seed
        peers = [] if tracker else [up.call("info")["listen"]]
        if mode == "http":
            down.call("limits", download_bps=65536)
        for attempt in range(3):
            try:
                t = down.call("add", magnet=seed["magnet"], peers=peers, timeout_ms=4500)
                break
            except SessionError as e:
                if e.code != -5 or attempt == 2:
                    raise
        if mode == "http":
            missing = "ff" * 20
            counts = down.call("tracker_scrape", announce=tracker, hashes=[seed["hash"], missing])
            assert counts[seed["hash"]]["complete"] >= 1 and counts[missing]["complete"] == 0, counts
            chunk = down.call("read", id=t["id"], file=0, offset=0, length=32768, timeout_ms=6000)
            assert source.startswith(chunk)
            assert not down.call("status", id=t["id"])["stats"]["finished"]
            down.close()
            with Session(path / "down", **config) as restarted:
                restored, = restarted.call("list")
                assert restored["hash"] == seed["hash"]
                restarted.call("wait", id=restored["id"], timeout_ms=7000)
        else:
            down.call("wait", id=t["id"], timeout_ms=6000)
        assert (path / "down/file").read_bytes() == source
        print(mode, "transfer passed")


def swarm(root):
    source = (root / "seed/test.bin").read_bytes()
    meta = (root / "test.torrent").read_bytes()
    with ExitStack() as stack:
        peers = []
        for i in range(2):
            folder = root / f"swarm-{i}"
            up = stack.enter_context(Session(folder, upload_bps=262144, **LOCAL))
            (folder / "test.bin").write_bytes(source)
            seed = up.call("add", meta, overwrite=True)
            up.call("wait", id=seed["id"], timeout_ms=5000)
            peers.append(up.call("info")["listen"])
        down = stack.enter_context(Session(root / "swarm", **LOCAL))
        tid = down.call("add", meta, peers=peers)["id"]
        end = time.monotonic() + 5
        while time.monotonic() < end:
            if down.call("status", id=tid)["stats"]["state"] == "live":
                stats = down.call("peers", id=tid)["peers"]
                if all(stats.get(p, {}).get("counters", {}).get("fetched_bytes") for p in peers):
                    break
            time.sleep(0.02)
        else:
            raise AssertionError("both peers must contribute data")
        down.call("wait", id=tid, timeout_ms=6000)
        assert (root / "swarm/test.bin").read_bytes() == source
        print("Two simultaneous seeds contributed verified data")


def shared_upload_limit(root):
    source = (root / "seed/test.bin").read_bytes()
    meta = (root / "test.torrent").read_bytes()
    rate = 1 << 20
    with ExitStack() as stack:
        folder = root / "limited-seed"
        up = stack.enter_context(Session(folder, upload_bps=rate, **LOCAL))
        (folder / "test.bin").write_bytes(source)
        seed = up.call("add", meta, overwrite=True)
        up.call("wait", id=seed["id"], timeout_ms=5000)
        peers = [up.call("info")["listen"]]
        targets = [root / f"limited-{i}" for i in range(2)]
        clients = [stack.enter_context(Session(path, **LOCAL)) for path in targets]
        start = time.monotonic()
        ids = [client.call("add", meta, peers=peers)["id"] for client in clients]
        for client, tid in zip(clients, ids):
            client.call("wait", id=tid, timeout_ms=6000)
        assert time.monotonic() - start >= 2 * len(source) / rate - 0.1
        for path in targets:
            assert (path / "test.bin").read_bytes() == source
        print("Two receivers shared one session upload budget")


def select_files(root):
    seed = root / "multi-seed"
    target = root / "multi-down"
    with Session(seed, **LOCAL) as up, Session(target, **LOCAL) as down:
        (seed / "files").mkdir()
        for name in ["a", "b"]:
            (seed / "files" / name).write_bytes(os.urandom(4 * 2**20 + 37))
        t = up.call("seed", path="files", piece_length=256 * 1024)
        up.call("wait", id=t["id"], timeout_ms=5000)
        meta = up.call("metainfo", id=t["id"])
        files = down.call("inspect", meta)["files"]
        assert {file["path"] for file in files} == {"a", "b"}
        tid = down.call("add", meta, peers=[up.call("info")["listen"]], only_files=[0])["id"]
        stats = down.call("wait", id=tid, timeout_ms=5000)["stats"]
        assert stats["partial_seed"]
        progress = stats["file_progress"]
        assert progress[0] == files[0]["length"] and progress[1] < files[1]["length"]
        down.call("select", id=tid, files=[0, 1])
        assert not down.call("wait", id=tid, timeout_ms=5000)["stats"]["partial_seed"]
        for file in files:
            path = Path("files") / file["path"]
            assert (target / path).read_bytes() == (seed / path).read_bytes()
        print("Multi-file creation, inspection and selection passed")


def expect_error(code, fn, *args, **kwargs):
    try:
        fn(*args, **kwargs)
    except SessionError as e:
        assert e.code == code, e
    else:
        raise AssertionError(f"expected {code}")


def storage(root):
    folder = root / "safe"
    state = str(root / "safe-state")
    meta, _ = fixture(b"payload", 16384)
    with Session(folder, state_dir=state, **LOCAL) as client:
        for name in [b"..", b"../outside", b"/absolute", b"a\\b"]:
            unsafe = meta.replace(b"4:name1:x", b"4:name%d:" % len(name) + name)
            expect_error(-2, client.call, "add", unsafe)
        path = folder / "x"
        other = root / "untouched"
        other.write_bytes(b"payload")
        path.symlink_to(other)
        expect_error(-2, client.call, "add", meta, overwrite=True)
        assert other.read_bytes() == b"payload"
        path.unlink()
        path.write_bytes(b"payload")
        expect_error(-2, client.call, "add", meta)
        tid = client.call("add", meta, overwrite=True, paused=True)["id"]
        assert client.call("status", id=tid)["stats"]["finished"]
    path.write_bytes(b"changed")
    with Session(folder, state_dir=state, **LOCAL) as client:
        restored, = client.call("list")
        assert restored["stats"]["state"] == "paused"
        assert restored["stats"]["progress_bytes"] == 0
        client.call("remove", id=restored["id"])
        assert path.read_bytes() == b"changed"
    with Session(folder, state_dir=state, **LOCAL) as client:
        assert not client.call("list")
    print("Unsafe path rejection, overwrite protection and restart verification passed")


def recovery(root):
    """Return a reservation on EOF or bad hash, even with other connections open."""
    data = os.urandom(32761)
    meta, swarm_id = fixture(data, 32768)
    with ExitStack() as stack:
        listeners = []
        for _ in range(3):
            sock = stack.enter_context(socket.socket())
            sock.settimeout(4)
            sock.bind(("127.0.0.1", 0))
            sock.listen()
            listeners.append(sock)
        folder = root / "recovery"
        client = stack.enter_context(Session(folder, engine="native", **LOCAL))
        peers = [f"127.0.0.1:{sock.getsockname()[1]}" for sock in listeners]
        tid = client.call("add", meta, peers=peers)["id"]
        for mode, listener in zip(["disconnect", "corrupt", "good"], listeners):
            peer, _ = listener.accept()
            with peer, peer.makefile("rb") as stream:
                peer.settimeout(4)
                hello = stream.read(68)
                assert hello[28:48] == swarm_id
                peer.sendall(hello[:20] + bytes(8) + swarm_id + os.urandom(20))
                peer.sendall(struct.pack(">IBBIB", 2, 5, 128, 1, 1))
                requests = []
                while len(requests) < 2:
                    size, = struct.unpack(">I", stream.read(4))
                    packet = stream.read(size)
                    if packet[0] == 6:
                        requests.append(struct.unpack(">III", packet[1:]))
                for i, offset, length in reversed(requests):
                    block = data[offset:offset+length] if mode == "good" else bytes(length)
                    peer.sendall(struct.pack(">IBII", 9+length, 7, i, offset) + block)
                    if mode == "disconnect":
                        break
                if mode == "corrupt":
                    assert not stream.read(1)
                    assert client.call("status", id=tid)["stats"]["progress_bytes"] == 0
                    assert (folder / "x").read_bytes() == b""
                if mode == "good":
                    client.call("wait", id=tid, timeout_ms=3000)
                    assert (folder / "x").read_bytes() == data
        print("Disconnect, corrupt piece rejection, reassignment and reordered replies passed")


def mobile(root):
    data = os.urandom(32768)
    meta, swarm_id = fixture(data, 16384)
    path = root / "mobile"
    with Session(path, **dict(LOCAL, dht=True, dht_read_only=True, bootstrap=[])) as client:
        info = client.call("info")
        assert info["dht"]["read_only"]
        assert client.call("dht_scrape", hash=swarm_id.hex()) is None
        (path / "x").write_bytes(data)
        tid = client.call("add", meta, overwrite=True)["id"]
        client.call("wait", id=tid, timeout_ms=3000)
        client.call("deselect_pieces", id=tid, start=1, end=1)
        with socket.create_connection(("127.0.0.1", int(info["listen"].split(":")[1])), 3) as sock, sock.makefile("rb") as stream:
            def send(body):
                sock.sendall(struct.pack(">I", len(body)) + body)

            def receive(prefix):
                while True:
                    size, = struct.unpack(">I", stream.read(4))
                    body = stream.read(size)
                    if body.startswith(prefix):
                        return body

            sock.sendall(b"\x13BitTorrent protocol" + bytes(5) + b"\x10\0\x04" + swarm_id + os.urandom(20))
            assert stream.read(68)[28:48] == swarm_id
            assert b"11:lt_donthavei4e" in receive(b"\x14\0")
            send(b"\x14\0d1:md11:lt_donthavei9eee")
            send(b"\x05\xc0")
            send(b"\x14\x04" + struct.pack(">I", 1))
            send(b"\x14\x04" + struct.pack(">I", 1))
            send(b"\x02")
            receive(b"\x01")
            assert client.call("invalidate_piece", id=tid, index=1)["changed"]
            assert not client.call("invalidate_piece", id=tid, index=1)["changed"]
            assert receive(b"\x14\x09") == b"\x14\x09" + struct.pack(">I", 1)
            assert b"11:upload_onlyi1e" in receive(b"\x14\0")
            assert client.call("status", id=tid)["stats"]["partial_seed"]
            request = struct.pack(">III", 1, 0, 16384)
            send(b"\x06" + request)
            assert receive(b"\x10") == b"\x10" + request
            client.call("select_pieces", id=tid, start=1, end=1)
            assert b"11:upload_onlyi0e" in receive(b"\x14\0")
            send(b"\x01")
            send(b"\x04" + struct.pack(">I", 1))
            assert receive(b"\x06") == b"\x06" + request
            send(b"\x07" + request[:8] + data[16384:])
            assert client.call("wait", id=tid, timeout_ms=3000)["stats"]["progress_bytes"] == len(data)
            assert (path / "x").read_bytes() == data


def partial_batch(root, limited=False):
    """A peer may wait for HAVE after one piece while more requests are in flight."""
    piece = 256 * 1024
    data = os.urandom(8 * 2**20 + 17)
    meta, swarm_id = fixture(data, piece)
    folder = root / ("batch-limited" if limited else "batch")
    with Session(folder, **LOCAL) as client, socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.settimeout(5)
        endpoint = f"127.0.0.1:{listener.getsockname()[1]}"
        tid = client.call("add", meta, peers=[endpoint])["id"]
        peer, _ = listener.accept()
        with peer, peer.makefile("rb") as stream, ThreadPoolExecutor(2) as pool:
            peer.settimeout(5)
            hello = stream.read(68)
            assert hello[28:48] == swarm_id
            peer.sendall(hello[:20] + bytes(8) + swarm_id + os.urandom(20))
            peer.sendall(struct.pack(">IB5sIB", 6, 5, b"\xff\xff\xff\xff\x80", 1, 1))
            def next_request():
                while True:
                    size, = struct.unpack(">I", stream.read(4))
                    packet = stream.read(size)
                    if packet[0] == 6:
                        return struct.unpack(">III", packet[1:])

            requests = [next_request() for _ in range(piece // 16384)]
            whole = pool.submit(client.call, "wait", id=tid, timeout_ms=5000)
            part = pool.submit(client.call, "read", id=tid, file=0, offset=0,
                               length=piece, timeout_ms=4000)
            corrupt = []
            for i, offset, length in reversed(requests):
                assert i == 0
                block = data[offset:offset+length]
                reply = struct.pack(">IBII", 9+length, 7, i, offset) + block
                if offset == 0:
                    # Slow start refills the queue while the first piece arrives.
                    corrupt = [next_request() for _ in requests]
                    assert all(index == 1 for index, _, _ in corrupt)
                if limited and offset == 0:
                    # The last block of piece 0 consumes the first free block.
                    end = time.monotonic() + 2
                    while time.monotonic() < end:
                        stats = client.call("peers", id=tid)["peers"][endpoint]["counters"]
                        if stats["fetched_bytes"] == piece - length:
                            break
                        time.sleep(0.005)
                    else:
                        raise AssertionError("initial blocks did not arrive")
                    client.call("limits", download_bps=length)
                    # Piece 0 must become readable during the one-second wait for piece 1.
                    index, start, size = corrupt.pop(0)
                    reply += struct.pack(">IBII", 9+size, 7, index, start) + bytes(size)
                peer.sendall(reply)
            assert part.result(timeout=0.75 if limited else None) == data[:piece]
            if limited:
                client.call("limits")
            assert not whole.done()
            while True:
                size, = struct.unpack(">I", stream.read(4))
                packet = stream.read(size)
                if packet[0] != 6:
                    assert packet == struct.pack(">BI", 4, 0)
                    break
            # A corrupt second piece must release its reservation without publishing HAVE.
            for i, offset, length in corrupt:
                assert i == 1
                peer.sendall(struct.pack(">IBII", 9+length, 7, i, offset) + bytes(length))
            while prefix := stream.read(4):
                size, = struct.unpack(">I", prefix)
                assert stream.read(size)[0] == 6
            assert client.call("status", id=tid)["stats"]["progress_bytes"] == piece
            assert (folder / "x").read_bytes() == data[:piece]
            client.call("remove", id=tid)
            expect_error(-2, whole.result)
    mode = "limited" if limited else "unlimited"
    print(f"Partial batch, range readiness, HAVE and waiter removal passed ({mode})")


def exchange_peers(root, node_port):
    """The seed address is available only through the extension message."""
    meta = (root / "test.torrent").read_bytes()
    folder = root / "pex"
    with Session(folder, **LOCAL) as client, socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        listener.settimeout(4)
        endpoint = f"127.0.0.1:{listener.getsockname()[1]}"
        tid = client.call("add", meta, peers=[endpoint])["id"]
        peer, _ = listener.accept()
        with peer, peer.makefile("rb") as stream:
            peer.settimeout(4)
            hello = stream.read(68)
            assert hello[25] & 16
            peer.sendall(hello[:48] + os.urandom(20))
            while True:
                size, = struct.unpack(">I", stream.read(4))
                packet = stream.read(size)
                if packet.startswith(bytes([20, 0])):
                    assert b"6:ut_pexi2e" in packet
                    break
            addr = socket.inet_aton("127.0.0.1") + struct.pack(">H", int(node_port))
            msg = bytes([20, 2]) + b"d5:added6:" + addr + b"e"
            peer.sendall(struct.pack(">I", len(msg)) + msg)
            client.call("wait", id=tid, timeout_ms=6000)
            assert (folder / "test.bin").read_bytes() == (root / "seed/test.bin").read_bytes()
    print("IPv4 peer discovery through ut_pex passed")


def lifecycle(root, info_hash, node_port):
    options = dict(LOCAL, state_dir=str(root / "state"))
    path = root / "node"
    with Session(path, **options) as client:
        t = client.call("add", magnet="magnet:?xt=urn:btih:" + info_hash,
                        peers=[f"127.0.0.1:{node_port}"], timeout_ms=6000)
        client.call("wait", id=t["id"], timeout_ms=6000)
        assert (path / "test.bin").read_bytes() == (root / "seed/test.bin").read_bytes()
    with Session(path, **options) as client:
        restored, = client.call("list")
        assert restored["hash"] == info_hash
        tid = restored["id"]
        client.call("wait", id=tid, timeout_ms=5000)
        assert client.call("read", id=tid, file=0, offset=0, length=25) == (path / "test.bin").read_bytes()[:25]
        client.call("limits", download_bps=65536)
        assert client.call("info")["limits"]["download_bps"] == 65536
        expect_error(-1, client.call, "unknown")
        expect_error(-2, client.call, "select", id=tid, files=[1])
        expect_error(-2, client.call, "read", id=tid, file=0, offset=0, length=2**24)
    with Session(root / "empty", **LOCAL) as client, ThreadPoolExecutor(1) as pool:
        t = client.call("add", (root / "test.torrent").read_bytes())
        expect_error(-5, client.call, "wait", id=t["id"], timeout_ms=150)
        pending = pool.submit(client.call, "wait", id=t["id"], timeout_ms=4000)
        time.sleep(0.05)
        client.cancel()
        expect_error(-6, pending.result)
    print("Node magnet, restart, limits, timeout and cancellation passed")


if __name__ == "__main__":
    _, folder, info_hash, port, node_port, *trackers = sys.argv
    root = Path(folder)
    with ThreadPoolExecutor(11) as pool:
        tests = [pool.submit(multiple_addresses, root),
                 pool.submit(mobile, root),
                 pool.submit(run, root, info_hash, int(port)),
                 pool.submit(lifecycle, root, info_hash, node_port),
                 pool.submit(select_files, root),
                 pool.submit(swarm, root),
                 pool.submit(shared_upload_limit, root),
                 pool.submit(recovery, root),
                 pool.submit(partial_batch, root),
                 pool.submit(partial_batch, root, True),
                 pool.submit(storage, root),
                 pool.submit(exchange_peers, root, node_port),
                 pool.submit(transfer, root)]
        tests.extend(pool.submit(transfer, root, url) for url in trackers)
        for test in tests:
            test.result()

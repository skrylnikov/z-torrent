"""Small, controlled loopback swarms exercising the public Rust session ABI."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
import hashlib
import os
from pathlib import Path
import select
import socket
import struct
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
from session import Session, SessionError

from metainfo import fixture

LOCAL = dict(engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False, trackers=False)
BLOCK = 16384
HELLO = b"\x13BitTorrent protocol" + bytes(8)


def msg(kind, payload=b""):
    return struct.pack(">IB", 1 + len(payload), kind) + payload


class Peer:
    def __init__(self, stack, sock, swarm, inbound=False, fast_extension=False, extended=False):
        self.socket = stack.enter_context(sock)
        sock.settimeout(4)
        self.stream = stack.enter_context(sock.makefile("rb", buffering=2 if extended else -1))
        header = HELLO[:-1] + b"\x04" if fast_extension else HELLO
        if extended:
            header = header[:25] + b"\x10" + header[26:]
        hello = header + swarm + os.urandom(20)
        if inbound:
            sock.sendall(hello)
        assert self.stream.read(68)[28:48] == swarm
        if not inbound:
            sock.sendall(hello)
        self.receive(15 if fast_extension else 5)

    def receive(self, kind):
        while True:
            size, = struct.unpack(">I", self.stream.read(4))
            packet = self.stream.read(size)
            if packet and packet[0] == kind:
                return packet[1:]

    def request(self):
        return struct.unpack(">III", self.receive(6))

    def reply(self, request, data, piece_length=BLOCK):
        index, offset, length = request
        start = index * piece_length + offset
        self.socket.sendall(msg(7, struct.pack(">II", index, offset) + data[start:start + length]))


@contextmanager
def swarm(root, count, peers=2, fast_extension=False, piece_length=BLOCK, extended=False,
          playback_bps=None, rebuffer_ms=None, buffer_bytes=None, **options):
    data = os.urandom(count * BLOCK)
    meta, digest = fixture(data, piece_length)
    with ExitStack() as stack:
        listeners = []
        for _ in range(peers):
            sock = stack.enter_context(socket.socket())
            sock.bind(("127.0.0.1", 0))
            sock.listen()
            sock.settimeout(4)
            listeners.append(sock)
        client = stack.enter_context(Session(root, **LOCAL, playback_bps=playback_bps,
                                             rebuffer_ms=rebuffer_ms, buffer_bytes=buffer_bytes))
        addrs = [f"127.0.0.1:{s.getsockname()[1]}" for s in listeners]
        job = client.call("add", meta, peers=addrs, **options)
        wires = [Peer(stack, s.accept()[0], digest, fast_extension=fast_extension,
                      extended=extended) for s in listeners]
        yield client, job["id"], wires, data


def restart(root):
    state = str(root / "state")
    meta, _ = fixture(os.urandom(BLOCK * 3), BLOCK)
    with Session(root / "files", **LOCAL, state_dir=state) as client:
        job = client.call("add", meta, strategy="rarest", paused=True)
        assert job["strategy"] == "rarest"
    with Session(root / "files", **LOCAL, state_dir=state) as client:
        restored, = client.call("list")
        assert restored["strategy"] == "rarest" and restored["stats"]["state"] == "paused"
    print("Rarest-first strategy persisted on restart", flush=True)


def failed_save(root):
    meta, _ = fixture(os.urandom(2 * BLOCK), BLOCK)
    state = root / "state"
    options = dict(**LOCAL, state_dir=str(state))
    with Session(root / "files", **options) as client:
        tid = client.call("add", meta)["id"]
        # Block the temporary settings file even when running as root.
        blocked = next(state.glob("*.ztstate")).with_suffix(".tmp")
        blocked.mkdir()
        cursor = client.call("events")["cursor"]
        for op, args in [
            ("pause", {}),
            ("select", {"files": []}),
            ("deselect_pieces", {"start": 0, "end": 1}),
        ]:
            try:
                client.call(op, id=tid, **args)
            except SessionError as error:
                assert error.code == -2, error
            else:
                raise AssertionError(f"{op} succeeded despite blocked state file")
            stats = client.call("status", id=tid)["stats"]
            assert stats["state"] == "live" and stats["remaining_bytes"] == 2 * BLOCK
        events = client.call("events", after=cursor)["events"]
        assert not any(e["type"] in {"paused", "resumed", "selection_changed", "done"} for e in events)
        blocked.rmdir()
        client.call("deselect_pieces", id=tid, start=0, end=1)
        client.call("pause", id=tid)
        blocked.mkdir()
        try:
            client.call("resume", id=tid)
        except SessionError as error:
            assert error.code == -2, error
        else:
            raise AssertionError("resume succeeded despite blocked state file")
        blocked.rmdir()
        assert client.call("status", id=tid)["stats"]["state"] == "paused"
        events = client.call("events", after=cursor)["events"]
        changes = [e["type"] for e in events if e["type"] in {"paused", "resumed", "selection_changed", "done"}]
        assert changes == ["selection_changed", "done", "paused"], changes
    with Session(root / "files", **options) as client:
        job, = client.call("list")
        assert job["stats"]["state"] == "paused" and job["stats"]["remaining_bytes"] == 0
    print("Failed state writes preserve activity, selection and event history", flush=True)


def rarity(root):
    with swarm(root, 3, strategy="rarest") as (client, tid, wires, data):
        common, seed = wires
        # Wait for the client's unchoke to confirm it processed the bitfield.
        common.socket.sendall(msg(5, b"\xc0") + msg(2))
        common.receive(1)
        seed.socket.sendall(msg(5, b"\xe0") + msg(1))
        requests = [seed.request() for _ in range(3)]
        assert requests[0][0] == 2, requests
        for req in requests:
            seed.reply(req, data)
        job = client.call("wait", id=tid, timeout_ms=2000)
        assert job["strategy"] == "rarest" and (root / "x").read_bytes() == data
    print("Rarest piece requested first", flush=True)


def priorities(root):
    with swarm(root, 5, peers=1, strategy="rarest") as (client, tid, wires, data):
        wire, = wires
        try:
            client.call("read", id=tid, file=0, offset=BLOCK, length=1, timeout_ms=60)
            raise AssertionError("unavailable range returned")
        except SessionError as err:
            assert err.code == -5
        with ThreadPoolExecutor(1) as pool:
            part = pool.submit(client.call, "read", id=tid, file=0, offset=3 * BLOCK,
                               length=BLOCK * 2, timeout_ms=3000)
            time.sleep(0.1)
            wire.socket.sendall(msg(5, b"\xf8") + msg(1))
            requests = [wire.request() for _ in range(5)]
            assert [r[0] for r in requests] == [3, 4, 0, 1, 2], requests
            for req in requests[:2]:
                wire.reply(req, data)
            assert part.result() == data[3 * BLOCK:]
            assert not client.call("status", id=tid)["stats"]["finished"]
    print("Read priority, range ordering and timeout cleanup passed", flush=True)


def endgame(root, reading=False):
    with swarm(root, 1) as (client, tid, wires, data), ThreadPoolExecutor(1) as pool:
        slow, fast = wires
        slow.socket.sendall(msg(5, b"\x80") + msg(1))
        original = slow.request()
        start = time.monotonic()
        fast.socket.sendall(msg(5, b"\x80") + msg(1))
        if reading:
            first = pool.submit(client.call, "read", id=tid, file=0, offset=0,
                                length=1, timeout_ms=3000)
        backup = fast.request()
        elapsed = time.monotonic() - start
        lower, upper = (0.15, 0.65) if reading else (0.5, 2.5)
        assert original == backup and lower < elapsed < upper, (original, backup, elapsed)
        fast.reply(backup, data)
        if reading:
            assert first.result() == data[:1]
        assert struct.unpack(">III", slow.receive(8)) == original
        stats = client.call("wait", id=tid, timeout_ms=2000)["stats"]
        assert stats["progress_bytes"] == len(data) and (root / "x").read_bytes() == data
    print(f"Stalled piece recovered in {elapsed:.3f}s (reader={reading}), original cancelled", flush=True)


def partial_endgame(root, reading=False):
    piece = 16 * BLOCK
    with swarm(root, 16, piece_length=piece) as (client, tid, wires, data), ThreadPoolExecutor(1) as pool:
        slow, fast = wires
        ready = msg(5, b"\x80") + msg(1)
        slow.socket.sendall(ready)
        requests = [slow.request() for _ in range(16)]
        missing = requests.pop(7)
        if reading:
            first = pool.submit(client.call, "read", id=tid, file=0, offset=0,
                                length=1, timeout_ms=3000)
        # Progress after reservation must not restart the reader or final-piece timer.
        time.sleep(0.13 if reading else 0.4)
        for req in reversed(requests):
            slow.reply(req, data, piece)
        deadline = time.monotonic() + 1
        while client.call("status", id=tid)["stats"]["received_bytes"] < 15 * BLOCK:
            assert time.monotonic() < deadline
            time.sleep(0.005)
        start = time.monotonic()
        fast.socket.sendall(ready)
        assert fast.request() == missing
        elapsed = time.monotonic() - start
        if reading:
            assert elapsed < 0.6, elapsed
            slow.socket.shutdown(socket.SHUT_RDWR)
        else:
            assert elapsed < 0.65, elapsed
        fast.reply(missing, data, piece)
        if reading:
            assert first.result() == data[:1]
        else:
            assert struct.unpack(">III", slow.receive(8)) == missing
        stats = client.call("wait", id=tid, timeout_ms=3000)["stats"]
        assert stats["received_bytes"] == piece and (root / "x").read_bytes() == data
    print(f"Only missing block requested after {elapsed:.3f}s (reader={reading})", flush=True)


def slow_backup(root):
    piece = 16 * BLOCK
    with swarm(root, 48, peers=3, piece_length=piece) as (client, tid, wires, data):
        primary, other, spare = wires
        spare.socket.sendall(msg(5, b"\x20") + msg(1))
        requests = [spare.request() for _ in range(16)]
        # Two replies over 240 ms establish a slow block time on the spare.
        for i, request in enumerate(requests):
            if i < 2:
                time.sleep(0.12)
            spare.reply(request, data, piece)
        deadline = time.monotonic() + 2
        while client.call("status", id=tid)["stats"]["progress_bytes"] != piece:
            assert time.monotonic() < deadline
            time.sleep(0.01)
        other.socket.sendall(msg(5, b"\x40") + msg(1))
        other.request()
        primary.socket.sendall(msg(5, b"\x80") + msg(1))
        first = primary.request()
        start = time.monotonic()
        spare.socket.sendall(msg(4, struct.pack(">I", 0)))
        assert spare.request() == first
        elapsed = time.monotonic() - start
        assert 1.25 < elapsed < 2.5, elapsed
    print("Slow spare deferred a background duplicate, then retried", flush=True)


def progressing_endgame(root):
    piece = 16 * BLOCK
    with swarm(root, 32, peers=3, piece_length=piece) as (client, tid, wires, data):
        primary, other, spare = wires
        primary.socket.sendall(msg(5, b"\x80") + msg(1))
        first = [primary.request() for _ in range(16)]
        other.socket.sendall(msg(5, b"\x40") + msg(1))
        second = [other.request() for _ in range(16)]
        # Keep both pieces progressing beyond the stall threshold.
        for i in range(4):
            time.sleep(0.21)
            primary.reply(first[i], data, piece)
            other.reply(second[i], data, piece)
        deadline = time.monotonic() + 1
        while client.call("status", id=tid)["stats"]["received_bytes"] < 8 * BLOCK:
            assert time.monotonic() < deadline
            time.sleep(0.005)
        spare.socket.sendall(msg(5, b"\x80") + msg(1))
        spare.socket.settimeout(0.45)
        for expected in first[4:]:
            request = spare.request()
            assert request == expected
            spare.reply(request, data, piece)
        for request in second[4:]:
            other.reply(request, data, piece)
        stats = client.call("wait", id=tid, timeout_ms=3000)["stats"]
        assert stats["received_bytes"] == len(data) and (root / "x").read_bytes() == data
    print("Idle peer rescued a progressing piece before the last reservation", flush=True)


def backup_trial(root, slow_first=False):
    with swarm(root, 3, peers=3) as (client, tid, wires, data):
        primary, slow, fast = wires
        primary.socket.sendall(msg(5, b"\x80") + msg(1))
        original = primary.request()
        slow.socket.sendall(msg(5, b"\xc0") + msg(1))
        slow_req = slow.request()
        if slow_first:
            time.sleep(0.21)
            slow.reply(slow_req, data)
            fast.receive(4)
        fast.socket.sendall(msg(5, b"\xa0") + msg(1))
        fast_req = fast.request()
        assert [original[0], slow_req[0], fast_req[0]] == [0, 1, 2]
        fast.reply(fast_req, data)
        if not slow_first:
            time.sleep(0.21)
            slow.reply(slow_req, data)
            fast.receive(4)
        # Drain the remaining HAVE messages before watching for REQUEST.
        slow.receive(4)
        slow.receive(4)
        fast.receive(4)
        ready, _, _ = select.select([fast.socket, slow.socket], [], [], 2)
        assert len(ready) == 1
        winner = fast if ready[0] is fast.socket else slow
        assert winner.request() == original
        if winner is slow:
            time.sleep(0.21)
        winner.reply(original, data)
        assert struct.unpack(">III", primary.receive(8)) == original
        client.call("wait", id=tid, timeout_ms=3000)
        assert (root / "x").read_bytes() == data
        return winner is fast


def fastest_backup(root):
    assert backup_trial(root, slow_first=True)
    print("Faster eligible peer recovered the stalled block", flush=True)


def stalled_batch(root, fast_extension=False):
    with swarm(root, 16, strategy="rarest", fast_extension=fast_extension) as (client, tid, wires, data):
        slow, fast = wires
        ready = (msg(14) if fast_extension else msg(5, b"\xff\xff")) + msg(1)
        slow.socket.sendall(ready)
        pending = {slow.request() for _ in range(16)}
        fast.socket.sendall(ready)
        # The second peer gets a limited number of backups. A late response
        # to a cancelled request must not disconnect the first peer.
        first = fast.request()
        fast.reply(first, data)
        assert struct.unpack(">III", slow.receive(8)) == first
        slow.reply(first, data)
        pending.remove(first)
        for _ in range(15):
            req = fast.request()
            pending.remove(req)
            fast.reply(req, data)
        assert not pending
        stats = client.call("wait", id=tid, timeout_ms=3000)["stats"]
        assert stats["progress_bytes"] == len(data) and (root / "x").read_bytes() == data
        assert struct.unpack(">III", slow.receive(8)) != first
    print("Stalled batch reassigned, late cancelled reply ignored", flush=True)


def window(root):
    with swarm(root, 160, peers=1) as (client, tid, wires, data):
        wire, = wires
        wire.socket.sendall(msg(5, b"\xff" * 20) + msg(1))
        requests = [wire.request() for _ in range(16)]
        time.sleep(0.3)
        wire.reply(requests[0], data)
        wire.receive(4)
        stats, = client.call("peers", id=tid)["peers"].values()
        assert 4 <= stats["request_window"] < len(requests), stats
        for req in requests[1:]:
            wire.reply(req, data)
        for _ in range(160 - len(requests)):
            wire.reply(wire.request(), data)
        client.call("wait", id=tid, timeout_ms=3000)
        assert (root / "x").read_bytes() == data
    print("Adaptive request window shrank after delayed reply and transfer finished", flush=True)


def remote_window(root):
    with swarm(root, 8, peers=1, extended=True) as (client, tid, wires, data):
        wire, = wires
        wire.socket.sendall(msg(20, b"\x00d1:mde4:reqqi1ee") + msg(5, b"\xff") + msg(1))
        first = wire.request()
        stats, = client.call("peers", id=tid)["peers"].values()
        assert stats["request_window"] == 1, stats
        assert not select.select([wire.socket], [], [], 0.1)[0], "extra request before reply"
        wire.reply(first, data)
        for _ in range(7):
            wire.reply(wire.request(), data)
        client.call("wait", id=tid, timeout_ms=3000)
        assert (root / "x").read_bytes() == data
    print("Remote reqq=1 respected through completion", flush=True)


def next_piece(root):
    piece = 2 << 20
    with swarm(root, 129, peers=1, piece_length=piece) as (client, tid, wires, data):
        wire, = wires
        wire.socket.sendall(msg(5, b"\xc0") + msg(1))
        for offset in range(0, piece, BLOCK):
            req = wire.request()
            assert req == (0, offset, BLOCK), req
            if offset == 0:
                time.sleep(0.15)
            if offset + BLOCK < piece:
                wire.reply(req, data)
        # Withhold the final block until the next piece is already in flight.
        tail = wire.request()
        assert tail == (1, 0, BLOCK), tail
        wire.reply(tail, data, piece)
        wire.reply(req, data)
        client.call("wait", id=tid, timeout_ms=3000)
        assert (root / "x").read_bytes() == data
    print("Next piece requested before the previous piece finished", flush=True)


def fragmented_block(root):
    with swarm(root, 1, peers=1) as (client, tid, peers, data):
        peer, = peers
        peer.socket.sendall(msg(5, b"\x80") + msg(1))
        assert peer.request() == (0, 0, BLOCK)
        frame = msg(7, struct.pack(">II", 0, 0) + data)
        # Keepalive, split length prefix and a payload larger than the initial buffer.
        peer.socket.sendall(bytes(4) + frame[:2])
        time.sleep(.02)
        peer.socket.sendall(frame[2:2049])
        time.sleep(.02)
        peer.socket.sendall(frame[2049:])
        client.call("wait", id=tid, timeout_ms=3000)
        assert (root / "x").read_bytes() == data
    print("Fragmented single-block reply after keepalive passed", flush=True)


def peer_budget(root):
    with ExitStack() as stack:
        client = stack.enter_context(Session(root, **LOCAL, peer_limit=8, session_peer_limit=6))

        def add(name):
            data = os.urandom(256 * BLOCK)
            meta, _ = fixture(data, BLOCK)
            meta = meta.replace(b"4:name1:x", b"4:name1:" + name, 1)
            digest = hashlib.sha1(meta[len(b"d4:info"):-1]).digest()
            sockets = [stack.enter_context(socket.socket()) for _ in range(6)]
            for sock in sockets:
                sock.bind(("127.0.0.1", 0))
                sock.listen()
            peers = [f"127.0.0.1:{sock.getsockname()[1]}" for sock in sockets]
            job = client.call("add", meta, peers=peers)

            def accept():
                ready, _, _ = select.select(sockets, [], [], 5)
                assert ready, client.call("status", id=job["id"])
                return Peer(stack, ready[0].accept()[0], digest)

            return job["id"], accept, data

        background, connect, _ = add(b"x")
        initial = [connect() for _ in range(6)]
        assert client.call("info")["peer_slots_used"] == len(initial)
        stream, connect, data = add(b"y")
        pool = stack.enter_context(ThreadPoolExecutor(1))
        read = pool.submit(client.call, "read", id=stream, file=0, offset=0,
                           length=BLOCK, timeout_ms=7000)
        wires = [connect() for _ in range(4)]
        for tid, count in [(background, 2), (stream, 4)]:
            stats = client.call("status", id=tid)["stats"]
            assert stats["peer_target"] == 8 and stats["peer_limit"] == count, stats
            assert stats["num_peers"] == count, stats
        assert client.call("info")["peer_slots_used"] == 6
        wires[0].socket.sendall(msg(5, b"\x80" + bytes(31)) + msg(1))
        wires[0].reply(wires[0].request(), data)
        assert read.result() == data[:BLOCK]
        client.call("pause", id=stream)
        deadline = time.monotonic() + 4
        while client.call("status", id=background)["stats"]["peer_limit"] != 6:
            assert time.monotonic() < deadline
            time.sleep(0.05)
    print("Shared peer limit, playback priority and pause passed", flush=True)


def upload(root):
    with Session(root, **LOCAL, upload_slots=1) as client, ExitStack() as stack:
        (root / "file").write_bytes(os.urandom(BLOCK))
        job = client.call("seed", path="file")
        digest = bytes.fromhex(job["hash"])
        port = int(client.call("info")["listen"].split(":")[1])
        a, b = [Peer(stack, socket.create_connection(("127.0.0.1", port)), digest, True)
                for _ in range(2)]
        a.socket.sendall(msg(2))
        a.receive(1)
        b.socket.sendall(msg(2))
        b.socket.settimeout(0.2)
        try:
            assert not b.socket.recv(1), "second peer unchoked while only slot in use"
        except TimeoutError:
            pass
        b.socket.settimeout(4)
        a.socket.sendall(msg(3))
        b.receive(1)
        b.socket.sendall(msg(6, struct.pack(">III", 0, 0, BLOCK)))
        assert b.receive(7)[8:] == (root / "file").read_bytes()
    print("Upload slot limit and immediate reassignment passed", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        for case in (restart, failed_save, rarity, priorities, endgame, partial_endgame,
                     fastest_backup, slow_backup, progressing_endgame, stalled_batch, window, remote_window, next_piece, fragmented_block, peer_budget, upload):
            case(Path(tmp) / case.__name__)
        stalled_batch(Path(tmp) / "fast_seeds", fast_extension=True)
        endgame(Path(tmp) / "reader", reading=True)
        partial_endgame(Path(tmp) / "partial_reader", reading=True)

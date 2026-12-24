"""Small, controlled loopback swarms exercising the public Rust session ABI."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
import os
from pathlib import Path
import socket
import struct
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "examples"))
from session import Session, SessionError

os.environ["ZT_ENGINE"] = "rust"
from abi import fixture

LOCAL = dict(engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False, trackers=False)
BLOCK = 16384
HELLO = b"\x13BitTorrent protocol" + bytes(8)


def msg(kind, payload=b""):
    return struct.pack(">IB", 1 + len(payload), kind) + payload


class Peer:
    def __init__(self, stack, sock, swarm, inbound=False):
        self.socket = stack.enter_context(sock)
        sock.settimeout(4)
        self.stream = stack.enter_context(sock.makefile("rb"))
        hello = HELLO + swarm + os.urandom(20)
        if inbound:
            sock.sendall(hello)
        assert self.stream.read(68)[28:48] == swarm
        if not inbound:
            sock.sendall(hello)
        self.receive(5)

    def receive(self, kind):
        while True:
            size, = struct.unpack(">I", self.stream.read(4))
            packet = self.stream.read(size)
            if packet and packet[0] == kind:
                return packet[1:]

    def request(self):
        return struct.unpack(">III", self.receive(6))

    def reply(self, request, data):
        index, offset, length = request
        start = index * BLOCK + offset
        self.socket.sendall(msg(7, struct.pack(">II", index, offset) + data[start:start + length]))


@contextmanager
def swarm(root, count, peers=2, **options):
    data = os.urandom(count * BLOCK)
    meta, digest = fixture(data, BLOCK)
    with ExitStack() as stack:
        listeners = []
        for _ in range(peers):
            sock = stack.enter_context(socket.socket())
            sock.bind(("127.0.0.1", 0))
            sock.listen()
            sock.settimeout(4)
            listeners.append(sock)
        client = stack.enter_context(Session(root, **LOCAL))
        addrs = [f"127.0.0.1:{s.getsockname()[1]}" for s in listeners]
        job = client.call("add", meta, peers=addrs, **options)
        wires = [Peer(stack, s.accept()[0], digest) for s in listeners]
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


def endgame(root):
    with swarm(root, 1) as (client, tid, wires, data):
        slow, fast = wires
        slow.socket.sendall(msg(5, b"\x80") + msg(1))
        original = slow.request()
        start = time.monotonic()
        fast.socket.sendall(msg(5, b"\x80") + msg(1))
        backup = fast.request()
        elapsed = time.monotonic() - start
        assert original == backup and 0.5 < elapsed < 2.5, (original, backup, elapsed)
        fast.reply(backup, data)
        assert struct.unpack(">III", slow.receive(8)) == original
        stats = client.call("wait", id=tid, timeout_ms=2000)["stats"]
        assert stats["progress_bytes"] == len(data) and (root / "x").read_bytes() == data
    print(f"Stalled final piece recovered in {elapsed:.3f}s, original request cancelled", flush=True)


def stalled_batch(root):
    with swarm(root, 16, strategy="rarest") as (client, tid, wires, data):
        slow, fast = wires
        ready = msg(5, b"\xff\xff") + msg(1)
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
        requests = [wire.request() for _ in range(64)]
        time.sleep(0.3)
        wire.reply(requests[0], data)
        wire.receive(4)
        stats, = client.call("peers", id=tid)["peers"].values()
        assert 4 <= stats["request_window"] < 64, stats
        for req in requests[1:]:
            wire.reply(req, data)
        for _ in range(96):
            wire.reply(wire.request(), data)
        client.call("wait", id=tid, timeout_ms=3000)
        assert (root / "x").read_bytes() == data
    print("Adaptive request window shrank after delayed reply and transfer finished", flush=True)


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
        for case in (restart, rarity, priorities, endgame, stalled_batch, window, upload):
            case(Path(tmp) / case.__name__)

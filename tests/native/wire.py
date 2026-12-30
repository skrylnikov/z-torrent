"""Loopback BEP 6, BEP 11, BEP 55, NAT-PMP and MSE tests through the session ABI."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import struct
import sys
import tempfile
from threading import Event

from scheduler import BLOCK, HELLO, LOCAL, Session, SessionError, fixture, msg


def connect(stack, client, digest, fast=True, ext=False):
    port = int(client.call("info")["listen"].split(":")[1])
    sock = stack.enter_context(socket.create_connection(("127.0.0.1", port), timeout=4))
    stream = stack.enter_context(sock.makefile("rb"))
    h = bytearray(HELLO)
    if fast:
        h[27] |= 4
    if ext:
        h[25] |= 16
    sock.sendall(h + digest + os.urandom(20))
    hello = stream.read(68)
    assert hello[28:48] == digest and hello[27] & 4
    return sock, stream


def packet(stream, kind):
    while True:
        size, = struct.unpack(">I", stream.read(4))
        frame = stream.read(size)
        if frame and frame[0] == kind:
            return frame[1:]


def fast(root):
    data = os.urandom(BLOCK * 16)
    meta, digest = fixture(data, BLOCK)
    with Session(root / "fast", **LOCAL, upload_slots=1) as client, ExitStack() as stack:
        tid = client.call("add", meta)["id"]
        sock, stream = connect(stack, client, digest)
        assert not packet(stream, 15)
        sock.sendall(msg(14) + msg(17, struct.pack(">I", 9)))
        request = packet(stream, 6)
        assert struct.unpack(">III", request) == (9, 0, BLOCK)
        sock.sendall(msg(16, request) + msg(13, struct.pack(">I", 7)) + msg(1))
        first = packet(stream, 6)
        assert struct.unpack(">III", first) == (7, 0, BLOCK), first
        requests = [first] + [packet(stream, 6) for _ in range(15)]
        sock.sendall(msg(0))
        for req in requests:
            index, start, length = struct.unpack(">III", req)
            off = index * BLOCK + start
            sock.sendall(msg(7, req[:8] + data[off:off+length]))
        client.call("wait", id=tid, timeout_ms=3000)
        assert (root / "fast/x").read_bytes() == data
        sock.sendall(msg(2))
        packet(stream, 1)
        other, stream = connect(stack, client, digest)
        assert not packet(stream, 14)
        other.sendall(msg(15) + msg(2))
        allowed = {struct.unpack(">I", packet(stream, 17))[0] for _ in range(10)}
        assert len(allowed) == 10
        missing = next(iter(set(range(16)) - allowed))
        denied = struct.pack(">III", missing, 0, BLOCK)
        other.sendall(msg(6, denied))
        assert packet(stream, 16) == denied
        index = min(allowed)
        other.sendall(msg(6, struct.pack(">III", index, 0, BLOCK)))
        assert packet(stream, 7)[8:] == data[index*BLOCK:(index+1)*BLOCK]
    print("BEP 6 availability, suggestions, allowed fast, rejection and choke passed", flush=True)


def v2_tail(root):
    data = os.urandom(3 * BLOCK + 17)
    with Session(root / "tail", **LOCAL) as client, ExitStack() as stack:
        (root / "tail/x").write_bytes(data)
        job = client.call("seed", path="x", version="v2", piece_length=2 * BLOCK)
        sock, stream = connect(stack, client, bytes.fromhex(job["hash_v2"])[:20])
        sock.sendall(msg(15) + msg(2))
        packet(stream, 1)
        for length in (17, BLOCK):
            sock.sendall(msg(6, struct.pack(">III", 1, BLOCK, length)))
            assert packet(stream, 7)[8:] == data[-17:].ljust(length, b"\0")
        assert (root / "tail/x").read_bytes() == data
    print("BEP 52 short and padded final block passed", flush=True)


def pex(root):
    data = os.urandom(BLOCK)
    meta, digest = fixture(data, BLOCK)
    with Session(root / "pex-up", **LOCAL) as up, Session(root / "pex-down", **LOCAL) as down, ExitStack() as stack:
        (root / "pex-up/x").write_bytes(data)
        up.call("add", meta, overwrite=True)
        tid = down.call("add", meta)["id"]
        hint, h = connect(stack, down, digest, fast=False, ext=True)
        assert b"ut_pex" in packet(h, 20)
        addr = socket.inet_aton("127.0.0.1") + struct.pack(">H", int(up.call("info")["listen"].split(":")[1]))
        hint.sendall(msg(20, b"\x00d1:md6:ut_pexi7ee1:pi12345ee") +
                     msg(20, b"\x02d5:added6:" + addr + b"e"))
        down.call("wait", id=tid, timeout_ms=4000)
        assert (root / "pex-down/x").read_bytes() == data
        target, t = connect(stack, down, digest, fast=False, ext=True)
        assert b"ut_pex" in packet(t, 20)
        target.sendall(msg(20, b"\x00d1:md6:ut_pexi9eee"))
        update = packet(t, 20)
        advertised = socket.inet_aton("127.0.0.1") + struct.pack(">H", 12345)
        assert update.startswith(b"\x09d5:added") and advertised in update, update
    with Session(root / "punch", **LOCAL, utp=True) as client, ExitStack() as stack:
        client.call("add", meta)
        peer, stream = connect(stack, client, digest, ext=True)
        assert b"12:ut_holepunchi3e" in packet(stream, 20)
        endpoint = socket.inet_aton("127.0.0.1") + struct.pack(">H", 12345)
        peer.sendall(msg(20, b"\x00d1:md12:ut_holepunchi17eee") +
                     msg(20, b"\x03\x00\x00" + endpoint + bytes(4)))
        assert packet(stream, 20) == b"\x11\x02\x00" + endpoint + struct.pack(">I", 1)
    with Session(root / "private", **LOCAL, utp=True) as client, ExitStack() as stack:
        private = meta[:-2] + b"7:privatei1eee"
        result = client.call("add", private)
        _, stream = connect(stack, client, bytes.fromhex(result["hash"]), fast=False, ext=True)
        hello = packet(stream, 20)
        assert b"ut_pex" not in hello and b"ut_holepunch" not in hello
    with Session(root / "no-pex", **LOCAL, utp=True, ut_pex=False) as client, ExitStack() as stack:
        client.call("add", meta)
        _, stream = connect(stack, client, digest, fast=False, ext=True)
        hello = packet(stream, 20)
        assert b"ut_pex" not in hello and b"ut_holepunch" not in hello
    print("Inbound PEX bootstrap, advertised port, outgoing delta and private swarm passed", flush=True)


def pmp(root):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as gateway, ThreadPoolExecutor(1) as pool:
        gateway.bind(("127.0.0.1", 0))
        gateway.settimeout(4)
        endpoint = "127.0.0.1:" + str(gateway.getsockname()[1])
        renewed = Event()

        def serve():
            requests = []
            while len(requests) < 12:
                payload, addr = gateway.recvfrom(1024)
                version, op, reserved, internal, external, lifetime = struct.unpack(">BBHHHI", payload)
                assert version == reserved == 0 and op in (1, 2) and internal
                requests.append((op, internal, external, lifetime))
                gateway.sendto(struct.pack(">BBHIHHI", 0, op+128, 0, 60, internal, 42007, 2), addr)
                if all(sum(r[0] == proto and r[-1] > 0 for r in requests) >= 2 for proto in (1, 2)):
                    renewed.set()
                if lifetime == 0 and len([r for r in requests if r[-1] == 0]) == 2:
                    return requests
            raise AssertionError(requests)

        future = pool.submit(serve)
        with Session(root / "pmp", **LOCAL, utp=True, nat_pmp=True, nat_pmp_gateway=endpoint) as client:
            info = client.call("info")
            assert info["announce_port"] == 42007 and info["nat_pmp"]["active"]
            port = int(info["listen"].split(":")[1])
            assert renewed.wait(3), "missing NAT-PMP renewal"
        requests = future.result()
        for op in (1, 2):
            assert requests.count((op, port, 0, 0)) == 1
            assert (op, port, 42007, 3600) in requests
            assert len([r for r in requests if r[0] == op and r[-1]]) >= 2
        def reassign():
            payload, addr = gateway.recvfrom(1024)
            _, op, _, internal, external, lifetime = struct.unpack(">BBHHHI", payload)
            assert external == 42008 and lifetime > 0
            gateway.sendto(struct.pack(">BBHIHHI", 0, op+128, 0, 60, internal, 42007, 2), addr)
            cleanup, sender = gateway.recvfrom(1024)
            assert sender == addr
            assert struct.unpack(">BBHHHI", cleanup) == (0, op, 0, internal, 0, 0)

        future = pool.submit(reassign)
        try:
            with Session(root / "fixed", **LOCAL, nat_pmp=True, nat_pmp_gateway=endpoint,
                         announce_port=42008):
                raise AssertionError("gateway changed a fixed announce_port")
        except SessionError as err:
            assert "common advertised port" in str(err), err
        future.result()
    print("NAT-PMP TCP and UDP port assignment, renewal, conflict and cleanup passed", flush=True)


def mse(root):
    data = os.urandom(BLOCK * 8 + 1)
    meta, digest = fixture(data, BLOCK)
    with Session(root / "mse-up", **LOCAL, tcp_encryption="required") as up, \
            Session(root / "mse-down", **LOCAL, tcp_encryption="required") as down:
        (root / "mse-up/x").write_bytes(data)
        up.call("add", meta, overwrite=True)
        endpoint = up.call("info")["listen"]
        port = int(endpoint.split(":")[1])
        with socket.create_connection(("127.0.0.1", port), timeout=2) as sock:
            sock.sendall(HELLO + digest + os.urandom(20))
            try:
                assert not sock.recv(1)
            except ConnectionResetError:
                pass
        job = down.call("add", magnet="magnet:?xt=urn:btih:" + digest.hex(), peers=[endpoint], timeout_ms=6000)
        down.call("wait", id=job["id"], timeout_ms=6000)
        assert (root / "mse-down/x").read_bytes() == data
    print("Required MSE TCP magnet and transfer, plaintext refused", flush=True)
    for version in ("v2", "hybrid"):
        src, dest = root / (version + "-src"), root / (version + "-dest")
        with Session(src, **LOCAL, tcp_encryption="required") as up, Session(
            dest, **LOCAL, tcp_encryption="required"
        ) as down:
            (src / "multi-piece").write_bytes(data)
            job = up.call("seed", path="multi-piece", version=version, piece_length=BLOCK)
            copy = down.call("add", magnet=job["magnet"], peers=[up.call("info")["listen"]],
                             timeout_ms=6000)
            down.call("wait", id=copy["id"], timeout_ms=6000)
            assert (dest / "multi-piece").read_bytes() == data
        print(version, "encrypted metadata, piece layers and transfer passed", flush=True)


def fallback(root):
    data = os.urandom(BLOCK + 9)
    meta, _ = fixture(data, BLOCK)
    with Session(root / "plain", **LOCAL) as up, Session(
        root / "preferred", **LOCAL, tcp_encryption="preferred"
    ) as down:
        (root / "plain/x").write_bytes(data)
        up.call("add", meta, overwrite=True)
        job = down.call("add", meta, peers=[up.call("info")["listen"]])
        down.call("wait", id=job["id"], timeout_ms=7000)
        assert (root / "preferred/x").read_bytes() == data
    print("Preferred MSE reconnect to plaintext-only seed passed", flush=True)


def node(root, port):
    data = (root / "payload").read_bytes()
    meta = (root / "meta.torrent").read_bytes()
    with Session(root / ("rx" if port else "tx"), **LOCAL, tcp_encryption="required") as client:
        if port:
            job = client.call("add", magnet=sys.argv[3],
                              peers=["127.0.0.1:" + port], timeout_ms=7000)
            client.call("wait", id=job["id"], timeout_ms=7000)
            assert (root / "rx/x").read_bytes() == data
        else:
            (root / "tx/x").write_bytes(data)
            client.call("add", meta, overwrite=True)
            print(client.call("info")["listen"], flush=True)
            sys.stdin.read()


if __name__ == "__main__":
    if len(sys.argv) > 1:
        node(Path(sys.argv[1]), sys.argv[2])
    else:
        with tempfile.TemporaryDirectory() as tmp:
            for test in (fast, v2_tail, pex, pmp, mse, fallback):
                test(Path(tmp))

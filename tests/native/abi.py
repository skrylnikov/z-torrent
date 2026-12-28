"""Exercise the Blood C ABI without a Node runtime."""
import ctypes as c
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import socket
import struct
import sys
import time

from metainfo import fixture

ext = "dylib" if sys.platform == "darwin" else "so"
if os.environ.get("ZT_ENGINE", "blood") != "blood":
    raise ValueError("This host is for Blood. Use bindings/python/session.py for Rust.")
library = "libztorrent"
lib = c.CDLL(str(Path(__file__).resolve().parents[2] / "native/dist" / f"{library}.{ext}"))
handle = c.c_uint64
span = (c.c_void_p, c.c_size_t)
ip = b"127.0.0.1"
lib.blood_last_trap_msg.restype = c.c_char_p


def bind(name, result, *args):
    fn = getattr(lib, "zt_" + name)
    fn.restype = result
    fn.argtypes = args

    def checked(*values):
        value = fn(*values)
        if lib.blood_last_trap_code():
            raise RuntimeError(name, lib.blood_last_trap_msg())
        return value

    return checked


inspect = bind("inspect", handle, *span, *span)
seed = bind("seed", c.c_int, handle, *span, *span, *span)
download = bind("download", c.c_int, handle, *span, *span, *span)
connect = bind("tcp_connect", handle, *span, c.c_uint16)
listen = bind("tcp_listen", handle, *span, c.c_uint16)
tcp_port = bind("tcp_port", c.c_uint16, handle)
accept = bind("tcp_accept", handle, handle)
rtc = bind("rtc_create", handle, c.c_int)
local = bind("rtc_local", c.c_int, handle, *span)
remote = bind("rtc_remote", c.c_int, handle, *span, c.c_int)
tracker = bind("tracker_connect", handle, *span, *span, *span, c.c_int)
tracker_accept = bind("tracker_accept", handle, *span, *span, *span, c.c_int)
close = bind("close", None, handle)


@contextmanager
def worker():
    if lib.blood_thread_enter():
        raise RuntimeError("Cannot enter Blood runtime")
    try:
        yield
    finally:
        lib.blood_thread_leave()


def transfer(h, source, torrent, data, peer_id):
    try:
        assert h, "Connection failed"
        run = seed if source else download
        result = run(h, torrent, len(torrent), peer_id, 20, data, len(data))
        assert result == 0, (run, result)
    finally:
        close(h)


def connection_pair(webrtc):
    if webrtc:
        a, b = rtc(1), rtc(0)
        assert a and b
        sdp = c.create_string_buffer(65536)
        for sender, receiver, offer in [(a, b, 1), (b, a, 0)]:
            n = local(sender, sdp, len(sdp))
            assert n > 0 and remote(receiver, sdp, n, offer) == 0
    else:
        listener = listen(ip, len(ip), 0)
        assert listener
        b = connect(ip, len(ip), tcp_port(listener))
        assert b
        a = accept(listener)
        close(listener)
    assert a and b
    return a, b


def loopback(webrtc, size):
    payload = os.urandom(size)
    torrent, swarm = fixture(payload, 32768)
    info_hash = c.create_string_buffer(20)
    assert inspect(torrent, len(torrent), info_hash, 20) == size
    assert info_hash.raw == swarm
    for end in range(min(len(torrent), 128)):
        assert inspect(torrent, end, info_hash, 20) == 0
    target = c.create_string_buffer(size)
    a, b = connection_pair(webrtc)
    assert seed(a, torrent, len(torrent), os.urandom(20), 20, target, size) == -4

    def upload():
        with worker():
            transfer(a, True, torrent, payload, os.urandom(20))

    start, cpu = time.monotonic(), time.process_time()
    with ThreadPoolExecutor(1) as pool:
        future = pool.submit(upload)
        transfer(b, False, torrent, target, os.urandom(20))
        future.result()
    elapsed, cost = time.monotonic() - start, time.process_time() - cpu
    assert target.raw == payload
    if "--bench" in sys.argv:
        print(json.dumps({"elapsed": elapsed, "cpu": cost}))
        return
    print("WebRTC" if webrtc else "TCP", size, "bytes",
          round(size / 2**20 / elapsed, 1), "MiB/s", round(cost, 4), "CPU s")


def check_messages():
    payload = os.urandom(16384 + 17)
    torrent, swarm = fixture(payload, 32768)
    multiple = torrent.replace(b"6:lengthi16401e",
        b"5:filesld6:lengthi8000e4:pathl1:aeed6:lengthi8401e4:pathl1:beee")
    digest = c.create_string_buffer(20)
    assert inspect(multiple, len(multiple), digest, 20) == len(payload)
    assert digest.raw == hashlib.sha1(multiple[7:-1]).digest()
    for bad in (torrent + b"e", torrent.replace(b"i32768e", b"i0e"),
                torrent.replace(b"i32768e", b"i2e"), torrent.replace(b"i16401e", b"i-1e")):
        assert inspect(bad, len(bad), digest, 20) == 0

    # Two pieces, one padded with an all-zero leaf. The layer lives outside info.
    sha = lambda data: hashlib.sha256(data).digest()
    last_root = sha(sha(b"x") + bytes(32))
    # First piece includes the final 17 bytes of payload and zero-filled data.
    first_root = sha(sha(payload[:16384]) + sha(payload[16384:].ljust(16384, bytes(1))))
    root = sha(first_root + last_root)
    info = (b"d9:file treed1:xd0:d6:lengthi32769e11:pieces root32:" + root
            + b"eee12:meta versioni2e4:name1:x12:piece lengthi32768ee")
    meta = b"d4:info" + info + b"12:piece layersd32:" + root + b"64:" + first_root + last_root + b"ee"
    assert inspect(meta, len(meta), digest, 20) == 32769
    assert digest.raw == sha(info)[:20]
    broken = meta[:-3] + bytes([meta[-3] ^ 1]) + meta[-2:]
    assert inspect(broken, len(broken), digest, 20) == 0

    def piece(offset, data):
        return struct.pack(">IBII", len(data) + 9, 7, 0, offset) + data

    def receive(stream, expected):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            sock.listen(1)
            h = connect(ip, len(ip), sock.getsockname()[1])
            assert h
            try:
                peer, _ = sock.accept()
                with peer:
                    peer.sendall(stream)
                    peer.shutdown(socket.SHUT_WR)
                    target = c.create_string_buffer(len(payload))
                    result = download(h, torrent, len(torrent), os.urandom(20), 20, target, len(target))
                    assert result == expected, (result, expected)
                    if expected == 0:
                        assert target.raw == payload
            finally:
                close(h)

    handshake = bytes([19]) + b"BitTorrent protocol" + bytes(8) + swarm + os.urandom(20)
    bits = struct.pack(">IBB", 2, 5, 128)
    unchoke = struct.pack(">IB", 1, 1)
    start = handshake + bits + unchoke
    last = piece(16384, payload[16384:])
    first = piece(0, payload[:16384])
    receive(start + last + bytes(4) + first, 0)
    receive(start + first + piece(16384, bytes(17)), -4)
    receive(start + last + last, -3)
    receive(start + piece(16384, bytes(18)), -3)
    receive(start + first, -2)
    receive(start + first + bytes(3), -2)
    receive(start + first + last[:-1], -2)
    receive(handshake + bytes([255]) * 4, -3)
    receive(handshake[:28] + bytes(40), -3)
    receive(handshake + first, -3)


if __name__ == "__main__":
    with worker():
        if "--bench" in sys.argv:
            loopback("--webrtc" in sys.argv, int(sys.argv[-1]))
        else:
            check_messages()
            loopback(False, 2**20 + 17)
            loopback(True, 2**20 + 17)

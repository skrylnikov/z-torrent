"""Linux RSS comparison. Run with ulimit -n 8192, Python libtorrent and the native C build."""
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

STAGES = (100, 500, 1000)
HELLO = b"\x13BitTorrent protocol"


def simulate():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(256)
        listener.settimeout(15)
        print(listener.getsockname()[1], flush=True)
        peers = {}
        for line in sys.stdin:
            while len(peers) < int(line):
                sock = listener.accept()[0]
                sock.settimeout(15)
                hello = sock.recv(68, socket.MSG_WAITALL)
                key = hello[28:48]
                if len(hello) != 68 or not hello.startswith(HELLO) or key in peers:
                    raise ValueError("unexpected handshake")
                sock.sendall(HELLO + bytes(8) + key + os.urandom(20) + b"\0\0\0\2\5\x80")
                while True:
                    size, = struct.unpack(">I", sock.recv(4, socket.MSG_WAITALL))
                    if sock.recv(size, socket.MSG_WAITALL) == b"\x02":
                        break
                peers[key] = sock
            if any(s.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 1) != b"\x01" for s in peers.values()):
                raise RuntimeError("peer disconnected")
            print("ready", flush=True)


def measure(engine, root, peers):
    endpoint = ("127.0.0.1", int(peers.stdout.readline()))
    if engine == "ztorrent":
        os.environ["ZT_RUST_NATIVE_ONLY"] = "1"
        sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
        from session import Session
        session = Session(root, engine="native", listen="127.0.0.1:0", ipv4_only=True,
                          session_peer_limit=2000, dht=False, trackers=False, ut_pex=False)
    else:
        import libtorrent as lt
        session = lt.session(dict(listen_interfaces="127.0.0.1:0", enable_dht=False,
                                  enable_lsd=False, enable_upnp=False, enable_natpmp=False,
                                  connections_limit=2000, connection_speed=2000,
                                  enable_outgoing_utp=False, out_enc_policy=2))
    jobs = []
    samples = []

    def sample(count):
        print(engine, len(jobs), count, file=sys.stderr)
        time.sleep(.5)
        rss = int(Path("/proc/self/status").read_text().split("VmRSS:")[1].split()[0])
        samples.append(dict(jobs=len(jobs), peers=count, rss_bytes=rss * 1024))

    sample(0)
    for count in STAGES:
        for i in range(len(jobs), count):
            name = str(i).encode()
            meta = (b"d4:infod6:lengthi16384e4:name%d:" % len(name) + name
                    + b"12:piece lengthi16384e6:pieces20:" + hashlib.sha1(bytes(range(256)) * 64).digest() + b"ee")
            if engine == "ztorrent":
                jobs.append(session.call("add", meta)["id"])
            else:
                params = lt.add_torrent_params()
                params.ti = lt.torrent_info(meta)
                params.save_path = str(root)
                params.flags &= ~(lt.torrent_flags.auto_managed | lt.torrent_flags.paused)
                jobs.append(session.add_torrent(params))
        sample(0)
    connected = 0
    for count in STAGES:
        while connected < count:
            end = min(count, connected + 32)
            print(end, file=peers.stdin, flush=True)
            for job in jobs[connected:end]:
                if engine == "ztorrent":
                    session.call("add_peer", id=job, addr="%s:%d" % endpoint)
                else:
                    job.connect_peer(endpoint)
            if peers.stdout.readline().strip() != "ready":
                raise RuntimeError("peer simulation failed")
            connected = end
        sample(count)
    if engine == "ztorrent":
        session.close()
    print(json.dumps(samples))


if __name__ == "__main__":
    if len(sys.argv) == 1:
        clients = ["ztorrent", "libtorrent"]
        results = {key: [] for key in clients}
        for _ in range(3):
            for key in clients:
                results[key].append(json.loads(subprocess.check_output([sys.executable, __file__, key])))
            clients.reverse()
        print(json.dumps(results, indent=2))
    elif sys.argv[1] == "simulate":
        simulate()
    else:
        with tempfile.TemporaryDirectory() as directory, subprocess.Popen(
            [sys.executable, __file__, "simulate"], text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE
        ) as process:
            measure(sys.argv[1], Path(directory), process)

"""Direct TCP receivers for wan.py. Each sample uses a fresh session."""
import base64
from contextlib import contextmanager
from http.client import HTTPConnection
import json
import socket
import subprocess
import time


def measure(status, timeout, size):
    start = time.monotonic()
    print("listening", flush=True)
    first = None
    marks = []
    peak = 0
    while time.monotonic() - start < timeout:
        ready, done, verified, received, peers = status()
        now = time.monotonic()
        peak = max(peak, peers)
        if size and len(marks) < 2 and received * 100 >= size * (10, 80)[len(marks)]:
            marks.append(dict(seconds=now - start, received=received, peers=peers))
        if ready and first is None:
            first = now
            initial = verified
        if done and first is not None:
            result = dict(first_ms=(first - start) * 1000, seconds=now - start,
                          first_verified_bytes=initial, remaining_seconds=now - first,
                          received_bytes=received, peak_peers=peak)
            if len(marks) == 2:
                a, b = marks
                elapsed = b["seconds"] - a["seconds"]
                if elapsed >= 0.1:
                    result.update(checkpoints=marks,
                                  middle_mbps=(b["received"] - a["received"]) * 8e-6 / elapsed)
            return result
        time.sleep(0.005)
    raise TimeoutError("peer did not complete the transfer")


def rasterbar(path, port, meta, ip, timeout, size):
    import libtorrent as lt

    session = lt.session(dict(
        listen_interfaces=f"{ip}:{port}", enable_dht=False, enable_lsd=False,
        enable_upnp=False, enable_natpmp=False, enable_incoming_utp=False,
        enable_outgoing_utp=False, listen_system_port_fallback=False,
        max_retry_port_bind=0,
    ))
    params = lt.load_torrent_buffer(meta)
    params.save_path = str(path.parent)
    params.flags &= ~(lt.torrent_flags.paused | lt.torrent_flags.auto_managed)
    params.flags |= lt.torrent_flags.sequential_download | lt.torrent_flags.disable_pex
    handle = session.add_torrent(params)
    deadline = time.monotonic() + 10
    while session.listen_port() != port or handle.status().state != lt.torrent_status.downloading:
        if time.monotonic() >= deadline:
            raise TimeoutError("libtorrent did not start listening")
        time.sleep(0.01)

    initial = None

    def status():
        nonlocal initial
        state = handle.status()
        if state.errc.value():
            raise RuntimeError(state.errc.message())
        if initial is None:
            # total_done also counts blocks of incomplete pieces.
            pieces = state.pieces
            if pieces and pieces[0]:
                initial = sum(params.ti.piece_size(i) for i, have in enumerate(pieces) if have)
        return (initial is not None, state.is_seeding, initial,
                state.total_payload_download, state.num_peers)

    result = measure(status, timeout, size)
    result["version"] = lt.__version__
    return result


class Transmission:
    def __init__(self, port):
        self.http = HTTPConnection("127.0.0.1", port, timeout=5)
        self.headers = {"Content-Type": "application/json"}

    def call(self, method, **args):
        token = "X-Transmission-Session-Id"
        body = json.dumps(dict(method=method, arguments=args))
        for _ in range(2):
            self.http.request("POST", "/transmission/rpc", body, self.headers)
            response = self.http.getresponse()
            data = response.read()
            if response.status == 409:
                self.headers[token] = response.getheader(token)
                continue
            if response.status != 200:
                raise RuntimeError(f"Transmission HTTP {response.status}")
            reply = json.loads(data)
            if reply["result"] != "success":
                raise RuntimeError(reply["result"])
            return reply["arguments"]
        raise RuntimeError("Transmission session token rejected")


@contextmanager
def transmission_daemon(path, port, ip):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        rpc_port = sock.getsockname()[1]
    config = path.parent / "config"
    config.mkdir()
    (config / "settings.json").write_text(json.dumps(dict(
        pex_enabled=False, sequential_download=True, preferred_transports=["tcp"], utp_enabled=False,
        rpc_bind_address="127.0.0.1", rpc_whitelist_enabled=True,
    )))
    cmd = ["transmission-daemon", "-f", "-g", str(config), "-w", str(path.parent),
           "-O", "-Y", "-M", "-i", ip, "-I", "::1", "-P", str(port),
           "-r", "127.0.0.1", "-p", str(rpc_port), "--log-level=error"]
    proc = subprocess.Popen(cmd, stdout=subprocess.DEVNULL)
    rpc = Transmission(rpc_port)
    try:
        deadline = time.monotonic() + 10
        while True:
            try:
                settings = rpc.call("session-get")
                break
            except ConnectionRefusedError:
                rpc.http.close()
                if proc.poll() is not None or time.monotonic() >= deadline:
                    raise
                time.sleep(0.05)
        yield rpc, settings
    finally:
        rpc.http.close()
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def transmission(path, port, meta, ip, timeout, size):
    with transmission_daemon(path, port, ip) as (rpc, settings):
        job = rpc.call("torrent-add", metainfo=base64.b64encode(meta).decode(),
                       paused=False)["torrent-added"]
        fields = ["status", "error", "errorString", "pieces", "leftUntilDone",
                  "peersConnected", "downloadedEver", "haveValid"]
        if not size:
            fields.append("peers")

        def state():
            row, = rpc.call("torrent-get", ids=[job["id"]], fields=fields)["torrents"]
            if row["error"]:
                raise RuntimeError(row["errorString"])
            return row

        while state()["status"] != 4:
            if time.monotonic() >= deadline:
                raise TimeoutError("Transmission did not start downloading")
            time.sleep(0.025)

        timings = {}
        start = time.monotonic()

        def status():
            row = state()
            if row["peersConnected"]:
                timings.setdefault("connected_ms", (time.monotonic() - start) * 1000)
            if row["downloadedEver"]:
                timings.setdefault("payload_ms", (time.monotonic() - start) * 1000)
            for peer in row.get("peers", []):
                if peer["clientIsInterested"]:
                    timings.setdefault("interested_ms", (time.monotonic() - start) * 1000)
                if not peer["clientIsChoked"]:
                    timings.setdefault("unchoked_ms", (time.monotonic() - start) * 1000)
            return (base64.b64decode(row["pieces"])[0] & 128,
                    row["leftUntilDone"] == 0, row["haveValid"],
                    row["downloadedEver"], row["peersConnected"])

        result = measure(status, timeout, size)
        result["version"] = settings["version"]
        result.update(timings)
        return result

"""One private tracker and one fresh outbound downloader per selection trial."""
import asyncio
import base64
from contextlib import contextmanager, suppress
import json
from pathlib import Path
import select
import socket
import struct
import subprocess
import time

from wan_receivers import measure, transmission_daemon

IP = "10.77.0.1"
PORT = 51420
CHECKPOINTS = (10, 50, 80, 90, 95, 99)


async def tracker(stack, addresses, meta):
    compact = bytearray()
    for addr in addresses:
        ip, port = addr.split(":")
        compact.extend(socket.inet_aton(ip) + struct.pack(">H", int(port)))
    body = b"d8:intervali600e5:peers%d:" % len(compact) + compact + b"e"

    async def announce(reader, writer):
        try:
            await reader.readuntil(b"\r\n\r\n")
            writer.write(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: %d\r\n\r\n" % len(body) + body)
            await writer.drain()
        except (ConnectionError, asyncio.IncompleteReadError):
            pass
        finally:
            writer.close()
            with suppress(ConnectionError):
                await writer.wait_closed()

    server = await stack.enter_async_context(await asyncio.start_server(announce, IP, 0))
    url = f"http://{IP}:{server.sockets[0].getsockname()[1]}/announce".encode()
    return b"d8:announce%d:" % len(url) + url + meta[1:]


@contextmanager
def node_receiver(folder, meta, **options):
    script = Path(__file__).with_name("rotation_node.mjs")
    with subprocess.Popen(["node", str(script)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True) as proc:
        def exchange(payload):
            print(json.dumps(payload), file=proc.stdin, flush=True)
            if not select.select([proc.stdout], [], [], 45)[0]:
                raise TimeoutError("Node receiver stopped responding")
            line = proc.stdout.readline()
            if not line:
                raise RuntimeError("Node receiver closed stdout")
            return line

        try:
            payload = dict(path=str(folder), meta=base64.b64encode(meta).decode(), **options)
            if "port" in options:
                if json.loads(exchange(payload)) != options["port"]:
                    raise ValueError("unexpected Node port")
            else:
                print(json.dumps(payload), file=proc.stdin, flush=True)
            yield exchange
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        if proc.returncode:
            raise RuntimeError(f"Node receiver exited with {proc.returncode}")


def node_download(path, port, meta, ip, timeout, size):
    with node_receiver(path.parent, meta, port=port, host=ip) as exchange:
        return measure(lambda: json.loads(exchange("status")), timeout, size)


@contextmanager
def receiver(client, path, meta, limit):
    if client == "node":
        with node_receiver(path.parent, meta, limit=limit) as exchange:
            history = []
            added = time.monotonic()

            def node():
                live, verified, finished, received, target, rate = json.loads(exchange("status"))
                if not history or target != history[-1][1]:
                    history.append([round(time.monotonic() - added, 2), target, live, rate])
                return live, verified, finished, received

            yield node, dict(limit=limit, peer_history=history)
    elif client == "native":
        from wan import LOCAL, Session
        opts = dict(LOCAL, listen=f"{IP}:{PORT}", trackers=True)
        with Session(path.parent, **opts, peer_limit=limit) as session:
            tid = session.call("add", meta)["id"]

            history = []
            added = time.monotonic()

            def native():
                row = session.call("status", id=tid)["stats"]
                target = row.get("peer_limit", limit or 48)
                if not history or target != history[-1][1]:
                    history.append([round(time.monotonic() - added, 2), target, row["num_peers"],
                                    row["download_bps"]])
                if row["error"]:
                    raise RuntimeError(row["error"])
                return row["num_peers"], row["progress_bytes"], row["finished"], row["received_bytes"]

            yield native, dict(limit=limit, peer_history=history)
    elif client == "rasterbar":
        import libtorrent as lt

        session = lt.session(dict(
            listen_interfaces=f"{IP}:{PORT}", enable_dht=False, enable_lsd=False,
            enable_upnp=False, enable_natpmp=False, enable_incoming_utp=False,
            enable_outgoing_utp=False, out_enc_policy=int(lt.enc_policy.disabled),
            connections_limit=200, stop_tracker_timeout=0,
        ))
        params = lt.load_torrent_buffer(meta)
        params.save_path = str(path.parent)
        params.flags &= ~(lt.torrent_flags.paused | lt.torrent_flags.auto_managed)
        params.flags |= lt.torrent_flags.disable_pex
        if limit:
            params.max_connections = limit
        handle = session.add_torrent(params)

        def rasterbar():
            row = handle.status()
            if row.errc.value():
                raise RuntimeError(row.errc.message())
            return row.num_peers, row.total_done, row.is_seeding, None

        try:
            yield rasterbar, dict(limit=handle.status().connections_limit, version=lt.__version__,
                                  global_limit=session.get_settings()["connections_limit"])
        finally:
            session.remove_torrent(handle)
    else:
        with transmission_daemon(path, PORT, IP) as (rpc, settings):
            rpc.call("session-set", encryption="tolerated", **{"peer-limit-global": 200})
            options = {"peer-limit": limit} if limit else {}
            job = rpc.call("torrent-add", metainfo=base64.b64encode(meta).decode(),
                           paused=False, **options)["torrent-added"]

            def state():
                row, = rpc.call("torrent-get", ids=[job["id"]], fields=[
                    "peersConnected", "haveValid", "leftUntilDone", "error", "errorString",
                    "peer-limit", "status"])["torrents"]
                if row["error"]:
                    raise RuntimeError(row["errorString"])
                return row

            def transmission():
                row = state()
                return row["peersConnected"], row["haveValid"], row["leftUntilDone"] == 0 and row["status"] >= 5, None

            yield transmission, dict(limit=state()["peer-limit"], version=settings["version"],
                                     global_limit=rpc.call("session-get")["peer-limit-global"])


def download(client, path, meta, limit, size, stress=None):
    checkpoints = {}
    peak = 0
    start = time.monotonic()
    with receiver(client, path, meta, limit) as (status, settings):
        if limit and settings["limit"] != limit:
            raise ValueError(settings)
        while True:
            live, progress, done, received = status()
            peak = max(live, peak)
            elapsed = time.monotonic() - start
            if stress:
                stress.observe(start, elapsed, live, received, progress, done)
            while len(checkpoints) < len(CHECKPOINTS):
                percent = CHECKPOINTS[len(checkpoints)]
                if progress * 100 < size * percent and not done:
                    break
                checkpoints[percent] = dict(seconds=elapsed, progress=progress, received=received)
            if done:
                return dict(start=start, peak_peers=peak, seconds=elapsed, checkpoints=checkpoints,
                            received=received, **settings)
            if elapsed > 150 or (peak == 0 and elapsed > 25):
                raise TimeoutError((client, live, progress, settings))
            time.sleep(0.01 if client in ("native", "node") else 0.05)

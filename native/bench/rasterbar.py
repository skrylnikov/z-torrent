"""Rasterbar benchmark host using the project's libtorrent Python environment."""

import os
import sys
import time
from pathlib import Path

import libtorrent as lt


def main():
    _, source, folder, port = sys.argv
    seed = int(port) == 0
    settings = {
        "listen_interfaces": "127.0.0.1:0",
        "enable_dht": False,
        "enable_lsd": False,
        "enable_upnp": False,
        "enable_natpmp": False,
        "enable_incoming_utp": False,
        "enable_outgoing_utp": False,
        "in_enc_policy": int(lt.enc_policy.disabled),
        "out_enc_policy": int(lt.enc_policy.disabled),
    }
    if not seed and "ZT_RASTERBAR_TICK_MS" in os.environ:
        settings["tick_interval"] = int(os.environ["ZT_RASTERBAR_TICK_MS"])
    if seed and "ZT_RASTERBAR_LOW_BYTES" in os.environ:
        settings["send_buffer_low_watermark"] = int(
            os.environ["ZT_RASTERBAR_LOW_BYTES"]
        )
    session = lt.session(settings)
    params = lt.load_torrent_buffer(Path(source).read_bytes())
    params.save_path = folder
    params.flags &= ~(lt.torrent_flags.paused | lt.torrent_flags.auto_managed)
    check_start, check_cpu = time.monotonic(), time.process_time()
    handle = session.add_torrent(params)

    def wait_for(ready):
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            status = handle.status()
            if status.errc.value():
                raise RuntimeError(status.errc.message())
            if ready(status):
                return
            time.sleep(0.001)
        raise TimeoutError("Rasterbar did not reach expected state")

    if seed:
        wait_for(lambda s: s.is_seeding and session.listen_port() > 0)
        cpu = time.process_time()
        print(
            session.listen_port(),
            time.monotonic() - check_start,
            cpu - check_cpu,
            flush=True,
        )
        sys.stdin.read()
        print(time.process_time() - cpu, flush=True)
    else:
        wait_for(lambda s: s.state == lt.torrent_status.downloading)
        connected = payload = None

        def complete(status):
            nonlocal connected, payload
            if connected is None and status.num_peers:
                connected = time.monotonic() - start
            if payload is None and status.total_payload_download:
                payload = time.monotonic() - start
            return status.is_seeding

        cpu, start = time.process_time(), time.monotonic()
        handle.connect_peer(("127.0.0.1", int(port)))
        wait_for(complete)
        print(
            time.monotonic() - start,
            time.process_time() - cpu,
            connected or 0,
            payload or 0,
            flush=True,
        )


main()

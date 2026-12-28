"""Exercise the managed Rust ABI against Chromium and an optional Node TCP seeder."""
import os
from pathlib import Path
import sys
import time
from tempfile import mkdtemp

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
from session import Session


def run(root, mode, magnet, port):
    source = (root / "payload").read_bytes()
    target = Path(mkdtemp(dir=root, prefix=mode))
    port_ice = os.getenv("ZT_TEST_TURN_PORT")
    ice = [f"stun:127.0.0.1:{port_ice}", f"turn:test:local@127.0.0.1:{port_ice}"] if port_ice else []
    host = os.getenv("ZT_RTC_HOST")
    settings = dict(rtc_host=host) if host else {}
    fallback = mode == "download" and bool(magnet)
    with Session(target, **settings, engine="native", listen="127.0.0.1:0", ipv4_only=True, dht=False,
                 tcp=bool(port) or fallback, utp=fallback, webrtc=True, ice_servers=ice) as client:
        assert client.call("info")["webrtc"]
        if host:
            assert client.call("info")["webrtc_backend"] == "rtc"
        meta = (root / "meta.torrent").read_bytes()
        if mode == "seed":
            (target / "file.bin").write_bytes(source)
            seed = client.call("add", meta, overwrite=True)
            end = time.monotonic() + 21
            while time.monotonic() < end:
                stats = client.call("status", id=seed["id"])["stats"]
                # Chromium closes the peer after verifying the complete payload.
                if stats["uploaded_bytes"] >= len(source) and not client.call("peers", id=seed["id"])["peers"]:
                    return
                time.sleep(0.05)
            raise AssertionError(stats)
        if int(os.getenv("ZT_RTC_MIB") or 0) > 0 and not port:
            tid = client.call("add", meta)["id"]
            start = None
            deadline = time.monotonic() + 21
            while time.monotonic() < deadline:
                stats = client.call("status", id=tid)["stats"]
                if start is None and stats["received_bytes"]:
                    start = time.monotonic()
                    initial = stats["received_bytes"]
                if stats["finished"]:
                    elapsed = time.monotonic() - start
                    assert (target / "file.bin").read_bytes() == source
                    print("verified MiB/s", round((len(source) - initial) / elapsed / 2**20, 2))
                    return
                time.sleep(0.005)
            raise TimeoutError(stats)
        if port:
            client.call("limits", download_bps=262144)
            job = client.call("add", meta, peers=[f"127.0.0.1:{port}"])
            end = time.monotonic() + 9
            while time.monotonic() < end:
                peers = client.call("peers", id=job["id"])["peers"]
                fetched = {p["conn_kind"]: p["counters"]["fetched_bytes"] for p in peers.values()}
                if min(fetched.get("tcp", 0), fetched.get("webrtc", 0)) >= 32768:
                    assert any(k.startswith("webrtc:") for k in peers)
                    print("Simultaneous download", fetched)
                    break
                time.sleep(0.05)
            else:
                raise AssertionError((peers, client.call("status", id=job["id"])))
            client.call("limits")
        else:
            # The IP peer and HTTP tracker cannot serve metadata. Only WebRTC can finish.
            magnet += "&tr=http%3A%2F%2F127.0.0.1%3A1%2Fannounce"
            start = time.monotonic()
            job = client.call("add", magnet=magnet, peers=["127.0.0.1:1"], timeout_ms=10000)
            assert time.monotonic() - start >= 0.75
            assert job["hash"] == client.call("inspect", meta)["hash"]
        tid = job["id"]
        assert client.call("read", id=tid, file=0, offset=32766, length=100, timeout_ms=8000) == source[32766:32866]
        assert client.call("wait", id=tid, timeout_ms=8000)["stats"]["finished"]
        assert (target / "file.bin").read_bytes() == source


run(Path(sys.argv[1]), sys.argv[2], sys.argv[3], int(sys.argv[4]))

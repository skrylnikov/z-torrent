"""Loopback, file-backed Rust sessions. Discovery is outside this benchmark."""
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "bindings/python"))
from session import Session


def main():
    _, source, folder, port, *limit = sys.argv
    meta = Path(source).read_bytes()
    seed = int(port) == 0
    engine = "native" if os.environ["ZT_ENGINE"] == "rust-native" else "rqbit"
    with Session(folder, engine=engine, listen="127.0.0.1:0", ipv4_only=True,
                 dht=False, trackers=False) as client:
        assert client.call("info")["engine"] == engine
        if limit:
            direction = "upload_bps" if seed else "download_bps"
            client.call("limits", **{direction: int(limit[0])})
        options = {"overwrite": True} if seed else {"peers": [f"127.0.0.1:{port}"]}
        start, cpu = time.monotonic(), time.process_time()
        torrent = client.call("add", meta, **options)
        client.call("wait", id=torrent["id"], timeout_ms=int(os.getenv("ZT_BENCH_WAIT_MS", "300000")))
        elapsed, used = time.monotonic() - start, time.process_time() - cpu
        if seed:
            listen = client.call("info")["listen"].rsplit(":", 1)[1]
            cpu = time.process_time()
            print(listen, elapsed, used, flush=True)
            for command in sys.stdin:
                if command.strip() == "uploaded":
                    stats = client.call("status", id=torrent["id"])["stats"]
                    print(stats["uploaded_bytes"], flush=True)
            print(time.process_time() - cpu, flush=True)
        else:
            print(elapsed, used, flush=True)


if __name__ == "__main__":
    main()

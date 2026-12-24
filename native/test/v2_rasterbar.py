"""Small loopback compatibility check using the optional workspace libtorrent peer."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from v2 import LOCAL, Session

ROOT = Path(__file__).resolve().parents[2]
PYTHON = os.environ.get("INTEROP_PYTHON", ROOT / "node_modules/.interop-venv/bin/python")
HELPER = ROOT / "packages/node/test/interop/reference.py"


def transfer(root, version, encrypted=False):
    flags = ["encrypted"] if encrypted else []
    mode = "required" if encrypted else "off"
    src = root / "src"
    (src / "bundle").mkdir(parents=True)
    for name, length in [("a.bin", 17001), ("b.bin", 98311)]:
        (src / "bundle" / name).write_bytes(os.urandom(length))
    with subprocess.Popen([PYTHON, HELPER, "seed", src, version, "multi", *flags],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as peer:
        try:
            addr = json.loads(peer.stdout.readline())
            magnet = "magnet:?xt=urn:btmh:1220" + addr["v2"]
            if version == "hybrid":
                magnet += "&xt=urn:btih:" + addr["hash"]
            with Session(root / "rust", **LOCAL, tcp_encryption=mode) as client:
                job = client.call("add", magnet=magnet, peers=[f"127.0.0.1:{addr['port']}"], timeout_ms=7000)
                client.call("wait", id=job["id"], timeout_ms=8000)
                assert job["version"] == version
        finally:
            peer.stdin.close()
    print(version, "MSE", mode, "Rasterbar to Rust passed", flush=True)
    with Session(root / "rust", **LOCAL, tcp_encryption=mode) as client:
        job = client.call("seed", path="bundle", version=version, piece_length=32768)
        port = client.call("info")["listen"].split(":")[-1]
        dest = root / "dest"
        dest.mkdir()
        subprocess.run([PYTHON, HELPER, "download", dest, job["magnet"], port, *flags], check=True, timeout=25000)
    for file in (src / "bundle").iterdir():
        assert file.read_bytes() == (dest / "bundle" / file.name).read_bytes()
    print(version, "MSE", mode, "Rust to Rasterbar passed", flush=True)


if __name__ == "__main__":
    for encrypted in (False, True):
        for kind in ("v2", "hybrid"):
            with TemporaryDirectory() as temp:
                transfer(Path(temp), kind, encrypted)

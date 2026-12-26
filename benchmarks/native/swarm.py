"""Profile one native receiver against persistent loopback seeds."""
import argparse
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack
from pathlib import Path

from run import ROOT, fixture, line, peer

os.environ["ZT_RUST_NATIVE_ONLY"] = "1"
sys.path.insert(0, str(ROOT / "bindings/python"))
from session import Session


def download(root, addresses, digest, size):
    meta = (root / "meta.torrent").read_bytes()
    with tempfile.TemporaryDirectory(dir=root) as target:
        with Session(target, engine="native", listen="127.0.0.1:0", ipv4_only=True,
                     dht=False, trackers=False, ut_pex=False) as client:
            start, cpu = time.monotonic(), time.process_time()
            tid = client.call("add", meta, peers=addresses)["id"]
            stats = client.call("wait", id=tid, timeout_ms=120000)["stats"]
            elapsed, used = time.monotonic() - start, time.process_time() - cpu
            memory = client.call("info")["memory"]
        with open(Path(target) / "bench", "rb") as file:
            if hashlib.file_digest(file, "sha256").digest() != digest:
                raise RuntimeError("Downloaded bytes differ")
    return dict(seeds=len(addresses), connected_at_finish=stats["num_peers"],
                mib_s=size / 2**20 / elapsed, receiver_ms_mib=used * 1000 * 2**20 / size,
                extra_bytes=stats["received_bytes"] - size,
                peak_active_bytes=memory["peak_active_bytes"], waits=memory["waits"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seeds", type=int, nargs="+", default=[1, 4, 16])
    parser.add_argument("--mib", type=int, default=512)
    parser.add_argument("--piece-kib", type=int, default=256)
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--shared-source", action="store_true",
                        help="Let every seed read the same verified file")
    args = parser.parse_args()
    if not (1 <= min(args.seeds) <= max(args.seeds) <= 64 and args.runs > 0
            and 1 <= args.mib <= 4096 and 16 <= args.piece_kib <= 16384
            and args.piece_kib.bit_count() == 1):
        parser.error("Use 1–64 seeds, positive runs, 1–4096 MiB and power-of-two 16–16384 KiB pieces")
    size = args.mib * 2**20 + 17
    rows = []
    counts = list(dict.fromkeys(args.seeds))
    with tempfile.TemporaryDirectory(prefix="zt-swarm-") as tmp, ExitStack() as stack:
        root = Path(tmp)
        digest = fixture(root, size, args.piece_kib * 1024)
        sources, addresses = [], []
        for i in range(max(counts)):
            folder = root / "seed"
            if not args.shared_source:
                folder = root / str(i)
                folder.mkdir()
                if sys.platform == "darwin":
                    subprocess.run(["cp", "-c", root / "seed/bench", folder], check=True)
                else:
                    shutil.copyfile(root / "seed/bench", folder / "bench")
            sources.append(stack.enter_context(peer("rust-native", root, folder, 0)))
        for source in sources:
            addresses.append("127.0.0.1:" + line(source, 120).split()[0])
        print(f"Receiver PID {os.getpid()}", flush=True)
        uploaded = [0] * len(sources)
        for i in range(args.runs + 1):
            shift = i % len(counts)
            for n in counts[shift:] + counts[:shift]:
                row = download(root, addresses[:n], digest, size)
                # Finished outgoing connections can disappear before wait returns.
                contributors = 0
                for index, source in enumerate(sources[:n]):
                    source.stdin.write(b"uploaded\n")
                    source.stdin.flush()
                    total = int(line(source))
                    contributors += total > uploaded[index]
                    uploaded[index] = total
                row["contributors"] = contributors
                print(i or "warmup", n, round(row["mib_s"]), contributors, flush=True)
                if i:
                    rows.append(row)
        for source in sources:
            source.stdin.close()
    if args.json:
        args.json.write_text(json.dumps(dict(bytes=size, piece_kib=args.piece_kib, samples=rows),
                                        indent=2) + "\n")
    for n in counts:
        group = [r for r in rows if r["seeds"] == n]
        print(n, {k: round(statistics.median(r[k] for r in group), 3) for k in group[0]})


if __name__ == "__main__":
    main()

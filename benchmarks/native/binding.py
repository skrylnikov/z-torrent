"""Measure both ends against a fixed Rust peer over loopback TCP."""

import argparse
import hashlib
import json
import platform
import subprocess
import sys
import tempfile
from pathlib import Path
from statistics import median

import run

ENGINES = ["direct", "addon", "rust", "rust-full", "js"]
PAIRS = [("direct", e) for e in ENGINES] + [(e, "direct") for e in ENGINES[1:]]
PAIRS.append(("direct", "rust-probe"))


def trial(root, digest, seed, receiver):
    with tempfile.TemporaryDirectory(dir=root) as folder:
        with run.peer(seed, root, root / "seed", 0) as source:
            port = int(run.line(source))
            if not 0 < port <= 65535:
                raise ValueError(port)
            with run.peer(receiver, root, folder, port) as target:
                if run.line(target) != "ready":
                    raise RuntimeError("Receiver failed to initialize")
                source.stdin.write(b"go\n")
                source.stdin.flush()
                if run.line(source) != "ok":
                    raise RuntimeError("Seed failed to start")
                target.stdin.write(b"go\n")
                target.stdin.close()
                down = json.loads(run.line(target))
                source.stdin.close()
                up = json.loads(run.line(source))
        with (Path(folder) / "bench").open("rb") as file:
            if hashlib.file_digest(file, "sha256").digest() != digest:
                raise ValueError(f"Corrupt transfer {seed} -> {receiver}")
    return dict(seed=seed, receiver=receiver, up=up, down=down)


def report(rows, size):
    mib = size / 2**20
    print("direction engine   ms   MiB/s   CPU-ms/MiB   peak-MiB")
    for direction, role in [("down", "receiver"), ("up", "seed")]:
        for engine in ENGINES:
            samples = [r for r in rows if r[role] == engine and
                       (engine != "direct" or r["seed"] == r["receiver"])]
            ms = median(r["down"]["ms"] for r in samples)
            cpu = median(r[direction]["cpuMs"] for r in samples)
            rss = median(r[direction]["rssMiB"] for r in samples)
            print(f"{direction:9} {engine:6} {ms:5.1f} {1000*mib/ms:7.1f} "
                  f"{cpu/mib:12.2f} {rss:10.1f}")

    probes = [r["down"] for r in rows if r["receiver"] == "rust-probe"]
    wait = median(r["waitMs"] for r in probes)
    lag = median(r["ms"] - r["waitMs"] for r in probes)
    print(f"Rust client probe: wait {wait:.1f} ms, additional time to done {lag:.1f} ms")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--mib", type=int, nargs="+", default=[8, 64])
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    if args.runs < 1 or not all(1 <= m <= run.MAX_MIB for m in args.mib):
        parser.error("Expected positive runs and file sizes in 1..4096 MiB")
    rows = []
    with tempfile.TemporaryDirectory() as work:
        exe = Path(work) / "direct"
        ext = "dylib" if sys.platform == "darwin" else "so"
        lib = run.ROOT / f"native/dist/libztorrent_rust_native.{ext}"
        subprocess.run(["cc", "-O2", "-Wall", "-Wextra", "-Werror", "-I",
                        run.ROOT / "crates/engine", run.ROOT / "benchmarks/native/binding.c",
                        "-ldl", "-o", exe], check=True)
        run.COMMANDS["direct"] = [exe, lib]
        for engine in [*ENGINES[1:], "rust-probe"]:
            run.COMMANDS[engine] = ["node", run.ROOT / "benchmarks/native/binding.mjs"]
        for mib in args.mib:
            size = mib * 2**20 + 17
            with tempfile.TemporaryDirectory(dir=work) as folder:
                root = Path(folder)
                digest = run.fixture(root, size, 256 * 1024)
                samples = []
                for i in range(args.runs + 1):
                    print(mib, "MiB round", i, flush=True)
                    k = i % len(PAIRS)
                    for seed, receiver in PAIRS[k:] + PAIRS[:k]:
                        row = trial(root, digest, seed, receiver)
                        if i:
                            samples.append(dict(size=size, round=i, **row))
                report(samples, size)
                rows.extend(samples)
    if args.json:
        node = subprocess.check_output(["node", "-v"], text=True).strip()
        args.json.write_text(json.dumps(dict(system=platform.platform(), node=node,
                                              rows=rows), indent=2) + "\n")


if __name__ == "__main__":
    main()

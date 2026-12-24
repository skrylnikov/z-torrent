"""Separate seed preparation and receiver startup from the one-peer benchmark."""

import argparse
import json
import os
import tempfile
from pathlib import Path
from statistics import median

from run import DEFAULT_ENGINES, MAX_MIB, fixture, run

# (seed, receiver, receiver tick ms, seed low watermark KiB)
BASE = [
    ("rasterbar", "rasterbar", None, None),
    ("rasterbar", "rasterbar", 100, None),
]
TUNED = ("rasterbar", "rasterbar", 100, 256)
CASES = BASE + [
    ("rust", "rust", None, None),
    ("rakshasa", "rakshasa", None, None),
    ("rust", "rakshasa", None, None),
    ("rakshasa", "rust", None, None),
]
RASTERBAR = BASE + [
    ("rasterbar", "rasterbar", None, 256),
    TUNED,
]
COMPARE = [
    BASE[0],
    TUNED,
    ("rust", "rust", None, None),
    ("rakshasa", "rakshasa", None, None),
]
CLIENTS = [(engine, engine, None, None) for engine in DEFAULT_ENGINES] + [
    TUNED,
    ("rust-prepared", "rust", None, None),
]
STORAGE = [
    ("rust", "rust", None, None),
    ("rust-prepared", "rust", None, None),
    ("rust-ram", "rust", None, None),
    ("rust", "rust-ram", None, None),
]


def report(size, samples):
    mib = size / 2**20
    print(
        "seed->receiver                 setup   scan   peer   data   time   MiB/s  +setup   CPU +setup"
    )
    fields = ("seed_setup", "seed_scan", "connected", "first_payload", "elapsed")
    for label, rows in samples.items():
        timings = " ".join(
            f"{1000 * median(r[key] for r in rows):6.1f}"
            if key in rows[0]
            else "     -"
            for key in fields
        )
        speed = median(mib / r["elapsed"] for r in rows)
        full = median(mib / (r["elapsed"] + r.get("seed_setup", 0)) for r in rows)
        cpu = median(
            1000
            * (r["upload_cpu"] + r["download_cpu"] + r.get("seed_setup_cpu", 0))
            / mib
            for r in rows
        )
        print(f"{label:30} {timings} {speed:7.1f} {full:7.1f} {cpu:9.3f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mib", type=int, default=256)
    parser.add_argument(
        "--piece-kib", type=int, choices=(16, 32, 64, 128, 256, 512, 1024), default=32
    )
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--json", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--clients", action="store_true", help="All six clients, tuned Rasterbar and prepared Rust"
    )
    mode.add_argument(
        "--storage", action="store_true", help="Move one Rust endpoint at a time into RAM"
    )
    mode.add_argument(
        "--rasterbar", action="store_true", help="Run the 2x2 Rasterbar experiment"
    )
    mode.add_argument(
        "--compare",
        action="store_true",
        help="Compare tuned and default Rasterbar with Rust and Rakshasa",
    )
    cfg = parser.parse_args()
    if not 1 <= cfg.mib <= MAX_MIB or cfg.runs < 1:
        parser.error(f"Use 1..{MAX_MIB} MiB and at least one run")
    size, piece = cfg.mib * 2**20 + 17, cfg.piece_kib * 1024
    samples = {}
    cases = CASES
    if cfg.clients:
        cases = CLIENTS
    elif cfg.rasterbar:
        cases = RASTERBAR
    elif cfg.compare:
        cases = COMPARE
    elif cfg.storage:
        cases = STORAGE
    os.environ["ZT_BENCH_SCAN"] = "1"
    with tempfile.TemporaryDirectory(prefix="zt-diag-") as tmp:
        root = Path(tmp)
        digest = fixture(root, size, piece)
        for i in range(cfg.runs + 1):
            shift = i % len(cases)
            for seed, receiver, tick, low in cases[shift:] + cases[:shift]:
                label = f"{seed}->{receiver}"
                if tick is None:
                    os.environ.pop("ZT_RASTERBAR_TICK_MS", None)
                else:
                    label += f"/{tick}"
                    os.environ["ZT_RASTERBAR_TICK_MS"] = str(tick)
                if low is None:
                    os.environ.pop("ZT_RASTERBAR_LOW_BYTES", None)
                else:
                    label += f"+{low}K"
                    os.environ["ZT_RASTERBAR_LOW_BYTES"] = str(low * 1024)
                rows = samples.setdefault(label, [])
                result = run(seed, receiver, root, digest)
                summary = f"{i or 'warmup'} {label}: {result['elapsed'] * 1000:.1f} ms"
                if "seed_scan" in result:
                    summary += f" (seed scan {result['seed_scan'] * 1000:.1f} ms)"
                print(summary, flush=True)
                if i:
                    rows.append(result)
    report(size, samples)
    if cfg.json:
        cfg.json.write_text(
            json.dumps({"bytes": size, "piece": piece, "samples": samples}, indent=2)
            + "\n"
        )


if __name__ == "__main__":
    main()

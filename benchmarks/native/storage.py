"""Compare verified writes in isolated native Rust receivers on private test files."""
import argparse
import ctypes
import json
import os
import resource
import sys
import tempfile
import time
from pathlib import Path
from statistics import median

import run

DEFAULT_MODES = ("pwrite", "reserved", "mapped", "window")
SERIAL_MODES = ("locked", "writer")
BATCH_MODES = ("prehash", "adaptive", "grouped", "pwritev", *SERIAL_MODES)


def endpoint():
    os.environ["ZT_RUST_STORAGE_BENCH"] = "1"
    from managed import Session, main as managed
    from session import lib

    _, source, folder, port, *limit = sys.argv
    if port == "0":
        os.environ.pop("ZT_BENCH_STORAGE", None)
        managed()
        return
    root = Path(source).parent
    meta = Path(source).read_bytes()
    with Session(folder, engine="native", listen="127.0.0.1:0", ipv4_only=True,
                 dht=False, trackers=False) as client:
        if limit:
            client.call("limits", download_bps=int(limit[0]))
        before = resource.getrusage(resource.RUSAGE_SELF)
        start, cpu = time.monotonic(), time.process_time()
        torrent = client.call("add", meta, peers=[f"127.0.0.1:{port}"])
        client.call("wait", id=torrent["id"], timeout_ms=int(os.getenv("ZT_BENCH_WAIT_MS", "300000")))
        elapsed, used = time.monotonic() - start, time.process_time() - cpu
        end = resource.getrusage(resource.RUSAGE_SELF)
        print(elapsed, used, flush=True)
    with (Path(folder) / "bench").open("r+b") as output:
        os.fsync(output.fileno())
    metrics = {
        "elapsed_with_sync": time.monotonic() - start,
        "cpu_with_sync": time.process_time() - cpu,
        "system_cpu": end.ru_stime - before.ru_stime,
        "minor_faults": end.ru_minflt - before.ru_minflt,
        "major_faults": end.ru_majflt - before.ru_majflt,
        "peak_rss_bytes": end.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
    }
    if os.environ["ZT_BENCH_STORAGE"] in ("pwrite", *BATCH_MODES):
        lib.zt_bench_writes.restype = ctypes.c_size_t
        metrics["writes"] = lib.zt_bench_writes()
        keys = ["publishes", "write_ns", "notify_ns"]
        if os.environ["ZT_BENCH_STORAGE"] in ("prehash", "adaptive"):
            keys.extend(("prehashed", "trial_jobs"))
        if os.environ["ZT_BENCH_STORAGE"] in SERIAL_MODES:
            keys.extend(("jobs", "wait_ns"))
        for key in keys:
            counter = getattr(lib, "zt_bench_" + key)
            counter.restype = ctypes.c_uint64
            metrics[key] = counter()
    (root / "receiver.json").write_text(json.dumps(metrics))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mib", type=int, default=512)
    parser.add_argument("--download-mbps", type=int, default=1000, help="0 for unlimited")
    parser.add_argument("--runs", type=int, default=4)
    parser.add_argument("--modes", nargs="+", choices=DEFAULT_MODES + BATCH_MODES,
                        default=DEFAULT_MODES, help="Defaults to pwrite, reserved, mapped and window")
    parser.add_argument("--json", type=Path)
    cfg = parser.parse_args()
    if not 1 <= cfg.mib <= run.MAX_MIB or cfg.runs < 1:
        parser.error("Use 1..4096 MiB and at least one measured round")
    if not 0 <= cfg.download_mbps <= run.MAX_MBPS:
        parser.error("Invalid rate")
    modes = list(dict.fromkeys(cfg.modes))
    if cfg.mib < 8 and any(mode in SERIAL_MODES for mode in modes):
        parser.error("Use at least 8 MiB to activate queued verification for locked and writer")
    size, piece = cfg.mib * 2**20 + 17, 256 * 1024
    samples = {mode: [] for mode in modes}
    run.COMMANDS["rust-native"] = [sys.executable, Path(__file__), "--endpoint"]
    with tempfile.TemporaryDirectory(prefix="zt-storage-") as tmp:
        root = Path(tmp)
        digest = run.fixture(root, size, piece)
        for i in range(cfg.runs + 1):
            shift = i % len(modes)
            for mode in modes[shift:] + modes[:shift]:
                os.environ["ZT_BENCH_STORAGE"] = mode
                r = run.run("rust-native", "rust-native", root, digest,
                            download_mbps=cfg.download_mbps)
                stats = root / "receiver.json"
                r.update(json.loads(stats.read_text()))
                stats.unlink()
                if mode in SERIAL_MODES and not r["jobs"]:
                    raise RuntimeError(f"{mode}: no batches reached the serial writer")
                print(f"{i or 'warmup'} {mode}: {size * 8e-6 / r['elapsed']:.1f} Mbit/s, "
                      f"{100 * r['download_cpu'] / r['elapsed']:.1f}% CPU, "
                      f"{r['peak_rss_bytes'] / 2**20:.1f} MiB RSS", flush=True)
                if i:
                    samples[mode].append(r)
    print("mode        Mbit/s   CPU%   ms/MiB   sys ms/MiB   ms/MiB incl sync   s incl sync   peak RSS MiB    writes")
    for mode, rows in samples.items():
        speed = median(size * 8e-6 / r["elapsed"] for r in rows)
        pct = median(100 * r["download_cpu"] / r["elapsed"] for r in rows)
        cpu = median(r["download_cpu"] for r in rows) * 1000 * 2**20 / size
        system = median(r["system_cpu"] for r in rows) * 1000 * 2**20 / size
        synced = median(r["cpu_with_sync"] for r in rows) * 1000 * 2**20 / size
        elapsed = median(r["elapsed_with_sync"] for r in rows)
        rss = median(r["peak_rss_bytes"] for r in rows) / 2**20
        writes = median(r["writes"] for r in rows) if "writes" in rows[0] else "-"
        print(f"{mode:10} {speed:7.1f} {pct:6.1f} {cpu:8.3f} {system:12.3f} "
              f"{synced:18.3f} {elapsed:13.3f} {rss:14.1f} {writes:>9}")
    if any(mode in BATCH_MODES for mode in modes):
        print("mode         publishes   summed write ms   summed progress/notify ms      jobs   summed wait ms")
        for mode, rows in samples.items():
            if "publishes" in rows[0]:
                publishes = median(r["publishes"] for r in rows)
                write = median(r["write_ns"] for r in rows) / 1e6
                notify = median(r["notify_ns"] for r in rows) / 1e6
                extra = ""
                if mode in SERIAL_MODES:
                    jobs = median(r["jobs"] for r in rows)
                    wait = median(r["wait_ns"] for r in rows) / 1e6
                    extra = f" {jobs:9} {wait:16.2f}"
                print(f"{mode:10} {publishes:11} {write:17.2f} {notify:27.2f}{extra}")
    for mode in ("prehash", "adaptive"):
        if mode in samples:
            rows = samples[mode]
            share = 100 * median(r["prehashed"] for r in rows) / size
            trial = median(r["trial_jobs"] for r in rows)
            print(f"{mode}: {share:.1f}% prehashed, {trial:g} MiB in trials")
    if cfg.json:
        report = {"bytes": size, "piece": piece, "download_mbps": cfg.download_mbps,
                  "samples": samples}
        cfg.json.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--endpoint"]:
        sys.argv.pop(1)
        endpoint()
    else:
        main()

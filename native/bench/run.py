"""Compare local transfers and their memory, hashing and TCP baselines."""

import argparse
import hashlib
import json
import os
import select
import socket
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAX_MIB = 4096
BYTES_PER_MBIT = 1_000_000 // 8
MAX_MBPS = (2**32 - 1) // BYTES_PER_MBIT
RASTERBAR = os.getenv(
    "INTEROP_PYTHON", ROOT.parent / "node_modules/.interop-venv/bin/python"
)
COMMANDS = {
    "node": ["node", ROOT / "bench/node.mjs"],
    "webtorrent": ["node", ROOT / "bench/node.mjs"],
    "blood": [sys.executable, ROOT / "bench/native.py"],
    "rust": [sys.executable, ROOT / "bench/native.py"],
    "rasterbar": [RASTERBAR, ROOT / "bench/rasterbar.py"],
    "rakshasa": [ROOT / "dist/rakshasa"],
}
DEFAULT_ENGINES = list(COMMANDS)
COMMANDS["rasterbar-tuned"] = COMMANDS["rasterbar"]
COMMANDS["rust-session"] = [sys.executable, ROOT / "bench/managed.py"]
COMMANDS["rust-native"] = COMMANDS["rust-session"]
COMMANDS["node-stream"] = COMMANDS["node"]
COMMANDS["node-fragmented"] = COMMANDS["node"]
COMMANDS["node-ram"] = COMMANDS["node"]
COMMANDS["rust-ram"] = COMMANDS["rust"]
COMMANDS["rust-prepared"] = COMMANDS["rust"]
COMMANDS["blood-ram"] = COMMANDS["blood"]
LOCAL = ("copy", "sha1")
BASELINES = (*LOCAL, "tcp", "tcp-sha1")
for mode in BASELINES:
    COMMANDS[mode] = ["node", ROOT / "bench/baselines.mjs"]


def fixture(root, size, piece):
    (root / "seed").mkdir()
    digest = hashlib.sha256()
    hashes = bytearray()
    with (root / "seed/bench").open("xb", buffering=2**20) as file:
        for offset in range(0, size, piece):
            data = os.urandom(min(piece, size - offset))
            file.write(data)
            digest.update(data)
            hashes.extend(hashlib.sha1(data).digest())
    meta = (
        b"d4:infod6:lengthi%de4:name5:bench12:piece lengthi%de6:pieces%d:"
        % (size, piece, len(hashes))
        + hashes
        + b"ee"
    )
    (root / "meta.torrent").write_bytes(meta)
    return digest.digest()


def line(proc, timeout=45):
    if not select.select([proc.stdout], [], [], timeout)[0]:
        raise TimeoutError(f"Peer did not respond: {proc.args}")
    result = proc.stdout.readline()
    if not result:
        raise RuntimeError(f"Peer stopped unexpectedly: {proc.args}")
    return result.decode().strip()


@contextmanager
def peer(engine, root, directory, port, limit_bps=None, timeout=None):
    args = [*COMMANDS[engine], root / "meta.torrent", directory, str(port)]
    if limit_bps:
        args.append(str(limit_bps))
    overrides = {}
    if timeout and timeout > 300 and engine in ("rust-native", "rust-session"):
        overrides["ZT_BENCH_WAIT_MS"] = str(int(timeout * 1000))
    if engine == "rasterbar-tuned":
        overrides = {"ZT_RASTERBAR_TICK_MS": "100", "ZT_RASTERBAR_LOW_BYTES": "262144"}
    proc = subprocess.Popen(
        args,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        env=dict(
            os.environ,
            ZT_ENGINE=engine.removesuffix("-ram").removesuffix("-prepared"),
            ZT_BENCH_PREPARED="1" if engine == "rust-prepared" and port == 0 else "0",
            ZT_BENCH_RAM="1" if engine.endswith("-ram") else "0",
            **overrides,
        ),
    )
    try:
        yield proc
        if proc.wait(timeout=10):
            raise subprocess.CalledProcessError(proc.returncode, args)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        proc.stdout.close()
        proc.stdin.close()


def forward(source, destination, rate=None):
    # One millisecond of wire data per write at most. Keep absolute deadlines
    # across timer overshoots, but don't accumulate credit during long stalls.
    deadline = time.monotonic()
    try:
        while chunk := source.recv(rate // 1000 if rate else 65536):
            if rate:
                now = time.monotonic()
                deadline = max(deadline, now - 0.005) + len(chunk) / rate
                if deadline > now:
                    time.sleep(deadline - now)
            destination.sendall(chunk)
        destination.shutdown(socket.SHUT_WR)
    except ConnectionError:
        # A peer may close immediately after verifying the last piece.
        pass


@contextmanager
def receiver_peer(client, root, target, port, timeout, link_bps, download_bps):
    if not link_bps:
        with peer(client, root, target, port, download_bps, timeout) as receiver:
            yield receiver
        return
    with socket.create_server(("127.0.0.1", 0)) as listener:
        listener.settimeout(10)
        with peer(client, root, target, listener.getsockname()[1], timeout=timeout) as receiver:
            downstream, _ = listener.accept()
            with downstream, socket.create_connection(("127.0.0.1", port)) as upstream:
                for sock in (upstream, downstream):
                    sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                threads = [
                    threading.Thread(target=forward, args=(downstream, upstream)),
                    threading.Thread(target=forward, args=(upstream, downstream, link_bps)),
                ]
                for thread in threads:
                    thread.start()
                try:
                    yield receiver
                finally:
                    for sock in (downstream, upstream):
                        try:
                            sock.shutdown(socket.SHUT_RDWR)
                        except OSError:
                            pass
                    for thread in threads:
                        thread.join()


def run(seed, client, root, digest, mbps=None, download_mbps=None, upload_mbps=None):
    if seed in LOCAL:
        elapsed, cpu = subprocess.check_output(
            [*COMMANDS[seed], root / "meta.torrent", root / "seed", "0"],
            env=dict(os.environ, ZT_ENGINE=seed),
            timeout=60,
        ).split()
        return {"elapsed": float(elapsed), "upload_cpu": 0, "download_cpu": float(cpu)}
    size = (root / "seed/bench").stat().st_size
    timeout = max(45, size / (8 * 2**20))
    link_bps = (mbps or 0) * BYTES_PER_MBIT
    download_bps = (download_mbps or 0) * BYTES_PER_MBIT
    upload_bps = (upload_mbps or 0) * BYTES_PER_MBIT
    rate = link_bps or download_bps or upload_bps
    if rate:
        timeout = max(timeout, 30 + 2 * size / rate)
    with tempfile.TemporaryDirectory(dir=root) as target:
        with peer(seed, root, root / "seed", 0, upload_bps) as source:
            port_str, *setup = line(source, timeout).split()
            port = int(port_str)
            if not 0 < port < 65536:
                raise RuntimeError("Bad seed port")
            with receiver_peer(
                client, root, target, port, timeout, link_bps, download_bps
            ) as receiver:
                elapsed, down, *milestones = map(float, line(receiver, timeout).split())
                source.stdin.close()
                up, *scan = map(float, line(source).split())
        with open(Path(target) / "bench", "rb") as file:
            if hashlib.file_digest(file, "sha256").digest() != digest:
                raise RuntimeError(f"{seed} -> {client}: downloaded bytes differ")
        result = {"elapsed": elapsed, "upload_cpu": up, "download_cpu": down}
        if setup:
            result["seed_setup"], result["seed_setup_cpu"] = map(float, setup)
        if scan:
            (result["seed_scan"],) = scan
        if milestones:
            result["connected"], result["first_payload"] = milestones
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--engines",
        nargs="+",
        choices=list(COMMANDS),
        default=DEFAULT_ENGINES,
        help="Default: all six file-backed clients. RAM and diagnostic modes are opt-in.",
    )
    fixed = parser.add_mutually_exclusive_group()
    fixed.add_argument(
        "--seed", choices=list(COMMANDS), help="Use this seed for all receivers"
    )
    fixed.add_argument(
        "--receiver", choices=list(COMMANDS), help="Use this receiver for all seeds"
    )
    parser.add_argument("--mib", type=int, default=64)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--piece-kib", type=int, default=32)
    rates = parser.add_mutually_exclusive_group()
    rates.add_argument(
        "--mbps", type=int, help="Pace the seed-to-client TCP stream in decimal Mbit/s"
    )
    rates.add_argument(
        "--download-mbps", type=int, help="Use the rust-native or rakshasa receiver's own limiter"
    )
    rates.add_argument(
        "--upload-mbps", type=int, help="Use the rust-native seed's own limiter"
    )
    parser.add_argument("--json", type=Path)
    cfg = parser.parse_args()
    if (
        not 1 <= cfg.mib <= MAX_MIB
        or cfg.runs < 1
        or cfg.piece_kib not in (16, 32, 64, 128, 256, 512, 1024)
    ):
        parser.error(
            f"Use 1..{MAX_MIB} MiB, at least one run and power-of-two pieces of 16..1024 KiB"
        )
    size = cfg.mib * 2**20 + 17
    piece = cfg.piece_kib * 1024
    limits = (cfg.mbps, cfg.download_mbps, cfg.upload_mbps)
    if any(v is not None and not 1 <= v <= MAX_MBPS for v in limits):
        parser.error(f"Use 1..{MAX_MBPS} Mbit/s")
    rate = cfg.mbps or cfg.download_mbps or cfg.upload_mbps
    pairs = [(cfg.seed or e, cfg.receiver or e) for e in dict.fromkeys(cfg.engines)]
    for seed, client in pairs:
        if cfg.mbps and (seed in LOCAL or client in LOCAL):
            parser.error("--mbps requires TCP peers")
        if cfg.download_mbps and client not in ("rust-native", "rakshasa"):
            parser.error("--download-mbps requires a rust-native or rakshasa receiver")
        if cfg.upload_mbps and seed != "rust-native":
            parser.error("--upload-mbps requires a rust-native seed")
        if seed != client and (seed in BASELINES or client in BASELINES):
            parser.error("Use each baseline on its own, without a mixed peer")
    samples = {}
    with tempfile.TemporaryDirectory(prefix="zt-bench-") as tmp:
        root = Path(tmp)
        digest = fixture(root, size, piece)
        for i in range(cfg.runs + 1):
            shift = i % len(pairs)
            for seed, client in pairs[shift:] + pairs[:shift]:
                name = seed if seed == client else f"{seed}->{client}"
                r = run(seed, client, root, digest, *limits)
                print(
                    f"{i or 'warmup'} {name}: {size / 2**20 / r['elapsed']:.1f} MiB/s",
                    flush=True,
                )
                if i:
                    samples.setdefault(name, []).append(r)
    print(f"TCP localhost, {size} bytes, {piece} byte pieces, median of {cfg.runs}")
    if rate:
        mode = "Link" if cfg.mbps else "Receiver" if cfg.download_mbps else "Seed"
        print(f"{mode} limit {rate} Mbit/s, 100% CPU = one core")
    print(
        "seed->receiver            MiB/s      min      max    seed CPU    download CPU    total CPU (ms/MiB)"
        + ("    Mbit/s    seed %    down %" if rate else "")
    )
    for name, rows in samples.items():
        speeds = [size / 2**20 / r["elapsed"] for r in rows]
        up = [r["upload_cpu"] * 1000 / (size / 2**20) for r in rows]
        down = [r["download_cpu"] * 1000 / (size / 2**20) for r in rows]
        total = [a + b for a, b in zip(up, down)]
        median = statistics.median
        usage = ""
        if rate:
            payload = median(speeds) * 2**20 / BYTES_PER_MBIT
            seed_pct = median(100 * r["upload_cpu"] / r["elapsed"] for r in rows)
            down_pct = median(100 * r["download_cpu"] / r["elapsed"] for r in rows)
            usage = f" {payload:17.2f} {seed_pct:9.2f} {down_pct:9.2f}"
        print(
            f"{name:23} {median(speeds):7.1f} {min(speeds):8.1f} {max(speeds):8.1f}"
            f" {median(up):11.3f} {median(down):15.3f} {median(total):12.3f}{usage}"
        )
    if cfg.json:
        report = {"bytes": size, "piece": piece, "samples": samples}
        if cfg.mbps:
            report["mbps"] = cfg.mbps
        if cfg.download_mbps:
            report["download_mbps"] = cfg.download_mbps
        if cfg.upload_mbps:
            report["upload_mbps"] = cfg.upload_mbps
        cfg.json.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()

"""Run each backend in a fresh process. Rotate order to spread thermal effects."""
import argparse
import json
from pathlib import Path
import statistics
import subprocess

ROOT = Path(__file__).resolve().parent
BIN = ROOT / "target/release/zt-rtc-compare"
BACKENDS = ["ldc", "str0m", "rtc"]


def run(backend, size, frame):
    proc = subprocess.run([BIN, backend, str(size), str(frame)], capture_output=True,
                          text=True, timeout=70, check=False)
    if proc.returncode:
        raise RuntimeError(f"{backend} {frame}: {proc.stderr}")
    row = json.loads(proc.stdout)
    if row["bytes"] != (size << 20) + 17:
        raise ValueError("incomplete transfer")
    return dict(backend=backend, frame=frame, **row)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mib", type=int, default=128)
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--json", type=Path, required=True)
    args = parser.parse_args()
    frames = [16384, 65536]
    rows = []
    for name in BACKENDS:
        run(name, 4, 16384)
    for i in range(args.rounds):
        order = BACKENDS[i % 3:] + BACKENDS[:i % 3]
        for frame in frames[::1 if i % 2 == 0 else -1]:
            for name in order:
                row = run(name, args.mib, frame)
                rows.append(dict(trial=i+1, **row))
                print(i+1, frame, name, row["mib_s"], row["cpu_ms_mib"], flush=True)
                args.json.write_text(json.dumps(rows, indent=2) + "\n")
    for frame in frames:
        for name in BACKENDS:
            group = [r for r in rows if r["backend"] == name and r["frame"] == frame]
            print(frame, name, {k: round(statistics.median(r[k] for r in group), 2)
                                for k in ("mib_s", "cpu_ms_mib", "startup_ms")})


if __name__ == "__main__":
    main()

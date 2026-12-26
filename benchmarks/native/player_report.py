"""Validate completed playback trials and combine them into one portable report."""
import json
import math
from pathlib import Path
import sys

from player import PIECE, PROFILES


def check(profile, result):
    mbps, caps = PROFILES[profile]
    rows = result["samples"]
    if (result["profile"], result["mbps"], result["caps"], result["piece_bytes"]) != (
            profile, mbps, caps, PIECE):
        raise ValueError(f"{profile}: profile mismatch")
    clients = {row["client"] for row in rows}
    if len(rows) != len(clients) or clients not in (
            {"native", "rasterbar"}, {"node"}, {"node", "native"}, {"node", "rasterbar"},
            {"node", "native", "rasterbar"}):
        raise ValueError(f"{profile}: incomplete comparison")
    if len({row["verified_bytes"] for row in rows}) != 1:
        raise ValueError(f"{profile}: different amounts of media played")
    for row in rows:
        fields = ("played_bytes", "ahead_bytes", "duplicate_bytes")
        if any(key in row for key in fields):
            if not (all(row.get(key, -1) >= 0 for key in fields)
                    and sum(row[key] for key in fields) == sum(row["seed_bytes"])
                    and row["played_bytes"] <= row["verified_bytes"]
                    and (profile == "seek" or row["played_bytes"] == row["verified_bytes"])):
                raise ValueError(f"{profile}: inconsistent upload trace for {row['client']}")
        waits = [row["start_ms"], *row["seeks_ms"], *row["pauses_ms"]]
        if not (len(row["seeks_ms"]) == (3 if profile == "seek" else 0)
                and all(math.isfinite(v) and v >= 0 for v in waits)
                and row["verified_bytes"] > 0
                and math.isclose(row["media_seconds"], row["verified_bytes"] / (mbps * 125000))
                and len(row["pauses_ms"]) == row["stalls"]
                and math.isclose(sum(row["pauses_ms"]), row["stalled_ms"])
                and math.isclose(sum(waits), row["waiting_ms"])
                and len(row["seed_bytes"]) == len(caps)
                and sum(row["seed_bytes"]) >= row["verified_bytes"]):
            raise ValueError(f"{profile}: inconsistent metrics for {row['client']}")


def main(root):
    results = []
    print("profile client start_ms seek_total_ms stalls stalled_ms waiting_ms")
    for name in PROFILES:
        result = json.loads((root / f"{name}.json").read_text())
        check(name, result)
        results.append(result)
        for row in result["samples"]:
            print(name, row["client"], round(row["start_ms"]), round(sum(row["seeks_ms"])),
                  row["stalls"], round(row["stalled_ms"]), round(row["waiting_ms"]))
    (root / "comparison.json").write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main(Path(sys.argv[1]))

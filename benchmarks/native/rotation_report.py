"""Summarize native and JS rotation runs with verified progress checkpoints."""
import argparse
import json
from pathlib import Path
from statistics import median


def measure(row, size):
    marks = row["checkpoints"]
    start, steady, tail = (marks[str(percent)] for percent in (10, 80, 90))
    # Use raw payload for the reference rate. Some bytes in unfinished
    # pieces have already arrived when verified progress reaches 90%.
    rate = (steady["received"] - start["received"]) / (steady["seconds"] - start["seconds"])
    remaining = row["seconds"] - tail["seconds"]
    metrics = {
        "total_mbps": row["mbps"],
        "mid_mbps": rate * 8e-6,
        "start_ms": start["seconds"] * 1000,
        "start_extra_ms": (start["seconds"] - start["received"] / rate) * 1000,
        **{f"last_{100 - percent}_ms": (row["seconds"] - marks[str(percent)]["seconds"]) * 1000
           for percent in (90, 95, 99)},
        "tail_extra_ms": (remaining - (row["received"] - tail["received"]) / rate) * 1000,
        "received_extra_mib": (row["received"] - size) / (1 << 20),
        "sent_extra_mib": (row["sent"] - size) / (1 << 20),
    }

    if "repeated_pieces" in row:
        repeats = row["repeated_pieces"].values()
        metrics["repeated_pieces"] = len(repeats)
        metrics["repeat_extra_mib"] = sum(piece["excess"] for piece in repeats) / (1 << 20)
    return metrics


def summarize(run):
    if "samples" in run:
        return {"total_mbps": round(median(row["mbps"] for row in run["samples"]), 2)}
    if run["client"] not in ("native", "node"):
        raise ValueError("receiver byte counters required")
    rows = [measure(row, run["mib"] << 20) for row in run["trials"]]
    return {key: round(median(row[key] for row in rows), 2) for key in rows[0]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+")
    for path in parser.parse_args().reports:
        report = json.loads(path.read_text())
        runs = {path.stem: report} if "trials" in report or "samples" in report else report
        for name, run in runs.items():
            print(name, json.dumps(summarize(run)))

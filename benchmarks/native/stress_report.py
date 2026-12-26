"""Summarize the 100 ms payload samples collected by rotation_stress."""
import argparse
import json
from pathlib import Path
from statistics import median


def measure(row):
    stress = row["stress"]
    start, end = stress["start"], stress["end"]
    samples = stress["samples"]

    def rate(a, b):
        return (b[2] - a[2]) * 8e-6 / (b[0] - a[0])

    def near(at):
        return min(samples, key=lambda s: abs(s[0] - at))

    before = rate(near(start - 2), near(start))
    during = rate(near(start), near(end))
    after = rate(near(end), near(end + 4))
    # Require two full consecutive seconds to avoid counting a short
    # burst when queued packets arrive after the link improves.
    origin = start if stress["dropped"] else end
    recovery = onset = None
    for a in samples:
        if a[0] < origin or a[0] + 2 > samples[-1][0]:
            continue
        b, c = near(a[0] + 1), near(a[0] + 2)
        if min(rate(a, b), rate(b, c)) >= before * 0.9:
            onset = a[0] - origin
            recovery = c[0] - origin
            break
    return dict(total=row["mbps"], before=before, during=during, after=after,
                gap_ms=stress["max_gap_ms"], onset_s=onset, recovery_s=recovery,
                dropped=stress["dropped"], seconds=row["seconds"])


def summarize(run):
    rows = [measure(row) for row in run["trials"]]
    result = {}
    for key in rows[0]:
        values = [row[key] for row in rows if row[key] is not None]
        result[key] = round(median(values), 2) if values else None
    result["sent_extra_mib"] = round(median(
        row["sent"] / (1 << 20) - run["mib"] for row in run["trials"]), 2)
    result["recovered"] = sum(row["recovery_s"] is not None for row in rows)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+")
    for path in parser.parse_args().reports:
        report = json.loads(path.read_text())
        runs = [report] if "trials" in report else report.values()
        for run in runs:
            print(run["event"], json.dumps(summarize(run)))

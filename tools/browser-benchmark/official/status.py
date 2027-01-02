"""Show only completed and validated upstream shards. Never promote a partial run."""

import gzip
import json
import sys
from collections import Counter
from pathlib import Path

from results import PLAN, inspect, verdict


def status(folder):
    with gzip.open(folder / "inventory.json.gz") as f:
        counts = {
            k: len(v) for k, v in json.load(f).items() if k not in ("manual", "visual")
        }
    lines = [
        "# Smalt · upstream WPT progress",
        "",
        f"Ubuntu · `{(folder / 'commit').read_text().strip()}` · {folder.name}",
        "",
        "Only validated, closed shards are included. A full pass requires every subtest to pass.",
        "",
        "| Suite | Planned | Reports | Pass | Fail | Error | Timeout | Crash | Other | Skip |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    attempted = 0
    for kind, count in counts.items():
        c = Counter()
        n = 0
        for i in range(1, PLAN.get(kind, 0) + 1):
            path = folder / f"{kind}-{i}" / "report.json.gz"
            if not path.is_file():
                continue
            with gzip.open(path) as f:
                report = json.load(f)
            inspect(folder, kind, i, PLAN[kind], report)
            c.update(verdict(kind, r) for r in report["results"])
            n += len(report["results"])
            del report
        attempted += n - c["SKIP"] - c["NOTRUN"]
        vals = [c[s] for s in ("PASS", "FAIL", "ERROR", "TIMEOUT", "CRASH")]
        vals.extend([n - sum(vals) - c["SKIP"], c["SKIP"]])
        lines.append(
            f"| {kind} | {count:,} | {n:,} | "
            + " | ".join(f"{v:,}" if n else "—" for v in vals)
            + " |"
        )
    total = sum(counts.values())
    lines.insert(
        3,
        f"\n{attempted:,} of {total:,} automated URLs attempted ({attempted / total:.2%}). Skips and NOTRUN excluded.",
    )
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    print(status(Path(sys.argv[1])), end="")

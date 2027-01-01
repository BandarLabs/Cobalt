"""Validate real wptrunner output against the pinned manifest, including skips."""

import csv
import gzip
import hashlib
import json
import re
import sys
from collections import Counter
from pathlib import Path

PLAN = {"crashtest": 1, "reftest": 8, "test262": 5, "testharness": 12}


def expected(folder, kind, index, chunks):
    with gzip.open(folder / "inventory.json.gz") as f:
        urls = json.load(f)[kind]
    # Upstream IDHashChunker assigns each test by its complete manifest URL.
    return {
        u
        for u in urls
        if int(hashlib.md5(u.encode(), usedforsecurity=False).hexdigest(), 16) % chunks
        == index - 1
    }


def inspect(folder, kind, index, chunks, report):
    if (
        report["run_info"]["product"] != "smalt"
        or report["run_info"]["browser_version"]
        != (folder / "commit").read_text().strip()
    ):
        raise ValueError("Unexpected product or engine revision")
    want = expected(folder, kind, index, chunks)
    seen = set()
    stats = Counter()
    for row in report["results"]:
        url = row["test"]
        if url in seen or url not in want:
            raise ValueError(f"Unexpected or duplicate URL {url}")
        seen.add(url)
        stats[row["status"]] += 1
    missing = sorted(want - seen)
    if missing:
        raise ValueError(
            f"Missing {len(missing)} URLs in {kind} {index}: {missing[:4]}"
        )
    if not stats.get("OK" if kind in ("testharness", "test262") else "PASS"):
        raise ValueError(f"No successful tests in {kind} {index}")
    return stats


def verdict(kind, row):
    status = row["status"]
    if status == "OK" and kind in ("testharness", "test262"):
        if not row["subtests"]:
            return "EMPTY"
        return (
            "PASS"
            if all(sub["status"] == "PASS" for sub in row["subtests"])
            else "FAIL"
        )
    if status == "PASS" and kind in ("testharness", "test262"):
        raise ValueError("Missing harness result")
    return status


def rows(folder, combined):
    """Stream a single wptreport while preserving upstream verdicts and metadata."""
    meta = None
    combined.write('{"results":[')
    sep = ""
    start = end = None
    for kind, chunks in PLAN.items():
        for index in range(1, chunks + 1):
            path = folder / f"{kind}-{index}" / "report.json.gz"
            with gzip.open(path) as f:
                report = json.load(f)
            inspect(folder, kind, index, chunks, report)
            config = {
                k: v
                for k, v in report.items()
                if k not in ("results", "time_start", "time_end")
            }
            if meta is None:
                meta = config
                start, end = report["time_start"], report["time_end"]
            if config != meta:
                raise ValueError("Incompatible wptreport metadata")
            start = min(start, report["time_start"])
            end = max(end, report["time_end"])
            for row in report["results"]:
                combined.write(sep + json.dumps(row, separators=(",", ":")))
                sep = ","
                yield kind, row
            del report
    combined.write(
        "]," + json.dumps(dict(meta, time_start=start, time_end=end))[1:] + "\n"
    )


def baseline(folder):
    previous = folder.parent / "latest"
    if previous.is_dir() and previous.resolve() != folder.resolve():
        for filename in ("runner", "inventory.json.gz"):
            if (previous / filename).read_bytes() != (folder / filename).read_bytes():
                if filename == "runner":
                    return None
                with (
                    gzip.open(previous / filename) as f,
                    gzip.open(folder / filename) as g,
                ):
                    if f.read() != g.read():
                        return None
        if (
            json.loads((folder / "inputs.json").read_text())["conditions"]
            != json.loads((previous / "inputs.json").read_text())["conditions"]
        ):
            return None
        return previous.resolve()


def publish(folder):
    prev = baseline(folder)
    old = {}
    if prev:
        with gzip.open(prev / "urls.tsv.gz", "rt") as f:
            old = {
                (r["type"], r["url"]): r["verdict"]
                for r in csv.DictReader(f, delimiter="\t")
            }
    with gzip.open(folder / "inventory.json.gz") as f:
        inventory = json.load(f)
    planned = {k: len(v) for k, v in inventory.items() if k not in ("visual", "manual")}
    scores = {kind: Counter() for kind in planned}
    reasons = Counter()
    categories = {}
    controls = {
        "/infrastructure/assumptions/html-elements.html": "PASS",
        "/infrastructure/expected-fail/failing-test.html": "FAIL",
        "/infrastructure/test262/basic.test262.html": "PASS",
        "/infrastructure/test262/basic-failure.test262.html": "FAIL",
    }
    with (
        gzip.open(folder / "pending.json.gz", "wt", compresslevel=2) as combined,
        gzip.open(folder / "urls.tsv.gz", "wt", newline="") as f,
        (folder / "changes.tsv").open("w", newline="") as diff,
        (folder / "passed-reftests.txt").open("w") as passed,
    ):
        writer = csv.writer(f, delimiter="\t")
        writer.writerow(
            [
                "type",
                "url",
                "verdict",
                "status",
                "passed",
                "assertions",
                "duration_ms",
                "details",
            ]
        )
        delta = csv.writer(diff, delimiter="\t")
        delta.writerow(["type", "url", "previous", "current"])
        for kind, row in rows(folder, combined):
            url = row["test"]
            state = verdict(kind, row)
            if url in controls and controls.pop(url) != state:
                raise ValueError(f"Infrastructure control failed {url}")
            key = (kind, url)
            if prev and old[key] != state:
                delta.writerow([kind, url, old[key], state])
                scores[kind]["lost"] += old[key] == "PASS"
                scores[kind]["gained"] += state == "PASS"
            scores[kind][state] += 1
            scores[kind]["urls"] += 1
            if state == "PASS" and kind == "reftest":
                passed.write(url + "\n")
            sub = row["subtests"]
            message = row.get("message") or ""
            if state in ("ERROR", "INTERNAL-ERROR", "SKIP"):
                reasons[kind, message[:120]] += 1
            writer.writerow(
                [
                    kind,
                    url,
                    state,
                    row["status"],
                    sum(s["status"] == "PASS" for s in sub),
                    len(sub),
                    row.get("duration", ""),
                    message[:200],
                ]
            )
            parts = (
                url.split("?")[0]
                .strip("/")
                .removeprefix("third_party/test262/test/")
                .split("/")
            )
            area = "/".join(parts[:2]) if len(parts) > 2 else parts[0]
            categories.setdefault((kind, area), Counter())[state] += 1
    if controls:
        raise ValueError("Missing infrastructure controls")
    if any(scores[k]["urls"] != planned[k] for k in PLAN):
        raise ValueError("Incomplete suite")
    with (folder / "areas.tsv").open("w", newline="") as f:
        w = csv.writer(f, delimiter="\t")
        labels = [
            "PASS",
            "FAIL",
            "ERROR",
            "TIMEOUT",
            "CRASH",
            "SKIP",
            "EMPTY",
            "INTERNAL-ERROR",
            "NOTRUN",
        ]
        w.writerow(["type", "area", "total", *labels])
        for key, c in sorted(categories.items()):
            w.writerow([*key, sum(c.values()), *[c[v] for v in labels]])
    seen = sum(c["urls"] for c in scores.values())
    attempted = sum(c["urls"] - c["SKIP"] - c["NOTRUN"] for c in scores.values())
    total = sum(planned.values())
    info = dict(
        commit=(folder / "commit").read_text().strip(),
        run=folder.name,
        previous=prev.name if prev else None,
        planned=planned,
        reported=seen,
        attempted=attempted,
        scores=scores,
    )
    (folder / "pending.json.gz").replace(folder / "wptreport.json.gz")
    (folder / "summary.json").write_text(json.dumps(info, indent=2) + "\n")
    lines = [
        "# Smalt · upstream WPT",
        "",
        f"Ubuntu desktop page process at `{info['commit']}`.",
        f"{attempted:,} of {total:,} automated URLs attempted ({attempted / total:.2%}). {seen:,} reports including skips.",
        "A full file pass requires all subtests to pass. Unsupported actions, missing frames and transport errors can lower the scores.",
        "This adapter uses the desktop page process and local WPT servers. It does not exercise the whole native shell or every browser service.",
        "",
        f"Previous comparable run {prev.name}." if prev else "New baseline.",
        "",
        "| Suite | Planned | Reports | Full passes | Failure | Error | Timeout | Crash | Skip | Gained | Lost |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for k, n in planned.items():
        c = scores[k]
        full = f"{c['PASS']:,} ({c['PASS'] / n:.2%})" if c["urls"] == n else "—"
        cells = [
            str(c[a]) if k in PLAN and (prev or a not in ("gained", "lost")) else "—"
            for a in ("FAIL", "ERROR", "TIMEOUT", "CRASH", "SKIP", "gained", "lost")
        ]
        lines.append(
            f"| {k} | {n:,} | {c['urls']:,} | {full} | " + " | ".join(cells) + " |"
        )
    lines += [
        "",
        "See urls.tsv.gz for all reported URLs, changes.tsv for verdict changes and areas.tsv for feature totals.",
        "wptreport.json.gz combines all upstream results with their original statuses and subtests.",
        "",
        "## Frequent errors and skips",
        "",
    ]
    for (kind, message), count in reasons.most_common(12):
        lines.append(
            f"- {kind} · {count:,} · `{message.replace(chr(96), chr(39)).splitlines()[0] if message else 'No detail'}`"
        )
    lines += [
        "",
        "## Rendering comparisons",
        "",
        "Test, reference and differing pixels. "
        + ("New failures only." if prev else "Sample failures on this baseline."),
        "",
    ]
    for path in sorted(folder.glob("reftest-*/sample-*/test.json")):
        sample = json.loads(path.read_text())
        lines.append(
            f"- [{sample['test']}]({path.with_name('comparison.png').relative_to(folder)})"
        )
    (folder / "report.md").write_text("\n".join(lines) + "\n")
    temp = folder / "promote"
    temp.unlink(missing_ok=True)
    temp.symlink_to(folder.name)
    temp.replace(folder.parent / "latest")


def expire(root):
    """Keep two completed reports and their shards, retain all score histories."""
    completed = sorted(
        f
        for f in root.iterdir()
        if re.fullmatch(r"\d{8}T\d{6}Z", f.name)
        and not f.is_symlink()
        and (f / "summary.json").is_file()
        and (f / "exit").is_file()
        and (f / "exit").read_text().strip().endswith(" 0")
    )
    for folder in completed[:-2]:
        if folder == (root / "latest").resolve():
            continue
        for k, n in PLAN.items():
            for i in range(1, n + 1):
                shard = folder / f"{k}-{i}"
                if not shard.is_symlink():
                    (shard / "report.json.gz").unlink(missing_ok=True)
        (folder / "wptreport.json.gz").unlink(missing_ok=True)


if __name__ == "__main__":
    if sys.argv[1] == "check":
        print(
            inspect(
                Path(".."),
                sys.argv[2],
                int(sys.argv[3]),
                int(sys.argv[4]),
                json.loads(Path("report.json").read_bytes()),
            )
        )
    elif sys.argv[1] == "expire":
        expire(Path(sys.argv[2]))
    elif sys.argv[1] == "prior":
        prev = baseline(Path(sys.argv[2]))
        if prev:
            print(prev / "passed-reftests.txt")
    elif sys.argv[1] == "publish":
        publish(Path(sys.argv[2]))
    else:
        raise SystemExit("Unknown operation")

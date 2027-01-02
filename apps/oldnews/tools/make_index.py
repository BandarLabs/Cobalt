#!/usr/bin/env python3
"""Make src/data/issues.txt, the list of issues Old Newspapers can open.

The Library of Congress keeps an issue list, batch.xml, beside every batch of
scanned newspapers, and serves it from its documented storage service. This
script reads the list for each batch in batches.txt and writes one line for
each reel of film:

    BATCH LCCN REEL FIRSTDAY GAP GAP ...

FIRSTDAY is yyyymmdd. Each GAP is the number of days to the next issue, and
"1*5" is five gaps of one day, which is how a daily paper comes out small.

Only papers named in src/data/papers.txt are kept, only first editions, and
only issues printed before 1931, which are out of copyright in the United
States. Run it again after adding a batch or a paper:

    python3 tools/make_index.py            downloads to a temporary folder
    python3 tools/make_index.py FOLDER     uses, and fills, FOLDER
    python3 tools/make_index.py --check FOLDER   also compares with the file
"""
import datetime
import pathlib
import re
import sys
import tempfile
import time
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
DATA = HERE.parent / "src" / "data"
STORAGE = "https://tile.loc.gov/storage-services/service/ndnp"
LAST_YEAR = 1930


def batch_list(name, folder):
    """The issue list of one batch, downloaded once."""
    kept = folder / f"{name}.xml"
    if not kept.exists():
        address = f"{STORAGE}/{name.split('_')[0]}/batch_{name}/data/batch.xml"
        request = urllib.request.Request(address, headers={"User-Agent": "kobo-runtime"})
        with urllib.request.urlopen(request, timeout=90) as answer:
            kept.write_bytes(answer.read())
        # The storage service allows 150 requests a minute.
        time.sleep(1)
    return kept.read_text(encoding="utf-8", errors="replace")


def day(text):
    return datetime.date(int(text[:4]), int(text[4:6]), int(text[6:8]))


def gaps(days):
    """Gaps between sorted days, with runs of the same gap folded together."""
    out = []
    for before, after in zip(days, days[1:]):
        gap = (after - before).days
        if out and out[-1][0] == gap:
            out[-1][1] += 1
        else:
            out.append([gap, 1])
    return [str(gap) if run == 1 else f"{gap}*{run}" for gap, run in out]


def main():
    arguments = [a for a in sys.argv[1:] if a != "--check"]
    folder = pathlib.Path(arguments[0] if arguments else tempfile.mkdtemp())
    folder.mkdir(parents=True, exist_ok=True)
    papers = {
        line.split("|")[0]
        for line in (DATA / "papers.txt").read_text(encoding="utf-8").splitlines()
        if line
    }
    names = [
        line.strip()
        for line in (HERE / "batches.txt").read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.startswith("#")
    ]
    lines, seen, found = [], set(), set()
    for name in names:
        reels = {}
        for path in re.findall(
            r"<(?:\w+:)?issue\s[^>]*>\s*([^<\s]+)\s*<", batch_list(name, folder)
        ):
            shape = re.fullmatch(r"(?:\./)?(\w+)/(\w+)/(\d{8})(\d\d)/\d{10}\.xml", path)
            if not shape:
                raise SystemExit(f"{name}: unexpected path {path}")
            paper, reel, date, edition = shape.groups()
            if paper not in papers or edition != "01" or int(date[:4]) > LAST_YEAR:
                continue
            if (paper, date) in seen:
                continue
            seen.add((paper, date))
            found.add(paper)
            reels.setdefault((paper, reel), []).append(day(date))
        for (paper, reel), days in sorted(reels.items()):
            days.sort()
            first = days[0].strftime("%Y%m%d")
            lines.append(" ".join([name, paper, reel, first, *gaps(days)]))
    missing = papers - found
    if missing:
        raise SystemExit(f"no issues for {sorted(missing)}")
    text = "\n".join(lines) + "\n"
    target = DATA / "issues.txt"
    if "--check" in sys.argv and target.read_text(encoding="utf-8") != text:
        raise SystemExit("issues.txt does not match what the lists say")
    target.write_text(text, encoding="utf-8")
    dates = {date[4:] for _, date in seen}
    print(f"{len(seen)} issues of {len(found)} papers on {len(dates)} days of the year")
    print(f"{len(text)} bytes")


if __name__ == "__main__":
    main()

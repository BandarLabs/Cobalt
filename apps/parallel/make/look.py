"""Shows a stretch of a bundled book as facing columns, to be read by eye.

    python3 make/look.py BOOK CHAPTER [FROM [COUNT]]

With no chapter it counts what the pairs are made of and lists the pairs with
an empty side.
"""

import sys
import textwrap
from pathlib import Path


def load(name):
    chapters = []
    path = Path(__file__).resolve().parent.parent / "books" / f"{name}.tsv"
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("#chapter"):
            chapters.append((line.split("\t")[1:], []))
        elif line and not line.startswith("#"):
            chapters[-1][1].append(line.split("\t"))
    return chapters


def show(pair):
    left = textwrap.wrap(pair[0], 68) or [""]
    right = textwrap.wrap(pair[1], 68) or [""]
    for row in range(max(len(left), len(right))):
        a = left[row] if row < len(left) else ""
        b = right[row] if row < len(right) else ""
        print(f"{a:<70}{b}")
    print()


def main():
    chapters = load(sys.argv[1])
    if len(sys.argv) == 2:
        pairs = [p for _, c in chapters for p in c]
        empty = [(n, p) for n, (_, c) in enumerate(chapters, 1) for p in c if not p[0] or not p[1]]
        print(f"{len(chapters)} chapters, {len(pairs)} pairs, {len(empty)} with an empty side, "
              f"longest {max(len(x) for p in pairs for x in p)}")
        for number, pair in empty:
            print(number, "|", pair[0][:150], "|", pair[1][:150])
        return
    titles, pairs = chapters[int(sys.argv[2]) - 1]
    start = int(sys.argv[3]) if len(sys.argv) > 3 else 0
    count = int(sys.argv[4]) if len(sys.argv) > 4 else 20
    if start < 0:
        start = len(pairs) + start
    print(titles, f"{start} to {start + count} of {len(pairs)}\n")
    for pair in pairs[start:start + count]:
        show(pair)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Checks the words of the bundled song against the book they come from.

    python3 tools/check_sample.py BOOK.txt

BOOK.txt is the plain text of Project Gutenberg eBook 21300, "Cowboy Songs,
and Other Frontier Ballads", collected by John A. Lomax. Every line of words
in src/sample.cho has to be a line of the song in that book, letter for
letter. The chords are not in the book and are not checked.
"""

import pathlib
import re
import sys


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    book = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
    start = book.index("A HOME ON THE RANGE")
    end = next(i for i in range(start, len(book)) if "(Mus. Not.)" in book[i])
    printed = {line.strip() for line in book[start:end] if line.strip()}

    sample = pathlib.Path(__file__).parent.parent / "src" / "sample.cho"
    wrong = 0
    checked = 0
    for line in sample.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith(("{", "#")):
            continue
        words = re.sub(r"\[[^\]]*\]", "", line)
        checked += 1
        if words not in printed:
            wrong += 1
            print(f"not in the book: {words}")
    print(f"{checked} lines checked, {wrong} not in the book")
    return 1 if wrong or not checked else 0


if __name__ == "__main__":
    sys.exit(main())

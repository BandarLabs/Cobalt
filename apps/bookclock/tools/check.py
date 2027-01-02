"""Proves the finished lines against the books they are from.

    python3 -I check.py [FIRST LAST]

Reads what the app carries, fetches each book again from a Project Gutenberg
mirror, and fails unless, for every line:

- the book is the same file, by its sha256, that the line was taken from;
- the words stand in it, one after another. Only the line breaks, the
  underscores that mark italics and the shapes of quotes and dashes may differ;
- the words marked as the time name the minute it is listed under, and nothing
  near them makes the time a rough one;
- its half of the day is given by the words joined to the time, or by words
  quoted in chosen.tsv that stand close by in the book. A line listed for
  either half has nothing joined to its time that settles it.

Books are read and let go, and none is kept.
"""

import collections
import hashlib
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import build  # noqa: E402
import harvest  # noqa: E402
import times  # noqa: E402

# How far from a line the words that settle its half of the day may stand.
NEAR = 700


def plain(text):
    """Text with one kind of space, quote and dash, and no italics."""
    text = re.sub(r"(?<!\w)_|_(?!\w)", "", text)
    text = re.sub(r"[“”]", '"', text)
    text = re.sub(r"[‘’ʼ]", "'", text)
    text = re.sub(r"\s*(?:[—―]+|-{2,})\s*", "—", text)
    return re.sub(r"\s+", " ", text)


def problem(line, book, evidence):
    """What is wrong with a line, or None."""
    face, half, _, marked = line
    before, rest = marked.split("{")
    time, after = rest.split("}")
    words = before + time + after
    at = book.find(plain(words))
    if at < 0:
        return "the words are not in the book"
    end = at + len(plain(words))
    # The time is read in the book's own words, with what stands round it.
    start = at + len(plain(before + "|")) - 1
    near = book[max(0, start - 200) : start + 300]
    offset = start - max(0, start - 200)
    said = plain(time)
    if near[offset : offset + len(said)] != said:
        return f"the time is not where it is marked: {near[offset:offset + len(said)]!r}"
    found = [item for item in times.find(near) if item[0] == offset]
    if not found or found[0][1] != offset + len(said):
        return "the marked words are not a time"
    item = found[0]
    if item[2] % 12 * 60 + item[3] != int(face):
        return f"the time is {item[2]}:{item[3]:02}"
    if not times.plausible(near, item):
        return "the time is not an exact one"
    joined = times.settled_by_words(near, item)
    if half == "either":
        return f"the words settle it as {joined}" if joined else None
    if evidence == "joined":
        return None if joined == half else f"the words joined to it say {joined}"
    if plain(evidence) not in book[max(0, at - NEAR) : end + NEAR]:
        return f"the evidence is not near it: {evidence}"
    return None


def main():
    lines = [row for row in build.rows(build.DATA / "lines.tsv")]
    numbers = [row[0] for row in build.rows(build.DATA / "books.tsv")]
    sources = {row[0]: row for row in build.rows(HERE / "sources.tsv")}
    evidence = collections.defaultdict(list)
    for face, place, half, words in build.rows(HERE / "chosen.tsv"):
        evidence[(face, place.split(".")[0], half)].append(words)
    by_book = collections.defaultdict(list)
    for line in lines:
        by_book[numbers[int(line[2])]].append(line)
    wanted = sorted(by_book, key=int)
    if len(sys.argv) > 2:
        wanted = wanted[int(sys.argv[1]) : int(sys.argv[2])]
    mirrors = [harvest.Mirror(address, harvest.Pace()) for address in harvest.MIRRORS]
    wrong = checked = 0
    for turn, number in enumerate(wanted):
        _, file, digest, _ = sources[number]
        raw = None
        for attempt in range(len(mirrors)):
            try:
                name, raw = mirrors[(turn + attempt) % len(mirrors)].book(number)
            except Exception:
                continue
            if raw is not None and hashlib.sha256(raw).hexdigest() == digest:
                break
        if raw is None or hashlib.sha256(raw).hexdigest() != digest:
            print(f"{number}: no mirror has the file {file} it was taken from")
            wrong += len(by_book[number])
            continue
        text = harvest.decode(raw).replace("\r\n", "\n")
        if "COPYRIGHTED Project Gutenberg" in text[:3000]:
            print(f"{number}: this book is in copyright")
            wrong += 1
        book = plain(harvest.body(text)[1])
        for line in by_book[number]:
            checked += 1
            tries = evidence[(line[0], number, line[1])]
            faults = [problem(line, book, words) for words in tries] or ["it was never chosen"]
            if all(faults):
                wrong += 1
                print(f"{number} {line[0]} {line[1]}: {faults[0]}: {line[3]}")
    print(f"{checked} lines checked in {len(wanted)} books, {wrong} wrong")
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()

"""Checks every quotation, word for word, against the book it is taken from.

Usage: python3 make/check.py CACHE_FOLDER [-v]

A quotation passes when its words and marks stand in the book as place() in
quotes.py reads them, and no two may be alike. Words in braces are in the book and are left out of the puzzle: they
are the "said Darcy" in the middle of a speech. A quotation also has to suit
the puzzle: long enough to work out, short enough for one page. With -v, the
quotations that begin part way through a sentence are printed with the words
before them, to be read and judged by eye.
"""

import collections
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from quotes import book, level, place, read  # noqa: E402

LETTERS = (36, 100)
MARKS = set(" '.,;:?!-")


def nearest(quote, text):
    """Where the book comes closest, to help correct a line from memory."""
    words = re.findall(r"[A-Za-z']+", quote)
    places = collections.Counter()
    for start in range(len(words) - 2):
        phrase = r"\W+".join(map(re.escape, words[start : start + 3]))
        for match in list(re.finditer(phrase, text, re.I))[:5]:
            places[match.start() // 200] += 1
    if not places:
        return "nothing like it"
    spot = places.most_common(1)[0][0] * 200
    return text[max(0, spot - 60) : spot + 330]


def faults(entry, text):
    quote = entry["text"]
    letters = [c for c in quote if c.isalpha()]
    odd = {c for c in quote if not (c.isascii() and c.isalpha())} - MARKS
    if odd:
        yield f"marks the page cannot set: {odd}"
    if not LETTERS[0] <= len(letters) <= LETTERS[1]:
        yield f"{len(letters)} letters"
    if len(set(quote.upper()) & set("ABCDEFGHIJKLMNOPQRSTUVWXYZ")) < 11:
        yield "too few different letters"
    found = place(entry["marked"], text)
    if not found:
        yield f"not in {entry['number']}: {nearest(quote, text)}"
        return
    if quote[-1] not in ".!?":
        yield "does not close with a full stop, a question or an exclamation"


def opening(entry, text):
    """The words before a quotation, where it does not open its sentence."""
    found = place(entry["marked"], text)
    before = text[max(0, found[0] - 90) : found[0]] if found else "."
    return None if before.rstrip(" \"'([")[-1:] in ".!?:;" else before


def main():
    cache = pathlib.Path(sys.argv[1])
    count = wrong = 0
    texts = {}
    seen = {}
    for entry in read():
        number = entry["number"]
        if number not in texts:
            texts[number] = level(book(number, cache))
            head = texts[number][:4000].lower()
            surname = entry["author"].split()[-1].lower()
            if surname not in head and "-v" in sys.argv:
                print(f"CHECK {number}: {entry['author']} is not named at its head")
        count += 1
        before = opening(entry, texts[number])
        if before and "-v" in sys.argv:
            print(f"READ ...{before}[{entry['text']}]")
        problems = list(faults(entry, texts[number]))
        if entry["text"] in seen:
            problems.append("twice")
        words = set(entry["text"].lower().split())
        for other in seen:
            shared = words & set(other.lower().split())
            if len(shared) > 0.75 * len(words):
                problems.append(f"much like: {other}")
        seen[entry["text"]] = number
        for problem in problems:
            wrong += 1
            print(f"FAULT {entry['text']}\n      {problem}")
    print(f"{count} quotations, {len(texts)} books, {wrong} faults")
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()

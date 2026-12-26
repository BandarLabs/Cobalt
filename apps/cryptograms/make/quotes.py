"""Reads make/quotes.txt and the books its lines come from."""

import pathlib
import re
import time
import urllib.error
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
# Mirrors, because the main site asks programs to use one.
MIRROR = "https://www.mirrorservice.org/sites/ftp.ibiblio.org/pub/docs/books/gutenberg"
SECOND = "https://gutenberg.pglaf.org/cache/epub"


def read(path=HERE / "quotes.txt"):
    book, quotes = None, []
    for line in path.read_text("utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("="):
            number, author, work, when = line[1:].split("|")
            book = {"number": int(number), "author": author, "work": work, "when": when}
        else:
            quotes.append({"marked": line, "text": plain(line), **book})
    return quotes


def plain(line):
    """The quotation without what a line marks as left out of a speech."""
    return re.sub(r"\{[^}]*\}", " ", line)


def place(line, text):
    """Where a line stands in its book, as a start and an end, or None.

    Two things may differ, as they do wherever sentences are quoted alone. The
    first letter may be a capital where the book has a small one, and a full
    stop may close a clause the book carries on after a comma, a colon, a
    semicolon or a dash. A book may also print the first word or two of a
    chapter in capitals.
    """
    words = line.replace("{", "").replace("}", "")
    first, second, rest = [*words.split(" ", 2), "", ""][:3]
    for opening in (words, f"{first.upper()} {second} {rest}", f"{first.upper()} {second.upper()} {rest}"):
        found = exactly(opening, text)
        if found:
            return found
    return None


def exactly(words, text):
    for match in re.finditer(re.escape(words[1:-1]), text):
        start, end = match.span()
        if start == 0 or text[start - 1].lower() != words[0].lower():
            continue
        if text[end] == words[-1] or (words[-1] == "." and text[end] in ",;:-"):
            return start - 1, end + 1
    return None


def addresses(number):
    digits = str(number)
    folder = "/".join(digits[:-1]) or "0"
    for ending in ("-0", "", "-8"):
        yield f"{MIRROR}/{folder}/{number}/{number}{ending}.txt"
    yield f"{SECOND}/{number}/pg{number}.txt"


def book(number, cache):
    """The text of one book, kept in the cache folder once it is fetched."""
    file = cache / f"{number}.txt"
    if not file.exists():
        for address in addresses(number):
            try:
                request = urllib.request.Request(
                    address, headers={"User-Agent": "quotation-check/1.0"}
                )
                with urllib.request.urlopen(request, timeout=90) as reply:
                    file.write_bytes(reply.read())
                break
            except (urllib.error.URLError, TimeoutError):
                time.sleep(1)
        else:
            raise SystemExit(f"Book {number} could not be fetched.")
        time.sleep(1)
    raw = file.read_bytes()
    try:
        return raw.decode("utf-8-sig")
    except UnicodeDecodeError:
        return raw.decode("cp1252", "replace")


def level(text):
    """One form for marks printers set differently, and nothing else changed."""
    for old, new in {
        "\u2018": "'", "\u2019": "'", "\u201c": '"', "\u201d": '"',
        "\u2014": "--", "\u2013": "-", "_": "", "\u00e6": "ae", "\u0153": "oe",
        "\u00a0": " ",
    }.items():
        text = text.replace(old, new)
    return re.sub(r"\s+", " ", text)

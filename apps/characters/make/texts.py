"""The ten novels, cut into the chapters their own headings mark.

The texts are Project Gutenberg's plain text editions, downloaded by the
person running the scripts and never kept in the app. A chapter is counted
from the first in the book, whatever its own number says, because most of
these novels start again at chapter one in every part.
"""

import collections
import pathlib
import re

Division = collections.namedtuple("Division", "label chapters")
# `ebook` is the Project Gutenberg number, and `divisions` how many chapters
# each part of the book must turn out to have. A new edition of the text that
# is cut differently stops the build here instead of moving every person.
Novel = collections.namedtuple("Novel", "id ebook title author edition years total kinds")

NOVELS = [
    Novel("war-and-peace", 2600, "War and Peace", "Leo Tolstoy", "the translation by Louise and Aylmer Maude", "1869", 365, ("book", "epilogue")),
    Novel("anna-karenina", 1399, "Anna Karenina", "Leo Tolstoy", "the translation by Constance Garnett", "1878", 239, ("part",)),
    Novel("crime-and-punishment", 2554, "Crime and Punishment", "Fyodor Dostoevsky", "the translation by Constance Garnett", "1866", 41, ("part", "epilogue")),
    Novel("brothers-karamazov", 28054, "The Brothers Karamazov", "Fyodor Dostoevsky", "the translation by Constance Garnett", "1880", 96, ("book", "epilogue")),
    Novel("the-idiot", 2638, "The Idiot", "Fyodor Dostoevsky", "the translation by Eva Martin", "1869", 50, ("part",)),
    Novel("middlemarch", 145, "Middlemarch", "George Eliot", "", "1871", 87, ("finale",)),
    Novel("bleak-house", 1023, "Bleak House", "Charles Dickens", "", "1853", 67, ()),
    Novel("vanity-fair", 599, "Vanity Fair", "William Makepeace Thackeray", "", "1848", 67, ()),
    Novel("les-miserables", 135, "Les Misérables", "Victor Hugo", "the translation by Isabel F. Hapgood", "1862", 365, ("volume", "book")),
    Novel("monte-cristo", 1184, "The Count of Monte Cristo", "Alexandre Dumas", "the English edition at Project Gutenberg", "1846", 117, ()),
]

WORDS = (
    "one two three four five six seven eight nine ten eleven twelve thirteen "
    "fourteen fifteen sixteen seventeen"
).split()
ORDINALS = (
    "first second third fourth fifth sixth seventh eighth ninth tenth eleventh "
    "twelfth thirteenth fourteenth fifteenth"
).split()
SHORTEST = 500

HEADING = re.compile(
    r"^\s*(chapter|book|part|volume|first epilogue|second epilogue|epilogue|finale)\b"
    r"[\s.:]*([a-z]+|\d+)?(?=$|[\s.:—-])",
    re.IGNORECASE,
)


# Two of the texts number some chapters with nothing but the numeral.
BARE = re.compile(r"^\s*([IVX]+)\.?\s*$")


def bare_number(novel, where, line):
    if novel.id == "the-idiot" or (novel.id == "crime-and-punishment" and "epilogue" in where):
        match = BARE.match(line)
        return match and number(match.group(1))
    return None


def number(word):
    word = (word or "").lower()
    if word.isdigit():
        return int(word)
    for names in (WORDS, ORDINALS):
        if word in names:
            return names.index(word) + 1
    if word and re.fullmatch(r"[ivxlc]+", word):
        values = {"i": 1, "v": 5, "x": 10, "l": 50, "c": 100}
        total = 0
        for here, after in zip(word, word[1:] + " "):
            value = values[here]
            total += -value if values.get(after, 0) > value else value
        return total
    return None


def body(text):
    start = re.search(r"\*\*\* ?START OF.*?\*\*\*", text, re.S)
    end = re.search(r"\*\*\* ?END OF", text)
    return text[start.end() if start else 0 : end.start() if end else len(text)]


def chapters(novel, folder):
    """The book as (division label, chapter number, text) for each chapter."""
    text = body(pathlib.Path(folder, f"pg{novel.ebook}.txt").read_text(encoding="utf-8-sig"))
    found = []
    where = {}
    current = None
    lines = []

    def close():
        if current and sum(map(len, lines)) >= SHORTEST:
            found.append((*current, "\n".join(lines)))

    for line in text.splitlines():
        match = HEADING.match(line) if len(line) < 110 else None
        kind = match and match.group(1).lower()
        value = match and number(match.group(2))
        bare = bare_number(novel, where, line)
        if bare:
            match, kind, value = True, "chapter", bare
        if match and kind == "chapter" and value:
            close()
            where.pop("finale", None)
            current, lines = (label(novel, where), value), []
        elif match and kind.endswith("epilogue") and kind.split()[-1] in novel.kinds:
            close()
            where = {"epilogue": {"first epilogue": 1, "second epilogue": 2}.get(kind, 0)}
            current, lines = None, []
        elif match and kind == "finale" and "finale" in novel.kinds and line.strip().lower() == "finale.":
            close()
            where = {"finale": 0}
            current, lines = (label(novel, where), 1), []
        elif match and kind in novel.kinds and value and re.match(r"^\s*(book|part|volume)\b", line, re.I) and heading_like(line):
            close()
            if kind == "volume":
                where = {}
            where.pop("epilogue", None)
            where[kind] = value
            current, lines = None, []
        else:
            lines.append(line)
    close()
    # The last line of a table of contents runs on into the preface and looks
    # like a chapter, so of two with one name the later is the chapter.
    last = {part[:2]: index for index, part in enumerate(found)}
    return [part for index, part in enumerate(found) if last[part[:2]] == index]


def heading_like(line):
    """A line of prose can begin with "part of": a heading does not run on in
    small letters."""
    rest = re.sub(r"^\s*\w+\s+\w+", "", line).strip(" .:—-")
    return not rest or rest[:1].isupper() or rest[:1].isdigit()


def label(novel, where):
    if "epilogue" in where:
        return {0: "Epilogue", 1: "First epilogue", 2: "Second epilogue"}[where["epilogue"]]
    if "finale" in where:
        return "Finale"
    names = [f"{kind} {where[kind]}" for kind in novel.kinds if kind in where]
    return ", ".join(names).capitalize()


def divisions(novel, folder):
    out = []
    for name, value, _ in chapters(novel, folder):
        if not out or out[-1][0] != name:
            out.append([name, 0])
        out[-1][1] += 1
        if value != out[-1][1]:
            raise SystemExit(f"{novel.id}: {name} chapter {value} where {out[-1][1]} was expected")
    return [Division(*division) for division in out]

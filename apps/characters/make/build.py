#!/usr/bin/env python3
"""Checks the cast lists against the novels and writes the app's data.

    python3 -I apps/characters/make/build.py FOLDER [NOVEL ...]

FOLDER holds Project Gutenberg's plain text files under their own names, such
as pg2600.txt. Nothing is written for a novel with a single failure.

A cast list in `casts/` is people separated by blank lines:

    Anna Pavlovna Scherer; Anna Pavlovna; Annette
    A maid of honour who gives receptions in Petersburg.
    > maid of honor and favorite of the Empress
    + A later description, which takes the place of the one before it.
    > words from the chapter that makes it true

No chapter is written by hand. The script finds the first chapter each name
is in, and the first chapter by which every quoted line under a description
has been read. A name several people share, or one the book uses for somebody
else first, carries the words it is first used in: `Nicholas {the count's
eldest son}`. The quoted words stay here: only names, chapters and our own
descriptions go into the app.

What is checked:

  * every name is in the text, in the chapter it is given;
  * every quoted line is in the text;
  * no description is given before the person's first name;
  * every name used inside a description has been met by that chapter.
"""

import pathlib
import re
import sys
import unicodedata

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import texts  # noqa: E402

DATA = HERE.parent / "data"
# Words with a capital that are not people or places out of the book.
ORDINARY = set("The A An He She His Her Its It They Their In Of At And Once As By I".split())
LONGEST = 200


def folded(novel, text):
    """The text on one line with plain quotation marks.

    The edition of War and Peace used here marks where each Russian name is
    stressed, which no reader needs in a list. Les Misérables keeps the
    accents its names are spelled with.
    """
    if novel.id not in ("les-miserables", "monte-cristo"):
        text = "".join(
            letter for letter in unicodedata.normalize("NFD", text) if not unicodedata.combining(letter)
        )
    for old, new in (("_", ""), ("’", "'"), ("‘", "'"), ("“", '"'), ("”", '"')):
        text = text.replace(old, new)
    return re.sub(r"\s+", " ", text)


def pages_have(pages, words):
    return any(words in page for page in pages)


def first(pages, words, whole=True):
    # A name such as Little Georgy is mostly "little Georgy" in a sentence.
    if whole and words.startswith(("Little ", "Old ")):
        words = words[0].lower() + words[1:] if pages_have(pages, words[0].lower() + words[1:]) else words
    edge = r"(?<!\w)%s(?!\w)" if whole else "%s"
    pattern = re.compile(edge % re.escape(words))
    for index, page in enumerate(pages, 1):
        # Looking for the plain words first is many times faster.
        if words in page and pattern.search(page):
            return index
    return None


def met_by(pages, word):
    """Whether a name, or the name a family is called by, has been read."""
    return bool(first(pages, word) or (word.endswith("s") and first(pages, word[:-1])))


def people(path):
    for block in re.split(r"\n\s*\n", path.read_text(encoding="utf-8").strip()):
        lines = [line.strip() for line in block.splitlines() if not line.startswith("#")]
        if lines:
            yield lines


def read_person(novel, pages, lines, fail):
    names, abouts = [], []
    for part in lines[0].split(";"):
        match = re.fullmatch(r"\s*([^{}]+?)\s*(?:\{(.+)\})?\s*", part)
        name, anchor = match.groups()
        where = first(pages, anchor, whole=False) if anchor else first(pages, name)
        if where is None:
            fail(f"{name}: not in the text" + (f" as {anchor!r}" if anchor else ""))
            continue
        if anchor and first(pages[where - 1 : where], name) is None:
            fail(f"{name}: not in chapter {where} with the words given")
        names.append((where, name))
    if not names:
        return None
    met = min(where for where, _ in names)
    for line in lines[1:]:
        if line.startswith(">"):
            quote = line[1:].strip()
            where = first(pages, quote, whole=False)
            if where is None:
                fail(f"{names[0][1]}: no such words: {quote!r}")
                continue
            abouts[-1][0] = max(abouts[-1][0], where)
            abouts[-1][2] += 1
        else:
            abouts.append([met, line.removeprefix("+").strip(), 0])
    last = 0
    for where, about, quotes in abouts:
        if not quotes:
            fail(f"{names[0][1]}: nothing quoted for {about!r}")
        if where < last:
            fail(f"{names[0][1]}: a later description belongs to an earlier chapter")
        last = where
        if len(about) > LONGEST:
            fail(f"{names[0][1]}: {len(about)} characters is too long")
        for sentence in re.split(r"(?<=\.) ", about):
            for word in re.findall(r"[^\W\d_]+", sentence)[1:]:
                if word[0].isupper() and word not in ORDINARY and not met_by(pages[:where], word):
                    fail(f"{names[0][1]}: {word} is not met by chapter {where}")
    return names, [(where, about) for where, about, _ in abouts]


def build(novel, folder):
    failures = []
    fail = failures.append
    chapters = texts.chapters(novel, folder)
    if len(chapters) != novel.total:
        fail(f"{len(chapters)} chapters where {novel.total} were expected")
    pages = [folded(novel, text) for _, _, text in chapters]
    cast = []
    for lines in people(HERE / "casts" / f"{novel.id}.txt"):
        person = read_person(novel, pages, lines, fail)
        if person:
            cast.append(person)
    seen = {}
    for names, _ in cast:
        for where, name in names:
            if name in seen:
                fail(f"{name} is listed for two people")
            seen[name] = where
    out = [f"title: {novel.title}", f"author: {novel.author}"]
    if novel.edition:
        out.append(f"edition: {novel.edition}")
    for division in texts.divisions(novel, folder):
        out.append(f"part: {division.label} = {division.chapters}".replace(":  =", ": ="))
    for names, abouts in sorted(cast, key=lambda person: min(person[0])[0]):
        out.append("")
        out.extend(f"{where} {'= ' if index else ''}{name}" for index, (where, name) in enumerate(names))
        out.extend(f"{where} : {about}" for where, about in abouts)
    return failures, "\n".join(out) + "\n", cast


def main():
    folder, wanted = sys.argv[1], sys.argv[2:]
    bad = 0
    for novel in texts.NOVELS:
        if wanted and novel.id not in wanted:
            continue
        failures, data, cast = build(novel, folder)
        print(f"{novel.title}: {len(cast)} people, {sum(len(p[0]) for p in cast)} names, {len(failures)} failures")
        for failure in failures:
            print("   ", failure)
        bad += len(failures)
        if not failures:
            DATA.mkdir(exist_ok=True)
            (DATA / f"{novel.id}.txt").write_text(data, encoding="utf-8")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

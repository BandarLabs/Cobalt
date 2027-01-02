"""Writes the data the app carries from the passages that were chosen.

    python3 -I build.py WORK_FOLDER

chosen.tsv is the list made by reading: the minute on the face of the clock,
where the passage is (the book's number and the place of its paragraph), the
half of the day, and what in the book settles it. "joined" means the words
joined to the time do, as in "ten minutes past four in the afternoon". Any
other evidence is quoted from the book and is looked for by check.py.

names.tsv gives the name an author is known by where the catalogue has
something longer. titles.tsv says, by the number of the book or by the place in
it, what to call it where the catalogue names a collection or an edition, and
who wrote it where that is not the first person the catalogue lists.
"""

import json
import pathlib
import re
import sys
import unicodedata

HERE = pathlib.Path(__file__).resolve().parent
DATA = HERE.parent / "data"


def rows(path):
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            yield line.split("\t")


# Everybody else a catalogue lists beside the author.
OTHERS = r"\[(?:Translator|Illustrator|Editor|Author of|Contributor|Commentator|Engraver)"
# The words a title keeps small when they are not its first.
SMALL = set("a an and as at by de for from in into la of on or the through to with".split())


def author_name(raw, names):
    said = []
    for person in raw.split(";"):
        person = person.strip()
        if re.search(OTHERS, person, re.I):
            continue
        person = re.sub(r"\[[^\]]*\]|\([^)]*\)", "", person)
        person = re.sub(r",?\s*(?:active\s*)?\d{4}\??(?:\s*-\s*(?:\d{4}\??)?)?\s*(?:BCE?)?$", "", person.strip()).strip(" ,")
        parts = [part.strip() for part in person.split(",")]
        name = re.sub(r"\s+", " ", f"{parts[1]} {parts[0]}" if len(parts) > 1 else parts[0])
        said.append(names.get(name, name))
    return " and ".join(said)


def surname(raw, name):
    """What a book is shelved under. The catalogue knows where a surname starts."""
    first = raw.split(",")[0].strip()
    return first if first in name else name.split()[-1]


def initial(word):
    """The plain capital a word starts with, so É is shelved with E."""
    return unicodedata.normalize("NFD", word)[0].upper()


def book_title(raw):
    title = raw.splitlines()[0].strip()
    # What the catalogue adds in brackets, the number of the volume, and a
    # second title after a colon or "or" are not what the book is called.
    title = re.sub(r"\s*[(\[][^)\]]*[)\]]\s*$", "", title)
    title = re.split(r"\s*[:;]\s|, [Oo]r,? |; [Oo]r,? ", title)[0]
    title = re.sub(r"(?:,| —| -) (?:(?:Volume|Vol\.|Part|v\.) \w+\.?|Complete)$", "", title.strip()).strip(" ,;:")
    title = re.sub(r'"([^"]*)"', "“\\1”", title)
    title = re.sub(r"(?<!\w)'(.*)'(?!\w)", "‘\\1’", title)
    words = []
    for word in title.replace("'", "’").split(" "):
        small = words and word.lower() in SMALL
        words.append(word.lower() if small else word if word.startswith("d’") else word[:1].upper() + word[1:])
    return " ".join(words)


def main():
    folder = pathlib.Path(sys.argv[1])
    names = dict(row[:2] for row in rows(HERE / "names.tsv"))
    titles = {row[0]: row[1:] for row in rows(HERE / "titles.tsv")}
    chosen = [row for row in rows(HERE / "chosen.tsv")]
    wanted = {(int(row[0]), row[1]): row for row in chosen}
    if len(wanted) != len(chosen):
        sys.exit("a passage is chosen twice for one minute")
    found = {}
    for line in open(folder / "passages.jsonl", encoding="utf-8"):
        passage = json.loads(line)
        key = (passage["hour"] % 12 * 60 + passage["minute"], f"{passage['book']}.{passage['at']}")
        if key in wanted and key not in found:
            found[key] = passage
    missing = [key for key in wanted if key not in found]
    if missing:
        sys.exit(f"not among the passages: {missing[:10]}")

    # Two novels in one file of collected works are two books here.
    known_as = lambda passage: titles.get(f"{passage['book']}.{passage['at']}") or titles.get(passage["book"], [])  # noqa: E731
    books = {}
    for passage in found.values():
        books.setdefault((passage["book"], *known_as(passage)), passage)
    listed = []
    for (number, *known), passage in books.items():
        name = known[1] if len(known) > 1 else author_name(passage["authors"], names)
        if not name:
            sys.exit(f"nobody is named as the author of {number}: {passage['authors']!r}, {passage['title']!r}")
        title = known[0] if known else book_title(passage["title"])
        under = surname(passage["authors"], name)
        listed.append((initial(under), under.lower(), name, title, number, passage))
    listed.sort(key=lambda entry: entry[:4])
    place = {(entry[4], *known_as(entry[5])): at for at, entry in enumerate(listed)}

    DATA.mkdir(exist_ok=True)
    with open(DATA / "books.tsv", "w", encoding="utf-8") as out:
        for letter, _, name, title, number, _ in listed:
            out.write(f"{number}\t{title}\t{name.replace(chr(39), '’')}\t{letter}\n")
    with open(HERE / "sources.tsv", "w", encoding="utf-8") as out:
        out.write("# book, file at a Project Gutenberg mirror, its sha256, who wrote it and when they lived\n")
        for number, passage in sorted({entry[4]: entry[5] for entry in listed}.items(), key=lambda entry: int(entry[0])):
            authors = " ".join(passage["authors"].split())
            out.write(f"{number}\t{passage['file']}\t{passage['sha256']}\t{authors}\n")
    order = {"either": 0, "am": 1, "pm": 2}
    lines = []
    for key, passage in found.items():
        half = wanted[key][2]
        if half not in order:
            sys.exit(f"no such half of the day: {wanted[key]}")
        said = passage["said"]
        text = passage["text"]
        # The mark goes where the time was found, counted in the printed text.
        for shown in (said, said.replace("'", "’"), said.replace("--", "—")):
            at = text.find(shown)
            if at >= 0:
                break
        if at < 0 or text.count(shown) != 1 and text.lower().count(shown.lower()) != 1:
            at = text.find(shown)
        if at < 0:
            sys.exit(f"the time is not in its passage: {passage}")
        marked = f"{text[:at]}{{{shown}}}{text[at + len(shown):]}"
        lines.append((key[0], order[half], place[(passage["book"], *known_as(passage))], half, marked))
    lines.sort()
    with open(DATA / "lines.tsv", "w", encoding="utf-8") as out:
        for face, _, book, half, marked in lines:
            out.write(f"{face}\t{half}\t{book}\t{marked}\n")
    faces = {line[0] for line in lines}
    day = {line[0] + 720 * half for line in lines for half in (0, 1) if line[3] in ("either", ("am", "pm")[half])}
    print(len(lines), "lines from", len(listed), "books.", len(faces), "of 720 faces,", len(day), "of 1,440 minutes")


if __name__ == "__main__":
    main()

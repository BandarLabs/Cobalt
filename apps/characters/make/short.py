#!/usr/bin/env python3
"""Checks the short casts against their novels and writes them as lists.

    python3 -I apps/characters/make/short.py FOLDER OUT [NUMBER ...]

Some famous novels have few people, or call them only the Mole, the manager,
the curate. Reading for names finds next to nobody in those, so somebody wrote
their casts, one file for each novel in `short/`, named by its number at
Project Gutenberg. They are written as the ones in `casts/` are, and checked
the same way by build.py: every name and every quoted line has to be in the
text, and nobody is described before they are met. A line that begins with a
quotation mark is a sentence to show, and may leave its middle out with three
dots for this script to fill in from the book. A line such as `@ 9-16` says
which chapters mean this person by it, where the king of one country gives way
to the king of the next. `- Mr. Peggotty` is somebody else whose name has this
one in it. `The king of Lilliput [The emperor]` shows a fuller name than the
words the book has for him.

The lines before the people say how the book is divided: `heading:` is what a
chapter's heading looks like, `part:` a part and its number of chapters,
`shortest:` how many letters the shortest of them has where that is few,
`from:` and `until:` where the story begins and ends in a text with a preface
or notes, `known:` words from the title page that need no meeting, and
`tenths: yes` counts a book with no useful chapters in tenths of its length.
`with: rules` is for a novel most of whose people do have names: the people here
are put among those the app found, in the place of any who share a name.

FOLDER holds the plain texts, such as pg289.txt. The lists go to OUT, in the
place of the ones the app's own reading makes.
"""

import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import build  # noqa: E402
import texts  # noqa: E402

LONGEST_QUOTE = 330
met_by = build.met_by
PLAIN = str.maketrans("\u2019\u2018\u201c\u201d", "''\"\"")


def one_line(text):
    return re.sub(r"\s+", " ", text.replace("_", ""))


def cut(head, text):
    """The text of each chapter, or of each tenth."""
    if "from" in head:
        text = text[re.search(head["from"], text, re.M).end() :]
    if "until" in head:
        text = text[: re.search(head["until"], text, re.M).start()]
    if head.get("tenths"):
        paragraphs = re.split(r"\n\s*\n", text)
        whole, read, out = sum(map(len, paragraphs)), 0, [""] * 10
        for paragraph in paragraphs:
            read += len(paragraph)
            out[min(9, (read * 10 - 1) // whole)] += paragraph + "\n"
        return out
    out = []
    for line in text.splitlines():
        if re.search(head["heading"], line):
            out.append([])
        elif out:
            out[-1].append(line)
    # A table of contents has the headings and nothing between them.
    out = ["\n".join(lines) for lines in out]
    return [chapter for chapter in out if len(chapter) >= int(head.get("shortest", texts.SHORTEST))]


ENDS = ".!?\u2026\u201d\u2019\"'"


def sentence(pages, words, fail):
    """The chapter a sentence is in and the sentence as it is printed."""
    pattern = " ?.{1,300}? ?".join(re.escape(part.strip().translate(PLAIN)) for part in words.split("..."))
    for index, page in enumerate(pages, 1):
        match = re.search(pattern, page.translate(PLAIN))
        if match:
            said = page[match.start() : match.end()]
            if len(said) > LONGEST_QUOTE:
                fail(f"{len(said)} characters is too long: {words!r}")
            # Part of a sentence says that it is.
            return index, ("\u2026" if said[0].islower() else "") + said + ("" if said[-1] in ENDS else "\u2026")
    fail(f"no such sentence: {words!r}")
    return None


def spoken_name(name):
    """What a name looks like in a sentence: "The Mole" may be "the Mole"."""
    return re.sub(r"^(The|Little|Old|My|An?|His|Her) ", lambda m: f"[{m[1][0]}{m[1][0].lower()}]{m[1][1:]} ", re.escape(name).replace("\\ ", " "))


def first(pages, words, whole=True):
    if not whole:
        return next((at for at, page in enumerate(pages, 1) if words in page), None)
    pattern = re.compile(rf"(?<!\w){spoken_name(words)}(?!\w)")
    return next((at for at, page in enumerate(pages, 1) if pattern.search(page)), None)


def without(page, others):
    for name in others:
        page = page.replace(name, "")
    return page


def seen(plain, names, between):
    """How often they are named in each chapter, by the names met by then."""
    out = []
    for at, page in enumerate(plain, 1):
        if not between[0] <= at <= between[1]:
            out.append(0)
            continue
        met = sorted((name for where, name in names if where <= at), key=len, reverse=True)
        out.append(len(re.findall(rf"(?<!\w)(?:{'|'.join(map(spoken_name, met))})(?!\w)", page)) if met else 0)
    return out


def make(number, folder):
    failures = []
    fail = failures.append
    head, blocks = {}, (HERE / "short" / f"{number}.txt").read_text(encoding="utf-8").strip().split("\n\n")
    parts = []
    for line in blocks[0].splitlines():
        key, value = line.split(": ", 1)
        if key == "part":
            parts.append(value)
        else:
            head[key] = value
    pages = [one_line(page) for page in cut(head, texts.body((folder / f"pg{number}.txt").read_text(encoding="utf-8-sig")))]
    plain = [page.translate(PLAIN) for page in pages]
    if head.get("tenths"):
        parts = ["= 10"]
    if len(pages) != sum(int(part.rsplit(" ", 1)[1]) for part in parts):
        fail(f"{len(pages)} chapters")
    build.first = first
    build.met_by = lambda pages, word: word in head.get("known", "").split() or met_by(pages, word)
    cast, taken = [], set()
    for block in blocks[1:]:
        lines = block.splitlines()
        labels = {words.split(" {")[0]: label for label, words in re.findall(r"([^;\[]+?) \[(.+?)\]", lines[0])}
        lines[0] = re.sub(r"[^;\[]+? \[(.+?)\]", r" \1", lines[0])
        person = build.read_person(None, plain, [line for line in lines if line[0] not in '"@-'], fail)
        if not person:
            continue
        names, abouts = person
        met = min(where for where, _ in names)
        quotes = [found for line in lines if line.startswith('"') if (found := sentence(pages, line[1:].strip(), fail))]
        for where, said in quotes:
            if where < met:
                fail(f"{names[0][1]}: not met by {said!r}")
        between = next(([int(at) for at in line[1:].split("-")] for line in lines if line[0] == "@"), [met, len(pages)])
        others = [line[1:].strip() for line in lines if line[0] == "-"]
        counts = seen([without(page, others) for page in plain], names, between)
        names = [(where, labels.get(name, name).strip()) for where, name in names]
        for _, name in names:
            if name in taken:
                fail(f"{name} is listed for two people")
            taken.add(name)
        cast.append((met, names, abouts, quotes, counts))
    out = [f"{key}: {head[key]}" for key in ("edition", "tenths") if key in head]
    out += [f"part: {part.replace('= ', ' = ') if part[0] == '=' else part}" for part in parts if not head.get("tenths")]
    for _, names, abouts, quotes, counts in sorted(cast, key=lambda person: person[0]):
        out.append("")
        # "White Rabbit" says nothing to whoever has read "The White Rabbit".
        longer = {name for _, name in names}
        names = [names[0]] + [(where, name) for where, name in names[1:] if f"The {name}" not in longer]
        out += [f"{where} {'= ' if index else ''}{name}" for index, (where, name) in enumerate(names)]
        out += [f"{where} : {about}" for where, about in abouts]
        out += [f'{where} " {said}' for where, said in quotes]
        out.append("0 + " + " ".join(map(str, counts)))
    return failures, "\n".join(out) + "\n", len(cast)


def among(found, written):
    """The list the rules made, with the people of this one put into it."""
    head, *old = found.strip().split("\n\n")
    _, *new = written.strip().split("\n\n")
    names = lambda block: {m[1] for m in re.finditer(r'^\d+ (?:= )?((?![":+] ).+)$', block, re.M)}
    taken = set().union(*map(names, new))
    kept = [block for block in old if not names(block) & taken] + new
    return "\n\n".join([head, *sorted(kept, key=lambda block: min(map(int, re.findall(r"^(\d+) (?![\":+] )", block, re.M))))]) + "\n"


def main():
    folder, to = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    numbers = sys.argv[3:] or sorted(path.stem for path in (HERE / "short").glob("*.txt"))
    bad = 0
    for number in numbers:
        failures, text, count = make(number, folder)
        text = "title: \nauthor: \n" + text
        written = (HERE / "short" / f"{number}.txt").read_text(encoding="utf-8")
        if re.search("^with: rules$", written, re.M):
            text = among((to / f"{number}.txt").read_text(encoding="utf-8"), text)
        print(f"{number}: {count} people, {len(failures)} failures")
        for failure in failures:
            print("   ", failure)
        bad += len(failures)
        if not failures:
            (to / f"{number}.txt").write_text(text, encoding="utf-8")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

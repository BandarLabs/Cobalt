"""Makes the bundled books in ../books from plain-text editions.

    python3 make/build.py FOLDER

FOLDER holds the plain-text files of the eight editions, named as in BOOKS
below, from Project Gutenberg:

    https://www.gutenberg.org/cache/epub/N/pgN.txt

Only the author's and translator's own words are taken: the notices around
each file, prefaces, picture captions, footnotes and page headings are left
out. Nothing is rewritten except the marks listed in `tidy`.
"""

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import align  # noqa: E402

HERE = Path(__file__).resolve().parent.parent

BOOKS = [
    {
        "id": "verne",
        "title": "Le tour du monde en quatre-vingts jours",
        "second": "Around the World in Eighty Days",
        "author": "Jules Verne",
        "translator": "George M. Towle",
        "languages": ("French", "English"),
        "files": (("verne-fr.txt", 800), ("verne-en.txt", 103)),
    },
    {
        "id": "marianela",
        "title": "Marianela",
        "second": "Marianela",
        "author": "Benito Pérez Galdós",
        "translator": "Clara Bell",
        "languages": ("Spanish", "English"),
        "files": (("marianela-es.txt", 17340), ("marianela-en.txt", 48818)),
    },
    {
        "id": "immensee",
        "title": "Immensee",
        "second": "Immensee",
        "author": "Theodor Storm",
        "translator": "C. W. Bell",
        "languages": ("German", "English"),
        "files": (("immensee-de.txt", 6651), ("immensee-en.txt", 6650)),
    },
    {
        "id": "pinocchio",
        "title": "Le avventure di Pinocchio",
        "second": "The Adventures of Pinocchio",
        "author": "Carlo Collodi",
        "translator": "Carol Della Chiesa",
        "languages": ("Italian", "English"),
        "files": (("pinocchio-it.txt", 52484), ("pinocchio-en.txt", 500)),
    },
]

IMMENSEE = {
    "de": ["DER ALTE", "DIE KINDER", "IM WALDE", "DA STAND DAS KIND AM WEGE",
           "DAHEIM", "EIN BRIEF", "IMMENSEE", "MEINE MUTTER HAT’S GEWOLLT",
           "ELISABETH", "DER ALTE"],
    "en": ["THE OLD MAN", "THE CHILDREN", "IN THE WOODS",
           "BY THE ROADSIDE THE CHILD STOOD", "HOME", "A LETTER",
           "IMMENSEE", "BY MY MOTHER'S HARD DECREE", "ELISABETH",
           "THE OLD MAN"],
}


def body(text):
    text = text.replace("\r\n", "\n").lstrip("\ufeff")
    start = re.search(r"^\*\*\* START OF .*\*\*\*$", text, re.M).end()
    end = re.search(r"^(?:\*\*\* END OF |End of (?:the )?Project Gutenberg)", text, re.M).start()
    return text[start:end]


def drop_brackets(text):
    """Takes out picture captions and notes printed inside square brackets."""
    text = re.sub(r"\[(?:Illustrazione|Illustration|Fußnote)[^\]]*\]+", "", text)
    text = re.sub(r"\[\d+\]", "", text)
    return text


def tidy(paragraph):
    """One paragraph on one line, with print's own dashes and quotation marks."""
    lines = [line.rstrip() for line in paragraph.split("\n") if line.strip()]
    # Verse is printed set in, and keeps its lines.
    verse = len(lines) > 1 and all(line.startswith("  ") for line in lines)
    text = (" ¦ " if verse else " ").join(line.strip() for line in lines)
    text = re.sub(r"\s+", " ", text)
    text = text.replace("----", "—").replace("--", "—")
    text = re.sub(r"_([.,;:!?]+)_", r"\1", text)
    text = text.replace("|", "")
    # Straight quotation marks open after a space and close elsewhere.
    text = re.sub(r"(^|[\s(—\[_])\"", r"\1“", text)
    text = text.replace('"', "”")
    text = re.sub(r"(^|[\s(—\[“_])'(?=\w)", r"\1‘", text)
    text = text.replace("'", "’")
    text = re.sub(r"\.\s\.\s\.(\s\.)?", "…", text)
    return text.strip()


def paragraphs(text):
    out = []
    for block in re.split(r"\n\s*\n", text):
        if not block.strip() or re.fullmatch(r"[\s*\-]+", block):
            continue
        line = tidy(block)
        if line:
            out.append(line)
    return out


def sentence_case(title):
    """A heading printed in capitals, set as words, with its names kept."""
    names = {
        "phileas": "Phileas", "fogg": "Fogg", "fogg’s": "Fogg’s", "passepartout": "Passepartout",
        "fix": "Fix", "aouda": "Aouda", "l’inspecteur": "l’inspecteur",
        "utah": "Utah", "london": "London", "londres": "Londres",
        "liverpool": "Liverpool", "mormon": "Mormon", "mormone": "mormone",
        "american": "American", "suez": "Suez", "bombay": "Bombay",
        "ganges": "Ganges", "gange": "Gange", "singapore": "Singapore",
        "singapour": "Singapour", "hong": "Hong", "kong": "Kong",
        "hong-kong": "Hong-Kong", "rouge": "Rouge", "red": "Red", "sea": "Sea",
        "indian": "Indian", "ocean": "Ocean", "indes": "Indes", "inde": "Inde",
        "mer": "mer", "’change": "’Change", "nela": "Nela", "golfin": "Golfin",
        "golfin’s": "Golfin’s", "virgin": "Virgin", "mary": "Mary",
        "celipin": "Celipin", "aldeacorba": "Aldeacorba", "elisabeth": "Elisabeth",
        "immensee": "Immensee", "pacific": "Pacific", "antipodes": "antipodes",
        "railroad": "railroad", "alte": "Alte", "kinder": "Kinder",
        "walde": "Walde", "kind": "Kind", "wege": "Wege", "brief": "Brief",
        "mutter": "Mutter", "d’angleterre": "d’Angleterre", "world": "world",
        "san": "San", "francisco": "Francisco", "salt": "Salt", "lake": "Lake",
        "compagnie": "Compagnie", "peninsular": "Peninsular", "union": "Union",
        "d’inde": "d’Inde", "indien": "Indien", "pacifique": "Pacifique",
        "chine": "Chine", "china": "China", "l’hudson": "l’Hudson", "hudson": "Hudson",
    }
    out = []
    for place, word in enumerate(title.lower().split(" ")):
        bare = word.strip(",.;:!?")
        lead = word[: len(word) - len(word.lstrip(",.;:!?"))]
        rest = word[len(lead) + len(bare):]
        shown = names.get(bare, bare)
        for start in ("d’", "l’", "qu’"):
            if bare.startswith(start) and bare[len(start):] in names:
                shown = start + names[bare[len(start):]]
        if place == 0 and shown:
            shown = shown[0].upper() + shown[1:]
        out.append(lead + shown + rest)
    return " ".join(out)


def verne(text, french):
    text = body(text)
    if french:
        cuts = list(re.finditer(r"^([IVXL]+)\n\n((?:.+\n)+)", text, re.M))
    else:
        cuts = list(re.finditer(r"^CHAPTER ([IVXL]+)\.\n((?:.+\n)+)", text, re.M))
    out = []
    for place, cut in enumerate(cuts):
        end = cuts[place + 1].start() if place + 1 < len(cuts) else len(text)
        part = text[cut.end():end]
        part = re.sub(r"^FIN\n", "", part, flags=re.M)
        part = re.sub(r"^ \[1\].*?(?=\n\n)", "", part, flags=re.M | re.S)
        title = sentence_case(tidy(cut.group(2)))
        out.append((title.rstrip("."), paragraphs(drop_brackets(part))))
    return out


def marianela(text, spanish):
    text = body(text)
    if spanish:
        cuts = list(re.finditer(r"^-([IVXL]+)-\n\n(.+)\n", text, re.M))
        stop = text.index("FIN DE «MARIANELA»")
    else:
        cuts = list(re.finditer(r"^CHAPTER ([IVXL]+)\.\n\n(.+)\n", text, re.M))
        stop = text.index("THE END.")
    out = []
    for place, cut in enumerate(cuts):
        end = cuts[place + 1].start() if place + 1 < len(cuts) else stop
        title = tidy(cut.group(2)).rstrip(".")
        if not spanish:
            title = sentence_case(title)
        out.append((title, paragraphs(drop_brackets(text[cut.end():end]))))
    return out


def immensee(text, german):
    text = body(text)
    at = 0
    if german:
        at = text.index("\n\n\n\nDER ALTE\n")
    else:
        at = text.index("\n\nTHE OLD MAN\n")
        # The translator's notes to German students stand under each page's
        # foot and between chapters, each beginning with its number.
        text = re.sub(r"^ *\[\d+\] .*?(?=\n\s*\n)", "", text, flags=re.M | re.S)
    names = IMMENSEE["de" if german else "en"]
    marks = []
    for name in names:
        found = re.compile("^" + re.escape(name) + r"\n", re.M).search(text, at)
        if not found:
            raise SystemExit(f"Immensee has no part called {name}")
        marks.append(found)
        at = found.end()
    out = []
    for place, mark in enumerate(marks):
        end = marks[place + 1].start() if place + 1 < len(marks) else len(text)
        title = sentence_case(tidy(names[place]))
        out.append((title, paragraphs(drop_brackets(text[mark.end():end]))))
    return out


def pinocchio(text, italian):
    text = body(text)
    if italian:
        cuts = list(re.finditer(r"^([IVXL]+)\.\n\n((?:.+\n)+)", text, re.M))
        stop = re.search(r"^ +FINE\.$", text, re.M).start()
    else:
        cuts = list(re.finditer(r"^CHAPTER (\d+)\n\n((?:.+\n)+)", text, re.M))
        stop = len(text)
    out = []
    for place, cut in enumerate(cuts):
        end = cuts[place + 1].start() if place + 1 < len(cuts) else stop
        title = tidy(drop_brackets(cut.group(2))).rstrip(".")
        out.append((title, paragraphs(drop_brackets(text[cut.end():end]))))
    return out


READ = {"verne": verne, "marianela": marianela, "immensee": immensee, "pinocchio": pinocchio}


def balance(cells):
    """Italic marks that open in one sentence and close in a later one."""
    out = []
    opened = False
    for cell in cells:
        text = ("_" if opened else "") + cell
        if text.count("_") % 2:
            text += "_"
            opened = True
        else:
            opened = False
        out.append(text)
    return out


def cell(side, begin, end):
    """The sentences of one side of a pair, with ¶ where a paragraph starts."""
    out = ""
    for index in range(begin, end):
        starts = index == 0 or side.ends[index - 1]
        if out:
            out += " "
        if starts:
            out += "¶"
        out += side.text[index]
    return out


def write(book, chapters):
    parts = [([p for p in a[1]], [p for p in b[1]]) for a, b in chapters]
    sides, matched, ratio = align.match(parts)
    lines = [
        f"#title\t{book['title']}\t{book['second']}",
        f"#author\t{book['author']}",
        f"#translator\t{book['translator']}",
        f"#languages\t{book['languages'][0]}\t{book['languages'][1]}",
    ]
    count = doubtful = 0
    for ((one, _), (two, _)), (first, second), pairs in zip(chapters, sides, matched):
        first.text = balance(first.text)
        second.text = balance(second.text)
        lines.append("")
        lines.append(f"#chapter\t{one}\t{two}")
        for i, j, x, y in pairs:
            count += 1
            doubtful += align.unsure(first, second, (i, j, x, y), ratio)
            left, right = cell(first, i, x), cell(second, j, y)
            # A blank line is a place where both editions start a paragraph.
            together = (i < x and left.startswith("¶")) and (j < y and right.startswith("¶"))
            if together:
                lines.append("")
                left, right = left[1:], right[1:]
            lines.append(f"{left}\t{right}")
    path = HERE / "books" / f"{book['id']}.tsv"
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"{book['id']}: {len(chapters)} chapters, {count} pairs, {doubtful} unsure, "
          f"ratio {ratio:.2f}, {path.stat().st_size} bytes")


def main():
    folder = Path(sys.argv[1])
    only = set(sys.argv[2:])
    for book in BOOKS:
        if only and book["id"] not in only:
            continue
        read = READ[book["id"]]
        texts = [(folder / name).read_text(encoding="utf-8") for name, _ in book["files"]]
        first, second = read(texts[0], True), read(texts[1], False)
        if len(first) != len(second):
            raise SystemExit(f"{book['id']}: {len(first)} chapters against {len(second)}")
        for number, (a, b) in enumerate(zip(first, second), 1):
            if not a[1] or not b[1]:
                raise SystemExit(f"{book['id']}: chapter {number} is empty")
        write(book, list(zip(first, second)))


if __name__ == "__main__":
    main()

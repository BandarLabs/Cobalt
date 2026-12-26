"""Reads make/lists.txt, the hand-made lists behind the puzzles."""

import pathlib
import re
import unicodedata

HERE = pathlib.Path(__file__).resolve().parent
SIDE = 11


def letters(text):
    """The capitals a phrase puts in the grid: no spaces, marks or accents."""
    plain = unicodedata.normalize("NFD", text)
    return re.sub("[^A-Z]", "", plain.upper())


def read(path=HERE / "lists.txt"):
    puzzles, section = [], None
    for number, line in enumerate(path.read_text("utf-8").splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("== "):
            section = line[3:]
            continue
        key, colon, value = line.partition(": ")
        if " | " in line and not colon:
            ident, title = line.split(" | ")
            puzzles.append(
                {"id": ident, "title": title, "section": section, "proof": []}
            )
        elif not colon:
            raise SystemExit(f"lists.txt:{number}: not understood: {line}")
        elif key == "words":
            puzzles[-1]["words"] = value.split(", ")
        elif key == "from":
            puzzles[-1]["from"] = value.split("; ")
        elif key == "proof":
            puzzles[-1]["proof"].append(value)
        elif key in ("left", "fact"):
            puzzles[-1][key] = value
        else:
            raise SystemExit(f"lists.txt:{number}: unknown field {key}")
    return puzzles

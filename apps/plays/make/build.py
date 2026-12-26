"""Makes the bundled plays in ../plays from plain-text editions.

    python3 make/build.py FOLDER

FOLDER holds the plain-text files named in PLAYS below, from Project Gutenberg:

    https://www.gutenberg.org/cache/epub/N/pgN.txt

What comes out is the form src/script.rs reads: one line for each line of verse
or each paragraph of prose, `@` before a speaker, `>` before a stage direction,
`=` before an act and `==` before a scene. Introductions, footnotes and the
notices round each file are left out. No word of a play is changed.
"""

import re
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent

PLAYS = [
    {
        "id": "hamlet", "file": "hamlet.txt", "title": "Hamlet",
        "author": "William Shakespeare", "style": "folio",
        "starts": "\nACT I\n\nSCENE I.",
        "parts": {
            "Hamlet": "Prince of Denmark",
            "King": "Claudius, King of Denmark, Hamlet’s uncle",
            "Queen": "Gertrude, Hamlet’s mother, now wife of Claudius",
            "Ghost": "The late king, Hamlet’s father",
            "Polonius": "Lord Chamberlain",
            "Laertes": "Son to Polonius",
            "Ophelia": "Daughter to Polonius",
            "Horatio": "Friend to Hamlet",
            "Fortinbras": "Prince of Norway",
            "Voltemand": "Courtier", "Cornelius": "Courtier",
            "Rosencrantz": "Courtier", "Guildenstern": "Courtier",
            "Osric": "Courtier", "Gentleman": "Courtier",
            "Marcellus": "Officer", "Barnardo": "Officer",
            "Francisco": "A soldier", "Reynaldo": "Servant to Polonius",
            "First Clown": "Grave-digger", "Second Clown": "Grave-digger",
        },
    },
    {
        "id": "dream", "file": "dream.txt", "title": "A Midsummer Night’s Dream",
        "author": "William Shakespeare", "style": "folio",
        "starts": "\nACT I\n\nSCENE I.",
        "parts": {
            "Theseus": "Duke of Athens", "Hippolyta": "Queen of the Amazons",
            "Egeus": "Father to Hermia",
            "Hermia": "Daughter to Egeus, in love with Lysander",
            "Helena": "In love with Demetrius",
            "Lysander": "In love with Hermia", "Demetrius": "In love with Hermia",
            "Philostrate": "Master of the Revels to Theseus",
            "Quince": "The carpenter", "Snug": "The joiner",
            "Bottom": "The weaver", "Flute": "The bellows-mender",
            "Snout": "The tinker", "Starveling": "The tailor",
            "Oberon": "King of the Fairies", "Titania": "Queen of the Fairies",
            "Puck": "Robin Goodfellow, a fairy", "Peaseblossom": "Fairy",
            "Cobweb": "Fairy", "Moth": "Fairy", "Mustardseed": "Fairy",
            "Pyramus": "In the interlude", "Thisbe": "In the interlude",
            "Wall": "In the interlude", "Moonshine": "In the interlude",
            "Lion": "In the interlude",
        },
    },
    {
        "id": "earnest", "file": "earnest.txt",
        "title": "The Importance of Being Earnest", "author": "Oscar Wilde",
        "style": "folio", "starts": "\nFIRST ACT\n",
        "parts": {
            "Jack": "John Worthing, J.P.", "Algernon": "Algernon Moncrieff",
            "Chasuble": "Rev. Canon Chasuble, D.D.", "Merriman": "Butler",
            "Lane": "Manservant", "Gwendolen": "Hon. Gwendolen Fairfax",
            "Cecily": "Cecily Cardew", "Miss Prism": "Governess",
        },
    },
    {
        "id": "windermere", "file": "windermere.txt",
        "title": "Lady Windermere’s Fan", "author": "Oscar Wilde",
        "style": "run-in", "starts": "\nFIRST ACT\n",
        "parts": {
            "Lord Augustus": "Lord Augustus Lorton", "Dumby": "Mr. Dumby",
            "Cecil Graham": "Mr. Cecil Graham", "Hopper": "Mr. Hopper",
            "Parker": "Butler", "Duchess of Berwick": "The Duchess of Berwick",
            "Lady Agatha": "Lady Agatha Carlisle", "Rosalie": "Maid",
        },
    },
    {
        "id": "ghosts", "file": "ghosts.txt", "title": "Ghosts",
        "author": "Henrik Ibsen", "translator": "William Archer",
        "style": "run-in", "starts": "\nACT FIRST.\n",
        "parts": {
            "Mrs. Alving": "Helen Alving, widow of Captain Alving",
            "Oswald": "Oswald Alving, her son, a painter",
            "Manders": "Pastor Manders",
            "Engstrand": "Jacob Engstrand, a carpenter",
            "Regina": "Regina Engstrand, Mrs. Alving’s maid",
        },
    },
    {
        "id": "hedda", "file": "hedda.txt", "title": "Hedda Gabler",
        "author": "Henrik Ibsen",
        "translator": "Edmund Gosse and William Archer",
        "style": "folio", "starts": "\nACT FIRST.\n",
        "parts": {
            "Tesman": "George Tesman", "Hedda": "Hedda Tesman, his wife",
            "Miss Tesman": "Miss Juliana Tesman, his aunt",
            "Brack": "Judge Brack", "Lovborg": "Eilert Lovborg",
            "Berta": "Servant at the Tesmans",
        },
    },
]

SMALL = {"and", "of", "the", "with"}
ACTS = {
    "FIRST ACT": "Act I", "SECOND ACT": "Act II", "THIRD ACT": "Act III",
    "FOURTH ACT": "Act IV", "ACT FIRST": "Act I", "ACT SECOND": "Act II",
    "ACT THIRD": "Act III", "ACT FOURTH": "Act IV",
}
NAME = r"[A-Z][A-Z’'\-]*(?:(?:\.| and| AND| of| OF|,)? [A-Z][A-Z’'\-]*)*"
DIRECTION = re.compile(
    r"(?:Re-?enter|Enter|Exit|Exeunt|Flourish|Alarum|Trumpets?|Horns?|Sennet|"
    r"The |A |They|Danish|Fairies sing|Oberon advances|He and the rest)"
)
# Speeches that go on after a direction and open as a direction does.
SPOKEN = ("The Queen, the courtiers", "A double blessing", "The raging rocks",
          "The iron tongue")


def body(text):
    text = text.replace("\r\n", "\n").lstrip("\ufeff")
    start = re.search(r"^\*\*\* START OF .*\*\*\*$", text, re.M).end()
    end = re.search(r"^\*\*\* END OF ", text, re.M).start()
    return text[start:end]


def name(caps):
    """HORATIO and MARCELLUS, set as a playbill sets it."""
    out = []
    for word in caps.replace(" AND ", " and ").replace(" OF ", " of ").split(" "):
        if word.lower() in SMALL:
            out.append(word.lower())
        elif word.upper() == word:
            out.append(word[0] + word[1:].lower())
        else:
            out.append(word)
    return " ".join(out)


# One person under two headings.
SAME = {"Judge Brack": "Brack", "Eilert Lovborg": "Lovborg", "Moon": "Moonshine",
        "Mr. Cowper-cowper": "Mr. Cowper-Cowper"}


def person(caps):
    found = name(caps.rstrip("."))
    return SAME.get(found, found)


def marks(text):
    """The dashes and quotation marks of print, from an older file's ASCII."""
    text = re.sub(r"\s+", " ", text).strip()
    text = text.replace("----", "—").replace("--", "—")
    text = re.sub(r"(^|[\s(—\[_])\"", r"\1“", text)
    text = text.replace('"', "”")
    text = re.sub(r"(^|[\s(—\[“_])'(?=\w)(?!(?:tis|twas|em|t)\b)", r"\1‘", text)
    text = text.replace("'", "’")
    text = re.sub(r"\.\s\.\s\.(\s\.)?", "…", text)
    # A run in brackets is a direction, and all of it is set in italic, so the
    # marks for italic inside it say nothing more.
    text = re.sub(r"\[[^\]]*\]", lambda m: re.sub(r"\s+([.,;:])", r"\1", m.group(0).replace("_", "")), text)
    text = re.sub(r"(\w)_([.,;:!?]+)_", r"\1\2", text)
    return text


def close(text):
    """Archer's text leaves the bracket of a direction that ends a line open."""
    if text.count("[") > text.count("]"):
        text += "]"
    return text


def direction(flat):
    flat = flat.lstrip("_ ")
    return bool(DIRECTION.match(flat)) and not flat.startswith(SPOKEN)


def verse(lines):
    """Whether a printed speech is verse: each line begins as a line does.

    Prose is wrapped at about seventy characters wherever a word ends, so a
    second line of prose nearly always opens in lower case, and a line before
    the last that runs full width belongs to prose.
    """
    if len(lines) < 2:
        return False
    if any(len(line) > 66 for line in lines[:-1]):
        return False
    opens = [line.lstrip("_[(‘“’—\"' ") for line in lines]
    return all(o and (o[0].isupper() or not o[0].isalpha()) for o in opens[1:])


def leaning(lines):
    """Closes a run of italic at the end of each line and opens it on the next."""
    out, inside = [], False
    for line in lines:
        if inside:
            line = "_" + line
        if line.count("_") % 2:
            line += "_"
            inside = True
        else:
            inside = False
        out.append(line)
    return out


def speech(lines, may_be_verse):
    lines = [line.strip() for line in lines if line.strip()]
    if may_be_verse and verse(lines):
        # A direction may run over the end of a line, so the brackets are
        # looked at across the whole speech before the lines are parted.
        joined = "\n".join(lines)
        joined = re.sub(r"\[[^\]]*\]", lambda m: m.group(0).replace("\n", " "), joined)
        return [close(marks(line)) for line in leaning(joined.split("\n"))]
    # A song inside a prose speech: short lines, each with a capital, between
    # lines that run the full width.
    out, song, prose = [], [], []
    for at, line in enumerate(lines + [""]):
        short = 0 < len(line) < 52 and line.lstrip("‘“[_").strip()[:1].isupper()
        if may_be_verse and short and (at == 0 or song or len(lines[at - 1]) < 60):
            song.append(line)
            continue
        if len(song) >= 3:
            if prose:
                out.append(" ".join(prose))
            out.extend(song)
            prose = []
        else:
            prose.extend(song)
        song = []
        if line:
            prose.append(line)
    if prose:
        out.append(" ".join(prose))
    return [close(marks(piece)) for piece in leaning(out)]


def convert(play, folder):
    text = body((folder / play["file"]).read_text(encoding="utf-8"))
    text = text[text.index(play["starts"]):]
    text = re.split(r"^\s*(?:THE END|FINIS|CURTAIN)\.?\s*$", text, flags=re.M)[0]
    text = re.sub(r"\[Note: [^\]]*\]\s?", "", text)
    text = re.sub(r"\((\d)\)", "", text)
    out = [f"#title\t{play['title']}", f"#author\t{play['author']}"]
    if "translator" in play:
        out.append(f"#translator\t{play['translator']}")
    spoken = Counter()
    lines = []
    speaker = None
    waiting = False
    odd = []
    may_be_verse = play["author"] == "William Shakespeare"

    for block in re.split(r"\n\s*\n", text):
        raw = [line for line in block.split("\n") if line.strip()]
        if not raw or re.fullmatch(r"[\s*]+", block):
            continue
        flat = " ".join(line.strip() for line in raw)
        bare = flat.strip(" _.")
        if bare in ACTS:
            lines.append(f"= {ACTS[bare]}")
            speaker, waiting = None, False
            continue
        found = re.fullmatch(r"ACT ([IVX]+)\.?", bare)
        if found:
            lines.append(f"= Act {found.group(1)}")
            speaker, waiting = None, False
            continue
        found = re.fullmatch(r"SCENE ([IVX]+)\. ?(.*)", flat)
        if found:
            lines.append(f"== Scene {found.group(1)}. {marks(found.group(2))}".rstrip())
            speaker, waiting = None, False
            continue
        if bare in ("SCENE", "ACT DROP", "TABLEAU"):
            continue
        found = re.fullmatch(r"SCENE—(.*)", flat)
        if found:
            lines.append(f"> {marks(found.group(1))}")
            continue
        # Two speakers of one speech, printed on two lines.
        if len(raw) > 1 and raw[1].startswith("and ") and re.fullmatch(NAME, raw[0].strip()):
            raw = [raw[0].strip() + " " + raw[1].strip()] + raw[2:]
        # A name on a line of its own, with the speech under it.
        found = re.fullmatch(rf"({NAME}|Both\.|All\.|Danes\.)\.?(?: (\[.*\]))?", raw[0].strip())
        if play["style"] == "folio" and found and len(raw[0]) < 60:
            speaker = person(found.group(1))
            spoken[speaker] += 1
            words = raw[1:]
            if found.group(2):
                words = [found.group(2)] + words
            if words:
                lines.append(f"@{speaker}")
                lines.extend(speech(words, may_be_verse))
                waiting = False
            else:
                lines.append(f"@{speaker}")
                waiting = True
            continue
        found = None
        if play["style"] == "run-in" or play["id"] in ("earnest", "hedda"):
            end = r"\.(?= \[)" if play["id"] == "hedda" else r"(?:\.(?=\s|—|--|$)| (?=\[))"
            found = re.match(rf"\s*({NAME}){end}\s*", raw[0])
        if found and (found.group(1).upper() != found.group(1) or len(found.group(1)) > 2):
            speaker = person(found.group(1))
            spoken[speaker] += 1
            lines.append(f"@{speaker}")
            lines.extend(speech([raw[0][found.end():]] + raw[1:], may_be_verse))
            continue
        if waiting:
            lines.extend(speech(raw, may_be_verse))
            waiting = False
            continue
        whole = flat.startswith("[") and (flat.endswith("]") or "]" not in flat)
        if whole:
            lines.append("> " + marks(flat).strip("[]").strip())
            continue
        if speaker is None or direction(flat) or play["id"] == "windermere" and flat.startswith("_") \
                or play["id"] == "hedda" and raw[0].startswith("  "):
            lines.append("> " + marks(flat.replace("_", "")))
            if speaker is not None and not direction(flat):
                odd.append(("direction", flat[:90]))
            continue
        odd.append(("goes on", speaker, flat[:90]))
        lines.append("@")
        lines.extend(speech(raw, may_be_verse))
    parts = play["parts"]
    for who in parts:
        if who not in spoken:
            print("   no speech for", who)
    for who, _ in spoken.most_common():
        if who in parts:
            out.append(f"#part\t{who}\t{parts[who]}")
    out += lines
    path = HERE / "plays" / f"{play['id']}.play"
    path.write_text("\n".join(out) + "\n", encoding="utf-8")
    print(f"{play['id']}: {sum(spoken.values())} speeches, {len(spoken)} speakers, "
          f"{path.stat().st_size} bytes")
    print("  ", ", ".join(f"{w} {c}" for w, c in spoken.most_common()))
    for note in odd:
        print("   ", *note)


def main():
    folder = Path(sys.argv[1])
    for play in PLAYS:
        convert(play, folder)


if __name__ == "__main__":
    main()

"""Makes assets/fundamentals.pgn from the text of Chess Fundamentals.

    python3 -I make/fundamentals.py pg33870.txt diagrams.txt assets/fundamentals.pgn

`pg33870.txt` is the plain text of the book. `diagrams.txt` holds the position
of each printed diagram, read from the scans by diagrams.py: "number position".
Every diagram that falls inside a game is compared with the position reached.
"""

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from convert import Entry, Trouble, count, pgn, scan, tidy  # noqa: E402

BOOK = "Chess Fundamentals"

# Slips of the press and wordings that a script cannot follow. "@" marks a
# move as part of the main line and "~" as a variation.
CHANGES = [
    ("P K 4 !", "P - K 4 !"),
    ("        4 ........", "        4. ........"),
    ("R B 7 ch", "R - B 7 ch"),
    ("On move 5 Black could have played K - K 1,", "Black could have played 5...K - K 1,"),
    ("if 2... K - B 5 instead, then\nalso 3 R - R 5. If now", "if @2... K - B 5 instead, then\nalso @3 R - R 5. If now"),
    ("10 R - any square on the Rook's file, forcing", "10 R - R 5 (or any other square on the Rook's file), forcing"),
    ("K to R 1 or to R 2", "K - R 1"),
    ("If ...B x Kt; Q - B 3", "If 1...B x Kt; 2 Q - B 3"),
    ("B x B, best, R x R", "B x B, R x R"),
    ("(page 81)", "(Example 52)"),
    ("shown on page 122", "shown in the first diagram of this example"),
    ("but if instead 3... K - B 6; then 4", "but if instead @3... K - B 6; then @4"),
    ("continue: 3...K - Kt 2", "continue: @3...K - Kt 2"),
    ("proceed thus: 1 P - K 3", "proceed thus: @1 P - K 3"),
    ("line for the B); B x Kt", "line for the B); 1...B x Kt"),
    ("preventing 5...B", "preventing ~5...B"),
    ("Q x B, 1... B - K 3", "Q x B; ~1... B - K 3"),
    ("3...K - R 2; 4 Q - Q 4", "~3...K - R 2; 4 Q - Q 4"),
    ("(a) 2. P - B 7", "(a) ~2. P - B 7"),
    ("2. R - Kt 7 !       K - B 5", "2. R - Kt 7 !       K - Q B 5"),
    ("R (Kt) - K B 1", "R (Kt 1) - K B 1"),
    ("win by 1 P - B 5. Black's", "win by ~1 P - B 5. Black's"),
    ("by 1 P - Kt 5, because", "by ~1 P - Kt 5, because"),
    ("playing 1 P - B 6, because", "playing ~1 P - B 6, because"),
    ("but 1...K - Kt 1, and if", "but ~1...K - Kt 1, and if"),
    ("best move was P - Q Kt 3, when would follow Kt x B; 3 Q x Kt,\nR - R 6", "best move was ~2 P - Q Kt 3, Kt x B; 3 Q x Kt, R - R 6"),
    ("B - Kt 3 has some points in its favour in this position, the most important\nbeing the possibility of advancing the King's Pawn immediately after\n8. ... K Kt", "~8 B - Kt 3, K Kt"),
    ("9 B x B, Q x B.\n", "9 B x B, Q x B; has some points in its favour in this position, the most important being the possibility of advancing the King's Pawn immediately after it.\n"),
    ("5 R - Q 4! R x R? 6 P", "5 R - Q 4! R x R; 6 P"),
]
# Diagrams that open a position of their own in the middle of an example.
PERSON = r"(?:(?:Mr|Dr|[A-Z])\. ?)*[^.]+"
SPLIT = {28, 29, 33, 80, 81, 91, 92, 94}
START = {"Example 22": 21, "Example 34": 38, "Example 35": 39}
# In one example the same position is looked at again with Black to move.
AGAIN = "Now if it had been Black's move"


def blocks(text):
    figure = 0
    for block in re.split(r"\n\s*\n", text):
        while "[Illustration" in block:
            before, _, rest = block.partition("[Illustration")
            if before.strip():
                yield "text", before
            figure += 1
            yield "fig", figure
            block = rest.partition("]")[2]
        table = re.sub(r"/\*|\*/", "    ", block)
        if not block.strip() or re.fullmatch(r"[\s*]+", block):
            continue
        if re.match(r"\s{4,}\d+\.|\s*\([ab]\)\s+\d+\.", table):
            yield "table", " | ".join(table.strip("\n").split("\n"))
        else:
            yield "text", table


def entries(text):
    chapter, section, current = "I. First principles: endings, middle-game and openings", "", None
    out = []

    def begin(title, words=None):
        nonlocal current
        current = {"title": title, "chapter": chapter, "section": section, "blocks": []}
        out.append(current)
        if words and words.strip():
            current["blocks"].append(("text", words.strip()))

    listed = list(blocks(text))
    pending = None
    for index, (kind, body) in enumerate(listed):
        if kind == "fig":
            following = listed[index + 1] if index + 1 < len(listed) else ("", "")
            if following[0] == "text" and re.match(r"\s*EXAMPLE", following[1]) and body not in START.values():
                pending = body
            elif body in SPLIT:
                base = re.sub(r", position \d$", "", current["title"])
                number = sum(1 for e in out if e["title"].startswith(base) and e["section"] == section) + 1
                begin(f"{base}, position {number}")
                current["fig"] = body
            else:
                current["blocks"].append((kind, body))
                if "fig" not in current and not any(k == "table" for k, _ in current["blocks"]) and current["title"] != "Moves":
                    current["fig"] = body
            continue
        flat = " ".join(body.split())
        heading = re.match(r"(\d+)\. ((?:[A-Z\"_][^a-z]{3,}).*)$", flat) if kind == "text" else None
        if re.match(r"CHAPTER ", flat):
            chapter = flat[8:]
            continue
        if kind == "text" and chapter in ("II", "III", "IV", "V", "VI") and flat.isupper():
            chapter = f"{chapter}. {sentence(flat)}"
            section = f"Chapter {chapter}"
            begin("Introduction")
            continue
        if flat in ("PART II", "FIRST PRINCIPLES: ENDINGS, MIDDLE-GAME AND OPENINGS"):
            if flat != "PART II":
                section = "Chapter I. First principles"
                begin("Introduction")
            continue
        if heading and not re.match(r"\d+\. [PKQRBO] ?[-x]", flat):
            section = f"{heading.group(1)}. {sentence(heading.group(2))}"
            begin("Introduction")
            continue
        example = re.match(r"EXAMPLE (\d+)\.\s*(?:--)?(.*)$", flat)
        game = re.match(r"GAME (\d+)\. (.*)$", flat)
        if example:
            begin(f"Example {example.group(1)}", example.group(2))
            if pending:
                current["fig"], pending = pending, None
            continue
        if game:
            section = "Part II. Fourteen games"
            begin(f"Game {game.group(1)}")
            current["opening"] = sentence(game.group(2))
            continue
        if AGAIN in flat:
            before, _, after = flat.partition(AGAIN)
            current["blocks"].append((kind, before))
            again = current.get("fig")
            begin(current["title"] + ", position 2", AGAIN + after)
            current["fig"] = again
            continue
        current["blocks"].append((kind, body if kind == "table" else flat))
    return [e for e in out if e["blocks"] or "fig" in e]


# Squares named in sentences that do not say whose side they are counted from.
# These were read against the board by hand, in the order they appear. "-"
# leaves the old name where even the board does not settle it.
SQUARES = {
    "Example 1": "d8 d8",
    "Example 2": "e5",
    "Example 3": "h6 g6 f7 f8 h6 g6 g8 h5 a4 e1 d8",
    "Example 6": "e8",
    "Example 17": "c4",
    "Example 23": "h2 h3 h1 g1",
    "Example 27": "f3",
    "Example 28": "f3 g3",
    "Example 39": "a1 h8 a8 a1 h8 a1",
    "Example 41": "b8 a6 c8",
    "Example 52": "c4 d5 h5",
    "Example 54": "g4 h4 g3 e3 g1 g2 h1",
    "Example 55": "d6 d6 c5 d1 d1 g4 d7 f7 c5",
    "Example 56": "b3",
    "Example 57": "f4 f5 a6 b4 c3",
    "Example 59, position 3": "h8",
    "Example 60": "g2 c5 d7",
    "Example 62": "c5 c4 a6",
    "Example 65, position 2": "c5",
    "Example 66": "g3",
    "Example 67": "d5 b6 e5 c5 c8",
    "Game 3": "d6 c5",
    "Game 4": "- - d6 d2 e4 c4 -",
    "Game 5": "d5 c3 e5 - g3 e6 f8 g6 f4",
    "Game 6": "d5 c6 d7 e2 f1 g4 h1",
    "Game 8": "- - h3 h3",
    "Game 9": "d3 a6 b7 d4 - d4 c5 f4 g7",
    "Game 11": "b5",
    "Game 12": "f4 e5",
    "Game 13": "g7 g7 f6 - - - d5",
    "Game 14": "d2 h2",
}


def sentence(text):
    text = text.replace("_", "").strip().rstrip(".")
    low = text[:1] + text[1:].lower()
    low = low.replace('"', "'")
    for wrong, right in (("queen's gambit", "Queen's Gambit"), ("ruy lopez", "Ruy Lopez"), ("Ruy lopez", "Ruy Lopez"), ("Queen's gambit", "Queen's Gambit"), ("en masse", "en masse")):
        low = low.replace(wrong, right)
    return low


def headless(text):
    """A remark without the heading that is already in the tags."""
    text = re.sub(rf"White: {PERSON}\. Black: {PERSON}(?:\.|$)\s*", "", text)
    text = re.sub(r"^\([^()]*\d{4}\)\.?\s*$", "", text)
    return re.sub(r"^(?:Played at|From) the [^.]+\d{4}\.\s*\([A-Z][\w' ]+\.\)\s*", "", text)


def start(entry):
    """The ply of the first numbered move that is not a remark."""
    for kind, body in entry["blocks"]:
        if kind in ("table", "text"):
            for what, value in scan(body):
                if what == "run" and value[0].ply is not None:
                    return value[0].ply
    return 0


def differences(a, b):
    grow = lambda text: "".join("." * int(c) if c.isdigit() else c for c in text.replace("/", ""))
    return [i for i, (x, y) in enumerate(zip(grow(a), grow(b))) if x != y]


def main():
    text = Path(sys.argv[1]).read_text(encoding="utf-8-sig")
    text = text[text.index("FIRST PRINCIPLES: ENDINGS, MIDDLE-GAME") : text.index("End of Project Gutenberg's")]
    cut = text.index("\n[1] The value of the initiative")
    text = re.sub(r"\{\d+\} ?", "", text[:cut])
    for before, after in CHANGES:
        spaced = re.sub(r"(?:\\ |\\\n|\n)+", lambda _: r"\s+", re.escape(before))
        text, times = re.subn(spaced, lambda _: after, text)
        if not times:
            print("a change was not used:", before)
    diagrams = dict((int(line.split()[0]), line.split()[1]) for line in Path(sys.argv[2]).read_text().split("\n") if line.strip())
    out, bad, log, kept, said, plies, all_moves = [], [], [], [], 0, 0, 0
    checked = []
    for entry in entries(text):
        figure = entry.get("fig") or START.get(entry["title"])
        ply = start(entry)
        tags = {"Event": BOOK, "Chapter": entry["chapter"], "Section": entry["section"], "Title": entry["title"]}
        head = " ".join(b for k, b in entry["blocks"][:4] if k == "text")
        players = next(
            (m for k, b in entry["blocks"][:4] if k == "text" and (m := re.search(rf"White: ({PERSON})\. Black: ({PERSON})(?:\.|$)", b))),
            None,
        )
        if players:
            tags["White"], tags["Black"] = players.group(1), players.group(2)
            year = re.search(r"\b(19\d\d)\b", head)
            place = re.search(r"\(([^()]*\d{4})\)|(?:Played at|From) the (.+?, \d{4})", head)
            if place:
                tags["Event"] = place.group(1) or place.group(2)
            if year:
                tags["Date"] = f"{year.group(1)}.??.??"
            opening = entry.get("opening") or (re.search(r"\(([A-Z][\w' ]+)\.\)", head) or [None, None])[1]
            if opening:
                tags["Opening"] = opening
            entry["blocks"] = [(k, headless(b) if k == "text" else b) for k, b in entry["blocks"]]
        fen = None
        if figure:
            castling = "KQkq" if figure in (19, 20) else "-"
            fen = f"{diagrams[figure]} {'b' if ply % 2 else 'w'} {castling} - 0 {ply // 2 + 1}"
        elif not any(k == "table" for k, _ in entry["blocks"]) and not re.match("Game", entry["title"]):
            fen = "-"
        work = Entry(entry["title"], fen, ply if figure else 0, tags)

        work.squares = SQUARES.get(entry["title"], "").split()

        def compare(at, number, first=figure):
            if number == first:
                return
            wrong = differences(diagrams[number], at.main.positions[-1].placement())
            (checked if len(wrong) <= 2 else log).append(f"{at.title}: diagram {number} differs at {wrong}")

        try:
            work.build(entry["blocks"], compare)
        except Trouble as trouble:
            bad.append(str(trouble))
            continue
        if work.fen == "-":
            work.fen = None
        result = "*"
        given_up = any(k == "table" and re.search(r"Resigns\.?\W*$", b) for k, b in entry["blocks"])
        told = re.search(r"\b(White|Black) resign(?:s|ed)\b", " ".join(b for k, b in entry["blocks"][-3:] if k != "fig"))
        if told and players:
            result = "0-1" if told.group(1) == "White" else "1-0"
        elif work.main and given_up:
            result = "1-0" if work.main.end % 2 else "0-1"
        if result != "*":
            tidy(work.main)
        out.append(pgn(work, result))
        if players:
            print("  ", tags["White"], "-", tags["Black"], result, tags["Event"])
        log += work.log
        kept += work.kept
        said += work.said
        if work.main:
            plies += work.main.end - work.first
            all_moves += count(work.main)
    Path(sys.argv[3]).write_text("\n".join(out), encoding="utf-8")
    print(f"{len(out)} entries, {plies} moves played, {all_moves} with variations, {said} mentions rewritten, {len(kept)} left as printed, {len(checked)} diagrams agree")
    print("LEFT OUT", *bad, sep="\n  ")
    print("NOTES", *log, sep="\n  ")
    if "-v" in sys.argv:
        print("KEPT", *kept, sep="\n  ")


main()

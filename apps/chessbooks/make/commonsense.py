"""Makes assets/common-sense.pgn from common-sense.txt.

    python3 -I make/commonsense.py make/common-sense.txt assets/common-sense.pgn

`common-sense.txt` is the lecturer's own text, corrected by eye from a machine
reading of the 1910 printing. A line that starts with four spaces holds moves
of the game, "#" starts a game and "@section" names the lecture.
"""

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from convert import Entry, Trouble, count, pgn, tidy  # noqa: E402


def main():
    out, section, plies, every, reached = [], "", 0, 0, None
    for part in re.split(r"(?m)^# ", Path(sys.argv[1]).read_text(encoding="utf-8"))[1:]:
        head, *lines = part.rstrip().split("\n")
        title, white, black, event, result = ([cell.strip() for cell in head.split("|")] + [""] * 5)[:5]
        blocks, named, fen, first = [], [], None, 0
        for line in lines:
            if line.startswith("@section "):
                section = line[9:]
            elif line.startswith("@squares "):
                named = line[9:].split()
            elif line.startswith("@fen "):
                fen = line[5:]
                first = int(fen.split()[1] == "b")
            elif line.startswith("@carry "):
                # The lecture leaves out moves that did not change the position.
                first = 2 * int(line[7:]) - 2
                fen = f"{reached.placement()} w - - 0 {line[7:]}"
            elif line.strip():
                blocks.append(("table" if line.startswith("    ") else "text", line))
        tags = {"Event": event or "Common Sense in Chess", "Section": section, "Title": title}
        if white:
            tags["White"], tags["Black"] = white, black
        year = re.search(r"\d{4}", event)
        if year:
            tags["Date"] = f"{year.group(0)}.??.??"
        work = Entry(title, fen, first, tags)
        work.squares = named
        try:
            work.build(blocks)
        except Trouble as trouble:
            print("LEFT OUT", trouble)
            continue
        reached = mate = work.main.positions[-1]
        if mate.check() and not mate.legal():
            result = "0-1" if mate.white else "1-0"
        if result:
            tidy(work.main)
        out.append(pgn(work, result or "*"))
        plies += work.main.end - first
        every += count(work.main)
        for note in work.log + work.kept:
            print("  ", note)
    Path(sys.argv[2]).write_text("\n".join(out), encoding="utf-8")
    print(f"{len(out)} games, {plies} moves played, {every} with variations")


main()

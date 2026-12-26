"""Builds assets/puzzles.txt, the grids the app ships, from make/lists.txt.

Usage: python3 make/generate.py

Every square is used. The words go in first, crossing each other until the
squares they leave free are exactly as many as the letters of the puzzle's
sentence, and the sentence then fills those squares from left to right and top
to bottom. No square holds a letter that is only there to fill it.

The result is the same every time for the same lists.
"""

import collections
import multiprocessing
import pathlib
import random
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from lists import HERE, SIDE, letters, read  # noqa: E402

# East, south-east, south and on round the compass, as the app numbers them.
STEPS = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)]
FEWEST = 9
# Four columns of four under the grid, which is what the page has room for.
MOST = 16
# How many whole fillings are compared before the best is kept, and how many
# tries are allowed to find them.
KEPT = 30
TRIES = 4000
# Never to be spelt by accident where words and the sentence meet.
REFUSED = (
    "ARSE COCK CRAP CUNT DAGO DICK DYKE FAGS FUCK GOOK KIKE KNOB NAZI NIGGA "
    "NIGGER PAKI PISS POOF PORN PRICK PUSSY RAPE RAPED SHAG SHIT SLUT SPIC "
    "TITS TWAT WANK WHORE WOG COON SPAZ"
).split()


def run(start, step, length):
    column, row = start
    return [(column + i * step[0], row + i * step[1]) for i in range(length)]


def inside(cells):
    return all(0 <= c < SIDE and 0 <= r < SIDE for c, r in (cells[0], cells[-1]))


def spots(word):
    """Every way the word can lie in an empty grid."""
    return [
        (cells, way)
        for way, step in enumerate(STEPS)
        for row in range(SIDE)
        for column in range(SIDE)
        for cells in [run((column, row), step, len(word))]
        if inside(cells)
    ]


def occurrences(grid, word):
    count = 0
    for cells, _ in spots(word):
        count += all(grid[r][c] == letter for (c, r), letter in zip(cells, word))
    return count


def attempt(chance, words, room, everywhere):
    """One random filling that covers exactly `room` squares, or None."""
    held, used, placed, covered = {}, collections.Counter(), [], 0
    # How fond this try is of crossings. Few words for the room need them kept
    # apart, and many need them crowded, so it differs from try to try.
    crossing = chance.uniform(-1, 3)
    order = words[:]
    chance.shuffle(order)
    # Long words first: they are the ones that run out of places to go.
    order.sort(key=lambda w: -len(w) + chance.random() * 4)
    for word in order:
        left = room - covered
        if left == 0 or len(placed) == MOST:
            break
        choices = []
        for cells, way in everywhere[word]:
            fresh = 0
            for cell, letter in zip(cells, word):
                there = held.get(cell)
                if there is None:
                    fresh += 1
                elif there[0] != letter:
                    break
            else:
                if fresh > left or fresh == 0:
                    continue
                # Two words share one square at most, so neither can lie along
                # the other and be found twice over.
                sharing = collections.Counter(
                    owner for cell in cells if cell in held for owner in held[cell][1]
                )
                if sharing and max(sharing.values()) > 1:
                    continue
                crossings = len(word) - fresh
                weight = crossings * crossing - used[way] * 1.5 + chance.random() * 3
                choices.append((weight, cells, way, fresh))
        if not choices:
            continue
        _, cells, way, fresh = max(choices, key=lambda choice: choice[0])
        for cell, letter in zip(cells, word):
            held.setdefault(cell, (letter, []))[1].append(word)
        used[way] += 1
        covered += fresh
        placed.append((word, cells[0], way))
    return (held, placed, used) if covered == room else None


def build(puzzle):
    names = {letters(word): word for word in puzzle["words"]}
    message = letters(puzzle["left"])
    # A word standing inside another, or inside the sentence, would be there
    # to find twice, so it stays out of the grid.
    words = [
        word
        for word in names
        if not any(
            word in text or word[::-1] in text
            for text in [message, *(other for other in names if other != word)]
        )
    ]
    room = SIDE * SIDE - len(message)
    everywhere = {word: spots(word) for word in words}
    chance = random.Random(puzzle["id"])
    best, whole = None, 0
    for _ in range(TRIES):
        if whole == KEPT:
            break
        made = attempt(chance, words, room, everywhere)
        if not made or len(made[1]) < FEWEST or len(made[2]) < 6:
            continue
        whole += 1
        held, placed, used = made
        score = len(placed) * 2 + len(used) - max(used.values()) * 1.5
        if best and score <= best[0]:
            continue
        spare = iter(message)
        grid = [
            [held[(c, r)][0] if (c, r) in held else next(spare) for c in range(SIDE)]
            for r in range(SIDE)
        ]
        if any(occurrences(grid, word) != 1 for word, _, _ in placed):
            continue
        # A listed word the filling left out must not be there by chance.
        inside_grid = {word for word, _, _ in placed}
        if any(occurrences(grid, word) for word in words if word not in inside_grid):
            continue
        if any(
            occurrences(grid, bad)
            and not any(bad in word or bad[::-1] in word for word in inside_grid)
            for bad in REFUSED
        ):
            continue
        best = (score, grid, placed)
    if not best:
        return None
    _, grid, placed = best
    placed.sort(key=lambda entry: names[entry[0]].casefold())
    return grid, [(names[word], start, way) for word, start, way in placed]


def main():
    lines = [
        "# Made by make/generate.py from make/lists.txt. Do not edit by hand.",
        "# = id, title, section; > the sentence the unused letters spell;",
        "# @ where it was checked; + the grid, row after row; - word, column, row, way.",
    ]
    counts, failed = [], []
    puzzles = read()
    with multiprocessing.Pool() as pool:
        for puzzle, made in zip(puzzles, pool.imap(build, puzzles)):
            if made is None:
                failed.append(puzzle["id"])
                print(puzzle["id"], "cannot be filled", flush=True)
                continue
            grid, placed = made
            counts.append(len(placed))
            lines.append(f"={puzzle['id']}|{puzzle['title']}|{puzzle['section']}")
            lines.append(f">{puzzle['left']}")
            lines.append(f"@{puzzle['fact']}")
            lines.append("+" + "".join("".join(row) for row in grid))
            lines.extend(f"-{word}|{c}|{r}|{way}" for word, (c, r), way in placed)
            print(puzzle["id"], len(placed), flush=True)
    if failed:
        raise SystemExit(f"Nothing written. Change these lists: {', '.join(failed)}")
    out = HERE.parent / "assets" / "puzzles.txt"
    out.write_text("\n".join(lines) + "\n", "utf-8")
    print(f"{len(counts)} puzzles, {min(counts)} to {max(counts)} words, {out.stat().st_size} bytes")


if __name__ == "__main__":
    main()

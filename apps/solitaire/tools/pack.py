"""Writes assets/deals.txt and assets/solved.txt from what solve.mjs printed.

    python3 pack.py DIRECTORY

DIRECTORY holds the solver's output, one or more files for each game:

    klondike*.txt spider1*.txt spider2*.txt spider4*.txt    the won deals
    freecell*.txt freecell*.err                             and the others too

Klondike and Spider have no old numbering to keep, so their deals are simply
the won seeds in order. FreeCell deals keep the numbers they have always had,
so the list is the last number tried and the few before it that were not won.
"""
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent.parent
NAMES = {
    "klondike": "klondike-three",
    "spider1": "spider-one",
    "spider2": "spider-two",
    "spider4": "spider-four",
}
LISTS = {
    "klondike": "klondike",
    "spider1": "spider-one",
    "spider2": "spider-two",
    "spider4": "spider-four",
}
# Enough to show that the app's rules and the solver's are the same rules.
KEPT = 5


def won(source, game):
    deals = {}
    for path in source.glob(f"{game}*.txt"):
        for line in path.read_text().splitlines():
            seed, _, moves = line.partition(" ")
            # A run that was stopped can leave half a line, which has no sound
            # number of characters or ends early; the app's own test plays the
            # kept ones, and a seed alone is right whatever follows it.
            if moves and len(moves) % 3 == 0:
                deals[int(seed)] = moves
    return deals


def main():
    source = pathlib.Path(sys.argv[1])
    lists = ["# Made by tools/pack.py. See tools/solve.mjs for what the numbers mean."]
    solved = ["# Won games for the tests: the game, the deal number and the moves."]

    free = won(source, "freecell")
    lost = {
        int(line.split()[0])
        for path in source.glob("freecell*.err")
        for line in path.read_text().splitlines()
        if line.endswith("not solved")
    } - free.keys()
    last = 0
    while last + 1 in free or last + 1 in lost:
        last += 1
    while last not in free:
        last -= 1
    out = sorted(seed for seed in lost if seed < last)
    lists.append("freecell: " + " ".join(map(str, [last, *out])))
    solved += [f"freecell {n} {free[n]}" for n in sorted(free)[:KEPT]]
    print(f"freecell: 1 to {last}, {len(out)} left out")

    for game, name in LISTS.items():
        deals = won(source, game)
        seeds = sorted(deals)
        steps = [b - a for a, b in zip([0, *seeds], seeds)]
        lists.append(f"{name}: " + " ".join(map(str, steps)))
        solved += [f"{NAMES[game]} {i + 1} {deals[s]}" for i, s in enumerate(seeds[:KEPT])]
        print(f"{name}: {len(seeds)}")

    (HERE / "assets").mkdir(exist_ok=True)
    (HERE / "assets/deals.txt").write_text("\n".join(lists) + "\n")
    (HERE / "assets/solved.txt").write_text("\n".join(solved) + "\n")


if __name__ == "__main__":
    main()

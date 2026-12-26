#!/usr/bin/env python3
"""Makes and checks the bundled Killer Sudoku puzzles.

Each puzzle starts from a full grid filled at random. The grid is divided into
cages at random, most of them the same when the page is turned round or
mirrored, the way a printed puzzle is set out. No digit repeats inside a cage
and none stands alone, so a puzzle gives nothing away but its sums.

A solver that only knows the named steps below then works the puzzle from an
empty grid. A puzzle it cannot finish is thrown away, so nothing in the set
needs a guess. The grade is the hardest step it was stuck without:

Easy     one digit left in a square, one place left for a digit, the ways a
         cage can make its sum, and a row, column or box that adds up to 45
         with one square left over.
Medium   a digit a cage must hold, a digit held to one line of a box, pairs,
         and two or three rows or columns, or two boxes, taken together with
         one square left over.
Hard     two or three squares left over from 45, one house at a time or
         several, triples, and one digit held to the same two columns in two
         rows.

The app carries the same steps in the same order in src/killer/steps.rs, and
its tests grade every puzzle again. A separate search that knows no steps
counts the solutions of each puzzle, stopping at two.

    python3 apps/sudoku/tools/generate_killer.py           # rebuild the set
    python3 apps/sudoku/tools/generate_killer.py --check   # verify, change nothing

Standard library only, with fixed seeds, so the same file comes out each time.
"""

import argparse
import random
import sys
from concurrent.futures import ProcessPoolExecutor
from functools import lru_cache
from itertools import combinations
from pathlib import Path

ASSET = Path(__file__).resolve().parents[1] / "assets" / "killer.txt"
GRADES = ["easy", "medium", "hard"]
EACH = 40
NAMES = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
FULL = 0x1FF
BITS = [bin(m).count("1") for m in range(512)]
DIGITS = [tuple(d for d in range(1, 10) if m >> (d - 1) & 1) for m in range(512)]

ROWS = [[r * 9 + c for c in range(9)] for r in range(9)]
COLUMNS = [[r * 9 + c for r in range(9)] for c in range(9)]
BOXES = [[(b // 3 * 3 + i // 3) * 9 + b % 3 * 3 + i % 3 for i in range(9)] for b in range(9)]
HOUSES = ROWS + COLUMNS + BOXES
OF = [(c // 9, 9 + c % 9, 18 + c // 27 * 3 + c % 9 // 3) for c in range(81)]
SEES = [sorted({x for h in OF[c] for x in HOUSES[h]} - {c}) for c in range(81)]


def groups():
    """The sets of houses that add up to a multiple of 45, one house first."""
    out = [(1, (h,)) for h in range(27)]
    for start in (0, 9):
        for count in (2, 3):
            out += [(count, tuple(range(start + i, start + i + count))) for i in range(10 - count)]
    out += [(2, (18 + b, 19 + b)) for b in range(9) if b % 3 < 2]
    out += [(2, (18 + b, 21 + b)) for b in range(6)]
    return out


GROUPS = groups()


@lru_cache(maxsize=400_000)
def fillings(masks, total):
    """What each square of a cage can still hold, and the digits every way uses.

    `masks` are the digits left in each square. Digits do not repeat.
    """
    allowed = [0] * len(masks)
    shared = FULL
    picked = [0] * len(masks)

    def place(at, used, left):
        nonlocal shared
        if at == len(masks):
            if left == 0:
                shared &= used
                for k, bit in enumerate(picked):
                    allowed[k] |= bit
            return
        rest = len(masks) - at - 1
        for d in DIGITS[masks[at] & ~used]:
            after = left - d
            if after < rest * (rest + 1) // 2 or after > rest * 9 - rest * (rest - 1) // 2:
                continue
            picked[at] = 1 << (d - 1)
            place(at + 1, used | picked[at], after)

    place(0, 0, total)
    return tuple(allowed), shared if any(allowed) else 0


@lru_cache(maxsize=200_000)
def loose(masks, total):
    """The same for squares that may hold equal digits."""
    allowed = [0] * len(masks)

    def place(at, left, picked):
        if at == len(masks):
            if left == 0:
                for k, d in enumerate(picked):
                    allowed[k] |= 1 << (d - 1)
            return
        for d in DIGITS[masks[at]]:
            if left - d >= 0:
                place(at + 1, left - d, picked + (d,))

    place(0, total, ())
    return tuple(allowed)


class Solver:
    """Works a puzzle by named steps, always taking the easiest one there is."""

    def __init__(self, cages, sums):
        self.cages = cages
        self.sums = sums
        self.cage_of = [0] * 81
        for k, cells in enumerate(cages):
            for c in cells:
                self.cage_of[c] = k
        self.sees = [sorted(set(SEES[c]) | set(cages[self.cage_of[c]]) - {c}) for c in range(81)]
        self.mask = [FULL] * 81
        self.grid = [0] * 81
        self.broken = False
        self.log = []

    def place(self, c, d):
        bit = 1 << (d - 1)
        if not self.mask[c] & bit:
            self.broken = True
            return
        self.grid[c] = d
        self.mask[c] = bit
        for x in self.sees[c]:
            self.mask[x] &= ~bit
            if not self.mask[x]:
                self.broken = True

    def strike(self, cells, bits):
        changed = False
        for c in cells:
            if self.mask[c] & bits:
                self.mask[c] &= ~bits
                changed = True
                if not self.mask[c]:
                    self.broken = True
        return changed

    def keep(self, cells, allowed):
        changed = False
        for c, bits in zip(cells, allowed):
            changed |= self.strike([c], FULL & ~bits)
        return changed

    def one_digit(self):
        for c in range(81):
            if not self.grid[c] and BITS[self.mask[c]] == 1:
                self.place(c, DIGITS[self.mask[c]][0])
                return True
        return False

    def one_place(self):
        for house in HOUSES:
            for d in range(1, 10):
                bit = 1 << (d - 1)
                at = [c for c in house if self.mask[c] & bit]
                if not at:
                    self.broken = True
                    return False
                if len(at) == 1 and not self.grid[at[0]]:
                    self.place(at[0], d)
                    return True
        return False

    def over(self, houses):
        """What a group of houses leaves over: the squares and their sum.

        First the squares inside it that belong to cages sticking out, then the
        squares outside it that its cages reach. Squares already filled are
        taken off the sum.
        """
        inside = set()
        for h in houses:
            inside.update(HOUSES[h])
        total = 45 * len(houses)
        within = touching = 0
        innies, outies = [], []
        for cells, amount in zip(self.cages, self.sums):
            here = [c for c in cells if c in inside]
            if not here:
                continue
            touching += amount
            if len(here) == len(cells):
                within += amount
            else:
                innies += here
                outies += [c for c in cells if c not in inside]
        out = []
        for cells, amount in ((innies, total - within), (outies, touching - total)):
            left = sorted(c for c in cells if not self.grid[c])
            out.append((left, amount - sum(self.grid[c] for c in cells)))
        return out

    def forty_five(self, count, single):
        for size, houses in GROUPS:
            if (size == 1) != single:
                continue
            for cells, amount in self.over(houses):
                if len(cells) == 1 and count == 1:
                    if not 1 <= amount <= 9:
                        self.broken = True
                        return False
                    self.place(cells[0], amount)
                    return True
                if count == 2 and 2 <= len(cells) <= 3:
                    masks = tuple(self.mask[c] for c in cells)
                    together = all(b in self.sees[a] for a, b in combinations(cells, 2))
                    allowed = fillings(masks, amount)[0] if together else loose(masks, amount)
                    if self.keep(cells, allowed):
                        return True
        return False

    def cage_sum(self):
        for cells, amount in zip(self.cages, self.sums):
            if self.keep(cells, fillings(tuple(self.mask[c] for c in cells), amount)[0]):
                return True
        return False

    def cage_digit(self):
        for cells, amount in zip(self.cages, self.sums):
            shared = fillings(tuple(self.mask[c] for c in cells), amount)[1]
            for d in DIGITS[shared]:
                bit = 1 << (d - 1)
                at = [c for c in cells if self.mask[c] & bit]
                if not at:
                    self.broken = True
                    return False
                for h in OF[at[0]]:
                    if all(h in OF[c] for c in at):
                        if self.strike([c for c in HOUSES[h] if c not in cells], bit):
                            return True
        return False

    def one_line(self):
        for h, house in enumerate(HOUSES):
            for d in range(1, 10):
                bit = 1 << (d - 1)
                at = [c for c in house if self.mask[c] & bit]
                if not 2 <= len(at) <= 3:
                    continue
                for other in OF[at[0]]:
                    if other != h and all(other in OF[c] for c in at):
                        if self.strike([c for c in HOUSES[other] if c not in house], bit):
                            return True
        return False

    def together(self, size):
        """`size` squares of a house that hold only `size` digits, or the
        `size` digits that fit only `size` squares."""
        for house in HOUSES:
            open_cells = [c for c in house if not self.grid[c]]
            if len(open_cells) <= size:
                continue
            for cells in combinations(open_cells, size):
                bits = 0
                for c in cells:
                    bits |= self.mask[c]
                if BITS[bits] == size:
                    if self.strike([c for c in open_cells if c not in cells], bits):
                        return True
            digits = [d for d in range(1, 10) if any(self.mask[c] >> (d - 1) & 1 for c in open_cells)]
            for chosen in combinations(digits, size):
                bits = sum(1 << (d - 1) for d in chosen)
                cells = [c for c in open_cells if self.mask[c] & bits]
                if len(cells) == size and self.strike(cells, FULL & ~bits):
                    return True
        return False

    def two_lines(self):
        for first, second in ((ROWS, COLUMNS), (COLUMNS, ROWS)):
            for d in range(1, 10):
                bit = 1 << (d - 1)
                places = [tuple(i for i, c in enumerate(line) if self.mask[c] & bit) for line in first]
                for a, b in combinations(range(9), 2):
                    if len(places[a]) == 2 and places[a] == places[b]:
                        keep = {first[a][i] for i in places[a]} | {first[b][i] for i in places[a]}
                        if self.strike([c for i in places[a] for c in second[i] if c not in keep], bit):
                            return True
        return False

    def steps(self):
        return [
            ("one-digit", 0, self.one_digit),
            ("one-place", 0, self.one_place),
            ("cage-sum", 0, self.cage_sum),
            ("forty-five", 0, lambda: self.forty_five(1, True)),
            ("cage-digit", 1, self.cage_digit),
            ("one-line", 1, self.one_line),
            ("pair", 1, lambda: self.together(2)),
            ("forty-five-wide", 1, lambda: self.forty_five(1, False)),
            ("forty-five-left", 2, lambda: self.forty_five(2, True)),
            ("triple", 2, lambda: self.together(3)),
            ("two-lines", 2, self.two_lines),
            ("forty-five-wide-left", 2, lambda: self.forty_five(2, False)),
        ]

    def run(self):
        """Solves by steps, logging each one. Returns the grade, or None when
        the steps run out."""
        steps = self.steps()
        while not all(self.grid):
            for name, level, step in steps:
                if step():
                    self.log.append((level, name))
                    break
                if self.broken:
                    return None
            else:
                return None
            if self.broken:
                return None
        return max(level for level, _ in self.log)


@lru_cache(maxsize=1 << 18)
def makes(masks, total):
    """What each square of a cage holds in some way of making its sum."""
    if len(masks) == 1:
        return (masks[0] & (1 << total - 1),) if 1 <= total <= 9 else (0,)
    allowed = [0] * len(masks)
    for digit in range(1, 10):
        bit = 1 << digit - 1
        if masks[0] & bit and digit < total:
            rest = makes(tuple(mask & ~bit for mask in masks[1:]), total - digit)
            if rest[0]:
                allowed[0] |= bit
                for i, mask in enumerate(rest, 1):
                    allowed[i] |= mask
    return tuple(allowed)


def solutions(cages, sums, limit=2):
    """Counts solutions by search alone, sharing nothing with the steps.

    Between guesses it settles what follows at once from single squares and
    single cages. Without that, a board with no digit given can keep the search
    busy for hours.
    """
    found = []

    def settle(masks):
        """Narrows the squares in place, returning False on a contradiction."""
        while True:
            before = masks[:]
            for c in range(81):
                if BITS[masks[c]] == 1:
                    for h in OF[c]:
                        for other in HOUSES[h]:
                            if other != c:
                                masks[other] &= ~masks[c]
            for house in HOUSES:
                once = twice = 0
                for c in house:
                    twice |= once & masks[c]
                    once |= masks[c]
                if once != 511:
                    return False
                for c in house:
                    if masks[c] & ~twice:
                        masks[c] &= ~twice
            for cells, total in zip(cages, sums):
                for c, mask in zip(cells, makes(tuple(masks[c] for c in cells), total)):
                    masks[c] &= mask
            if not all(masks):
                return False
            if masks == before:
                return True

    def search(masks):
        if not settle(masks):
            return
        open_cells = [c for c in range(81) if BITS[masks[c]] > 1]
        if not open_cells:
            found.append([DIGITS[mask][0] for mask in masks])
            return
        best = min(open_cells, key=lambda c: BITS[masks[c]])
        for digit in DIGITS[masks[best]]:
            trial = masks[:]
            trial[best] = 1 << digit - 1
            search(trial)
            if len(found) >= limit:
                return

    search([511] * 81)
    return found


def full_grid(rng):
    grid = [0] * 81

    def fill():
        best, options = None, None
        for c in range(81):
            if not grid[c]:
                now = [d for d in range(1, 10) if all(grid[x] != d for x in SEES[c])]
                if best is None or len(now) < len(options):
                    best, options = c, now
        if best is None:
            return True
        rng.shuffle(options)
        for d in options:
            grid[best] = d
            if fill():
                return True
        grid[best] = 0
        return False

    fill()
    return grid


TURNS = [
    lambda r, c: (r, c), lambda r, c: (8 - r, 8 - c), lambda r, c: (r, 8 - c), lambda r, c: (8 - r, c),
    lambda r, c: (c, r), lambda r, c: (8 - c, 8 - r), lambda r, c: (c, 8 - r), lambda r, c: (8 - c, r),
]
TURNED = [[turn(c // 9, c % 9)[0] * 9 + turn(c // 9, c % 9)[1] for c in range(81)] for turn in TURNS]
BESIDE = [[x for x in SEES[c] if abs(x // 9 - c // 9) + abs(x % 9 - c % 9) == 1] for c in range(81)]


def divide(rng, grid):
    """Divides the grid into cages, or returns None when it leaves a square alone."""
    image = TURNED[rng.choice([1, 1, 1, 2, 3, 4, 5, 0, 0])]
    weights = rng.choice([(6, 3, 1, 0), (4, 4, 2, 0), (3, 4, 2, 1), (5, 2, 2, 1)])
    cage = [-1] * 81
    cages = []
    order = list(range(81))
    rng.shuffle(order)
    order.sort(key=lambda c: image[c] != c)
    for seed in order:
        if cage[seed] >= 0:
            continue
        size = rng.choices((2, 3, 4, 5), weights)[0]
        own = image[seed] == seed
        cells = [seed]
        while len(cells) < size:
            near = []
            for c in cells:
                for n in BESIDE[c]:
                    m = image[n]
                    if cage[n] >= 0 or n in cells or cage[m] >= 0 or m in cells:
                        continue
                    if own:
                        add = {n, m}
                        if len(cells) + len(add) > 5:
                            continue
                    else:
                        if m == n or n in [image[x] for x in cells]:
                            continue
                        if grid[m] in [grid[image[x]] for x in cells]:
                            continue
                        add = {n}
                    values = [grid[x] for x in cells] + [grid[x] for x in add]
                    if len(set(values)) == len(values):
                        near.append(sorted(add))
            if not near:
                break
            cells += rng.choice(near)
        if len(cells) < 2:
            return None
        for made in [cells] if own else [cells, [image[c] for c in cells]]:
            for c in made:
                cage[c] = len(cages)
            cages.append(sorted(made))
    cages.sort()
    return cages


def joined(cages):
    """The pairs of neighbours that share a cage, which is what a layout looks like."""
    return {(a, b) for cells in cages for a in cells for b in cells if b in BESIDE[a] and a < b}


def attempt(seed):
    rng = random.Random(seed)
    grid = full_grid(rng)
    for _ in range(60):
        cages = divide(rng, grid)
        if cages and 24 <= len(cages) <= 38:
            break
    else:
        return None
    sums = [sum(grid[c] for c in cells) for cells in cages]
    solver = Solver(cages, sums)
    grade = solver.run()
    if grade is None or solver.grid != grid:
        return None
    weight = sum((1, 6, 20)[level] + 0.1 for level, _ in solver.log)
    hardest = sorted({name for level, name in solver.log if level == grade})
    return seed, grade, weight, hardest, cages, grid


def alike(first, second):
    """How much of one layout is in the other, at its worst over every turn."""
    worst = 0
    for turn in TURNED:
        turned = {tuple(sorted((turn[a], turn[b]))) for a, b in first}
        worst = max(worst, len(turned & second) / max(1, min(len(turned), len(second))))
    return worst


def shape(grid):
    """The grid with its digits renamed in reading order, the least of all turns."""
    forms = []
    for turn in TURNED:
        turned = [0] * 81
        for c in range(81):
            turned[turn[c]] = grid[c]
        names = {}
        forms.append(tuple(names.setdefault(d, len(names)) for d in turned))
    return min(forms)


def build():
    kept = [[], [], []]
    uses = {}
    layouts = []
    shapes = set()
    seed = 20261225
    with ProcessPoolExecutor(max_workers=4) as pool:
        while any(len(k) < EACH for k in kept):
            for made in pool.map(attempt, range(seed, seed + 400), chunksize=10):
                if not made:
                    continue
                _, grade, weight, hardest, cages, grid = made
                if len(kept[grade]) >= EACH:
                    continue
                # A grade earned the same way every time makes the same
                # puzzle over and over, so no one step may carry it alone.
                key = (grade, tuple(hardest))
                if grade and uses.get(key, 0) >= EACH // 2:
                    continue
                layout = joined(cages)
                if shape(grid) in shapes or any(alike(layout, old) > 0.66 for old in layouts):
                    continue
                sums = [sum(grid[c] for c in cells) for cells in cages]
                if solutions(cages, sums) != [grid]:
                    raise SystemExit(f"seed {made[0]}: the steps and the search disagree")
                uses[key] = uses.get(key, 0) + 1
                layouts.append(layout)
                shapes.add(shape(grid))
                kept[grade].append((weight, cages, grid))
            seed += 400
            print(seed, [len(k) for k in kept], file=sys.stderr)
    lines = []
    for grade, made in zip(GRADES, kept):
        # The gentlest first, by the steps each one takes.
        for _, cages, grid in sorted(made, key=lambda m: m[0]):
            letters = [""] * 81
            for k, cells in enumerate(cages):
                for c in cells:
                    letters[c] = NAMES[k]
            lines.append(f"{grade}|{''.join(letters)}|{''.join(map(str, grid))}")
    return "\n".join(lines) + "\n"


def check(text):
    counts = {}
    hardest = {}
    layouts, shapes = [], set()
    closest = 0
    for number, line in enumerate(text.splitlines(), 1):
        grade, letters, solution = line.split("|")
        grid = [int(d) for d in solution]
        cages = [[c for c in range(81) if letters[c] == name] for name in sorted(set(letters), key=NAMES.index)]
        assert all(sorted(grid[c] for c in house) == list(range(1, 10)) for house in HOUSES), number
        for cells in cages:
            assert 2 <= len(cells) <= 5 and len({grid[c] for c in cells}) == len(cells), number
            reached = {cells[0]}
            while True:
                more = {n for c in reached for n in BESIDE[c] if n in cells} - reached
                if not more:
                    break
                reached |= more
            assert reached == set(cells), number
        sums = [sum(grid[c] for c in cells) for cells in cages]
        assert solutions(cages, sums) == [grid], f"line {number}: not one solution"
        solver = Solver(cages, sums)
        found = solver.run()
        assert found is not None and solver.grid == grid, f"line {number}: the steps run out"
        assert GRADES[found] == grade, f"line {number}: {grade} but needs {GRADES[found]}"
        for name in {name for level, name in solver.log if level == found}:
            hardest[grade, name] = hardest.get((grade, name), 0) + 1
        layout = joined(cages)
        closest = max([closest] + [alike(layout, old) for old in layouts])
        layouts.append(layout)
        assert shape(grid) not in shapes, f"line {number}: a grid used twice"
        shapes.add(shape(grid))
        counts[grade] = counts.get(grade, 0) + 1
    assert counts == {grade: EACH for grade in GRADES}, counts
    print(f"{sum(counts.values())} puzzles, one solution each, every one solved by its steps")
    print(f"the two layouts most alike share {closest:.0%} of their cage lines at their closest turn")
    for (grade, name), uses in sorted(hardest.items()):
        print(f"  {grade}: {uses} use {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="verify the shipped file and change nothing")
    if not parser.parse_args().check:
        ASSET.write_text(build())
    check(ASSET.read_text())


if __name__ == "__main__":
    main()

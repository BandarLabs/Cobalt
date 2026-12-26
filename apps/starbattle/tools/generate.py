#!/usr/bin/env python3
"""Makes and checks the bundled Star Battle puzzles.

Each puzzle starts from a full set of stars placed at random. A region is grown
from each star, or from each pair of stars in the two star sizes, until the
regions fill the board. While a search still finds a second way to place the
stars, one square on that second way is moved to the region beside it. Boards
that never come down to one solution are thrown away.

A solver that only knows the named steps below then works the board from empty.
A board it cannot finish is thrown away too, so nothing in the set needs a
guess. The grade is the hardest step it was stuck without:

Easy     squares round a star and in a full row, column or region are out, a
         row, column or region with only so many places left, a star that
         would touch every place left, and a region held to one line.
Medium   a star that would fill the row or column another region needs, and
         two rows or columns that two regions share between them.
Hard     the same with three or four rows or columns side by side.

The app carries the same steps in the same order in src/steps.rs, and its
tests grade every puzzle again. A separate search that knows no steps counts
the solutions of each puzzle, stopping at two.

    python3 apps/starbattle/tools/generate.py           # rebuild the set
    python3 apps/starbattle/tools/generate.py --check   # verify, change nothing

Standard library only, with fixed seeds, so the same file comes out each time.
"""

import argparse
import random
import sys
from concurrent.futures import ProcessPoolExecutor
from itertools import combinations
from pathlib import Path

ASSET = Path(__file__).resolve().parents[1] / "assets" / "puzzles.txt"
GRADES = ["easy", "medium", "hard"]
SIZES = [(6, 1), (7, 1), (8, 1), (9, 2), (10, 2)]
# How many of each grade a size ships. Six and seven squares a side leave no
# room for the hard steps, so those sizes stop at Medium.
MIX = {6: (20, 12, 0), 7: (16, 16, 0), 8: (10, 14, 8), 9: (10, 12, 10), 10: (8, 12, 12)}
NAMES = "ABCDEFGHIJ"


def cells_of(mask):
    while mask:
        low = mask & -mask
        yield low.bit_length() - 1
        mask ^= low


class Board:
    """The fixed shape of one size: its lines and what touches what."""

    def __init__(self, side):
        self.side = side
        self.rows = [sum(1 << (r * side + c) for c in range(side)) for r in range(side)]
        self.columns = [sum(1 << (r * side + c) for r in range(side)) for c in range(side)]
        self.near = []
        self.beside = []
        for cell in range(side * side):
            r, c = divmod(cell, side)
            around = [(r + y, c + x) for y in (-1, 0, 1) for x in (-1, 0, 1) if x or y]
            inside = [(a, b) for a, b in around if 0 <= a < side and 0 <= b < side]
            self.near.append(sum(1 << (a * side + b) for a, b in inside))
            self.beside.append([a * side + b for a, b in inside if a == r or b == c])


BOARDS = {side: Board(side) for side, _ in SIZES}


class Solver:
    """Works a board by named steps, always taking the easiest one there is."""

    def __init__(self, side, stars, regions):
        self.board = BOARDS[side]
        self.side = side
        self.quota = stars
        self.region_of = regions
        groups = [0] * side
        for cell, region in enumerate(regions):
            groups[region] |= 1 << cell
        self.units = self.board.rows + self.board.columns + groups
        self.stars = 0
        self.open = (1 << side * side) - 1
        self.broken = False
        self.log = []

    def need(self, unit):
        return self.quota - (self.units[unit] & self.stars).bit_count()

    def through(self, cell):
        r, c = divmod(cell, self.side)
        return r, self.side + c, 2 * self.side + self.region_of[cell]

    def strike(self, mask):
        gone = self.open & mask
        self.open &= ~mask
        return bool(gone)

    def star(self, cell):
        self.stars |= 1 << cell
        self.open &= ~(1 << cell)

    def ruled_out(self):
        """Squares touching a star, and squares in a unit with all its stars."""
        out = 0
        for cell in cells_of(self.stars):
            out |= self.board.near[cell]
        for unit, mask in enumerate(self.units):
            need = self.need(unit)
            if need < 0:
                self.broken = True
            elif need == 0:
                out |= mask
        return self.strike(out)

    def ways(self, unit, lines):
        """Every set of squares the stars still owed to a unit could take.

        With `lines`, two stars may not share another row, column or region
        that only has room for one more.
        """
        need = self.need(unit)
        cells = list(cells_of(self.units[unit] & self.open))
        if need == 1:
            return [1 << c for c in cells]
        out = []
        for a, b in combinations(cells, 2):
            if self.board.near[a] >> b & 1:
                continue
            if lines and any(u != unit and u in self.through(b) and self.need(u) < 2 for u in self.through(a)):
                continue
            out.append(1 << a | 1 << b)
        return out

    def places(self, lines):
        """Squares in every way are stars; squares in none are empty."""
        for unit, mask in enumerate(self.units):
            if self.need(unit) <= 0:
                continue
            ways = self.ways(unit, lines)
            if not ways:
                self.broken = True
                return False
            every, some = ways[0], 0
            for way in ways:
                every &= way
                some |= way
            if every:
                for cell in cells_of(every):
                    self.star(cell)
                return True
            if self.strike(mask & self.open & ~some):
                return True
        return False

    def no_room(self, lines):
        """A square is empty when a star on it leaves another unit no way."""
        for unit, mask in enumerate(self.units):
            if self.need(unit) <= 0:
                continue
            ways = self.ways(unit, lines)
            for cell in cells_of(self.open & ~mask):
                killed = self.board.near[cell]
                if lines:
                    for u in self.through(cell):
                        if self.need(u) == 1:
                            killed |= self.units[u]
                if all(way & killed for way in ways):
                    return self.strike(1 << cell)
        return False

    def shared(self, count):
        """Some lines and the regions that fall inside them owe the same stars."""
        side = self.side
        for first in (0, side):
            if count <= 2:
                chosen = combinations(range(side), count)
            else:
                chosen = (range(i, i + count) for i in range(side - count + 1))
            for lines in chosen:
                strip = 0
                owed = 0
                for i in lines:
                    strip |= self.units[first + i]
                    owed += self.need(first + i)
                if not owed:
                    continue
                inside = crossing = within = reached = 0
                for u in range(2 * side, 3 * side):
                    here = self.units[u] & self.open
                    need = self.need(u)
                    if not need or not here & strip:
                        continue
                    crossing += need
                    reached |= here
                    if not here & ~strip:
                        inside += need
                        within |= here
                if inside == owed and self.strike(strip & self.open & ~within):
                    return True
                if crossing == owed and self.strike(reached & ~strip):
                    return True
        return False

    def run(self):
        steps = [
            ("ruled-out", 0, self.ruled_out),
            ("places", 0, lambda: self.places(False)),
            ("one-line", 0, lambda: self.shared(1)),
            ("touches-all", 0, lambda: self.no_room(False)),
            ("line-places", 1, lambda: self.places(True)),
            ("no-room", 1, lambda: self.no_room(True)),
            ("two-lines", 1, lambda: self.shared(2)),
            ("three-lines", 2, lambda: self.shared(3)),
            ("four-lines", 2, lambda: self.shared(4) if self.side > 7 else False),
        ]
        while self.stars.bit_count() < self.side * self.quota:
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


def solutions(side, stars, regions, limit=2, avoid=None):
    """Counts the ways to place the stars by search alone, row by row.

    With `avoid`, looks for the first way that is not that one.
    """
    board = BOARDS[side]
    column_left = [stars] * side
    region_left = [stars] * side
    below = [[0] * side for _ in range(side + 1)]
    for r in range(side - 1, -1, -1):
        below[r] = below[r + 1][:]
        for c in range(side):
            below[r][regions[r * side + c]] += 1
    rows = []
    for r in range(side):
        cells = range(r * side, r * side + side)
        rows.append([way for way in combinations(cells, stars)
                     if all(b - a > 1 for a, b in zip(way, way[1:]))])
    found = []

    def search(r, blocked, placed):
        if r == side:
            if avoid is None or placed != avoid:
                found.append(placed)
            return
        for region in range(side):
            if region_left[region] > below[r][region]:
                return
        if any(left > (side - r + 1) // 2 for left in column_left):
            return
        for way in rows[r]:
            taken = 0
            for cell in way:
                if blocked >> cell & 1 or not column_left[cell % side] or not region_left[regions[cell]]:
                    break
                taken += 1
                column_left[cell % side] -= 1
                region_left[regions[cell]] -= 1
            else:
                near = 0
                for cell in way:
                    near |= board.near[cell]
                search(r + 1, near, placed | sum(1 << cell for cell in way))
            for cell in way[:taken]:
                column_left[cell % side] += 1
                region_left[regions[cell]] += 1
            if len(found) >= limit:
                return

    search(0, 0, 0)
    return found


def scatter(rng, side, stars):
    """A full set of stars at random, or None after too long a search."""
    board = BOARDS[side]
    tries = 0

    def fill(r, blocked, left, placed):
        nonlocal tries
        tries += 1
        if tries > 4000:
            return None
        if r == side:
            return placed
        open_cells = [c for c in range(side) if left[c] and not blocked >> (r * side + c) & 1]
        ways = [way for way in combinations(open_cells, stars) if all(b - a > 1 for a, b in zip(way, way[1:]))]
        rng.shuffle(ways)
        for way in ways:
            now = list(left)
            near = here = 0
            for c in way:
                now[c] -= 1
                near |= board.near[r * side + c]
                here |= 1 << (r * side + c)
            done = fill(r + 1, near, now, placed | here)
            if done is not None:
                return done
        return None

    return fill(0, 0, [stars] * side, 0)


def grow(rng, side, stars, placed):
    """Regions grown from the stars, each with its own share of them."""
    board = BOARDS[side]
    regions = [-1] * (side * side)
    seeds = list(cells_of(placed))
    rng.shuffle(seeds)
    if stars == 1:
        for region, cell in enumerate(seeds):
            regions[cell] = region
    else:
        # Pair each star with a near one, and join the two by a path.
        for region in range(side):
            first = seeds.pop()
            seeds.sort(key=lambda s: abs(s // side - first // side) + abs(s % side - first % side) + rng.random() * 2)
            joined = None
            for second in seeds[:4]:
                came = {first: None}
                queue = [first]
                while queue and second not in came:
                    here = queue.pop(0)
                    for n in rng.sample(board.beside[here], len(board.beside[here])):
                        if n not in came and regions[n] < 0 and (n == second or not placed >> n & 1):
                            came[n] = here
                            queue.append(n)
                if second in came:
                    joined = second
                    break
            if joined is None:
                return None
            seeds.remove(joined)
            while joined is not None:
                regions[joined] = region
                joined = came[joined]
    # Regions grow at different speeds, so a board has small ones to start
    # from and large ones to finish, rather than ten of the same size.
    speed = [rng.choice((0.25, 0.5, 1, 1, 2, 3)) for _ in range(side)]
    while any(region < 0 for region in regions):
        edge = {}
        for cell, region in enumerate(regions):
            if region >= 0:
                for n in board.beside[cell]:
                    if regions[n] < 0:
                        edge.setdefault(region, []).append(n)
        chosen = rng.choices(list(edge), [speed[r] for r in edge])[0]
        regions[rng.choice(edge[chosen])] = chosen
    return regions


def whole(board, regions, region):
    """Whether a region is still one piece."""
    cells = {c for c, r in enumerate(regions) if r == region}
    if not cells:
        return False
    reached = {next(iter(cells))}
    queue = list(reached)
    while queue:
        for n in board.beside[queue.pop()]:
            if n in cells and n not in reached:
                reached.add(n)
                queue.append(n)
    return reached == cells


def narrow(rng, side, stars, placed, regions):
    """Moves squares between regions until only one way is left."""
    board = BOARDS[side]
    for _ in range(60):
        other = solutions(side, stars, regions, 1, placed)
        if not other:
            return regions
        cells = list(cells_of(other[0] & ~placed))
        rng.shuffle(cells)
        for cell in cells:
            beside = sorted({regions[n] for n in board.beside[cell]} - {regions[cell]})
            rng.shuffle(beside)
            old = regions[cell]
            for region in beside:
                regions[cell] = region
                if whole(board, regions, old):
                    break
                regions[cell] = old
            else:
                continue
            break
        else:
            return None
    return None


def attempt(task):
    seed, side, stars = task
    rng = random.Random(seed * 100 + side)
    placed = scatter(rng, side, stars)
    regions = placed is not None and grow(rng, side, stars, placed)
    if not regions or not narrow(rng, side, stars, placed, regions):
        return None
    solver = Solver(side, stars, regions)
    grade = solver.run()
    if grade is None or solver.stars != placed:
        return None
    weight = sum((1, 5, 15)[level] + 0.1 for level, _ in solver.log)
    return seed, side, grade, weight, sorted({n for level, n in solver.log if level == grade}), regions, placed


def turns(side):
    end = side - 1
    ways = [
        lambda r, c: (r, c), lambda r, c: (end - r, end - c), lambda r, c: (r, end - c), lambda r, c: (end - r, c),
        lambda r, c: (c, r), lambda r, c: (end - c, end - r), lambda r, c: (c, end - r), lambda r, c: (end - c, r),
    ]
    out = []
    for way in ways:
        out.append([(lambda p: p[0] * side + p[1])(way(*divmod(cell, side))) for cell in range(side * side)])
    return out


TURNED = {side: turns(side) for side, _ in SIZES}


def walls(side, regions):
    """The lines between regions, which is what a board looks like."""
    return {(a, b) for a in range(side * side) for b in BOARDS[side].beside[a] if a < b and regions[a] != regions[b]}


def alike(side, first, second):
    worst = 0
    for turn in TURNED[side]:
        turned = {tuple(sorted((turn[a], turn[b]))) for a, b in first}
        worst = max(worst, len(turned & second) / len(turned | second))
    return worst


def build():
    lines = []
    with ProcessPoolExecutor(max_workers=4) as pool:
        for side, stars in SIZES:
            kept = [[], [], []]
            boards = []
            seed = 20261225
            while any(len(k) < want for k, want in zip(kept, MIX[side])):
                tasks = [(s, side, stars) for s in range(seed, seed + 80)]
                seed += 80
                for made in pool.map(attempt, tasks, chunksize=5):
                    if not made:
                        continue
                    _, _, grade, weight, _, regions, placed = made
                    if len(kept[grade]) >= MIX[side][grade]:
                        continue
                    lines_drawn = walls(side, regions)
                    if any(alike(side, lines_drawn, old) > 0.62 for old in boards):
                        continue
                    if solutions(side, stars, regions) != [placed]:
                        raise SystemExit("the steps and the search disagree")
                    boards.append(lines_drawn)
                    kept[grade].append((weight, regions, placed))
                print(side, seed, [len(k) for k in kept], file=sys.stderr, flush=True)
            for grade, made in zip(GRADES, kept):
                # The gentlest first, by the steps each one takes.
                for _, regions, placed in sorted(made, key=lambda m: m[0]):
                    names = {}
                    letters = "".join(NAMES[names.setdefault(r, len(names))] for r in regions)
                    marks = "".join("*" if placed >> cell & 1 else "." for cell in range(side * side))
                    lines.append(f"{side}|{stars}|{grade}|{letters}|{marks}")
    return "\n".join(lines) + "\n"


def check(text):
    counts, steps = {}, {}
    drawn = {side: [] for side, _ in SIZES}
    closest = 0
    for number, line in enumerate(text.splitlines(), 1):
        side, stars, grade, letters, marks = line.split("|")
        side, stars = int(side), int(stars)
        assert (side, stars) in SIZES, number
        regions = [NAMES.index(letter) for letter in letters]
        assert len(regions) == side * side and set(regions) == set(range(side)), number
        assert all(whole(BOARDS[side], regions, region) for region in range(side)), number
        placed = sum(1 << cell for cell, mark in enumerate(marks) if mark == "*")
        assert solutions(side, stars, regions) == [placed], f"line {number}: not one solution"
        solver = Solver(side, stars, regions)
        found = solver.run()
        assert found is not None and solver.stars == placed, f"line {number}: the steps run out"
        assert GRADES[found] == grade, f"line {number}: {grade} but needs {GRADES[found]}"
        for name in {name for level, name in solver.log if level == found}:
            steps[grade, name] = steps.get((grade, name), 0) + 1
        now = walls(side, regions)
        closest = max([closest] + [alike(side, now, old) for old in drawn[side]])
        drawn[side].append(now)
        counts[side, grade] = counts.get((side, grade), 0) + 1
    wanted = {(side, grade): want for side, _ in SIZES for grade, want in zip(GRADES, MIX[side]) if want}
    assert counts == wanted, counts
    print(f"{sum(counts.values())} boards, one solution each, every one solved by its steps")
    print(f"the two boards most alike share {closest:.0%} of their heavy lines at their closest turn")
    for (grade, name), uses in sorted(steps.items()):
        print(f"  {grade}: {uses} use {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="verify the shipped file and change nothing")
    if not parser.parse_args().check:
        ASSET.write_text(build())
    check(ASSET.read_text())


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Choose, solve and grade the levels in assets/levels.txt.

The levels come from David W. Skinner's Microban sets, whose page says they
"may be freely distributed provided they remain properly credited". Fetch the
text files named in README.md into a folder of their own, then:

    python3 tools/levels.py FOLDER            write assets/levels.txt
    python3 tools/levels.py --check           replay every stored solution

Every level that ships has been solved here by an A* search over pushes whose
estimate never exceeds the true distance, so the stored number of pushes is
the fewest possible and not only the best found. A level the search cannot
finish within its limit is left out, because its number would be a guess.

A level is also left out when
  - it is more than 11 squares wide or high, since its squares would then
    be smaller than a fingertip on a six inch panel;
  - its shortest solution has fewer than 5 pushes, or changes crate or
    direction fewer than 3 times, which makes it a walk and not a puzzle;
  - it is the same as an earlier level once turned or mirrored.
Standard library only.
"""
import heapq
import multiprocessing
import pathlib
import re
import sys

APP = pathlib.Path(__file__).resolve().parent.parent
OUT = APP / "assets" / "levels.txt"
SETS = [("1", "Microban", "Microban.txt"),
        ("2", "Microban II", "Microban-II.txt"),
        ("3", "Microban III", "Microban-III.txt"),
        ("4", "Microban IV", "Microban-IV.txt")]
WIDEST, TALLEST = 11, 11
FEWEST_PUSHES, FEWEST_CHANGES = 5, 3
STATES = 500_000
LETTERS = "lrud"


def read_set(path):
    text = path.read_text(encoding="latin1").replace("\r", "")
    for block in re.split(r"^;\s*", text, flags=re.M)[1:]:
        lines = block.split("\n")
        rows = [line.rstrip() for line in lines[1:]
                if line.strip() and set(line) <= set("# @$.*+")]
        number = re.match(r"\d+", lines[0].strip())
        if number and rows:
            left = min(len(row) - len(row.lstrip()) for row in rows)
            yield int(number.group()), [row[left:] for row in rows]


class Board:
    """One level on a padded grid, with sets of squares held as integers."""

    def __init__(self, rows):
        self.width = max(map(len, rows)) + 2
        self.walls = self.marks = self.crates = 0
        self.player = None
        cells = {}
        for y, row in enumerate(rows):
            for x, mark in enumerate(row):
                cells[(y + 1) * self.width + x + 1] = mark
        for cell, mark in cells.items():
            bit = 1 << cell
            if mark == "#":
                self.walls |= bit
            if mark in ".*+":
                self.marks |= bit
            if mark in "$*":
                self.crates |= bit
            if mark in "@+":
                if self.player is not None:
                    raise ValueError("two keepers")
                self.player = cell
        if self.player is None:
            raise ValueError("no keeper")
        self.steps = (-1, 1, -self.width, self.width)
        everything = (1 << ((len(rows) + 2) * self.width)) - 1
        self.floor = self.flood(1 << self.player, everything & ~self.walls)
        edge = 0
        for y in range(len(rows) + 2):
            edge |= 1 << (y * self.width)
        if self.floor & edge:
            raise ValueError("the walls are open")
        self.crates &= self.floor
        self.marks &= self.floor
        if self.crates.bit_count() != self.marks.bit_count():
            raise ValueError("crates and marks differ")
        self.measure()

    def flood(self, seed, free):
        width = self.width
        while True:
            grown = (seed | seed << 1 | seed >> 1 | seed << width | seed >> width) & free
            if grown == seed:
                return seed
            seed = grown

    def measure(self):
        """The fewest pushes from each square to each mark, alone on the board."""
        self.to_marks = []
        for mark in bits(self.marks):
            far = {mark: 0}
            edge = [mark]
            for cell in edge:
                for step in self.steps:
                    came, behind = cell - step, cell - 2 * step
                    if (came not in far and came > 0 and behind >= 0 and self.floor >> came & 1
                            and self.floor >> behind & 1):
                        far[came] = far[cell] + 1
                        edge.append(came)
            self.to_marks.append(far)
        self.nearest = {}
        for cell in bits(self.floor):
            reach = [far[cell] for far in self.to_marks if cell in far]
            if reach:
                self.nearest[cell] = min(reach)
        self.alive = 0
        for cell in self.nearest:
            self.alive |= 1 << cell

    def estimate(self, crates):
        """Never more than the pushes still needed, or None when stuck."""
        cells = bits(crates)
        by_crate = sum(self.nearest[cell] for cell in cells)
        by_mark = 0
        for far in self.to_marks:
            reach = [far[cell] for cell in cells if cell in far]
            if not reach:
                return None
            by_mark += min(reach)
        return max(by_crate, by_mark)

    def frozen(self, crates, cell):
        """Whether a crate just put here is locked in a square of four."""
        width = self.width
        solid = crates | self.walls
        for across in (-1, 1):
            for down in (-width, width):
                block = [cell, cell + across, cell + down, cell + across + down]
                if all(solid >> square & 1 for square in block):
                    held = [square for square in block if crates >> square & 1]
                    if any(not self.marks >> square & 1 for square in held):
                        return True
        return False

    def solve(self):
        """The fewest pushes as [(square, direction)], or None past the limit."""
        if self.crates & ~self.alive:
            return None
        region = self.flood(1 << self.player, self.floor & ~self.crates)
        start = (self.crates, region & -region)
        first = self.estimate(self.crates)
        if first is None:
            return None
        cost = {start: 0}
        came = {}
        queue = [(first, 0, 0, start, region)]
        order = 0
        while queue:
            _, _, _, state, region = heapq.heappop(queue)
            crates = state[0]
            depth = cost[state]
            if crates == self.marks:
                pushes = []
                while state in came:
                    state, push = came[state]
                    pushes.append(push)
                return pushes[::-1]
            if depth < 0:
                continue
            cost[state] = depth
            for cell in bits(crates):
                for way, step in enumerate(self.steps):
                    if not region >> (cell - step) & 1:
                        continue
                    ahead = cell + step
                    if not self.alive >> ahead & 1 or crates >> ahead & 1:
                        continue
                    moved = crates ^ (1 << cell) ^ (1 << ahead)
                    if self.frozen(moved, ahead):
                        continue
                    room = self.flood(1 << cell, self.floor & ~moved)
                    after = (moved, room & -room)
                    if after in cost and cost[after] <= depth + 1:
                        continue
                    left = self.estimate(moved)
                    if left is None:
                        continue
                    cost[after] = depth + 1
                    came[after] = (state, (cell, way))
                    order += 1
                    heapq.heappush(queue, (depth + 1 + left, left, order, after, room))
            if len(cost) > STATES:
                return None
        return None

    def moves(self, pushes):
        """Every step of the solution: small letters walk, capitals push."""
        out = []
        crates, player = self.crates, self.player
        for cell, way in pushes:
            step = self.steps[way]
            goal = cell - step
            trail = {player: ""}
            edge = [player]
            for square in edge:
                if square == goal:
                    break
                for walk, by in enumerate(self.steps):
                    there = square + by
                    if there not in trail and self.floor >> there & 1 and not crates >> there & 1:
                        trail[there] = trail[square] + LETTERS[walk]
                        edge.append(there)
            out.append(trail[goal] + LETTERS[way].upper())
            crates ^= (1 << cell) | (1 << (cell + step))
            player = cell
        assert crates == self.marks
        return "".join(out)


def bits(value):
    out = []
    while value:
        low = value & -value
        out.append(low.bit_length() - 1)
        value ^= low
    return out


def changes(pushes, steps):
    """How often the solution turns to another crate or another direction."""
    count, last = 0, None
    for cell, way in pushes:
        if last is not None and last != (cell, way):
            count += 1
        last = (cell + steps[way], way)
    return count


def shapes(rows):
    """The level in all eight ways it can be turned and mirrored."""
    width = max(map(len, rows))
    grid = [row.ljust(width) for row in rows]
    out = []
    for _ in range(4):
        grid = ["".join(column) for column in zip(*grid[::-1])]
        out.append("\n".join(row.rstrip() for row in grid))
        out.append("\n".join(row[::-1].rstrip() for row in grid))
    return out


def consider(entry):
    key, number, rows = entry
    if max(map(len, rows)) > WIDEST or len(rows) > TALLEST:
        return key, number, rows, "too large for the panel", None
    try:
        board = Board(rows)
    except ValueError as error:
        return key, number, rows, str(error), None
    pushes = board.solve()
    if pushes is None:
        return key, number, rows, "not solved within the limit", None
    if len(pushes) < FEWEST_PUSHES or changes(pushes, board.steps) < FEWEST_CHANGES:
        return key, number, rows, "too short to be a puzzle", None
    return key, number, rows, None, (len(pushes), board.moves(pushes))


def replay(rows, moves):
    """Play a solution by the rules alone, sharing nothing with the search."""
    grid = {(x, y): mark for y, row in enumerate(rows) for x, mark in enumerate(row)}
    x, y = next(at for at, mark in grid.items() if mark in "@+")
    crates = {at for at, mark in grid.items() if mark in "$*"}
    marks = {at for at, mark in grid.items() if mark in ".*+"}
    pushes = 0
    for move in moves:
        dx, dy = {"l": (-1, 0), "r": (1, 0), "u": (0, -1), "d": (0, 1)}[move.lower()]
        there = (x + dx, y + dy)
        assert grid.get(there, "#") != "#", "walked into a wall"
        assert (there in crates) == move.isupper(), "the letter's case is wrong"
        if there in crates:
            beyond = (there[0] + dx, there[1] + dy)
            assert grid.get(beyond, "#") != "#" and beyond not in crates, "crate blocked"
            crates.remove(there)
            crates.add(beyond)
            pushes += 1
        x, y = there
    assert crates == marks, "crates are left over"
    return pushes


def shipped():
    text = OUT.read_text(encoding="ascii")
    for block in text.split("\n\n"):
        lines = [line for line in block.split("\n") if line and not line.startswith(";")]
        if lines:
            name, pushes, moves = lines[0].split("|")
            yield name, int(pushes), moves, lines[1:]


def check():
    seen = set()
    count = 0
    for name, pushes, moves, rows in shipped():
        assert replay(rows, moves) == pushes, name
        assert not seen & set(shapes(rows)), f"{name} repeats an earlier level"
        seen.add("\n".join(row.rstrip() for row in rows))
        count += 1
    print(f"{count} levels solved by their stored moves, none repeated")


def main(folder):
    entries = [(key, number, rows) for key, _, name in SETS
               for number, rows in read_set(folder / name)]
    with multiprocessing.Pool(4) as pool:
        results = pool.map(consider, entries, chunksize=4)
    seen, kept, dropped = set(), [], {}
    for key, number, rows, reason, answer in results:
        if reason is None and seen & set(shapes(rows)):
            reason = "the same as an earlier level"
        seen.add("\n".join(row.rstrip() for row in rows))
        if reason:
            dropped.setdefault(reason, []).append(f"{key}-{number}")
            continue
        kept.append((answer[0], key, number, answer[1], rows))
    kept.sort(key=lambda level: (level[0], level[1], level[2]))
    out = ["; Levels by David W. Skinner, from his Microban sets.",
           "; They may be freely distributed provided they remain properly credited.",
           "; Each block: set-number|fewest pushes|a solution, then the level.", ""]
    for pushes, key, number, moves, rows in kept:
        out += [f"{key}-{number}|{pushes}|{moves}", *rows, ""]
    OUT.write_text("\n".join(out), encoding="ascii")
    print(len(kept), "kept")
    for reason, names in dropped.items():
        print(len(names), reason, " ".join(names))
    check()


if __name__ == "__main__":
    if sys.argv[1:] == ["--check"]:
        check()
    elif len(sys.argv) == 2:
        main(pathlib.Path(sys.argv[1]))
    else:
        sys.exit(__doc__)

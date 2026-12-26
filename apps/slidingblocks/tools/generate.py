#!/usr/bin/env python3
"""Make, solve and grade the puzzles in assets/puzzles.txt.

    python3 tools/generate.py            make the 300 puzzles again
    python3 tools/generate.py --check    solve every shipped puzzle again

Nothing here comes from another collection. A board is laid at random from a
fixed seed. Every position it can reach is then listed, the way out from all
of them is measured by a breadth first search, and the position furthest from
the way out becomes the puzzle. One move is one block sliding any distance, so
the number stored with a puzzle is the fewest moves possible.

What is thrown out:
  - a block that can be lifted off without shortening the way out. It is taken
    away and the board measured again, so every block left has a part to play;
  - a puzzle whose way out moves fewer than four different blocks;
  - a puzzle with every block but one in the same place as in another puzzle;
  - a board with more than 8,000 positions, because the reader searches them
    all when asked for the next move.
Standard library only.
"""
import multiprocessing
import pathlib
import random
import sys

OUT = pathlib.Path(__file__).resolve().parent.parent / "assets" / "puzzles.txt"
SIDE = 6
EXIT_ROW = 2
MOST_POSITIONS = 8_000
GRADES = [("easy", 5, 9), ("medium", 10, 16), ("hard", 17, 24), ("expert", 25, 99)]
EACH = 75
SEED = 20261225
WORKERS = 24
BOARDS = 120
CLIMBS = 9

# Every place a block can lie: across, line, length and then its start.
MASKS = {}
for across in (True, False):
    for line in range(SIDE):
        for length in (2, 3):
            MASKS[across, line, length] = [
                sum(1 << ((line * SIDE + start + i) if across else ((start + i) * SIDE + line))
                    for i in range(length))
                for start in range(SIDE - length + 1)]


def scale(count):
    """What one step of each block adds to a position held as one number."""
    return [8 ** index for index in range(count)]


def slides(tracks, powers, key, full):
    """Every position one slide away: the block, its new start and the rest."""
    for index, track in enumerate(tracks):
        start = key // powers[index] & 7
        others = full ^ track[start]
        there = start - 1
        while there >= 0 and not track[there] & others:
            yield index, there, key + (there - start) * powers[index], others | track[there]
            there -= 1
        there = start + 1
        while there < len(track) and not track[there] & others:
            yield index, there, key + (there - start) * powers[index], others | track[there]
            there += 1


def packed(blocks):
    tracks = [MASKS[block[:3]] for block in blocks]
    powers = scale(len(blocks))
    key = sum(block[3] * power for block, power in zip(blocks, powers))
    full = sum(track[block[3]] for block, track in zip(blocks, tracks))
    return tracks, powers, key, full


def survey(blocks):
    """The position furthest from the way out and how far it is, or None."""
    tracks, powers, start, full = packed(blocks)
    out = SIDE - blocks[0][2]
    links = {start: None}
    queue = [(start, full)]
    for key, full in queue:
        near = []
        for _, _, after, filled in slides(tracks, powers, key, full):
            near.append(after)
            if after not in links:
                links[after] = None
                queue.append((after, filled))
        links[key] = near
        if len(queue) > MOST_POSITIONS:
            return None
    edge = [key for key, _ in queue if key & 7 == out]
    if not edge:
        return None
    far = dict.fromkeys(edge, 0)
    for key in edge:
        deeper = far[key] + 1
        for after in links[key]:
            if after not in far:
                far[after] = deeper
                edge.append(after)
    deepest = far[edge[-1]]
    best = min(key for key in edge if far[key] == deepest)
    return deepest, [block[:3] + (best // power & 7,) for block, power in zip(blocks, powers)]


def measure(blocks):
    """Survey a board and take off every block that plays no part."""
    found = survey(blocks)
    if found is None or found[0] < GRADES[0][1]:
        return found
    depth, blocks = found
    index = 1
    while index < len(blocks):
        fewer = blocks[:index] + blocks[index + 1:]
        if len(solve(fewer)[0]) < depth:
            index += 1
            continue
        found = survey(fewer)
        if found is None:
            return None
        depth, blocks = found
        index = 1
    return depth, blocks


def solve(blocks):
    """The shortest way out as [(block, new start)], and the search's size."""
    tracks, powers, start, full = packed(blocks)
    out = SIDE - blocks[0][2]
    came = {start: None}
    queue = [(start, full)]
    for key, full in queue:
        if key & 7 == out:
            moves = []
            while came[key]:
                key, index, there = came[key]
                moves.append((index, there))
            return moves[::-1], len(queue)
        for index, there, after, filled in slides(tracks, powers, key, full):
            if after not in came:
                came[after] = (key, index, there)
                queue.append((after, filled))
    return None, len(queue)


def lay(rng, blocks, tries):
    """Add blocks at random wherever they fit."""
    blocks = list(blocks)
    full = sum(MASKS[block[:3]][block[3]] for block in blocks)
    for _ in range(tries):
        length = rng.choice((2, 2, 3))
        across = rng.random() < 0.45
        line = rng.randrange(SIDE)
        if across and line == EXIT_ROW:
            continue
        start = rng.randrange(SIDE - length + 1)
        mask = MASKS[across, line, length][start]
        if not mask & full:
            full |= mask
            blocks.append((across, line, length, start))
    return blocks


def changed(rng, blocks):
    """The same board with one or two blocks taken off and others put on."""
    blocks = list(blocks)
    for _ in range(rng.choice((0, 1, 1, 2))):
        if len(blocks) > 4:
            blocks.pop(rng.randrange(1, len(blocks)))
    return lay(rng, blocks, rng.choice((2, 5, 12)))


def work(seed):
    rng = random.Random(seed)
    found = {}
    best = []
    for _ in range(BOARDS):
        blocks = lay(rng, [(True, EXIT_ROW, 2, rng.randrange(2))], rng.randrange(20, 60))
        result = measure(blocks)
        if result and result[0] >= GRADES[0][1]:
            found[text(result[1])] = result
            best.append(result)
    # Long puzzles are too rare to meet by chance, so the longest found are
    # changed a little at a time and a change that lengthens the way is kept.
    best.sort(key=lambda result: -result[0])
    for depth, blocks in best[:CLIMBS]:
        patience = 0
        while patience < 45:
            patience += 1
            result = measure(changed(rng, blocks))
            if not result or result[0] < GRADES[0][1]:
                continue
            found[text(result[1])] = result
            if result[0] > depth:
                patience = 0
            if result[0] >= depth:
                depth, blocks = result
    return list(found.values())


def text(blocks):
    """The board as 36 letters: A is the block that leaves, dots are empty."""
    grid = ["."] * (SIDE * SIDE)
    rest = sorted(blocks[1:], key=lambda block: min(cells(block)))
    for letter, block in zip("ABCDEFGHIJKLMNOPQRST", blocks[:1] + rest):
        for cell in cells(block):
            grid[cell] = letter
    return "".join(grid)


def cells(block):
    across, line, length, start = block
    return [line * SIDE + start + i if across else (start + i) * SIDE + line
            for i in range(length)]


def parse(board):
    blocks = []
    for letter in sorted(set(board) - {"."}):
        where = [cell for cell, mark in enumerate(board) if mark == letter]
        across = where[1] == where[0] + 1
        line, start = divmod(where[0], SIDE) if across else divmod(where[0], SIDE)[::-1]
        block = (across, line, len(where), start)
        if cells(block) != where or len(where) not in (2, 3):
            raise ValueError(f"block {letter} is not a straight block of two or three")
        blocks.append(block)
    if blocks[0][:3] != (True, EXIT_ROW, 2):
        raise ValueError("block A is not in the row of the opening")
    return blocks


def near(first, second):
    return len(set(first) ^ set(second)) <= 2


def main():
    with multiprocessing.Pool(4) as pool:
        batches = pool.map(work, [SEED * 1000 + i for i in range(WORKERS)], chunksize=1)
    pool = {}
    for batch in batches:
        for depth, blocks in batch:
            pool[text(blocks)] = (depth, blocks)
    ordered = sorted(pool.items(), key=lambda item: (item[1][0], item[0]))
    print(len(ordered), "boards made; longest", ordered[-1][1][0])
    kept = []
    for grade, low, high in GRADES:
        by_depth = {}
        rng = random.Random(f"{SEED}-{grade}")
        for board, (depth, blocks) in ordered:
            if low <= depth <= high:
                by_depth.setdefault(depth, []).append(board)
        for boards in by_depth.values():
            rng.shuffle(boards)
        print(grade, {depth: len(boards) for depth, boards in by_depth.items()})
        chosen = []
        # One from each length in turn, so a grade climbs evenly.
        while len(chosen) < EACH and any(by_depth.values()):
            for depth in sorted(by_depth):
                while by_depth[depth] and len(chosen) < EACH:
                    board = by_depth[depth].pop()
                    blocks = parse(board)
                    if any(near(blocks, parse(other)) for _, other in kept + chosen):
                        continue
                    moves, _ = solve(blocks)
                    if len({index for index, _ in moves}) < 4:
                        continue
                    chosen.append((depth, board))
                    break
        if len(chosen) < EACH:
            sys.exit(f"only {len(chosen)} {grade} puzzles; raise WORKERS")
        kept += sorted(chosen)
    lines = ["# grade|board, six rows of six|fewest moves|a shortest way out, as block and new place"]
    index = 0
    for grade, _, _ in GRADES:
        for depth, board in kept[index:index + EACH]:
            moves, _ = solve(parse(board))
            way = "".join("ABCDEFGHIJKLMNOPQRST"[block] + str(start) for block, start in moves)
            lines.append(f"{grade}|{board}|{depth}|{way}")
        index += EACH
    OUT.write_text("\n".join(lines) + "\n", encoding="ascii")
    check()


def check():
    boards, largest = [], 0
    for line in OUT.read_text(encoding="ascii").splitlines():
        if line.startswith("#"):
            continue
        grade, board, fewest, way = line.split("|")
        blocks = parse(board)
        moves, seen = solve(blocks)
        assert moves is not None and len(moves) == int(fewest), board
        low, high = next((low, high) for name, low, high in GRADES if name == grade)
        assert low <= len(moves) <= high, board
        found = survey(blocks)
        assert found is not None, "too many positions"
        largest = max(largest, seen)
        for index in range(1, len(blocks)):
            fewer = blocks[:index] + blocks[index + 1:]
            assert len(solve(fewer)[0]) < len(moves), f"a block of {board} plays no part"
        # Play the stored way by the rules, one square at a time.
        state = [block[3] for block in blocks]
        for letter, there in zip(way[::2], way[1::2]):
            index, there = "ABCDEFGHIJKLMNOPQRST".index(letter), int(there)
            step = 1 if there > state[index] else -1
            others = {cell for other, block in enumerate(blocks) if other != index
                      for cell in cells(block[:3] + (state[other],))}
            while state[index] != there:
                state[index] += step
                assert not others & set(cells(blocks[index][:3] + (state[index],))), board
        assert len(way) == 2 * int(fewest) and state[0] == SIDE - 2, board
        assert not any(near(blocks, other) for other in boards), board
        boards.append(blocks)
    assert len(boards) == EACH * len(GRADES)
    print(f"{len(boards)} puzzles checked; the widest search met {largest} positions")


if __name__ == "__main__":
    check() if sys.argv[1:] == ["--check"] else main()

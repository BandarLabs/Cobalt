"""Writes the puzzles of both ways to play: their letters and the words in them.

    python3 tools/make_puzzles.py [--check] [--words] [--downloads FOLDER]

assets/middle.txt has the puzzles in which every word uses the middle letter
and a letter can be used more than once. tools/letters-middle.txt gives their
letters, each time seven different ones without an S, which would fill the list
with plurals. The fourth is the middle one.

assets/once.txt has the puzzles in which each letter is used once in a word.
tools/letters-once.txt gives their letters, each time those of one common
seven-letter word, dealt so that no answer can be read where they lie.

A saved game is named by its letters, so they are kept and only the words are
worked out again.

A puzzle asks for every everyday word its letters make, up to a number that
depends on the way it is played. Over that the ones met least often are left to
be found as extra words, all but those that use every letter. Every other word
the letters make is written beside them, so it is taken when typed. Words that
are never shown are written as sums only. The same sources always give the same
files.

--check compares the result with the shipped files and changes nothing.
--words prints every word a player is asked for, to be read through by hand.
"""

import argparse
import pathlib
import sys
from collections import defaultdict
from itertools import combinations

import words as source

SHORTEST, LETTERS = 4, 7
# Three letters are too few for a word in the game, but the app also uses the
# unlisted sums to keep a shuffle from spelling one of them.
SHORTEST_UNLISTED = 3

ASSETS = source.HERE.parent / "assets"


class Middle:
    """Every word uses the middle letter, and a letter can be used again."""

    name = "middle"
    fewest, most = 15, 32

    def __init__(self, lists):
        self.unlisted = lists.unlisted
        # Filed under the different letters a word uses, so 64 choices of
        # letters are looked up instead of the whole list being tried.
        self.spellings = defaultdict(list)
        for word in lists.valid:
            if len(word) >= SHORTEST and len(set(word)) <= LETTERS:
                self.spellings["".join(sorted(set(word)))].append(word)

    def made(self, letters):
        middle = letters[LETTERS // 2]
        others = sorted(set(letters) - {middle})
        found = []
        for size in range(len(others) + 1):
            for chosen in combinations(others, size):
                found.extend(self.spellings["".join(sorted((*chosen, middle)))])
        return sorted(found)

    def rude(self, letters):
        """Unlisted words in these letters, with or without the middle one.

        Those without it cannot be played, but a shuffle could spell them.
        """
        return sorted(
            word
            for word in self.unlisted
            if len(word) >= SHORTEST_UNLISTED and set(word) <= set(letters)
        )

    @staticmethod
    def whole(word):
        return len(set(word)) == LETTERS


class Once:
    """Each letter is used once in a word."""

    name = "once"
    fewest, most = 9, 24

    def __init__(self, lists):
        self.unlisted = lists.unlisted
        # Filed under its letters in order, so 99 choices of letters are
        # looked up instead of the whole list being tried.
        self.spellings = defaultdict(list)
        for word in lists.valid:
            self.spellings["".join(sorted(word))].append(word)

    def spelled(self, letters, shortest):
        found = set()
        for size in range(shortest, len(letters) + 1):
            for chosen in combinations(sorted(letters), size):
                found.update(self.spellings["".join(chosen)])
        return sorted(found)

    def made(self, letters):
        return self.spelled(letters, SHORTEST)

    def rude(self, letters):
        return [word for word in self.spelled(letters, SHORTEST_UNLISTED) if word in self.unlisted]

    @staticmethod
    def whole(word):
        return len(word) == LETTERS


def asked(made, lists, way):
    """The words to find: the everyday ones, without the least met over `most`."""
    needed = [word for word in made if word in lists.common]
    needed.sort(key=lambda word: (not way.whole(word), lists.common[word], lists.rank[word]))
    if not any(map(way.whole, needed)):
        raise SystemExit(f"no everyday word uses every letter: {needed}")
    needed = set(needed[: way.most])
    if len(needed) < way.fewest:
        raise SystemExit(f"only {len(needed)} words: {sorted(needed)}")
    return needed


def work_out(lists, way):
    puzzles = []
    for letters in source.lines(source.HERE / f"letters-{way.name}.txt"):
        made = way.made(letters)
        needed = asked(made, lists, way)
        others = [word for word in made if word not in needed and word not in lists.unlisted]
        sums = [source.fingerprint(word) for word in way.rude(letters)]
        puzzles.append((letters, needed, others, sums))
    return puzzles


def write(puzzles):
    out = []
    for letters, needed, others, sums in puzzles:
        ordered = sorted(needed, key=lambda word: (len(word), word))
        out.append(
            "|".join(
                (
                    letters,
                    " ".join(ordered),
                    " ".join(others),
                    " ".join(f"{value:08x}" for value in sorted(sums)),
                )
            )
        )
    return "\n".join(out) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--words", action="store_true")
    parser.add_argument("--downloads", type=pathlib.Path, default=pathlib.Path("downloads"))
    options = parser.parse_args()
    lists = source.Words(options.downloads)
    for way in (Middle(lists), Once(lists)):
        puzzles = work_out(lists, way)
        text = write(puzzles)
        asset = ASSETS / f"{way.name}.txt"
        if options.words:
            print(" ".join(sorted({word for _, needed, _, _ in puzzles for word in needed})))
        elif options.check:
            if asset.read_text(encoding="ascii") != text:
                sys.exit(f"{asset.name} is not what the sources give")
            print(f"{asset.name}: {len(puzzles)} puzzles match")
        else:
            asset.write_text(text, encoding="ascii")
            counts = sorted(len(needed) for _, needed, _, _ in puzzles)
            print(
                f"{asset.name}: {len(puzzles)} puzzles, {counts[0]} to {counts[-1]} words, "
                f"{len(text)} bytes"
            )


if __name__ == "__main__":
    main()

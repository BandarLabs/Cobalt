"""Cuts the one typeface of the app out of Noto Serif JP.

    python letters.py NOTO_SERIF_JP_TTF DATA_DIR

It reads the files make.py and kanji.py wrote and keeps every character the
app draws itself: the stories with their readings, the headwords, and the
kanji with their parts and words. It stops with a message if one of them is
not in the source. It needs fonttools.
"""

import glob
import os
import re
import sys

from make import UPRIGHT, typeface


def lines(folder, name, head=1):
    """The lines of a data file after the one with its date."""
    with open(os.path.join(folder, name), encoding="utf8") as file:
        return file.read().split("\n")[head:]


def characters(folder):
    found = set()
    for path in glob.glob(os.path.join(folder, "stories", "*.txt")):
        with open(path, encoding="utf8") as file:
            found |= set(re.sub(r"/[\d+]+", "", file.read()))
    # Meanings are set in the reader's own serif, so only the headword, its
    # reading and its other spelling count.
    for line in lines(folder, "entries.txt"):
        found |= set("".join(line.split("\t")[:3]))
    # A kanji with its readings and parts, without its meanings and strokes.
    for line in lines(folder, "kanji.txt"):
        fields = line.split("\t")
        found |= set("".join(fields[:1] + fields[3:7]))
    for line in lines(folder, "words.txt"):
        for word in filter(None, line.split("\t")):
            found |= set("".join(word.split("|")[:2]))
    for line in lines(folder, "parts.txt", 0):
        found |= set("".join(line.split("\t")[:2]))
    # Both kinds of kana whole, and the Latin letters for the few in the texts.
    found |= {chr(c) for c in range(0x3041, 0x3097)} | {chr(c) for c in range(0x30A1, 0x30FB)}
    found |= {chr(c) for c in range(0x21, 0x7F)} | set(UPRIGHT) | set("・【】")
    return sorted({c for c in found if c > " "} | {" ", "\u00a0", "　"})


def main(noto, folder):
    found = characters(folder)
    out = os.path.join(folder, "CobaltMincho.ttf")
    typeface(noto, found, out)
    print(f"{len(found)} characters, {os.path.getsize(out)} bytes")


if __name__ == "__main__":
    main(*sys.argv[1:])

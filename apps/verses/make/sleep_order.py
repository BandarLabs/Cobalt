#!/usr/bin/env python3
"""Writes src/sleep_order.rs: the poems the sleep page shows, in order.

The app's own Today poem walks the shelf as it is written down, poet by poet,
so one poet runs for days. The sleep page has an order of its own. It holds
only poems that fit on one page whole, and it spreads each poet as evenly as
their share of the list allows.

A poem fits if the page the runtime sets has room for it at capitals of 24
page units or more, on every panel in PANELS. The arithmetic below is that of
`setting` in crates/kobo-ui/src/wallpaper/pages.rs, and has to change with it.

Needs Pillow, and is run by hand from anywhere: python3 sleep_order.py
"""

import random
import re
from collections import Counter
from pathlib import Path

from PIL import ImageFont

APP = Path(__file__).resolve().parent.parent
FONT = APP.parent.parent / "crates/kobo-text/fonts/Literata-Regular.ttf"
PANELS = [(1072, 1448), (758, 1024), (1264, 1680), (1404, 1872), (1448, 1072)]

# Poems that fit and are left out, each for a reason a reader would give.
LEFT_OUT = {
    "tennyson-light-brigade": "the shelf has its first stanza only",
    "yeats-leda": "a rape, on a page anyone in the house may see",
    "housman-eight-oclock": "a hanging",
    "robinson-richard-cory": "a suicide",
    "dickinson-funeral-brain": "a mind breaking down",
    "goldsmith-woman": "tells a wronged woman to die",
    "shakespeare-sonnet-66": "a wish for death",
    "shakespeare-sonnet-129": "lust",
}


def unescape(text):
    return re.sub(
        r"\\(u\{([0-9a-fA-F]+)\}|.)",
        lambda m: chr(int(m[2], 16)) if m[2] else m[1],
        text,
    )


def shelf():
    source = (APP / "src/corpus.rs").read_text()
    poems = []
    for block in source.split("    Poem {\n")[1:]:

        def field(name):
            found = re.search(name + r':\s*"((?:[^"\\]|\\.)*)"', block)
            return unescape(found[1])

        stanzas, stanza = [], None
        body = block[block.index("stanzas: &[") + len("stanzas: &[") :]
        for token in re.finditer(r'"((?:[^"\\]|\\.)*)"|&\[|\]', body, re.S):
            if token[0] == "&[":
                stanza = []
            elif token[0] == "]":
                if stanza is None:
                    break
                stanzas.append(stanza)
                stanza = None
            else:
                stanza.append(unescape(token[1]))
        poems.append(
            {
                "id": field("id"),
                "title": field("title"),
                "author": field("author"),
                "stanzas": stanzas,
            }
        )
    return poems


SHARE = -ImageFont.truetype(str(FONT), 1000).getbbox("H", anchor="ls")[1] / 1000
FACES = {}


def width(text, cap):
    if cap not in FACES:
        FACES[cap] = ImageFont.truetype(str(FONT), cap / SHARE)
    return FACES[cap].getlength(text)


def fits(poem, panel):
    scale = min(panel[0] / 1000, panel[1] / 1350)

    def px(units):
        return round(units * scale)

    lines = [""]
    for stanza in poem["stanzas"]:
        lines += stanza + [""]
    lines = lines[1:-1]
    for size in range(32, 23, -1):
        if max(width(line, px(size)) for line in lines) > px(850):
            continue
        head = size * 3 // 2
        title = [""]
        for word in poem["title"].split():
            longer = (title[-1] + " " + word).strip()
            if not title[-1] or width(longer, px(head)) <= px(850):
                title[-1] = longer
            else:
                title.append(word)
        height = len(title) * (head * 19 // 10)
        height += sum(size * 2 if line else size * 14 // 10 for line in lines)
        if len(title) <= 3 and height <= 1155 - 100:
            return True
    return False


def spread(poems):
    """Each day goes to the poet furthest behind their share, of those not
    seen lately. The seed is fixed so that running this twice changes
    nothing."""
    chance = random.Random(1917)
    waiting = {}
    for poem in poems:
        waiting.setdefault(poem["author"], []).append(poem["id"])
    for ids in waiting.values():
        chance.shuffle(ids)
    share = {author: len(ids) / len(poems) for author, ids in waiting.items()}
    start = {author: chance.random() for author in waiting}
    given = Counter()
    order = []
    for day in range(len(poems)):
        lately = {author for _, author in order[-6:]}
        ready = [a for a in waiting if waiting[a] and a not in lately]
        author = min(ready, key=lambda a: (given[a] + start[a]) / share[a])
        given[author] += 1
        order.append((waiting[author].pop(), author))
    return order


def main():
    poems = shelf()
    ids = {poem["id"] for poem in poems}
    assert not set(LEFT_OUT) - ids, set(LEFT_OUT) - ids
    kept = [
        poem
        for poem in poems
        if poem["id"] not in LEFT_OUT and all(fits(poem, panel) for panel in PANELS)
    ]
    order = spread(kept)
    gap = min(
        next(n for n in range(1, len(order) + 1) if order[(i + n) % len(order)][1] == who)
        for i, (_, who) in enumerate(order)
    )
    assert gap >= 7, gap
    rows = "".join(f'    "{poem}",\n' for poem, _ in order)
    (APP / "src/sleep_order.rs").write_text(
        "//! The poems the sleep page shows, in the order it shows them.\n"
        "//!\n"
        "//! Written by `make/sleep_order.py`, which says how they were chosen and\n"
        "//! which were left out. Do not edit by hand.\n\n"
        f"pub(super) const ORDER: [&str; {len(order)}] = [\n{rows}];\n"
    )
    print(len(order), "poems by", len({who for _, who in order}), "poets, gap", gap)


if __name__ == "__main__":
    main()

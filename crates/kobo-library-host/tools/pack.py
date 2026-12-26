"""Writes and checks a pack, from the description in src/lib.rs.

The samples bundled with Reference are made with this, so that
making them does not need the command line tool. `python3 pack.py FILE` reads
every article, title and link in a pack and says what it found.
"""

import re
import struct
import sys
import unicodedata
import zlib

HERE = __file__.rsplit("/", 2)[0]
CHUNK_TARGET, MAX_BODY, TITLE_BLOCK, MAX_TITLE = 64 * 1024, 160 * 1024, 32 * 1024, 240
FOLDS = {
    ord(letter): plain
    for plain, letters in (
        line.split(" ", 1)
        for line in open(HERE + "/src/folds.txt", encoding="utf8").read().splitlines()
        if not line.startswith("#")
    )
    for letter in letters
}


def fold(title):
    out = []
    for c in title:
        if c in "'`\u2018\u2019\u02bc" or "\u0300" <= c <= "\u036f":
            continue
        if c.isascii():
            out.append(c.lower() if c.isalnum() else " ")
        elif ord(c) in FOLDS:
            out.append(FOLDS[ord(c)])
        else:
            out.append(c.lower() if c.isalnum() or unicodedata.category(c)[0] == "M" else " ")
    return " ".join("".join(out).split()) or title.strip().lower()


def one_line(text):
    return " ".join(text.split())


def clipped(text):
    return text.encode()[:MAX_TITLE].decode("utf8", "ignore").rstrip()


def checksum(data):
    total = 0x811C9DC5
    for byte in data:
        total = ((total ^ byte) * 0x01000193) & 0xFFFFFFFF
    return total


def write(path, meta, articles, titles, contents=()):
    """articles: (title, html). titles: (article, heading, context, title).
    contents: (depth, article or None, heading, title)."""
    out = bytearray(96)

    def put(data):
        at = len(out)
        out.extend(data)
        return (at, len(data))

    records, chunks, chunk = [], [], b""
    for title, html in articles:
        body = (clipped(one_line(title)) + "\n" + html).encode()
        assert len(body) <= MAX_BODY, title
        if chunk and len(chunk) + len(body) > CHUNK_TARGET:
            chunks.append(put(zlib.compress(chunk, 9))[0])
            chunk = b""
        records.append(struct.pack("<4I", len(chunks), len(chunk), len(body), 0))
        chunk += body
    if chunk:
        chunks.append(put(zlib.compress(chunk, 9))[0])
    chunks.append(len(out))

    named = sorted({(fold(clipped(t)), c, a, h, clipped(one_line(t))) for a, h, c, t in titles})
    # Two spellings that are looked up the same way and lead to the same place
    # are one line.
    ordered = [
        (key, t, c, a, h)
        for at, (key, c, a, h, t) in enumerate(named)
        if at == 0 or (named[at - 1][0], *named[at - 1][2:4]) != (key, a, h)
    ]
    blocks, raw, letters = [], "", []
    for place, (key, title, context, article, heading) in enumerate(ordered):
        letter = key[0].upper() if key[0].isalpha() else "#"
        if letter not in [known for known, _ in letters]:
            letters.append((letter, place))
        if not raw:
            blocks.append([0, 0, place, key])
        raw += f"{article}\t{heading}\t{clipped(one_line(context))}\t{title}\n"
        if len(raw.encode()) >= TITLE_BLOCK or place + 1 == len(ordered):
            blocks[-1][:2] = put(zlib.compress(raw.encode(), 9))
            raw = ""
    index = "".join("\t".join(map(str, block)) + "\n" for block in blocks)

    sections = [(0, 0)] * 8
    sections[1] = put(b"".join(records))
    sections[2] = put(struct.pack(f"<{len(chunks)}I", *chunks))
    sections[3] = put(zlib.compress(index.encode(), 9))
    if contents:
        lines = "".join(
            f"{d}\t{'' if a is None else a}\t{h}\t{clipped(one_line(t))}\n" for d, a, h, t in contents
        )
        sections[4] = put(zlib.compress(lines.encode(), 9))
    facts = "".join(f"{key}\t{one_line(str(value))}\n" for key, value in meta.items() if value != "")
    facts += f"articles\t{len(articles)}\ntitles\t{len(ordered)}\n"
    facts += "".join(f"letter\t{letter}\t{place}\n" for letter, place in letters[:48])
    sections[0] = put(zlib.compress(facts.encode(), 9))
    sections[5] = put(b"")
    head = b"COBLIB1\n" + struct.pack("<2I", 1, len(out))
    head += b"".join(struct.pack("<2I", *section) for section in sections)
    head += struct.pack("<I", checksum(head))
    out[: len(head)] = head
    with open(path, "wb") as file:
        file.write(out)
    return len(out)


class Pack:
    def __init__(self, path):
        self.data = open(path, "rb").read()
        data = self.data
        assert data[:8] == b"COBLIB1\n", "this is not a pack"
        assert struct.unpack_from("<2I", data, 8) == (1, len(data)), "the length is wrong"
        assert struct.unpack_from("<I", data, 80)[0] == checksum(data[:80]), "the checksum is wrong"
        self.sections = [struct.unpack_from("<2I", data, 16 + 8 * i) for i in range(8)]
        assert all(at + size <= len(data) for at, size in self.sections)
        self.records = list(struct.iter_unpack("<4I", self.part(1)))
        self.chunks = [n for (n,) in struct.iter_unpack("<I", self.part(2))]
        self.meta = [line.split("\t") for line in self.text(0).splitlines()]
        self.pictures = list(struct.iter_unpack("<2I", self.part(5)))
        self.held = (None, b"")

    def part(self, number):
        at, size = self.sections[number]
        return self.data[at : at + size]

    def text(self, number):
        return zlib.decompress(self.part(number)).decode() if self.sections[number][1] else ""

    def article(self, number):
        chunk, start, length, following = self.records[number]
        if self.held[0] != chunk:
            self.held = (chunk, zlib.decompress(self.data[self.chunks[chunk] : self.chunks[chunk + 1]]))
        title, html = self.held[1][start : start + length].decode().split("\n", 1)
        return title, html, following

    def titles(self):
        for line in self.text(3).splitlines():
            at, size, first, key = line.split("\t", 3)
            block = zlib.decompress(self.data[int(at) : int(at) + int(size)]).decode()
            for place, title in enumerate(block.splitlines()):
                article, heading, context, title = title.split("\t", 3)
                if place == 0:
                    assert fold(title) == key, (title, key)
                yield int(first) + place, int(article), heading, context, title


def check(path):
    pack = Pack(path)
    missing = links = 0
    names = {}
    for number in range(len(pack.records)):
        _, html, _ = pack.article(number)
        names[number] = set(re.findall(r'<span id="([^"]*)"', html))
    for number in range(len(pack.records)):
        _, html, _ = pack.article(number)
        for target, heading in re.findall(r'href="@(\d+)(?:#([^"]*))?"', html):
            links += 1
            assert int(target) < len(pack.records)
            missing += bool(heading) and heading not in names[int(target)]
    keys = []
    for place, article, heading, _, title in pack.titles():
        assert place == len(keys) and article < len(pack.records)
        keys.append(fold(title))
    assert keys == sorted(keys), "the titles are out of order"
    print(f"{path}: {len(pack.data)} bytes, {len(pack.records)} articles, {len(keys)} titles")
    print(f"{links} links, {missing} to headings that are not there, {len(pack.pictures)} pictures")
    for line in pack.meta:
        if line[0] != "letter":
            print("  " + ": ".join(line))


if __name__ == "__main__":
    for path in sys.argv[1:]:
        check(path)

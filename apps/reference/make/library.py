"""Makes the sample library that comes with Reference.

    python3 -I make/library.py KNOTS.zim

KNOTS.zim is `wikipedia_en_knots_maxi`, an archive of the English Wikipedia's
articles about knots, from https://download.kiwix.org/zim/wikipedia/. Python
3.14 or later, for the zstd in its standard library.

A few dozen articles are taken, as text: pictures, reference lists and lists
of further reading are left out, and links that lead outside the sample are
put back to plain words. Each article ends with where it came from.
"""

import compression.zstd
import lzma
import posixpath
import re
import struct
import sys
from pathlib import Path
from urllib.parse import quote, unquote

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "crates/kobo-library-host/tools"))
import clean  # noqa: E402
import pack  # noqa: E402

ARTICLES = """Anchor bend|Ashley's stopper knot|Bend (knot)|Bight (knot)|Bowline|Butterfly loop
Carrick bend|Celtic knot|Cleat hitch|Clove hitch|Constrictor knot|Cow hitch|Diamond hitch
Double bowline|Figure-eight knot|Fisherman's knot|Four-in-hand knot|Gordian Knot|Granny knot
Half hitch|Heaving line knot|Highwayman's hitch|Hitch (knot)|Knot|Lashing (ropework)
Marlinespike hitch|Monkey's fist|Munter hitch|Overhand knot|Prusik|Reef knot|Rolling hitch
Round turn and two half-hitches|Running bowline|Sheepshank|Sheet bend|Shoelace knot|Slip knot
Stopper knot|Surgeon's knot|Taut-line hitch|The Ashley Book of Knots|Timber hitch|Trefoil knot
Trucker's hitch|Turk's head knot|Two half-hitches|Water knot|Whipping knot|Windsor knot
Zeppelin bend"""
LEFT_OUT = {"references", "notes", "citations", "external links", "further reading", "sources",
            "bibliography", "gallery", "footnotes", "notes and references", "see also"}


class Zim:
    """Reads the parts of a ZIM file this needs: https://openzim.org."""

    def __init__(self, path):
        self.file = open(path, "rb")
        head = self.file.read(80)
        magic, _, _ = struct.unpack("<IHH", head[:8])
        assert magic == 72173914, "this is not a ZIM file"
        fields = struct.unpack("<IIQQQQIIQ", head[24:80])
        self.count, clusters, paths, _, places, mimes, _, _, end = fields
        self.file.seek(mimes)
        self.mimes = self.file.read(8192).split(b"\0\0")[0].decode().split("\0")
        self.paths = self.numbers(paths, self.count)
        self.places = self.numbers(places, clusters) + (end,)
        self.held = (None, b"", 4)

    def numbers(self, at, count):
        self.file.seek(at)
        return struct.unpack(f"<{count}Q", self.file.read(8 * count))

    def entry(self, index):
        self.file.seek(self.paths[index])
        data = self.file.read(4096)
        mime, _, space, _ = struct.unpack("<HBcI", data[:8])
        redirect = mime == 0xFFFF
        place = struct.unpack("<I", data[8:12]) if redirect else struct.unpack("<II", data[8:16])
        path, title = data[12 if redirect else 16 :].split(b"\0")[:2]
        kind = "" if redirect else self.mimes[mime]
        return space.decode(), path.decode(), (title or path).decode(), kind, place

    def blob(self, cluster, number):
        if self.held[0] != cluster:
            self.file.seek(self.places[cluster])
            data = self.file.read(self.places[cluster + 1] - self.places[cluster])
            kind, body = data[0] & 15, data[1:]
            if kind == 4:
                body = lzma.LZMADecompressor().decompress(body)
            elif kind == 5:
                body = compression.zstd.ZstdDecompressor().decompress(body)
            self.held = (cluster, body, 8 if data[0] & 16 else 4)
        _, body, width = self.held
        form = "<QQ" if width == 8 else "<II"
        start, end = struct.unpack_from(form, body, number * width)
        return body[start:end].decode()


class Links:
    """Numbers links to articles in the sample, and drops the rest."""

    def __init__(self, numbers, redirects):
        self.numbers, self.redirects, self.base = numbers, redirects, ""

    def link(self, href):
        if "://" in href:
            return None
        address, _, fragment = href.partition("#")
        if not address:
            return None
        path = posixpath.normpath(posixpath.join(posixpath.dirname(self.base), unquote(address)))
        number = self.numbers.get(self.redirects.get(path, path))
        if number is None:
            return None
        return f"@{number}" + (f"#{unquote(fragment)}" if fragment else "")

    def picture(self, _):
        return None


def shortened(html):
    """Leaves out the sections that are only lists of sources."""
    parts = re.split(r"(?=<h2>)", html)
    kept = []
    for part in parts:
        heading = re.match(r"<h2>(.*?)</h2>", part)
        name = re.sub("<[^>]*>", "", heading[1]).strip().lower() if heading else ""
        if name not in LEFT_OUT:
            kept.append(part)
    html = "".join(kept)
    html = re.sub(r"<sup>\[[^\]<]*\]</sup>", "", html)
    html = re.sub(r"<figcaption>.*?</figcaption>", "", html)
    # What was said of pictures that are not here: page numbers after a mark,
    # the line over a box of facts, and the numbered names under a drawing.
    html = re.sub(r"<sup>: [^<]*</sup>", "", html)
    html = re.sub(r"(<p><b>[^<]*</b></p>)<p>(?:(?!</p>).)*</p>(?=<table>)", r"\1", html)
    html = re.sub(r"<ol>(?:<li>[^<]{1,45}</li>)+</ol>(?=<h|$)", "", html)
    html = re.sub(r"<ol>(?:<li>(?:(?!</li>).)*ABoK(?:(?!</li>).)*</li>)+</ol>", "", html)
    # "For other uses, see", when none of those is in the sample.
    html = re.sub(r"^<p><i>[^<]*</i></p>", "", html)
    # Names that only the list of sources pointed back to.
    html = re.sub(r'<span id="cite_[^"]*"></span>', "", html)
    # A heading over nothing, left when what stood under it was a gallery.
    bare = re.compile(r"<h([2-6])>(?:(?!</h).)*</h[2-6]>(?=<h([2-6])>|$)")
    drop = lambda found: "" if not found[2] or found[2] <= found[1] else found[0]
    while (again := bare.sub(drop, html)) != html:
        html = again
    return html


def main(archive):
    zim = Zim(archive)
    pages, redirects, facts = {}, {}, {}
    entries = [zim.entry(index) for index in range(zim.count)]
    for space, path, title, kind, place in entries:
        if space == "M":
            facts[path] = zim.blob(*place) if kind.startswith("text") else ""
        elif space == "C" and not kind:
            target = entries[place[0]]
            redirects[path] = target[1]
        elif space == "C" and kind.startswith("text/html"):
            pages[title] = (path, place)
    wanted = [title.strip() for title in ARTICLES.replace("\n", "|").split("|")]
    missing = [title for title in wanted if title not in pages]
    assert not missing, missing
    numbers = {pages[title][0]: number for number, title in enumerate(wanted)}
    links = Links(numbers, redirects)
    articles, titles = [], []
    for number, title in enumerate(wanted):
        path, place = pages[title]
        links.base = path
        page = clean.clean(zim.blob(*place), links)
        url = "https://en.wikipedia.org/wiki/" + quote(path, safe="()_/'")
        source = (
            f'<hr><p><small>From the Wikipedia article \u201c<a href="{url}">{title}</a>\u201d, by '
            "its contributors, under CC BY-SA 4.0. Shortened: pictures and lists of sources are "
            "left out.</small></p>"
        )
        articles.append((title, f"<h1>{title}</h1>" + shortened(page.html) + source))
        titles.append((number, "", "", title))
    for space, path, title, kind, _ in entries:
        number = numbers.get(redirects.get(path, "")) if space == "C" and not kind else None
        if number is not None and pack.fold(title) != pack.fold(wanted[number]):
            titles.append((number, "", wanted[number], title))
    out = HERE.parent / "sample/knots.pack"
    meta = {
        "title": "Knots",
        "language": "en",
        "date": facts.get("Date", ""),
        "creator": "Wikipedia contributors",
        "publisher": facts.get("Publisher", ""),
        "licence": "CC BY-SA 4.0",
        "source": "en.wikipedia.org",
        "description": "Knots, hitches and bends, how each is tied and what it is for.",
        "front": wanted.index("Knot"),
    }
    pack.write(out, meta, articles, titles)
    pack.check(out)


if __name__ == "__main__":
    main(sys.argv[1])

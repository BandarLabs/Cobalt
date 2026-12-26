#!/usr/bin/env python3
"""Makes everything in ../data from the published catalogues.

    python3 build.py DOWNLOADS

DOWNLOADS is a folder holding, under the names their publishers give them:

    hygdata_v41.csv             HYG star database 4.1, CC BY-SA 4.0
                                github.com/astronexus/HYG-Database, hyg/CURRENT
    constellations.json         names and label positions, BSD-3-Clause
    constellations.lines.json   constellation figures, BSD-3-Clause
                                github.com/ofrohn/d3-celestial, data
    NGC.csv, addendum.csv       OpenNGC, CC BY-SA 4.0
                                github.com/mattiaverga/OpenNGC, database_files
    milkyway_2020_4k.exr        NASA/Goddard Scientific Visualization Studio,
                                Deep Star Maps 2020, svs.gsfc.nasa.gov/4851,
                                Gaia DR2: ESA/Gaia/DPAC
    ne_10m_populated_places_simple.geojson
                                Natural Earth, public domain

Needs numpy. The tables are plain enough to read in an editor except for the
stars and the Milky Way, which are packed because the reader unpacks them
every time the app opens.
"""

import csv
import json
import struct
import sys
import unicodedata
import zlib
from pathlib import Path

import numpy as np

DOWNLOADS = Path(sys.argv[1])
DATA = Path(__file__).resolve().parent.parent / "data"

# Fainter than anybody sees from a dark place, so a close view is never short
# of a star that is really there.
FAINTEST = 6.5

# The deep sky objects a person can find without a telescope, chosen by hand:
# OpenNGC name, kind and the name printed on the chart. An empty name draws
# the mark alone. The positions come from OpenNGC, never from this list.
OBJECTS = [
    ("Mel022", "cluster", "Pleiades"),
    ("NGC0224", "galaxy", "Andromeda Galaxy"),
    ("NGC0598", "galaxy", "M33"),
    ("NGC0869", "cluster", "Double Cluster"),
    ("NGC0884", "cluster", ""),
    ("NGC1039", "cluster", "M34"),
    ("NGC1960", "cluster", "M36"),
    ("NGC1976", "nebula", "Orion Nebula"),
    ("NGC2099", "cluster", "M37"),
    ("NGC2168", "cluster", "M35"),
    ("NGC2287", "cluster", "M41"),
    ("NGC2422", "cluster", "M47"),
    ("NGC2632", "cluster", "Beehive"),
    ("NGC2682", "cluster", "M67"),
    ("IC2391", "cluster", ""),
    ("IC2602", "cluster", "Southern Pleiades"),
    ("NGC3372", "nebula", "Carina Nebula"),
    ("NGC3532", "cluster", "Wishing Well Cluster"),
    ("NGC4755", "cluster", "Jewel Box"),
    ("NGC5139", "globular", "Omega Centauri"),
    ("NGC5272", "globular", "M3"),
    ("NGC5904", "globular", "M5"),
    ("NGC6121", "globular", "M4"),
    ("NGC6205", "globular", "M13"),
    ("NGC6341", "globular", "M92"),
    ("NGC6405", "cluster", "M6"),
    ("NGC6475", "cluster", "M7"),
    ("NGC6523", "nebula", "Lagoon Nebula"),
    ("NGC6656", "globular", "M22"),
    ("NGC6705", "cluster", "M11"),
    ("NGC7078", "globular", "M15"),
    ("NGC7089", "globular", "M2"),
    ("NGC7092", "cluster", "M39"),
    ("NGC0104", "globular", "47 Tucanae"),
    ("ESO056-115", "galaxy", "Large Magellanic Cloud"),
    ("NGC0292", "galaxy", "Small Magellanic Cloud"),
]

# The English meanings the International Astronomical Union prints beside its
# 88 names, wherever the catalogue above has the Latin again or a nickname.
MEANINGS = {
    "And": "Chained Maiden", "Aqr": "Water Bearer", "Cae": "Engraving Tool",
    "Cap": "Sea Goat", "Cas": "Seated Queen", "Cep": "King", "Cir": "Compasses",
    "Cru": "Southern Cross", "Del": "Dolphin", "Dor": "Swordfish",
    "Equ": "Little Horse", "Eri": "River", "Hor": "Pendulum Clock",
    "Hya": "Female Water Snake", "Hyi": "Male Water Snake", "Lib": "Scales",
    "Men": "Table Mountain", "Nor": "Carpenter's Square", "Oph": "Serpent Bearer",
    "Ori": "Hunter", "Peg": "Winged Horse", "Per": "Hero", "Pic": "Painter's Easel",
    "Pyx": "Mariner's Compass", "Ret": "Reticle", "Sco": "Scorpion",
    "Scl": "Sculptor", "UMa": "Great Bear", "UMi": "Little Bear", "Psc": "Fishes",
    "Lep": "Hare", "Vul": "Fox", "LMi": "Lesser Lion", "CMa": "Greater Dog",
    "CMi": "Lesser Dog", "Cet": "Sea Monster",
}

GREEK = {
    "Alp": "α", "Bet": "β", "Gam": "γ", "Del": "δ", "Eps": "ε", "Zet": "ζ",
    "Eta": "η", "The": "θ", "Iot": "ι", "Kap": "κ", "Lam": "λ", "Mu": "μ",
    "Nu": "ν", "Xi": "ξ", "Omi": "ο", "Pi": "π", "Rho": "ρ", "Sig": "σ",
    "Tau": "τ", "Ups": "υ", "Phi": "φ", "Chi": "χ", "Psi": "ψ", "Ome": "ω",
}


def rows(name, delimiter=","):
    with open(DOWNLOADS / name, encoding="utf-8") as handle:
        return list(csv.DictReader(handle, delimiter=delimiter))


def vector(ra, dec):
    ra, dec = np.radians(ra), np.radians(dec)
    return np.stack([np.cos(dec) * np.cos(ra), np.cos(dec) * np.sin(ra), np.sin(dec)], -1)


def stars():
    """Every star to FAINTEST, brightest first, and any fainter figure star."""
    kept = [
        (float(r["mag"]), float(r["ra"]) * 15.0, float(r["dec"]), r)
        for r in rows("hygdata_v41.csv")
        if r["id"] != "0" and float(r["mag"]) <= 7.0
    ]
    kept.sort(key=lambda star: (star[0], star[1]))
    sky = vector(np.array([s[1] for s in kept]), np.array([s[2] for s in kept]))
    figures, used = [], set()
    lines = json.loads((DOWNLOADS / "constellations.lines.json").read_text(encoding="utf-8"))
    for feature in lines["features"]:
        runs = []
        for run in feature["geometry"]["coordinates"]:
            found = []
            for ra, dec in run:
                near = sky @ vector(ra, dec)
                index = int(near.argmax())
                apart = np.degrees(np.arccos(min(1.0, float(near[index]))))
                assert apart < 0.02, (feature["id"], ra, dec, apart)
                found.append(index)
                used.add(index)
            runs.append(found)
        figures.append((feature["id"], runs))
    order = [i for i, s in enumerate(kept) if s[0] <= FAINTEST or i in used]
    place = {old: new for new, old in enumerate(order)}
    packed = bytearray()
    names = []
    for old in order:
        mag, ra, dec, row = kept[old]
        packed += struct.pack(
            "<HhB",
            round(ra / 360.0 * 65536) % 65536,
            round(dec / 90.0 * 32767),
            round((mag + 2.0) * 25.0),
        )
        letter = GREEK.get(row["bayer"].split("-")[0], "") if row["bayer"] else ""
        if row["proper"] or (letter and "-" not in row["bayer"] and mag <= 5.0):
            names.append(f"{place[old]}\t{row['proper']}\t{letter}\t{row['con']}")
    (DATA / "stars.bin").write_bytes(packed)
    (DATA / "star-names.tsv").write_text("\n".join(names) + "\n", encoding="utf-8")
    return figures, place


def constellations(figures, place):
    """Name, meaning, prominence, label position and figure, one to a line."""
    described = json.loads((DOWNLOADS / "constellations.json").read_text(encoding="utf-8"))
    lines = {}
    for ident, runs in figures:
        lines.setdefault(ident, []).extend(runs)
    out = []
    for feature in described["features"]:
        ident, about = feature["id"], feature["properties"]
        ra, dec = feature["geometry"]["coordinates"]
        runs = lines.get(ident, [])
        if ident == "Ser":
            # The Serpent is one constellation in two pieces, one either side
            # of the man who holds it. The figure gives the head's run first.
            runs = runs[:1] if about["name"].endswith("Caput") else runs[1:]
        drawn = " ".join(",".join(str(place[i]) for i in run) for run in runs)
        out.append(
            "\t".join(
                [ident, about["name"], MEANINGS.get(ident, about["en"]), about["rank"],
                 f"{ra % 360:.2f}", f"{dec:.2f}", drawn]
            )
        )
    (DATA / "constellations.tsv").write_text("\n".join(out) + "\n", encoding="utf-8")


def objects():
    known = {r["Name"]: r for r in rows("NGC.csv", ";") + rows("addendum.csv", ";")}
    out = []
    for name, kind, label in OBJECTS:
        row = known[name]
        h, m, s = (float(part) for part in row["RA"].split(":"))
        sign = -1 if row["Dec"].startswith("-") else 1
        d, am, asec = (float(part) for part in row["Dec"].lstrip("+-").split(":"))
        ra = (h + m / 60 + s / 3600) * 15
        dec = sign * (d + am / 60 + asec / 3600)
        out.append(f"{kind}\t{ra:.3f}\t{dec:.3f}\t{label}")
    (DATA / "objects.tsv").write_text("\n".join(out) + "\n", encoding="utf-8")


def exr(path):
    """The brightness plane of a scanline OpenEXR file with zip compression."""
    raw = path.read_bytes()
    at, header = 8, {}
    while raw[at]:
        end = raw.index(b"\0", at)
        name, at = raw[at:end].decode(), end + 1
        at = raw.index(b"\0", at) + 1
        size = struct.unpack_from("<i", raw, at)[0]
        header[name] = raw[at + 4 : at + 4 + size]
        at += 4 + size
    at += 1
    assert header["compression"] == b"\x03"
    planes, spot, channels = {}, 0, header["channels"]
    while channels[spot]:
        end = channels.index(b"\0", spot)
        assert struct.unpack_from("<i", channels, end + 1)[0] == 1, "half floats only"
        planes[channels[spot:end].decode()] = None
        spot = end + 17
    x0, y0, x1, y1 = struct.unpack("<4i", header["dataWindow"])
    width, height = x1 - x0 + 1, y1 - y0 + 1
    for name in planes:
        planes[name] = np.zeros((height, width), np.float32)
    for offset in struct.unpack_from(f"<{(height + 15) // 16}Q", raw, at):
        top, size = struct.unpack_from("<ii", raw, offset)
        block = raw[offset + 8 : offset + 8 + size]
        rows_here = min(16, height - top)
        if size < len(planes) * 2 * width * rows_here:
            steps = np.frombuffer(zlib.decompress(block), np.uint8).astype(np.int64)
            steps = (np.concatenate([steps[:1], steps[1:] - 128]).cumsum() & 255).astype(np.uint8)
            half = (len(steps) + 1) // 2
            joined = np.empty(len(steps), np.uint8)
            joined[0::2], joined[1::2] = steps[:half], steps[half:]
            block = joined.tobytes()
        spot = 0
        for row in range(rows_here):
            for name in planes:
                planes[name][top + row] = np.frombuffer(block, np.float16, width, spot)
                spot += 2 * width
    return 0.2126 * planes["R"] + 0.7152 * planes["G"] + 0.0722 * planes["B"]


def milky_way():
    """One byte to a square degree: right ascension across, north at the top.

    The picture runs right to left with 0h in the middle, and holds far more
    range than a page. It is averaged to a degree, taken as a logarithm, and
    cut so that the empty sky either side of the band is exactly nothing."""
    light = exr(DOWNLOADS / "milkyway_2020_4k.exr")
    height, width = light.shape
    light = np.roll(light[:, ::-1], width // 2, axis=1)
    small = np.zeros((180, 360))
    for y in range(180):
        band = light[int(y * height / 180) : int((y + 1) * height / 180)].mean(0)
        for x in range(360):
            small[y, x] = band[int(x * width / 360) : int((x + 1) * width / 360)].mean()
    kernel = np.array([1.0, 4.0, 6.0, 4.0, 1.0]) / 16.0
    for _ in range(2):
        small = sum(np.roll(small, k - 2, 1) * w for k, w in enumerate(kernel))
        padded = np.pad(small, ((2, 2), (0, 0)), mode="edge")
        small = sum(padded[k : 180 + k] * w for k, w in enumerate(kernel))
    level = np.log(np.maximum(small, 1e-5))
    low, high = np.log(0.030), np.log(0.36)
    level = np.clip((level - low) / (high - low), 0.0, 1.0)
    (DATA / "milky-way.bin").write_bytes(bytes((level * 255).round().astype(np.uint8)))


def plain(text):
    """Letters without their accents, for finding a town by typing."""
    return "".join(
        letter for letter in unicodedata.normalize("NFD", text) if not unicodedata.combining(letter)
    )


# Letters the reader's faces have no shape for. A town spelled with one is
# listed in plain letters, because an empty box is not a name.
NOT_IN_THE_FACE = set("ơșțṬạảẩắằệịốồớỹ")


def places():
    found = json.loads(
        (DOWNLOADS / "ne_10m_populated_places_simple.geojson").read_text(encoding="utf-8")
    )
    out = {}
    for feature in found["features"]:
        about = feature["properties"]
        name = (about["name"] or "").replace("\u200e", "").strip()
        country = (about["adm0name"] or "").strip()
        if not name or not country:
            continue
        spelled = (about["nameascii"] or plain(name)).strip()
        if NOT_IN_THE_FACE & set(name):
            name = spelled
        key = (name, country, round(about["latitude"]), round(about["longitude"]))
        people = int(about["pop_max"] or 0)
        line = (
            -people,
            f"{name}\t{spelled if spelled != name else ''}\t{country}"
            f"\t{about['latitude']:.2f}\t{about['longitude']:.2f}",
        )
        if key not in out or line < out[key]:
            out[key] = line
    # The largest first, so the town somebody means is at the top of a search.
    text = "\n".join(line for _, line in sorted(out.values()))
    (DATA / "places.tsv").write_text(text + "\n", encoding="utf-8")


if __name__ == "__main__":
    DATA.mkdir(exist_ok=True)
    constellations(*stars())
    objects()
    milky_way()
    places()
    for made in sorted(DATA.iterdir()):
        print(made.name, made.stat().st_size)

#!/usr/bin/env python3
"""Makes the reader that drive-reading.kobo starts from, with two papers on it.

    python3 -I tools/shelf.py PICTURE.jpg

PICTURE.jpg is pbio.0030030.g001.jpg, the one figure of PMC539064, from

    https://pmc-oa-opendata.s3.amazonaws.com/PMC539064.1/

One paper is kept with its figure and the other only as text, which are the
two ways a paper can be on the reader. Both are made by jats.py from the
copies under fixtures/papers.
"""
import hashlib, pathlib, re, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
APP = HERE.parent
STORE = "https://pmc-oa-opendata.s3.amazonaws.com"
DATA = APP / "fixtures/shelf/cobalt-sim-data/openpapers"
STATE = APP / "fixtures/shelf/cobalt-sim-state/openpapers"

PAPERS = [
    (539064, "kept", "The Evolution of Self-Fertile Hermaphroditism: The Fog Is Clearing", "", "PLoS biology", "28 December 2004", "CC BY 4.0", "10.1371/journal.pbio.0030030"),
    (6323098, "read", "Tacca khanhhoaensis V.S. Dang & Vuong (Taccaceae), a new species from southern Vietnam", "Dang VS, Truong BV, Nguyen TPT, Nghia Son Hoang", "PhytoKeys", "31 December 2018", "CC0", "10.3897/phytokeys.114.29367"),
]


def page(number, authors, journal, date, licence):
    made = subprocess.run([sys.executable, "-I", HERE / "jats.py", APP / f"fixtures/papers/PMC{number}.xml"], capture_output=True, text=True, check=True).stdout.rstrip("\n")
    title, rest = made.split("\n", 1)
    head = f"<p>{authors}</p>\n" if authors else ""
    return f"{title}\n{head}<p><small>{journal} {date[-4:]}. Licence: {licence}. Set as pages for this reader.</small></p>\n{rest}\n"


def main(picture):
    DATA.mkdir(parents=True, exist_ok=True)
    STATE.mkdir(parents=True, exist_ok=True)
    library = "openpapers-1\n"
    for number, how, title, authors, journal, date, licence, doi in PAPERS:
        html = page(number, authors, journal, date, licence)
        size = len(html.encode())
        origin = f"{STORE}/PMC{number}.1/"
        library += "\t".join([how, str(number), title, authors, journal, date, licence, doi, ""]) + "\n"
        if how == "read":
            (DATA / f"text-{number}").write_text(f"openpapers-1 {size} {origin}\n{html}")
            continue
        name = re.search(r'<img src="([^"]*)"', html).group(1)
        kept = f"kept-article-v1\n{origin}\n{size}\n{html}{name}\n{len(picture)}\n".encode() + picture
        digest = hashlib.sha256(f"PMC{number}".encode()).hexdigest()[:40]
        (DATA / f"kept-{digest}").write_bytes(kept)
        (STATE / "kept-v1").write_text(f"kept-index-v1\nPMC{number}\t{len(kept)}\n")
    (STATE / "library-v1").write_text(library)


if __name__ == "__main__":
    main(pathlib.Path(sys.argv[1]).read_bytes())

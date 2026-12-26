"""Writes the five samples in `data` from the pages they were read off.

    python3 make/make.py fetch PAGES
    python3 -I make/make.py write PAGES data

`fetch` saves each page once, a few seconds apart as the site asks. `write`
takes the paragraphs out of them, leaves out what the site adds, and stops
when a text does not begin and end where the printed one does.
"""

import html
import json
import pathlib
import re
import sys
import time
import unicodedata
import urllib.parse
import urllib.request

# file, site, pages, and the first and last words; the revision read is printed
SAMPLES = [
    (
        "fr",
        "fr",
        ["Contes du jour et de la nuit (éd. Flammarion, 1885)/La Parure"],
        "C’était une de ces jolies et charmantes filles",
        "Elle valait au plus cinq cents francs !…",
    ),
    ("es", "es", ["El rayo de luna"], "Yo no sé si esto es una historia", "recuperar el juicio."),
    (
        "de",
        "de",
        ["Hänsel und Grethel (1857)"],
        "Vor einem großen Walde wohnte",
        "große Pelzkappe daraus machen.",
    ),
    (
        "it",
        "it",
        [f"Le avventure di Pinocchio/Capitolo {chapter}" for chapter in (1, 2, 3, 4)],
        "# I.",
        "",
    ),
    ("pt", "pt", ["A Cartomante"], "HAMLET observa a Horácio", "estirou-o morto no chão."),
]


PARAGRAPH = (
    r"(?s)<p>(.*?)</p>|<dd>(.*?)</dd>"
    # The line under the number of a chapter, where it is not a paragraph.
    r'|<div class="indent"[^>]*>\s*<span[^>]*>(.*?)</span></div>'
)


def saved(folder, name, at):
    return folder / f"{name}-{at + 1}.json"


def fetch(folder):
    for name, site, pages, _, _ in SAMPLES:
        for at, page in enumerate(pages):
            target = saved(folder, name, at)
            if target.exists():
                continue
            query = urllib.parse.urlencode(
                {"action": "parse", "page": page, "prop": "text|revid", "format": "json"}
            )
            request = urllib.request.Request(
                f"https://{site}.wikisource.org/w/api.php?{query}",
                headers={"User-Agent": "text-fetch/1.0"},
            )
            with urllib.request.urlopen(request, timeout=60) as answer:
                body = answer.read()
            if b'"parse"' not in body[:40]:
                sys.exit(f"{page}: {body[:200]}")
            target.write_bytes(body)
            time.sleep(8)


def words(markup):
    # The numbers of the printed pages stand in the middle of sentences.
    markup = re.sub(r"(?s)<style.*?</style>", "", markup)
    markup = re.sub(r"(?s)\[p\.[^\[\]]*?modifica</a></span>\]", "", markup)
    markup = re.sub(r'(?s)<span class="[^"]*PageNumber.*?</a></b>\s*(?:\]|&#x5d;)</span>', "", markup)
    markup = re.sub(r'(?s)<sup[^>]*class="reference".*?</sup>', "", markup)
    text = html.unescape(re.sub(r"<[^>]+>", "", re.sub(r"<br ?/?>", " ", markup)))
    text = unicodedata.normalize("NFC", text).replace("\u00ad", "")
    # A space that may not break is one to this app too, which breaks lines
    # between words only.
    return " ".join(text.replace("\ufeff", "").replace("\u200b", "").split())


def paragraphs(name, markup):
    for found in re.finditer(PARAGRAPH, markup):
        text = words(found.group(1) or found.group(2) or found.group(3) or "")
        if name == "es":
            # The site has a hyphen for the dash that opens and closes speech.
            text = re.sub(r"^-", "—", text)
            text = re.sub(r"(?<=\s)-(?=\S)", "—", text)
            text = re.sub(r"(?<=\S)-(?=[\s.;,:]|$)", "—", text)
        if re.fullmatch(r"[IVX]+\.?", text):
            text = f"# {text}"
        if text and not text.startswith("<dc:"):
            yield text


def write(folder, out):
    for name, _, pages, first, last in SAMPLES:
        lines = []
        for at, page in enumerate(pages):
            answer = json.loads(saved(folder, name, at).read_text())["parse"]
            print(name, page, "revision", answer["revid"])
            lines.extend(paragraphs(name, answer["text"]["*"]))
        start = next((at for at, line in enumerate(lines) if line.startswith(first)), None)
        end = next(
            (at for at in range(len(lines) - 1, -1, -1) if lines[at].endswith(last)), None
        )
        if start is None or end is None:
            sys.exit(f"{name}: the text does not begin and end as printed")
        lines = lines[start : end + 1]
        text = "\n\n".join(lines) + "\n"
        strange = sorted({letter for letter in text if ord(letter) > 0x17F and letter not in "–—‘’‚“”„…"})
        strange += re.findall(r"[^\n]{0,30}[<>\[\]{}|][^\n]{0,30}", text)
        if strange:
            sys.exit(f"{name}: left over from the page: {strange}")
        (out / f"{name}.txt").write_text(text)
        print(f"  {len(lines)} paragraphs, {len(text.split())} words")


if __name__ == "__main__":
    if sys.argv[1] == "fetch":
        fetch(pathlib.Path(sys.argv[2]))
    else:
        write(pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3]))

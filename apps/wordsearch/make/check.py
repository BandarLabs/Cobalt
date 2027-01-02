"""Checks every word and every sentence in lists.txt against its named source.

Usage: python3 -I make/check.py CACHE_FOLDER

A word passes when it stands as a whole word on one of the Wikipedia pages its
list names; a sentence when every "proof" pattern matches the page it names.
The pages are only read: nothing of them goes in the app. make/sources.json
records the revision of each page that was read, so a later check can tell a
changed list from a changed page.
"""

import json
import pathlib
import re
import sys
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from lists import HERE, SIDE, letters, read  # noqa: E402

API = "https://en.wikipedia.org/w/api.php"


def fetch(titles):
    query = urllib.parse.urlencode(
        {
            "action": "query",
            "format": "json",
            "formatversion": 2,
            "prop": "revisions",
            "rvprop": "ids|content",
            "rvslots": "main",
            "redirects": 1,
            "titles": "|".join(titles),
        }
    ).encode()
    request = urllib.request.Request(
        API, query, {"User-Agent": "word-list-check/1.0 (python-urllib)"}
    )
    # The service asks a client that is told to slow down to wait as long as
    # the reply says, so this waits rather than giving up or pressing on.
    for attempt in range(1, 13):
        try:
            with urllib.request.urlopen(request, timeout=60) as reply:
                return json.load(reply)["query"]
        except urllib.error.HTTPError as error:
            if error.code != 429:
                raise
            time.sleep(int(error.headers.get("Retry-After") or 5) + 5 * attempt)
    raise SystemExit("The service kept asking for a pause. Run this again later.")


def pages(wanted, cache):
    """Every wanted page's text and revision, from the cache where it is there."""
    file = cache / "pages.json"
    held = json.loads(file.read_text()) if file.exists() else {}
    missing = sorted(set(wanted) - set(held))
    for start in range(0, len(missing), 20):
        batch = missing[start : start + 20]
        reply = fetch(batch)
        moved = {}
        for step in reply.get("normalized", []) + reply.get("redirects", []):
            moved[step["from"]] = step["to"]
        found = {page["title"]: page for page in reply["pages"]}
        for title in batch:
            last = title
            while last in moved:
                last = moved[last]
            page = found.get(last, {})
            if "revisions" in page:
                held[title] = {
                    "page": last,
                    "revision": page["revisions"][0]["revid"],
                    "text": page["revisions"][0]["slots"]["main"]["content"],
                }
            elif "missing" in page:
                held[title] = None
        file.write_text(json.dumps(held))
        time.sleep(5)
    return held


def plain(text):
    text = unicodedata.normalize("NFD", text)
    text = "".join(c for c in text if not unicodedata.combining(c))
    text = text.replace("\u2019", "'").replace("\u2013", "-").replace("&nbsp;", " ")
    text = re.sub(r"<ref[^>]*/>|<ref.*?</ref>", " ", text, flags=re.S)
    text = re.sub(r"\[\[(?:[^|\]]*\|)?([^\]]*)\]\]", r"\1 ", text) + "\n" + text
    text = re.sub(r"\{\{(?:convert|cvt)\|([^|}]*)\|([^|}]*)[^}]*\}\}", r"\1 \2", text)
    return re.sub(r"'''?", "", text)


def stands_in(word, text):
    parts = [re.escape(part) for part in re.split(r"[ '-]", plain_word(word)) if part]
    return re.search(r"(?<![a-z])" + r"[\s'_-]*".join(parts) + r"(?:s|es)?(?![a-z])", text, re.I)


def plain_word(word):
    word = unicodedata.normalize("NFD", word)
    return "".join(c for c in word if not unicodedata.combining(c))


def main():
    cache = pathlib.Path(sys.argv[1])
    puzzles = read()
    wanted = [title for p in puzzles for title in [*p["from"], p["fact"]]]
    held = pages(wanted, cache)
    faults, used = 0, {}
    texts = {title: plain(page["text"]) for title, page in held.items() if page}
    for p in puzzles:
        problems = []
        for word in p["words"]:
            if not 3 <= len(letters(word)) <= SIDE:
                problems.append(f"{word}: does not fit")
            seen = [t for t in p["from"] if t in texts and stands_in(word, texts[t])]
            if seen:
                used[held[seen[0]]["page"]] = held[seen[0]]["revision"]
            else:
                problems.append(f"{word}: not on {'; '.join(p['from'])}")
        if p["fact"] not in texts:
            problems.append(f"no page {p['fact']}")
        for proof in p["proof"]:
            match = re.search(proof, texts.get(p["fact"], ""), re.I | re.S)
            if match:
                used[held[p["fact"]]["page"]] = held[p["fact"]]["revision"]
                if "-v" in sys.argv:
                    text = texts[p["fact"]]
                    around = text[max(0, match.start() - 110) : match.end() + 110]
                    print(f"{p['id']}: {' '.join(around.split())}")
            else:
                problems.append(f"no proof {proof!r} on {p['fact']}")
        size = len(letters(p["left"]))
        if not 24 <= size <= 56:
            problems.append(f"sentence of {size} letters")
        for problem in problems:
            print(f"FAULT {p['id']}: {problem}")
        faults += len(problems)
    record = {page: used[page] for page in sorted(used)}
    (HERE / "sources.json").write_text(json.dumps(record, indent=1, ensure_ascii=False) + "\n")
    print(f"{len(puzzles)} lists, {len(used)} pages, {faults} faults")
    sys.exit(bool(faults))


if __name__ == "__main__":
    main()

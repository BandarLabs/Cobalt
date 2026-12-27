#!/usr/bin/env python3
"""Searches public-domain novels for sentences that name a minute.

    python3 -I harvest.py CATALOG.csv WORK_FOLDER [BOOKS]

CATALOG.csv is the catalogue Project Gutenberg publishes for this use
(cache/epub/feeds/pg_catalog.csv). Books come from its public mirrors, one
request at a time to each with a pause between, as it asks of scripts. Only
fiction in English is taken, and only when everybody named as having made it,
translators included, died in 1955 or earlier, so that it is out of copyright
in countries that count seventy years as well as in the United States.

Nothing is kept of a book but the paragraphs that hold a time, where they
start in the text, and the SHA-256 of the text they came from.
"""

import csv
import gzip
import hashlib
import http.client
import json
import pathlib
import queue
import re
import sys
import threading
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import times  # noqa: E402

MIRRORS = [
    "mirror.cs.odu.edu/gutenberg",
    "mirrors.xmission.com/gutenberg",
    "mirror.csclub.uwaterloo.ca/gutenberg",
    "www.mirrorservice.org/sites/ftp.ibiblio.org/pub/docs/books/gutenberg",
    "gutenberg.nabasny.com",
]
PAUSE = 1.5
HANDS = 3
LAST_DEATH = 1955
DIED = re.compile(r"(?:-|d\. ?)(\d{4})\??$")
FIRST = re.compile(r"detective|mystery|railroad|crime|murder|police|spies|criminal|thriller", re.I)
FICTION = re.compile(r"fiction|stories", re.I)
LEAVE = re.compile(r"cookbook|drama|poetry|history and criticism|bible|periodicals", re.I)


def everybody_long_dead(authors):
    people = [person for person in authors.split(";") if person.strip()]
    for person in people:
        person = re.sub(r"\s*\[[^\]]*\]\s*$", "", person).strip()
        died = DIED.search(person)
        if not died or int(died[1]) > LAST_DEATH:
            return False
    return bool(people)

# Writers a reader is likely to know. Their books are
# fetched early and their lines are read first, and that is all it does.
KNOWN = re.compile(
    r"Dickens|Doyle, Arthur|Stevenson, Robert L|Wells, H|Hardy, Thomas|Trollope|Twain|Joyce, James|"
    r"Woolf, V|Chesterton|Bennett, Arnold|James, Henry|Wharton|Conrad, J|Kipling|Collins, Wilkie|"
    r"Eliot, George|Bront|Gaskell|Austen|Thackeray|Freeman, R|Leblanc|Leroux|Verne|Dumas|Hugo, V|"
    r"Dostoy|Tolstoy|Chekhov|Poe, Edgar|Hawthorne|Melville|Crane, Stephen|London, Jack|Fitzgerald, F|"
    r"Lewis, Sinclair|Dreiser|Cather|Lawrence, D|Forster|Mansfield|Jerome, Jerome|Grahame|Stoker|"
    r"Haggard|Buchan|Hope, Anthony|Orczy|Childers|Bierce|Henry, O|Saki|Gissing|Meredith, G|Butler, S|"
    r"Le Fanu|Green, Anna|Rinehart|Biggers|Wallace, Edgar|Hornung|Futrelle|Zangwill|Bramah|Mason, A|"
    r"Zola|Balzac|Flaubert|Maupassant|Galsworthy|Barrie|Alcott|Montgomery, L|Burnett, F|Nesbit|"
    r"Carroll, L|Norris, F|Howells|Tarkington|Ferber|Glaspell|Hichens|Merrick|Pemberton|Oppenheim|"
    r"Le Queux|Morrison, Arthur|Allen, Grant|Merriman|Hudson, W|Jacobs, W|Benson|Bentley, E|Mackenzie",
    re.I,
)


def books(catalog):
    chosen = []
    for row in csv.DictReader(open(catalog, newline="", encoding="utf-8")):
        if row["Type"] != "Text" or row["Language"] != "en":
            continue
        if not FICTION.search(row["Subjects"]) or LEAVE.search(row["Subjects"]):
            continue
        if not everybody_long_dead(row["Authors"]):
            continue
        born = re.search(r"(\d{4})-\d{4}", row["Authors"])
        late = born and int(born[1]) >= 1820
        first = FIRST.search(row["Subjects"]) or KNOWN.search(row["Authors"])
        rank = 0 if first else 1 if late else 2
        chosen.append((rank, hashlib.sha256(row["Text#"].encode()).hexdigest(), row))
    chosen.sort(key=lambda entry: entry[:2])
    return [row for _, _, row in chosen]


class Pace:
    """Lets one request go to a mirror every PAUSE seconds, however many
    connections are waiting on slow answers from it."""

    def __init__(self):
        self.lock = threading.Lock()
        self.next = 0.0

    def wait(self):
        with self.lock:
            now = time.monotonic()
            turn = max(now, self.next)
            self.next = turn + PAUSE
        time.sleep(turn - now)


class Mirror:
    """A connection to one mirror, kept open and asked one thing at a time."""

    def __init__(self, address, pace):
        self.host, _, self.root = address.partition("/")
        self.line = None
        self.pace = pace

    def get(self, path):
        """The status and body of a request, asked again once if the kept
        connection had been closed at the other end."""
        for attempt in (1, 2):
            self.pace.wait()
            try:
                if self.line is None:
                    self.line = http.client.HTTPSConnection(self.host, timeout=60)
                self.line.request(
                    "GET", path, headers={"User-Agent": "book-times/1", "Accept-Encoding": "gzip"}
                )
                reply = self.line.getresponse()
                raw = reply.read()
                if reply.getheader("Content-Encoding") == "gzip":
                    raw = gzip.decompress(raw)
                return reply.status, raw
            except (OSError, http.client.HTTPException):
                self.line = None
                if attempt == 2:
                    raise
        return None, b""

    def book(self, number):
        folder = "/".join(number[:-1]) or "0"
        root = f"/{self.root}" if self.root else ""
        for name in (f"{number}-0.txt", f"{number}.txt", f"{number}-8.txt"):
            status, raw = self.get(f"{root}/{folder}/{number}/{name}")
            if status == 200:
                return name, raw
            if status != 404:
                raise OSError(f"status {status}")
        return None, None


def decode(raw):
    try:
        return raw.decode("utf-8-sig")
    except UnicodeDecodeError:
        return raw.decode("cp1252", errors="replace")


def body(text):
    """The book itself, between the marks that open and close it, and where it
    starts."""
    start = re.search(r"\*\*\* ?START OF.*?\*\*\*", text, re.S)
    end = re.search(r"\*\*\* ?END OF", text)
    first = start.end() if start else 0
    return first, text[first : end.start() if end else len(text)]


def paragraphs(number, text):
    first, words = body(text)
    common = 0
    for match in re.finditer(r"(?:[^\n]+\n?)+", words):
        paragraph = match[0]
        flat = re.sub(r"\s", " ", paragraph)
        found = [item for item in times.find(flat) if times.plausible(flat, item)]
        if not found or len(paragraph) < 60:
            continue
        rare = any(item[3] % 5 for item in found)
        odd = any(item[3] % 15 for item in found)
        if not odd:
            common += 1
            if common > 25:
                continue
        yield {
            "at": first + match.start(),
            "text": paragraph.rstrip("\n"),
            "before": words[max(0, match.start() - 400) : match.start()],
            "after": words[match.end() : match.end() + 250],
            "rare": rare,
        }


def work(mirror, pace, wanted, out, done, lock, counts):
    mirror = Mirror(mirror, pace)
    while True:
        try:
            row = wanted.get_nowait()
        except queue.Empty:
            return
        number = row["Text#"]
        try:
            name, raw = mirror.book(number)
        except Exception as error:  # A mirror that fails is passed over.
            with lock:
                counts["failed"] += 1
                done.write(f"{number}\tfailed\t{error}\n")
            time.sleep(5)
            continue
        found = []
        if raw is not None:
            text = decode(raw).replace("\r\n", "\n")
            if not re.search(r"COPYRIGHTED Project Gutenberg", text[:3000], re.I):
                found = list(paragraphs(number, text))
        with lock:
            counts["read"] += 1
            counts["found"] += len(found)
            for entry in found:
                entry.update(
                    book=number,
                    file=name,
                    title=row["Title"],
                    authors=row["Authors"],
                    subjects=row["Subjects"],
                    sha256=hashlib.sha256(raw).hexdigest(),
                )
                out.write(json.dumps(entry, ensure_ascii=False) + "\n")
            out.flush()
            done.write(f"{number}\t{name}\t{len(found)}\n")
            done.flush()


def main():
    catalog, folder = sys.argv[1], pathlib.Path(sys.argv[2])
    limit = int(sys.argv[3]) if len(sys.argv) > 3 else 3000
    done_path = folder / "done.tsv"
    seen = set()
    if done_path.exists():
        seen = {
            line.split("\t")[0]
            for line in done_path.read_text().splitlines()
            if "\tfailed\t" not in line
        }
    rows = books(catalog)
    print(len(rows), "books qualify")
    wanted = queue.Queue()
    for row in rows[:limit]:
        if row["Text#"] not in seen:
            wanted.put(row)
    lock, counts = threading.Lock(), {"read": 0, "found": 0, "failed": 0}
    with open(folder / "found.jsonl", "a", encoding="utf-8") as out, open(done_path, "a") as done:
        hands = [
            threading.Thread(target=work, args=(mirror, pace, wanted, out, done, lock, counts))
            for mirror, pace in ((mirror, Pace()) for mirror in MIRRORS)
            for _ in range(HANDS)
        ]
        for hand in hands:
            hand.start()
        for hand in hands:
            hand.join()
    print(counts)


if __name__ == "__main__":
    main()

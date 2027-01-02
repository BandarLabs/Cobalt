#!/usr/bin/env python3
"""Writes the sample exports and the saved logs the drive routes start from.

The headings are the ones Goodreads and StoryGraph write. The rows are made up
from public-domain books: nobody's own list is in them.

    python3 apps/readinglog/make/samples.py
"""

import csv
import io
import json
import pathlib

HERE = pathlib.Path(__file__).resolve().parent.parent / "fixtures"

GOODREADS = (
    "Book Id,Title,Author,Author l-f,Additional Authors,ISBN,ISBN13,My Rating,"
    "Average Rating,Publisher,Binding,Number of Pages,Year Published,"
    "Original Publication Year,Date Read,Date Added,Bookshelves,"
    "Bookshelves with positions,Exclusive Shelf,My Review,Spoiler,Private Notes,"
    "Read Count,Owned Copies"
).split(",")
STORYGRAPH = (
    "Title,Authors,Contributors,ISBN/UID,Format,Read Status,Date Added,"
    "Last Date Read,Dates Read,Read Count,Moods,Pace,Character- or Plot-Driven?,"
    "Strong Character Development?,Loveable Characters?,Diverse Characters?,"
    "Flawed Characters?,Star Rating,Review,Content Warnings,"
    "Content Warning Description,Tags,Owned?"
).split(",")

# Title, author, year of the work, pages, binding, shelf, date read, stars.
BOOKS = [
    ("Middlemarch", "George Eliot", 1871, 880, "Paperback", "currently-reading", "", 0),
    ("The Count of Monte Cristo", "Alexandre Dumas", 1846, 1276, "Paperback", "to-read", "", 0),
    ("Bleak House", "Charles Dickens", 1853, 1017, "Paperback", "to-read", "", 0),
    ("The Moonstone", "Wilkie Collins", 1868, 528, "Kindle Edition", "read", "2025/06/11", 4),
    ("Emma", "Jane Austen", 1815, 474, "Hardcover", "read", "2025/01/19", 5),
    ("Dracula", "Bram Stoker", 1897, 418, "Paperback", "read", "2025/02/08", 4),
    ("The Time Machine", "H.G. Wells", 1895, 118, "Paperback", "read", "2025/02/16", 3),
    ("Jane Eyre", "Charlotte Brontë", 1847, 532, "Paperback", "read", "2025/03/22", 5),
    ("Wuthering Heights", "Emily Brontë", 1847, 416, "Hardcover", "read", "2025/04/13", 4),
    ("Persuasion", "Jane Austen", 1817, 249, "Paperback", "read", "2025/05/03", 5),
    ("The War of the Worlds", "H.G. Wells", 1898, 192, "Paperback", "read", "2025/05/18", 3),
    ("Moby-Dick; or, The Whale", "Herman Melville", 1851, 720, "Paperback", "read", "2025/08/30", 4),
    ("Three Men in a Boat (Three Men, #1)", "Jerome K. Jerome", 1889, 185, "Paperback", "read", "2025/09/09", 4),
    ("The Turn of the Screw", "Henry James", 1898, 131, "Paperback", "read", "2025/10/05", 3),
    ("Far from the Madding Crowd", "Thomas Hardy", 1874, 433, "Paperback", "read", "2025/11/02", 4),
    ("Cranford", "Elizabeth Gaskell", 1853, 257, "Hardcover", "read", "2025/12", 5),
    ("The Picture of Dorian Gray", "Oscar Wilde", 1890, 272, "Paperback", "read", "", 4),
    ("Treasure Island", "Robert Louis Stevenson", 1882, 311, "Paperback", "lent-out", "", 0),
]


# Reviews as the services write them, tags and all.
REVIEWS = {
    "Emma": 'Better the second time.<br/><br/>"Badly done, Emma" is still hard to read.',
    "Dracula": "The first four chapters are the best of it.",
}
# Shelves of the owner's own naming, beside the ones every list has.
OWN_SHELVES = {"Emma": "re-read, green-covers", "Jane Eyre": "re-read"}


def written(heading, rows):
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(heading)
    writer.writerows(rows)
    return out.getvalue().encode()


def goodreads():
    rows = []
    for number, book in enumerate(BOOKS, 1):
        title, author, year, pages, binding, shelf, read, stars = book
        first, _, last = author.rpartition(" ")
        rows.append([
            number, title, author, f"{last}, {first}", "", '=""', '=""', stars, "4.00",
            "", binding, pages, year, year, read, "2024/12/01", OWN_SHELVES.get(title, ""), "",
            shelf, REVIEWS.get(title, ""), "", "",
            1 if shelf == "read" else 0, 0,
        ])
    return written(GOODREADS, rows)


def storygraph():
    rows = []
    for title, author, _, _, binding, shelf, read, stars in BOOKS[:10]:
        dates = f"{read[:8]}01-{read}" if len(read) == 10 else read
        form = "digital" if binding == "Kindle Edition" else binding.lower()
        rows.append([
            title, author, "", "", form, shelf, "2024/12/01", read, dates,
            1 if read else 0, "", "", "", "", "", "", "", f"{stars}.0" if stars else "",
            REVIEWS.get(title, ""), "", "", OWN_SHELVES.get(title, ""), "No",
        ])
    return written(STORYGRAPH, rows)


def record(schema, payload):
    whole = {"schema": schema, "version": 1, "payload": payload}
    return json.dumps(whole, ensure_ascii=False, separators=(",", ":")).encode()


def shelf_of(shelf):
    return {"read": "finished", "currently-reading": "reading"}.get(shelf, "to-read")


def kept_books():
    kept = []
    for number, book in enumerate(BOOKS):
        title, author, year, pages, _, shelf, read, stars = book
        entry = {
            "id": number,
            "title": title,
            "author": author,
            "shelf": shelf_of(shelf),
            "added": "2024-12-01",
            "pages": pages,
            "year": year,
        }
        if stars:
            entry["rating"] = stars * 4
        if read:
            entry["readings"] = [["", read.replace("/", "-")]]
        elif shelf == "currently-reading":
            entry["readings"] = [["2025-12-07", ""]]
        kept.append(entry)
    return kept


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    print(path.relative_to(HERE), len(data))


def main():
    write(HERE / "goodreads-sample.csv", goodreads())
    write(HERE / "storygraph-sample.csv", storygraph())
    state = pathlib.Path("cobalt-sim-state/readinglog")
    kept = HERE / "kept" / state
    write(kept / "log.v1", record("reading-log", {"records": 1}))
    write(kept / "books-000", record("reading-log.books", kept_books()))
    words = "piranesi clarke"
    search = HERE / "search" / state
    write(search / "log.v1", record("reading-log", {"records": 0, "words": words}))
    answer = (HERE / "open-library-piranesi.json").read_bytes()
    write(search / "found.v1", words.encode() + b"\n" + answer)


if __name__ == "__main__":
    main()

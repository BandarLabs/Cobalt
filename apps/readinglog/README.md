# Reading Log

A list of the paper books you have read, are reading and want to read. The
Books app knows what you read on this reader. It cannot see the shelf in the
room, and this is where that shelf is kept.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/year.png" alt="A year of books"><br>A year of books</td>
<td width="50%" valign="top"><img width="300" src="screenshots/finished.png" alt="The books finished"><br>The books finished</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/finished-book.png" alt="One book, with its dates and review"><br>One book, with its dates and review</td>
<td width="50%" valign="top"><img width="300" src="screenshots/to-read.png" alt="The books still to read"><br>The books still to read</td>
</tr>
</table>

## How to use it

- **Add a book** with the plus. Type a title or an author, or both, and choose
  the book from Open Library's results. A book Open Library does not have, or
  one added with no Wi-Fi, can be written in by hand.
- Each book is on one of four shelves: **To read**, **Reading**, **Finished**
  or **Set aside**. Moving it to Reading or Finished dates the move. Tap a
  date to change it. When all you remember is the month or the year, step the
  rest down to "not known".
- A finished book can have a rating in half stars and a note.
- **Years** lists the years you finished a book in. A year opens as the books
  on their shelves, in the order you finished them, each as thick as it is
  long. Tap a spine to open the book. A book with no page count is drawn at
  an ordinary thickness and left out of the page total, and the year says so.
- A goal for a year is there only if you set one, from the menu on that year.
  Nothing else is counted, and nothing reminds you to read.
- **Save a copy**, in the menu, prepares the whole log for your computer.
  Collect it with `kobo export --app readinglog --out FOLDER`. There are two
  kinds, described below.

## Bringing a list from Goodreads or StoryGraph

Export your books as a CSV file. On Goodreads this is under My Books, Import
and export. On StoryGraph it is under Manage Account. Then:

```sh
kobo send goodreads_library_export.csv --to readinglog
```

The app shows what the file holds before adding anything. Ebooks and
audiobooks are left out unless you say otherwise, going by the format column.
A book already in the log is filled in from the file and not listed twice. Your
note on it is not replaced, and a review in the file takes the place of the one
in the log. The file is deleted from the reader once its books and reviews are
saved.

What is brought over: title, author, shelf, dates read, date added, rating,
page count, year, binding, both ISBNs, your own shelves or tags, times read,
your review word for word, and Goodreads private notes up to 1,000 bytes. The
number the service has for the book is kept with it. Average ratings,
publishers, moods and content warnings are not brought over. Books on a Goodreads shelf of
your own naming go under Finished if they have been read and under To read if
not.

StoryGraph exports have no page counts, so its books are not in the page
totals until you set one from the book's menu.

## Taking the log somewhere else

- **Reading it** is a Markdown file with every book, date, note and review.
- **Another reading tracker** is a CSV file with the columns of a Goodreads
  export, which many trackers can import. That layout has one date read, so a
  book read more than once goes out with its latest finish and the number of
  times. It has whole stars, so half stars are rounded up. A book you set
  aside goes out on a shelf called `did-not-finish`. A date you know only to
  the month goes out as the month. Average rating, publisher and edition year
  are left empty.

The CSV file is sent as text for now and arrives with a name ending in `.txt`.
Rename it to end in `.csv` before importing it.

Reading Log is not connected with Goodreads or StoryGraph. It reads and writes
their files and never signs in to anything.

## How books are kept

Each book has an identity of its own: its ISBN, its work number on Open
Library where it was found there, and its title and author. What other services
call it is a separate list beside those, by the name of the service, and may be
empty. Nothing in the log depends on that list.

## Limits

- Up to 9,000 books, reviews up to 80 KB each, and files up to 4 MB.
- No covers.
- One search at a time, for the words typed, and only when you ask.

## Permissions

- `network` sends the words you search for to openlibrary.org. Nothing else
  leaves the reader.

## Sources

Search results come from [Open Library](https://openlibrary.org), a project
of the Internet Archive, whose catalogue anyone may search. The recorded
answer in `fixtures/open-library-piranesi.json` is one of theirs, saved on 25
December 2026. The sample exports in `fixtures/` have the real column headings
and made-up rows about public-domain books; `make/samples.py` writes them.

## Development

```sh
cargo test -p kobo-readinglog
python3 scripts/check-apps-sim.py readinglog --all-routes
```

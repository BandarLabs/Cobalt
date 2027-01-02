# Book Clock

Tells the time with a line from a novel that names the minute. At seven
minutes to nine it shows a page like this, set as large as the page allows:

> I looked at the clock; it was **seven minutes to nine**. Another and another
> howl from the dog, followed by loud and furious barking.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/now.png" alt="A line from a novel that names the minute"><br>A line from a novel that names the minute</td>
<td width="50%" valign="top"><img width="300" src="screenshots/line.png" alt="The line for another hour"><br>The line for another hour</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/hour.png" alt="The lines for four in the afternoon"><br>The lines for four in the afternoon</td>
<td width="50%" valign="top"><img width="300" src="screenshots/shelf.png" alt="Some of the books the lines come from"><br>Some of the books the lines come from</td>
</tr>
</table>

## How to use it

- Open it and leave it open. The page changes when the minute does.
- Tap the middle of the page for the menu. Tap an edge, or use the page
  buttons, for another line when there is more than one for the minute. With
  several, a different one comes up each day.
- **Lines by the hour** lists every line for an hour of the day. Tap one to
  read it, and turn the page for the next.
- **The books** has the books by their authors’ surnames, and the lines taken
  from each.
- **Settings** can put the figures over every line. They are written in 24-hour
  or 12-hour time, as chosen under Time in Cobalt Settings.

## How it tells the time

No set of books names every minute. 564 of the 720 minutes on a clock face
have a line here, which covers 1,069 of the 1,440 in a day. For the rest the
last line before it is shown with the real time in figures above, so the page
is never wrong.

A line is kept to the morning or the evening only where its book says which it
is. A line whose book does not say is used for both.

## What it cannot do

- It works only while it is open and the reader is awake. It asks the reader to
  stay awake, and the reader asks you once. With a low battery, or if you say
  no, the reader goes to sleep as usual and the clock stops until you wake it.
  The menu says so when that happens.
- It cannot be the sleep screen.
- Staying awake uses the battery. Keep the reader on its charger for a clock
  that is on all day.

## Permissions

- `keep-awake` keeps the page on while the clock is open. Book Clock has no
  network access.

## The lines

There are 1,476 lines from 1,008 books, all found for this app by searching
novels and stories at [Project Gutenberg](https://www.gutenberg.org/). No list
of quotations made by anyone else was used. The books were published long
enough ago to be in the public domain in the United States, and every author
and translator the catalogue names died in 1955 or earlier, so they are out of
copyright where it lasts for seventy years after a death. Project Gutenberg is
credited as the source and does not endorse this app.

The words are the books' own. Only the line breaks, the marks for italics and
the shapes of quotation marks and dashes were changed. Every line was read
before it went in, and dull, unclear and unkind ones were left out.

`tools/` has what made the set:

- `harvest.py` fetches novels from mirrors, one request every second and a half
  to each, and keeps the paragraphs that name a time.
- `excerpts.py` cuts one to three whole sentences round the time.
- `candidates.py` prints them for reading. `chosen.tsv` is what was chosen, and
  what in the book settles the morning or the evening.
- `build.py` writes `data/lines.tsv`, `data/books.tsv` and `tools/sources.tsv`,
  which has the file and the sha256 for each book.
- `check.py` fetches every book again and proves that each line stands in it
  word for word, names its minute exactly, and is in its half of the day.

```sh
python3 -I tools/check.py
```

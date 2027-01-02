# Old Newspapers

An American newspaper page printed on this day of the year, about a hundred
years ago.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/page.png" alt="A page from this date long ago"><br>A page from this date long ago</td>
<td width="50%" valign="top"><img width="300" src="screenshots/part.png" alt="Part of the page, close enough to read"><br>Part of the page, close enough to read</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/text.png" alt="The page as text"><br>The page as text</td>
<td width="50%" valign="top"><img width="300" src="screenshots/papers.png" alt="The papers of the day"><br>The papers of the day</td>
</tr>
</table>

## How to use it

It opens on a front page from a hundred years ago today when the list has one,
and otherwise from within ten years of that. A different paper takes its turn
each day. Tap any part of the page to read it at about the size it was printed:
a third of the page fills the panel.

- Tap near an edge to move that way. The side buttons go down the columns and
  then to the top of the next ones.
- Tap the middle, or **Larger**, for a fifth of the page instead of a third.
  Pinching works too.
- **Text** shows the words of the part on the panel. A computer read them from
  the picture. Some are wrong and some are missing, and the screen says so.
- **Papers** lists every paper printed on that day in other years. **Choose a
  day** goes to any day of the year.
- **1 of 8** lists the pages of the issue.
- Touch the top edge for the bar with the way out.

It opens where it was left on the same day. On a new day it opens a new page,
and the last one read is at the top of **Papers**.

## What it can open

28,708 issues of 54 papers, printed from 1797 to 1930, with some for every day
of the year. All but one are in English; *El Nuevo Mexicano* is in Spanish.
Most were printed in Washington, Virginia, Delaware, Kansas, Tennessee, Texas,
New Mexico, New Jersey and North Carolina. This is a small part of what the
Library of Congress has: only the batches of scans it names in its own
documentation for developers are listed. `tools/batches.txt` holds their names,
and adding a name there adds its papers.

The pages are shown as they were printed. They use the words of their time and
hold its views, and some will offend.

## Where it comes from

- **Pages, pictures and text**: Chronicling America, Library of Congress and
  the National Endowment for the Humanities (National Digital Newspaper
  Program), fetched from `tile.loc.gov` when a page is opened. The papers were
  published in the United States before 1931 and are in the public domain
  there. Elsewhere the rule may differ.
- **The list of issues** (`src/data/issues.txt`, 43 KB): dates and file names
  taken from the Library's batch lists by `tools/make_index.py`. No newspaper
  text is carried with the application.
- **`fixtures/saved`**: the front page of *The Colored American*, 16 June 1900,
  and its text, from the same place, for the test route.

## Limits

- It needs the network for each new page and part. A whole page is 0.5 to
  0.9 MB and a part about 0.3 MB. The next page and the next part are fetched
  ahead. The Library may take ten seconds or more over a page nobody has asked
  for lately.
- The last page, the last part and the last text are kept on the reader.
- The faintest scans stay hard to read at any size.
- There is no search.

## Making the list again

    python3 tools/make_index.py

It downloads the batch lists (about 30 requests, well within the Library's
limit of 150 a minute) and writes `src/data/issues.txt`. `src/data/papers.txt`
is written by hand: the papers to include, with the town each was printed in.

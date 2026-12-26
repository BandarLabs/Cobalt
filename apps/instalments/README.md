# Instalments

A novel in dated parts of about ten, twenty or thirty minutes, the way many of
them first came out. 797 novels are chosen for the front of the app, 17,716
can be looked for by title and author, and you can send your own.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/front.png" alt="The first page, with the novel of the week"><br>The first page, with the novel of the week</td>
<td width="50%" valign="top"><img width="300" src="screenshots/first-page.png" alt="A part as it is read"><br>A part as it is read</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/schedule.png" alt="When each part comes"><br>When each part comes</td>
<td width="50%" valign="top"><img width="300" src="screenshots/novel.png" alt="A novel and the ways to divide it"><br>A novel and the ways to divide it</td>
</tr>
</table>

## Using it

- **The front** has the novel of the week with its first lines, and the ways
  to the others: ten kinds, by how many days they take, by author, those first
  printed in parts, and a search.
- **A novel's page** says how long it is, where it first came out if that is
  known, and the day you would finish. Schedule sets how long a part is and
  which days you read on. Start reading fetches it once and keeps it on the
  reader.
- **The page of the day** is where the app opens while you are reading one: the
  date, the number of the part, the chapter, how it begins, its minutes and
  what is next.
- Parts end where a chapter or a scene ends whenever one comes near the length
  you chose. At twenty minutes most come out between twelve and thirty.
- A day you miss moves the later dates along by one reading day. There is only
  ever one part to read.
- Read it now opens the next part early. Mark as read finishes a part without
  turning its pages.
- Parts lists every part with its chapter, date and length. A part you have
  read opens again from there. Going on to a later part marks those between as
  left out, and they can still be opened.
- The length and the days can be changed at any time, and take hold with the
  next part.
- Several novels can be on the go, each with its own parts and days.
- In a part, the middle of the page holds the text size, the light, bookmarks,
  highlights, notes and the dictionary.

## Sending your own

    kobo send FILE --to instalments

FILE is an EPUB or a text file of up to 4 MB, and not one locked to a shop. The
app takes it in the next time it is opened, cuts it into parts and shows its
page. An EPUB is cut by its own headings and list of contents. A text file goes
through the same rules as one from Project Gutenberg.

## The novels

`make/chosen.tsv` lists the chosen ones with their numbers at Project
Gutenberg. They were picked from lists of well-known novels and from what is
fetched there most, and every file was read by the app's own rules. The search
covers what Project Gutenberg's catalogue has in English on its shelf of
novels, without issues of magazines, single volumes of what can be had whole,
and pieces too short to divide. Those have not been read one by one, so the days they take are
worked out from the size of the file and are given as about so many.

Where a novel first came out in parts is known for 83 of them. For
twelve in `src/novels.txt` and ten in `make/serials.tsv` it was read in the
novel's article on Wikipedia, and for the others in
[At the Circulating Library](https://www.victorianresearch.org/atcl/): A
Database of Victorian Fiction, 1837 to 1901, by Troy J. Bassett, used under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Only the magazines
and the years were taken, with the names shortened. The parts here are divided
by us, by length, and are not the parts of the first printing.

## How a file is made into a book

Project Gutenberg's files are typed by many hands and no two are laid out the
same. `src/whole.rs` takes away the licence, the title page, the list of
contents, notes by whoever typed it, captions and footnotes, and finds the
chapters by their headings. A novel with no chapters is still cut into parts by
time, at the ends of paragraphs.

How well that goes was measured twice, in December 2026.

- The 797 chosen novels, 96 million words, were all put through the rules, and
  after the rules were put right all of them again. The first time, about 45 went
  wrong: most began with somebody's introduction or a list of contents, and some
  lost a part of their text. Now all 797 are kept and none begins with a piece
  about the novel. Eleven of them open where no rule would look, so their first
  words are written down in `src/whole.rs`. Twelve have no chapters that can be
  found and are cut by time alone.
- 76 others were then drawn by lot from the search, as nobody had looked at
  them. Two were too short to divide, and pieces of that size have since been
  taken out of the search. The other 74 came out whole and began where they
  should, one of them with a line of its title page left on. In four the chapters
  are partly wrong: a motto or half a title taken for a heading, or a number
  missed. Ten have no chapters, most of them novellas, and are cut by time.

`make/sample.sh` repeats the reading, a few files at a time.

## Sources and licences

No novel comes with the app. Each is fetched from
[Project Gutenberg](https://www.gutenberg.org) as plain text, from the main
site or, when that does not answer, from the copy it keeps for programs.

Public domain means that nobody holds the rights any more, so the text can be
read, copied and given away freely. Project Gutenberg checks this for the
United States, where it holds for books published before 1931. Other countries
count from the death of the writer or the translator, so some of these novels
are still protected there. If you are outside the United States, check the law
where you are before you fetch one.

Project Gutenberg also gives out some books that are under copyright, with the
owner's permission. Its feed says which, and all 65 of those in English on the
shelf of novels are left out of the search. The app looks in the file as well,
and keeps nothing that says it is under copyright.

Titles, authors and sizes are from Project Gutenberg's catalogue and feed for
programs, packed to 0.4 MB by `make/catalogue.py`.

The text of The Hound of the Baskervilles in `fixtures/reading` and the first
four chapters of The Time Machine in `fixtures/sent` are used only for testing.
They are from Project Gutenberg's files 2852 and 35, with the licence and the
markup taken away.

## Limits

- Pictures in the files are left out, and so are footnotes and their numbers.
- Minutes are worked out at 240 words a minute.
- Some files do not name a translator, and then the app does not either.
- Dates follow the reader's own clock. A reader that does not know the date
  shows the parts without any.
- An app cannot remind you while the reader is asleep. The part is there when
  the app is opened.

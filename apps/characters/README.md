# Characters

Who is who in a long novel, as far as you have read. Say which chapter you have
finished, and the people you have met by then are listed, most of them with a
sentence of the book that names them. Nobody is shown before their chapter,
and nothing on any screen says that somebody is still to come.

There are 1,148 novels in the app, by 268 authors, with 34,499 people in them.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/front.png" alt="The first page, with famous novels"><br>The first page, with famous novels</td>
<td width="50%" valign="top"><img width="300" src="screenshots/cast.png" alt="The people met so far"><br>The people met so far</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/person.png" alt="One person, told only as far as you have read"><br>One person, told only as far as you have read</td>
<td width="50%" valign="top"><img width="300" src="screenshots/chapters.png" alt="How far you have read"><br>How far you have read</td>
</tr>
</table>

## How to use it

- The first page has the novel you are reading and the famous ones. **Find a
  novel** looks through titles and authors; **Titles A to Z** and **Authors**
  have letters to jump by.
- Open a novel and tap **Chapter 1 read** when you have read it. The people who
  are new in that chapter come first, then the others who are in it, then
  everybody you met before. Go on a chapter at a time, or tap **Go to a
  chapter**.
- Some novels, such as Mrs. Dalloway, have no chapters. Those are counted in
  tenths of their length: tap **30% read** when you are that far. A reader
  shows how much of a book has been read.
- Tap a person for their other names, sentences of the book that name them,
  how often they have been named in each chapter up to yours, and a note of your
  own.
- **Find a name** looks through every name a person has gone by so far. Accents
  can be left out. A name you have not come to yet gets the same answer as one
  that is not in the book.
- Going back a chapter hides what the later chapter told you, for a second
  reading or for a friend.
- **Add a person** puts somebody of your own in any list. They are kept from
  the chapter you are at, so they wait for that chapter too.
- **Add a novel** takes any other novel. Send the book itself and its list is
  made on the reader, or start an empty one. **Save a copy**, in
  the menu of such a list, prepares it for your computer: collect it with
  `kobo export --app characters --out FOLDER`.

Everything works with no Wi-Fi.

## Where the lists come from

The texts are Project Gutenberg's. The novels were chosen by
`make/famous.txt` and `make/authors.txt`, and `make/novels.tsv` has the number
of every one: `https://www.gutenberg.org/ebooks/NUMBER`. They are in the public
domain in the United States. Some are still in copyright elsewhere; what the
app has of any novel is names, counts, and at most four sentences for each
person.

Except for the novels written by hand, below, nothing in these lists was
written for the app. `src/extract` cuts a novel into its chapters, finds the
people in it, joins the names one person goes by, and quotes a sentence that
names each of them, word for word: the first, or a later one where the first
says nothing of them. It is shown from its own chapter on.
A name counts from the chapter it is first printed in. The same code reads a
novel sent to the reader.

A novel whose chapters are not marked, are numbered again under parts that have
no names, or are each as long as a short novel, is cut into ten pieces of a
length, as 107 are here. Somebody named on the line between two pieces belongs to
the later one, so nobody is shown early.

### How good they are

Rules make mistakes that a person would not, so they were measured.

- Against the ten lists written by hand, the rules found 463 of 519 people, 89
  in 100. Of the 760 people they listed, 5 had been joined with somebody else.
- Of 100 people taken at random from all the novels, and checked against their
  sentences, four were wrong: a cow, a house, a street, and two sisters listed
  as one with their father. Rules have been added against three of them.
- Of another 60, from novels not looked at before, two were wrong: a writer
  whose book somebody reads, and a woman called by the wrong surname. Famous
  writers, generals and ministers are now left out unless they are seen to do
  something in the novel.
- Of 180 more, in four samples from novels not looked at before, two were
  wrong, one of them a word from "the Five Towns", two were doubtful and three
  were listed twice under two names.
- Of a last 60 from the whole app, four were wrong: Kitty Bennet's own name,
  Catherine, given to Lady Catherine de Bourgh, a professor joined with a
  captain, a Don Juan somebody is compared to, and "Jerusalem-farers". All four
  were put right, and Don Juan and Don Quixote were taken off 19 novels that
  only mention them.
- The last rule added finds somebody named often who used to be left out when an
  inn or a family had the same name, as Hugh was in Barnaby Rudge. About 110
  novels have been read again with it. In the others somebody like that may
  still be missing until `gather.py` is run again.
- The famous novels were then read through. An inn, a medical degree and names
  of whole families, such as "Miss Bennets", were taken off.
- `make/same.txt` puts together people whom reading the lists showed to be one,
  where the novel plainly says so by then: Lydia, and Miss Lydia Bennet.
- Two names that share a word, are on the same pages all through a novel and
  are next to never in one sentence are taken for one person: Becky Sharp and
  Rebecca, Lord Colambre and Colambre. On the ten this joined 5 people who had
  been listed twice, and nobody wrongly.
- `make/apart.txt` takes off wrong names found by reading, mostly somebody
  known by a first name who was given the surname of another with the same one.
- One person may still be listed twice under two names, when the book does not
  say plainly enough that they are the same: Mrs. Garth and Susan in
  Middlemarch.
- A novel is left out when the rules find fewer than five people in it, unless
  its list was written by hand. Nine little-known ones are left out for that.
- The Wandering Jew is left out because its contents page is run into its first
  chapter, so that people would be shown before they are met.

### Making them again

    python3 -I make/novels.py pg_catalog.csv.gz 1500 > make/novels.tsv
    cargo build -p kobo-characters --example casts
    python3 -I make/gather.py CASTS FOLDER
    python3 -I -B make/short.py TEXTS FOLDER
    python3 -I make/pack.py FOLDER

`gather.py` fetches one text at a time from the copy Project Gutenberg keeps
for programs, with two seconds between, and deletes it once it has been read.
It can be stopped and started again. `short.py` puts the lists written by hand
in the place of what the rules made of those novels, and has to be given the
folder `gather.py` filled. `pack.py` writes `data/novels.bin`, one compressed
block to a novel, and only the novel being read is ever unpacked.

## Novels whose people have no names

The rules find people by their names, and the Mole has none. So the lists of 30
novels were written by hand from reading them, with their people called what
the book calls them: The Wind in the Willows, Alice's Adventures in Wonderland,
Through the Looking-Glass, The Wonderful Wizard of Oz, Frankenstein, Heart of
Darkness, Robinson Crusoe and its second part, Gulliver's Travels, The War of
the Worlds, The Time Machine, The First Men in the Moon, The Metamorphosis, The
Trial, The Red Badge of Courage, Death in Venice, Hunger, The Secret Sharer,
Youth, The Aspern Papers, The Beast in the Jungle, The Altar of the Dead, The
House on the Borderland, The Boats of the "Glen Carrig", The Autobiography of
an Ex-Colored Man, Mathilda, Before Adam, The Story of the Glittering Plain, A
Dream of John Ball and Trooper Peter Halket of Mashonaland. Some are short,
because so few people are in the book.

In 41 more, a few people were written by hand and the rest are the rules' own:
Ishmael and the White Whale in Moby Dick, the king and the duke in Huckleberry
Finn, the lama in Kim, the ghost and the Persian in The Phantom of the Opera,
Peggotty and Mr. Peggotty in David Copperfield, the Artful Dodger in Oliver
Twist, the Marquis and The Vengeance in A Tale of Two Cities, Christian in The
Pilgrim's Progress, Little John and the Sheriff in Robin Hood, the Scarecrow
and the Tin Woodman in the Oz books.

`make/short/` has each as it was written, with the lines of the book that make
a description true under it. `make/short.py` finds the chapter each name and
line is first in. A name or a line that is not in the text, or a description
that would come before the person, is a failure.

The Metamorphosis and The Trial are David Wyllie's translations. Project
Gutenberg marks both as still in copyright, so no sentence of either is in the
app, only names, counts and descriptions written for it.

## The ten written by hand

Ten novels, with 519 people and 861 names between them. The names and the
chapters they first appear in were taken from Project Gutenberg's texts, which
are in the public domain in the United States. The descriptions were written
for this app.

| Novel | Text |
| --- | --- |
| Anna Karenina, Leo Tolstoy | [1399](https://www.gutenberg.org/ebooks/1399), translated by Constance Garnett |
| Bleak House, Charles Dickens | [1023](https://www.gutenberg.org/ebooks/1023) |
| The Brothers Karamazov, Fyodor Dostoevsky | [28054](https://www.gutenberg.org/ebooks/28054), translated by Constance Garnett |
| The Count of Monte Cristo, Alexandre Dumas | [1184](https://www.gutenberg.org/ebooks/1184), translator not named there |
| Crime and Punishment, Fyodor Dostoevsky | [2554](https://www.gutenberg.org/ebooks/2554), translated by Constance Garnett |
| The Idiot, Fyodor Dostoevsky | [2638](https://www.gutenberg.org/ebooks/2638), translated by Eva Martin |
| Les Misérables, Victor Hugo | [135](https://www.gutenberg.org/ebooks/135), translated by Isabel F. Hapgood |
| Middlemarch, George Eliot | [145](https://www.gutenberg.org/ebooks/145) |
| Vanity Fair, William Makepeace Thackeray | [599](https://www.gutenberg.org/ebooks/599) |
| War and Peace, Leo Tolstoy | [2600](https://www.gutenberg.org/ebooks/2600), translated by Louise and Aylmer Maude |

Another translation may spell names differently, and may divide the book into
chapters differently. The screen for a novel you have not started says whose
spelling it uses.

### How they were checked

`make/casts/` holds each list as it was written: a person's names, and under
each description the lines of the novel that make it true. `make/build.py`
reads the novel, finds the first chapter each name is in and the first chapter
by which the quoted lines have all been read, and writes `data/`. It stops if a
name or a line is not in the text, if a description would come before the
person, or if a description uses the name of somebody not yet met.

    python3 -I -B apps/characters/make/build.py FOLDER

FOLDER holds the plain text files under Project Gutenberg's own names, such as
`pg2600.txt`.

The script proves that the words are there by that chapter. Whether a
description says only what a reader would have understood by then is a
judgement, made line by line when the lists were written.

## Sending a novel

    kobo send BOOK.epub --to characters

An EPUB or a plain text file. It is read a piece at a time on the reader, and
the list is kept when you say so. The book itself is deleted afterwards. A
protected book cannot be read. One with no chapter headings is counted in
tenths.

## Sending a list of your own

A list is a text file:

    title: Emma
    author: Jane Austen
    part: Volume 1 = 18
    part: Volume 2 = 18
    part: Volume 3 = 19

    1 Emma Woodhouse
    1 = Emma
    1 : Handsome, clever and rich.

    3 Harriet Smith
    3 : A girl of seventeen.
    20 : Something learned later.

The number is the chapter a line becomes known in, counted from the first
chapter of the book. A book with no chapters has the line `tenths: yes` in
place of its parts, and the number is then 1 to 10. A line with a name begins a
person, `=` is another name, `:` is who they are from that chapter on, and `!`
is a note. The author and the parts can be left out. Then, on your computer:

    kobo send FILE --to characters

The reader shows whose list it is, and how to keep it, without showing anybody
in it. A second list with the same title takes the place of the first and
keeps your notes, the people you added and your place in the book.
`fixtures/emma.txt` is a sample, from Project Gutenberg ebook
[158](https://www.gutenberg.org/ebooks/158).

## Limits

- Novels up to 8 MB, lists up to 256 KB, 400 people to a list, 999 chapters to
  a book, 60 books of your own, and your place in the last 300 novels.
- A list has at most 90 people the rules found, and leaves out those who are
  hardly named. English books only.
- The app does not know what you have open in the Books app. You say how far
  you have read.

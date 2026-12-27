# Japanese Reader

Ten Japanese stories with the readings of their kanji printed beside them, a
dictionary behind each word, and the thousand commonest kanji to learn from,
each with its strokes, its parts, its readings and the stories it is in.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/story.png" alt="A story with its readings"><br>A story with its readings</td>
<td width="50%" valign="top"><img width="300" src="screenshots/word.png" alt="A word looked up on the page"><br>A word looked up on the page</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/kanji.png" alt="A kanji and how it is written"><br>A kanji and how it is written</td>
<td width="50%" valign="top"><img width="300" src="screenshots/learn.png" alt="The kanji being learned"><br>The kanji being learned</td>
</tr>
</table>

## Reading a story

Tap a story in the list. Tap a word on the page: it is marked, and its meaning
is printed at the foot of the page, or at the head of it for a word near the
foot. Tap the meaning for the whole entry, the kanji of the word, and the parts
the word is made of. Tap the word again, or white paper, to put the meaning
away.

Turn the page with the arrows at the foot, a swipe, or a reader's page
buttons. A tap between two words does not turn the page.

Options has the direction of the text, across the page or down it in columns
from the right, the readings on or off, six sizes, and where the story is
from. The app opens again at the page it was left at, and each story keeps its
own place.

## From a word to its kanji

In a word's entry, tap one of its kanji, in the word itself or under it, for
the page of that kanji: how it is written by hand, its strokes in numbered
steps with a dot where each begins, the parts it is made of, words, the
stories it is in, and the kanji it is itself a part of. Back returns to the
entry, and then to the same word on the same page of the story.

Learn, at the top of the page, puts the kanji first among the new ones to be
learned. It then says Added, and a second tap takes the kanji out again.

Tap a line under In the stories to open that story where the kanji first
stands in a word that can be looked up. The place kept in that story does not
move, and Back returns to the kanji. Read on from here, in Options, makes it
the place.

A kanji that is not among the thousand says so in the entry and cannot be
tapped. The stories use 1,593 different kanji, and 769 of them are taught;
those make up three quarters of the kanji on their pages.

## Learning kanji

**Learn** has the day's work: the kanji due for review and the new ones. Start
shows each new kanji first, then asks. A question shows the kanji, or its
meaning and readings with the choice at the foot of the screen. Say or write
the answer, look, and tap Forgot or Knew it. Leave at any point: the rest of
the day's work is there when you come back.

**All kanji** is a table in the order they are learned. A kanji you have begun
has a line under it. Tap one for its page.

**Parts** is a table of the 200 or so parts found in three or more of the
kanji, the commonest first. A part that is a kanji of the thousand opens its
page, and any other opens a list of the kanji that have it.

A kanji comes after every kanji inside it, and otherwise the commoner first.
New kanji can be none, 3, 5 or 10 a day. Those you add yourself come before
the rest, count towards that number, and come even when it is none. More than
ten new ones never come in one day; the others wait for the next.

A kanji you knew is asked again after 1, 3, 7, 16, 35, 75, 150, 300 and 365
days. One you forgot goes half way back, is asked again at the end of the
day's work and again the next day. At most 30 are asked in a day, those that
have waited longest first.

## What it carries

| File | What | Source | Licence |
| --- | --- | --- | --- |
| `data/stories` | Ten stories, about 59,000 characters | [Aozora Bunko](https://www.aozora.gr.jp/) | Public domain. The authors died between 1916 and 1943. |
| `data/entries.txt` | 4,465 entries, 657 KB | [JMdict](https://www.edrdg.org/wiki/index.php/JMdict-EDICT_Dictionary_Project) of 25 December 2026 | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| `data/words.txt` | 5,700 words that use the kanji, 277 KB | JMdict of 25 December 2026 | CC BY-SA 4.0 |
| `data/kanji.txt`, `data/parts.txt` | Strokes and parts, 740 KB with the readings | [KanjiVG](http://kanjivg.tagaini.net), release of 14 July 2026, copyright 2009 to 2013 Ulrich Apel | [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) |
| `data/kanji.txt`, `data/parts.txt` | Readings, meanings and frequency | [KANJIDIC](https://www.edrdg.org/wiki/index.php/KANJIDIC_Project) of 25 December 2026 | CC BY-SA 4.0 |
| `data/CobaltMincho.ttf` | 2,665 characters, 1,034 KB | Noto Serif JP | SIL Open Font License 1.1, in `data/CobaltMincho-OFL.txt` |

This app uses the JMdict and KANJIDIC dictionary files. They are the property
of the [Electronic Dictionary Research and Development Group](https://www.edrdg.org/),
and are used in conformance with the Group's
[licence](https://www.edrdg.org/edrdg/licence.html).

All the data files but the stories are adaptations and stay under the licences
of their sources. Of JMdict only the words in the stories and the words chosen
for the kanji are kept, with at most six meanings of five glosses each, and the
names of the kinds of word are written out. A few entries marked as a note by
this app are not from JMdict. The curves of the strokes are rounded to a tenth
of a unit and written as numbers, the readings and meanings of the kanji are
shortened, and the meanings of about thirty shapes that are only ever parts are
descriptions written for this app; they are the list `SHAPES` in
`make/kanji.py`.

The stories are 手袋を買いに, やまなし, ごん狐, 注文の多い料理店, 一房の葡萄,
蜘蛛の糸, トロッコ, 夢十夜, 檸檬 and 高瀬舟. The library's note on each, with
the book it was typed from and the people who typed and checked it, is in the
story's file and is shown in the app.

## How it is made

`make/make.py` turns the library's text files and JMdict into the stories and
their entries. It divides each story into words, finds the entry of each in the
form it has there, and stops if a story does not read back as its source or if
a word has no entry of that number. The reader itself analyses nothing.

`make/words.py` has the rules and the corrections for words the analyser takes
for others everywhere, and `make/placed.py` the places that were cut or matched
wrongly in one sentence. Every pair of word and entry in the first three
stories was read by eye. In a sample of 300 words from the other seven, three
were wrong; of 200 different words, about six. Where a rule or a correction
settles which meaning is meant, that meaning is moved to the front of the
entry, which is the only change made to what JMdict says.

`make/kanji.py` writes the kanji, their parts and their words. It stops if a
kanji has no meaning or a stroke cannot be read, and reports any kanji whose
strokes do not number what KANJIDIC counts. There was none.

`make/letters.py`, run after both, reads the finished files and cuts one
typeface with every character in them.

The stories a kanji is in are not stored: the app searches the ten files when
the page of the kanji is opened.

The page is drawn by `crates/kobo-gloss`, because the runtime cannot print a
reading above a kanji or set text down the page, and its own Japanese letters
have Chinese shapes.

What is read and what is learned are kept in two records, `reading` and
`kanji`, so that neither can spoil the other.

## Keeping the dictionary up to date

The licence of JMdict and KANJIDIC asks whoever uses them to have a procedure
for regular updating. Once a month:

1. Fetch the current files, which are made again every day:

   ```sh
   curl -O http://ftp.edrdg.org/pub/Nihongo/JMdict_e.gz
   curl -O http://ftp.edrdg.org/pub/Nihongo/kanjidic2.xml.gz
   gunzip JMdict_e.gz kanjidic2.xml.gz
   ```

2. Run `make/make.py`, `make/kanji.py` and `make/letters.py`, in that order. The
   head of each says what it needs. They stop with a message if a word has lost
   its entry.
3. Run `cargo test -p kobo-japanesereader`, look at what changed in `data/`, and
   publish a new version of the app. Sources, in the app, shows the date of the
   files it carries.

## Limits

* Some names and sounds have no entry and cannot be tapped.
* The first meaning of an entry is the usual one, not always the one meant in
  the story.
* The thousand are the commonest in newspapers, so a few plain words of the
  stories, such as snow and dog, are written with kanji that are not taught.
* The shapes drawn by hand are those of Japanese schools. The printed letters
  in the tables differ from them in small ways, as they do in books.
* Whether you knew the answer is for you to say. The app does not read
  handwriting.
* With the dark appearance a page set down in columns stays dark on light,
  because it is one large picture. A page set across is reversed.
* Only the ten stories can be read. A text of your own would have to be
  divided into words first, which the app does not do.

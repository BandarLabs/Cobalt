# Two Languages

Read a book in two languages, paragraph beside paragraph.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/stacked.png" alt="Two languages, one under the other"><br>Two languages, one under the other</td>
<td width="50%" valign="top"><img width="300" src="screenshots/side-by-side.png" alt="The two side by side, with the reader turned"><br>The two side by side, with the reader turned</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/library.png" alt="The books"><br>The books</td>
<td width="50%" valign="top"><img width="300" src="screenshots/chapters.png" alt="The chapters"><br>The chapters</td>
</tr>
</table>

## What it does

- Four books are on the reader already, each in its own language with an
  English translation: Immensee (German), The Adventures of Pinocchio
  (Italian), Marianela (Spanish) and Around the World in Eighty Days (French).
- **Side by side** sets the languages in two columns, with the reader on its
  side. **Stacked** puts each paragraph above its translation. **One at a
  time** fills the page with one language, and a button puts the other in the
  same place.
- Every paragraph starts level with its translation, and a page always ends
  between two sentences that face each other. A sentence that is longer than
  the page is the one exception.
- Your page, the layout, the text size and which language comes first are
  kept.

## How to use it

Tap the sides of the page to turn it, or use the page buttons. Tap the middle,
or the dots at the top right, for the layouts, the text size, the chapters and
**Swap languages**. In **One at a time**, hold a sentence to see it in the
other language.

## Your own books

Two EPUB files of the same book, one in each language and neither of them
locked, are lined up by the computer and sent as one:

```sh
kobo send FIRST.epub SECOND.epub --to parallel
```

A text file ending in `.tsv` can be sent as it is:

```sh
kobo send FILE --to parallel
```

Each line holds a sentence, a tab, and the same sentence in the other
language, which is how a spreadsheet saves two columns as tab-separated text.
These are all optional:

| In the file | What it does |
| --- | --- |
| a blank line | starts a paragraph in both languages |
| `#title`, `#languages`, `#chapter`, each with two names after it | names the book, the languages and a chapter |
| `#author`, `#translator`, each with one name after it | credits them in the list |
| `¶` before a sentence | starts a paragraph on that side only |
| `_words_` | sets the words in italic |

Files can be up to 4 MB. To take a book off the reader, open it, open the menu
and choose **Remove**.

## Sources and licences

All the texts are in the public domain in the United States and come from
Project Gutenberg. Prefaces, notes, pictures and Gutenberg's own notices are
left out.

| Book | Original | Translation |
| --- | --- | --- |
| Immensee | Theodor Storm, no. 6651 | C. W. Bell, no. 6650 |
| Le avventure di Pinocchio | Carlo Collodi, no. 52484 | Carol Della Chiesa, no. 500 |
| Marianela | Benito Pérez Galdós, no. 17340 | Clara Bell, no. 48818 |
| Le tour du monde en quatre-vingts jours | Jules Verne, no. 800 | George M. Towle, no. 103 |

The sentences were matched by the scripts in `make/`, which use the lengths of
sentences (Gale and Church, 1993), words spelled alike in both languages
(Simard, Foster and Isabelle, 1992) and words that keep turning up opposite
each other (Varga and others, 2005). `crates/kobo-parallel-host` matches your
own books in the same way.

| Book | Chapters | Pairs | Pairs of very different length |
| --- | --- | --- | --- |
| Immensee | 10 | 573 | 0 |
| Pinocchio | 36 | 2514 | 8 |
| Marianela | 22 | 2828 | 1 |
| Around the World in Eighty Days | 37 | 3378 | 8 |

To make the files again, or to look at the pairs of a chapter:

```sh
python3 make/build.py FOLDER [BOOK...]
python3 make/look.py BOOK CHAPTER
```

FOLDER holds the plain-text files from Project Gutenberg under the names given
in `make/build.py`.

## Limits

- These translations are from the nineteenth and early twentieth centuries.
  Towle's shortens Verne in places, so a long French sentence can face a short
  English one.
- The matching is done by a program. A sentence can be opposite its neighbour,
  most often where a translator joined or dropped something.
- There is no dictionary in the app and no reading aloud.
- Chinese, Japanese and other languages without capital letters or spaces are
  not lined up well from EPUB files.

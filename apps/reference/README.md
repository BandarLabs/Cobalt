# Reference

Reference keeps what you look things up in on the reader itself:

- a **library** of articles, such as an edition of Wikipedia or Wikivoyage,
  made from a Kiwix ZIM file;
- a **manual**, the documentation of a language, a library or a tool, made from
  a folder of HTML pages.

Both stand on the first screen, with the kind and the size under each title.
Nothing is fetched. The computer makes a pack once, and the pack is read from
the reader's own storage.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/article.png" alt="An article"><br>An article</td>
<td width="50%" valign="top"><img width="300" src="screenshots/inside.png" alt="What is in it"><br>What is in it</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/manual-page.png" alt="A page of a manual"><br>A page of a manual</td>
<td width="50%" valign="top"><img width="300" src="screenshots/shelf.png" alt="The libraries on the reader"><br>The libraries on the reader</td>
</tr>
</table>

## Sending a library

1. Download a ZIM file from <https://library.kiwix.org> on a computer.
2. Send it:

       kobo send FILE --to reference

Things there that are free to download and of a size that suits a reader:

| ZIM file | About |
| --- | --- |
| Wikipedia's articles on knots, with pictures | 14 MB |
| Simple English Wiktionary | 31 MB |
| Wikivoyage for Europe, without pictures | 85 MB |

The sizes are of the ZIM files, from the catalogue in December 2026.

## Sending a manual

Build the documentation as HTML, then send the folder it was built in:

    kobo send FOLDER --to reference

- **mdBook** writes to `book`. Chapters and parts come from its own contents.
- **Sphinx** writes to `_build/html`. The contents come from its toctrees, and
  every function, class and setting it describes can be looked up by name.
- **Any other folder of HTML pages** is listed by its folders and files.

Sending the project's folder works as well when the pages are in `book`, `html`,
`_build/html`, `build/html`, `site` or `public` under it. Menus, search forms
and the generator's index pages are left out.

## Packs

The computer prepares either one inside the same command and sends the pack. A
file that is a pack already, `.pack` for a library or `.manual` for a manual,
goes as it is. A pack may be up to 200 MB. One sent again takes the place of the
older copy and keeps the places, bookmarks and highlights in it. A library and a
manual with the same title are two different things and do not replace each
other.

## Finding something

- **Find an article** in a library looks a title up from its beginning. The
  other names an article is known by are in the list too, with the article's own
  title under them. When nothing begins with what was typed, or when "Search
  inside titles" is tapped, every title is looked through for a word that begins
  so.
- **Find a page or a heading** in a manual does the same with the titles of
  pages, the headings in them and the names a reference describes. A heading
  opens at its place in the page.
- **Contents** is the manual's own, one level at a time. A library has no
  contents and opens on its search field instead.
- **A to Z** opens the list of titles at a letter, and pages on from there in
  either direction.
- **Recent** has the last pages read, each at the place it was left.
- **About** has the date, the licence and the source, and removes what was sent.

## Reading

An article or a page of a manual is a page of a book: type size, contents of a
long article, find, bookmarks, highlights and the dictionary are the same as in
the book reader.

- A tap on a link opens what it leads to. Back retraces the links one at a time,
  to the page each was left on, and then returns to the list.
- Turning past the end of a manual's page goes to the next page in the order of
  its contents, as in a book.
- Code is set in a fixed-width face. A line that is too long for the page goes
  on below after an arrow (`↳`), so that a line the author broke can be told from
  one the page did. The arrow moves with the type size.

The page on the screen and the way back through the links are saved with every
turn, and are there again after the reader was off.

## Staying awake

While a page of a manual is open the reader does not go to sleep on its own, for
up to ten hours after the last touch, so that it stays on the panel beside a
keyboard. This uses more battery. The reader asks before it turns auto-sleep
off, and a low battery turns it on again. On the lists, in a library, and in any
other app the reader sleeps as usual. "Keep the reader awake", under **About** in
any manual, turns this off for all of them, and the choice is kept.

## How it reads a file of 200 MB

It never holds more of it than it needs. Opening a pack reads its header, its
facts, a manual's contents, and an index with one line for every block of
titles. After that, a search reads one or two blocks of titles, and an article
reads the one compressed chunk it is in. The format is described at the head of
[`kobo-library-host`](../../crates/kobo-library-host/src/lib.rs), which also
holds the converter and the screens.

## What is bundled

`sample/knots.pack`, 93 kB: 51 articles about knots from the English Wikipedia,
so that there is something to look up before anything has been sent. They come
from the archive `wikipedia_en_knots_maxi` at
<https://download.kiwix.org/zim/wikipedia/>. The text is by Wikipedia's
contributors, under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). It is
shortened: pictures, lists of sources and links to articles outside the sample
are left out. Every article ends with a link to its original and says so.
`make/library.py` makes the file again.

`sample/sdk.manual`, 51 kB: "The Kobo application SDK", which is `SDK.md` at the
root of this repository cut into a page for each chapter, under this
repository's licence, AGPL-3.0. `make/manual.py` makes it again and should be run
when `SDK.md` changes.

`fixtures/handbook` is a manual of three pages in the form mdBook writes, made
for `drive-manual-sent.kobo` and drawn and written for it.

## Limits

- Titles and headings are searched, and the words on the pages are not.
- A tap on a link to a web site opens nothing without a network.
- Pictures are PNG, JPEG, GIF and WebP, set in greys and shrunk to the page.
  SVG drawings, formulas that are only pictures of that kind, sound and video
  are left out.
- Tables are set as text. A very wide one is hard to follow.
- Pages that a script fills in when they are opened in a browser are empty here.
- Code has no colours. Code in the middle of a sentence is set in italics.
- What is over 200 MB when packed is refused on the computer, which says so.
- The power button still puts the reader to sleep, and the page is there when it
  wakes. The question about auto-sleep comes back after Reference has been left
  for another app, because leaving gives the permission up.

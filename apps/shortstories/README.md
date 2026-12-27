# Short Stories

1,371 short stories by 127 writers, all in the public domain in the United
States. A different one stands on the front page every day, with its own first
lines, and the rest are found by how long they take, by kind or by author.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/front.png" alt="The first page, with a story for the day"><br>The first page, with a story for the day</td>
<td width="50%" valign="top"><img width="300" src="screenshots/page.png" alt="A page"><br>A page</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/twenty.png" alt="Stories for twenty minutes"><br>Stories for twenty minutes</td>
<td width="50%" valign="top"><img width="300" src="screenshots/authors.png" alt="The writers"><br>The writers</td>
</tr>
</table>

## Using it

- **Tonight's story** is chosen by the date and takes between eight minutes
  and a little over half an hour. Tap it to read it. From 18 to 31 December it
  comes from the stories of Christmas and winter.
- **10, 20, 40 minutes and an hour** open the stories that fit.
- **Kinds of story** has twelve: ghosts, crime and detection, the strange,
  comedy, love, war, the sea and far places, tales and legends, Christmas and
  winter, a twist at the end, everyday lives, and stories that go well read
  aloud. Choose a length at the top and every kind keeps to it.
- **By author** lists the writers by last name.
- **Find a story** looks through the titles and the authors.
- Every story in a list shows its author, its translator where it has one, its
  minutes and its real first lines.
- A story is fetched the first time you open it and is kept on the reader. Up
  to a dozen others that come in the same file are kept with it, since they
  cost nothing more.
- The button at the top of a list fetches the stories on that page, for a
  journey without a network. It says first how many files and how much.
- Going on from the last page ends the story, and it is marked as read. Close
  it before that and it opens at the same page next time.
- In a story, the middle of the page holds the text size, the light,
  bookmarks, highlights, notes and the dictionary.

## The stories

The famous ones are here, and the best of the collections they came from.
Chekhov, Maupassant, O. Henry, Conan Doyle and Kipling have the most. Others
come from Russian, French, German, Danish, Norwegian, Swedish, Polish,
Italian, Spanish, Portuguese, Yiddish, Japanese and Bengali: Akutagawa, Tagore,
Lagerlöf, Bunin, Kuprin, Sologub, Söderberg, Keller, Verga, Bécquer, Machado de
Assis, Sholem Aleichem and Peretz among them. `make/chosen.txt` lists every
title by author, with the number of its file at Project Gutenberg.

They are printed as they were written. Some use words for people that are
insulting now.

## Sources and licences

No story comes with the app, only a list with the first lines of each. The
stories are fetched from [Project Gutenberg](https://www.gutenberg.org) as
plain text, out of 295 of its books, from the main site or, when that does not
answer, from the copy it keeps for programs.

Public domain means that nobody holds the rights any more, so the text can be
read, copied and given away freely. Project Gutenberg checks this for the
United States, where it holds for books published before 1931. Other countries
count from the death of the writer or the translator, so some of these stories
are still protected there, those of Agatha Christie and Ernest Hemingway
among them. If you are outside the United States, check the law where you are
before you fetch one.

The texts of Araby and Eveline in `fixtures/` are used only for testing. They
come from Project Gutenberg's file 2814, with the licence and the markup of
the plain text taken away.

## How the list is made

`python3 -I make/find.py FOLDER --write` reads the files named in
`make/chosen.txt`, finds each story by its heading, cleans it by the same rules
as the app, counts its words and takes its first lines. A story that does not
come out whole is left out and named. Three of the titles asked for are left
out this way. The files are fetched with `apps/instalments/make/fetch.sh`. The
result is `src/stories.z`, 0.6 MB.

`make/first.txt` holds the 71 stories of the first version. Their places on a
reader are still good.

## Limits

- Minutes are worked out at 240 words a minute.
- The kinds were given by hand in `make/chosen.txt`, and a story can have
  several.
- Pictures in the files are left out, and so are footnotes and their numbers.
- The app finds a story in its file by the first and last words. If Project
  Gutenberg changes those, it says that the file has changed and keeps nothing.
- Some files do not name a translator, and then the app does not either.
  Project Gutenberg's file of The Student is one. The same text is given as
  Constance Garnett's in volume 6 of The Tales of Chekhov at
  [Wikisource](https://en.wikisource.org/wiki/The_Tales_of_Chekhov/Volume_6/The_Student).
- The translations are the ones in the public domain, most of them a century
  old.

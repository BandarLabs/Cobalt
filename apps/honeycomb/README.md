# Seven Letters

Make words from seven letters in either of two ways, each with 245 puzzles of
its own, offline and with no timer.

- **Use the middle letter.** The seven letters are a comb. The black one, in the
  middle, has to be in every word, and a letter can be used more than once.
  There are 17 to 32 words to find.
- **Use each letter once.** The seven letters are pieces of type, set in a stick.
  Each can be used once in a word. There are 11 to 24 words to find.

The two names are at the top of the page. A tap goes from one to the other, and
each opens at its last puzzle with the word in hand. The app opens with the one
played last. On a small panel at the largest text sizes the names are shorter.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/play.png" alt="Words made from seven letters"><br>Words made from seven letters</td>
<td width="50%" valign="top"><img width="300" src="screenshots/list.png" alt="The words found"><br>The words found</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/once-play.png" alt="The other way, each letter once"><br>The other way, each letter once</td>
<td width="50%" valign="top"><img width="300" src="screenshots/puzzles.png" alt="The puzzles"><br>The puzzles</td>
</tr>
</table>

## How to play

- Tap letters to spell a word of four letters or more, then **Enter**.
- **Erase** takes back the last letter. In the stick a letter can also be tapped
  to put it back.
- **Shuffle** lays the letters in a new order, and never in one that spells an
  answer. The middle letter of the comb stays where it is.
- With the middle letter, a ruled line waits for each word to find, and the words
  you have stand on theirs in alphabetical order. With each letter once, there is
  a row of squares for each word, one square to a letter, and the words of one
  length stand together.
- Every puzzle has at least one word that uses all seven letters.
- A word that is right but too rare to ask for is taken and counted as extra.
  No puzzle needs one.
- A word that is refused stays to be read, with the reason over it, and the next
  letter you tap starts another.
- The line over the word in hand gives the answer to the last one. With the next
  letter it goes back to how many words you have.

**Rules** is in the top bar. The three dots open **More**, which is the same for
both:

- **New game** opens the next puzzle you have not started.
- **Puzzles** shows all 245, each as its own seven letters, with how many of its
  words you have.
- **Word list** sorts the words by length, with the extra ones. Tapping the lines
  or the squares opens it too.
- **Show first letters** writes how each missing word begins. It stays on until
  it is turned off.
- **Show a word** fills in the shortest word you have not found. **Show all
  words** asks, then fills in the rest and ends the puzzle. Words filled in for
  you are in italics.
- **Clear puzzle**, on the word list, asks and then forgets what was found in
  it.

A finished puzzle shows its words as a page to read, with the ones that use
every letter in bold.

## Saving

What you found in every puzzle is saved as you find it, and the words in hand
when you leave. The two ways have a record each, so one that cannot be read
leaves the other to be played. If a save fails, the page says so and carries
**Retry saving**. A save that cannot be read is kept: **Start over** copies it on
the reader before it begins again.

## The words

[assets/middle.txt](assets/middle.txt) (211 KB) and
[assets/once.txt](assets/once.txt) (71 KB) have one puzzle a line, as
`letters|words to find|other words|unlisted sums`. In the first the fourth
letter is the middle one. Both are made by
[tools/make_puzzles.py](tools/make_puzzles.py) from the letters beside it, with
the Python standard library only:

```sh
python3 tools/make_puzzles.py --downloads /tmp/words          # writes the files
python3 tools/make_puzzles.py --downloads /tmp/words --check  # compares them
python3 tools/make_puzzles.py --downloads /tmp/words --words  # lists the words
```

[tools/words.py](tools/words.py) fetches the lists and holds each to a SHA-256.

| Source | Used for | Licence |
| --- | --- | --- |
| ENABLE word list | What counts as a word | Public domain |
| 12dicts 6.0.2, compiled by Alan Beale: the lists 3of6game and 3esl | Which words are everyday ones | Public domain |
| 12dicts 6.0.2: the lists 2+2+3frq and 2+2+3lem | Which words are everyday ones, and which forms belong to one word | Free to use with the notices in [licenses/AGID.txt](licenses/AGID.txt), because they draw on AGID, WordNet and the UK Advanced Cryptics Dictionary |
| Google Books Ngram corpus (version 3, 2020), ranked by the [gwordlist](https://github.com/hackerb9/gwordlist) project | How often a word is printed in books | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) |
| [List of Dirty, Naughty, Obscene, and Otherwise Bad Words](https://github.com/LDNOOBW/List-of-Dirty-Naughty-Obscene-and-Otherwise-Bad-Words) | Words to leave out, when the file is made | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |

A word is asked for only if it is an everyday one: in at least three of six
learner's dictionaries, with its headword among the words a learner is expected
to know and in the first fifteen of the bands that sort words by how often they
are met, and printed often enough in books. Reading through the result, more
were set aside by hand in [tools/set-aside.txt](tools/set-aside.txt): terms from
science and law, names, and words spelled differently in Britain and America.

A puzzle asks for at most 32 words with the middle letter, and 24 with each letter
once. Where its letters make more, the ones met least often are left to be found
as extra. S is not among the letters of any puzzle with a middle letter, since it
would fill the list with plurals.

Rude words are taken when typed and counted. They are never asked for or
printed, and a shuffle never spells one. The app holds only a checksum of each.

## Limits

- English only. Where Britain and America spell a word differently, neither
  spelling is asked for, and both are taken.
- Proper names, abbreviations and hyphenated words are not in the list.

## Permissions

None. Seven Letters runs offline.

## Development

```sh
cargo test -p kobo-honeycomb
python3 scripts/check-apps-sim.py honeycomb
```

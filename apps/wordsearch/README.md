# Word Search

96 word searches on real subjects: rivers, clouds, knots, old trades, the
characters of Jane Austen. Every square of a grid is used. The letters no word
takes spell a sentence about the subject.

The puzzles are listed as the contents of a book, in 14 sections, each with how
many words it has or how many are found.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/started.png" alt="A grid under way"><br>A grid under way</td>
<td width="50%" valign="top"><img width="300" src="screenshots/word-list.png" alt="The words to find"><br>The words to find</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/list.png" alt="The subjects"><br>The subjects</td>
<td width="50%" valign="top"><img width="300" src="screenshots/finished.png" alt="A grid finished"><br>A grid finished</td>
</tr>
</table>

## Using it

- Tap the first letter of a word, then its last, or the other way about. The
  word is ringed in the grid and struck off the list under it. Tap the marked
  letter again to take the mark away.
- Words run across, down and slanting, forwards and backwards. Spaces and marks
  are left out, so *Loch Ness* would be LOCHNESS.
- When one end is tapped exactly and the other is one square off, the word is
  still found, as long as only one word is that near.
- When every word is found, the letters that are left are read row by row from
  the top. The page sets the sentence they spell, and what it was checked
  against, under the finished grid.
- **More** has **New game**, which opens the next puzzle not started, **Show a
  first letter**, **Word list**, which sets the words at the reader's own text
  size, **Restart puzzle** and **Puzzles**. Tapping the words under the grid
  opens **Word list** too.

Every puzzle keeps what was found in it, and the app opens where it was left.
A puzzle that was finished once keeps its mark on the list after a restart.

## The puzzles

[make/lists.txt](make/lists.txt) holds the lists, which were chosen by hand for
this app. A list is the subject's own words and not every word of it: a puzzle
takes between 9 and 16 of them.

[make/check.py](make/check.py) checks each list. Every word has to appear on the
Wikipedia pages named with the list, and the page named with a sentence has to
match a pattern written for that sentence, which was then read in context. The
pages and the revisions they were checked at are in
[make/sources.json](make/sources.json). No text is taken from Wikipedia: the
words are names, and the sentences were written for the app.

[make/generate.py](make/generate.py) builds the grids and writes
[assets/puzzles.txt](assets/puzzles.txt), the file the app holds. It gives the
same grids every time for the same lists, using nothing but the Python standard
library. The app's tests read every grid again and check that each word is there
exactly once and that the letters left over are the sentence.

The lists, the sentences and the grids are under the same licence as the app.

## Limits

- The grids are 11 squares by 11, which keeps a square about 7 mm wide on a six
  inch panel with the whole list under it. There is no larger size.
- At the largest text sizes the list under the grid is set smaller than the
  reader's text. **Word list** has it at full size.
- The lists are in English, and lean towards Britain and Ireland.

# Cryptograms

309 quotations in a letter for letter code, to be worked out by counting,
guessing and reading.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/started.png" alt="A quotation partly worked out"><br>A quotation partly worked out</td>
<td width="50%" valign="top"><img width="300" src="screenshots/list.png" alt="The puzzles, from easier to harder"><br>The puzzles, from easier to harder</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/counts.png" alt="How often each letter comes"><br>How often each letter comes</td>
<td width="50%" valign="top"><img width="300" src="screenshots/solved.png" alt="A finished puzzle and its author"><br>A finished puzzle and its author</td>
</tr>
</table>

## Using it

- Each letter of a quotation has been changed for another, the same one all
  through. No letter stands for itself. Spaces and marks are as printed.
- Tap a place in the code, then a letter of the alphabet under it. The letter
  goes in everywhere that code letter stands, and the next empty place is
  chosen. The chosen place is black, and the others with its code letter are
  shaded. Letters already used are faint in the alphabet.
- The line over the code says how often the chosen code letter appears.
  **Counts** lists all of them, commonest first, beside the letters you have put
  in. Tap a line to go to that letter in the code.
- **Undo** goes back one change at a time, up to 100. **Clear** empties the
  chosen place.
- **More** has **New game**, which opens the next one not started, **Show a
  letter**, **Show mistakes**, **Clear all letters** and **Cryptograms**, the
  list.
- Nothing is said about mistakes until **Show mistakes** is tapped. It puts a
  line through each wrong letter until that letter is changed.
- When it is solved the page sets the quotation with its author, the work, and
  what help was taken.

The list is in three parts, **Easier**, **Middling** and **Harder**. Each line
says how many letters there are and what kind of book the quotation is from, as
*A novel, 1861*, and gives the author once it is solved. The easier ones are
longer and have more short words and apostrophes, which give more to go on. Every cryptogram keeps its own letters,
and the app opens where it was left. Undo starts again each time a cryptogram is
opened.

## The quotations

[make/quotes.txt](make/quotes.txt) is the list as it was chosen: each line under
the book it comes from, with that book's Project Gutenberg number and the year
it first appeared, or who translated it. All 100 books are in the public domain
in the United States. The app holds the quotations and the names of the books,
and no other part of them.

[make/check.py](make/check.py) downloads each book from a Project Gutenberg
mirror and refuses a line that is not in it word for word and mark for mark.
Three things may differ, and the script allows no others:

- the first letter is a capital where the quotation starts part way through a
  sentence, and a word a chapter prints in capitals is set in small letters;
- a full stop closes a quotation where the book goes on after a comma, a colon,
  a semicolon or a dash;
- the words that say who is speaking, such as *said Darcy* in the middle of a
  speech, are left out. They stand in braces in the list.

`python3 make/check.py FOLDER -v` also prints the words before every quotation
that starts part way through a sentence, to be judged by eye.
[make/generate.py](make/generate.py) then writes
[assets/quotes.txt](assets/quotes.txt), the file the app holds. The kind of each
book, such as a novel or an essay, was put down by hand in that script.

Sayings that are often credited to these authors and are not in their books were
dropped by the same check. A speech is the character's and not always the
author's opinion.

## Limits

- The codes are made by the app from each quotation's name, so there is no
  second code for the same quotation.
- Quotations have 36 to 100 letters, with no figures and no accented letters.
- The books are quoted in English. Those written in another language are in the
  translation named when the cryptogram is solved.

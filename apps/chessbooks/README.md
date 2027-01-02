# Chess Books

Chess Books plays through annotated games on a Kobo. The board is as wide as the
page and stays in one place. The notes to each move are set under it as a book
sets them. It comes with two old books and reads PGN files sent from a computer.
It never uses the internet.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/text.png" alt="A game in a book, with its moves to tap"><br>A game in a book, with its moves to tap</td>
<td width="50%" valign="top"><img width="300" src="screenshots/moves.png" alt="The board as the game is played through"><br>The board as the game is played through</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/contents.png" alt="The contents of a book"><br>The contents of a book</td>
<td width="50%" valign="top"><img width="300" src="screenshots/guess.png" alt="Guessing the next move"><br>Guessing the next move</td>
</tr>
</table>

## Reading a game

Tap the right side of the page, or press the page button, to make the next move.
The left side takes it back. A long note takes several taps before the next move.
The end of a game leads to the next one.

An underlined move in the notes begins another line of play. A tap on it puts
that line on the board, and the end of the line leads back to the game.

A tap on the middle of the board opens the menu, and so does the mark in the bar
at the top of the page. The menu can show the whole game as text, turn the board
round, go to either end, and start a round of guessing the moves of White or
Black. A round counts the moves found at the first try.

The place in every book and file is kept at each tap. Opening Chess Books again
goes back to the same move.

## Sending files

    kobo send FILE --to chessbooks

A file can be up to 4 MB and hold thousands of games. It is copied and checked
before the sent one is removed. Its games are listed once, when it arrives. After
that only the open page of the list and the open game are in memory. "Find" looks
for a player, an event or a year.

The reader for PGN files handles:

- variations inside variations, comments in both styles, numbered glyphs, and
  games that start from a position;
- headers in odd places, files without headers, missing results, old text
  encodings and Windows line ends;
- castling written with zeros, moves written with too much or too little, and
  Chess960 starting positions;
- damage. A game is shown as far as its moves are legal. What follows is kept as
  words, and the page says so.

## What is bundled

| Book | Contents | Source | Size |
| --- | --- | --- | --- |
| José Raúl Capablanca, *Chess Fundamentals* (1921) | All examples, the 14 games and their notes: 123 parts, 2,548 moves, 3,142 with the variations | Project Gutenberg eBook 33870 | 202 kB |
| Emanuel Lasker, *Common Sense in Chess* (1910 printing) | 33 games, openings and endings, 1,103 moves, 1,335 with the variations | Scan `commonsenseinche00laskrich` at the Internet Archive | 36 kB |

Both books were printed in the United States before 1930 and are in the public
domain there. Capablanca died in 1942 and Lasker in 1941, so they are also in the
public domain in countries that protect a work for 70 years after its author's
death.

Both books use the old descriptive notation. The scripts in `make/` turn it into
modern notation and play every move with rules written for that purpose. A move
that is not legal, or that could mean two things, stops the script.

- `fundamentals.py` reads the Project Gutenberg text and compares the board with
  84 diagrams of the book, which `diagrams.py` read from its pictures into
  `diagrams.txt`. All 84 agree. Misprints that had to be mended are listed in the
  script. 578 moves in the running text were rewritten as well. 96 were left as
  printed, because they could not be placed with certainty.
- `commonsense.py` reads `common-sense.txt`, a corrected copy of the chosen
  pages. The opening analyses of lectures 2 to 6 and some fragments are left out.
  The titles of the parts, the name of the opponent Dufresne and the places and
  years of two famous games are not in the book and were added.

The tests of the application read both books again with its own reader and expect
every move to be legal.

The rules of chess come from the crate `shakmaty` (GPL-3.0-or-later).

## Limits

- A game longer than 1 MB, or with more than 8,000 moves in all its lines, is
  shown up to that point.
- A file is listed up to 30,000 games. 200 files can be kept.
- There is no engine. A guess is compared with the move that was played, not
  judged.
- Some notes keep the old names of squares and pieces. "How to use" explains
  them.

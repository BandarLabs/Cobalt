# Euclid

The first four books of Euclid's Elements: 48, 14, 37 and 16 propositions, each
taken a step at a time under its own figure.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/construction.png" alt="A step of the proof beside its figure"><br>A step of the proof beside its figure</td>
<td width="50%" valign="top"><img width="300" src="screenshots/statement.png" alt="A proposition"><br>A proposition</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/contents.png" alt="The first book"><br>The first book</td>
<td width="50%" valign="top"><img width="300" src="screenshots/postulates.png" alt="The postulates"><br>The postulates</td>
</tr>
</table>

## How to use it

- Choose a book at the foot of the list and tap a proposition.
- Each page holds one step. The figure stays above it, and what the step
  speaks of is brought forward: lines and circles are drawn heavy, angles and
  surfaces are shaded, points are enlarged.
- Turn pages by tapping the sides or with the page buttons. After the last
  page of a proposition comes the next proposition.
- Tap a citation. One to a proposition opens it, and Back returns to the step.
  One to a definition, postulate or axiom is shown over the page.
- **More** leads back to the statement, to the propositions this one cites and
  those that cite it, to the definitions and axioms, and marks the proposition
  as read or not read. Reaching its last page marks it as read.

It opens where you stopped.

## The text

The words are John Casey's, from *The First Six Books of the Elements of
Euclid*, third edition, Dublin, 1885, transcribed by Project Gutenberg as
ebook 21076. Casey died in 1891 and the text is in the public domain.

Books V and VI are not here. Neither are Casey's exercises, his longer
observations, his questions for examination and most of his second proofs; the
places are listed under `LEAVE` in `tools/transcribe.py`.

Every departure from the printed words is in `tools/fixes.py`, with what the
edition has beside what the application has. They are of these kinds:

- Misprints, such as "out off" for "cut off" and "greater them" for "than".
- Citations that point to the wrong place. The right angle is Definition XIV
  and not XIII (I. 11, I. 12, III. 1, III. 3, III. 31), the sum of two angles is
  XII and not XI (I. 13), the circle's equal radii are XXXII and not XXX
  (III. 7, III. 8), and circles touching from inside are III. 6 and not III. 5
  (III. 13).
- Letters that are not in the figure: DCK for DKE in III. 29 and ABCD for EFGH
  in IV. 8.
- I. 38, which the edition gives neither letters nor a figure. Both were added.
- Equations printed on lines of their own are set into the sentence, and
  figures marked with Greek letters are called Fig. 1, 2 and 3.
- References to the exercises are left out, since the exercises are.

## The figures

No figure is a scan. `tools/book1.py` to `book4.py` build each one by carrying
out the construction: a circle meets a circle where the arithmetic says it
does, and nothing is placed by eye except what the proposition leaves free.
Every figure lists what its proposition claims, and 855 such claims of equal
lengths, equal angles, right angles, equal areas, parallels and points on
circles are measured when the figures are built and again by the tests.

Some proofs suppose something impossible, such as two circles that cut in three
points. Those figures are drawn as near to the supposition as a true figure can
be, as they are in print, and claim only what can hold.

`assets/letters.txt` holds the outlines of the letters on the figures, taken
from Literata Italic, copyright 2017 The Literata Project Authors, under the
SIL Open Font License 1.1. Its text is in `licenses/`.

To build them again:

    python3 tools/transcribe.py casey.tex > tools/casey.txt
    python3 tools/letters.py
    python3 tools/build.py
    python3 tools/preview.py OUT --steps 1.47

The first needs the TeX source of ebook 21076. The last draws a proposition's
steps to a picture for looking at. They use numpy and Pillow.

## Limits

- With the dark appearance the figure keeps its white paper.
- The figure cannot be enlarged.

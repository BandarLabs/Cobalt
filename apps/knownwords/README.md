# Known Words

Reading in another language, with every word you have not met marked, and a
list of those you know that grows as you read.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/page.png" alt="A page, with dots under the new words"><br>A page, with dots under the new words</td>
<td width="50%" valign="top"><img width="300" src="screenshots/texts.png" alt="The texts"><br>The texts</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/learning.png" alt="The words being learned"><br>The words being learned</td>
<td width="50%" valign="top"><img width="300" src="screenshots/one-word.png" alt="The words marked as known"><br>The words marked as known</td>
</tr>
</table>

## Using it

Open a text. Words you have not met have dots under them.

* **Tap a word you do not know.** It goes on the list of words you are
  learning and has a line under it from then on, wherever it stands. A note at
  the foot of the page says what it means, if a dictionary on the reader has
  it, and has a button to move the word to the known ones. Tap the note for
  all that the dictionaries say.
* **When you have read the page**, the button under it marks the other new
  words as known. Undo takes that back. The next page then has fewer dots.

Options, at the top of the page, says how many words of the page are new, being
learned and known, and has the size of the text, the parts of a long text, and
the words of its language. Turn the page with the button under it, the arrows
at the foot, a swipe, or a reader's page buttons.

**Word lists** has the two lists of each language in alphabetical order. Tap a word
to move it or take it off. Save a copy makes a Markdown file of both lists,
which `kobo export` brings to a paired computer.

## Your own texts

    kobo send FILE --to knownwords

EPUB, plain text, Markdown and HTML files are read, up to 8 MB each. The
pictures and the styles of a book are left out. The language is the one an
EPUB names or, for other files, guessed from the commonest words of twenty
languages; Options has a list to change it. A text needs spaces between its
words and Latin or Cyrillic letters. Anything else is refused with the reason.

## Meanings

There is no dictionary in the app. It asks those on the reader, which come
from the computer with `kobo dict install FILE`. For English,
`kobo dict install webster-1913` fetches one. Everything else works without one.

## What it carries

| Text | Source | Licence |
| --- | --- | --- |
| *La Parure*, Guy de Maupassant (1850 to 1893), whole | Contes du jour et de la nuit, Paris 1885, from [French Wikisource](https://fr.wikisource.org/wiki/Contes_du_jour_et_de_la_nuit_(%C3%A9d._Flammarion,_1885)/La_Parure), revision 15482941 | Public domain |
| *El rayo de luna*, Gustavo Adolfo Bécquer (1836 to 1870), whole | [Spanish Wikisource](https://es.wikisource.org/wiki/El_rayo_de_luna), revision 1393194 | Public domain |
| *Hänsel und Grethel*, Jacob and Wilhelm Grimm (to 1863 and 1859), whole | Seventh edition, Göttingen 1857, from [German Wikisource](https://de.wikisource.org/wiki/H%C3%A4nsel_und_Grethel_(1857)), revision 2549897 | Public domain |
| *Le avventure di Pinocchio*, Carlo Collodi (1826 to 1890), chapters 1 to 4 | [Italian Wikisource](https://it.wikisource.org/wiki/Le_avventure_di_Pinocchio), revisions 3720659, 3720670, 3720681 and 3720689 | Public domain |
| *A Cartomante*, Machado de Assis (1839 to 1908), whole | Várias Histórias, Rio de Janeiro 1896, from [Portuguese Wikisource](https://pt.wikisource.org/wiki/A_Cartomante), revision 518402 | Public domain |

The five are 91 KB. `make/make.py` takes them out of the pages of the library
and stops if one does not begin and end as it is printed there. It leaves out
page numbers and pictures, and writes the hyphens that stand for dashes in the
Spanish text as dashes. The spelling is that of each edition: the German one is
of 1857 and has *Theuerung* and *gieng*.

The letters are the runtime's own Literata, and Noto Sans for Cyrillic.

## Limits

* A word is counted by its form. *Vais*, *va* and *allons* are three words, and
  so are *Haus* and *Häuser*.
* A capital makes no difference, so in German *Weg* and *weg* are one word.
* Names are new words like any other until they are marked known.
* l' and qu' in French and Italian are words of their own, and so are the
  pronouns after a verb and its hyphen in French and Portuguese.
* The words of one language take up to 256 KB, which is some 25,000 words.

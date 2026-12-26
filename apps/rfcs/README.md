# RFCs

Read internet standards as books.

RFCs are the memos that define how the internet works. They are published as
plain text laid out for a line printer, 72 columns wide, with a heading and a
footing on every page. This app takes the printer pages away, sets the
sentences as paragraphs at the size you read at, and keeps diagrams, tables
and program text in the shape they were typed.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/reading-first-page.png" alt="An RFC as a book"><br>An RFC as a book</td>
<td width="50%" valign="top"><img width="300" src="screenshots/figure.png" alt="A diagram kept in shape"><br>A diagram kept in shape</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/contents.png" alt="Its contents"><br>Its contents</td>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="Subjects to start from"><br>Subjects to start from</td>
</tr>
</table>

## Using it

- The first screen has 42 RFCs in eight subjects, from RFC 1 to HTTP, TLS and
  a few published on the first of April.
- **Search** takes a number, or words from a title or an author. The first
  search by words fetches the published list of every RFC, about 2 MB, and
  keeps it on the reader. The results say which day the list was made, and the
  arrows at the top fetch a newer one.
- An RFC's own page gives its title, authors, date and standing, and the RFCs
  that replace it, change it, or that it replaces or changes. **Read** opens
  the text.
- In the text, a mention of another RFC opens that RFC's page and Back returns
  to the page you left. A mention of a section or a reference goes there.
- The contents, search in the text, type size, bookmarks and highlights are
  those of the reader used across Cobalt.
- Tap the middle of a wide figure to see it by itself with the page on its
  side, about half as large again. Tap it again to go back.
- The last 12 RFCs you opened stay on the reader. The download mark on an
  RFC's page keeps it until you remove it. All of these open without a
  network, at the page you left.

## How figures are told from text

The text has no marks saying what is a diagram. The app decides from the shape
of the lines: rules and boxes, columns that stand under each other, program
text, and how full the lines are compared with the paragraphs around them.

Twelve RFCs from 2020 to 2025 were published with marked-up copies that do say
which lines are diagrams. Checked against those, about 1 in 100 lines of a
diagram was run together as a sentence, and about 4 in 100 lines drawn as a
figure were sentences kept as typed. Forty-nine RFCs from 1969 to 2025 were
set without a failure, and eleven of them were read through by eye. When the
rules are unsure, the lines are kept as they were typed.

`tools/layout.py` is a copy of the rules in Python. It prints what an RFC is
taken to be made of, and counts mistakes against a marked-up copy.

## Limits

- Words inside a figure are part of a drawing, so Find does not find them and
  they cannot be looked up or highlighted.
- A figure of 72 columns is drawn at about the size of small print on a six
  inch screen. Turn it on its side, or use the larger view.
- Figures of more than 46 lines are cut into pieces at an empty line where
  there is one.
- Seven early RFCs were published only as scans. The app says so and does not
  open them.
- Mathematics and drawings that exist only in the HTML or PDF copy of an RFC
  are not shown.

## Sources

Everything is fetched from [rfc-editor.org](https://www.rfc-editor.org): the
list from `rfc-index.txt`, and each RFC from `rfc/rfcN.txt`. RFCs belong to
their authors and the IETF Trust, whose
[legal provisions](https://trustee.ietf.org/documents/trust-legal-provisions/)
allow them to be copied and distributed unmodified. The app shows them for
reading and changes only their layout.

Bundled with the app: `src/picks.txt`, 5 KB, the titles, authors, dates and
standings of the 42 RFCs on the first screen, copied from the list by
`tools/picks.py`. Used only for tests, under `fixtures`: the whole text of RFC
1149, RFC 2119 and RFC 2131, each of which says its distribution is unlimited.

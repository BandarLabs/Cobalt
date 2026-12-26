# Cross Stitch

A cross stitch chart to sew from, with every sign large enough to read, and a
record of what is sewn.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/block.png" alt="Ten squares by ten, with their symbols"><br>Ten squares by ten, with their symbols</td>
<td width="50%" valign="top"><img width="300" src="screenshots/whole.png" alt="The whole chart"><br>The whole chart</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/closer.png" alt="Part of the chart, larger"><br>Part of the chart, larger</td>
<td width="50%" valign="top"><img width="300" src="screenshots/threads.png" alt="The threads it needs"><br>The threads it needs</td>
</tr>
</table>

## What it does

- **Whole chart** shows the design. Stitches you have marked are drawn dark
  and the rest pale, so the picture fills in as you sew. Tap a place to look
  closer.
- **Closer** shows some thirty stitches across, numbered every ten, with the
  middle of the chart marked in the margins. Tap ten squares to open them.
- **Ten by ten** is the screen to sew from. Tap a stitch when it is sewn and
  again to unmark it. Tap the number beside a row or above a column to mark
  that row or column of the ten.
- **One thread at a time.** The signs in the ten are listed under it, each
  with the number left. Tap one and the others fade. **Mark** then marks only
  that thread, and **Next with this sign** goes to the next ten that needs it.
- **Threads** is the key: sign, number, name, stitches left, and strands when
  the chart gives them.
- **Undo** takes back the last forty marks, one at a time.

Every mark is saved as it is made. The app opens again at the chart and the
ten you left.

## Adding a chart

```sh
kobo send FILE --to crossstitch
```

FILE can be:

- An **OXS** chart (Open Cross Stitch), which most chart programs can save.
  Stitches the file marks as done arrive marked.
- A **PNG or JPEG picture**. The computer turns it into a chart before
  sending it. `--stitches N` sets how wide it is and `--colours N` how many
  colours it may use.

Your marks belong to one exact file. A chart you change and send again is a
new chart in the list.

## Limits

- Charts up to 500 by 500 stitches and 100 threads, in files up to 16 MB, and
  80 charts at once.
- The signs are this app's own. The ones named in a chart file belong to
  typefaces the reader does not have.
- A backstitch, knot or bead is drawn but not marked. A square shared by two
  threads is marked as one and counted under its first thread. Which half is
  which can differ between chart programs, so check a halved square against
  the original.
- PDF charts and the private formats of chart programs are not read.
- Charts made from pictures name their colours plainly, such as *Dark red*.
  Thread makers' colour tables are not free to pass on, so no numbers are
  given.

## The sample chart

*Border from an oriental carpet*, 72 by 40 stitches, is figure 288, "Pattern
for borders or groundings", from *Encyclopedia of Needlework* by Thérèse de
Dillmont (1886), in the public domain. The scan is from
[Project Gutenberg, ebook 20776](https://www.gutenberg.org/ebooks/20776).

`make/digitise.py` reads the chart from the scan. The thread names and
numbers are the ones printed under the figure. They are more than a century
old, and some are no longer sold. Three things are not from the book:

- The key leaves out one sign, upright lines, which 17 squares carry. The
  chart calls it *Not in the book's key*.
- One square, column 31 of row 8, lost its point in printing. It is given
  the sign its repeat calls for.
- The shades on screen were chosen by eye from the names.

`make/fixtures.py` writes the shelf that `drive-sent.kobo` starts from.

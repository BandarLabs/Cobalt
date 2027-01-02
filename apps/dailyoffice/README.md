# Daily Office

Morning Prayer and Evening Prayer from the 1979 Book of Common Prayer, Rite
Two, for any day from 1980 to 2199. The app works out the date's place in the
church year and sets the whole office in order, with its psalms, readings,
canticles and collects where they are said. There are no other pages to find.

Everything is on the reader. The app never uses the network.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/today.png" alt="The day, with its psalms and readings"><br>The day, with its psalms and readings</td>
<td width="50%" valign="top"><img width="300" src="screenshots/page.png" alt="An office as it is read"><br>An office as it is read</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/month.png" alt="A month of the church year"><br>A month of the church year</td>
<td width="50%" valign="top"><img width="300" src="screenshots/contents.png" alt="The parts of an office"><br>The parts of an office</td>
</tr>
</table>

## How to use it

- The first screen shows a day: its name, its season, which year of the
  lectionary it is in, and what each office appoints. Tap **Morning Prayer** or
  **Evening Prayer** to read it from beginning to end. An office left part way
  says **Continue**.
- In an office, tap the right side to turn on and the left to turn back. Tap
  the middle for the type size, the front light and the **Contents**, which go
  straight to a psalm, a reading or the prayers.
- **Day before** and **Day after** move by a day, and so do the page buttons.
  **Today** comes back.
- **Calendar** shows a month with its holy days shaded and named. Tap a day to
  see it.
- **Settings** holds the choices the book leaves open:
  - three readings shared between the two offices, two at each, or all three
    at one office
  - whether optional psalms and verses are said
  - verse numbers in the readings
  - the Confession of Sin, and whether the absolution is worded for a priest
  - the traditional or the contemporary Lord's Prayer
  - Suffrages A or B

The app opens where it was closed. On a new day it opens on that day.

## How a day is worked out

- The seasons, the movable feasts and the numbered Propers follow the rules in
  the book's Calendar of the Church Year. Year One begins on the First Sunday
  of Advent before an odd-numbered year.
- A feast that falls on a Sunday, in Holy Week or in Easter Week moves as the
  book directs. The Presentation, the Transfiguration and All Saints' Day are
  kept on a Sunday.
- Three readings are shared as the book suggests: the Gospel in the evening in
  Year One and in the morning in Year Two. For two at each office, the
  evening's first is the Old Testament reading of the other year.
- Canticles follow the Table of Suggested Canticles.
- Where the book prints several opening sentences, antiphons, prayers for
  mission or closing sentences, they are taken in turn by the date.
- The only directions on the page are the book's own.

## What to know

- Rite Two only. Rite One, Noonday Prayer and Compline are not here.
- Only the feasts with psalms and readings of their own in the book's table of
  Holy Days are kept. Lesser feasts are not.
- Where the lectionary offers two readings for a day, the first is given. In
  some weeks that means Esther and not Judith.
- Where a reading begins or ends inside a verse, the whole verse is given.
- A few verses that older translations number are not in this one, such as
  Acts 8:37, because the manuscripts it follows do not have them. The number
  is passed over.
- Marks made in an office last for that day.
- Changing a setting gives up the place in an office half read, because the
  pages before it change.

## Permissions

- `frontlight-control` lets the light control on the reading page work.

## Sources

**The Book of Common Prayer, 1979.** The order of service, psalter, collects,
canticles, calendar and lectionary. It is in the public domain. Church
Publishing, which publishes it for the Episcopal Church, has stated: "The Book
of Common Prayer is in the public domain. This means that no copyright
permission is required" (copyright brochure, 2015, as quoted on the Wikimedia
Commons page for the book). The text here was taken from the transcription at
justus.anglican.org and compared word for word with the PDF issued by the
Episcopal Church. It has not been certified by the Custodian of the Standard
Book.

**The World English Bible Updated,** from eBible.org, for the readings. It is
in the public domain. "World English Bible" is a trademark of eBible.org. The
words are unchanged. Footnotes and headings are left out, and the closing
verses of Romans stand at 16:25 to 27, where the lectionary cites them. The
psalms, canticles and sentences are the Prayer Book's own.

| File | Holds | Size |
| --- | --- | --- |
| `scripture.txt` | the verses the lectionary appoints | 2.4 MB |
| `psalter.txt` | 150 psalms, 2,507 verses | 0.2 MB |
| `lectionary.txt` | both years, and the Holy Days | 55 KB |
| `collects.txt`, `canticles.txt`, `office.txt` | the rest of the service | 70 KB |

## How it was checked

- Easter Day against the book's table for 1900 to 2089. All 190 years agree.
- The movable feasts against the book's table for each date of Easter. The row
  for Easter on April 2 prints Proper 5 for June 4. The book's own rule gives
  Proper 4, the Sunday closest to June 1, and the app follows the rule.
- The calendar against the lectionary pages at satucket.com: 3,987 days in
  twelve years from 1998 to 2018, with 457 feasts. The one difference is
  Independence Day on a Sunday, in 1999 and 2004, which the book's rule moves
  to Monday.
- Psalms and readings against the dated pages at the same site: 664 days from
  2000 to 2027, in every season but Christmas, and 26 days of the Christmas
  seasons of 2025 and 2026. All agree and are in `fixtures`, where the tests
  read them. Days the site gives differently were settled from the printed
  table. One is January 3, 2027, where the site has Year Two's first reading.
- The lectionary table against the text of the publisher's 2007 printing and
  three transcriptions: a JSON edition, the satucket.com week pages and
  bcponline.org. Misprints were put right where the others agree.
  `tools/build_lectionary.py` lists each one.

## Development

```sh
cargo test -p kobo-dailyoffice
python3 scripts/check-apps-sim.py dailyoffice
```

`tools/` has the scripts that made and checked the files in `src/data`. They
expect the sources above in a folder called `dl` beside them and write to
`out`. The fixed words in `office.txt` and `canticles.txt` were set by hand, and
`tools/office_check.py` compares them with the PDF.

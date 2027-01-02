# Day Board

Day Board shows the day, the part of the day, the date and up to three notes in
letters large enough to read from an armchair. It is made for somebody with
memory loss, and it is set up by somebody else.

    Friday
    afternoon
    25 December 2026
    2:05

    This evening at 6:30
    Phone call with Tom

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/notes.png" alt="The day, the time and notes from family"><br>The day, the time and notes from family</td>
<td width="50%" valign="top"><img width="300" src="screenshots/board.png" alt="The board with no notes"><br>The board with no notes</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/looks.png" alt="How the board can look"><br>How the board can look</td>
<td width="50%" valign="top"><img width="300" src="screenshots/setup.png" alt="Setting the board up"><br>Setting the board up</td>
</tr>
</table>

## Setting it up

1. Open Day Board and check the time it gives. If it is wrong, choose your city
   under Time zone in Cobalt Settings and open Day Board again.
   Times are written in 24-hour or 12-hour form, as chosen under Time there.
2. Add notes, from a calendar the family shares or from a list, as below.
3. Under When the clocks change, choose where the reader is.
4. Tap Show the board and let the reader turn auto-sleep off when it asks.
5. Put the reader on a charger, on a stand, where it is easy to see.

From then on the app opens on the board. Touching the top edge brings up a bar,
and its back arrow leads to the settings. The settings put the board back by
themselves: after a minute on the first screen, after five on the others.
Touching anywhere else does nothing.

## Notes

**A shared calendar.** Most calendars give out a private link that ends in
`.ics`. Type it on the reader, or put it alone in a text file and send that:

    kobo send link.txt --to dayboard

The calendar is read every half hour while the board shows. The board keeps the
next 90 days, so it goes on without the network.

**A list.** Write one note on each line of a text file and send it the same way:

    2026-12-27 14:00-16:00 Sarah is coming for tea
    27 December 2026 2pm Sarah is coming for tea
    2026-12-28 The boiler will be mended
    2026-12-28 to 2026-12-30 Tom is in Spain
    every Tuesday 10:00-15:00 Day centre
    every weekday 08:00 Anna comes to help

A line that starts with `#` is skipped. A line with no date, or a date with no
year, is not used, and the Notes screen says which one it was. A new list takes
the place of the one before it.

**A calendar file.** `kobo send family.ics --to dayboard` shows a calendar that
has no link. A list, a file and a link can be used together.

Write a note as something true to read all day: "Sarah is coming for tea" is
clearer than "Sarah" or "Tea w/ S".

## What the board does

- The day and the part of the day are always the largest words, at the same
  size every day.
- The morning begins at 6:00, the afternoon at noon, the evening at 18:00 and
  the night at 22:00. All but noon can be moved.
- The name of the day changes when the morning begins, so at two in the morning
  the board reads Friday night, not Saturday. It can be set to change at
  midnight.
- A note says when it is ("This afternoon at 2:00", "Now, until 4:00") and
  leaves the board when it is over. One with no end stays for an hour.
- Notes with a time come before notes that last all day. When there are more
  than three, the rest appear as the others pass.
- The board never shows a fault. If a calendar cannot be read, the settings say
  why.
- If the reader's clock has been reset, the board says it does not know the day.
  It does not guess.

## Limits

- The reader has to stay on its charger. On battery it runs down, and Cobalt
  stops keeping it awake when the battery is low.
- After the reader restarts, somebody has to open Day Board again.
- A six inch panel has to stand near the chair. It is not a wall clock.
- It is not a reminder for medicine. It makes no sound and nobody is told
  whether a note was read.
- The words on the board are in English. Notes can use the Latin, Greek and
  Cyrillic alphabets. Other scripts show as empty boxes.
- A calendar larger than 1 MB is not read.

## Why it looks like this

The day and the part of the day in words, few words on the page, high contrast
and nothing that moves follow what is published for dementia clocks and
documents:

- [Tips for dementia-friendly documents](https://www.alzheimers.org.uk/dementia-professionals/dementia-experience-toolkit/real-life-examples/tips-dementia-friendly-documents),
  Alzheimer's Society
- [An account of an e-ink board kept for a parent with
  amnesia](https://jan.miksovsky.com/posts/2024/11-12-momboard), Jan Miksovsky

It has not been tried with people who have dementia.

The letters are Atkinson Hyperlegible, with DejaVu Sans Mono for letters it does
not have. Both are part of Cobalt.

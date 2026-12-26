# Five-Year Diary

One day of the year to a page, with five years on it. What you write today
goes under what you wrote on the same day last year and the years before.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/two-years.png" alt="The same day in two years"><br>The same day in two years</td>
<td width="50%" valign="top"><img width="300" src="screenshots/writing.png" alt="Writing the day's lines"><br>Writing the day's lines</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/dates.png" alt="The days written so far"><br>The days written so far</td>
<td width="50%" valign="top"><img width="300" src="screenshots/found.png" alt="Finding a word"><br>Finding a word</td>
</tr>
</table>

## Writing

- The diary opens on today. Tap **Write**, or the middle of the page, and type
  on the keys drawn on the panel.
- With a Bluetooth keyboard connected, start typing on today's page. The drawn
  keys go away and come back when you tap the page. Enter finishes the entry.
  Keyboards are paired in Settings or in the stock Kobo reader, not in the
  diary.
- An entry can be 500 characters, about four or five printed lines. The
  number left is shown for the last hundred.
- Words are kept as you type them, one word at a time.
- **Change** opens today's entry again. To write in an earlier year, choose
  **Write in another year** from the menu. A day that has not come yet cannot
  be written in.

## Finding a day

- Tap the edges of the page, or use the page buttons, to go a day back or on.
- **Dates** shows a month. Shaded dates have something written in one of the
  five years.
- **Find a word** in the menu lists every entry with that word, newest first.
- Once there are more than five years, the menu has the years before.
- In the first five years the page also shows the years still to come. On 29
  February only leap years are shown.

If five long entries do not fit one page, the day runs on to the next.

## Copying it out and in

**Copy to computer** in the menu saves the whole diary as Markdown. Then, on
your computer:

```sh
kobo export --app diary --out FOLDER
```

To bring in a diary, put a line with the date above each entry and send the
file. Both `.md` and `.txt` are read.

```text
25 December 2025
Everyone here for lunch.

2025-12-26
Quiet.
```

```sh
kobo send FILE --to diary
```

The entries are added the next time you open the diary. A day that already has
something written keeps it, and the diary says how many days that was. Entries
over 1,500 characters are left out and counted.

## What to know

- The diary is kept on the reader and sent nowhere. It is not encrypted and
  has no password: anyone holding the reader can open it.
- It holds 240 months, which is twenty years of writing every month.
- If the reader has lost the date, set it in the Kobo settings first. Nothing
  can be written until then, so that no entry is filed under the wrong year.
- A month whose record is damaged is left as it is and the page says so. The
  other months still open.
- Entries are plain text, and are changed from the end: there is no moving
  about inside one.

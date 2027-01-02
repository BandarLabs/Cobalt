# Calendar

Your calendars as the pages of a printed diary: a day, a week or a month on one
page each. It reads them and changes nothing. Beside them it keeps a timetable,
the school or work week that repeats, with what is on now and what comes next
marked. Either is useful without the other.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/week.png" alt="A week on one page"><br>A week on one page</td>
<td width="50%" valign="top"><img width="300" src="screenshots/day.png" alt="A day by the hour"><br>A day by the hour</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/month.png" alt="A month"><br>A month</td>
<td width="50%" valign="top"><img width="300" src="screenshots/timetable-week.png" alt="A timetable kept beside the calendars"><br>A timetable kept beside the calendars</td>
</tr>
</table>

## Adding a calendar

1. In your calendar's settings on the web, copy its private link.
   - Google Calendar: Settings, the calendar's name, "Secret address in iCal
     format".
   - Apple iCloud Calendar: share the calendar as a public calendar and copy the
     link. It begins with `webcal`.
   - Outlook: Settings, Shared calendars, "Publish a calendar", the ICS link.
2. Put the links in a text file, one on each line, with a name in front if you
   want one.

   ```
   Family https://example.com/family.ics
   Work webcal://example.com/work.ics
   ```

3. Send it: `kobo send FILE --to calendar`

A calendar file ending in `.ics` can be sent the same way. It shows what was in
the file and is not brought up to date until you send it again.

The reader keeps up to 12 calendars.

## Adding a timetable

**Type it on the reader.** Choose Add a timetable, then Type a week. Open a day
and choose the row that adds to it. One line is one entry:

```
8:50-9:40 Maths, Room 12
```

What stands after the last comma is the place. End the line with `week A` or
`week B` if it is only in one of two weeks. Once one day is typed, the times of
its entries are offered for the other days.

**Send it.** `kobo send FILE --to calendar`. The timetable gets the name of the
file. Send a file with the same name again to bring it up to date. The file can
be any of these:

- The timetable as it hangs on the wall. Save the spreadsheet as CSV, with the
  days along the top and the times down the side. In a cell, the first line is
  the title and the rest is the place.

  ```
  ,Monday,Tuesday
  08:50-09:40,"Maths, Room 12","Art, Studio"
  ```

- A list, saved as CSV. The first line names the columns. `day` may be several
  days, such as `Mon-Fri`. `week` is `A`, `B` or empty. A `teacher` column is
  added to the place.

  ```
  day,start,end,title,place,week
  Mon,08:50,09:40,Maths,Room 12,
  Thu,22:00,06:00,Night shift,Ward 3,B
  ```

- Plain text, with each day on a line and its entries under it, or with the day
  in front of each entry.

  ```
  Monday
  8:50-9:40 Maths, Room 12
  9:40-10:30 French
  Fri 9-10 PE
  ```

Commas, semicolons and tabs all work as separators, and times may be written as
`08:50`, `8.50`, `850` or `8:50 am`. A line that cannot be read is left out and
named. A `.txt` file is taken for calendar links or for a timetable by what is
in it, and one that is neither is refused with the reason.

**Make it from a calendar.** The page of a calendar that repeats a week has a
button for it. The weeks are laid over each other and what is in most of them
becomes the timetable, so holidays and one-off trips do not show. A rota of two
weeks is found by itself.

The reader keeps up to six timetables, one for each child or job.

## Using it

- **Today** is the day's page: its events, and under them in smaller type what
  the timetables have. When the day is short, the days after it follow. Each
  timetable can be kept off this page.
- **Week** and **Month** open any day you tap. The arrows at the top go back and
  on. Tapping Week or Month again returns to the present one.
- **Timetable** is the week that repeats, with a column for each day. Saturday
  and Sunday get one when something is on them. A black bar marks what is on
  now, a dashed one what comes next, and the line at the foot says both in
  words. Tap a day to add to it, change it or remove something. With several
  timetables, or two weeks that take turns, the page keys go through them.
- A black bar at the left marks today in the week and what is going on now on
  the page of the day.
- **Calendars** lists the calendars and timetables, and says when each calendar
  was last copied. From there you can add, hide and remove them.
- The gear on the Timetable page has its name, and **Two weeks** for a week A
  and a week B that take turns.
- **Settings**, on the page of calendars, has weeks that begin on Sunday and a
  switch that keeps the page on show. Times are written in 24-hour or 12-hour
  form, as chosen under Time in Cobalt Settings.

## Your links stay private

Whoever has one of these links can read the calendar. The app never shows a
link, repeats it in a message or writes it to a log. The file you sent is
deleted from the shelf as soon as its links are saved in the app's own store,
and the copies on the shelf are named by number. Links are always asked for over
an encrypted connection, also when they are written as `http` or `webcal`.

## Without a network

Every page is drawn from the last copy, and the line at the foot says when that
was made. While the app is open it asks for a new copy once an hour. A timetable
needs no network at all.

## Limits

- Calendars are read-only. There are no reminders, because an app cannot wake
  the reader.
- A calendar can be up to 4 MB.
- Repeats, exceptions, moved events and time zones are followed. An event that
  cannot be read is left out and counted on the calendar's own page.
- "This and all following events" moved as a group are shown only where the
  calendar writes them out, which the large services do.
- The reader tells apps how far it is from UTC now, and not where it is. Events
  after the clocks change are right when one of your calendars names your own
  time zone, as the large services do.
- One timetable holds up to 120 entries, each up to 14 hours long. Three things
  at the same time fit side by side in its week. With more, the page says so and
  the day lists all of them.
- Rotas of three weeks or more are not supported.
- In a timetable file, days are read as English names or as numbers, 1 for
  Monday.
- A timetable made from a calendar does not follow it. The same button brings it
  up to date.

## Sources

There is no bundled content. The time zone rules come from the tz database; see
`crates/kobo-ics`. The calendars and timetables in `fixtures/` are made up, by
`tools/fixtures.py`.

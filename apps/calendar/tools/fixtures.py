#!/usr/bin/env python3
"""Makes the calendars, timetables and simulator state used by the tests and routes.

Everything in them is made up. The dates are around Wednesday 16 December 2026,
the day the tests take for today.

    python3 apps/calendar/tools/fixtures.py
"""

import datetime
import hashlib
import json
import shutil
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent / "fixtures"

LONDON = """BEGIN:VTIMEZONE
TZID:Europe/London
BEGIN:DAYLIGHT
TZOFFSETFROM:+0000
TZOFFSETTO:+0100
TZNAME:BST
DTSTART:19700329T010000
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU
END:DAYLIGHT
BEGIN:STANDARD
TZOFFSETFROM:+0100
TZOFFSETTO:+0000
TZNAME:GMT
DTSTART:19701025T020000
RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU
END:STANDARD
END:VTIMEZONE"""


def fold(line):
    """Breaks a line after 74 bytes, as the format asks."""
    data = line.encode()
    parts = []
    while len(data) > 74:
        cut = 74
        while data[cut] & 0xC0 == 0x80:
            cut -= 1
        parts.append(data[:cut])
        data = b" " + data[cut:]
    parts.append(data)
    return b"\r\n".join(parts)


def calendar(name, events):
    lines = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//Example//Example//EN",
             f"X-WR-CALNAME:{name}", "X-WR-TIMEZONE:Europe/London", *LONDON.splitlines()]
    for number, event in enumerate(events):
        lines += ["BEGIN:VEVENT", f"UID:{number}-{name.lower()}@example.com",
                  "DTSTAMP:20261201T080000Z", *event, "END:VEVENT"]
    lines.append("END:VCALENDAR")
    return b"\r\n".join(fold(line) for line in lines) + b"\r\n"


def timed(title, day, start, end, *more):
    return [f"DTSTART;TZID=Europe/London:{day}T{start}00", f"DTEND;TZID=Europe/London:{day}T{end}00",
            f"SUMMARY:{title}", *more]


def whole(title, first, after, *more):
    return [f"DTSTART;VALUE=DATE:{first}", f"DTEND;VALUE=DATE:{after}", f"SUMMARY:{title}", *more]


FAMILY = calendar("Family", [
    timed("Swimming", "20260907", "1730", "1815", "RRULE:FREQ=WEEKLY;BYDAY=MO",
          "LOCATION:Leisure centre", "EXDATE;TZID=Europe/London:20261221T173000"),
    # Every day, so that a route finds an event whatever day it runs on.
    timed("Walk the dog", "20260901", "0730", "0800", "RRULE:FREQ=DAILY", "LOCATION:Mill Field",
          "DESCRIPTION:Round by the river if it is dry.\\nThe gate sticks\\, so lift it."),
    timed("Bins out", "20260903", "0700", "0710", "RRULE:FREQ=WEEKLY;BYDAY=TH"),
    timed("Dentist\\, Ada", "20261216", "0910", "0940", "LOCATION:14 Mill Lane"),
    timed("School play", "20261216", "1530", "1645", "LOCATION:School hall",
          "DESCRIPTION:Doors open at 15:15. Seats are not numbered.\\n\\nBring a coat for the walk "
          "home and the costume bag from the peg by the door. There is a collection for the "
          "drama club at the end\\, in coins if you can."),
    timed("Choir practice", "20260909", "1900", "2030", "RRULE:FREQ=WEEKLY;BYDAY=WE;UNTIL=20261230T235959Z",
          "LOCATION:St Mary's"),
    whole("Grandma's birthday", "20101217", "20101218", "RRULE:FREQ=YEARLY"),
    whole("School holidays", "20261219", "20270104"),
    whole("Cousins staying", "20261227", "20261231"),
    timed("Dinner with the Okafors", "20261218", "1900", "2200", "LOCATION:Ours"),
    timed("Train to Leeds", "20261222", "1033", "1249", "LOCATION:King's Cross"),
    timed("Parents' evening", "20261215", "1800", "1900"),
    timed("New Year's Eve party", "20261231", "2100", "2359"),
])

WORK = calendar("Work", [
    timed("Stand-up", "20260907", "0930", "0945", "RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"),
    timed("Budget review", "20261216", "1100", "1200", "LOCATION:Room 2"),
    timed("One to one", "20261208", "1400", "1430", "RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU"),
    timed("Year in numbers", "20261217", "1500", "1600", "LOCATION:Large meeting room"),
    whole("Office closed", "20261224", "20270102"),
])


PERIODS = ["08:50-09:40", "09:40-10:30", "10:50-11:40", "11:40-12:30", "13:20-14:10", "14:10-15:00"]
GRID = [
    ["Maths|Room 12", "English|Library", "Science|Lab 2", "Maths|Room 12", "French|Room 4"],
    ["French|Room 4", "Maths|Room 12", "Science|Lab 2", "History|Room 9", "English|Room 7"],
    ["Science|Lab 1", "Geography|Room 8", "English|Room 7", "French|Room 4", "Maths|Room 12"],
    ["History|Room 9", "Music|Hall", "Maths|Room 12", "Science|Lab 1", "Geography|Room 8"],
    ["PE|Gym", "Computing|Room 20", "Drama|Hall", "English|Room 7", "Form time|Room 3"],
    ["PE|Gym", "Computing|Room 20", "", "Religious studies|Room 9", "Assembly|Hall"],
]


def grid():
    lines = [",Monday,Tuesday,Wednesday,Thursday,Friday"]
    for period, row in zip(PERIODS, GRID):
        cells = ['"' + cell.replace("|", "\n") + '"' if cell else "" for cell in row]
        lines.append(",".join([period, *cells]))
    return ("\n".join(lines) + "\n").encode()


ROSTER = b"""day,start,end,title,place,week
Mon,06:00,14:00,Early shift,Ward 3,A
Tue,06:00,14:00,Early shift,Ward 3,A
Thu,14:00,22:00,Late shift,Ward 5,A
Fri,14:00,22:00,Late shift,Ward 5,A
Mon,14:00,22:00,Late shift,Ward 3,B
Wed,22:00,06:00,Night shift,Ward 3,B
Thu,22:00,06:00,Night shift,Ward 3,B
Sat,09:00,17:00,Clinic,Ward 1,B
Wed,10:00,11:30,Training,Seminar room,
"""


def school():
    """A term of dated lessons, with a holiday, a trip and art every other week."""
    lines = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//Example//Example//EN", "X-WR-CALNAME:Year 8"]
    number = 0

    def event(date, start, end, title, place):
        nonlocal number
        number += 1
        day = date.strftime("%Y%m%d")
        lines.extend(["BEGIN:VEVENT", f"UID:{number}@example.com", "DTSTAMP:20260901T080000Z",
                      f"DTSTART:{day}T{start}00", f"DTEND:{day}T{end}00", f"SUMMARY:{title}",
                      f"LOCATION:{place}", "END:VEVENT"])

    first = datetime.date(2026, 11, 16)
    for week in range(5):
        for weekday in range(5):
            date = first + datetime.timedelta(days=7 * week + weekday)
            if (week, weekday) == (3, 0):
                continue
            event(date, "0850", "0940", "Maths", "Room 12")
            event(date, "0940", "1030", ["French", "English", "Science", "History", "PE"][weekday], "Room 4")
            if weekday == 2:
                event(date, "1050", "1230", ["Music", "Art"][week % 2], "Studio")
    event(datetime.date(2026, 11, 26), "1300", "1500", "Museum trip", "Town")
    lines.append("END:VCALENDAR")
    return ("\r\n".join(lines) + "\r\n").encode()


# A week written by hand, with the days over their entries.
TOM = b"""Monday
9:00-10:30 Nursery, Green room
Tuesday
9:00-10:30 Nursery, Green room
15:30-16:15 Swimming, Leisure centre
Wednesday
9:00-10:30 Nursery, Green room
Friday
10:00-11:00 Music, Library
"""


def sent(folder, files):
    """Lays out a simulator shelf as `kobo send` leaves it."""
    shelf = HERE / folder / "cobalt-sim-data" / "calendar"
    shelf.mkdir(parents=True)
    entries = []
    for title, kind, data in files:
        digest = hashlib.sha256(data).hexdigest()
        name = f"sent-{digest[:16]}.{kind}"
        (shelf / name).write_bytes(data)
        entries.append(dict(file=name, title=title, kind=kind, bytes=str(len(data)), sha256=digest))
    manifest = dict(format="app-inbox", version="1", files=entries)
    (shelf / "inbox.v1").write_text(json.dumps(manifest, separators=(",", ":")))


def main():
    HERE.mkdir(exist_ok=True)
    (HERE / "family.ics").write_bytes(FAMILY)
    (HERE / "work.ics").write_bytes(WORK)
    (HERE / "maya.csv").write_bytes(grid())
    (HERE / "roster.csv").write_bytes(ROSTER)
    (HERE / "school.ics").write_bytes(school())
    for folder in ("sent", "links", "timetables", "together"):
        if (HERE / folder).exists():
            shutil.rmtree(HERE / folder)
    sent("sent", [("family", "ics", FAMILY), ("work", "ics", WORK)])
    links = b"# My calendars\nFamily https://calendar.example/family/private-0000/basic.ics\nnot a link\n"
    sent("links", [("calendars", "txt", links)])
    sent("timetables", [("Maya", "csv", grid()), ("Roster", "csv", ROSTER)])
    sent("together", [("Family", "ics", FAMILY), ("Tom", "txt", TOM), ("Maya", "csv", grid())])


if __name__ == "__main__":
    main()

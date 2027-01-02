# Sleep wallpapers

In Settings, open **Battery & sleep**, turn on **Stay in Cobalt when asleep** and
choose **Sleep wallpaper**. The Mac app has the same Static and Dynamic
collections. The examples below use sample data and show both random choices.

![Static and dynamic collections](media/desk-picker.jpg)

[Compare the dynamic choices that need no app in greyscale and colour](../README.md#dynamic-wallpapers).

![Colour wallpaper previews](media/desk-wallpapers.jpg)

**Static** keeps a picture until you wake the reader. Random pictures
chooses from Cobalt’s collection and wallpapers you sent, once per sleep.
Frame photos are separate. Pick one directly or use Family frame.

**Dynamic** updates while the reader sleeps. The picker shows examples.
Your actual wallpaper uses the reader’s clock, saved content and available
Wi-Fi. Random shuffles offline designs every two hours on desk power and
every four hours on battery. It excludes your photos, books and calendar,
and the pages filled by apps.
Through the day shows moons before 06:00, weather from 06:00, art from
10:00, daylight from 16:00 and the sky from 19:00.

Apps can add wallpapers of their own to **Dynamic**. Install Verses from the
App Store and open it once, and **Poem of the day** appears there with a new
poem each day. It works without Wi-Fi.

| Scene | Auto on external power | On battery or Battery saver |
| --- | --- | --- |
| Weather window, The day ahead | 30 minutes | 3 hours |
| Family frame, Daylight | Hourly | 6 hours |
| The Cobalt Times, NASA News | Midnight and noon | Midnight and noon |
| Both moon calendars, The daily print, Space archive, Astronomy, Earth from space, On this day, Botanical almanac, Year in dots, Reading life, Tonight’s sky, Postcards, Front page, Chess puzzle | Local midnight | Local midnight |
| Poem of the day, from Verses | Local midnight | Local midnight |

Auto switches to the slower schedule when unplugged. Battery saver keeps
it even on power. Scheduled wakes stop on low battery. On readers without
a usable RTC alarm, or if another alarm is already set, the next sleep
uses the current date. A powered reader resting in Cobalt checks the time
directly. The frontlight stays off during scheduled updates.

## On a Clara BW

The first two screen captures show a battery wake test with simulated
dates. The ring moves from 31 December to 1 January without changing
the reader’s clock. The third shows a live weather update while charging
over USB. All three come from the Clara BW framebuffer.

![December and January moon calendars followed by the Bengaluru forecast on a Clara BW](media/desk-clara-bw.webp)

## Personalise a scene

Run `kobo wallpaper ls` to see all names. For example, after pairing,
run these commands to set a city, use Auto and choose Weather window.

```sh
kobo sleep stay on
kobo wallpaper location "12.97,77.59,Bengaluru"
kobo wallpaper mode auto
kobo wallpaper choose weather
```

Times are written in 24-hour or 12-hour form, as chosen under **Time** in
Settings on your Kobo.

The city defaults to the representative city of your chosen time zone
where available. Use coordinates in your local time zone. Weather window
and the morning part of Through the day send rounded coordinates to
Open-Meteo. Daylight and Tonight’s sky calculate approximate times and
sky positions locally. The sky chart is for 21:00, with north at the top.

For The day ahead, import a local file with a date, time and title per
line, separated by tabs. It shows up to three events for today, with weather when a recent forecast is already available.

```sh
printf '2026-12-16\t10:30\tDesign review\n' > agenda.tsv
kobo wallpaper agenda agenda.tsv
kobo wallpaper choose agenda
```

Family frame rotates pictures sent with `kobo frame push`. Reading life
uses Books’ most recent reading position, cover when available, and a
streak counted from days on which Books saves a reading position.
Use `kobo wallpaper highlight "A favourite line"` to display a quotation.
The reader never chooses an annotation for you. The three personal scenes
are visible to anyone who can see the reader. Use `clear` in place of the
city, file or quotation to remove it.

## Pages from your apps

Two scenes are filled by an app from the Store. Each is off until you
choose it, and Random and Through the day never pick one.

| Scene | App | What to do first |
| --- | --- | --- |
| Front page | Read Later | Sign in, sync, and open the articles whose text you want printed. |
| Chess puzzle | Lichess | Download puzzles. |

Opening the app leaves a dated record on the reader. The app does not run
while the reader sleeps, and these scenes make no request over Wi-Fi: the
reader reads the record and sets the page itself. A record covers up to 31
days, one page a day, and then starts again from its first page.

**Front page** leads with a different unread article each day. The
article’s opening is printed if you have opened it in Read Later, and its
title alone if you have not. The titles are visible to anyone who can see
the reader.

**Chess puzzle** shows the board from the side to move, with the answer to
the day before’s puzzle at the foot. The answer to today’s is never on the
page.

If the app is not installed, has not been opened yet, or left a record the
reader cannot use, the moon calendar takes its place.

### For app developers

An app writes its record with `kobo_sdk::sleep_page`. It is a text file
kept under the key `sleep-page-v1` in the app’s own store, one field to a
line and a tab between the name and the value:

```text
sleep-page-v1
kind	chess
day	20812
title	Lichess puzzle 00sHx
fen	q5nr/1ppknQpp/3p4/1P2p3/4P3/B1PP1b2/B5PP/5K2 w - - 1 1
answer	1. Be6+ Kd8 2. Qf8#
```

`kind` is the scene’s name from `kobo wallpaper ls`. `day` starts an entry
and counts days since 1 January 1970 on the reader’s calendar. An optional
`until` line after `kind` names the last day the record is true, for a list
or a plan. The record carries words and positions and no layout.

| Kind | Fields of an entry |
| --- | --- |
| `front-page` | `title`, `by`, `minutes`, and a `text` for each opening paragraph |
| `chess` | `title`, `fen`, `answer` |

The reader accepts at most 64 KiB, 31 entries and 4 KiB to a field. It
refuses the whole record if the version or kind is unknown, a day appears
twice, a line has no tab or a value holds a control character. It passes
over field names it does not know, so a newer app still works on an older
reader. Each kind belongs to one app, and only that app’s store is read.

## Choose a newspaper

Choose **Dynamic → The Cobalt Times** on the reader or Mac. Pick an English
edition, then one to three sections in the order you want to read them.
Tap **Use this edition**. The tick marks your saved choice. On the reader,
saving starts the download if Wi-Fi is connected. If the headlines aren’t
ready at sleep, the paper prints its almanac edition: tonight’s moon, the
month, the day’s sunrise and sunset, and the next equinox or solstice. The
reader works all of it out by itself. Live headlines replace it
automatically when they arrive within the sync window.

The page has one lead story and up to four more, with the section and the
publisher over each. Headlines are set as large as the day’s words allow, so
the lead can be read from across a room. On a quiet day the almanac fills
the places that are left, down to a page with a single story. The picture is
one of twelve from the reader’s own collection, a different one each day. It
is not a photograph of the news, and its caption says what it is.

The paper comes out at midnight and at noon, and the top of the page says
whether it is the morning or the evening edition. Sunrise and sunset are for
the city you set, or the representative city of your time zone. The city is
printed beside them and never sent anywhere.

On a paired computer, this example selects the
India edition with Top, Science and Business in that order.

```sh
kobo wallpaper edition IN:top,science,business
```

Editions are India (IN), US, UK (GB), Canada (CA), Australia (AU),
New Zealand (NZ), Ireland (IE), Singapore (SG), South Africa (ZA) and
the Philippines (PH). Choose from top, world, business, technology,
sports, science, health and entertainment.

With more than one section, the stories are taken from each in turn. A
section with nothing left gives its place to the next.

**Prefer wider coverage** is on by default. Within the first eight stories
in each section, Cobalt favours stories with more distinct publisher names
in the Google News grouping. Ties keep feed order. Syndicated stories can
appear under several names, so this count cannot establish credibility
or independent confirmation. If grouping is missing, feed order applies.
To keep feed order, switch the preference off or append `:feed` to the
selection, for example `IN:top,science,business:feed`.

Google News receives the edition and sections. Its RSS feed is for
personal, non-commercial reading only. Cobalt shows publishers, skips
duplicate titles and does not open articles or download publisher photos.
Switching wallpapers stops those requests.

**NASA News** is a separate edition from NASA’s own feed.

## Example pages

The picker’s examples of the app pages are real ones: the opening of Henry
David Thoreau’s “Walking” (1862) with three essays from G. K. Chesterton’s
*All Things Considered* (1908), all out of copyright in the United States,
and Lichess puzzles uy83z and 00sHx, which Lichess publishes under CC0.

## Online sources

The daily print uses The Met’s Open Access collection: three days out of
four one of 106 engravings, etchings, woodcuts and lithographs, with the
old paper brought up to white, and on the fourth a painting or a colour
print. Each is a download of up to 4 MB a day. Space archive
uses NASA’s Image of the Day, Astronomy rotates curated NASA images,
and Earth from space dates the latest available EPIC photograph.
On this day uses Wikipedia. Its picture is the first Commons image of
the day's event marked public domain, CC0, CC BY or CC BY-SA, and the
screen names its author and licence. Non-commercial, no-derivatives,
GFDL-only and unrecognised licences are never shown; then the event
appears as text. No API keys are needed. See [credits and terms](../licenses/WALLPAPERS.md#desk-editions),
including the personal, non-commercial limit on free weather requests.

Wi-Fi must already be enabled and connected for a feed to refresh.
The first screen uses cached data or allows up to 850 milliseconds for
fresh data. If it is missing, a complete local photograph, artwork or
moon calendar takes its place. If the download finishes within the
14-second sync window, the full page replaces the local picture during
the same sleep. During scheduled sync the previous page stays on screen until
the new one is ready. The sleeping reader shows no setup prompts,
loading messages or sample data.

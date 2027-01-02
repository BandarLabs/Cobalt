# Sleep wallpapers

In Settings, open **Battery & sleep**, turn on **Stay in Cobalt when asleep** and
choose **Sleep wallpaper**. The Mac app has the same Static and Dynamic
collections. The examples below use sample data and show both random choices.

![Static and dynamic collections](media/desk-picker.jpg)

[Compare all 20 dynamic choices in greyscale and colour](../README.md#dynamic-wallpapers).

![Colour wallpaper previews](media/desk-wallpapers.jpg)

**Static** keeps a picture until you wake the reader. Random pictures
chooses from Cobalt’s collection and wallpapers you sent, once per sleep.
Frame photos are separate. Pick one directly or use Family frame.

**Dynamic** updates while the reader sleeps. The picker shows examples.
Your actual wallpaper uses the reader’s clock, saved content and available
Wi-Fi. Random shuffles offline designs every two hours on desk power and
every four hours on battery. It excludes your photos, books and calendar.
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
| Both moon calendars, The daily print, Space archive, Astronomy, Earth from space, On this day, Botanical almanac, Year in dots, Reading life, Tonight’s sky, Postcards | Local midnight | Local midnight |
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

## Choose a newspaper

Choose **Dynamic → The Cobalt Times** on the reader or Mac. Pick an English
edition, then one to three sections in the order you want to read them.
Tap **Use this edition**. The tick marks your saved choice. On the reader,
saving starts the download if Wi-Fi is connected. If a complete edition
isn’t ready at sleep, the paper shows a local almanac with artwork from
The Met and the current month. Live headlines replace it automatically
when all three stories arrive within the sync window.

On a paired computer, this example selects the
India edition with Top, Science and Business in that order.

```sh
kobo wallpaper edition IN:top,science,business
```

Editions are India (IN), US, UK (GB), Canada (CA), Australia (AU),
New Zealand (NZ), Ireland (IE), Singapore (SG), South Africa (ZA) and
the Philippines (PH). Choose from top, world, business, technology,
sports, science, health and entertainment.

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

## Online sources

The daily print uses The Met’s Open Access collection. Space archive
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

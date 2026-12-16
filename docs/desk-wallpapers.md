# Sleep wallpapers

In Settings, open **Power & Battery**, turn on **Stay in Cobalt** and
choose **Sleep wallpaper**. The Mac app has the same Static and Dynamic
collections. The examples below use sample data and show both random choices.

![Static and dynamic collections](media/desk-picker.jpg)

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

| Scene | Auto on external power | On battery or Battery saver |
| --- | --- | --- |
| Weather window, The day ahead | 30 minutes | 3 hours |
| Family frame, Daylight | Hourly | 6 hours |
| Morning paper | Midnight and noon | Midnight and noon |
| Both moon calendars, The daily print, Space archive, Astronomy, Earth from space, On this day, Botanical almanac, Year in dots, Reading life, Tonight’s sky, Postcards | Local midnight | Local midnight |

Auto switches to the slower schedule when unplugged. Battery saver keeps
it even on power. Scheduled wakes stop on low battery. On readers without
a usable RTC alarm, or if another alarm is already set, the next sleep
uses the current date. A powered reader resting in Cobalt checks the time
directly. The frontlight stays off during scheduled updates.

## Personalise a scene

Run `kobo wallpaper ls` to see all names. For example, after pairing,
run these commands to set a city, use Auto and choose Weather window.

```sh
kobo sleep stay on
kobo wallpaper location "12.97,77.59,Bengaluru"
kobo wallpaper mode auto
kobo wallpaper choose weather
```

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

## Online sources

The daily print uses The Met’s Open Access collection. Space archive
uses NASA’s Image of the Day, Astronomy rotates curated NASA images,
and Earth from space dates the latest available EPIC photograph. Morning
paper shows NASA headlines. On this day uses Wikipedia and only displays Commons images marked public domain or CC0. No API keys are
needed. See [credits and terms](../licenses/WALLPAPERS.md#desk-editions),
including the personal, non-commercial limit on free weather requests.

Wi-Fi must already be enabled and connected for a feed to refresh.
The first screen uses cached data or allows up to 850 milliseconds for
fresh data. If it is missing, a complete local photograph, artwork or
moon calendar takes its place. A late response can fill the cache for
next time. During scheduled sync the previous page stays on screen until
the new one is ready. The sleeping reader shows no setup prompts,
loading messages or sample data.

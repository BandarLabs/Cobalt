# Glance

Glance is the screen the reader shows while it sleeps: today as a month page
with the day marked, the weather where the reader is, the list they are
working through, and the book they left open.

## What it shows

- **Today.** The weekday and the date, then the month as a calendar page with
  today ringed. The calendar is drawn from the reader's own clock and time
  zone, so it is right on a device that has never been online.
- **Weather.** Current conditions and the two days after, for the place on
  screen. The first place is guessed from the network on first run; after that
  places are added by name, the way Apple Weather adds them, and the reader
  switches between them by tapping one.
- **The list.** Items typed on the panel, ticked on the panel. Two are drawn
  and the rest are counted in the section heading, because a sleeping panel has
  one page and no scrolling.
- **Now reading.** The title of the book the reader is in the middle of, and
  how far through it they are, from the stock reader's own library.

## Where the data comes from

- Forecasts and place search: [Open-Meteo](https://open-meteo.com/), which
  needs no account or key. Data by Open-Meteo is licensed CC BY 4.0.
- The first place, once: [ipapi.co](https://ipapi.co/), which answers with the
  city and coordinates of the network the reader is on. Nothing but the request
  itself leaves the device.
- The book: the stock reader's library on the device, through the `reading-now`
  capability.

Glance keeps no account. Everything it fetches is stored on the device, in the
application's own store, so the sleep screen is never blank.

## The list is its own

Cobalt's app stores are private per application, so Glance cannot read another
application's list. Its list is its own: items are added and ticked on the
panel. Sharing a list with a todo application needs a capability that does not
exist yet, and is noted in the pull request as the follow-up that would make
"todos from my todo app" literal.

## Capabilities

- `network` to fetch forecasts and search for places.
- `sleep-screen` to keep Glance on the panel while the reader sleeps.
- `reading-now` to see the book in progress. This is the narrow permission, not
  the whole shelf.

## Build and run

```sh
cd apps/glance
cargo run --manifest-path ../../crates/kobo-cli/Cargo.toml -- dev
```

`drive.kobo` drives the simulator through the screens the screenshots show.

## Licence

AGPL-3.0-only, like the SDK it links. Glance bundles no text, fonts or images:
every mark it draws is the platform's own, and every fact on it is fetched or
typed at runtime.

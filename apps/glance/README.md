# Glance

Glance is the screen the reader shows while it sleeps: today as a month page
with the day marked, the weather where the reader is, the list they are
working through, and the book they left open.

## What it shows

- **Today.** The weekday and the date, then the month as a calendar page with
  today ringed. The calendar is drawn from the reader's own clock and time
  zone, so it is right on a device that has never been online.
- **Weather.** Current conditions and the day ahead, for the place on screen.
  Places are added by name and the reader switches between them by tapping one.
  A reader who would rather not type a name can ask Glance to find the city,
  which is a question it asks first: the answer is one request carrying the
  reader's network address, and nothing is sent until that question is
  answered.
- **The list.** Items typed on the panel, ticked on the panel. One row is
  drawn, and the heading says how many are left, because a sleeping panel has
  one page and no scrolling.
- **Now reading.** The title of the book the reader is in the middle of, and
  how far through it they are, from the stock reader's own library.

## Where the data comes from

- Forecasts and place search: a public weather service that needs no account or
  key, asked for the coordinates of the place on screen. The forecast data is
  from Open-Meteo (https://open-meteo.com/) and is licensed CC BY 4.0.
- The city, once and only if the owner asks for it: a public location service,
  asked with the reader's network address. Nothing else is sent, no address is
  kept, and a reader with a place set up never asks either service where it is.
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

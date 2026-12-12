# WebBites

Read your [WebBites](https://webbites.io) RSS feeds, your Read later shelf and
your recent bookmarks on a Kobo. You sign in by scanning a QR code with your
phone, so nothing is typed on the reader and no password ever touches it.

This is the official WebBites app for Kobo.

## Requirements

A WebBites account and Wi-Fi on the Kobo. Install it from the Cobalt App Store
like any other app.

## Sign in

1. Open WebBites on the Kobo. It shows a QR code and a short code such as
   `BCDF-GHJK`.
2. Scan the QR code with your phone. WebBites opens, asking you to approve a
   sign-in for "WebBites for Kobo". Check that the code matches.
3. Approve. The Kobo notices within a few seconds, keeps the key, and loads
   your feeds.

The key is handed straight to the Cobalt runtime, which stores it bound to
`https://api.webbites.io` and attaches it to requests there and nowhere else.
The app never keeps it in its own storage, logs or screens.

## What it does

- **Feeds**: the unread total, then one row per feed with its unread count.
  Open a feed for its recent articles.
- **Unread** and **Later** (your Read later shelf): paged lists, with
  *Load more* at the end when there is more.
- **Library**: your boards and your recent bookmarks. Open a bookmark for its
  saved text, AI summary and notes.
- **Reading**: the AI summary first when WebBites has one, then the full
  extracted text with its pictures, falling back to the extracted text and
  then to the feed's own text. Opening an article marks it read, and the end
  of an article offers the next one.
- **Row menu** (the three dots on an article): mark read or unread, add or
  remove Read later. **Mark all read** (top bar) asks first.
- **New note**: write a short note and save it to WebBites.
- **Account**: counts, **Sync now**, reading options, **Sign out**.

## Reading options

- Pictures in articles, and a small picture beside each article in a list.
  Both are on until you turn them off.
- Lists drawn as cards instead of rows.
- **Offline reading**: keep the latest 5, 10, 20 or 40 articles, from the
  last day, three days, week, month or any time, with their pictures. Any
  feed or board can also be kept offline on its own, on top of those.

Your last sync is kept on the reader, and read marks and Read later changes
made without Wi-Fi are queued and sent at the next sync. An article that was
not kept needs a connection to open the first time.

## Limits

- Signing out cannot delete the key: Cobalt has no call for an app to remove
  a stored account. The key is replaced by a value no server accepts, and the
  cached feeds and queued changes are cleared. To revoke the real key, remove
  "WebBites for Kobo" under Settings, API keys on the website.
- Bookmarks come from the developer API (`/v1/api/bookmarks`), so each
  bookmark sync, and each bookmark opened, is a developer-API request against
  the plan's monthly allowance.
- No feed search or adding feeds, and no audio.
- Dates are shown as written days (`29 Nov 2026`), not "yesterday".
- Pictures come from the publisher's own address, fetched without the key.

## Develop

From the Cobalt checkout:

```sh
cargo test -p kobo-webbites -p kobo-policy
cargo clippy -p kobo-webbites -p kobo-policy --all-targets -- -D warnings
cargo run -p kobo-cli -- dev          # from apps/webbites
```

Layout: `src/api.rs` (requests and parsing), `src/model.rs` (what is held and
saved), `src/pending.rs` (changes waiting to be sent), `src/kept.rs` (articles
kept offline), `src/thumbs.rs` (list pictures), `src/settings.rs` (reading
options), `src/main.rs` (screens and flow), `src/tests.rs` (the whole app
under `AppRunner`).

Licensed AGPL-3.0, as the SDK it links requires.

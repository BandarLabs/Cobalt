# WebBites

Read your [WebBites](https://webbites.io) RSS feeds, your Read later shelf and
your recent bookmarks on a Kobo. You sign in by scanning a QR code with your
phone, so nothing is typed on the reader and no password ever touches it.

This is an unofficial companion app for the WebBites service.

## Requirements

Cobalt needs to know about this app's account. Cobalt keeps a fixed list of
which app may store which server-bound credential and where it may be sent
(`crates/kobo-policy`), and WebBites is not on that list in a stock Cobalt
release. Until the policy is part of Cobalt itself, build Cobalt from source
with the policy beside this app (`policy/` in the package this came in, or
`install.sh`). An app run on a Cobalt without it says so on the first screen
rather than failing quietly.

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
- **Unread**, **Later** (your Read later shelf) and **Saved** (bookmarks):
  paged lists, with *Load more* at the end when there is more.
- **Reading**: the AI summary first when WebBites has one, then the full
  extracted text, falling back to the extracted text and then to the feed's
  own text. Pictures are left out. Opening an article marks it read.
- **Row menu** (the three dots on an article): mark read or unread, add or
  remove Read later. **Mark all read** (top bar) asks first.
- **Account**: counts, **Sync now**, **Sign out**.

Your last sync is kept on the reader, and read marks and Read later changes
made without Wi-Fi are queued and sent at the next sync. Article text needs a
connection to open the first time.

## Limits

- Signing out cannot delete the key: Cobalt has no call for an app to remove
  a stored account. The key is replaced by a value no server accepts, and the
  cached feeds and queued changes are cleared. To revoke the real key, remove
  "WebBites for Kobo" under Settings, API keys on the website.
- Bookmarks come from the developer API (`/v1/api/bookmarks`), which gives a
  bookmark's title, link, description, AI summary and notes but not the saved
  page text, so those are what you can read. Each bookmark sync counts as one
  developer-API request against the plan's monthly allowance.
- No pictures, no feed search or adding feeds, no audio.
- Dates are shown as written days (`29 Nov 2026`), not "yesterday".
- Not tested on a real Kobo. The host-side tests drive the whole app against
  recorded replies; the device build and the live service were not run.

## Develop

From the Cobalt checkout:

```sh
cargo test -p kobo-webbites -p kobo-policy
cargo clippy -p kobo-webbites -p kobo-policy --all-targets -- -D warnings
cargo run -p kobo-cli -- dev          # from apps/webbites
```

Layout: `src/api.rs` (requests and parsing), `src/model.rs` (what is held and
saved), `src/pending.rs` (changes waiting to be sent), `src/main.rs` (screens
and flow), `src/tests.rs` (the whole app under `AppRunner`).

Licensed AGPL-3.0, as the SDK it links requires.

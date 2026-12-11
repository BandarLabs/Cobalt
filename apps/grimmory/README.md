# Grimmory

A [Grimmory](https://github.com/grimmory-tools/grimmory) client for Cobalt: browse
your library and shelves, read EPUB books straight from the server or download
them to read without Wi-Fi, and keep your reading status and place in step with
Grimmory. You sign in by scanning a QR code with your phone, or with a username
and password typed on the reader. Either way the app never holds a password.

This is an unofficial client and is not affiliated with the Grimmory project.

## Requirements

- A Grimmory server the reader can reach over HTTPS **by hostname**: the
  runtime does not accept a certificate for a bare IP address, and the server
  entry says so. It needs the QR sign-in (`/api/v1/auth/device/code` and
  `/token`) and, for the password sign-in, `/api/v1/auth/device/login`.
- Cobalt 0.3.70 or later. Cobalt keeps a fixed list of which app may store
  which server-bound credential and where it may be sent (`crates/kobo-policy`,
  `grimmory_credentials.rs`), and that release is the first with Grimmory on
  it, and with the dictionary and reader services the app uses.

## Using it

1. Open Grimmory and type the address you open Grimmory at (`https://…`).
2. Sign in one of two ways:
   - **QR code**: scan it, check that the short code matches, and approve the
     sign-in on your phone.
   - **Sign in with password**: type the username, then the password on the
     reader's masked keyboard. A wrong password says so beside the fields, and
     Use QR code goes back to the code.

   Either way the token goes straight to the Cobalt runtime, bound to the
   server you typed; the app never holds it. The password is saved by the
   runtime, not the app, and is replaced as soon as the server has answered.
3. **Home** is where the app opens: Continue reading, Recently added, On this
   device (what is saved on the reader) and Up next, all on one page with no
   paging: the parts sit side by side, in a grid of three columns, each spanning one to three of them,
   and a tap on a part's name opens all of it. The three dots hide, reorder or
   resize its parts. A small mark on a cover says the book
   is saved on the reader. With no Wi-Fi, or a server that does not answer, the
   app still opens and Home shows what is saved on the reader.
   **Library** is newest first and keeps loading as you page through it, as a
   list or (the grid button) a grid of covers, with search and a library
   switcher. A card with the title stands in until a cover arrives, and covers
   are cached on the reader. **Shelves** lists your shelves and their books. **Offline** is
   what is on the reader and works with no Wi-Fi. **Account** has covers, grid, sync,
   sign out and change server.
4. Open a book for its cover, facts and description. **Read now** streams the
   EPUB into memory; **Download for offline** keeps it (32 MB an EPUB, 64
   books). Mark it unread, reading or read, or reset its progress.
5. Your place is reported as you read. With no connection the change waits in a
   queue on the reader and goes out, in order, the next time it can.

## Comics and manga

A comic can be far bigger than Cobalt can fetch in one go (32 MiB) or hold in
memory, so the server cuts it into small CBZ **parts** and the app works one
part at a time. Choose **Image quality** on the book's screen first:

| Quality | Pages |
| --- | --- |
| High | Colour, larger than the screen so you can zoom. Biggest. |
| Balanced | Colour, sized to the screen. The default. |
| Small | Greyscale, sized to the screen. |
| Tiny | Greyscale at a lower resolution. Smallest. |

**Read now** fetches the part you are on and the next one when you turn past
the end of it, keeping nothing. **Download for offline** fetches every part and
keeps them all, so the comic reads with no Wi-Fi at the quality you chose. A
part's pages are numbered from 1 and the title says which part it is. Your
place is kept over the whole comic and reported to Grimmory like a book's.

PDFs and audiobooks are listed and can have their status set, but the app says
it cannot open them. This needs a Grimmory server that has the comic parts
routes.

## Server routes used

All `GET` unless noted, with the credential `grimmory` as a bearer token:
`/api/v1/users/me`, `/libraries`, `/shelves`, `/shelves/{id}/books`,
`/books/page?…`, `/books/{id}` (with `?withDescription=true`),
`/books/{id}/content?bookType=EPUB` (read in 256 KB ranges),
`/cbx/{id}/comic?quality=Q` and `/cbx/{id}/comic/parts/{n}?quality=Q` (a comic's
parts, in 256 KB ranges), `/media/book/{id}/thumbnail`; `POST` `/books/progress`, `/books/status` and
`/books/reset-progress?type=BOOKLORE`. The QR sign-in calls carry no
credential. The password sign-in is `POST /api/v1/auth/device/login` with the
body `{"clientName":"Kobo"}` and the account the runtime holds as an HTTP Basic
`Authorization` header (credential `grimmory-login`); it returns the same
`{"status":"approved","accessToken":…}` as the QR approval, or 401.

## Tests

```sh
cargo test -p kobo-grimmory -p kobo-policy
```

## Credits

Grimmory is unofficial and not affiliated with or endorsed by the Grimmory
project. `fixtures/river.epub` is a short test book written for these tests.
Dictionaries are not bundled: the reader downloads them on request from
[reader.dict](https://www.reader-dict.com), built from Wiktionary (CC BY-SA).

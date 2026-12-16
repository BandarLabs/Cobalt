# Read Later

Read your saved articles on your Kobo, online or off, from
[Wallabag](https://wallabag.org/), [Linkwarden](https://linkwarden.app/),
[Readeck](https://readeck.org/) or [Readwise Reader](https://readwise.io/read).

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/readlater-services.png" alt="Choosing the service on first run"><br>Choosing the service on first run</td>
<td width="50%" valign="top"><img width="300" src="screenshots/readlater-queue.png" alt="The unread list after a sync, with reading times"><br>The unread list after a sync, with reading times</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/readlater-later.png" alt="Readwise Reader's Later place"><br>Readwise Reader's Later place</td>
<td width="50%" valign="top"><img width="300" src="screenshots/readlater-highlights.png" alt="Highlights from Readwise Reader, with where each came from"><br>Highlights from Readwise Reader</td>
</tr>
</table>

## Features

- One queue for four read-later services. Choose the service on first run, and
  change it later from **Change service**; each keeps its own list, its own
  address and its own sign-in, and a change that has not reached the service
  yet waits for it rather than being dropped.
- Unread, Starred and Archive tabs. Readwise Reader keeps its inbox and its
  Later place apart, and calls Starred the Shortlist.
- Highlights from Readwise Reader, newest first, each with where it came from
  and the day it was made.
- Articles are saved on the reader for offline reading, with Unicode and
  paragraph breaks intact. The collection is capped at 8 MiB.
- Readwise Reader's list arrives without the text, because fifty documents
  with their text do not fit in one reply; the article is fetched when you
  open it and kept from then on.
- Star and archive articles offline. The changes reach the service on the next
  sync. Readwise Reader has no star of its own, so a document stays where
  Reader put it and only Archive is offered.
- A failed refresh keeps the current list and offers **Sync** to retry. A
  failed save keeps the previous copy and offers **Retry saving**.

Save links with whichever service's browser or phone tools you use, then sync
them here.

## Setup

1. Set up the reader once over USB, if you have not already: `kobo setup`.
2. Open Read Later and choose the service to read from.
3. For Wallabag, create an API client on your server (on wallabag.it:
   **Settings, API clients**).
4. Sign in from your computer:

   ```sh
   kobo connect readlater
   ```

   It asks for the server, the client ID and secret, your username and your
   password (typed without being shown), completes Wallabag's sign-in, and
   sends the session to the reader. Open Read Later, or tap **Check again** if
   it is already open. No restart is needed.

For scripts, the same sign-in takes flags and reads the password from
`KOBO_WALLABAG_PASSWORD`, `--password-env VAR` or `--password-file PATH`:

```sh
kobo readlater login --server https://wallabag.example \
  --client-id ID --client-secret-file SECRET_FILE --username you@example.com
```

The reader renews the session on its own. The token can only be sent to your
Wallabag server, and the password is not stored on the reader. The client
secret and refresh token remain in private app state so the reader can renew
the session. Run it again only if you revoke access.

When something fails, the list stays readable and a banner says why: a
refused sign-in, a server that did not answer, or no Wi-Fi.

Linkwarden, Readeck and Readwise Reader take a key instead of a computer
sign-in. Open Read Later, choose the service, and tap **Add account key**: the
field says where on your own server to make the token. Readwise Reader wants
the value it shows you, which starts with the word `Token`, because that is
the whole header Readwise reads. A key can only be sent to the service it was
made for.

## Permissions

- `network`: syncs with the service you chose, on its server or on its own
  site.

## Development

```sh
cargo test -p kobo-readlater
python3 scripts/check-apps-sim.py readlater
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.

## Credits

Read Later is unofficial and not affiliated with or endorsed by the Wallabag
project. Wallabag is MIT-licensed.

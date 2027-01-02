# Daily Brief

A news brief that keeps loading while you use other apps.

<table>
<tr>
<td width="33%" valign="top"><img width="240" src="screenshots/brief.png" alt="The brief, numbered, with where each story came from"><br>The brief, with where each story came from</td>
<td width="33%" valign="top"><img width="240" src="screenshots/sources.png" alt="Ticking the sources a brief is drawn from"><br>Ticking the sources a brief is drawn from</td>
<td width="33%" valign="top"><img width="240" src="screenshots/story.png" alt="A saved story with its picture"><br>A saved story with its picture</td>
</tr>
</table>

The stories in these pictures are from NASA, the Library of Congress and NOAA,
which publish in the public domain.

## Features

- Shares twelve stories between the sources you tick under **Sources**: Global
  Voices, The Conversation, NASA Science, The Public Domain Review, and four
  Hacker News lists (the front page, best of the week, Ask HN and Show HN).
- **Add feed** takes the address of a website or of its feed (RSS, Atom or JSON
  Feed). Given a website, it looks for the feed itself. A feed you added has a
  **Remove** button.
- A source that does not answer is named, and the others still make a brief.
- Fetches a new brief whenever you open it more than six hours after the
  last. It also asks to wake the reader each morning for one, but a reader
  does not yet let apps wake it, so for now a morning brief arrives only when
  you open Brief.
- Every story behind a headline is saved on the reader with its pictures as
  the brief arrives, so the whole brief reads without Wi-Fi. The brief says
  what is ready offline, for example "Ready offline: 12 stories, 2.4 MB".
  Stories from earlier briefs are removed.
- Stories open in the document reader cut to the article, without the site's
  menus and footers. Each reopens where you left it, and a new one opens at the
  text size you chose last.
- Shows where it came from and when it was fetched, in the reader's own
  time zone.
- Tap **Refresh** and switch to another app. The brief keeps loading and is
  ready when you come back.
- If a refresh fails, the last brief stays and you can try again.

## Permissions

- `network`: fetches the sources you tick, their articles, and any feed you add.
- `scheduled-wake`: asks to wake the reader each morning to fetch the brief.
  Readers refuse this for now, and Brief refreshes when you open it instead.
- `frontlight-control`: the light button on a reading page.

## Development

```sh
cargo test -p kobo-brief
(cd examples/brief && kobo dev)   # in the browser simulator
python3 scripts/check-apps-sim.py brief
kobo deploy --device <ip>   # install Cobalt, with this app, over Wi-Fi
```

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).

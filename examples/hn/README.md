# Hacker News

Read Hacker News stories, discussions and articles on your Kobo.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/stories.png" alt="Ranked Show HN stories with scores"><br>Ranked Show HN stories with scores</td>
<td width="50%" valign="top"><img width="300" src="screenshots/thread.png" alt="A story's comment thread"><br>A story's comment thread</td>
</tr>
</table>

## Features

- Top, New, Ask and Show, plus **Saved** for stories you set aside.
- Tap a headline to open the discussion. Tap the domain in the
  feed or discussion to visit the original site in Browse. The book icon
  in the discussion opens the article in Cobalt.
- Stories you have opened and saved are marked in the list.
- **Save** downloads the story's article with its pictures and keeps it on the
  reader, so it opens without Wi-Fi. The Saved tab marks each story Offline
  once it is stored, and says what is ready offline, for example "Ready
  offline: 12 articles, 4.1 MB". The discussion itself still needs a
  connection.
- Articles open cut to the story, without the site's menus, share buttons and
  footers. Each article reopens where you left it, and a new one opens at the
  text size you chose last.
- Comments load as you page through them. Deep replies show their depth, and
  any comment can be folded with its replies.
- Uses Hacker News' own API, so scores, new stories and reply order match the
  site.

## Permissions

- `network`: reads stories, comments and articles.
- `frontlight-control`: the light button on a reading page.

## Development

```sh
cargo test -p kobo-hn
(cd examples/hn && kobo dev)   # in the browser simulator
python3 scripts/check-apps-sim.py hn
kobo deploy --device <ip>   # install Cobalt, with this app, over Wi-Fi
```

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).

# Launcher

The first screen of Cobalt. It opens installed apps and always offers a way
back to the Kobo reader.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="Home with a book in progress, reading suggestions and apps"><br>Home</td>
<td width="50%" valign="top"><img width="300" src="screenshots/books.png" alt="The Library with cover art and reading progress"><br>Library</td>
</tr>
</table>

## First start

Choose **Books** to open your library each time Cobalt starts. To change
back, return to the launcher and tap **Start with Apps**. Choose **Apps**
to pick what interests you. **Browse** is selected with every interest. You
can untick any app and read what it may do before installing.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/first-start.png" alt="The White Rabbit over Welcome to Cobalt"><br>The first page</td>
<td width="50%" valign="top"><img width="300" src="screenshots/where-to-start.png" alt="Books or Apps, each with an engraving"><br>Where to start</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/interests.png" alt="Six groups of apps to choose from"><br>What interests you</td>
<td width="50%" valign="top"><img width="300" src="screenshots/review.png" alt="The apps in the group, with what each may do"><br>Before anything is installed</td>
</tr>
</table>

**Try a poem** works offline. **Skip** takes you straight to Home.

## Features

- **Home**, **Library**, **Articles**, **Browse** and **Settings** share a
  bar at the foot of the page. If Browse is missing, tap **Get Browse** to
  install it or **Not now** to stay where you are.
- Home features a book, a Store suggestion or a Cobalt update. Tap **All apps**
  for the full list.
- Hold an app tile to open it or see it in the Store. For downloaded apps,
  **Remove** opens the Store for confirmation.
- Tap **Get all** on a group to review its apps before installing them.
- The number beside **Store** counts available updates. Open **Updates**
  to review apps that ask for new permissions.
- **Return to the Kobo reader**, in Settings, ends the Cobalt session.

The launcher is an ordinary app built with the public SDK. It has no private
drawing path or hardware access. Its only extra permission is listing and
starting other apps.

## Development

```sh
cargo test -p kobo-launcher
kobo dev --runtime   # the launcher and every local app in the browser simulator
kobo deploy --device <ip>   # install Cobalt, with this app, over Wi-Fi
```

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).

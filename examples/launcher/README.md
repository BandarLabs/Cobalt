# Launcher

The first screen of Cobalt. It opens installed apps and always offers a way
back to the Kobo reader.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="The Apps page, with one large tile and smaller ones after it"><br>Apps</td>
<td width="50%" valign="top"><img width="300" src="screenshots/books.png" alt="A book on the go, two more and an article"><br>Books</td>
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
<td width="50%" valign="top"><img width="300" src="screenshots/interests.png" alt="Six groups of apps, with one ticked"><br>What interests you</td>
<td width="50%" valign="top"><img width="300" src="screenshots/review.png" alt="The apps in the group, with what each may do"><br>Before anything is installed</td>
</tr>
</table>

**Try a poem** works offline. **Skip** takes you straight to the Apps page.

## Features

- **Apps**, **Books**, **Settings** and **Exit** stay in the tab bar.
  **Browse** joins them when installed and all five labels fit.
- The large tile is the app opened most, or the last one opened until there
  is one. **More** and **Back** are tiles too, and a flick turns the page.
- Hold a tile to open the app, see it in the Store or remove it.
- Until most groups of apps have something installed, the page offers whole
  groups, and shows each app and what it may do before installing any.
- Now and then the foot of the page shows an app from the Store that is not
  installed. Its cross puts it away.
- The number beside **Store** counts available updates. Open **Updates**
  to review apps that ask for new permissions.
- **Exit** ends the Cobalt session and returns to the stock reader.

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

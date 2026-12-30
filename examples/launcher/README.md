# Launcher

The first screen of Cobalt. It opens installed apps and always offers a way
back to the Kobo reader.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="The App Store icon shows three available updates"><br>Apps</td>
<td width="50%" valign="top"><img width="300" src="screenshots/books.png" alt="Pride and Prejudice with the last page saved"><br>Books</td>
</tr>
</table>

## First start

Choose **Books** to open your library each time Cobalt starts. To change
back, return to the launcher and tap **Start with Apps**. Choose **Apps**
to look through starter sets or combine interests. **Browse** is selected
by default with every set or interest. You can untick it and review each
app’s permissions before installing.

**Try a poem** works offline. **Skip** takes you straight to the app grid.

## Features

- **Apps**, **Books**, **Settings** and **Kobo reader** stay in the tab bar.
  **Browse** joins them when installed and all five labels fit.
- Apps are shown as a paged grid. The page arrows appear only when there is
  a page in that direction.
- The number beside **App Store** counts available updates. Open **Updates**
  to review apps that ask for new permissions.
- A recently opened app shows a **Resume** mark.
- **Kobo reader** ends the Cobalt session and returns to the stock reader.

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

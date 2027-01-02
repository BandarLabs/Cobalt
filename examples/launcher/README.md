# Launcher

The first screen of Cobalt. It opens installed apps and always offers a way
back to the Kobo reader.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="Home with pinned apps and recent activity"><br>Home</td>
<td width="50%" valign="top"><img width="300" src="screenshots/books.png" alt="Library with titles and reading progress below each cover"><br>Library</td>
</tr>
</table>

On a [Libra Colour](screenshots/home-libra-colour.png) or an
[Elipsa 2E](screenshots/home-elipsa.png), wider rows fit more pins. These
previews use the simulator. The colour preview shows ideal ink colours.

The [Library on Libra Colour](screenshots/books-libra-colour.png) fits four
books across. Tap a cover or its title to open the book. Switch to list
view to see authors alongside the titles.

## First start

Cobalt opens at **Home** by default. You can choose **Library** or **Last app**
instead and change your choice under **Home → ••• → Arrange apps**. The next step lets you
pick [interests](screenshots/interests-selected.png), review individual apps and leave any of them out.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/first-start.png" alt="The White Rabbit over Welcome to Cobalt"><br>The first page</td>
<td width="50%" valign="top"><img width="300" src="screenshots/where-to-start.png" alt="Home, Library or Last app"><br>Where to start</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/interests.png" alt="Six groups of apps to choose from"><br>What interests you</td>
<td width="50%" valign="top"><img width="300" src="screenshots/review.png" alt="The apps in the group, with what each may do"><br>Before anything is installed</td>
</tr>
</table>

**Try a poem** works offline. **Skip** takes you straight to Home.
Choose any interest and **Browse** is selected by default if available.
Untick it to leave it out. Nothing installs until you confirm.

## Getting something onto your Kobo

On a new reader, tap **Send to Kobo** on Home. In the Cobalt app on your
computer, choose **Send to Kobo** and drop a file or paste an article link.
Open unread deliveries under **Sent to Kobo**. The bell opens the full list.
Books and articles stay in Library.

To use your reader as a virtual printer, turn on **Settings → Wi-Fi → Print to Kobo**.
Keep the reader awake on the same trusted Wi-Fi network as your phone or laptop.
Choose **Print** in an app and select your Kobo. Approve the sender on your reader
if you recognise them. Open **Library → Printed** to read the pages.

<img width="260" src="screenshots/empty-home.png" alt="Home before the first delivery">
<img width="260" src="../settings/screenshots/send-guide.png" alt="Sending and printing instructions">
<img width="260" src="screenshots/empty-library.png" alt="Library with free classics and computer transfer">

## Features

- **Home**, **Apps**, **Library**, **Store** and **Settings** share the bottom bar.
- Tap **••• → Arrange apps** to pin up to eight apps. Tap a pinned app’s name, then its new
  position. You can also hold its icon and choose **Move on Home**. When all
  eight positions are taken, **Replace** lets you choose which pin to change.
  **Apps → Pinned** always shows the full set.
- Tap **••• → Add display** to see what each app would show, and tap one to put it
  on Home. An app marked **Open to set up** opens first, and its display is on
  Home when you come back. Tap a display to open the app. **••• → Change display**
  lets you choose another or remove it.
- Tap the magnifier and type. The apps that match are listed with each letter.
- **Browse** is the first default pin. You can move or unpin it. Saved pin
  orders stay as you left them. If Browse is missing, tap its icon and choose
  **Get Browse** or **Not now**.
- Hold an app tile to open it or see it in the Store. For downloaded apps,
  **Remove** opens the Store for confirmation.
- Tap **Get all** on a group to review its apps before installing them.
- Open **Store → Updates**
  to review apps that ask for new permissions.
- **Return to the Kobo reader**, in Settings, ends the Cobalt session.

<img width="260" src="screenshots/home-menu.png" alt="Home options for displays and pins">
<img width="260" src="screenshots/more-apps.png" alt="Apps">
<img width="260" src="screenshots/edit.png" alt="Edit Home and change the starting screen">

<img width="260" src="screenshots/reorder.png" alt="Choose a new position for Feeds">

<img width="260" src="screenshots/search.png" alt="Apps found as a name is typed">

## Home displays

Browse shows your position on the open page without its title or address.
Tap to return to that page while it is open. After a restart, Browse opens
at its start page. See the [Browse walkthrough](drive-browse-display.kobo).

<img width="240" src="screenshots/continue-browsing.png" alt="Browse showing only page progress on Home">

Lichess shows the next saved puzzle. Tap the board to play from that position.
Sudoku shows the current grid. Draft shows word counts and resumes your draft
without showing its title. In Frame, tap the centre of a photo and choose
**Use on Home** before adding its display. Home Panel, Todo, Habits, Feeds,
Nonograms and Deck also offer displays. Each app updates its display when
you leave it. Home can show the last value offline.

<img width="200" src="screenshots/display-picker.png" alt="Choose a display">
<img width="200" src="screenshots/chess.png" alt="A Lichess puzzle pinned to Home">
<img width="200" src="screenshots/puzzle.png" alt="The same position in Lichess">

<img width="220" src="screenshots/sudoku.png" alt="Current Sudoku grid">
<img width="220" src="screenshots/draft.png" alt="Draft word count">
<img width="220" src="screenshots/frame.png" alt="Photo selected in Frame">

See the [SDK example](../../SDK.md#a-display-on-home) to add a display to an app.
The [simulator walkthrough](drive-home-display.kobo) uses an offline puzzle
and shows how to change it for Todo and back, and remove the display.

The launcher is an ordinary app built with the public SDK. It has no private
drawing path or hardware access. Its only extra permission is listing and
starting other apps.

## Development

```sh
cargo test -p kobo-launcher
kobo dev --runtime   # the launcher and every local app in the browser simulator
kobo deploy --device <ip>   # install Cobalt, with this app, over Wi-Fi
```

To check single taps and rapid double taps, run the multi-app simulator
from the repository root with an empty temporary folder and notes marked read.

~~~sh
export TMPDIR="$(mktemp -d)"
unset KOBO_SIM_DATA KOBO_SIM_APP_STORE
python3 scripts/sim-notes-read.py "$TMPDIR"
KOBO_SIM_OFFLINE=1 target/debug/kobo dev --runtime 127.0.0.1:8787 --apps books,settings,store,frame,sudoku
~~~

In another terminal, pass the same apps to the check. It verifies the foreground
app after every launch and returns Home with Command-H.

~~~sh
python3 scripts/quality/check-launches-sim.py --address 127.0.0.1:8787 books settings store frame sudoku
~~~

---

Part of [Cobalt](../../README.md). See [all apps](../../README.md#apps).

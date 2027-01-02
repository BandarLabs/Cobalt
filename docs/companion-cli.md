# Use Cobalt from your computer

For typing, MIDI and display sharing on a Mac, see [Live Tools](live-tools.md).

Run `kobo` in a terminal to choose an owner task by number:

1. Set up a reader over USB. Connect the reader and choose **Connect** on its
   screen. Setup identifies the device, says what it will change and asks
   first. It turns on SSH with this computer's key, waits for the reader to
   come back on Wi-Fi, and saves it, so the commands below need no address.
2. Preview photos for Frame. Enter a photo or folder path, then a new output
   folder. Open the generated `index.html` to compare crop and pad. Previewing
   does not transfer photos.
3. Check a feed subscription file. Enter an OPML export path to see its feed
   count and subscription addresses. Checking does not contact those sites or
   transfer anything.
4. Check a Paperterm connection. This starts the built-in typing check using
   your saved pairing identity. For first-time configuration, run `kobo stream`
   to see the pairing instructions.
5. Open the developer and release command reference.
6. Read an app setup guide. Choose an app by number to see its setup steps,
   links and the reader capabilities it requests.
7. Send a file. Enter a file or folder path, then choose the saved reader,
   another saved reader, an address or the simulator.

Choose **0** or press Enter at a blank prompt to cancel. Paths can contain
spaces; enter the path itself without shell quotes. The menu passes it
literally to the same command used by scripts.

If input or output is redirected, bare `kobo` prints compact help and exits
without prompting. Explicit commands are unchanged. `kobo --help` opens the
full command reference; `kobo frame --help`, `kobo flashcards --help` and
`kobo feeds --help` show companion-specific commands.

`kobo ui` opens the same tasks in a window, for anyone who would rather not
type them. See [The companion window](#the-companion-window).

## The companion window

Run `kobo ui` to open Cobalt. On a Mac this opens the native app shown
below with sample data. On Linux and Windows it opens your default browser.

### Browser service

Run `kobo ui --browser` on any of the three systems. Cobalt starts a service
for your account, opens a local page and returns you to the terminal.
Run the command again to reopen the same service. Closing a tab or the
terminal leaves transfers and the Sidekick pairing checks running.

| What you want to do | Command |
| --- | --- |
| Start without opening a tab | `kobo daemon start` |
| Start or reopen in the browser | `kobo daemon open` |
| Print a single-use link good for two minutes | `kobo daemon open --no-open` |
| See the running version and process ID | `kobo daemon status` |
| Start at the next login without opening a tab | `kobo daemon enable` |
| Remove the login item without stopping current work | `kobo daemon disable` |
| Finish current work and quit | `kobo daemon stop` |

**Service** has the same login and stop controls. Login is optional and
uses a systemd user unit on Linux, a LaunchAgent on Mac and your account’s
Run entry on Windows. On Windows use the default configuration folder.
Keep Cobalt’s configuration in a private folder on this computer. If you
move the executable, enable login again at its new location. After an
update, stop and reopen the service to use the new build. Stopping the web
service leaves separately configured queue, Sidekick, Sync and Birds
processes alone.

- **Reader** shows your connection, address and battery. Pick a saved reader
  or add one by its Wi-Fi or Tailscale address if you already set it up.
  Check the name and address on the Kobo before saving. Use **Check connection**
  to run reader diagnostics.
- **Apps** lets you search the catalog, see what's installed and filter for
  updates. Check the destination before changing apps, especially if you
  have another Kobo connected by USB.
- **Send to Kobo** accepts dropped files and article links. You can queue a
  book for later, review recent transfers and set up browser shortcuts.
  When the Mac PDF helper is available, you can send a PDF as an EPUB.
  Sending the original PDF keeps the page layout. If a book says
  **Previously sent** after you removed it from the Kobo, use **Check and
  resend** or run `kobo send FILE --to books --resend`. An identical copy is
  left alone. A different file with the same name can be replaced.
  Books reads `.md` and `.markdown` with tables, task lists and footnotes.
  Use `.commonmark` for the core grammar and its HTML comment rules.
- **Reader Settings** has display, sleep, wallpaper, Wi-Fi, time zone,
  dictionary, update and backup controls. Check release notes before
  requesting an update. With a Kobo mounted over USB you can also manage
  dictionaries, back up data and review repairs without Wi-Fi.
- **Reader tools** has the Deck editor, app accounts, keys, certificates,
  imports, file exports and controls for Sidekick, Sync, Paperterm and Birds.
  Select a tool and then an action. Use **File Tools** to check a dictionary
  or save an article or HTML file as an EPUB. For folders and generated files,
  enter a full path under your home folder. Give new output files a fresh name.
- **Service** has the command reference, version details, local diagnostics
  and login controls.

#### Reader preferences

In **General**, pick a city and UTC offset or apply this computer’s time zone
if your Kobo supports it. Dictionaries are available while Wi-Fi status loads.

In **Display & Sleep**, choose a static picture or a dynamic scene. Use
**Add wallpapers** for one or more JPEG or PNG files. Pictures with the
same name are replaced. Open **Weather, Reading Life and agenda** to set or
clear a weather location, favourite line or schedule. Weather sends the
coordinates to Open-Meteo. An agenda is a tab-separated text file of up to
64 KiB with a local date, time and event title on each line.

#### Restore a backup

A Cobalt backup includes saved app data, settings, app accounts, dictionaries
and Sync folders. Keep the backup private. Store apps may need to download
again, and websites in Browse may ask you to sign in again.

**Copy your reading files separately.** The `Books` and `Articles` folders
at the top of the Kobo drive are outside the backup. Keep those files with
their original names and paths so Books can find your reading positions.

These commands make a backup, show the newest copy and preview a restore.
Close Cobalt on the reader before the preview.

```sh
kobo backup
kobo backup last
kobo restore --dry-run
```

In the browser companion, open **Backups** for the saved reader or **Restore**
on the mounted Kobo. Close Cobalt on the reader. Leave the folder blank
for the latest backup or enter the full path to a specific backup folder
under your home folder.
Choose **Preview Restore** and check the target and planned changes. The
preview leaves reader data alone. Confirm **Restore** to back up the current
data and replace it with the saved app data, accounts and settings.

#### Working with files and connections

Select multiple photos for Frame or page images for one Music Stand score.
Name the pages in order (for example, `01.png`, `02.png`, `10.png`). Review
the preview before sending. In Vault, review excluded folders and any notes
that would be removed before replacing a collection.

In **Fieldbook**, use **Inspect pack folder** or **Send pack with photos**
for a folder containing `packs.v1`, `attribution.json` and pictures. For a
single JSON file, use **Inspect pack** or **Send to reader**. Switching
between related actions keeps the selected source while you stay on the
same tool and reader.

You can prepare files before saving a reader. In **Music Stand**, choose a
recording or MIDI file, or use **Record microphone** and give the browser
permission. Keep the tab visible and stop within five minutes. Leaving the
panel or hiding the tab during capture discards the take. Choose **Make
score** to pass it to the local CLI. To use audio from another application,
choose a saved file. Direct capture from individual apps is available in
the native Mac companion.

The browser uses the CLI on this computer. Availability depends on the
installed helpers and operating system. For interactive Paperterm sessions,
run the command shown in the panel in a terminal on this computer.

#### Deck, Flashcards and app accounts

Open **Reader tools → Deck**. Choose a page or add a preset for Media, Focus,
Apps, Home or Build. Build needs the full path to a project folder. Adding a
preset keeps your existing pages. A layout holds up to 32 pages of 15 pads.
Choose a pad to set its label, icon and action. **Save pad** writes to
the same file as `kobo deck set`. A paired reader can pick up saved changes
automatically. **Send layout** copies the saved layout to the selected Kobo.
The commands stay on this computer. Anyone with a paired reader can trigger
them, so leave **Ask before running** on for sensitive actions.

Open **Reader tools → Flashcards** to import an Anki deck. A regular
`.apkg` adds cards. A `.colpkg` or `collection.apkg` replaces every deck
after confirmation and keeps your review log. After sending, open Flashcards
on the Kobo, select your decks and tap **Start review**.

Use **Collection tools** to preview a card by number or merge a deck into
a copy of an existing collection. Choose a new output file under your
home folder. With a Kobo mounted over USB, you can stage a collection or
save the review log without pairing over Wi-Fi.

**Search AnkiWeb** opens the shared deck catalog in a new tab.
**Suggest decks from Downloads** offers new Anki files in the Downloads
folder under your home directory. Choose **Import** or **Ignore** for each.
Turning the option off clears suggestions and leaves the files in place.

Cobalt needs no sign-in. **App accounts** connects an individual app to its
service. You can also open its account form from **Apps**. Credentials go
to the CLI on standard input. Use **Keys & Certificates** to manage API
keys and certificates separately.

#### Adding settings for another app

Add an entry to `crates/kobo-cli/src/ui/page/panels.mjs`. Its id (or
`app` override) links the store page to the tool. Each task defines a
label, fields, a fixed action id and an optional confirmation. Add the
matching allowed command to `ui/api/panels.rs` and validate its inputs
there. A file input uses a single-use upload. A reader operation resolves
the saved name again before it runs. Keep secrets out of arguments and job
output. Standard account forms come from `account::ACCOUNTS`.

Run `node --test tools/kobo-ui*.mjs` and `cargo test -p kobo-cli --locked`.
The panel tests compare the browser destinations with Swift’s panel ids.
For actions that work before pairing, include the id in `offlineActions`
and test it with no saved reader.
With Playwright and its Chromium browser installed, run
`node tools/kobo-ui-browser.cjs` for responsive navigation, reader selection,
transfers and recovery with simulated devices. All requests are intercepted.
Add a fixture that checks the actual arguments and rejected inputs for a new
kind of operation.

The Windows CLI package does not contain the first-install payload. Use
the [browser installer](INSTALL.md#option-1-install-from-the-browser) for
that step. The local service requires a machine that can run the
[Windows CLI](WINDOWS.md#the-windows-build-is-not-signed).

### Set up a Kobo

Plug in your Kobo with a USB data cable and tap **Connect** on its screen.
Cobalt checks the model and firmware before you confirm the installation.
If your model is untested, you’ll see a warning and may need to calibrate
touch on first launch. If the Kobo cannot start Cobalt, the Mac explains
why and offers to eject it.

Leave the cable connected until Cobalt tells you to unplug it. Follow
the prompts on the reader, then let the Mac find it on Wi-Fi. If you
close the window during setup, reopen it to pick up where you left off.

![The installer copying Cobalt to a Kobo Clara BW before ejecting it and pairing over Wi-Fi](media/desktop/mac-install.webp)

### Manage your reader

Open **Reader** to check the connection and battery. Cobalt refreshes both
while the Mac window is visible and when you return to it. After a restart,
Cobalt reconnects to the same Kobo once it’s back on Wi-Fi, even if its
address changes. Choose **Find Readers** to check right away or **Add Reader**
to set up another Kobo.

![Clara BW connected over Wi-Fi, with an 82% battery and shortcuts to reader settings](media/desktop/mac-reader.webp)

Choose **Display & Sleep** to change the screen appearance, sleep timer
or wallpaper. Changes are saved on the selected Kobo.

<img src="media/desktop/mac-display.webp" width="560" alt="Display and Sleep settings with automatic dark mode, a sleep timer and wallpaper choices">

### Browse and update apps

Open **Apps** to see available updates and installed apps. You can browse
the catalog without connecting a reader.

![Apps showing available updates, installed apps and games to download](media/desktop/mac-apps.webp)

Select an app to see its screenshots, requirements and release notes.
Install, update or remove apps over USB or Wi-Fi.

![The Chess app page with screenshots, an Install button and version information](media/desktop/mac-chess.webp)

### Send a file or article

In **Send to Kobo**, drop a file or paste a link. If the reader is asleep,
leave Cobalt open to deliver queued items when the reader reconnects.
To keep sending after you close the window, turn on **Send in the background**
in **Cobalt → Settings → General**.

![Send to Kobo with a file drop area, an article link field and three items waiting for the reader](media/desktop/mac-send.webp)

Check **Recent Transfers** to see what arrived and why a transfer failed.

![Recent transfers with links to the original articles and a certificate error for one site](media/desktop/mac-history.webp)

For browser shortcuts, go to **Cobalt → Settings → Browsers** on Mac,
or open **Browser** in the browser interface.

<img src="media/desktop/mac-browsers.webp" width="540" alt="Browser settings showing the remaining setup step for Chrome and how to send a page from Safari">

### Reader Tools

Preview a score in **Music Stand** before sending it to your Kobo.

![Music Stand showing two pages of sheet music transcribed from a recording](media/desktop/mac-music-stand.webp)

### Set up Sidekick and Deck

Open Sidekick on the Kobo, then choose **Send Test Question** on the Mac.
Either **Allow** or **Deny** confirms the connection.

![Sidekick showing the Mac helper, pairing controls and the option to connect a coding tool](media/desktop/mac-sidekick.webp)

In **Deck**, turn on **Ask before running** to confirm a tap on the
Kobo before the Mac runs the action.

![Deck in dark mode with Play, Pause and Next assigned to the first three pads](media/desktop/mac-deck.webp)

### How Cobalt starts

The installer puts Cobalt in the same folder as the `kobo` binary,
which is the only place `kobo ui` looks for it,
and a copy in Applications (`/Applications`, or `~/Applications` when that
is not writable), which every install and update replaces with the current
release's app. Opening the app from Applications or the Dock starts
`kobo ui` for itself. The installer never replaces a `Cobalt.app` in
Applications that it did not put there. A Mac that
was updated from a release older than the app has the command and not yet
the app: `kobo ui` opens the page and says so, and `kobo update` adds the
app. From a source checkout, `tools/build-macos-shell.sh` builds it.

For a temporary foreground session, `kobo ui --no-open` prints a one-use
address. This session ends after the tab closes or when you press Ctrl-C.
Custom paths also stay in the foreground. Use `--volume PATH` for a
mounted reader that was not detected or `--release-dir PATH` for a
verified release directory.

The store's words are built into the `kobo` command. Its pictures are not:
`kobo ui` fetches each one from the project's published site the first time
it is looked at and keeps it under `~/.cache/cobalt/companion/pictures`, or
under `XDG_CACHE_HOME` when that is set. Offline, the store shows every app
with an empty frame where a picture has not been kept. Deleting the folder
costs nothing but fetching them again.

The server listens on `127.0.0.1` on a port the system picks. A fresh
launch link opens the page once. Requests must name the correct local
address and carry the session credentials. The page loads all assets
through Cobalt. The service waits for active jobs before quitting.

### Reader settings and commands

After pairing, open **Reader** and choose **Display & Sleep**, **General**,
**Updates** or **Backups**. Settings are read from the selected Kobo over
Wi-Fi. The Mac reads back changes after saving and refreshes the active
settings tab when you return to it. **Updates** selects Stable or Beta for
the Kobo. USB setup starts with a verified stable release. Switching back
from beta keeps the installed version until stable catches up. The Mac’s
own update channel is separate.

**Reader Tools** lists the apps on your selected Kobo that work with files
on this Mac. Choose **Receive Files** after exporting from a reader app.
For a Fieldbook checklist, choose **Fieldbook → Save Checklist**.

Under **Connections**, open **Sidekick** to pair the reader, start the Mac
helper and send a test question. Pairing also updates Deck, Books and
Paperterm. Connecting a coding tool is a separate step. To set up a remote
control, open **Deck** and choose a preset or add a pad. Commands stay on
the Mac. Only run actions you trust, since a paired reader can trigger them.

**Help → Command Reference** searches the commands supplied by the local
CLI. Open the corresponding Mac screen where available, or choose **Open
in Terminal** for advanced options. Enter arguments and press Return to
run the selected command. Control-C cancels the prompt.

| In the window | In a terminal |
| --- | --- |
| Install, update or remove Cobalt on a plugged-in reader | `kobo setup`, `kobo setup --undo` |
| Find the reader on Wi-Fi after installing | `kobo pair` |
| List, rename or forget a saved reader | `kobo readers`, `kobo readers rename NAME NEW_NAME`, `kobo readers forget NAME` |
| Find saved readers over Tailscale, Wi-Fi or USB and show their battery level | `kobo readers find` |
| Eject the reader | `kobo readers eject` |
| See, install, update and remove apps, over the cable or on Wi-Fi | `kobo apps installed`, `available`, `install APP...`, `update-all`, `remove APP`, each with `--reader NAME` on Wi-Fi |
| Read an app's page and setup steps | `kobo apps search WORD`, `kobo apps setup APP` |
| Set up Send to Kobo in a browser, or take it out | `kobo clip install --browser NAME`, `kobo clip uninstall` |
| Send a file | `kobo send FILE` |
| Send a web article | `kobo clip URL` |
| See what is waiting for the reader | `kobo queue` |
| See the last 50 transfers and failures on this computer | `kobo queue history [--json]` |
| Send Now | `kobo queue send` |
| Remove a waiting book or article | `kobo queue remove NUMBER` |
| Send in the background | `kobo queue background on`, `off`, `status` |
| Keep Sync on the reader answered while Cobalt is open: the helper running, and the reader paired again when this computer's address changes | `kobo sidekick keep` |
| List, add and remove a reader's dictionaries: a plugged-in reader's in Reader, a saved Kobo’s in Reader → General (Mac app) | `kobo dict list`, `install FILE`, `remove NAME`, each with `--volume PATH` for a plugged-in reader or `--reader NAME` for a saved one |
| Connect an app's account, such as Home Panel's (Mac app) | `kobo connect APP` |
| Update Cobalt on this computer (Mac app) | `kobo update` |
| Check that a saved reader answers over Wi-Fi (Mac app) | `kobo wait --reader NAME --timeout 20` |
| Save a report to send to a helper (Mac app) | `kobo report --out FILE` |
| See which apps a reader has over Wi-Fi, for the app panels (Mac app) | `kobo apps installed --reader NAME --json` |
| Check Sidekick, pair a reader and connect a coding tool | `kobo sidekick status --json`, `init`, `setup claude`, `setup codex`, `run`, `stop`, `test` |
| Show what is open on this computer in Mirror | `kobo mirror on`, `off`, `status` |
| Keep the page that is on the reader, and follow again | `kobo mirror hold`, `follow` |
| Leave an app out of Mirror | `kobo mirror never APP`, `allow APP` |
| Download, stop or remove the OCR model Mirror reads PDFs with | `kobo mirror ocr get`, `remove`, `ocr` to see whether it is here |
| Edit a Deck page and send its layout | `kobo deck add-page --preset home`, `icons`, `set`, `show --editor`, `push` |
| Create or send a Fieldbook pack and save checklists | `kobo fieldbook new`, `photos`, `inspect`, `push`, `ls`, `export` |
| Make a photo puzzle | `kobo nonograms preview IMAGE --out DIRECTORY --json`, `push IMAGE --name NAME --size N` |
| Prepare a knitting pattern | `kobo needles converter status`, `converter install`, `prepare`, `preview`, `push` |
| Import subscriptions, comics or stories | `kobo feeds check` and `push`, `kobo panels inspect`, `preview` and `push`, `kobo parser inspect` and `push` |
| Sign in to Wallabag | `kobo connect readlater` |
| Manage API keys and trusted certificates | `kobo secret set NAME --stdin`, `kobo trust set NAME --from FILE`, `list` and `remove NAME` |
| Receive Files | `kobo export --app APP --out FOLDER` |
| Preview photo or score transfers and restore photos | `kobo frame plan`, `preview`, `restore`, `kobo musicstand plan` |
| Manage notes and offline study collections | `kobo vault preview`, `ingest`, `rm`, `kobo flashcards import`, `verify`, `preview`, `push`, `stage`, `export-review-log` |
| Send a saved bird sighting or prepare a sync folder | `kobo birds push SNAPSHOT.json IMAGE.png`, `kobo sync plan`, `publish --folder vault` or `frame` |
| Frame panel: list, send and remove photos (Mac app) | `kobo frame ls`, `push FOLDER --fit crop --album NAME`, `rm ID` |
| Music Stand panel: list, send and remove scores (Mac app) | `kobo musicstand ls`, `push FILE...`, `rm ID` |
| Music Stand panel: make a score from a recording (Mac app) | `kobo musicstand score RECORDING --title TITLE --band --part PART` |
| Music Stand panel: set up or remove the models that hear notes (Mac app) | `kobo musicstand models status`, `install --band`, `remove` |
| Vault panel: find notes folders, compare, send and list notes (Mac app) | `kobo vault find`, `plan FOLDER`, `push FOLDER --exclude NAME`, `ls` |
| Flashcards panel: import a deck (Mac app or browser) | `kobo send DECK.apkg` |
| Birds panel: listen to a station, see how it goes, stop (Mac app) | `kobo birds listen --source URL`, `status`, `stop` |
| Sync panel: choose folders, start, pause, resume, stop (Mac app) | `kobo sync setup FOLDER --folder vault`, `run`, `status`, `pause`, `resume`, `stop` |
| Paperterm terminal and stream controls | `kobo stream init`, `kobo stream -- COMMAND`, `kobo stream status`, `kobo stream stop` |
| Reader screen appearance | `kobo appearance status`, `kobo appearance light`, `dark`, `auto` |
| Reader settings: sleep (Mac app) | `kobo sleep status`, `kobo sleep stay on`, `kobo sleep after MINUTES` |
| Reader settings: [sleep wallpaper](desk-wallpapers.md) (Mac app) | `kobo wallpaper ls`, `choose NAME`, `add FILE`, `rm NAME`, `border on`, `logo top`, `get NAME --out FILE` |
| Reader settings: backup (Mac app) | `kobo backup last`, `kobo backup`, `kobo restore --yes`, `kobo repair --yes` |
| Reader settings: updates (Mac app) | `kobo updates status`, `kobo updates notes`, `kobo updates now`, `kobo updates cobalt off`, `apps on`, `channel beta`, `channel stable` |
| Reader settings: time zone (Mac app) | `kobo timezone list`, `status`, `set ZONE`, `clear` |

The ones marked Mac app are in the Mac app's menus, its Reader place, its
app pages, the panels listed under the reader's name in its sidebar and the
Reader pane of its Settings. The [browser service](#browser-service)
covers many of these actions. Use the CLI or Mac app for account sign-ins,
the Deck editor and converting recordings into scores.

The Mac app lists a panel only for an app the reader has. The window asks the reader
which apps it has with `kobo apps installed` over Wi-Fi, reads them off the
cable when it is plugged in, and remembers the answer, so the panels are
there while the reader is asleep. Adjust temporary frontlight brightness,
warmth, Bluetooth and Wi-Fi network selection on the Kobo itself.

`kobo COMMAND --help` describes each one, and `kobo help` lists them all.

## Apps on a reader, plugged in or on Wi-Fi

With the reader plugged in and **Connect** chosen on its screen, or on Wi-Fi
with Cobalt open:

- `kobo apps installed` lists the apps on the reader. It needs no network.
- `kobo apps available` fetches the signed catalog for the channel the
  reader is on and lists what it offers, marking what is installed, what has
  an update, and what needs a newer Cobalt than the reader has.
- `kobo apps install APP...` installs apps, or updates ones already there.
  Each download is checked against the catalog and the app's own signature
  before it is written, exactly as the reader's Store checks it. An app
  already at the catalog's version is verified and left alone. One that
  fails is reported and the rest still install.
- `kobo apps remove APP` removes an app and keeps its data.

`APP` is the app's id or its name as the Store shows it. `--volume PATH`
names the reader when more than one is connected, `--eject` ejects it when
the command has finished, and `--json` prints one JSON object in the
versioned envelope `kobo devices --json` uses. Cobalt must already be on the
reader; `kobo setup` installs it. Eject the reader before unplugging it, so
the change is fully written.

`--reader NAME` or `--device IP` asks a reader on Wi-Fi instead, and with
nothing plugged in the reader `kobo setup` or `kobo pair` saved is asked. The
computer sends only the verb and the app's id, over the same SSH login sending
a book uses. The reader fetches the signed catalog for its own channel and
checks it, and each package, with the Store it already has, so what it refuses
over Wi-Fi is what its Store would refuse. A reader whose Cobalt is too old to
be asked this way says so, and `kobo apps installed` still lists its apps.

## Which reader a command goes to

Every command that acts on a reader goes to the one `kobo setup` saved. You
do not need an address or a separate pairing step. To go somewhere else, add
one of:

- `--reader NAME` for another saved reader,
- `--device IP` for a reader by address, or
- `--sim` for the simulator on this computer.

`kobo pair NAME` saves a reader that is already on Wi-Fi under a new name, or
one that was set up from another computer. With no reader saved, a command
says so and names `kobo setup`. When the saved reader does not answer, the
command asks you to wake it (press power) and check Wi-Fi in Cobalt Settings,
and keeps looking for a minute.

## A reader on the cable

A saved reader that is running Cobalt and is plugged into this computer is
reached down the cable whenever it does not answer on Wi-Fi. Nothing is set
up and nothing is switched on: the commands and the window work as they do on
Wi-Fi, with the reader's Wi-Fi off or on another network. `kobo readers find`
reports the cable in place of an address. The Mac app shows **Connected via USB**.

Wi-Fi is used when the reader answers there. An update that restarts Cobalt
takes the cable link down for a few seconds, and Wi-Fi stays up through it.

The cable link is the reader's own SSH server on a serial line, with the same
key and the same check of which reader answered as on Wi-Fi. A reader offers
it only once a computer has left its key there, which `kobo setup` does. It is
there on macOS and Linux. On Linux the account has to be allowed to open
serial ports, which on most systems means being in the `dialout` group.

Two things still go over the network when the reader is on the cable,
because in both the reader connects to the computer and not the other way
round: a Paperterm session and Sidekick.

## Commands in a row

Signing in costs a reader about two seconds, and a command signs in twice:
once to see which reader answers at the address and once to do the work. So
the commands for a saved reader share one connection, on Wi-Fi as on the
cable. The first command makes it, the ones after it take a fraction of a
second each, and it closes by itself two minutes after the last of them.

Nothing is set up for this and nothing is left to tidy. The shared connection
is held to the reader's saved key, it ends itself within seconds of the
reader going to sleep or off the network, and a command that finds it gone
signs in afresh. It is not used on Windows, where every command signs in for
itself.

## Leave a Mac at home and take your Kobo with you

1. Turn on Tailscale on both devices. While they’re still on the same Wi-Fi,
   open Cobalt on your paired Kobo and run `kobo readers find`. The Mac
   app does this automatically. The Mac learns the reader’s Tailscale IPv4
   address from the same SSH login that verifies its saved key and serial.
   Check again for **Tailscale** on the Reader screen or in the command output.
2. To use Sidekick, Deck, Books or Paperterm, pair them once with **Sidekick →
   Pair** or `kobo sidekick init` while Tailscale is on. Repeat this step if
   you originally paired those apps with only a home address. Choose **Use
   Tailscale only** or `--tailnet` to omit the home address for those apps.
3. Leave Cobalt open on the plugged-in Mac. In **Settings → General**, turn on
   **Keep this Mac awake while plugged in**. From a terminal you can instead
   leave `kobo sidekick keep --stay-awake` running. Both allow the display to
   sleep. Keep a MacBook’s lid open. Paperterm also needs a running stream.

Away from home, join Wi-Fi and finish any sign-in page before opening Cobalt.
Both devices need internet access and permission to reach each other on the
tailnet. You don’t need to forward ports or share either Wi-Fi network.
The Mac retries when the reader wakes. A sleeping Mac, a suspended reader
or a blocked network can interrupt a session. Reopen the session after the
devices reconnect.

## Which address the reader has for this computer

Paperterm, Sidekick, Deck and the Articles shelf in Books call this computer
from the reader. `kobo stream init` pairs Paperterm and `kobo sidekick init`
pairs all four, and each writes where to reach this computer onto the
reader. Which hosts it writes decides where those apps work:

- With neither flag, new pairings try this computer’s Tailscale name first
  when available, then its local address. Without Tailscale they use the
  local address alone.
- With `--tailnet`, it is this computer's Tailscale name alone, for an owner
  who wants the apps to reach it only that way. On a computer that is not on
  a tailnet the command stops and says so.
- With `--host ADDRESS`, it is the address or name you give, alone. Repeat
  `--host` to put more in the certificate; the reader is given the first, or
  the Tailscale name when `--tailnet` is given too.

With two hosts, each app tries the one that answered it last first. When
that one is not there at all (its name does not resolve, or nothing answers
there), the app asks the other one straight away, and from then on asks that
one first. A computer that answers and refuses the pairing code, or that is
slow to answer, is never asked at the other host. A first host that does not
answer at all can take up to 30 seconds to give up on before the other is
asked.

The second host is kept beside each app's pairing, under a name of its own,
so an app from before this reads its pairing as it always did and uses the
first host. A pairing typed on the reader names one host.

When this computer is on a tailnet, its tailnet name and address go into the
certificate in the first two cases, and the command says so in one line.
With `--host` the certificate names what you gave and nothing else. The
companion learns about the tailnet by asking the Tailscale command-line tool;
where that is missing or does not answer within two seconds, the computer is
treated as not being on one, and the reader is given the one address it
always was.

If the reader is already away and this computer never learned its tailnet
address, verify the address on the Kobo before saving it by hand. For example,

```sh
kobo pair kobo --device 100.64.0.7
kobo stream init
```

When this computer's address on the local network changes, the next
`kobo stream` session renews Paperterm's certificate for the new address and
keeps every name and tailnet address in it. It speaks up only when no host
the reader was given, or may have been given, is one this computer still has.

## Updating a saved reader

Open **Reader → Updates** on the Mac. To review releases without installing,
read the release notes or run `kobo updates notes`. **Check and Update…**
(`kobo updates now`) asks the Kobo to install a newer release on its selected
channel, even when automatic updates are off. Leave the Kobo idle for a minute
to download it. The update takes effect the next time Cobalt starts.
`kobo update` updates the command on this computer.

For developer tools, turn on **Developer mode** in **Settings → About** on
the Kobo. Search for `dev` in the Mac command reference or run `kobo dev --help`.
Only the person holding the reader can approve developer mode.

## Sending a file

`kobo send FILE` sends a file or folder to the app that opens it and says
which app received it: books and documents to Books, photos to Frame,
Markdown notes to Vault, OPML lists to Feeds, CBZ comics to Panels, story
files to Parser, and Anki APKG or COLPKG decks to Flashcards, which imports
them first. A folder of PDF scores goes to Music Stand. A single PDF could be
a score for Music Stand, a pattern for Needles or a document to read, so you
are asked which, or you name it with `--to musicstand`, `--to needles` or
`--to books`. Panels keeps one comic, so a send to it asks before it replaces
the one there; `--replace` answers yes in a script.
`kobo send --preview FILE --out DIR` checks or renders the file on this
computer without sending it, and `kobo send --retry` repeats the last send
that failed.

### Books and documents

`kobo send novel.epub` copies the book over Wi-Fi into a `Books` folder on
the reader's card, where Books lists it, and the reader shows a notice that it
arrived. Text and HTML files (`.txt`, `.html`, `.htm`, `.xhtml`) and Kobo
EPUBs (`.kepub.epub`) go the same way, and so does a folder of any of these,
one file at a time. A Markdown file goes to Vault unless you say
`--to books`.

Books opens EPUB, text, HTML, Markdown and PDF. Kobo EPUBs open in the
Kobo reader. One send copies a file of up to 512 MB.

On Mac, drop a PDF into Send. **Send PDF** preserves its layout. **Convert
to EPUB** shows a text preview before you send. Conversion uses PDFKit and
Vision locally, including text recognition for scans. Check the preview.
Columns, mathematics and tables can lose their reading order. Keep the
PDF when the exact layout matters.

- `kobo send paper.pdf --to books` sends the original.
- `kobo convert paper.pdf --out paper.epub` makes a local copy and prints a preview.
- `kobo send paper.pdf --as-epub` creates a sibling EPUB and sends it.
  Choose a new name with `convert` if that file already exists.

Tap the centre of a PDF for page controls. **Read columns** steps through
four overlapping sections, down the left column first. **Fit page** restores
the whole page. Locked files need an unlocked copy. The PDF worker runs
only to render the current or following page.

The reader does not have to be awake. When it does not answer, the book is
kept on this computer and the command says `Waiting for your Kobo`; it goes
the next time the reader is on Wi-Fi, as described under
[What is waiting for the reader](#what-is-waiting-for-the-reader).
`kobo send novel.epub --later` keeps it without trying now. Files for other
apps wait the same way when they are sent to a saved reader. Flashcards decks
do not: they are imported first, so the reader has to be awake.

A book never replaces another. A different file with the same name is saved
beside it as `novel (2).epub`, and a book the reader already has in its
`Books` folder, under any name, is recognised and not copied again. The card
is asked for room first: a send leaves 64 MB free for the Kobo's own library
and says how much there is when a book does not fit. A name with characters
the card refuses, such as `?` or `:`, is saved without them.

### Files for one app

Many apps take a kind of file of their own: chess games for one, a
calendar for another. Name the app with `--to`, and send as many files as you like:

```sh
kobo send hastings.pgn vienna.pgn --to chessbooks
kobo send game.pgn --to chessbooks --later
```

`kobo send --help` lists these apps with the types each takes and how large a
file may be. A file of another type, a file that is too large and an app that
is not installed on the reader are each refused with the reason, before
anything is written. Without `--to`, nothing is sent to these apps. When no
other app opens the file, the command prints the line that would send it, or
one line for each app that takes the type.

The app reads the files the next time it is opened. Until then they wait on
its shelf: a second send is added to the first, a file already waiting there is
not copied again, and a newer file with the same name takes the place of the
older one. Up to 64 files can wait in one app. An app that keeps one file at a
time asks before it is sent another; `--replace` answers yes in a script.

Some files are made ready on this computer first, by the same command. A
large one takes a few minutes, and only the result is copied.

| You have | Command |
| --- | --- |
| A ZIM archive of articles | `kobo send wiki.zim --to reference` |
| A folder of HTML pages, such as a built manual | `kobo send book/html --to reference` |
| The same book in two languages, as two EPUBs | `kobo send candide-fr.epub candide-en.epub --to parallel` |
| A picture to stitch | `kobo send rose.png --to crossstitch --stitches 80 --colours 12` |

A chart is 120 stitches wide and uses up to 24 thread colours unless you say
otherwise.

An app takes part by saying so in its `cobalt-app.json`:

```json
"companion": {"receives": [{"types": ["pgn"], "one": "game file", "many": "game files", "max_kb": 4096, "keep": "many"}]}
```

`types` are lowercase extensions without the dot, `max_kb` is the largest file
in kilobytes, up to 262144, and `keep` is `many`, or `one` for an app that
keeps a single file of that kind. The files arrive on the app's shelf with the
list `kobo-inbox` reads. The block stays on this side: it is left out of the
signed package and of the published catalog. An app with one needs Cobalt
0.3.101, the first whose `kobo` reads it.

## Printing pages from another app

For a book, use `kobo send` and look in **Books → Recent**. For page images
from another app, expand **Print to Kobo** in **Send to Kobo**. On a Kobo
that supports printing, turn on **Settings → Wi-Fi → Print to Kobo**. Keep
Cobalt awake on the same trusted Wi-Fi network. Add the printer in **Printers
& Scanners** and fit the page to the paper size to avoid cropping. On a Mac
or Linux computer with CUPS, use `lp -d PRINTER -o fit-to-page FILE.pdf`.

Approve the first print on the Kobo only if you recognize the sender.
Open **Books → Printed** to read it. Printing uses the system print queue
and requires Wi-Fi even when the USB cable is connected.

## Sending a web article

`kobo clip URL` fetches a web page, makes its article into an EPUB, as a
browser's reader mode shows it, and sends it to your Kobo: the text,
headings, lists, quotes, code, tables, and figures with their captions,
without the menus, advertisements, share buttons, cookie notices and lists
of other stories. The story starts on the first page, under its headline
with the site, the author and the date, and ends with the page's address.

For a page you saved from the browser, such as one you had to sign in to
read, give the file and the address it came from:
`kobo clip page.html --url https://...`.

An arXiv abstract page (`https://arxiv.org/abs/...`) becomes a book of the
paper itself where arXiv serves the paper as a web page. Where it does not,
the book is the abstract page and the command says so.

Pictures are fitted to the reader's screen and turned grey. `--colour`
keeps their colour and `--no-pictures` leaves them out. At most 40 pictures
are fetched and an article that goes to the reader is kept under 4 MB, the
size Books opens at once; pictures past either limit are left out, and the
command says how many. A page with no article on it, such as a section front, an archive or
a list of threads, is refused with the reason. So is a page whose article
could not be kept whole: a clip either holds the article or says why not.

The article goes to the reader `kobo setup` saved, or to `--reader NAME`,
`--device IP` or `--sim`, over the connection `kobo send` uses, into the
card's `Articles` folder, and the reader shows a notice for it. The command
says `Landed on your Kobo`. A reader that is asleep or away keeps nobody
waiting: the article stays on this computer and goes the next time the
reader is on Wi-Fi, as described under
[What is waiting for the reader](#what-is-waiting-for-the-reader). `--later`
keeps it without trying now. `--out FILE.epub` or `--out FOLDER` saves the
book on this computer instead and sends nothing.

In Books, articles have a shelf of their own, unread first, with the site
and the day each arrived. An article read to its end counts as read, and
each one's menu marks it, archives it or deletes it.

Sync on that shelf asks this computer for anything waiting. It reaches the
Sidekick helper over the pairing `kobo sidekick init` writes onto the
reader, so run that once. The Cobalt window keeps the helper running while
it is open, and `kobo sidekick keep` does the same from a terminal: a helper
that stopped is started again, one from before an update is started from
the new release, and when this computer's network address changes the
reader is paired again at the new one, keeping the Tailscale name. The
window says what it did once, under what is waiting in Send. The helper
sends what is waiting back to the address the reader asked from, and only
to a reader saved on this computer that proves it with the key it was
saved with. Books also asks, without a word unless something arrives, each
time it opens.

Every connection to a saved reader is held to the SSH key it showed when it
was saved by `kobo setup`, `kobo pair` or `kobo stream init`, whatever
address it answers at, so a book, an app or a pairing never goes to another
Kobo that has taken its address. A reader saved before keys were kept is
held to the key it shows the next time it is found. A reader that was reset
makes a new key; save it again with `kobo pair NAME`.

### From the browser

`kobo clip install --browser chrome` (or `edge`, `brave`, `chromium`,
`firefox`, `safari`, or `--all` for every one found here) adds a Send to
Kobo button to the browser's toolbar, which sends the page you are on with
one click or with Alt+Shift+K, and adds Send page to Kobo, Send link to Kobo
and Send selection to Kobo to the right-click menu. The extension sends the
page as you see it, so a page you signed in to read clips as it reads, and a
notification says Sending to your Kobo, then Landed on your Kobo or Waiting
for your Kobo. The toolbar button shows the same with a mark and its
tooltip, for when the browser's notifications are off. A browser may keep the button in its extensions menu until
you pin it, and its shortcuts page is where to change the keys.

Install writes the small manifest each browser reads to find `kobo` (in your
own profile folders, or under `HKEY_CURRENT_USER` on Windows) and copies the
extension to `~/.config/kobo/clip/extension`, then says the one step left:

- Chrome, Edge, Brave and Chromium: open the browser's extensions page, turn
  on Developer mode, choose Load unpacked and pick that folder. The picker
  hides `.config`: press Cmd+Shift+G on a Mac, or Ctrl+L on Linux, and paste
  the folder's path. Once the extension is loaded it says hello to `kobo`,
  and the Cobalt window stops saying there is a step left.
- Firefox: open `about:debugging#/runtime/this-firefox`, choose Load
  Temporary Add-on and pick `manifest.json` in that folder. Firefox forgets
  it when it restarts, so load it again after a restart.
- Safari: there is no extension, which would need a signed Mac app. Install
  adds a Send to Kobo Quick Action instead: right-click a link and choose
  Services, then Send to Kobo. It fetches the page itself, so it cannot read
  pages you are signed in to, and says how it went in a notification.

`kobo clip uninstall` takes all of it away again, or `--browser NAME` for
one. What is still waiting stays in the queue. The extension has no network
access of its own and keeps no record of what it sent; see
`extensions/clip/README.md`.

## What is waiting for the reader

A book sent with `kobo send` and an article sent with `kobo clip`, from a
terminal, the window or a browser, wait in one queue when the reader was
asleep or away. The queue is a folder on this computer,
`~/.config/kobo/clip/queue`, and holds a copy of each file, so the original
can be moved or deleted once the send has answered. At most 2 GB waits at
once; past that, a send says to wake the reader or use a cable.

```sh
kobo queue                    # what is waiting, numbered, oldest first
kobo queue send               # send it now; the reader has to be awake
kobo queue remove 2           # take number 2 out without sending it
kobo queue remove --all       # empty the queue
kobo queue background on      # send by itself from now on
kobo queue background status
kobo queue watch              # the same, in this terminal, until Ctrl-C
kobo queue folder DIR         # send what you save in this folder from now on
```

What waits gets to the reader in any of these ways:

- **By itself, with the Cobalt window open.** The window looks for the
  reader for as long as it is open.
- **By itself, with nothing open.** `kobo queue background on`, or Keep
  sending when Cobalt is closed in the window, starts a watcher when you log
  in: a launch agent on a Mac, a user service under systemd on Linux.
  `kobo queue background off` stops it and takes it out again. On Windows,
  run `kobo daemon start` or leave `kobo queue watch` running.
- **When you ask.** `kobo queue send`, Send Now in the window, or
  `kobo clip sync`.
- **From the reader.** Sync on the Articles shelf in Books, through the
  Sidekick helper.

A watcher looks every half minute and only while something is waiting; with
an empty queue it uses no network. It knocks on the addresses the reader was
last seen at, which is a connection opened and closed with nothing sent, and
logs in only to an address that has just answered. When the reader has moved
to a new address it looks across the local network, at most every two
minutes, and only on a network the reader has been seen on before. A machine
that answers and is not the reader is left alone for an hour. A book is
never delivered on the strength of an address: the reader has to give its
own serial.

A file or article sent with `--reader NAME` waits for that particular Kobo.
If you forget the reader, pair the same Kobo again to resume delivery.
To cancel the send, check the number with `kobo queue list` and run
`kobo queue remove NUMBER`.

An item without a named destination goes to the only saved reader or the
one `KOBO_READER` names. With several saved and no `KOBO_READER`, choose
one with `kobo queue send --reader NAME`.

Articles go before books and each kind goes oldest first, so a large book
does not hold up something clipped to read tonight. A sync with a short
limit, such as the reader's own Sync, leaves a book that could not finish in
time for one that has the time.

On a Mac the first delivery by the background watcher may ask whether `kobo`
may find devices on your local network. It has to, to reach the reader.

### A folder that sends what you save in it

```sh
kobo queue folder "$HOME/Send to Kobo"   # choose the folder; made if missing
kobo queue folder                        # which folder it is, and whether it works
kobo queue folder off                    # stop
```

Save a page into that folder with your browser's own Save command, and it goes
to your Kobo as an article, the way `kobo clip` makes one. An EPUB saved there
goes to Books. It is off until you choose a folder.

- Pages are taken as HTML from any browser, and as web archives on a Mac. The
  article is made from the saved file, so a page you signed in to read keeps
  its text. Its pictures are fetched from the web, and one that needs a login
  is left out.
- A page that does not say which address it came from goes to Books as an HTML
  document, because there is nothing to file the article under.
- Only files saved after you choose the folder are sent. Each goes once, when
  it has stopped growing, which takes up to a minute. A file you change is sent
  again.
- Nothing in the folder is moved, changed or deleted. Folders inside it and
  other kinds of file are left alone.
- What goes wrong with a file is in `kobo queue history`.

The watcher described above does the looking, so the folder is read while
background sending is on, while the Cobalt window is open, or while
`kobo queue watch` runs. `kobo queue folder` says which applies.

`kobo` reads the folder you chose and nothing else: no browser history, tabs or
cookies, and it never asks for Full Disk Access. macOS asks once before any
program reads Desktop, Documents or Downloads, so a folder of its own in your
home folder is the simplest choice. A whole disk, your home folder itself and
the folder `kobo` keeps its own files in are refused.

## Companion commands by app

Apps that need files, accounts or a paired computer have a `kobo` command.
Run `kobo COMMAND --help` for the full usage. Each goes to the saved reader
unless you name another target.

| App | Command | What it does |
| --- | --- | --- |
| [Birds](../apps/birds/README.md) | `kobo birds listen`, `status`, `stop`, `push` | Sends Fugleramme collages to the reader |
| Books | `kobo send FILE`, `kobo dict install`, `list`, `remove`, `check` | Sends books and documents, and installs [offline dictionaries](DICTIONARIES.md) |
| [Deck](../apps/deck/README.md) | `kobo deck init`, `set`, `ls`, `show`, `push` | Builds and sends the pad layout |
| [Feeds](../examples/rss/README.md) | `kobo feeds check`, `push` | Checks and sends an OPML subscription list |
| [Fieldbook](../apps/fieldbook/README.md) | `kobo fieldbook new`, `inspect`, `photos`, `push`, `ls`, `export` | Prepares field packs and fetches checklists |
| [Flashcards](../apps/flashcards/README.md) | `kobo flashcards add`, `import`, `verify`, `preview`, `push`, `stage`, `status`, `export-review-log` | Adds an Anki deck to the reader's collection over Wi-Fi, or converts Anki packages and sends them over Wi-Fi or USB |
| [Frame](../apps/frame/README.md) | `kobo frame preview`, `init`, `plan`, `push`, `restore`, `ls`, `rm` | Prepares and sends photo albums |
| [Music Stand](../apps/musicstand/README.md) | `kobo musicstand init`, `plan`, `push`, `ls`, `rm`, `score`, `models` | Sends scores from PDF or images, and writes scores from recordings |
| [Needles](../apps/needles/README.md) | `kobo needles preview`, `push`, `prepare`, `converter`, `setup` | Sends knitting patterns, PDFs as their own pages, or converts them to Markdown |
| [Nonograms](../apps/nonograms/README.md) | `kobo nonograms preview`, `push` | Turns photos into puzzles |
| [Panels](../apps/panels/README.md) | `kobo panels inspect`, `preview`, `push` | Checks and sends CBZ comics |
| [Paperterm](../apps/paperterm/README.md) | `kobo stream init`, `demo`, `pairing`, `terminal`, `monitor` | Shares a terminal session with the reader |
| [Parser](../apps/parser/README.md) | `kobo parser inspect`, `push` | Checks and sends story files |
| [Post](../apps/post/README.md) | `kobo post login` | Connects Post to a Hermes gateway |
| [Read Later](../apps/readlater/README.md) | `kobo readlater login` | Signs in to Wallabag |
| [Sidekick](../examples/sidekick/README.md) | `kobo sidekick init`, `setup`, `run`, `status`, `stop`, `keep`, `sample`, `test` | Runs the helper that forwards agent prompts |
| [Sync](../apps/syncthing/README.md) | `kobo sync setup`, `run`, `plan`, `status`, `publish`, `pause`, `resume`, `stop` | Runs a private Syncthing peer |
| [Vault](../apps/vault/README.md) | `kobo vault init`, `plan`, `push`, `ingest`, `preview`, `ls`, `rm` | Sends notes from a folder |

Commands every app can use:

- `kobo send FILE... --to APP` sends files to an app that says in its manifest
  which types it takes. `kobo send --help` lists them. See
  [Files for one app](#files-for-one-app).
- `kobo connect APP` connects an account app (Readeck, Library, Digest, Read
  Later, Kitchen Card, Home Panel, Stacks, Post). It asks for the server and
  token, checks them against the server, installs the token on the reader and
  saves the server in the app, so nothing is typed on the reader.
- `kobo secret set NAME --from FILE` installs an API key or
  token. The runtime attaches it to the app's requests, and the app never sees
  it. It replaces any value of that name typed into an app on the reader.
- `kobo trust set NAME --from ROOT.pem` installs a private
  certificate authority. For Sidekick and Paperterm, `--from` can be left out
  because their `init` commands save the certificate where `trust set` looks.
- `kobo export --app APP --out FOLDER` receives a copy an app has
  prepared with its export or **Save a copy** button.
- `kobo apps setup APP` shows an app's setup steps. APP can be the name the
  Store shows (`Music Stand`, `Feeds`), its id, or the command that serves it
  (`sync`, `stream`).

### Server-bound accounts

`kobo connect` is the usual way to do this. To bind a token to an HTTPS server
yourself, for an approved app and account pair:

```sh
kobo secret set readeck --app readeck --server https://readeck.example \
  --from /path/to/private-token --device <address>
```

Close Cobalt normally first and wait for teardown. Use a private token file
(`chmod 600`), or pipe the token with `--stdin` instead of `--from`. Do not put
the token in command-line arguments. This mode uses owner SSH, requires a
runtime with the app's credential policy, and does not validate the token with
the server. It installs only the account; configure the matching server in the
app. Readeck offers **Use saved token** for this step. Other apps may need their
own setup UI support. Existing unbound `secret` commands are unchanged; `list`
and `remove` do not manage server-bound accounts.

## Sync folders

`kobo sync setup LOCAL_DIR --folder vault|frame|books|out` pairs one
computer folder with the reader's fixed Sync set through a dedicated, private
Syncthing peer (its own home, its own identity, API on loopback only).
`kobo sync plan` shows the mapping, its fixed direction and what the reader
imports from it; `kobo sync run` starts the peer, `status` reports folder
state with last change and errors, `pause` and `resume` suspend transfers
with the reader, and `stop` shuts the peer down. `kobo sync publish --folder
vault` packs raw Markdown notes into the shelf package the reader imports
after each window; the owner's original files are never modified. Set
KOBO_SYNC_HOME to an absolute path to keep a separate configuration.

## Feed subscription files

`kobo feeds check FILE` and `kobo feeds push FILE --sim` accept OPML files up
to 256 KB. The CLI reads at most the limit plus one byte before refusing an
oversized export; export a smaller selection if needed. Validation happens
before the destination is changed.

Simulator staging writes and syncs a temporary file before publishing it. If
the temporary filename is already occupied, the operation fails and preserves
both that file and the existing subscription list. Device transfers already
publish through a temporary file. Neither operation claims the subscriptions
or article content are available offline: open Feeds and import the staged
list, then download the articles you want to keep.

## App setup guides

Run `kobo apps` to list the bundled apps, or narrow the list with
`kobo apps search chess`. Open a guide with `kobo apps setup lichess`.
The same guides are available through option **6** in the numbered menu.

Each guide uses the app's published manifest for its setup instructions,
account links and commands. Requested capabilities are explained in plain
language, including Wi-Fi, frontlight control and keeping the reader awake.
Apps without extra setup steps show the Store installation instruction.

These guides work offline and describe the catalog bundled with your CLI.
They do not inspect your reader, verify an account, run the displayed commands
or mark setup steps complete. Replace placeholders such as `<address>` before
running a command yourself.

## Credentials and certificates

Use `kobo secret --help` for credential commands and `kobo trust --help` for
private-server certificate commands. Help exits successfully without looking
for local credentials or connecting to a reader. Missing required arguments
still return an error.

With no destination these go to the saved reader. To choose one, give
exactly one of `--reader NAME` or `--device ADDRESS` for a reader over the
network, `--volume PATH` for its mounted USB volume, or `--sim` for the
simulator. Repeated or mixed
destinations are refused. Use `--from PATH` once with `set`; it is not accepted
with `list` or `remove`. Credential values belong in a private file, not in the
command line. For the app's required token scope and provider link, open its
setup guide, for example `kobo apps setup lichess`.

Credential replacement first writes a temporary file beside the existing
credential, then publishes it. Invalid input and failed writes preserve the
previous value. If another attempt already owns the staging file, the command
refuses to overwrite it. Local input is limited to 4 KB and must be a regular
text file. New staging files request private permissions; permission support
depends on the USB volume's filesystem. This does not certify power-loss
recovery on a physical reader.

## Sidekick integrations

`kobo sidekick init` pairs the reader, `kobo sidekick setup [AGENT]` connects
an agent, and `kobo sidekick run`, `status` and `stop` manage the helper in the
background. `kobo sidekick keep` keeps it running and the reader's pairing
current, as the Cobalt window does while it is open. With the helper running,
`kobo sidekick test` sends the reader a harmless question and prints the
answer. Choose **Allow** or **Deny** to check the connection. Neither choice
runs a command. With `kobo sidekick test --json`, `data.decision` is `allow`,
`deny` or `pass`. A `pass` means the question was left for the terminal or
timed out. Only `allow` and `deny` confirm a reply from the reader.

For the full list of integrations, run `kobo-sidekickd setup` in a terminal
and choose one by number. Enter or **0** cancels. Redirected input displays status
and explicit commands without configuring anything. Use
`kobo-sidekickd setup AGENT --dry-run` to preview a selected integration, or
`--print` to obtain configuration for manual setup. Read the
[Sidekick companion guide](../crates/kobo-sidekickd/README.md) for pairing and
listener setup.

After pairing Sidekick, try `kobo sidekick sample` with the helper
stopped. It sends a built-in connection-check question to the reader. Choose
**Received** to confirm delivery to the computer; press Ctrl-C to stop.
No agent setup or command execution is involved.

## Deck layouts

A Deck layout push preserves existing pairing on the reader and simulator.
On a fresh simulator, `kobo deck push --sim` opens a static preview. Pads show
that they cannot run commands; choose **Pair** to connect to the computer.
A device push updates the cached grid and never substitutes preview pairing
for a real computer connection. See the [Deck guide](../apps/deck/README.md)
for preview screenshots.

For each Deck pad, `kobo deck set ... --confirm` enables confirmation and
`--no-confirm` disables it. Editing an existing pad without either flag keeps
its current setting. A new pad defaults to no confirmation. Supplying both
flags is an error and leaves configuration unchanged.

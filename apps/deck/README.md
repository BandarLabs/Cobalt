# Deck

Run commands, open apps and open links on your computer from your Kobo.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/deck.png" alt="A Home page with twelve pads"><br>A Home page with twelve pads</td>
<td width="50%" valign="top"><img width="300" src="screenshots/run-finished.png" alt="A tick on Test once its command has finished"><br>A tick on Test once its command has finished</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/build.png" alt="A Build page with Test, Format, Lint and Deploy"><br>A Build page with Test, Format, Lint and Deploy</td>
</tr>
</table>

## Features

- Up to 32 pages of up to fifteen pads each.
- A pad can run a shell command, open an app or open a link on the paired
  computer.
- Tap **Pages** in the top bar to switch. Short lists open in a dropdown.
  Longer lists show five names at a time. Deck remembers the last page by
  name when the layout order changes. The gear gives you access to Pairing and Refresh.
- Only assigned pads are drawn, so a page with three commands shows three
  pads.
- After a command runs, Deck shows its result, whether it succeeded or not.
- If the computer stops answering, the last working layout stays on screen.

## Presets and icons

On the Mac, open Deck and choose **Add Preset**. Each preset adds an
editable page. Existing pages are left in place. Each name can be used once.

| Page | Actions on Mac |
| --- | --- |
| Media | Play, pause, skip and adjust or mute volume |
| Focus | Start a five-minute timer, pause music, mute or sleep the display |
| Apps | Open Safari, Mail, Calendar, Notes, Finder or Music |
| Home Controls | Media controls, timer and display sleep |
| Build a Project | Test, format, lint, build, check status, pull and deploy from the chosen folder |

Click a key to choose its icon. **Default** shows a grid. A running command
or a result temporarily replaces the icon. The CLI keeps the existing icon
when you omit the option and resets it with `--icon default`.

```sh
kobo deck add-page --preset media
kobo deck icons
kobo deck set 1 --page Apps --launch Notes --icon note
```

## Setup

Deck needs your computer. It uses the same helper and pairing as
[Sidekick](../../examples/sidekick/). On the computer:

1. Set up the reader once over USB, if you have not already:

   ```sh
   kobo setup
   ```

2. In your project folder, lay out your first pads:

   ```sh
   kobo deck init --preset build   # test, format, lint, build, status, pull, deploy
   ```

   The build pads run in the folder you ran this from. `--preset home` gives
   play, pause, next, volume, mute and a five-minute timer, plus a pad that
   turns the screen off on macOS (using the Music app and `pmset`) or locks
   the session on Linux (using `playerctl`, `pactl`, `notify-send` and
   `loginctl`).

3. Pair this computer with the reader. There is nothing to type on the
   reader. The first time, close Cobalt and open it again afterwards so it
   trusts the computer.

   ```sh
   kobo sidekick init
   ```

4. Start the helper and leave it running, then open Deck.

   ```sh
   kobo sidekick run
   ```

Change pads at any time; a paired deck picks up each change by itself:

```sh
kobo deck set 1 --launch todo
kobo deck set 2 --url https://example.com
kobo deck set 3 --label Test --detail "cargo test" --run "cd ~/src/project && cargo test"
kobo deck ls
```

`--launch` opens an app with `open -a` on macOS or `gtk-launch` elsewhere.
`--url` uses `open` or `xdg-open`. `--run` runs a shell command from your home
directory, so start it with `cd` when it belongs to a project. Add
`--confirm` to ask before a pad runs, or `--no-confirm` to stop asking. New
pads do not ask.

If `kobo sidekick init` cannot reach the reader, it prints an address and a
six-character code. Enter them in Deck; the port is filled in if you leave it
off. Use **Pairing** to change computers. On a multi-page deck it is under
the settings gear. Back returns to your deck.

The layout lives in `~/.config/kobo/sidekick/deck.toml` and can be edited by
hand:

```toml
[[page]]
name = "Build"

[[page.key]]
label = "Test"
detail = "cargo test"
run = "cd ~/src/project && cargo test"
confirm = false

[[page.key]]
label = "Deploy"
run = "~/bin/deploy-staging.sh"
confirm = true
```

Saving the file refreshes a paired deck. If the file has an error, the deck
keeps the last working layout and shows the problem.

`kobo deck push --sim` shows a layout in an unpaired simulator as a preview
whose pads do not run anything. Choose **Pair** to connect it.

When something goes wrong, Deck says which thing: the reader is off Wi-Fi,
the computer is not answering, the computer refused the pairing code, or the
computer has no deck yet, each with its fix. A pad that has just run opens
its output, with **Run again** under it.

## Security

Deck lets the reader run commands on the paired computer, so:

- Every request uses Sidekick's TLS connection and pairing code.
- Commands come only from `deck.toml`, which the reader cannot change.
- Commands run as your user, from your home directory. Use `confirm = true`
  for anything destructive or visible to others.
- At most four commands run at once. Each is stopped after ten minutes, and
  only the last 2 KB of output is kept.

## Permissions

- `network`: talks to the paired computer.

## Development

```sh
cargo test -p kobo-deck
python3 scripts/check-apps-sim.py deck
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.

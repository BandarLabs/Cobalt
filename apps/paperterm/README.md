# Paperterm

Show a terminal session from your computer on your Kobo, and type into it from
either side.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/terminal.png" alt="A shared terminal with the keyboard open"><br>A shared terminal with the keyboard open</td>
<td width="50%" valign="top"><img width="300" src="screenshots/welcome.png" alt="First launch"><br>First launch</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/connection-check.png" alt="The connection check, typed from both sides"><br>The connection check, typed from both sides</td>
<td width="50%" valign="top"><img width="300" src="screenshots/input-paused.png" alt="Typing paused after a timeout"><br>Typing paused after a timeout</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/reconnecting.png" alt="Reconnecting, with the output kept"><br>Reconnecting, with the output kept</td>
<td width="50%" valign="top"><img width="300" src="screenshots/preview.png" alt="The offline preview"><br>The offline preview</td>
</tr>
</table>

The shell, its programs and your credentials stay on the computer. Paperterm
only displays the session and sends keys. It cannot run commands on the
reader and does not save terminal output.

## Features

- Three modes, chosen on the computer:
  - **Read only**: the reader watches.
  - **Controls**: arrows, Enter, Esc, y, n and Ctrl-C.
  - **Keyboard**: a full on-screen keyboard, opened with **Keyboard** and
    hidden with **Close keys**, or a Bluetooth keyboard connected to the
    reader. Its keys go to the shell as an xterm sends them: Ctrl with a
    letter, Alt, the arrows, Home, End, Page Up and Down, and Delete. The
    keys on the panel put themselves away when the first real key arrives.
- **Upright or sideways.** The dots in the top bar offer **Turn sideways**,
  for a keyboard on the table in front of the reader, and once sideways
  **Turn the other way** for a stand that holds it on its other side.
  Paperterm remembers which. A reader that reports how it is held turns
  the terminal by being turned, and offers no switches.
- **Colours.** The terminal is white text on black unless you choose
  otherwise under **Colours** behind the dots: **Paper** for black on
  white, or on a colour Kobo **Sand** (black on warm sand) and **Bottle
  green** (white on deep green). On a colour Kobo, Dark is a deep navy.
  Text is always black or white, never coloured, so it stays sharp.
- The terminal has the whole screen. The top bar stays out of sight until
  you touch where it would be, as in Frame and Birds, and the line under
  it shows only when something is wrong: connecting, reconnecting, paused
  or ended.
- The terminal grid is sized to the screen, its way up and your text size.
  Larger text means fewer columns, not squashed letters.
- Only changed rows are redrawn.
- If the computer stops answering, the last output stays on screen under a
  **Reconnecting** notice.
- If a key might not have arrived, typing pauses until you check the terminal
  and choose **Resume typing**.
- **Try a preview** shows sample output offline.

## Setup

Paperterm needs your computer. **Connect a computer** in the app shows the
same steps. On the computer:

1. Set up the reader once over USB, if you have not already:

   ```sh
   kobo setup
   ```

2. Pair this computer with the reader. There is nothing to type on the
   reader. The first time, close Cobalt and open it again afterwards so it
   trusts the computer. If you also use Sidekick or Deck, `kobo sidekick init`
   pairs all three at once.

   ```sh
   kobo stream init
   ```

3. Share a terminal and leave it open, then open Paperterm on the reader.

   ```sh
   kobo stream terminal
   ```

If `init` cannot reach the reader, it prints an address and a six-character
code to enter in Paperterm. The default port is 9332, and `kobo stream
pairing` shows them again. When the computer's address on your network
changes, the next session renews its certificate for the new address and
says so if the reader was paired with the old one; run `kobo stream init`
again to update the reader. `kobo stream demo` is a connection check that
runs no commands.

Until the computer has answered once, Paperterm says **Not connected yet**
and what to run, rather than that a connection was lost.

## From anywhere

With [Tailscale](../tailscale/) on the computer and on the reader, one
pairing works at home and away. When the computer is on a tailnet, `kobo
stream init` gives the reader two hosts: the computer's address on your own
network, which works on the same Wi-Fi with nothing else switched on, and its
tailnet name, which works from any network while Tailscale is on at both
ends: on the computer, and the switch in the reader's Tailscale app. It says
where the reader will reach it in one line.

1. Put the reader on your tailnet with the Tailscale app, then save the
   tailnet address its screen shows, so the computer finds the reader on any
   network:

   ```sh
   kobo pair kobo --device 100.64.0.7
   ```

2. Pair, with Tailscale on here:

   ```sh
   kobo stream init
   ```

3. Share a terminal and leave it open, then open Paperterm on the reader.

   ```sh
   kobo stream terminal
   ```

Paperterm asks the host that answered it last first. When that host is not
there at all, it asks the other one straight away and asks that one first
from then on. A computer that refuses the code, or is slow, is not asked at
the other host. A first host that never answers can take up to 30 seconds
before the other is asked. Paperterm 0.1.20 and earlier read the first host
only.

`kobo stream init --tailnet` gives the reader the tailnet name alone, and
`--host ADDRESS` the address you give alone. `kobo sidekick init` pairs
Sidekick, Deck and Books the same way.

A computer on a tailnet has its tailnet name and address in its certificate
whichever way the reader is paired, and they stay there when the computer
moves between networks. To name other hosts yourself, pass `--host ADDRESS`
once for each; the reader is given the first.

No reader has run Paperterm from another network yet.

## Sharing a session

```sh
kobo stream terminal                   # your login shell
kobo stream monitor                    # top
kobo stream --interactive -- /bin/sh   # any command, with the full keyboard
kobo stream --controls -- COMMAND      # navigation keys only
kobo stream -- COMMAND                 # read only
```

All of them accept `--port PORT`. Keep the computer awake while sharing.

To stop sharing, press **Ctrl+]** in the computer's terminal. This ends the
shared command and restores your terminal settings. Ctrl-C still goes to the
shared program.

The computer reports **waiting for a reader to connect**, **reader
connected**, **waiting for the reader to reconnect** after 45 seconds without
contact, and **command stopped**, after which the final screen stays up for one
minute.

## Permissions

- `network`: connects to the computer sharing the session.

## Development

```sh
cargo test -p kobo-paperterm
python3 scripts/check-apps-sim.py paperterm
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`. The first launch and preview images come from this simulator route. The live session images come from `scripts/quality/check-paperterm-live.py`, a live check against a local session with private test certificates. Its `--pair-on-reader`, `--load-failure`, `--save-failure` and `--temporary-pairing` options cover pairing and recovery.

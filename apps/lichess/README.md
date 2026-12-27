# Lichess

Play [Lichess](https://lichess.org/) on your Kobo, or play the computer
offline.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/home.png" alt="Play the computer first, then the rest"><br>Play the computer first, then the rest</td>
<td width="50%" valign="top"><img width="300" src="screenshots/game.png" alt="A live game"><br>A live game</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/computer-selection.png" alt="Offline play in light mode (simulator)"><br>Offline play in light mode (simulator)</td>
<td width="50%" valign="top"><img width="300" src="screenshots/computer-selection-dark.png" alt="Black and white pieces keep their colours in dark mode"><br>Offline play in dark mode (simulator)</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/pairing.png" alt="Looking for a rated opponent"><br>Looking for a rated opponent</td>
<td width="50%" valign="top"><img width="300" src="screenshots/challenge.png" alt="An incoming challenge"><br>An incoming challenge</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/reconnecting.png" alt="Reconnecting after the connection drops"><br>Reconnecting after the connection drops</td>
<td width="50%" valign="top"><img width="300" src="screenshots/computer-black-clocked.png" alt="A clocked game from Black’s side with large text"><br>Playing Black at the largest text size (simulator)</td>
</tr>
</table>

## Features

- Rated or casual games with a random colour at 10+0, 10+5, 15+10, 30+0 and
  30+20, from **Play online**. **Rated** or **Casual** is chosen above the
  times.
- Casual challenges to a player by username, with time control and side.
- Accept or decline incoming challenges with standard clocks.
- Offline play against Stockfish 10, with no account needed. Play White,
  Black or a random side, with no clock or a 10 or 30 minute clock. While
  the app is open, **Resume your game** on the home screen returns to an
  unfinished game.
- Offline puzzles. Solving them does not affect your Lichess rating.
- **Chess puzzle** is a sleep screen, off until it is picked in Settings. It
  shows a downloaded puzzle each day, and under it the answer to the day
  before's, with Lichess closed and Wi-Fi off. One download covers about a
  month, and then the same puzzles come round again.
- Two-tap moves, castling, en passant and promotion. The board turns to your
  side.
- The last move is outlined on the board. A move you send is outlined too,
  with "Move sent" in the status line, until Lichess confirms it.
- Clocks above and below the board. The filled clock shows whose turn it is.
- A time tile always answers a tap. If a game cannot start yet, it says why,
  or opens **Your games** when the account needs connecting.
- Offer, accept and decline draws, resign, claim victory when the opponent
  leaves, and abort before both players have moved.
- If a game starts without the reader being told, the app finds it within ten
  seconds. A seek is never sent twice.
- If the connection drops, the last confirmed position stays on screen, clocks
  show `--:--`, and moves are paused until the board reconnects.
- After a restart, **Current board** in **Your games** reopens the game from
  Lichess without guessing the position.

## Setup

Computer games and puzzles need no account. To play people:

1. Create a Lichess
   [personal access token](https://lichess.org/account/oauth/token/create?scopes[]=board:play&description=Cobalt)
   with only the `board:play` scope.
   A phone works.
2. On the reader, open Lichess, tap **Your games**, then
   **Connect Lichess**, and type the token.

Or install it from a computer with the
[`kobo` command](../../docs/INSTALL.md#1-install-the-kobo-command). Set up the
reader once over USB, if you have not already, then save the token in a
private file and install it under the secret name `lichess`:

```sh
kobo setup
kobo secret set lichess --from token.txt
```

The runtime keeps the token and attaches it only to the official Lichess Board
API over HTTPS. A token typed on the reader passes through the app once, on its
way to the runtime. After that the app cannot read it, and it is never shown or
logged.

Cobalt 0.3.18 or newer is required. Typing the token on the reader needs a
newer Cobalt, and the app says so if yours is too old.

## Limits

- No chat.
- No takebacks. A takeback made elsewhere reloads the game from Lichess.
- Outgoing challenges are casual. Only standard clocks are accepted.
- Casual time tiles and challenges to a player need a Cobalt newer than 0.3.30.
  On an older Cobalt the app says so, and Rated still works.
- Only lichess.org is supported, not other servers.
- Offline games end when the app closes. Stockfish runs only in computer
  games. It never suggests moves against people or solves puzzles for you.
- The board keeps its colours in dark mode. Solid black pieces and white
  pieces with black outlines need an updated Cobalt runtime.

## Permissions

- `network`: talks to the Lichess Board API.
- `hold-wifi`: keeps Wi-Fi connected during an online game.
- `keep-awake`: keeps the screen on during an online game.

## Development

The [engine build notes](../../third_party/stockfish/README.md) cover the host
C++14 compiler and device toolchain. Opening replies and forced moves skip
search. Other moves stop at about 20,000 nodes or 150 ms, whichever comes
first. The engine uses one thread and a 1 MiB hash, with no pondering.

```sh
cargo test -p kobo-lichess
cargo test -p kobo-net --test lichess_stream_mock -- --test-threads=1
python3 scripts/check-apps-sim.py lichess
```

The stream test uses a local HTTPS mock with a test-only certificate and
never contacts Lichess. Longer simulator checks, each taking `--output DIR`:

| Script | Covers |
| --- | --- |
| `scripts/quality/check-lichess-computer-sim.py` | Offline play, resuming and resigning |
| `scripts/quality/check-lichess-session-sim.py` | Pairing, moves, restart and draws against a local server. Add `--drop-start-event` or `--disconnect-board` for recovery cases, and `--scale 170` for large text |
| `scripts/quality/check-lichess-pairing-sim.py` | Pairing screens. Add `--scenario pairing-error` for failures |

## Credits

This is an unofficial client, not affiliated with Lichess.

[Stockfish 10](../../third_party/stockfish/README.md) is modified for Cobalt
and distributed under the [GNU GPL v3 or later](../../licenses/LICENSE-Stockfish.txt).
For the source of your Store build, open **Play the computer → Licences and source**.

# Repeatable catalog simulator checks

From the repository root, run:

```sh
python3 scripts/check-apps-sim.py --out target/sim-check
```

The runner builds the CLI, launches every catalog app with a fresh temporary
store, and runs each app's committed drive route when one exists. It fixes the
Inkling date and supplies local fixtures for apps that need them. A failed
launch or route returns a nonzero exit code. The runner terminates its own
simulator processes and removes temporary stores, including after interruption.

To check selected apps:

```sh
python3 scripts/check-apps-sim.py inkling pubquiz --out target/sim-check-games
```

The runner passes `KOBO_SIM_PROFILE` through, so the same sweep can be run as
a colour reader sees it:

```sh
KOBO_SIM_PROFILE=clara-colour-393 python3 scripts/check-apps-sim.py launcher hn --out target/sim-check-colour
```

Shots taken under a colour profile are in colour. Layout is identical on
every profile of the same geometry, so a colour sweep checks how the accents
and pictures read, not whether anything fits.

`results.json` records the source commit, whether the checkout was dirty, and
each app's launch and route result. The output directory also contains logs
and route artifacts. CI runs the complete sweep with `--all-routes` (see
Extra routes below) and uploads the evidence.

Every app in the catalog has a committed route (`drive.kobo` or `drive.txt`),
and `--all-routes` adds one run per extra route. A successful sweep
verifies the committed simulator scenarios; it does not certify every app
feature, external account integration, or physical Kobo behavior.

The runner requires Python 3.9 or newer, Node.js, and the repository's Rust
toolchain. `CARGO_TARGET_DIR` is supported for sharing an existing build cache.


## The reader's rules

On a reader an application has one thread, 256 MB of memory, no files, no
environment and no connection of its own, and it may not start another
program. The simulator holds an application to the same rules as far as the
computer allows, and is stricter in one way: where a reader refuses the call
and lets the application go on, the simulator stops the application and says
which rule it broke, so that a route fails instead of passing on work that
never happens on a reader. A reader with swap allows 384 MB, but not every
reader has it, so the simulator keeps to 256 MB.

| Rule | Linux | macOS | Windows |
| --- | --- | --- | --- |
| No second thread | the reader's own filter | seen from outside within a few milliseconds | no |
| No other program, no connection of its own | the reader's own filter | the Mac's sandbox | no |
| 256 MB of memory | measured while it runs | measured while it runs | no |
| No files from the computer | no | the Mac's sandbox | no |
| Empty environment | yes | yes | no |

Variables that choose a fixture still reach the application: names that start
with `KOBO_`, `COBALT_` or the application's own name, such as
`ARXIV_API_BASE`.

A thread that lives for less than a few milliseconds can be missed on a Mac.
The sweep in CI runs on Linux, where none is.

## Running more than one simulator

Companion commands with `--sim` deliver to `$TMPDIR/cobalt-sim-data/<app>`,
and `kobo dev` reads the same folder. Two simulators running at once share it
and overwrite each other's pushes. Give each one its own folder by setting
`KOBO_SIM_DATA` for both the simulator and its companion commands:

```sh
export KOBO_SIM_DATA="$PWD/target/sim-data-frame"
kobo dev 127.0.0.1:8790 &
kobo frame push ~/Pictures/family --sim
```

`kobo dev` prints the folder it is using when it starts. The same folder
holds the library, each app's saved state (`.state/`) and the simulator's
secrets (`.secrets/`), so a new folder is a fresh simulator. Without
`KOBO_SIM_DATA` these live in `$TMPDIR` as before.

## Local time

The runtime tells every application the reader's offset from UTC in
`KOBO_UTC_OFFSET_MINUTES`, and `kobo_sdk::clock::SystemClock::reader()` reads
it. The simulator passes the computer's own offset, so "today" in an app is
the developer's today. Set the variable before `kobo dev` to pin another zone,
for example `KOBO_UTC_OFFSET_MINUTES=600` to check that an evening check-in in
Sydney lands on the right day. The value is fixed for the life of the app
process, as it is on a reader.

On a reader the offset comes from the time zone picked in Settings, then from
the firmware's `TZ` or zone file, then UTC. A zone picked in the simulator's
Settings is kept only for that run and does not move the simulator's clock.

The runtime also tells every application how its owner has times written, in
`KOBO_TIME_FORMAT`: `24` or `12`. Show a time of day with
`Snapshot::time_of_day()` or `kobo_sdk::when::spoken`, which follow it, and
keep or send times in the 24-hour form. `kobo_sdk::clock::reader_time` writes
a kept "14:30" the owner's way. Set `KOBO_TIME_FORMAT=12` before `kobo dev`
to see an application in 12-hour time. A choice made in the simulator's
Settings turns its status bar at once.

`KOBO_SIM_CLOCK_MILLIS` starts the simulator's clock at a chosen moment, and
an application that reads the time through `SystemClock::reader()` starts
from the same moment, so a run can be placed on any day. The status bar
follows `clock advance` steps; an application's clock does not, so restart
the simulator to move an application to another day.

## The front light

`device frontlight 40` and `device warmth 70` move the simulated light, as
the inspector's two fields do, and `/device` reports both as
`frontlightPercent` and `warmthPercent`. Warmth has eleven settings and starts
in the middle, so a value between two lands on the nearer.

Warmth is simulated only where the selected profile maps one. Under any other
profile, for example `KOBO_SIM_PROFILE=nia-382`, a warmth request is refused
as unsupported the way the runtime refuses it on that reader, `warmthPercent`
is null and `device warmth` is an error, which is how a page's words for a
reader whose warmth cannot be set are checked. The sweep runs every route
under the default profile, so that state is checked by hand or in unit tests.

## Built-in apps and the library

Books, Settings, Terminal, Launcher and Store hold what the runtime gives
them, so they can be checked like any Store app:
`python3 scripts/check-apps-sim.py books settings`. Library apps read
documents from the `library` folder beside the per-app shelves
(`$KOBO_SIM_DATA/library`, or `$TMPDIR/cobalt-sim-data/library`). The sweep
puts a sample EPUB there for Books.

The launcher shows What's new only when `examples/launcher/whats-new.txt` is
for the running version. In a debug build `KOBO_LAUNCHER_NOTES_VERSION`, set to
the version the file names, stands in for the running one, so the sheet can be
captured and `examples/launcher/drive-whats-new.kobo` run between releases.

A harness that starts the launcher on fresh state stands for a reader whose
owner has read those notes, and says so with
`python3 scripts/sim-notes-read.py "$TMPDIR"` before it starts the simulator.
The sweep's seed does this for the launcher, so a route about the sheet itself
is run with `--bare`.

## Route steps for whole flows

Beyond taps and typing, a route can do what an owner does around the app:

- `restart` stops the app and starts it again, so "comes back after a
  restart" can be checked; only what the app saved survives.
- `companion <kobo arguments> --sim` runs a computer-side command between
  steps, for example `companion frame push photo.jpg --sim`, followed by
  `lifecycle background` and `lifecycle foreground` to check the app picks the
  push up. The command must name `--sim`.
- `page next` and `page back` press the reader's page keys.
- `type` turns to the keyboard page a character is on by itself.
- `keys TEXT` types on a keyboard connected to the reader, a key at a time,
  and `key NAME` presses one key of it: a character or `enter`, `backspace`,
  `delete`, `tab`, `escape`, `space`, `left`, `right`, `up`, `down`, `home`,
  `end`, `pageup` or `pagedown`, after any of `ctrl+`, `alt+`, `cmd+`,
  `shift+` and `repeat+`, which marks the press as a held key repeating. `input key 1 30 1;1 30 0` replays raw key events instead.
  `release` lets go of the modifier a `key` step left held. An app
  hears a key only if it listens for keys; a text field the runtime draws
  takes them either way. The simulator's log records how many keys a
  step pressed and never which, because the field they went into may be one
  that hides them.

## How the reader is held

A reader with an orientation sensor says when it is turned, and an app that
asked is told. Replay the sensor's own events to turn the simulated reader:
`input gpio 4 3 25` and `input gpio 4 3 26` are the two ways of being on its
side, `input gpio 4 3 24` and `input gpio 4 3 23` upright and upside down,
and `input gpio 4 3 28` lying face up, which is not a way up and changes
nothing. Until one has been replayed the simulated reader has not said, which
is what a reader with no sensor looks like for a whole session.

This is not `device orientation`, which turns the simulator's panel under an
app that never asked.

To check a screen that stays open across a panel turn, start with fresh
state at 140% text. This route saves portrait, landscape and restored
screenshots and checks the layout after each turn.

```sh
KOBO_TEXT_SCALE=extra-large python3 scripts/check-apps-sim.py --bare \
  --route scripts/quality/drive-landscape.kobo --out target/landscape \
  arxiv backgammon crossword fanshelf hn homepanel inkling lichess needles \
  nonograms post pubquiz rss-miniflux settings store sudoku
```

## A connected keyboard

The inspector's **Type with this computer's keyboard** sends each key you
press to the app as a key pressed on a keyboard connected to the reader.

Typing never waits on Bluetooth. To check the screen an app pairs a keyboard
from, set `KOBO_SIM_KEYBOARD=1` and include `bluetooth-control` in
`KOBO_SIM_BACKENDS`: a "Simulated keyboard" is then found once Bluetooth is
on, and pairs, connects and disconnects when asked. The sweep sets both for
Draft.

The runtime's own keys need the runtime simulator, `kobo dev --runtime` with
more than one app. `key alt+tab` or `key cmd+tab` opens the list of open
applications and leaves the modifier held, and `/simulation` reports
`navigation.switcher` as `"held"` until the list is drawn and `"drawn"` after.
The list is drawn about 150 ms after the press, on the simulator's clock: under
`KOBO_SIM_CLOCK_MILLIS` nothing is drawn until `clock advance 200`. `release`
lets go, which goes to the application marked, and a press and release replayed
in one `input key` step is the quick press that never draws the list.
`examples/launcher/drive-switcher.kobo` and `drive-switcher-quick.kobo` are
both, run by `python3 scripts/quality/check-switcher-sim.py --output DIR`. In
the browser, the page hears a modifier let go only while it has the keys, and
most desktops keep Alt and Command with Tab for themselves.

## Links that open in another app

`python3 scripts/quality/check-links-sim.py --output DIR` taps a link to an AO3
work in Browse and follows it into Fanshelf, back to the page it was tapped on
and out to Browse again, then taps it with no Fanshelf there. It runs the real
programs under `kobo dev --runtime`. Both sites are a fixture on this machine,
and no request leaves it.

## Extra routes

An app's `drive.kobo` runs from the seeded state above. Any
`drive-<flow>.kobo` beside it runs with `--all-routes`, in a fresh simulator,
as its first line asks:

```text
# sweep: --bare
# sweep: --bare --seed-root examples/chat/fixtures/cut-short
# sweep: after-main
# sweep: skip
# sweep: needs https://www.gutenberg.org/ebooks.opds/
```

`--bare` skips the default seed, `--seed-root` copies a prepared state in
first, `after-main` runs in the state the main route left behind, and `skip`
keeps a route for manual use. A route with no such line runs like the main
one.

`needs` names an address the route reads live from somebody else's site. The
sweep asks that address first, once a run. If it cannot be reached or answers
with a server fault, the route is left out and the last lines of the sweep
say which routes were not run and why, so an outage at that site does not
fail every pull request and hold back a release. It may be given more than
once, goes with the other words, and is the one thing a main `drive.kobo`
may ask for. Prefer a local fixture to a live site where the flow allows it:
a route that is left out checks nothing.

## Live Paperterm session

After building `kobo-cli`, run:

```sh
python3 scripts/quality/check-paperterm-live.py --scale default --output /tmp/paperterm-live
```

This launches the actual SDK app and a real host PTY with an original synthetic
command. It types from the laptop and reader into the same session, checks
wide output, keyboard resizing, Ctrl-C and laptop terminal restoration, and
captures the portrait UI. It seeds pairing in a temporary store; this does not
validate manual onboarding. Use `--profile` and `--scale` for other displays.

The fixture sets `KOBO_STREAM_CONFIG_DIR` and `KOBO_SIM_TRUST_DIR` to private
temporary directories. The latter replaces the simulator's default owner-root
directory (`~/.config/kobo/trust`); ordinary certificate verification remains
active. No owner identity or trust roots are changed. Live long polls remain
outstanding by design, so this route waits for visible content instead of
waiting for all tasks to become idle. See the [portrait session](../apps/paperterm/screenshots/terminal.png).


Add `--pair-on-reader` to enter the private address and code through the on-screen
keyboard instead of seeding the pairing record. This verifies the reader-side
form and its successful save; the fixture still installs trust locally, so it
does not claim hardware trust transfer. The live route also checks uncertain
input, explicit resume, offline reconnect with the keyboard open and closed,
and restored two-way input. The committed `apps/paperterm/drive.kobo` route
separately covers the welcome, offline preview, setup pages and corrected form
errors, asserting zero fetch/post effects throughout.

For pairing storage recovery, add `--pair-on-reader --load-failure --save-failure`.
The fixture makes the private pairing path unreadable, retries the read, injects
a full store, and verifies that reader input still reaches the laptop before
explicitly retrying the save. Network recovery must not silently retry saving.
Use `--pair-on-reader --load-failure --temporary-pairing` instead to verify a
connection that leaves the original pairing path untouched throughout the run.
Each storage route includes the full two-way session and captures recovery UI.

## Logic Pack progress and recovery

After building `kobo-cli`, run:

```sh
python3 scripts/quality/check-logicpack-sim.py --output /tmp/logicpack-check
```

The actual SDK app completes and forcibly reopens all 20 original
puzzles, switches between independent progress records, undoes moves after
reopening, retries a full-store failure, and confirms and undoes a restart.
It also checks first-mine relocation and loss undo, the committed drive route,
both single-game and four-game legacy migrations, direct Kakuro digit entry,
paged collections, difficulty guides and preservation of future-version
records. The default is Clara BW at Extra-large; `--profile` and `--scale` select another supported
profile or text size. Captures include layout and source/font provenance and
assert zero fetch/post effects. The route also checks shared pencil-board nodes
for connected loops, circular islands and attached diagonal sum clues. The
original generator separately verifies unique loop, bridge and cross-sum
solutions and deterministic reproduction with
`scripts/quality/make-logicpack-collection.py --check`.
Mines difficulty describes field size and density; guess-free play is not promised.


## calibre-web catalogs, downloads and offline reading

After building `kobo-cli`, run:

```sh
python3 scripts/quality/check-calibre-sim.py --output /tmp/calibre-check
```

This starts an original OPDS/EPUB fixture on a private, locally trusted HTTPS
server and drives the actual app with isolated storage. It follows author and
shelf links, downloads an EPUB, saves a reading position, kills the app and
reopens offline. It checks failed position/setup saves, explicit retry, damaged
file repair, HTTP account refusals, malformed catalogs and unreadable settings.
The final stage enters a Basic account on the reader and verifies authenticated
catalog, author-section and EPUB requests through the runtime's server binding.
Captures include actual layouts and source/binary/font provenance. No owner
server, credentials or device storage is used.

## Explicit HTTP updates

The simulator handles `Task::Update` through the same policy and transport as
the reader. Offline, host-down, permission-denied, missing-secret and timeout scenarios
apply to PUT/PATCH as they do to other network tasks. Activity JSON reports
separate `effects.put` and `effects.patch` counters; `effects.post` remains POST
only. All update tasks participate in active-work and callback/idle accounting.
Counters never contain URLs, account names or bodies. Include all four network
counters (`fetch`, `post`, `put`, `patch`) when asserting that a journey is offline.

Rebuild `kobo-cli` after SDK, protocol, policy or simulator changes before running
app fixtures. A server receiving a request is not proof that the app received its acknowledgement; test
lost responses and reconciliation before calling a sync feature complete.

## Offline HTTP stream fixtures

Debug simulator builds accept `KOBO_SIM_HTTP_FIXTURE=hostname=127.0.0.1:port`
(or a numeric IPv6 loopback socket). This routes that hostname's HTTPS port 443
to a local fixture server. Every other host and port is refused, including
redirect targets; there is no fallback to the public network. Requests keep
their original URL, Host header and TLS server name. Certificate verification,
credential policy, response limits, cancellation and retained stream parsing
use the normal runtime paths.

The fixture server must present a certificate for the original hostname.
Put its test CA in a private `KOBO_SIM_TRUST_DIR`, and use a private `TMPDIR`
with synthetic credentials and stores. Do not set `KOBO_SIM_OFFLINE`: that
separate switch starts the simulator with no network, so every request fails
the way it does on a reader without Wi-Fi. Invalid fixture configuration
also disables requests and prints a diagnostic. Release builds do not contain
the routing hook and refuse fixture-mode networking. Restart the simulator to
change the endpoint; configuration is fixed before the first TLS request.

The transport acceptance test can be run with:

```sh
cargo +1.85.1 test -p kobo-net --test fixture_endpoint
```

It runs real TLS GET, authenticated POST and retained NDJSON requests, checks
the original Host header and TLS server name, and verifies that unlisted
hosts and ports are denied. This is infrastructure for complete app fixtures;
it does not by itself prove a Lichess match or saved-session restart.

The complete Lichess fixture now uses this transport:

```sh
python3 scripts/quality/check-lichess-session-sim.py --output /tmp/lichess-session
python3 scripts/quality/check-lichess-session-sim.py --scale 170 --output /tmp/lichess-session-large
```

It creates a temporary CA, server and synthetic token, follows the visible
pairing controls, verifies the distinction between POST success and board
acknowledgement, kills and restarts the simulator with the same private store,
checks restored piece positions and completes by an agreed draw. It verifies
saved-session cleanup and resumed account polling. Output includes screenshots,
layout, request methods/paths and build fingerprints. Private keys, certificates
and token stores are removed with the temporary directory. No live account or
service is used. Python 3.9+, OpenSSL and the normal simulator dependencies are
required.

Use `--drop-start-event` with the Lichess session fixture to omit every match
notification. It verifies the app opens the matched board from its current-games
check without account polling or a second seek. The measured host recovery is
bounded to 15 seconds for the ten-second check; this is not device latency
calibration. The remainder of the match and restart checks still run.

Use `--disconnect-board` to close the retained TLS board stream mid-game and
hold its replacement open until the driver has checked the disconnected UI.
The test verifies unchanged piece positions, `--:--` clock placeholders,
blocked move submissions, restored active-side clocks, and removal of stale
reconnect guidance. It continues through process restart and game completion.
Both normal and 170% text-size routes validate rendering and touch diagnostics.

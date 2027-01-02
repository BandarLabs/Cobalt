# Developing Cobalt

How to build and test Cobalt, run the simulator, and script an app and
capture its screens.

```sh
cargo test --workspace --all-features
cargo run -p kobo-cli -- dev --builtin      # browser simulator
cargo run -p kobo-cli -- run --sim          # the real runtime, host socket
cargo run -p kobo-cli -- run --sim --app rss   # ... pointed at one application
```

`run --sim` starts the real `kobod`, runs one application against it over a
host socket and saves what it drew to `target/kobo-sim-last.raw`: 1072 × 1448
bytes of eight-bit grey, one per pixel, which `P5` PGM will open directly.
`--app` takes any shipped application by the name the launcher uses or the name
cargo uses. It is the shortest way to see what a screen really looks like
without a reader in front of you.

The simulator binds only to `127.0.0.1` and currently targets the measured Kobo
Clara BW 391 profile: 1072 × 1448 at 300 PPI, including its rotated raw touch
coordinates. It uses the same renderer, layout engine, policy, typeface and
panel refresh planner as the device, so a screen that fits in the browser fits
on the panel and the reported changed rectangle, waveform and clean-refresh
cadence cannot drift from the runtime. The inspector can compare ideal pixels
with a clearly labelled approximation of E Ink residue and outline the next
refresh region.

Network requests and terminals are real. The inspector's deterministic
scenarios exercise offline, low-battery, denied-permission, missing-secret,
timeout, full-storage and image-cache-pressure paths; it can also deliver
foreground and background lifecycle events. Its layout panel reports text,
touch-target and picture diagnostics with optional outlines over the exact
failing rectangles. Run with `KOBO_TEXT_SCALE=large` or
`KOBO_TEXT_SCALE=extra-large` to verify the 120% and 140% accessibility settings
with the same metrics used for pagination.

## Scripting the simulator and taking screenshots

Layout tests show that a button was placed, not that it can be reached or
that the screen reads well. `kobo drive` taps through an app the way a finger
does and saves screenshots to check.

```sh
cargo run -p kobo-cli -- dev 127.0.0.1:8787          # in one terminal
cargo run -p kobo-cli -- drive --script tour.kobo --shots target/shots
cargo run -p kobo-cli -- drive --step "tap Search" --step "expect Results"
```

A script is one step per line: `tap LABEL`, `tap-id ACTION`, `tap-at X,Y`,
`type TEXT`, `expect TEXT`, `expect-missing TEXT`, `wait-for TEXT`,
`wait-for-id ACTION`, `clean`, `shot NAME`, `dump`, `scenario NAME`,
`lifecycle foreground|background`, `wait MS`, `wait-idle [MS]`, and
`expect-state ENDPOINT#JSON_POINTER JSON_VALUE` to check the app's typed
state, and `notice TITLE` to raise a runtime notice the way a companion does.
`keys TEXT` types on a connected keyboard and `key NAME` presses one key of
it, such as `key escape` or `key alt+tab`. A key pressed with Alt or Command
leaves that modifier held, which is what keeps the list of open applications
up, and `release` lets go of it.
`restart` stops the app and starts it again. A scenario set before it stays
in force, because the reader the app comes back on is the same reader. A failing step
reports the line and the reason and screenshots the panel first. Add `--ideal`
to take screenshots without the panel's e-ink residue, which is what you want
when a person or a model is going to read them.

Under a colour profile (`KOBO_SIM_PROFILE=clara-colour-393`) screenshots are
in colour. Without `--ideal` they show the frame as a Kaleido 3 filter would
render it: sixteen levels per channel, colour at half the grey resolution and
reduced saturation, which is a model with its parameters in the sidecar
metadata, not a measured panel. With `--ideal` they show the renderer's own
RGB. Check an app on `clara-bw-391` as well, because that is what most readers
have and an accent changes nothing there.

Set `KOBO_SIM_SCHEME=dark` to see an app as a reader set to Dark shows it:
light text on a dark page. An app does nothing to support it. The runtime
turns the finished frame and leaves alone what would be wrong turned:
pictures, covers, QR codes, game boards and the terminal. A drawing that is
mostly paper and ink, such as a formula, turns with the text around it. The
simulator is told the scheme and holds it, where a reader set to Auto follows
the sun, so a check does not change with the hour it runs at.

`tap` resolves the label against the layout the renderer produced and then taps
the coordinate, through the panel's own touch transform and the renderer's own
hit-testing. Dispatching the action directly would have been simpler and
worthless: it passes on a screen whose only button has been laid out below the
bottom edge, which is the fault worth catching.

## Taking the same pictures on a reader

The website and the store listings use pictures of a real reader, and they go
stale with every release. `tools/device-shots.sh` takes them again: it opens
each app from the launcher, checks the binary that started is that app's, taps
through the moments in `tools/device-shots.moments` and saves one folder per
app.

```sh
cargo build -p kobo-cli --features device-write
KOBO=target/debug/kobo tools/device-shots.sh --device 192.168.1.23
KOBO=target/debug/kobo tools/device-shots.sh --device 192.168.1.23 --only lichess,sidekick
KOBO=target/debug/kobo tools/device-shots.sh --device 192.168.1.23 --step 'app try' --step 'open vault' --step 'shot look'
```

Each block in the moments file is a short session as somebody would use the
app: Preprints opens a field, a paper, and its full text; Lichess plays e4 and
waits for the reply. Taps are panel coordinates measured on a Clara BW at the
default text size, which is the one thing a label-driven simulator script
does not need. The apps that work with a computer are photographed doing real
work: `host` steps run `tools/device-shots-companions.sh`, which streams a
terminal to Paperterm and puts agents' permission requests to Sidekick
through the same hook command a coding agent runs. Run
`kobo sidekick init --device IP` and `kobo sidekick run` once before.

The reader's screen changes while this runs. A run takes about half an hour;
`kobo session --device IP --wifi-always-on on` and `--hold MINUTES` keep the
reader on Wi-Fi and awake for it. Setup no longer turns Wi-Fi always on, so turn
it off again afterwards with `--wifi-always-on off` unless the reader should stay
reachable.

For the real panel:

```sh
cargo run -p kobo-cli -- shot --device <address> --out screen.png
cargo run -p kobo-cli --features device-write -- tap --device <address> 536,900
```

`shot --device` is read-only. It opens the framebuffer for reading and never
grabs, refreshes or writes, so it is safe against a device with the stock
reader in the foreground. `tap --device` writes real evdev records to the real
touch node, so the digitiser, the transform, the multitouch decoder and the
hit-testing all run as they do under a finger. Several `MS:X,Y` steps after
the first run in one upload, timed on the device. It is behind `device-write`
and an unlock phrase, and it always lifts.

### Driving a reader with developer mode

A reader whose owner has turned on Developer mode, at the foot of Settings,
About, can be driven by an ordinary build of `kobo` with no unlock phrase. The
reader shows a mark in its status bar for as long as the mode is on.

```sh
kobo dev screen                      # what is on the panel, and where
kobo dev tap 536,724                 # a finger down and up at that point
kobo dev swipe 900,700 200,700       # a finger drawn across, 300 ms unless a time is added
kobo dev key h i enter               # keys, as a connected keyboard sends them
kobo dev awake 600                   # no sleep for ten minutes
kobo dev grab --out about.png        # a picture of the panel, as kobo shot --device saves
kobo dev record --seconds 10         # a film of the panel, as kobo record makes
```

Each goes to the reader `kobo setup` saved, or to the one named with
`--device IP` or `--reader NAME`. `kobo dev --help` explains every verb.

`screen` prints the screen's number and the app it belongs to, then a line for
each thing on it that says or does something: its kind, its rectangle as
`x,y,width,height`, the action a tap in its middle sends or a dash, and its
words. The rectangles and the points `tap` and `swipe` take are the same
pixels, the ones a `grab` saves, so the middle of a rectangle is where to tap
it. An app drawn sideways does not change them.

A finger that goes further than 5 mm, 59 pixels at 300 to the inch, is a swipe
and presses nothing. Up or left turns the page forward and down or right turns
it back, when it goes at least twice as far that way as across it. A web page
in Browse moves by as much as a finger was drawn up or down it instead. It
still turns a whole screen for one drawn across it, and for one lifted within
350 ms that went at 80 mm a second or faster.

These differ from `tap --device` above in where they enter. That one writes to
the kernel's touch node, so it also tests the digitiser's transform and the
decoder. These are handed to the running Cobalt session as the touch and key
events the decoders produce, so they test everything from the session's loop
onward and need Cobalt to be what is on the panel. The session reads the
switch for every command, so turning the mode off stops the next one, and a
reader with it off answers each with "Developer mode is off. Turn it on in
Settings, About."

That holds for `grab` and `record` too: each asks the session before it reads
the panel. `kobo shot --device` and `kobo record --device` are older than
developer mode and are not part of it. They read the panel over the saved
login with the mode on or off, as anything signed in to the reader can.

On the reader, the same commands are `kobod --dev tap 536,724` and so on, for
a script that is already signed in over SSH.

To record the simulator rather than photograph it one screen at a time:

```sh
cargo run -p kobo-cli -- drive --script drive.txt --record target/demo --fps 4
```

`--record` films the panel on its own clock while the script drives it, so it
catches the screens a script passes through as well as the ones it stops on. It
writes numbered greyscale PNGs, a `timings.txt`, a `recording.mp4` and a
`recording.gif` into the directory, which is the same shape `record --device`
produces. Frames identical to the one before them are dropped, so a script that
waits two seconds between taps is one frame there rather than eight.

**A recording is residue-free unless you ask for the residue.** This is the
opposite default to `shot`, and deliberate: a still with e-ink ghosting on it is
two screens a person can read past, while a hundred of them played in sequence
is every screen of the run at once. Pass `--ghosting` when the refreshes are
what you are recording. `--ideal` still governs the `shot` steps.

ffmpeg is required and is checked for before the script runs, because
discovering it is missing at the end of a run costs the run.

`scripts/record-apps-sim.sh` does that for every application in the Store
registry (each `cobalt-app.json`), one simulator at a time, into a dated directory under
`target/sim-recordings/`. It needs no reader:

```sh
scripts/record-apps-sim.sh                       # every catalog application
scripts/record-apps-sim.sh --apps "todo gallery" # or a few
scripts/record-apps-sim.sh --list                # what it would record, and how
```

An application is driven by its committed `drive.kobo` or `drive.txt`; one with
neither is recorded on its opening screen and named at the end, because a route
through an application is something only its author can write.

To record the real panel rather than the simulated one:

```sh
cargo run -p kobo-cli -- record --device <address> --seconds 24 --out target/run
```

`record --device` is read-only in the same way `shot --device` is. It writes
numbered greyscale PNGs and a `timings.txt`, plus a `recording.mp4` and a
`recording.gif` when ffmpeg is on the path. There the pictures are the
product and the video is a bonus, so a missing ffmpeg is a note rather than a
refusal. Every grey level is kept: the panel is greyscale and its
text is anti-aliased, so a recording that flattened the greys would look
harsher than the device and would read as a rendering bug that is not there.
What keeps it small is that e-ink barely moves, so identical frames are dropped
and only the changes are stored.

`scripts/record-apps.sh --device <address>` drives the launcher and the
bundled applications through a short tap sequence and records each one, into a dated directory under
`target/device-test/`. It is a script rather than a list of commands because
the interesting failures are the ones that appear between two runs, and
comparing runs is only possible if both were driven the same way.

Create and run a new application:

```sh
cargo build -p kobo-cli
target/debug/kobo new weather
cd weather && ../target/debug/kobo dev
```

Build every device-side program:

```sh
cargo run -p kobo-cli -- build --device
```

`rust-toolchain.toml` lists the ARM target, so rustup installs it with the
pinned compiler.

The cross-compiler the TLS stack needs is listed under
[Building from source](INSTALL.md#building-from-source); `build --device` finds it under any of its
usual names and names the package to install when there is none. Rust code is
linked by `rust-lld`, which ships with the toolchain. The resulting binaries
are statically linked and need no library installed on the reader.

For the owner-attended Clara BW Wi-Fi handoff investigation, use the
[bounded passive handoff trace](WIFI_HANDOFF_TRACE.md). It is opt-in, is not a
fix, and includes the exact build, run, wait, and retrieval procedure.

## Fuzzing the parsers

Everything the runtime reads from a stranger's server, and the wire protocol
every application speaks to it, is parsed by code in this workspace with
`unsafe` forbidden. A malformed input cannot corrupt memory, but it can still
panic, and release builds abort on panic, so a panic in any of those readers
ends the runtime and the owner waits for the watchdog. The targets under
[`fuzz/`](../fuzz/README.md) feed each reader arbitrary bytes and assert the
property its documentation claims.

```sh
cargo install cargo-fuzz
cd fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run protocol_decode -- -max_total_time=60
```

`cargo fuzz` needs nightly for the sanitizer, and the root toolchain file pins
1.85.1, so nightly is named on the command line. The Fuzz workflow runs every
target for a bounded time each night and keeps any crashing input as a run
artifact. A reader that gains a new entry point gets a target beside these.

## Keeping credentials out of commits

A key must never reach a commit. `tools/pre-commit` refuses one, and is
enabled per clone with:

```sh
git config core.hooksPath tools
```

It scans staged lines for published credential shapes (OpenAI, Anthropic,
GitHub, AWS, Google, Slack), for a PEM private key header, and for a shell
assignment of something named like a key. It reports the shape it matched and
never the match, because printing the key to a terminal or a CI log is the
thing being prevented.

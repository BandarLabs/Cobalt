# The Kobo application SDK

Write an application for a Kobo e-reader in one file, with no dependencies
outside this workspace, and run it on the panel.

Looking for the available controls and layouts? Jump to the
[UI component reference](#3-ui-component-reference).

```rust
use kobo_sdk::{ActionId, Context, KoboApp, ScreenBuilder};

#[derive(Default)]
struct Hello {
    taps: u32,
}

impl KoboApp for Hello {
    fn on_start(&mut self, context: &mut Context) {
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == kobo_sdk::action_id("tap") {
            self.taps += 1;
        }
        self.show(context);
    }
}

impl Hello {
    fn show(&self, context: &mut Context) {
        context.set_screen(
            ScreenBuilder::new("hello")
                .top_bar("Hello")
                .heading(format!("{} taps", self.taps))
                .button("tap", "Tap me")
                .build(),
        );
    }
}

fn main() {
    let _ = kobo_sdk::run("hello", Hello::default());
}
```

---

## 0. Your own application, end to end

Cobalt is tested on the Clara BW, Clara Colour, Elipsa 2E, Clara HD, Clara 2E,
Libra 2, Libra Colour, Libra H2O and Nia at the firmware in the
[device support matrix](docs/DEVICES.md#device-support-matrix). Other models
run after the owner accepts a notice listing what is untested, and developer
write tools require an exact match. Cobalt, including the SDK an application
links, is AGPL-3.0-only with no linking exception, so an application built with
it carries the same licence; it comes with no warranty. To help support another
model, start with
[Porting to another Kobo](docs/PORTING.md).

Six steps from nothing to a tile on the reader's launcher.

**1. Make the crate.** There are two starting points, and which you want
depends on where it is going.

To try something quickly, outside the workspace, install the CLI once and use
it from anywhere:

```sh
cargo install --path crates/kobo-cli
kobo new my-app && cd my-app && kobo dev
```

That writes `examples/hello` verbatim: a working application with a screen,
two buttons, a battery reading and two passing tests. It runs in the simulator
immediately. It cannot be packaged or given a launcher tile, because it is not
a workspace member. (`cargo run -p kobo-cli` only works from inside this
repository, which is why the CLI goes on your PATH for this route.)

For something you intend to put on a reader, start in `examples/` instead.
Copy the smallest application as a base:

```sh
cp -r examples/hello examples/myapp
```

Its `Cargo.toml` is the whole manifest an application needs:

```toml
[package]
name = "kobo-myapp"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
publish = false

[dependencies]
kobo-sdk = { path = "../../crates/kobo-sdk" }

[lints]
workspace = true
```

**2. Join the workspace.** Add `"examples/myapp"` to `members` in the root
`Cargo.toml`.

**3. Write it.** One `impl KoboApp`, as at the top of this file. The name you
pass to `kobo_sdk::run` is the application's identity: its store namespace, its
data directory and the name the launcher starts.

**4. See it.** Nothing here needs a device:

```sh
cargo run -p kobo-cli -- dev --builtin          # in a browser
cargo run -p kobo-cli -- run --sim --app myapp  # against the real runtime
```

The simulator uses the same layout engine, the same typeface and the same
refresh planner the panel uses. Its diagnostics panel reports content past the
fold, clipping, undersized targets and text overflow, which is where most
first-draft screens fail.

**5. Choose how it ships.** The quickstart above creates a bundled example.
Register one only when it is a platform-owned system app:

- `INSTALLED_PACKAGES` in `crates/kobo-cli/src/main.rs`, so `package` builds it.
- `ENTRIES` in `examples/launcher/src/main.rs`, so it gets a tile. The entry
  states what starting it costs the device, because a launcher that starts
  something without saying what it reaches for is asking the owner to find out
  afterwards.

For a contributed app that owners install on demand, put it under `apps/` and
follow [the Store contribution guide](docs/CONTRIBUTING_APPS.md). Register it in
`STORE_PACKAGES` and `apps/catalog.json`; do not add it to `INSTALLED_PACKAGES`
or the launcher's built-in entries.

**6. Put it on the reader.** With SSH already working, no cable and no reboot:

```sh
cargo run -p kobo-cli -- devices                     # find the address
cargo run -p kobo-cli -- deploy --device <address>
```

Without SSH, or for somebody else's device:

```sh
cargo run -p kobo-cli -- package     # writes target/KoboRoot.tgz
```

Copy that to `.kobo/KoboRoot.tgz` on the reader over USB and eject. The reader
installs it at the next boot. Everything lands in `.adds/cobalt` on the book
partition; uninstalling is deleting that folder.

Install the Rust target and an ARM hard-float C compiler (the
`gcc-arm-linux-gnueabihf` package on Debian). Set
`CC_armv7_unknown_linux_musleabihf=arm-linux-gnueabihf-gcc` when building.
That compiler builds the maintained `ring` provider; the resulting program is
still statically linked. Section 11 has the rest of the device story, section
12 has the rules the SDK will not let you break.

---

## 1. The shape of an application

An application is a process. It connects to the runtime over a Unix socket,
sends whole screens, and receives actions. It never opens the framebuffer,
never touches the input device and never opens a socket to the internet. It
cannot read a stored credential. If the owner chooses in-app setup, the app
holds only what is being typed until it hands that value to the runtime.

```
your binary ── kobo-sdk ──socket── kobod ── panel, touch, network, secrets
```

Everything an application cannot do itself, it asks for. Everything it asks for
can be refused, and a refusal is a value it must handle rather than a crash.

### Declarative, not retained

You do not mutate widgets. On every event you describe the screen you want and
hand it over:

```rust
context.set_screen(ScreenBuilder::new("results").heading("Results").build());
```

The runtime diffs it against the last one and picks an E Ink waveform from the
pixels that changed. This is not a stylistic preference. A retained tree
invites incremental mutation, incremental mutation on E Ink means many small
partial refreshes, and many small partial refreshes on this hardware means
visible ghosting.

### Portrait and landscape

Portrait is the compatibility default. An application that benefits
from a wide viewport may request landscape for its current app session:

```rust
context.set_orientation(kobo_sdk::Orientation::Landscape);
let metrics = context
    .metrics()
    .oriented(kobo_sdk::Orientation::Landscape);
```

The runtime keeps the framebuffer in its verified native mode and rotates the
rendered surface in software when a hardware backend has not been independently
validated for quarter turns. Touch coordinates are transformed through the
same mapping. On readers that report a verified physical landscape side, the
runtime follows that side; readers without orientation events use a fixed
clockwise convention. Returning to the reader or starting another application
restores the portrait default automatically.

An application that turns its page with the reader asks to be told how it is
held:

```rust
fn on_start(&mut self, context: &mut Context) {
    context.watch_orientation(true);
}

fn on_held(&mut self, context: &mut Context, orientation: Option<Orientation>) {
    if let Some(orientation) = orientation {
        context.set_orientation(orientation);
        self.show(context);
    }
}
```

The answer arrives once straight away and again each time the reader is
turned. It is `None` until the reader has reported a way up in this session,
which a reader with no sensor never does. The runtime does not guess from the
model, so an application keeps a switch of its own on offer until an answer
with an orientation in it arrives, and drops the switch after. Being told
turns nothing: the panel turns when the application asks. Lying flat is not a
way up and is never reported. The same caution about older runtimes applies as
for `listen_for_keys` in section 6.

### Actions are names

```rust
.button("search", "Search the library")
```

`"search"` is hashed into a stable [`ActionId`]. The same name always produces
the same identifier, so `on_action` can compare against `action_id("search")`
without threading indices through your state. Two different labels may share an
action; that is deliberate, and it is how a control appears in both a nav bar
and a button.

---

## 2. `KoboApp`

```rust
pub trait KoboApp {
    fn on_start(&mut self, context: &mut Context);
    fn on_action(&mut self, context: &mut Context, action: ActionId);

    fn accent(&self) -> Option<Accent> { None }
    // Defaults to on_action, for apps that have not opted into word selection.
    fn on_text_hold(&mut self, context: &mut Context, action: ActionId, hit: TextHit) {}
    // Only for a screen built with .sweep(tint): the words a held finger was
    // drawn across. The runtime washed them as the finger moved.
    fn on_text_sweep(&mut self, context: &mut Context, action: ActionId, sweep: TextSweep) {}
    fn on_resume(&mut self, context: &mut Context) {}
    // Defaults to on_background.
    fn on_suspend(&mut self, context: &mut Context) {}
    fn can_suspend(&self) -> bool { true }
    fn on_scheduled_wake(&mut self, context: &mut Context) {}
    fn on_exit(&mut self, context: &mut Context) {}
    fn on_device_result(&mut self, cx: &mut Context, request: DeviceRequest, result: DeviceResult) {}
    fn on_cover_change(&mut self, context: &mut Context, magnet_present: bool) {}
    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {}
    fn on_key(&mut self, context: &mut Context, press: KeyPress) {}
    fn on_held(&mut self, context: &mut Context, orientation: Option<Orientation>) {}
    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {}
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {}
    // These default to forwarding the result to on_store. Override to route failures by key.
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {}
    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {}
    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {}
    fn on_shell_event(&mut self, context: &mut Context, event: ShellEvent) {}
    fn on_background(&mut self, context: &mut Context) {}
    fn on_foreground(&mut self, context: &mut Context) {}
}
```

Only the first two are required. Event callbacks receive a `&mut Context` to
request effects. `can_suspend` only reports whether required state is durable;
it cannot start work.

On protocol 21, use `hold(action).sweep(tint)` to let a reader hold a word
and drag across the page. A single word comes back through `on_text_hold`,
as does a tap on a saved highlight. To let the reader adjust either end,
give the selected text link, its popover anchor and the screen's hold the
same action. A handle drag returns the new range through `on_text_sweep`,
even when the reader shrinks it to one word.

`fn main` is `kobo_sdk::run("name", app)`, which reads the socket path from
`KOBO_SOCKET`. Use `run_on` to name a socket yourself.

---

## 3. UI component reference

Apps build screens from the components below through `ScreenBuilder`. The
builder is a chain: every method that adds or configures UI returns `Self`.
This is the app-facing UI vocabulary; apps do not draw arbitrary pixels or
instantiate renderer-internal `Node` variants directly.

The [component gallery](examples/gallery/README.md) shows these primitives on
the actual E Ink renderer and is the quickest visual reference.

### Screen structure and overlays

| Method | What it is |
|---|---|
| `top_bar(title)` | The fixed bar at the top. Back is added by the runtime. |
| `top_bar_action(name, label)` | One trailing control in the top bar. |
| `top_bar_glyph(name, label, glyph)` | A trailing top-bar control drawn with a built-in glyph. |
| `accent(accent)` | This screen's colour on a colour reader, one of a closed set. Usually set once with `KoboApp::accent` instead. |
| `without_accent()` | Keeps this screen's bar on paper although the application has an accent: for a reader's page, a photograph, a letter. |
| `owns_back(bool)` | Ask for Back as an action before it leaves the app. |
| `nav_bar(selected, [(name, label), ...])` | The pinned bottom bar of *destinations*. At least two. |
| `action_bar([(name, label), ...])` | The same slot, carrying *verbs* instead. At most three. |
| `action_bar_marked([(name, label, glyph), ...])` | The same, with an optional mark drawn above each word. |
| `nav_bar_marked(selected, [(name, label, glyph), ...])` | A nav bar whose destinations keep a mark above the word. |
| `bottom_action(name, label)` | One pinned full-width control in the bottom band. |
| `bottom_action_marked(name, label, glyph)` | One pinned control with its mark beside the word. |
| `top_bar_overflow(name, open, [(name, label), ...])` | Three dots that open a menu when `open`, and close on a tap anywhere else. |
| `popover(anchor, build)` | An anchored overlay that dismisses when the reader taps outside it. |
| `modal(title, build)` | A centred overlay that remains until one of its controls answers it. |
| `dialog(title, dismiss, build)` | Protocol 18. A modal whose own button named `dismiss` (a Close, a Done, a Cancel) is its way out, so its frame carries no second cross. `confirm` is one. |
| `page_turns(previous, next)` | Tap the left of the page to go back, the rest to go on. A finger drawn left or up goes on too, and right or down back. |
| `page_position(page, total)` | A footer line saying where in the list this is. |
| `page_rail(page, total)` | A passive page rail in the right margin, with a zero-based `page`. Needs `page_turns`. |
| `reading_menu(name)` | Adds a middle page-turn zone for a reader's controls. |
| `hold(name)` | Sends an action when the content area is held. |
| `tabs(selected, [(name, label), ...])` | A row of tabs over one region of the screen. |

### Text and document content

| Method | What it is |
|---|---|
| `heading(text)` | One line of display type. |
| `heading_at_level(level, text)` | A heading in a book or document hierarchy. |
| `text(text)` | A paragraph. Wraps by measured glyph width and Unicode line-break rules. |
| `text_linking(text, links)` | A paragraph with tappable byte ranges. |
| `rich_text(text, spans, presentation)` | Publisher-styled prose with semantic spans and paragraph presentation. From protocol 18 a `ParagraphPresentation` can stand every line in from the start edge (`start_indent_em`) and set the paragraph's first letter down into two to four lines (`initial_lines`). |
| `rich_text_linking(...)` | Rich text with tappable inline destinations. |
| `selectable_rich_text_linking(...)` | Rich text whose words can be resolved when held. |
| `with_formulae(formulae)` | Adds prepared inline formula pictures to the rich-text paragraph just added. |
| `secondary(text)` | Muted metadata such as an author, date, size or status. |
| `section(title)` / `section_with_value(title, value)` | A labelled group, optionally with a count or total. |
| `section_link(name, label)` | A small trailing destination, such as "View all", on the most recent section. |
| `facts([(label, value), ...])` | Labelled values with one shared, measured label column. |
| `quote(depth, text)` / `byline(depth, text)` | Thread body text and its smaller, muted author line. |
| `command(text)` | Something the owner types on a computer. Protocol 17 sets it in the fixed-pitch face on a grey panel the width of the column and wraps it only at its spaces; an earlier runtime draws it as a quotation. |
| `folding_byline(...)` | A tappable byline that represents a collapsed reply subtree. |
| `table(rows, weights)` | Tabular document content with columns measured across all rows. |
| `picture(picture, max_height_mm)` | A framed picture fitted to a physical height. |
| `unframed_picture(picture, max_height_mm)` | The same without a border, for formulas and in-flow document art. |
| `full_bleed_picture(picture, max_height_mm)` | A picture that is the whole page, measured against the panel rather than the margins. |

### Actions and input

| Method | What it is |
|---|---|
| `button(name, label)` | A text action with a fine underline and a full-width tap target. |
| `primary_button(name, label)` | The single filled, primary action on a screen. |
| `buttons([(name, label), ...])` | Two or three secondary actions on one line. |
| `disabled_button(name, label)` | A muted label without an underline. It absorbs taps without triggering an action. |
| `button_with_state(name, label, state)` | A button with explicit semantic enabled state. |
| `field(name, value, placeholder)` | A tappable field showing its current value; the app routes it to a keyboard screen. |
| `field_clear(name)` | Adds a clear control to the field just declared when it has a value. |
| `field_label(label)` / `field_hint(hint)` / `field_error(error)` | Protocol 16. A name on one line above the field just declared, and a hint on up to two lines under it, with the error drawn in the hint's place. |
| `field_kind(kind)` | Protocol 16. `Text`, `Secret`, `Number` or `Address`. A secret is drawn as one dot per character. |
| `toggle(name, label, summary, on)` | Protocol 16. A setting drawn as a row with a switch; the whole row is the target and the app applies the change on the tap. One row high. |
| `toggle_with_state(name, label, summary, on, state)` | The same, for a setting that may not be able to change right now. |
| `option_list(prompt, page, previous, next, [(name, label, summary), ...])` | Protocol 16. One answer from a long list, a page of rows at a time with its own pager. `options_per_page(metrics, summaries)` says how many rows a page holds. |
| `segmented(selected, [(name, label), ...])` | Two to five values of one setting side by side, the current one filled. Each value is its own action. Falls back to wrapping chips when a label will not fit its share. |
| `chips([(name, label, selected), ...])` | Wrapping filters, tags or recent searches with selected state. |
| `picker(name, label, open, selected, [(name, label), ...])` | A filter or sort chip showing the current value, with the other values in a menu hung from it while `open`. |
| `choose(prompt, [(name, label), ...])` | A question with tappable answers. |
| `chosen(index)` | Marks which answer of the preceding `choose` or `option_list` is already given. |
| `or_type(name, placeholder)` | A freeform row on the end of a `choose`. |
| `stepper(label, less, less_glyph, more, more_glyph)` | A setting that moves one notch at a time. |
| `stepper_ends(less, more)` / `stepper_track(percent)` | Configures enabled ends and the optional position track of the preceding stepper. |
| `keyboard(&keyboard, submit)` | Keys drawn by the app itself, pinned under the thumbs, for a terminal or keypad that needs every key. |
| `text_entry(&entry, prompt, submit)` | Asks the runtime's keyboard for an open `TextEntry`; draws the prompt under it. `text_entry_with_hint` adds one line of guidance. `secret_entry` is the same for an entry made with `TextEntry::saved_as`. |
| `typed(&keyboard, placeholder)` | The text accumulated by a keyboard, or its placeholder. |

### Collections, grids and media

| Method | What it is |
|---|---|
| `rows([(name, title, summary, glyph), ...])` | A list. Title, one line of detail, an icon. |
| `checklist([(name, title, summary, done), ...])` | The same list, where a finished row is struck through. |
| `rows_with_menu([(name, title, summary, glyph, menu), ...])` | The same list, where each row carries an overflow mark naming an action of its own. |
| `rows_with_trailing([(name, title, summary, lead, value), ...])` | Rows with a short score, date, size or count at the trailing edge. |
| `checked_rows([(name, title, summary, lead, state), ...])` | Protocol 16. Rows that can be ticked: `Checked`, `Unchecked` or `Mixed`, drawn as a box in place of the lead. |
| `selection_bar(count, [(name, label), ...])` | Protocol 16. How many rows are ticked and up to three verbs for all of them, one bar high. |
| `row_button(row, name, label)` / `row_badge(row, count)` | Protocol 16. A small button, or a count of fixed width, against the trailing edge of a row in the list just added. |
| `row_menu(row, name)` | Gives one row of the list just added the overflow mark of `rows_with_menu`. |
| `row_overflow(anchor, open, [(name, label, glyph), ...])` | The menu behind that mark. |
| `paged_list(page, items)` | A pre-paged list of plain strings. |
| `tiles([(name, label, glyph), ...])` | A grid of square destinations. |
| `apps([metadata, ...])` | Launcher tiles from `AppMetadata`, with picture-to-glyph fallback. |
| `grid(columns, square, cells)` | A general grid of labelled buttons, optionally square. |
| `board(columns, cells)` | A square board whose filled cells are large built-in marks. |
| `controls(columns, [(name, label, glyph), ...])` | Compact glyph-and-label controls for universally understood actions. |
| `picture_tiles(shape, [...])` | A grid of tiles that each carry a picture, falling back to a glyph. |
| `tile_grid(shape, \|tile\| ...)` | Configurable tiles with subtitles, badges, pictures and semantic state. |
| `hero(picture, mm, title, ...)` | A picture beside a column of title, metadata and facts. |

### Feedback, loading and states

| Method | What it is |
|---|---|
| `banner(level, text)` | `Info` or `Attention`, and from protocol 16 `Success` or `Error`, which carry a mark ahead of the words. Pick the level by meaning; see *Banners: which level, and where the retry goes*. |
| `problem_banner_with(&problem, retry, sign_in)` | A task failure from `kobo_sdk::failure` at its own level, carrying Join Wi-Fi, Sign in or Try again as its action. |
| `banner_action(name, label)` | Protocol 16. The one action a banner may carry. From protocol 18 it sits at the end of the words when they fit in two lines beside it, and on a line of its own under them otherwise. |
| `steps(current, total, labels)` | Protocol 16. "Step 2 of 4" and a mark per step, on one line. |
| `code(payload, caption)` | Protocol 16. Text drawn by the runtime as a QR code, up to `MAX_CODE_BYTES` (213) bytes, in a square up to 50 mm wide. |
| `progress(percent)` | A determinate bar. |
| `activity(label, progress)` | Work in flight, indeterminate with `None` or coarse determinate progress with `Some(percent)`. |
| `cancellable(name, label)` | Adds a cancel control to the preceding activity. |
| `skeleton(lines)` | Placeholder lines, occupying where content will land. |
| `splash(glyph, title, summary)` | A mark, a title and a sentence, centred in the room that is left. |
| `empty_state(message)` | A standard empty result with a useful default title. |
| `offline_state(message)` | A standard offline presentation; chain a retry button when useful. |
| `permission_denied_state(message)` | A standard denied-capability presentation. |
| `error_state(message)` | A standard recoverable-error presentation. |
| `failure_state(failure, retry)` | Maps a task failure to a standard state and the valid recovery actions. |
| `confirmation(title, message, primary, secondary)` | A whole-screen confirmation with two `DialogAction`s. |
| `confirm(title, question, confirm, cancel)` | A modal confirmation with standard primary and cancel controls. |
| `transfer(label, received, total)` | Byte transfer progress, determinate only when a total is known. |
| `transfer_failed(...)` / `transfer_retry(...)` | A transfer that stopped, and the way back into it. |

### Layout and specialised surfaces

| Method | What it is |
|---|---|
| `divider()` / `spacer(space)` | A rule and semantic space from the design scale. |
| `fill()` | Pushes everything after it to the foot of the panel. |
| `band(align, [slot, ...])` | Up to three blocks side by side, stacking automatically when too narrow. |
| `compose(build)` | Reuses a function that builds a group of components without breaking the chain. |
| `section_rows(title, value, rows)` | A section, optional trailing value and its rows in one call. |
| `terminal(rows, cursor)` | A fixed character grid with an optional block caret. |
| `terminal_keys(&keys)` | Terminal keys that send bytes immediately, including control and cursor keys. |
| `text_scale(scale)` / `reading(reading)` / `reading_font(font)` | Reader-only typography configuration; ordinary app UI follows the user's scale. |
| `build_checked()` | Builds only when screen diagnostics contain no errors. |

There is no free-form drawing, no colour of your own, no font choice and no
pixel positioning. Every size comes from the panel's *physical* dimensions, so a
control that is comfortable under a thumb on a six inch panel is comfortable on
a ten inch one, and a line of text holds roughly the same number of words on
both. A larger reader is held further away, so the runtime draws the whole
interface a little over life size on one: six per cent on a seven inch panel,
a quarter on a ten inch one, nothing on six inches. It does this through the
density it hands the application in `context.metrics()`, so measure with those
metrics rather than with a figure from a specification sheet.

Wrapping uses the installed face's measured glyph advances, Unicode line-break
opportunities and grapheme boundaries. It does not estimate from character
count, split a combining sequence, or assume spaces are the only place a line
can break. Set `KOBO_TEXT_SCALE=large` or
`KOBO_TEXT_SCALE=extra-large` to run the simulator and runtime at 120% or 140%.
The selected scale is part of the runtime handshake, so application pagination
and device rendering use the same metrics.

### Icons

`Glyph` is a closed set. `Glyph::ALL` is the whole of it and is what the
gallery and the vector tests enumerate, so a glyph that is added without being
drawn fails a test rather than shipping as an empty box.

They are geometry, not bitmaps: authored in a 1000 unit box and rasterised
with coverage antialiasing at whatever size the layout asks for, so they are
crisp at every density. Applications cannot supply their own paths: arbitrary
path data is untrusted input to a rasteriser, and an application must not be
able to draw something indistinguishable from a system control.

The artwork is [Tabler Icons](https://tabler.io/icons), which is MIT, converted
once into checked-in Rust at `crates/kobo-ui/src/vector/tabler.rs`. Nothing at
build time or run time reads an SVG or reaches the network, so the workspace
keeps its no-dependency rule. It is a published set because forty
hand-drawn ones are forty separate judgements
about how round a corner runs and how long a tail is, and a set drawn that way
looks like a set only from across the room.

Adding one is two lines and a command. Name the `Glyph`, put it in `Glyph::ALL`,
add a row to `tools/icon-import/icons.txt` naming any of the five thousand
icons in the upstream set, and run `scripts/import-icons.sh`. The lookup the
importer generates is exhaustive, so a `Glyph` with no row in that file does
not compile. Then draw it in the gallery, or the conformance test fails. Judge
the result by eye rather than by test:

```
cargo test -p kobo-ui contact_sheet -- --ignored --nocapture
```

draws every glyph onto one sheet and says where it put it. The wire tag for a
glyph is one byte, so the set can hold 256 and no more, which is why it
is curated.

Three places take one: `rows` and `tiles`, where the icon leads a title, and
`controls`, where it replaces one. There is no way to put a glyph
on `button`. A full-width button already has room to say what it does.

A `controls` button draws the picture and nothing else. Setting both is the
worst of the two, because an icon that has to be checked against a word
underneath it is slower to read than either on its own.

That is a high bar, so reach for `controls` only when the picture is
universal. Play, pause and skip are drawn the same way on every device anyone
has used. "Create another" has no such picture, and a shape invented for it is
a shape nobody can read.

It also means the glyph has to carry everything the word did. An arrow says
"back" but cannot say how far, which is why the skip glyphs are `Rewind30` and
`Forward30` with the numeral drawn inside the arc rather than a plain arrow
next to the words "30 sec". If you cannot draw the whole meaning, use a label.

The label is still given and still carried on the wire. It is the action's
name and the only thing a reader could be told out loud; it is simply not set
on the panel. Anything that must be *read* belongs somewhere that is read: the
audiobook player moved "Loading…" off its play button and onto the position
line above it, which was going to change anyway.

### How a screen is composed

The vocabulary above is small, and a small vocabulary only reads
as a product if it is spent the same way every time. These are the rules the
shipped applications follow. Some of them the renderer now enforces as
diagnostics; the rest are here because a screen that breaks them looks wrong
without anybody being able to say why.

**One screen has one heading.** A second heading is a second screen that has
not been separated yet. Below it, at most one `primary_button`, the thing the
reader came here to do, and at most one region of supporting detail. If two
actions are equally important, neither is primary and both are ordinary
buttons.

**Space is the runtime's.** There is no margin or padding to set, and a
`spacer` is for the rare gap the content itself calls for. On protocol 17 the
runtime leaves three millimetres under the top bar, four above a heading that
follows other content, and two above the first button after anything that is
not a button; everything else stays one millimetre apart. A screen that would
not fit with that room is laid out again without it before a line is lost, and
a screen built round a board, a grid of squares or a terminal never gets it,
because a board is sized to every millimetre it is given. Protocol 17 also sets
headings a step smaller (4.6 mm and 3.8 mm) and a `secondary` line a step
larger (2.7 mm), so an instruction set in one reads as a sentence rather than a
footnote. Screens from applications built against an earlier protocol keep the
type and spacing they were measured in.

Protocol 18 sets emphasis in prose in the reading face's own italic, where the
face has one (the bundled Literata does), instead of leaning the upright
letters. An italic is narrower than the leaned roman, so an application built
against an earlier protocol keeps the leaned emphasis its lines were fitted to.

**Two secondary actions go side by side, not stacked.** Use `buttons`. Stacked,
each one takes the full width of the panel to say a single word and the bottom
of the screen reads as a form. `buttons` is `band` underneath, so a narrow
panel still stacks them by itself rather than squeezing three words into a
third of a screen each. Past three, it is a menu: use `row_overflow`.

**Chrome belongs to the runtime.** The top bar carries the title, Back and at
most two trailing controls; anything further goes behind
`top_bar_overflow`. The bottom slot carries **destinations or verbs, never
both**: `nav_bar` answers "where am I", `action_bar` answers "what can I do
here", and a bar that mixes them leaves a reader unable to predict what a tap
costs. That conflation is why `nav_bar(None, …)` used to be written; it is a
warning now, and `action_bar` is the answer.

**A keyboard belongs at the foot of the panel.** `keyboard` puts a `fill` in
front of itself, so the keys are under the thumbs wherever they were added and
whatever is above them. Reach for `fill` directly for anything else that has to
sit on the bottom edge with content above it; it only ever pushes down, so a
screen that is already full is laid out exactly as it was.

**A bar entry keeps its word.** `action_bar_marked` and `bottom_action_marked`
draw the mark above or beside the label, never instead of it. A bar slot is a
third of the panel wide, so "Return to Kobo reader" set across one is a
sentence where a chevron or a house would do; but this band is often the only
way off a screen, which makes it the last place to make somebody guess. The
top bar is the one place a mark does replace the word, because it has no room
for both.

**A screen has exactly one bottom band.** `nav_bar`, `action_bar` and
`bottom_action` all claim it, and the last one called silently wins. A screen
that both navigates and acts is a screen that wants to be two: put the verbs
on the pushed screen, which has `owns_back(true)` and no destinations to
carry. Calling two of them is reported as a layout warning rather than
swallowed.

**A state screen is a splash, not a heading.** `empty_state`, `offline_state`,
`permission_denied_state` and `error_state` all set a mark, a title and a
sentence centred in the content area, because six words ranged left at the top
of a 1448-pixel panel read as a page that failed to load. The splash stops
short of whatever is chained after it, so a recovery `button` still lands
underneath. Reach for `splash` directly when the default title is not the
sentence you want.

**Three type levels per screen.** Display, body, caption. A fourth is
invariably a heading being used for emphasis, which is what a section is for.

**No screen uses more than four of the five inks.** The tones are ink, muted,
surface, hairline and inverted. Using all five on one panel means two of them
are separated by less contrast than E Ink resolves, and the distinction the
fifth was carrying is simply not visible.

**Group before you separate.** A `section` is almost always the right answer
where a `spacer` and a `divider` were reached for; a run of spacers is the
clearest possible evidence that a labelled group was missing.

**Never break a section header from its first row.** `paginate_rows_in_sections`
exists for this. A header alone at the foot of a page with its contents
overleaf is the most common way a paginated layout reads as broken, and on a
panel that takes a second to turn, the reader has a whole second to look at it.

**One way out.** The runtime's Back plus `owns_back` is already the way back.
A screen that also offers "Back to the results" has three controls
meaning one thing and no way for the reader to tell which is which.

### Choosing a control for a setting

One kind of choice, one control, in every app, so an owner reads the shape
before the words:

- **`toggle`** for something on or off that applies on the tap. Its summary
  says what is true now ("Wakes when the cover opens"), not what a tap will do.
  A choice that waits for a Start or Save button is not a toggle.
- **`segmented`** for two to five short values of one setting, all worth seeing
  at once: a difficulty, a side, a clock.
- **`option_list`** plus `chosen` when the list is long, pages, or each answer
  needs a sentence. **`choose`** plus `chosen` for a short question on a screen
  of its own.
- **`chips`** only for filters, tags and suggestions, where several can be on
  at once or none. A lone chip used as a switch reads as a tag.
- **A button that cycles** only where the order is the meaning, such as a sweep
  round the edges of a panel. Otherwise an overshoot means going all the way
  round again.

Where a switch cannot go, in a bar or a menu, a two-state label names what the
tap does: "Turn light off", "Show mistakes". "Light: on" reads as an order as
easily as a report.

### Banners: which level, and where the retry goes

A banner's level says what happened, so an owner can tell a save from a
failure before reading a word:

- **`Success`**: something the owner asked for finished. Saved, sent, signed in.
- **`Error`**: something failed and the owner has to act. A refused key, a write
  that did not happen, a file that could not be opened.
- **`Attention`**: something that may come right by itself, or by walking back
  into Wi-Fi. Offline, a server not answering, a write that is tried again.
- **`Info`**: neutral news and nudges. "Last page.", "3 new questions."

Carry the level with the notice, rather than keeping one string drawn at one
level. For a task's failure use `Problem::level`, which `problem_banner` and
`problem_banner_with` already do.

**The retry sits on the banner it answers.** `banner_action(name, label)` puts
it on a line under the words; a loose button further down, a bottom action, a
glyph in the top bar or a row in a menu makes the owner find the fix somewhere
the reason is not. Then drop the other control, since the banner now carries it.
Use one label per job: "Try again" for something fetched, "Retry saving" for
something written. The action line costs a line of the page, so a list under
the banner pages with `paginate_rows_below_banner` or the `_under` helpers (see
*Clamped labels*).

A connect screen follows the same order: the banner first, under the top bar;
then what to run and the `command`; then `primary_button("check-again", "Check
again")` directly under the command. Once a check has found nothing, Check
again is that banner's action instead. A screen that waits for something pushed
from a computer is a `splash`, `section("On your computer")`, the `command`, and
its Check button directly under it.

### The words

The type is set for you. The words are not, and they are most of what a screen
communicates.

**Buttons take verbs.** "Read", "Download", "Retry". A button labelled with a
noun is a label with a border around it.

**Never two controls with the same word on one screen.** The shelf used to
carry "Back" in the page-turn band meaning *previous page* and "Back" in the
nav bar meaning *leave the shelf*.

**A refusal names the cause and the remedy.** "No network" is a symptom;
"Wi-Fi is off, turn it on from the top bar" is an answer. `offline_state`,
`permission_denied_state` and `error_state` exist so the shape is consistent;
the sentence inside is still yours.

**Never invent a number.** If the source does not supply a total, the transfer
shows bytes received and no percentage. If it does not supply a date, there is
no date. A fabricated fact is the one failure a reader cannot detect and the
one this SDK will not help you with.

**Dates are said, not logged.** "Updated 2026-11-06 08:13" is a log line.
`when::spoken(moment, now)` writes a moment the way the reader would say it,
against their own clock: "Today, 08:13", "Yesterday", "3 Nov", "3 Nov 2025".
`when::day(date, now)` does the same for a date with no time, such as a due
date: "Today", "Yesterday", "3 Nov", "3 Nov 2025".
`when::stamp_millis` reads the ISO 8601 stamps services send, so a stamp from a
feed can be handed straight over.

**State is a field, not a suffix.** `TileState::Held`, not `format!("{title}
(kept)")`. See the next section, which is the same argument at the renderer's
level.

### State is carried, never drawn into a label

A finished row, a chosen answer and a reply's depth are all *state*: the
application says what is true and the renderer decides what it looks like.
There is no way to ask for a line through text, a tick beside a label or an
indent, and that is deliberate. An application that marks its own choice with
a character picks one the installed face may not have, and gets an empty box on
the panel. In debug builds `set_screen` refuses a screen carrying a character
the face cannot draw, so an application's own tests fail rather than the panel.

A disabled button is state as well. Use `disabled_button` or
`button_with_state`; the renderer dims the label and removes its underline. The
layout engine returns no action for it. It still consumes the tap that lands on
it, so a greyed-out control on a paginated screen cannot turn the page instead
of doing nothing.

### Navigation, confirmations and standard states

Applications still own their destinations, but they no longer need to
hand-roll a fallible `Vec` stack:

```rust
#[derive(Clone, Debug, Eq, PartialEq)]
enum Route { Home, Details(u32), ConfirmDelete(u32) }

let mut nav = kobo_sdk::Navigator::new(Route::Home);
nav.push(Route::Details(42));
nav.replace(Route::ConfirmDelete(42));
assert!(nav.back());
```

The root can never be popped and `current()` always returns a route.

To make the runtime's Back control drive that stack, ask for first refusal on
it. Pass `can_go_back()` and the behaviour follows the stack for free. Deep
screens pop, the root leaves the application:

```rust
ScreenBuilder::new("book")
    .top_bar(title)
    .owns_back(nav.can_go_back())
    .build()
```

```rust
fn on_action(&mut self, context: &mut Context, action: ActionId) {
    if action == ActionId::BACK {
        // Only ever delivered on a screen that asked for it.
        self.nav.back();
        self.show(context);
        return;
    }
    // ...
}
```

**This is first refusal, not ownership.** The Back control is still the
runtime's, still drawn by the runtime, and still leads out of the application
in the end. An application that claims it and then draws nothing in answer is
left behind and the launcher appears anyway, after about two seconds. There is
no way to hold the reader, which is the whole reason the affordance is
trustworthy enough to be the way out of anything.

Without this, Back always went straight to the launcher, so a reader who
tapped out of a book landed at home instead of the shelf, and reopening the
application showed the book again, because its retained screen had never
changed.

Confirmations are whole screens, not floating desktop windows:

```rust
ScreenBuilder::new("delete-note")
    .confirmation(
        "Delete this note?",
        "This cannot be undone.",
        kobo_sdk::DialogAction::new("delete", "Delete"),
        kobo_sdk::DialogAction::new("cancel", "Cancel"),
    )
    .build()
```

For catalogue entries, declare one compile-time `AppMetadata` value. Its
`AppIcon` may be a built-in vector glyph or a prepared square picture with a
glyph fallback, so a missing or evicted bitmap never leaves a blank tile.

```rust
const APP: kobo_sdk::AppMetadata = kobo_sdk::AppMetadata::new(
    "notes",
    "Notes",
    "Write without distraction.",
    kobo_sdk::AppIcon::glyph(kobo_sdk::Glyph::Note),
);

let launcher = ScreenBuilder::new("apps").apps([APP]).build();
```

### Threaded replies

```rust
for (depth, paragraph) in &page {
    screen = screen.quote(*depth, paragraph);
}
```

`quote` sets a paragraph in by one step per level, up to `MAX_QUOTE_DEPTH`,
with a rule down the gutter. Paginate the same shape with
`context.paginate_quoted(&paragraphs, nav_bar)`. An indented paragraph is
narrower, wraps to more lines and eats more of the page, so a thread paginated
flat and drawn indented loses the bottom of nearly every page.

### Clamped labels

`context.clamped_row(text, lines, nav_bar)` measures against the real installed
face and ellipsises, so a row is never taller than you allowed for.
`one_line_row(text, nav_bar)` is the same thing with `lines` of 1.

One line gives a list of uniform rows and is right for labels you wrote
yourself. For text written elsewhere (a headline, a subject line, a filename)
use two: one line ellipsises most real headlines mid-sentence, and
`paginate_rows` measures every row separately, so rows of different heights
cost nothing but the ragged edge.

Measure with the call that matches the row you draw. A row built with
`rows_with_trailing` gives up text width to the value at its trailing edge, so
the full-width helpers measure it at a width it will never have: `clamped_row`
lets a two-line title spill onto a third, and `paginate_rows` packs one row too
many and the last one is drawn under the bottom bar. The trailing-aware pair is
`clamped_row_beside(text, trailing, lines, nav_bar)` and
`paginate_rows_with_trailing(&[(title, summary, trailing), …], nav_bar)`. A row
built with `rows_with_menu` gives up a whole touch target to the mark, whatever
its title says, and its pair is `one_line_row_with_menu(text, nav_bar)` and
`paginate_rows_with_menu(&[(title, summary), …], nav_bar)`.

A screen whose list sits under more than a notice, such as tabs, a heading or a
pending count that is there only sometimes, measures against what it is about to
draw rather than against a list of things to subtract:
`paginate_rows_under(rows, nav_bar, position, &prefix)`, and
`paginate_rows_with_menu_under(…)` for rows carrying an overflow mark. Both take
the built screen that precedes the list and reserve exactly its measured height.
Build that prefix with the same function the screen itself uses, and leave the
list and the page-position strip out of it.

A banner is taller than its words when it carries a mark or an action: a
banner sets a mark ahead of the words, so they wrap narrower, and
`banner_action` either sits at the end of the words or adds a line under
them, depending on what its label says. Describe it with a `BannerShape` and
page with `paginate_rows_below_banner(rows, nav_bar,
Some(BannerShape::new(level, &text).with_labelled_action(label)))`, or
`paginate_rows_with_menu_below_banner(…)` for rows with a mark. For a task's
failure, `problem.banner_shape(sign_in)` is the shape `problem_banner_with`
draws. The older `paginate_rows_below_notice(rows, nav_bar, Some(text))`
measures a plain banner with no action, as it always has.

A `row_button` or a `row_badge` keeps a column of its own at the row's edge,
beside the mark and any trailing value. Describe each row's edge the way the row
is built, `RowEdge::new().with_menu().with_badge()` or
`RowEdge::new().with_button("Install")`, and measure with
`clamped_row_with_edge(text, lines, nav_bar, edge)` and
`paginate_rows_with_edges_below_banner(&[(title, summary, edge), …], nav_bar,
banner)`, or `paginate_rows_with_edges_under(…, &prefix)`. A badge is the same
width whatever count it shows, so a row's edge does not change when the count
does.

Two other things a page's measure has to be told, because both cost whole rows
rather than a few pixels:

- **Where the page position goes.** A screen that pages gets a strip under the
  list for "3 of 10", and the layout engine reserves it before it places
  anything. It reserves nothing when there is nothing to draw there, so a
  screen that has already said which page it is on in its top bar wants
  `paginate_rows_with_trailing_at(rows, nav_bar, Position::Elsewhere)` and gets
  the row that strip was holding. The default is `Position::AtTheFoot`.
- **What the rows lead with.** The lead column is as wide as what sits in it,
  and a rank is narrower than a mark. A ranked list measured as a marked one
  hands every title less width than it is drawn with, wraps headlines that
  would have fitted, and comes back short:
  `paginate_ranked_rows_with_trailing(rows, nav_bar, highest, position)`, where
  `highest` is the largest rank the list will show.

### A second thing to do to a row

A row has one obvious verb: open it. Everything else a reader might want to do
to the thing it names (stop following it, forget it, rename it) has nowhere
to live on a panel with no long press worth relying on and no room for a second
button beside every entry.

`rows_with_menu` puts a vertical three dot mark against the right edge of each
row, naming an action of its own. It is hit-tested ahead of the row, so a tap
on the dots is never also a tap on the row, and it is inverted on its own while
it is held rather than lighting the whole row. An empty menu name means no mark
on that row.

`row_overflow(anchor, open, items)` hangs the menu off the mark, and is the
same shape as `top_bar_overflow`: what is open is the application's state, not
something the builder remembers. Two things to get right:

- Pass `open` as false when the row is not on the page being drawn. A popover
  anchored to a control that is not on the panel has nothing to point at.
- A tap beside a popover arrives as `ActionId::BACK`. On a screen that would
  otherwise let the runtime take Back, claim it with `owns_back(true)`
  while the menu is open, or putting the menu away closes the application.

Feeds is the worked example: the mark on a feed offers to stop following it,
which used to mean opening the feed first and fetching a feed you had already
decided you did not want.

### What stands at the head of a row

The fourth element of a `rows` tuple is anything that converts into a
`RowLead`: a `Glyph` for an icon, or a `u16` for a position.

An icon makes a row findable without reading it, which is the point of the
well. But an icon that is the same on every row has spent a whole touch
target's width saying nothing. A list of stories does not need a newspaper
beside each entry to explain that it is a list of stories. Where the entries
are ordered, pass the position instead:

```rust
screen.rows(stories.iter().enumerate().map(|(index, story)| (
    format!("story-{index}"),
    context.clamped_row(&story.title, 2, true),
    story.summary.clone(),
    u16::try_from(index + 1).unwrap_or(u16::MAX),
)))
```

Numbers are set in the same square an icon would have occupied, so a list that
numbers some rows and illustrates others still lines up down its left edge.

### Pictures

`kobo-image` decodes JPEG and PNG on the host and on the device. Decode applies
JPEG EXIF orientation and composites transparent PNG pixels onto the panel's
white paper rather than black. `prepare(width, height, mode)` makes the crop
policy explicit: `FitMode::Contain`, `ContainEnlarging`, or centre-cropped
`Cover`. Every allocation is checked against the decoded-pixel limit before it
is made. `dither(PANEL_GREYS)` then reduces the result to the sixteen greys the
panel resolves using two scanline error buffers rather than another full-image
allocation.

Pass the prepared pixels to `context.put_picture`. The SDK sends small images
inline and automatically streams large or full-panel images in bounded chunks.
The runtime publishes a picture to the cache only after the final complete,
ordered chunk commits, so a partially transferred photograph can never flash
onto the panel. The application API is the same at either size.

### Colour

The Clara Colour and the Libra Colour have a Kaleido 3 panel: sixteen greys
under a printed colour filter, 4096 colours, and colour at half the resolution
of the greys. Everything Cobalt draws was designed in grey first, and on these
readers a few of its roles are painted in colour on top of exactly the same
layout. Nothing moves, so a page an application paginated for a Clara BW is the
same page on a Clara Colour.

An application never names a colour value. It names an **accent**, one of a
closed set, usually once for the whole application:

```rust
impl KoboApp for Hn {
    fn accent(&self) -> Option<Accent> {
        Some(Accent::Orange)
    }
    // ...
}
```

The set is `Cobalt`, `Red`, `Orange`, `Amber`, `Green`, `Teal`, `Blue`,
`Purple` and `Brown`. Each accent has a *tint* for dark marks and a *strong*
shade for white labels. Both pairs have at least 7:1 contrast in the
renderer. A lighter *wash* carries longer passages. On a colour reader
the accent applies to several parts of a screen.

- The rule under the top bar, large tile icons and the opening screen's
  icon use the strong shade. The bar stays on paper and labels stay in ink.
- The primary button uses the strong shade with a white label.
- The mark under the current destination, a selected chip or tab, a switch
  that is on, a ticked box, a chosen option, the filled part of a progress bar,
  the steps already taken and the selected cell of a pencil puzzle all take
  the strong shade.
- The square in hand on a chess or draughts board, and the word a crossword
  is solving, take the tint.

An application with no accent keeps the grey rule and ink icons, with
controls in Cobalt blue. Success and error notices keep their symbols and
use pale green and red backgrounds. Attention notices stay on paper with
a dark amber triangle or a short rule when space is tight. A refused field
uses the same red wash alongside its explanation. Chess and draughts squares
and backgammon points use brown. The battery mark turns red at 20% or below
and green while charging. A disconnected radio uses amber.

Pictures are the one place an application decides about colour itself, because
only it holds the bytes. `context.panel_shows_colour()` says whether the
reader can show colour; read the picture with `kobo_image::decode_colour` when
it can and `decode` when it cannot, and hand both planes to
`context.put_picture_shown(handle, width, height, grey, colour)`, which sends
the colour only where it will be seen. A colour picture costs three times the
bytes of a grey one on the wire and twice the memory to read, which is why it
is asked for and not assumed. Frame, Fieldbook, Flashcards, Gutenbird and every
reader built on `kobo-bookview` do this.

Set an accent for the reasons a phone platform would call a tint: a brand the
reader already knows (Hacker News is orange), or a subject that has a colour
of its own. Most utilities are better left with none. A greyscale reader
ignores the accent entirely and draws what it always drew; the SDK's tests
hold that the greyscale frame is byte for byte the one drawn before accents
existed. A screen that should differ from the rest can name its own with
`ScreenBuilder::accent`, and a reading page can decline the application's with
`without_accent()`. Accents travel on protocol 17
and need Cobalt 0.3.32 or later on the reader; an older runtime draws the
screen without one.

---

## 4. Pagination, and why there is no scrolling

There is no scroll view and there should not be. A panel that takes the better
part of a second to repaint cannot follow a finger, and a partial refresh
chasing a moving list is precisely the operation that leaves ghosting behind.

The layout engine stops placing nodes once the cursor passes the bottom of the
content area. Anything that must stay reachable therefore belongs in the nav
bar, which is reserved before content is placed, never at the end of the flow,
where it is the first thing to be dropped. This failure is observable:

```rust
let screen = builder.build_checked()?;            // collection truncation
let issues = screen.validate(&context.metrics()); // overflow, clipping, text,
                                                   // touch targets and glyphs
```

`validate` measures with the back chrome the runtime gives every application,
which is the smaller content area, so a screen that passes here is not clipped
once the runtime adds it.

`Screen::diagnostics` returns the measured layout and its issues from one pass.
The browser simulator lists those issues beside the panel and can outline their
rectangles, including missing pictures held only by the runtime cache.

Ask the runtime where the folds are:

```rust
let pages: Vec<Vec<String>> = context.paginate(&book_text, /* nav_bar */ true);
let pages: Vec<Vec<usize>> = context.paginate_rows(&rows, true);
```

Both measure with the same wrapping, line height and spacing the layout engine
uses, against the panel the runtime actually named. A page that fits here is a
page that will be drawn whole.

A character budget cannot do this. A page of description holds noticeably more
text than a page of dialogue, because dialogue is mostly short paragraphs and
the gaps between them.

---

## 5. Work that takes time

Never block in a callback. The event loop is the thing drawing the screen.

```rust
let task = context.spawn(Task::Fetch {
    url: "https://gutendex.com/books?search=austen".into(),
    offset: 0,
    max_bytes: 64 * 1024,
    credential: None,
    headers: Vec::new(),
});
```

`spawn` returns immediately with an `Option<TaskId>`, `None` if the runtime
would not even queue it, and the result arrives at `on_task`:

```rust
fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
    match outcome {
        TaskOutcome::Completed(bytes) => { /* … */ }
        TaskOutcome::Failed(error)    => { /* Denied, NoCredential, Offline,
                                             Unreachable, TooLarge, TimedOut,
                                             NotFound, Unauthorized,
                                             RateLimited(seconds) */ }
        TaskOutcome::Cancelled        => { /* you asked */ }
    }
    self.show(context);
}
```

The task kinds:

- **`Fetch { url, offset, max_bytes, credential, headers }`**. HTTPS only. `offset` reads a long
  document in pieces; a range is sent for every piece including the first.
- **`Post { url, body, content_type, credential, headers, max_bytes }`**.
  `credential` names an account held by the runtime; it never contains its value.
- **`Update { method, url, body, content_type, credential, headers, max_bytes }`**.
  `method` is `UpdateMethod::Put` or `UpdateMethod::Patch`. Each method requires
  its own credential grant. A POST grant does not authorize either one.
- **`ReadFile { path }`**. Confined to the application's own directory.
- **`Sleep { seconds }`**. Waits without holding a wake lock.

`Task::Update` arrived in protocol 14 as task tag 4, and runtimes older than
that reject it. The reviewed Miniflux token policy permits bounded
entry PUTs only within the saved server scope. Other provider grants remain
method-specific; adding a new provider requires reviewing its destinations and
body fields before an account can be used for updates.

Updates are sent once, including through `spawn_retrying`. The transport refuses
redirects and retained-stream controls for updates. A timeout or lost connection
may follow a change that the server already applied: retain the pending action,
read back server state and reconcile before retrying. Do not blindly repeat
operations that toggle state. `cancel` stops waiting; it cannot undo a request
already accepted by a server.

Show that something is happening. `activity(label, None)` plus `skeleton(n)`
puts a placeholder where the content will land, which reads far better on a
slow panel than an empty screen that suddenly fills.

### What the runtime does with a request

The application says what it wants. Everything below is the runtime's, and
none of it can be set from a manifest or a header, because getting any of it
wrong is a way to be slow or to be unsafe.

- **Replies arrive compressed.** The runtime asks for Brotli or gzip and
  expands what comes back, so a feed search that is 153 KB of JSON crosses the
  radio as 15 KB. `max_bytes` is measured against the **expanded** size, which
  is the size the application has to hold, and is also what stops a small
  reply expanding into a large one.
- **A ranged read is the exception.** `offset` names bytes as the server
  stores them, and a window into a compressed stream cannot be expanded on its
  own, so a piece of a document is asked for uncompressed. The bytes counted
  are the bytes asked for.
- **The connection is kept.** A screen of Hacker News comments is two dozen
  requests to one host, and each used to pay for its own TCP connection and
  TLS handshake. The runtime holds up to twelve connections open for a minute
  and asks the next question on one of them, which on a slow link roughly halves
  the time to fill that screen. Only a `Fetch` does this: a `Post` may have been
  acted on by the far end, so it is never the request that gets repeated.
- **One connection carries many requests.** Where a server speaks HTTP/2, every
  `Fetch` and every framed request to it goes over one connection, all at once,
  and what the `Accept` header asks for decides what the server should send
  first: pages and style sheets before pictures. A server that does not is asked
  over HTTP/1.1 as before.
- **Any other host is asked six things at a time.** A seventh waits in the
  runtime until one of them is answered. It has its place and its `TaskId`
  meanwhile, and can be cancelled like any other.

None of this changes what `on_task` receives. It is the same bytes, sooner.

### Many files at once

An application may have four tasks in flight, timers included, and an answer
may be 4 MB long. That suits nearly every application. One that loads what
others have made, as a web page with its seventy files, can ask for more:

```rust
fn fetches_many_files(&self) -> bool {
    true
}
```

`context.tasks_at_once()` then says how many tasks it may have (twelve today,
with four timers beside them), and `context.longest_answer()` how long an answer
to a `Fetch` may be (16 MB). On a reader whose Cobalt is older they say four and
4 MB, so read them where you decide and never write the numbers down.

A dozen answers can arrive together, so keep only what you need of them: they
count towards the memory of the application.

An address may be 16 KB long, for every application and without asking. An older
Cobalt takes 2 KB and would end the session at a longer one, so `spawn` does not
send it there and returns `None`, as it does when every place is taken. An
application that tries again later asks `context.can_send(&task)` first, or
compares with `context.longest_address()`. The addresses of audio streams stay
at 2 KB (`MAX_URL_LEN`).

### Connections that stay open

A chat, a board that several people move pieces on or a page that reports a
match speaks over a `WebSocket`: one connection over which both sides say
something whenever they like. The application never has the connection. It names
it, and hears what becomes of it in `on_socket`:

```rust
fn on_action(&mut self, context: &mut Context, _action: ActionId) {
    let headers = [("Origin", "https://example.org"), ("Sec-WebSocket-Protocol", "chat")];
    self.chat = context.open_socket("wss://example.org/chat", &headers, None);
}

fn on_socket(&mut self, context: &mut Context, socket: SocketId, news: SocketNews) {
    match news {
        // The server's answer to the greeting, for its status and cookies.
        SocketNews::Answered(answer) => self.keep_cookies(&answer),
        SocketNews::Opened { .. } => {
            context.say(socket, SocketMessage::Text("hello".into()));
        }
        SocketNews::Text(text) => self.lines.push(text),
        SocketNews::Bytes(_) | SocketNews::Sent(_) => {}
        SocketNews::Closed { .. } => self.chat = None,
    }
}
```

`open_socket` returns `None` on an older Cobalt, where
`context.sockets_at_once()` says none, and when there are six already. A message
may be 1 MB long on its way in and 256 KB on its way out. `say` returns `false`
when it did not take a message: close the connection then, because a server that
misses one may misunderstand the next.

- **A slow application makes the server wait.** What has arrived is given over
  when the application has dealt with what came before. Half a megabyte waits in
  the runtime, and then nothing more is read.
- **Everything closes when nobody looks.** Putting the application away, sleep,
  and Wi-Fi going each end every connection, and `Closed` arrives with 1006. An
  application in the background opens none. Open it again in `on_foreground` or
  `on_resume` if it is still wanted.
- **Wait before trying again,** longer each time. Nothing here does that for
  you, and a server that has just gone is not back at once.
- **Nothing is sent to keep a connection alive.** The runtime answers when the
  server asks whether anybody is there. A connection that was lost without a
  word is noticed when something is said over it, at most half a minute later.

A connection costs no task and does not keep the reader awake. A message does
wake it for a moment, so prefer a server that sends a summary every minute to one
that sends each change.

### Sending files and other bytes

The body of a `Task` is text. A request that is written out in full, with
`Asking`, can carry any bytes, up to `context.longest_body()` (16 MB, and none on
an older Cobalt, which takes only text):

```rust
let asking = Asking { verb: Verb::Post, headers: vec![("Content-Type", "image/png")], body: "" };
let work = Task::Post {
    url: "https://example.org/upload".into(),
    body: asking.framed()?,
    content_type: REQUEST_TYPE.into(),
    credential: None,
    headers: vec![Header::new(EXCHANGE_HEADER, "framed")],
    max_bytes: 64 * 1024,
};
let task = context.spawn_with_body(work, picture)?;   // picture: Arc<Vec<u8>>
```

The answer arrives in `on_task` like any other, as `Exchanged::parse` reads it. A
long body leaves the application in pieces while it is being sent, so there is
no second copy of it anywhere. It is sent once. If the connection breaks in the
middle, whether the server has it is not known, and asking the owner is better
than sending it again.

### Work that takes minutes

A bar that sits at thirty percent for ninety seconds is indistinguishable from
a hung application, and nothing on this panel animates to say otherwise. For
anything longer than a few seconds, run a `Heartbeat` alongside the work and
count up on the screen:

```rust
self.clock = Heartbeat::every(5);
self.clock.start(context);

// First in on_task, and returned from immediately, or a nap is mistaken
// for the provider's reply.
if self.clock.on_task(context, task, &outcome) {
    context.set_screen(self.screen());   // "2 min 45 s so far"
    return;
}
```

`Heartbeat::default()` is five seconds, not zero. Stop it on every path that
ends the work, including cancel and failure, or it naps forever.

A `Post` body may be up to 4 MiB (`MAX_POST_BODY_LEN`, the same as
`MAX_TASK_BYTES`), far larger than the 16 KiB ceiling on a label, because a
request that carries research or a document is not a string on a screen. `Context::spawn` returns `None` rather
than failing the process if a task is still too large to send, so an
over-large request is something the application shows rather than something
the runtime dies of.

### Credentials

```rust
Task::Post { credential: Some(Credential::bearer("openai")), .. }
```

```rust
Task::Post { credential: Some(Credential::in_header("anthropic", "x-api-key")), .. }
```

The application names a secret; the runtime reads its private app namespace,
with an owner-installed global credential as fallback, and attaches the value
either as a bearer token or under the header the application named. That is
what lets a request go straight to Anthropic or Gemini rather than through a
proxy.
A value already stored by the runtime is never in the application's memory,
logs, or crash dump, and it cannot be sent anywhere the application did not
name: the request is not replayed across a redirect.

There is one exception, and it is only for the web browser. A site that answers
with 401 and `WWW-Authenticate: Basic` wants the name and the password of
whoever opened it, which nobody could have installed beforehand. The scripts of
other sites keep a token of their own and send it as `Authorization`. Where
`context.may_sign_in()` is true, `SignIn::basic(url, name, password)` holds what
the owner typed for that one site, `SignIn::of_page(url, value)` holds what a
page wrote for it, and `Asking::framed_as(&sign_in)` or
`open_socket(.., Some(&sign_in))` sends it. The runtime sends it to that host and
port and to no other, only over HTTPS, and keeps and logs none of it. A redirect
is not followed, so where it leads the browser asks again, without it. Every other
application is refused.

`Failure::of(error)` turns a task failure into a state, a sentence and a
clear answer about whether a Retry control would help. `Failure::naming(secret)`
returns the same advice without the credential's name, so a screen never shows
an internal identifier. An application running against several providers
should say in its own words which account is missing, or whoever is holding
the reader has to guess.

Getting a key onto the reader is a command, not an errand:

```sh
kobo secret set openai --from ~/.openai --device 192.168.1.5
kobo secret set exa --from ~/.exa --device 192.168.1.5
kobo secret set elevenlabs --from ~/.elevenlabs --device 192.168.1.5
kobo secret list --device 192.168.1.5      # names only, never values
kobo secret remove openai --device 192.168.1.5
```

With no `--from`, the key is looked for in `$KOBO_SECRETS_DIR/<name>`,
`~/.config/cobalt/secrets/<name>`, `~/.config/kobo/secrets/<name>` and
`~/.<name>`, in that order. The value is
read on this machine and written straight to the reader: it is never passed as
an argument, so it does not reach a process table or a shell history, and it is
never printed. A one-line `NAME=value` file is accepted as well as a raw key;
only the value is installed. `--volume` does the same thing over USB for a
reader that is not yet on Wi-Fi.

Credentials entered inside an application are stored under that runtime-
verified app ID (`secrets/apps/<app-id>/<name>`). Task lookup checks that
private namespace first. A file installed by `kobo secret set` remains a
global owner credential at `secrets/<name>` and is used only when the calling
app has no private value. Thus Chat and Audiobook may hold different `openai`
credentials, while existing CLI-installed credentials continue to work.
Setting or removing a secret with `kobo secret` also deletes the values apps
saved under that name, so the owner's latest choice from a computer is the one
used, and a rejected token typed on the reader can be replaced from a computer.
Applications cannot name or write another app's namespace, and secret paths
and symbolic links are refused rather than followed.

Protocol-12 apps may also offer attended setup on the reader:

```rust
use kobo_sdk::credentials::CredentialSetup;

let mut setup = CredentialSetup::new("openai", "OpenAI");
setup.open();
context.set_screen(setup.screen("My app"));
```

Pass actions to `setup.on_action(...)` and device replies to
`setup.on_device_result(...)`. Entry is masked on screen, the runtime accepts
only credential names authorized for the calling app, and the app cannot read
the stored value back. The setup prompt also shows the `kobo secret set`
alternative with a Check again button, and `setup.recheck(context)`, called
when the app returns to the front or the reader wakes, connects an account
that arrived from the computer without a restart.

For an owner-hosted service, bind the account to its HTTPS server with
`CredentialSetup::bind_server` or `context.secrets().set_server(name, server,
value)`. Protocol 14 checks the origin, port and base path before attaching an
account to a request. The app must be authorized for that named account;
Panels uses `komga`. Changing servers requires entering the account for the new
address. Use `ProviderSetup::with_server_accounts` for separate username and
password steps; keep the setup object until the matching save reply arrives.
A save acknowledgement confirms storage, not a successful connection. Validate
the provider response before showing Connected. See
[Panels' server flow](apps/panels/src/server.rs).

### Public library setup

Use `ProviderSetup::public("catalog")` for a public HTTPS catalog or library
endpoint. It reuses the address editor, connection check, cancellation and
response-validation flow without offering account entry or sending a credential.
Unlike an authenticated provider's base address, a public endpoint is fetched
exactly as entered, preserving its path, trailing slash and query. The response
is bounded to 256 KiB. HTTP, user information in the URL and fragments are refused.

```rust
let mut setup = kobo_sdk::provider::ProviderSetup::public("catalog")?;
setup.restore_address("https://library.example/opds/?language=en")?;
```

Handle `provider::Event::Response(bytes)` by parsing the expected catalog format.
Only call `setup.verified()` and persist the address after that validation.
Call `setup.invalid_response()` for an HTML page or a malformed catalog. An
HTTP success alone does not verify a library. Cancelled or superseded check
responses are ignored by the shared flow.

Gutenbird uses this flow and validates the response as OPDS before saving the
address. Its simulator check covers address entry, the connection check,
a single catalog fetch, download and an offline restart.

### Owner trust roots

Every request is HTTPS, verified against the public roots every browser
carries. Those roots cannot vouch for a daemon on your own machine, on your
own network, holding a certificate no public authority would sign for a
private address. For that one case the runtime also reads owner-installed
roots (`/mnt/onboard/.adds/cobalt/trust` on the device,
`~/.config/kobo/trust` for the host runtimes) and verifies against them
exactly as it verifies any public host, rather than offering a switch that
turns verification off.

```sh
kobo trust set sidekick --device 192.168.1.5
```

The value travels over the same attended channel as a secret, but unlike a
secret it is checked for being a PEM certificate before it goes, and listing
installed roots is harmless. With no `--from`, the certificate is read from
`~/.config/kobo/trust/<name>`. Roots are loaded once at session start. The
command is rarely needed by hand: `kobo setup` carries everything in
`~/.config/kobo/trust` onto the reader it is setting up.

---

## 6. Typing, where it is unavoidable

Tapping beats typing on this panel, so a screen asks a question with `choose`
wherever it can. When words are required, the runtime draws the keyboard
(protocol 16 and later). A `TextEntry` that is open when its screen is drawn
with `text_entry` asks for it with `DeviceRequest::TypeText`; the runtime takes
the panel, keeps the app's top bar title, draws the prompt, the field and the
keys in its own type, and answers once. The answer comes back through
`TextEntry::handle`, which an app already calls for every action:

```rust
use kobo_sdk::keyboard::{TextEntry, Typing};

match self.entry.handle(action) {
    Some(Typing::Submitted(s)) => self.search(&s, context),
    Some(_)                    => self.show(context), // opened, or backed out
    None => {}                                        // not this field's
}
```

`TextEntry::numeric` opens on the digits and `TextEntry::address` puts `@`, `/`
and `.` where the space bar would be. A field made with
`TextEntry::saved_as(SecretTarget::named("lichess"))` is a secret: the runtime
writes what is typed into the app's own secret namespace and answers
`Typing::Saved`, so the app never holds the value. `CredentialSetup` does this
for account keys and passwords. A keyboard fix now ships with the platform, not
with each app.

Tests answer the field without a runtime: `AppRunner::type_text` and
`cancel_text`, or `kobo_sdk::keyboard::testing::type_text` for a test that calls
the app directly.

Only a screen that must see every key as it is tapped draws its own:
`ScreenBuilder::keyboard` with a `Keyboard`, as the terminal and game keypads
do. Those keys come from the same rows the runtime uses.

Keys are addressed **positionally**: `kb.r1c2` is the third key of the middle
row, whatever it currently says. Shift and the symbol layer change every label
without moving a single cell, so a finger already resting on a key does not
have to be lifted and re-aimed.

Shift works on the symbol layer as it does on a computer: shift then 5 types
`%`. The shifted page also holds `$ ^ * [ ] { } < > \ | ~` and the backtick, so
every printable ASCII character can be typed, which a Wi-Fi password or a shell
command may need. An app that arranges its own keys reads the current rows
from `Keyboard::rows` instead of copying them. A field always opens unshifted,
on the page its kind starts on.

### A connected keyboard

A keyboard paired with the reader over Bluetooth types into every text field
the runtime draws, in every application, with nothing for the application to
do: Enter is the field's own submit key and Escape is Back.

An application that takes each key as it is pressed, as a page being written
does, asks for them once:

```rust
fn on_start(&mut self, context: &mut Context) {
    context.listen_for_keys(true);
}

fn on_key(&mut self, context: &mut Context, press: KeyPress) {
    match press.typed() {
        Some(character) => self.text.push(character),
        None if press.key == Key::Backspace => { self.text.pop(); }
        None => {}
    }
    self.show(context);
}
```

The runtime owns the raw codes and the layout. A character arrives as the
character, with shift and caps lock applied; `KeyPress::typed` is that
character for a press that types one, and nothing for a named key such as
`Key::Enter` or for a shortcut, so Control with S is never the letter. The
modifiers are reported on every press, and `repeat` says the keyboard is
repeating a held key.

Keys go only to the application in front, only once it has asked, and never
while the runtime's own field is open. There is no capability to declare: it
is the permission the keys drawn on the panel already have. A runtime from
before keyboards ends the session of an application that asks, so a Store
application that listens names the first release with keyboards as
`minimum_cobalt_version` in its manifest.

A few keys are the runtime's own. Alt or Command with Tab lists the open
applications, the one in front first and then the last one used: while the
modifier is held Tab moves on, Shift with Tab and the arrows move either way,
and letting go, or Enter, goes to the one marked. Escape puts the list away. A
quick press goes straight to the application used before this one without
drawing the list. Command with H goes to the launcher. No application hears
any of these, and none has to do anything to be listed.

On a screen that has not asked for keys, with no field open, Escape is Back,
Right, Page Down and Space turn the page forward as the reader's page button
does, and Left and Page Up turn it back. An application that listens receives
those keys itself and decides what they mean.

The layout is American. Whether a keyboard is connected is not reported;
the first key is the report. Pairing one is `bluetooth-control`, as for any
Bluetooth device (see section 10).

Tests press keys with `AppRunner::key` and `AppRunner::type_keys`.

---

## 7. State that survives being closed

There is no save button and there should not be. An E Ink device is closed by
shutting a cover and forgotten until the battery is flat, so any design that
depends on a clean exit loses data.

```rust
context.store().save("items", self.encode());
context.store().load("items");
context.store().forget("items");
context.store().list();
```

Every call answers exactly once at `on_store`, including its failures. Writes
are atomic, so the worst a power loss can cost is the change that was in
flight. The application names a key and never a path: where the bytes live, and
that they cannot be another application's bytes, is the runtime's problem.

### A display on Home

An app can offer a snapshot without running in the background. Implement
`home_display` in your `KoboApp` implementation. No manifest flag is required.

```rust
fn home_display(&self) -> Option<kobo_sdk::HomeDisplay> {
    let left = self.items.iter().filter(|task| !task.done).count();
    Some(kobo_sdk::HomeDisplay::new("Tasks", format!("{left} open"),
        format!("{} completed", self.items.len() - left)))
}
```

The SDK asks when your app leaves the foreground. It saves a changed snapshot
under the reserved key `home-display-v1` in your app's store. The launcher can
read this record for an installed app. Treat it as public even before someone
pins it. Leave out private text and credentials. Each of the three lines holds
up to 96 characters. Return `None` while loading to keep the previous display.
When data is removed, publish an empty state such as “No tasks”.

For a diagram or position, call `.illustrated(|page| { ... })` on the display
and draw into a 320 × 320 greyscale square with `Drawing`. Include the time of
a sensor reading in the detail. Home does not poll, run timers or wake Wi-Fi.
A tap opens the publishing app through `on_open_place` with `"home-display"`
by default. Use `.at("grid-42")` to link to an existing screen for a specific
item. A place contains 1–32 lowercase ASCII letters, digits or hyphens. The
place is public too. Use an opaque identifier and leave private content out.

On cold start, keep the requested place until saved state arrives. On a warm
launch, check that it still matches. Lichess uses the puzzle ID and move
number to resume the same position, opens the puzzle list for a stale link
and leaves an active game alone.

Run the app, return to **Home → Add display**, choose the app and preview
the snapshot. Only **Add to Home** pins it. **Change display → Remove display**
restores the full launcher. The app keeps its own data.

### A wallpaper of your own

An application can add a page to the sleep wallpapers the owner chooses from in
Settings. Nothing of it runs while the reader sleeps. It writes its pages ahead,
one a day or a few that take turns, and Cobalt sets the right one each morning:

```rust
context.offer_wallpaper(&AppWallpaper {
    title: "Word of the day".into(),
    hint: "A new word each day.".into(),
    pages: vec![AppPage {
        date: Some("2026-12-30".into()),
        heading: "Petrichor".into(),
        lines: vec!["The smell of rain on dry ground.".into()],
        credit: "from the Greek for stone".into(),
    }],
});
```

A page without a `date` is shown on days no dated page is for, and undated pages
take turns. After the last date the pages go round again, so the wallpaper keeps
changing for an owner who has not opened the application in months. Cobalt chooses
the type, sized so the whole page fits; an empty line is the space between
stanzas. A page holds `AppWallpaper::MOST_LINES` lines and a wallpaper
`MOST_PAGES` pages, inside one 256 KiB record.

No capability is needed, and the application is never told whether it was chosen.
Write it as the application starts and when its pages change, not on every
action. The answer reaches `on_save` with `AppWallpaper::KEY`. Removing the
application takes its wallpaper out of Settings, and a reader that was showing it
sleeps under the paper calendar instead. To see one before it is on a reader, run
the application in the simulator once and open Settings there, or use
`kobo wallpaper ls --sim`.

### Durable edits and verified copies

Use `kobo_state::draft::Draft` to retain the latest edit through pending or failed
writes. A failed acknowledgement must leave a Retry action and the unsaved data.
`kobo_state::record::Schema` bounds and versions stored records; preserve corrupt
or newer records rather than interpreting them as empty. `kobo_state::outbox`
provides a durable queue for deferred work; enqueueing is not remote delivery.

For files, use `kobo_sdk::imports::Import`: show its preview, begin on the owner's
confirmation, and forward shelf/save results until copy verification and receipt
storage complete. Use `kobo_sdk::exports::Export` for text, Markdown, PNG or JPEG
copies up to 32 MiB. Preparing an export makes an acknowledged offer on the
reader. The computer receives it with:

```sh
kobo export --app APP --device reader.local --out "$HOME/Downloads"
# A running simulator, using the same TMPDIR:
kobo export --app APP --sim --out "$HOME/Downloads"
```

Replace `APP` with an app that has prepared an export. Receiving uses the existing
SSH connection and verifies the complete file before publishing a local copy. It
keeps the reader's original and never replaces a different local file. A failed
transfer can be retried. See the [export integration guide](docs/quality/sdk-export-and-copy.md)
and [working SDK example](crates/kobo-sim/examples/export.rs) for callback routing,
retry and save-barrier handling.

Not every app offers export yet.

### Reading a PDF

Open a library document or a published shelf file with `kobo_bookview::pdf::Pdf`.
Pass actions to `act`, task replies to `woke` and call `close` when leaving. A
`Some(false)` reply means the reader measured a page or prepared a turn in the
background. Leave the screen alone. On a visible change, including a turn
served from memory, save both values of `displayed_place()` for this document.
Pass them back unchanged to `resume`. The first value counts pages from zero.
The second keeps the reading mode, margin choice and position on that page.

Forward `on_held` to `Pdf::held` and redraw when it returns true. The reader
watches orientation only while a PDF is open. It follows the sensor when one
reports a direction and otherwise offers Landscape in the reading controls.
The saved position includes orientation. Closing restores portrait.

Width keeps the horizontal scale and skips turns that would only reveal blank
margins. Each open PDF retains up to six recently rendered regions within a
12 MiB budget, including the next turn. Closing the document frees the cache.

Protocol 22 adds `Task::PdfRegion`. Its four edges run from 0 to 10,000 across
and down the visible page, starting at the top left. The output dimensions
limit the rendered picture. The same library permission, shelf rules and
4 MiB reply limit apply as for `Task::PdfPage`.

### Shared comic reading

`kobo_comic` inspects bounded CBZ archives and decodes PNG/JPEG pages.
`kobo_bookview::comic::ComicView` provides fit, zoom, pan, thumbnails, page jump,
rotation, spreads and right-to-left reading. Persist `memory()` through an
acknowledged draft, forward actions to `act`, reflow when metrics change, and
`close` to release picture resources. Restore a position only against its comic.
For cover lists, pair `Context::clamped_cover_row` with
`paginate_cover_rows_below_section`. Both reserve the renderer's wider picture
column. Use `RowLead::Picture` with a missing handle and glyph fallback for
uncached covers, so text does not shift when a cover arrives.

For shelf covers, `cover_preview()` returns a bounded image without moving the
reading position. `kobo_comic::reader::Memory::saved_page(bytes, page_count)`
validates stored reading memory and returns an optional zero-based page without
decoding the archive. Use the summary only with unchanged page order, such as a
content-addressed CBZ; opening the reader still resolves its filename anchor.
Missing positions and unreadable records remain distinct. See
[Panels](apps/panels/README.md) for a complete app integration. CBR/RAR decoding
is deferred; no RAR codec or library is included.

<img src="apps/panels/screenshots/reader.png" width="320" alt="The shared ComicView rendering the first page of the original A small garden sample in Panels">

*Shared comic reader in the Clara BW simulator; [capture provenance](apps/panels/screenshots/README.md).*

---

## 8. A terminal

The shell is a runtime capability, not something an application opens. There is
no pseudo-terminal in the SDK, no fork, no file descriptor and no way to name a
program:

```rust
let (columns, rows) = kobo_sdk::terminal_grid_for(&empty_screen, &context.metrics());
context.shell().open(columns, rows);
context.shell().input(bytes);      // exactly what was typed
context.shell().resize(c, r);
context.shell().close();
```

Everything the program has to say arrives at `on_shell_event`: `Opened`,
`Output(bytes)`, `Closed { status }`, or `Refused(error)`. Feed the output into
`kobo_term::Terminal` and draw its `rows()` and `cursor()` with
`ScreenBuilder::terminal`.

Ask `terminal_grid_for` for the grid rather than computing one. It lays the
screen out with an empty terminal and measures what is left, so the program
wraps its lines exactly where the reader sees them wrap; an application that
did its own arithmetic about bars and keyboards would be wrong the first time
either changed.

An empty terminal is a valid waiting state, not hidden content. It still
negotiates a measured grid; diagnostics do not report an empty terminal as
offscreen.

Terminal text uses `FontSize::Terminal`, a 1.8 mm monospace em before the owner's
text scale. Interface labels retain their normal sizes. The same font metrics
control layout, cursor cells, painting and the negotiated PTY grid. Width is
measured from the actual content area, not fixed at 80 columns: Clara BW portrait
at Default currently fits 75. Larger text reduces the grid; a keyboard changes
the available rows. See [Paperterm's actual portrait capture](apps/paperterm/screenshots/terminal.png).

`terminal_keys` sends a byte the instant a key is tapped rather than collecting
a word, because `Ctrl-C` has to arrive while the program is still running.
`Ctrl` is plain arithmetic: it clears the two high bits,
which is why `Ctrl-C` is 3 and `Ctrl-[` is escape. Return sends a carriage
return, and the key above it sends delete.

This is the one capability that is different in kind from the rest. Everything
else this platform does is undone by a reboot; a shell here is root on a
writable root filesystem. It is refused unless the application holds
`Capability::Shell`, and the runtime stops the program when the application
goes away, so a crash cannot leave a root shell running with nothing attached.

---

## 9. Leaving, and coming back

Leaving an application does not end it. It is put behind the launcher, so a
download or a build keeps running and returning is a repaint rather than a
restart.

```rust
fn on_background(&mut self, context: &mut Context) {
    // Nothing drawn now will be seen. Write anything that must not be lost.
}

fn on_foreground(&mut self, context: &mut Context) {
    // The panel still holds the last thing this application drew, so there is
    // no blank to cover, but anything that changed while away must be drawn.
    self.show(context);
}
```

Drawing while backgrounded is not an error, it is just traffic for no picture.
A long-running job should keep its state and rebuild the screen once on the way
back, instead of sending one per chunk of progress.

During power preparation, `on_suspend` must enqueue durable state writes;
`can_suspend` must remain false while required writes or retries are unresolved.
The SDK drains storage acknowledgements, including chained writes, before
accepting preparation. Native preparation requires protocol 14 from every
hosted app. Current device behavior returns to the stock reader after the save
barrier and panel fence. Native kernel suspend, RTC wake and automatic cover
sleep remain disabled pending hardware validation; simulator scenarios do not
establish those hardware capabilities.

### Notices

The runtime can tell the owner something happened wherever they are: a card
under the status band for about four seconds ("Article arrived" over the
title), then a Notifications list behind the bell in the launcher's bar. An
application does not draw or measure for the card; it is runtime chrome, and
every tap outside it reaches the screen underneath as usual. It is never put
over a reading page (a screen marked `reading`, or one that hides its bar),
and it waits while a keyboard or a dialogue is up. Several arrivals become one
card ("3 articles arrived"), and arrivals during sleep say so.

Anything trusted on the reader raises one by writing a small JSON file into
`/mnt/onboard/.adds/cobalt/state/notices/inbox/` (in the simulator,
`$TMPDIR/cobalt-sim-state/.notices/inbox/`, or `.state/.notices/inbox/` under
`KOBO_SIM_DATA`). Write it under another name and rename it to
`*.json`, so it is never read half-written:

```json
{"kind": "article", "title": "How the river found its way",
 "source": "example.com", "app": "books", "path": "Articles/river.epub"}
```

`title` is required. `kind` is `article` unless it says otherwise, and any
other kind must carry its own `heading`. `path` is relative to the card and is
what a tap opens, in `app`; `time`, in seconds or milliseconds since 1970,
defaults to arrival. Records over 4 KiB, without a title, or with a path that
leaves the card are discarded. The list keeps the newest hundred across
restarts. Titles never reach the log.

Only the launcher hears the list (`KoboApp::on_notices`) and only it may act
on it (`context.notices()`: `mark_read`, `clear`, `open`); only Books is asked
to open a document (`KoboApp::on_open_document`).

A computer delivers web articles into the card's `Articles` folder and
announces each with a notice (`kobo clip`, in docs/companion-cli.md). Books
lists them on a shelf of their own. Books is also the one application that may
delete a book or an article: `context.device().remove_document(id)` removes a
listed file on the reader's storage or its memory card, never one the Kobo
Store, another application or a sync put there, and is refused for any other
caller. It is
an additive request in protocol 18 ([`kobo_protocol::ARTICLES_VERSION`]). These are additive messages
in protocol 18 ([`kobo_protocol::NOTICES_VERSION`]), and the launcher asks for
nothing until a list has arrived, so it never sends a runtime a frame that
runtime would refuse.

---

## 10. Hardware

```rust
context.device().read_battery();
context.device().read_battery_detail();
context.device().read_identity();
context.device().read_cover();
context.device().hold_wifi(Duration::from_secs(60));
context.device().set_frontlight(40);
context.device().set_bluetooth(true);
context.device().scan_bluetooth();
context.device().pair_bluetooth("AA:BB:CC:DD:EE:FF");
context.device().scan_wifi();
context.device().join_wifi("Library", "eight-or-more");
context.device().list_audio();
context.device().load_library_audio("0/Audiobooks/Night Sky.m4b");
context.device().play_audio();
context.device().seek_audio(Duration::from_secs(30));
context.device().read_audio_detail();
context.device().set_audio_speed(125);
```

Every one is a request, answered at `on_device_result` with a `DeviceResult`
that may be `Denied`. The refusals mean different things:

- **`NotDeclared`**. The application did not ask for the capability.
- **`WithheldForBattery`**. Policy will not spend the charge right now.
- **`Unsupported`**. This build cannot do it.
- **`PolicyRejected`**. The request was well formed but outside what policy
  allows at all.
- **`Busy`**. Another application holds this exclusive resource.

A build performs only what it has a proven backend for. The device backend
uses the firmware's running `wpa_supplicant` and Bluetooth service; it does not
start a second network owner or manipulate HCI/module state. Radio answers are
typed `DeviceResult::Wifi` and `DeviceResult::Bluetooth` values, while backend
failures are `DeviceResult::Failed(DeviceError)`. On a MediaTek Clara, using
an active Bluetooth stack makes the runtime reboot cleanly when the Cobalt
session ends because handing the initialised vendor driver directly back to
the stock reader is not safe. The runtime also never starts that stack itself
before the stock reader has brought the radio up since boot (the driver is
loaded on the first use of either radio and powering the chip without it
panics the kernel), or before the stack's state directory exists: `SetBluetooth` then fails with
`Unreachable`, and the SDK player tells the listener to turn Bluetooth on once
from the Kobo home screen. **An invented reading is worse than a refusal**,
because an application cannot tell one from the other and will act on it.

### Declaring capabilities

`context.device()` only grants what the manifest declares, and the runtime
clamps even that:

| Capability | Purpose |
| --- | --- |
| `network` | Reach the network in the foreground |
| `background-network` | Reach the network from a scheduled wake |
| `hold-wifi` | Keep Wi-Fi associated, for always-on dashboards |
| `keep-awake` | Stay out of suspend in the foreground |
| `scheduled-wake` | Be woken to refresh content |
| `battery-read` | Read battery percentage and charging state |
| `frontlight-control` | Change front light brightness |
| `audio`, `bluetooth-audio` | Play audio, including to headphones |
| `bluetooth-control` | Power, scan, pair and connect Bluetooth devices |
| `wifi-control` | Power, scan, join and disconnect Wi-Fi |
| `sleep-screen` | Draw the sleep screen |
| `notifications` | Post notifications |
| `shared-files` | Use a user-visible folder |
| `library` | List and read the books already on the device, read-only (Books alone may delete a delivered article) |
| `cover-sensor` | Watch the hall sensor a sleep cover closes against |
| `shell` | Run a terminal, hosted by the runtime |

Unknown names are rejected rather than ignored, dependencies are enforced
(`hold-wifi` requires `network`, `background-network` requires
`scheduled-wake`, `bluetooth-audio` requires `audio`), and a system
`PowerPolicy` the application cannot raise imposes a minimum wake interval, a
maximum Wi-Fi hold, and withdrawal of the expensive capabilities below fifteen
percent battery unless the device is charging.

`sleep-screen`, `notifications` and `shared-files` are reserved capability
names in the policy and manifest format, but `kobo-sdk` does not currently
expose an application call for them. Do not request them yet. Large
application-private files use `Context::shelf`; that is not the user-visible
shared-files surface.

`shell` is the one that is different in kind. Every other capability is undone
by a reboot; a shell on this device is root on a writable root filesystem, so
it is the first thing the platform hosts that a power cycle cannot repair. It
is never implied by another capability, it is granted today only to the
application named `terminal`, and the application never holds the
pseudo-terminal: it sends what was typed and receives what was printed, so the
runtime is the only thing that can start, bound, or stop a program.

### The cover sensor

There is a hall sensor behind one edge of the bezel. It is what a sleep cover
closes against, but it cannot tell a cover from any other magnet, so the SDK
reports what was measured and leaves the meaning to you. Declare
`cover-sensor` to hear it.

```rust
fn on_start(&mut self, context: &mut Context) {
    context.device().read_cover();
}

fn on_cover_change(&mut self, context: &mut Context, magnet_present: bool) {
    self.present = magnet_present;
    context.set_screen(self.screen());
}
```

Two things follow from how the hardware works and both will bite an
application that ignores them:

- **Edges are not the state.** A magnet that was already there when your
  application started produced no event and never will. Ask `read_cover` once
  at the start; after that, changes arrive on their own.
- **Only the foreground application hears it.** A magnet arriving is something
  that happened in front of the reader, so a backgrounded application is not
  told and must ask again when it returns.

The runtime settles the sensor's bounce before telling anyone, so what arrives
is movement rather than noise. `examples/magnet` is the whole surface on one
screen, and doubles as the calibration screen: nothing on the case says where
the sensor is, so you walk a magnet along the edges and watch for the answer.

### Audiobooks

`list_audio` answers with `DeviceResult::AudioLibrary`: every audio file the
runtime can play under the places books live, and every folder of numbered
files as one book with that many parts. Each entry carries an opaque
identifier to play it by, as `AudioSource::Library`, so an application never
names a path. The runtime decodes MP3, AAC in MPEG-4 (`.m4b`, `.m4a`), Ogg
Vorbis, Ogg Opus, FLAC, WAV and `.mp3z` archives, as the book plays rather
than whole, so a ten hour book costs the same memory as a ten second one.

Once a load has finished, `read_audio_detail` answers with
`DeviceResult::AudioDetail`: the book's title, author, narrator and album,
its chapters with their start times, its cover as it was embedded, and a
short line saying what the sound is. `set_audio_speed` plays faster or slower
with the pitch unchanged, between half and three times; the position reported
stays in the book's own time.

Sound reaches headphones through the A2DP service of the MediaTek readers
(Clara BW, Clara Colour, Libra Colour, Elipsa 2E); `audio` is unavailable on
the readers with a standard BlueZ stack (Libra 2, Sage, Clara 2E), where the
Bluetooth control surface still works. A Play that lands before the audio
channel is negotiated, which is where a Play that waited for the headphones
to connect always lands, is retried for up to five seconds before the
headphones are reported gone, so an application need not time that itself.

For a complete playback screen, use the SDK component rather than rebuilding
transport and pairing state:

```rust
use kobo_sdk::audio::{AudioMetadata, AudioPlayer};
use std::time::Duration;

let mut player = AudioPlayer::library("0/Audiobooks/Night Sky.m4b", "Night Sky")
    .metadata(AudioMetadata::new("Night Sky").author("Ada Example"))
    .speed(125)
    .resuming_at(Duration::from_secs(3_600))
    .owns_back(true);
player.start(context);
player.play(context);

// In on_action:
if player.press(context, action) {
    context.set_screen(player.screen_for(context));
}

// Forward on_device_result and on_task in the same way. The latter owns only
// its scan-delay, position-poll and sleep-timer task IDs, so application
// tasks remain distinguishable. After a device result, `take_cover_bytes`
// hands over the book's own cover once, for the application to decode with
// `kobo_image` and draw with `set_cover`.
```

The component shows the book's byline and chapter, chapter keys either side
of the transport, a Chapters screen that opens on the chapter playing, a
Speed screen with a stepper and the common speeds as one tap each, and a
Sleep timer screen with minutes or the end of the chapter. A book paused for
more than a minute resumes ten seconds earlier, and one put down for an hour
or more half a minute earlier. `position`, `duration`, `speed_percent`,
`is_finished` and `detail` are what an application needs to remember a
listener's place; it saves that itself, at pauses and once a minute.

Its Play action uses an already-connected Bluetooth audio-class device;
without one, it opens its embedded headphones/speaker picker, powers and
scans Bluetooth if needed, pairs and connects the selected output, and
resumes the pending Play action. A Play before the first Bluetooth reading
waits for it rather than opening the picker over headphones that are already
connected. Keyboard and remote connections do not count as audio outputs.
Shelf paths are resolved within the calling application's shelf. A stream is an
HTTPS address asked for without any sign-in. It plays as it arrives: the sound
starts after the first part of the file, a few megabytes of it are held at most,
and any place can be gone to where the server answers ranges. A lost connection
is picked up again by itself; meanwhile the player says that it is loading, and
`is_running` stays true. A radio station has no `duration` and cannot be moved
about in. Losing the sink mid-book pauses the book where it is and
reports it; Play carries on from there.

`AudioPlayer::owns_back(true)` is for a player reached from a list rather than
opened as the application's front door. Without it, a player sitting at the
root of a single-application session is drawn with no back control at all, so
tapping a book is a one way door. With it the application receives
`ActionId::BACK` and answers with the list it came from.

The author is the hero's byline and is stated exactly once. It is
not repeated as a fact row two lines below.

`screen_for(context)` shapes the player for the panel and text size. Where the
full player would run off the panel, the cover gives way first, then the
volume buttons join the transport row and the level becomes a fact, and held
sideways the book and its controls stand side by side. Every control stays.
The headphones/speaker picker pages its devices by what the panel holds.
`screen()` draws the full player and is only right where it is known to fit.

---

## 11. Running it

```sh
# In a browser, against the same renderer the device uses.
cargo run -p kobo-cli -- dev --builtin

# Against the real runtime, on a host socket.
cargo run -p kobo-cli -- run --sim

# For the device.
CC_armv7_unknown_linux_musleabihf=arm-linux-gnueabihf-gcc \
  cargo build --release --target armv7-unknown-linux-musleabihf -p your-app

# For somebody else's device, with no terminal at their end.
cargo run -p kobo-cli -- package
```

The Rust target plus an ARM hard-float C compiler are the cross-build setup.
Binaries are statically linked and have no device-side dependencies.

The simulator performs real work rather than faking it. A fetch is a real
request, a terminal is a real shell on the developer's own machine, and the
type is the same face the panel uses, compiled in so that two developers on
different machines see the same line breaks. An application that could only
reach the network on the device could only be built on the device, which is
the one thing this is arranged to avoid.

The current target is the measured `clara-bw-391` profile: 1072 × 1448 at 300
PPI, rotation 3, with display taps converted through the Clara's raw controller
ranges before SDK hit testing. The runtime and simulator share the exact Rust
refresh planner, including dirty rectangles, DU/GL16/GC16 selection and an
eight-partial-update cleaning cadence. The browser's visible residue is an
explicit approximation (an LCD cannot reproduce electrophoretic physics) and
the **Show ideal pixels** control makes that boundary inspectable. Keeping this
authoritative logic in the native simulator avoids adding a second WASM build
and download to the development loop; a Rust-to-WASM renderer can be added
later for a fully static/offline embed without changing the simulation model.

Failure handling is still code that has to run. Select a deterministic scenario
in the inspector, or with a `scenario` step in a drive script, to exercise the
`offline`, `host-down`, `low-battery`, `permission-denied`, `missing-secret`,
`network-timeout`, `storage-full` and `cache-pressure` paths.
For a restart during an install, use \`scenario install-pending\` before tapping
Install in setup or Store. The simulator leaves that request unanswered without
changing the catalog. Wait for the Stop control, then use \`scenario normal\`
and \`restart\`. Changing scenarios alone does not finish the pending request.
The foreground and background buttons deliver real SDK lifecycle messages.
`KOBO_SIM_OFFLINE=1` remains available for headless or scripted development.
`KOBO_SIM_NEW_READER=1` starts with no app from the Store installed, and
`KOBO_SIM_APPS=rss,lichess` with only the ones it names.

The simulator's diagnostics panel is part of the normal development loop. It
reports content beyond the fold, clipping, undersized targets, text overflow,
unsupported characters, duplicate node IDs, truncated collections, invalid
picture sizes and missing cache entries. Toggle **Show diagnostic outlines**
to draw each issue over the exact rectangle returned by the shared layout
engine. The adjacent panel inspector names every refresh waveform, whether it
is partial or cleaning, its pixel rectangle, refresh count and accumulated
partials. Raw and display touch coordinates are shown after every tap.

`package` produces the single `KoboRoot.tgz` an owner copies into `.kobo/` over
USB; the reader installs it at the next boot. Everything lands in
`.adds/cobalt` on the book partition, which is mounted without `noexec`, so no
rootfs file and no boot script is involved and uninstall is deleting a folder.
`kobo inspect` reads a built package back and refuses one that could write
anywhere else.

### Connecting a device

Everything above runs on a host. Nothing in this section is needed to write an
application, and it is here because the first hour with a real reader is
otherwise spent guessing.

A Kobo powers its radio down whenever it sleeps, and takes a new address from
DHCP every time the radio comes back. So the address you had is a guess, and
the only symptom of any of it is a connection timeout. `kobo devices` sweeps the
local network, reads four files off whatever answers on port 22, and names the
readers it found:

```sh
kobo devices
kobo devices --subnet 192.168.1
```

```
192.168.1.15  N365 · firmware 4.45.23697 · Cobalt 0.3.33
```

A device also stops answering a few minutes after anybody stops touching it.
Two settings hold it open while you work. The wake lock clears by itself; Wi-Fi
always on stays until you turn it off with `--wifi-always-on off`, and costs
battery while it is on:

```sh
kobo session --device <address> --wifi-always-on on
kobo session --device <address> --keep-awake on
```

With SSH already working on the device, an install needs no cable and no
reboot:

```sh
cargo run -p kobo-cli -- deploy --device <address>
```

`deploy` builds the same archive `package` builds and sends it over the
stdin-only shell channel as base64; the device checks the SHA-256 of what
arrived against the SHA-256 of what was sent, refuses any path outside
`.adds/cobalt`, and refuses outright while a Cobalt session is running, because
the files it would replace are the ones being executed. It needs no reboot
because the vendor installer is not involved: the binaries simply land on the
book partition and run from there.

`package` remains the path for somebody else's device, and the one to use if
this will not connect. **Cobalt does not install an SSH server and does not
need one to run.** SSH is only how a developer's machine reaches a device.

The default simulator profile is the 1072x1448 Clara BW. Set
`KOBO_SIM_PROFILE` to a supported profile id to verify another panel:

```sh
KOBO_SIM_PROFILE=libra-2-388 kobo dev
KOBO_SIM_PROFILE=elipsa-2e-389 kobo dev
KOBO_SIM_PROFILE=clara-colour-393 kobo dev
```

The selected profile controls the framebuffer dimensions, density, touch
transform and runtime layout metrics together; it is not a browser-only scale.

The panel view rounds monochrome output to 16 greys. On `clara-colour-393`
and `libra-colour-390` it models the Kaleido 3 filter with 16 levels per RGB
channel, sharing colour over two by two pixels at 60% saturation. Black and
white strokes retain their full resolution. The simulator estimates residue
on DU and GL16 updates and clears it in regions refreshed with GC16 or colour.

Use **Show ideal pixels** or `--ideal` for the renderer's original output.
Capture metadata identifies the view. Check both profiles and confirm colours
on a reader. The model has no calibration for paper reflectance, frontlight,
colour gamut or actual ghosting.

## Driving it, and photographing the result

Everything above tells you how to *run* an application. This is how to check
what it actually looks like, without a person watching it.

The gap this closes is specific. A layout assertion proves a button was placed;
it does not prove the screen reads as a product, and it does not prove the
button is reachable. The only thing that answers either question is to drive
the application the way a finger does and then look at the result, which is
also exactly the loop something automating on your behalf needs, and it was the
one loop this SDK had no way to close.

```sh
# One terminal: the app, in the simulator.
cd examples/gutenbird && cargo run -p kobo-cli -- dev 127.0.0.1:8787

# Another: drive it, and bring pictures back.
cargo run -p kobo-cli -- drive --script tour.kobo --shots target/shots
cargo run -p kobo-cli -- drive --step "tap Search" --step "shot search"
```

A script is one step per line; `#` is a comment.

| step | what it does |
| --- | --- |
| `tap LABEL` | finds the node whose text carries `LABEL` and taps its centre |
| `tap-id ACTION` | taps the control raising `ACTION`, by stable action name or numeric ID |
| `tap-at X,Y` | taps a point, for a control with no words |
| `type TEXT` | taps the on-screen key for each character in turn |
| `keys TEXT` | types on a connected keyboard, a key at a time |
| `key NAME` | presses one key of a connected keyboard: a character, `enter`, `backspace`, `escape`, `pageup`, and so on, after any of `ctrl+`, `alt+`, `cmd+`, `shift+` |
| `release` | lets go of the modifier the last `key` left held, as `key alt+tab` does to keep the list of open applications up |
| `expect TEXT` | fails unless something on the screen says it |
| `expect-missing TEXT` | fails if something does |
| `wait-for TEXT` | the same as `expect`, but allows for work in flight |
| `wait-for-id ACTION` | waits until a control raising `ACTION` is on the screen |
| `wait-idle [MS]` | waits, up to 10 seconds by default, for every task to finish |
| `expect-state ENDPOINT#POINTER VALUE` | checks a value in the simulator's typed JSON state |
| `clean` | fails if the renderer raised any error about this screen |
| `shot NAME` | writes `NAME.png` into the shots folder |
| `dump` | prints every node and its text, for writing the next step |
| `scenario NAME` | switches to a deterministic failure scenario |
| `wifi FAULT` | makes the simulated radio fail: `absent`, `hung`, `unresponsive`, `wrong-password`, or `none` |
| `lifecycle background` / `foreground` | delivers a real lifecycle message |
| `notice TITLE` | an article arriving, through the notices inbox a companion writes to |
| `wait MS` | waits |

A failing step reports the line, the step and the reason, and takes a
screenshot first, because the question that immediately follows "tap Search
failed" is "what was on the screen".

**`--record` films the run instead of photographing it.**

```sh
cargo run -p kobo-cli -- drive --script drive.kobo --record target/demo --fps 4
```

The panel is sampled on its own clock while the script drives, so the
recording catches the screens a run passes through as well as the ones it stops
on: the list that was empty for half a second before the fetch came back, the
pane drawn at the wrong size until the second layout pass. Frames identical to
the one before them are dropped, so a script that waits two seconds between
taps is one frame there and not eight. The directory ends up holding numbered
greyscale PNGs, a `timings.txt`, a `recording.mp4` and a `recording.gif`:
the same shape `kobo record --device` produces from a reader, so a demo made
here and a demo made on hardware are the same kind of file.

A recording is taken from the residue-free frame **unless you pass
`--ghosting`**, which is the opposite default to `shot` and deliberate: a still
with e-ink residue on it is two screens a person can read past, and a hundred
of them played in sequence is every screen of the run at once. `--ideal` goes
on governing the `shot` steps.

ffmpeg assembles both files and is checked for before the script runs, because
finding out it is missing after a minute of driving costs the minute.

`scripts/record-apps-sim.sh` does this for every application in the catalog,
one simulator at a time, with no reader anywhere near it.

**Pass `--ideal` when you are reading the screenshots rather than the
refreshes.** A screenshot is taken from the simulated panel, and the simulated
panel models residue from previous refreshes. Its timing and ghosting are
approximations that still need comparison with physical reader captures. That
is what you want when the question is whether a screen refreshes cleanly, and
exactly what you do not want when the question is whether it *reads* well: two screens overlaid are hard for a person to judge and worse
for a model. `--ideal` takes the frame without the residue. `kobo shot`
accepts it too.

**`tap` resolves a label to a coordinate and then taps the coordinate.** It
would have been simpler to dispatch the action directly and it would have been
worthless: that passes happily on a screen whose only button has been laid out
four millimetres below the bottom edge of the panel, which is precisely the
fault worth catching. The tap goes through the panel's own touch transform and
the renderer's own hit-testing, so if the control is not reachable, the tap
misses and the script fails.

`type` is the same argument. Text injected into the application would be
exercising a path no reader can take. Each character is a key that has to be
on the screen; if it is not, that is a finding.

`keys` is for the other way words reach a reader: a keyboard connected over
Bluetooth. It sends the events an American keyboard sends for each character
through the decoder the reader uses, so an application hears exactly what it
would on hardware, and hears nothing unless it listens for keys. A text field
the runtime draws takes them either way.

For the real panel:

```sh
# A PNG of whatever is on the e-ink display right now.
cargo run -p kobo-cli -- shot --device <address> --out screen.png

# A real tap on the real glass, then another 800 ms later.
cargo run -p kobo-cli --features device-write -- tap --device <address> 536,900 800:536,1200
```

`shot --device` is read-only: it opens the framebuffer for reading, copies it,
and closes it. Nothing is grabbed, nothing is refreshed and no pixel is
written, so it is safe to point at a device with the stock reader in the
foreground, which matters, because the screen worth photographing is usually
the one that has just gone wrong and must not be disturbed to be seen. The
panel comes back as base64 grey with its measured width, height and length, so
a transfer cut short is refused rather than saved as half a picture.

`tap --device` writes real evdev records to the real touch node, so the
digitiser's coordinate space, the profile's `display_to_touch` transform, the
multitouch decoder and the hit-testing all run exactly as they do under a
finger. It is behind `device-write` and behind an unlock phrase, because a
program that can tap anything can tap the stock reader's factory reset. Each
`MS:X,Y` step waits that many milliseconds, timed on the device, before its
tap, so one upload drives a whole sequence. Every point is checked to be on
the screen before any is tapped, and each tap always lifts: a tap that failed
halfway would leave the digitiser reporting a finger that is not there.

The division is deliberate. **`drive` is the simulator; `shot`, `tap` and
`record` are the device.** Resolving a label to a coordinate needs the layout,
and the layout lives in the process doing the rendering. On the host that is
the simulator, which runs the identical renderer, layout engine, hit-testing
and refresh planner. On the device it is inside the running application, and
opening a control channel into it in order to test it would be testing
something other than the shipped path.

That is why filming the simulator is `drive --record` and not `record
--address`. `record` is a framebuffer reader: it uploads the doctor, has the
device copy `/dev/fb0` into a file at a fixed rate, and pulls that file home
over SSH compressed. None of those three things has a counterpart on this side
of the cable, and there is no framebuffer here to read. What there is, is a
driver already holding a connection to the process doing the rendering.

---

## 12. The rules the SDK will not let you break

On a reader these are enforced by a root-owned, per-process chroot, an
unprivileged UID, `no_new_privs`, network syscall isolation, validated binary
identity, denied child-process creation and runtime brokers. The host simulator
is a development tool running as the developer's own user; it exercises the
protocol and policies but is not an operating-system security boundary.

- **You cannot draw.** No pixels, no colour values, no fonts, no coordinates.
  An accent is a name from a closed set, and the runtime decides what it
  means on the panel in front of it.
- **You cannot block the panel.** Long work is a task or it does not happen.
- **You cannot read a stored credential.** You may name one. During attended
  in-app setup you may briefly hold what the owner is typing solely to submit
  it to the runtime.
- **You cannot remove Back.** The runtime owns it, draws it, and leaves to the
  launcher if you do not answer it. You may ask to answer it first.
- **You cannot open a socket, a file outside your directory, or a device node.**
- **You cannot start a program.** A terminal is a capability the runtime hosts;
  an application says what was typed, never what to execute.
- **You cannot ship an illegible icon.** The set is closed and drawn by the
  runtime.

Each of these is a thing that, left to an application, eventually produces a
device its owner cannot get out of. The rest of the design follows from a
single rule: **nothing that cannot be undone by a reboot.**

---

## 13. Where things live

| Crate | What it is |
|---|---|
| `kobo-sdk` | What an application imports. `ScreenBuilder`, `KoboApp`, `Context`. |
| `kobo-ui` | Layout, rendering, pagination, vector icons. Shared by app and runtime. |
| `kobo-protocol` | The bounded wire format between the two. |
| `kobo-policy` | Capabilities, the task runner, device services, keyed storage. |
| `kobo-net` | HTTPS. Carries TLS so nothing else has to. |
| `kobo-json` | A small JSON reader and object builder. |
| `kobo-html` | Defensive HTML-to-text conversion and optional formula rasterisation. |
| `kobo-xml` | A bounded XML pull scanner for feeds and Atom documents. |
| `kobo-opds` | OPDS 1.2 and 2.0 catalogue parsing. |
| `kobo-image` | Bounded JPEG/PNG decoding, fitting and E Ink dithering. |
| `kobo-svg` | Refuses SVG drawings that would send the painter round in a ring. |
| `kobo-doc` | EPUB, HTML, Markdown and plain-text bytes into a structured document. |
| `kobo-read` | Pagination, reading positions, contents, search and annotations. |
| `kobo-bookview` | End-to-end SDK reading surface, including deferred pictures. |
| `kobo-state` | Drafts, versioned records and an outbox: durable app state. |
| `kobo-comic` | Bounded CBZ inspection and page decoding. |
| `kobo-audio` | Audiobook file reading and decoding, used by the runtime. |
| `kobo-text` | Typeface loading and measurement. |
| `kobo-shell` | One terminal per application, hosted by the runtime. |
| `kobo-term` | The vt100 screen a program's output is parsed into. |
| `kobo-hal` | Display, touch, battery, reader handoff. |
| `kobod` | The runtime. Owns the panel, the session and everything refusable. |
| `kobo-sim` | The browser simulator, using the same renderer. |
| `kobo-cli` | Scaffolding, simulation, building, diagnostics. |

Plus four device-side tools that are never linked into an application:
`kobo-doctor` (read-only identity probe), `kobo-smoke` (owner-attended display
writes), `kobo-handoff` (stopping and restarting the stock reader) and
`kobo-guard` (screen capture and restore around a session). `kobo-abi` and
`kobo-profile` sit under `kobo-hal`: the only `unsafe` in the workspace, and the
exact hardware identity that gates it.

External dependencies live behind narrow interfaces in `kobo-net`,
`kobo-text`, `kobo-term`, `kobo-image`, `kobo-doc` and `kobo-abi`; applications
do not depend on the particular HTTP, font, terminal, image or kernel binding
implementation.

Worked examples, smallest first: `examples/tictactoe`, `examples/todo` (state
that survives a restart), `examples/gallery` (every primitive on one screen),
`examples/terminal`, `examples/brief` (work that continues in the background),
`examples/launcher`, `examples/chat`, `examples/gutenbird`.

### Marks on a square board

`ScreenBuilder::board` and `board_with_selection` keep puzzle geometry fixed as interface text grows. The shared renderer and diagnostics choose the largest semantic mark size that fits each square (heading, body, then caption). Key labels retain their normal body size. Keep board labels short; long words and labels that exceed caption capacity remain layout errors. A selected row or column can use the existing per-cell selection state; the app should identify the focused square independently.

At the smallest legal square, up to three-character board marks can step down the interface scale if even caption size would clip. Rendering and diagnostics use the same bounded choice. Long labels and ordinary keys do not receive this fallback.

`ScreenBuilder::grid_with_selection(columns, square, cells)` accepts `(action, label, selected)` tuples. On nonsquare key grids, selected keys keep their filled field and add an ink outline. Use this for candidate toggles or retained keypad choices; keep labels unchanged so selection does not increase their measured width.

`Context::paginate_oriented(text, nav_bar, orientation)` measures interface prose for an app-requested orientation, retaining status and page-control space. Pair it with `Context::set_orientation` and `metrics().oriented(orientation)` for the rest of the view.

`Context::measuring(orientation)` returns a context that measures everything for that orientation, lists and rows as well as prose, for an application whose every screen is turned. It only measures: nothing asked of it is sent.

`Context::paginate_page(paragraphs, foot, scale)` breaks prose into pages for a page that is being written rather than read: a reading screen with its top bar hidden, the whole panel tall, less exactly the room `foot` takes under the words, such as a row of keys. Each paragraph carries a number that is handed back on every piece of it.

Board viewports shade and outline the selected square’s matching row and column clue targets. Panning retains absolute row/column identities; the complete clue remains available through its existing inspection action. Nonograms provides an app-level example with attached clues and persistent undo.

### Numbered crossword grids

`ScreenBuilder::crossword_board(columns, cells)` takes `(action_name, letter,
corner_number, active_word)` tuples. It draws joined black rules, centered
letters and small upper-left clue numbers. `'#'` denotes a solid, noninteractive
block; `' '` denotes an empty letter square. Numbers are 1–99. Number at least
one start square. Keep the same absolute action IDs as letters change; the app
owns clue navigation and answer checking. Crossword's screenshot and complete
example are in `apps/crossword`.

Numbered grids travel on their own node tag (33), added in protocol 14, so
ordinary grid frames stay byte-compatible with installed apps. A runtime older
than protocol 14 refuses a numbered board. No existing grid label is
interpreted as an embedded numbering format.

`ScreenBuilder::crossword_board_with_struck(columns, cells)` takes the same
tuples with one more value, true for a letter the app checked and found wrong.
The letter stays, with an ink stroke from the lower left corner to the upper
right, clear of the clue number. A pencil board marks a wrong answer the same
way with `PencilMarkKind::WrongDigit(value)` in place of an entered
`PencilMarkKind::Digit`. Both carry a value a runtime before Cobalt 0.3.44
refuses, so an app that uses either sets `minimum_cobalt_version` to 0.3.44.

Short keyboard labels fit their physical key rectangles, including compact
landscape rows at large text settings. Top-bar text actions use caption size
when body text cannot fit the bar's height; measurement and drawing agree.
Touch targets are not reduced. `kobo drive` typing first resolves visible
standard keyboard actions, the runtime's or an app's, preventing an existing
crossword letter from stealing a tap. It still taps actual screen coordinates,
and custom keyboards retain label matching when no standard keyboard is present.

### Root-relative article images

`BookView::open_html` resolves an image path such as `/images/photo.png` against
the document's HTTPS host, in addition to directory-relative image references.
This is a network URL, never a shelf or device filesystem path. Call `close`
when leaving the document to release pictures and cancel outstanding image
requests. Apps that promise offline images must persist and restore the image
bytes themselves; opening HTML alone does not provide durable image storage.

Image URL resolution also supports explicit HTTPS ports. Absolute image URLs
must keep the document's effective port; a page on port 8443 cannot cause an
image request on 443 or another port. Relative paths retain the document's
host and port. Credentials embedded in URLs remain refused by the shared
HTTPS parser.

For lists with a recovery notice, use
`Context::paginate_rows_below_notice(rows, bottom_action_present, notice)` and
render the same notice text. It reserves the banner's measured height and the
fixed bottom action, preventing long lists from clipping rows during failures.
A banner with an action or a mark is taller than its words: use
`paginate_rows_below_banner` with a `BannerShape` for it.

Reader quotes use the reading face and scale for both layout and rendering,
including when the interface text is larger. `Reader::report` reserves space
for its warning before repaginating around the saved document location. Clearing
the warning restores the available reading area.

For rows with overflow menus, `Context::clamped_row_with_menu(text, lines,
nav_bar)` measures the width left by the menu. Use
`paginate_rows_with_menu_below_notice(rows, nav_bar, notice)` when the same list
has a banner; it reserves both the menu column and the measured banner height,
or `paginate_rows_with_menu_below_banner` when that banner carries an action.

### Verified offline snapshots

Use `kobo_sdk::snapshot::Snapshot` for a complete feed response or other
replaceable offline content larger than a small store value. Create it with a
stable identity that includes the server and account scope, then call `start`.
The default bound is 512 KiB; `Snapshot::new(identity).at_most(768 * 1024)`
accommodates a bounded Miniflux article response. The maximum is the SDK shelf
download limit. Validate the response before saving it.

Route key loads/saves matching `snapshot.key` to `stored`, and shelf results
matching `snapshot.owns_file(name)` to `shelf`. Both return optional
`SnapshotEvent` values. `Loaded` makes verified bytes available in `bytes`,
or leaves it empty for a missing/damaged snapshot. `Saved` means both the file
and its published pointer were acknowledged. `Failed` leaves earlier published
content intact and exposes `retryable()`; offer explicit recovery with `retry`.
Retry rereads the pointer before choosing a slot, including after uncertain
acknowledgements.

Keep the snapshot alive while `busy()` or `retryable()` is true. A new candidate
received after a failed save replaces the pending candidate but starts no write
until retry. `save` returns false for a busy snapshot, an oversized candidate or
a retained candidate awaiting retry; do not report it as saved. An app should
serialize refreshes with active saves. Releasing an idle snapshot from memory
does not remove its files. Disk retention and cleanup remain the app's policy.

### Chess boards

An eight-by-eight square grid containing chess-piece glyphs renders as a joined
checkerboard. Keep it at the screen root so the shared layout can reserve space
for player names, clocks and controls below it. Wrapping a board in a fixed-width
band prevents that height adjustment and can clip controls at large text sizes.
Selected dark squares retain a visible border. Apps remain responsible for legal
move hints and for accepting only acknowledged game state.

### Poems

`kobo_sdk::verse` centres the poem as a block by its longest line, preserving
the poet's line breaks and indentation. The title is bold and the poet's name
appears beneath it in italic. Pass `opens` only for the first stanza. It gets
a two-line drop cap when at least two lines are present on that page.
Measure the poem once with
`VerseSetting::measure(context, scale, stanzas)` and pass that setting to
`verse_head`, each `stanza` and `verse_note`, so every page of the poem stands
in the same place. Needs protocol 18.

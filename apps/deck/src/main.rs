//! A command deck: fifteen places for the things you do on your computer
//! most often, on a panel that is already on the desk.
//!
//! The reader owns nothing here except which key to press. What each key runs
//! is decided on the computer with `kobo deck set`, pushed to the reader, and
//! run by the computer that owns the shell: a deck that could invent its own
//! commands would be a remote shell with a friendly face on it.
//!
//! ## What the panel has to say
//!
//! Which layout is showing, whether the computer is answering, and what the
//! last thing pressed did. All three are things the reader cannot find out any
//! other way: the computer is in another room, and a key that has been pressed
//! looks exactly like a key that has not.

mod model;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, cache_key, ActionId, BannerLevel, Context, Glyph, KoboApp, Screen, ScreenBuilder,
    StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use model::PAD_COLUMNS;
use model::{decode, decode_result, pad_cells, Deck, RunResult};
use std::process::ExitCode;
const PAIRED: &str = "paired";
/// Every host the paired computer answers at, saved beside [`PAIRED`] so a
/// Deck older than this one reads that record as it always did.
const HOSTS: &str = kobo_dial::HOSTS_KEY;
/// The pairing the computer has answered, saved beside [`PAIRED`] so a
/// restart does not take the deck back to "Not confirmed yet".
const CONFIRMED: &str = kobo_dial::CONFIRMED_KEY;
const CACHE: &str = "deck-cache";

/// The port `kobo sidekick run` listens on for the reader. Filled in when an
/// address is typed without one, because the address the computer prints is
/// the part people copy and the port is the part they leave off: a bare
/// address used to be dialled on the HTTPS default and never connected.
const DEFAULT_PORT: &str = "9331";

/// How many characters `kobo sidekick init` puts in a pairing code.
const CODE_LENGTH: usize = 6;

/// Why the computer did not give the deck what it asked for.
///
/// One cause, one sentence. The deck used to say "Check that Sidekick is
/// open" for everything, which sent somebody with a stale pairing code to
/// restart a helper that was running perfectly well.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Trouble {
    /// This reader has no network.
    Offline,
    /// Nothing answered at the address, or the answer could not be trusted.
    Unreachable,
    /// The computer answered too slowly.
    Slow,
    /// The computer answered, and refused the pairing code.
    Refused,
    /// The computer answered, and has no deck.toml.
    NoDeck,
    /// Anything else the computer said that the deck could not use.
    Unreadable,
}

impl Trouble {
    const ALL: [Self; 6] = [
        Self::Offline,
        Self::Unreachable,
        Self::Slow,
        Self::Refused,
        Self::NoDeck,
        Self::Unreadable,
    ];

    const fn of(error: TaskError) -> Self {
        match error {
            TaskError::Offline => Self::Offline,
            TaskError::Unreachable => Self::Unreachable,
            TaskError::TimedOut => Self::Slow,
            TaskError::Unauthorized => Self::Refused,
            TaskError::NotFound => Self::NoDeck,
            _ => Self::Unreadable,
        }
    }

    /// The banner: what happened and what fixes it.
    const fn advice(self) -> &'static str {
        match self {
            Self::Offline => "This reader is not on Wi-Fi. Join a network in Cobalt Settings, then tap Refresh.",
            Self::Unreachable => "Your computer is not answering. Start kobo sidekick run on it. After a first pairing, reopen Cobalt once.",
            Self::Slow => "Your computer took too long to answer. It may be asleep. Wake it, then tap Refresh.",
            Self::Refused => "Your computer did not accept this pairing code. Run kobo sidekick init on it, or tap Pairing to enter the code again.",
            Self::NoDeck => NO_DECK,
            Self::Unreadable => "Deck could not use your computer's answer. Tap Refresh to try again.",
        }
    }
}

/// Said both for a failed look at the deck and for a press the computer
/// could not place, because they are the same missing file.
const NO_DECK: &str =
    "Your computer has no deck yet. In your project folder on it, run kobo deck init --preset build.";
#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Opening,
    Address,
    Code,
    Grid,
    Result,
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum Pending {
    Poll,
    /// Waiting between one look at the computer and the next.
    Wait,
    Press(String),
    Result(String),
    /// Reading what a watched key said, only for the line under the deck.
    Note(String),
}

/// Said when a pad is tapped in the preview a push leaves on an unpaired
/// reader.
const PREVIEW_PRESS: &str = "Preview only. Pair with your computer to use these pads.";

/// The way out of the dialogue a press the computer could not place opens.
const CLOSE_DIALOG: &str = "close-dialog";

/// Said when the runtime has no room for one more request just now.
const STILL_TALKING: &str = "Deck is still waiting on your computer. Tap again in a moment.";

/// How long to leave the computer alone between looks.
///
/// The deck used to ask again the moment an answer landed, which on a device
/// whose radio is the largest draw on the battery is a way to flatten a charge
/// while nothing at all is happening: three hundred and seventy requests went
/// out in the ten seconds it took to notice. Long enough to be kind, short
/// enough that a key somebody pressed on the computer shows up here while they
/// are still looking at it.
const BETWEEN_LOOKS: u32 = 5;
const ACTIVE_PAGE: &str = "active-page";
struct App {
    view: View,
    /// The helper's address this deck was paired with: the one typed, or the
    /// first one the computer wrote.
    address: String,
    /// Every host the paired computer answers at, the one to dial now first.
    hosts: kobo_dial::Hosts,
    /// The hosts record as the store last gave it, kept until the pairing it
    /// belongs beside has been read.
    hosts_record: Option<Vec<u8>>,
    code: String,
    entry: TextEntry,
    deck: Deck,
    page: usize,
    active_page: Option<String>,
    tools_menu: bool,
    page_menu: bool,
    menu_page: usize,
    notice: Option<String>,
    task: Option<TaskId>,
    pending: Option<Pending>,
    confirming: Option<String>,
    /// The key this reader started, until its finish is acknowledged.
    watching: Option<String>,
    result: Option<(String, RunResult)>,
    /// The key whose result is on screen, so it can be run again from there.
    result_key: Option<String>,
    result_page: usize,
    /// Why the computer did not answer the last thing it was asked, if it
    /// did not.
    ///
    /// A deck whose computer has gone away looks exactly like a deck whose
    /// computer is idle, and the difference is the whole question a reader has
    /// when a key does nothing.
    trouble: Option<Trouble>,
    /// The pairing in use before Change pairing was chosen, so backing out of
    /// the typing returns to a deck that still works.
    previous: Option<(String, String)>,
    /// Why the last typed address or code was not accepted.
    entry_error: Option<&'static str>,
    /// What the last key that finished did, for the line under the deck.
    ///
    /// Kept beside the full result rather than instead of it: this is the one
    /// line the grid can show, and the result screen is where the output is.
    last: Option<String>,
    /// What the last tap on a pad came to, said in the line above the pads
    /// in place of the pairing.
    ///
    /// It used to be a banner over the pads, so the first tap in a preview
    /// pushed every pad down under the finger, and a press the computer never
    /// got said nothing at all when the banner already up said the same.
    said: Option<String>,
    /// A press the computer answered and could not place, which needs
    /// something done on the computer: its title and what to do.
    dialog: Option<(&'static str, &'static str)>,
    /// Whether the computer has answered this pairing at least once.
    ///
    /// Until it has, the pairing is only an address and a code somebody
    /// typed, and the deck said "Paired with" a computer that had never
    /// agreed to anything.
    confirmed: bool,
    /// The confirmation record as the store last gave it, kept until the
    /// pairing it belongs beside has been read.
    confirmed_record: Option<Vec<u8>>,
}
impl Default for App {
    fn default() -> Self {
        Self {
            view: View::Opening,
            address: String::new(),
            hosts: kobo_dial::Hosts::default(),
            hosts_record: None,
            code: String::new(),
            entry: TextEntry::new(),
            deck: Deck::fallback(),
            page: 0,
            active_page: None,
            tools_menu: false,
            page_menu: false,
            menu_page: 0,
            notice: None,
            task: None,
            pending: None,
            confirming: None,
            watching: None,
            result: None,
            result_key: None,
            result_page: 0,
            trouble: None,
            previous: None,
            entry_error: None,
            last: None,
            said: None,
            dialog: None,
            confirmed: false,
            confirmed_record: None,
        }
    }
}
impl App {
    fn show(&self, cx: &mut Context) {
        cx.set_screen(self.screen(cx));
    }
    fn screen(&self, context: &Context) -> Screen {
        match self.view {
            View::Opening => ScreenBuilder::new("deck-opening")
                .top_bar("Deck")
                .activity("Opening", None)
                .build(),
            // The explanation and the keyboard are two screens, not one. A
            // raised keyboard takes the bottom half of the panel, so a
            // heading and a paragraph above it fit at the default text size
            // and are refused outright at 170%, which left a reader who had
            // turned the type up with a blank panel and no way to pair.
            //
            // The reader's keyboard covers this screen while the owner types,
            // so where the address and code come from is said in the field's
            // own hint, which the runtime keeps under the prompt.
            View::Address if self.entry.is_open() => ScreenBuilder::new("deck-address")
                .text_entry_with_hint(
                    &self.entry,
                    "Computer address",
                    "The address kobo sidekick init printed, like 192.168.1.20.",
                    "Next",
                )
                .build(),
            View::Address => {
                let mut screen = ScreenBuilder::new("deck-address")
                    .top_bar("Deck")
                    .owns_back(self.previous.is_some())
                    .heading("Pair with your computer");
                if let Some((address, _)) = &self.previous {
                    screen = screen.secondary(format!("Current computer · {address}"));
                }
                if let Some(error) = self.entry_error {
                    screen = screen.banner(BannerLevel::Error, error);
                }
                screen
                    .text("On your computer, run these two.")
                    .command("kobo sidekick init")
                    .command("kobo sidekick run")
                    .secondary("If the first cannot reach this reader, enter the address and code it prints.")
                    .primary_button("enter-address", "Enter the address")
                    .build()
            }
            View::Code if self.entry.is_open() => ScreenBuilder::new("deck-code")
                .text_entry_with_hint(
                    &self.entry,
                    "Pairing code",
                    "The six letters and digits kobo sidekick init printed.",
                    "Pair",
                )
                .build(),
            View::Code => {
                let mut screen = ScreenBuilder::new("deck-code")
                    .top_bar("Deck")
                    .owns_back(true)
                    .heading("Now the pairing code");
                if let Some(error) = self.entry_error {
                    screen = screen.banner(BannerLevel::Error, error);
                } else {
                    screen = screen
                        .text("The six characters kobo sidekick init printed beside the address.");
                }
                screen
                    .primary_button("enter-code", "Enter the code")
                    .build()
            }
            View::Grid => self.grid(),
            View::Result => self.result_screen(context),
        }
    }
    fn page_controls(&mut self, a: ActionId) -> bool {
        if a == action_id("connection-tools") || (self.tools_menu && a == ActionId::BACK) {
            self.tools_menu = !self.tools_menu;
            self.page_menu = false;
            return true;
        }
        self.tools_menu = false;
        if self.page_menu && (a == action_id("pages-prev") || a == action_id("pages-next")) {
            let last = self.deck.pages.len().saturating_sub(1) / 5;
            self.menu_page = if a == action_id("pages-prev") {
                self.menu_page.saturating_sub(1)
            } else {
                (self.menu_page + 1).min(last)
            };
            return true;
        }
        if a == action_id("page-settings") || (self.page_menu && a == ActionId::BACK) {
            self.menu_page = self.page / 5;
            self.page_menu = !self.page_menu;
            return true;
        }
        self.page_menu = false;
        false
    }

    fn page_picker(&self) -> Screen {
        let total = self.deck.pages.len().div_ceil(5);
        let current = self.menu_page.min(total - 1);
        let mut picker = ScreenBuilder::new("deck-pages")
            .top_bar("Choose page")
            .owns_back(true)
            .rows(
                self.deck
                    .pages
                    .iter()
                    .enumerate()
                    .skip(current * 5)
                    .take(5)
                    .map(|(i, p)| {
                        (
                            format!("switch-{i}"),
                            p.name.clone(),
                            String::new(),
                            if i == self.page {
                                Glyph::Check
                            } else {
                                Glyph::Stack
                            },
                        )
                    }),
            );
        if total > 1 {
            picker = picker.page_turns("pages-prev", "pages-next").page_position(
                u16::try_from(current + 1).unwrap_or(u16::MAX),
                u16::try_from(total).unwrap_or(u16::MAX),
            );
        }
        picker.build()
    }

    fn grid(&self) -> Screen {
        let page = self
            .deck
            .pages
            .get(self.page)
            .unwrap_or(&self.deck.pages[0]);
        let count = self.deck.pages.len();
        let mut screen = ScreenBuilder::new("deck-grid").top_bar(page.name.clone());
        if count > 1 {
            screen = screen.top_bar_action("page-settings", "Pages");
            if self.page_menu {
                if count > 5 || self.deck.pages.iter().any(|p| p.name.chars().count() > 20) {
                    return self.page_picker();
                }
                screen = screen.popover("page-settings", |menu| {
                    self.deck
                        .pages
                        .iter()
                        .enumerate()
                        .fold(menu, |menu, (index, page)| {
                            menu.button(format!("switch-{index}"), page.name.clone())
                        })
                });
            }
        }
        if self.address == "local" {
            screen = screen.top_bar_action("pair-preview", "Pair");
        } else if count > 1 {
            // The title bar holds two actions. Keep both connection tools reachable.
            screen = screen.top_bar_glyph("connection-tools", "Settings", Glyph::Settings);
            if self.tools_menu {
                screen = screen.popover("connection-tools", |menu| {
                    menu.button("retry", "Refresh").button("repair", "Pairing")
                });
            }
        } else {
            screen = screen
                .top_bar_glyph("repair", "Pairing", Glyph::Settings)
                .top_bar_glyph("retry", "Refresh", Glyph::Refresh);
        }
        if let Some(note) = &self.notice {
            screen = screen.banner(BannerLevel::Attention, note);
        }
        if let Some(message) = &self.said {
            screen = screen.secondary(message.clone());
        } else if self.address == "local" || !self.confirmed || self.trouble.is_some() {
            // Keep a stable place for a failed tap while reconnecting.
            screen = screen.secondary(if self.notice.is_some() {
                self.pairing()
            } else {
                self.connection()
            });
        }
        screen = screen.board_with_selection(PAD_COLUMNS, pad_cells(page));
        if let Some(last) = self
            .last
            .as_ref()
            .filter(|last| !last.ends_with(" finished."))
        {
            screen = screen.secondary(last.clone());
        }
        if let Some((title, body)) = self.dialog {
            screen = screen.dialog(title, CLOSE_DIALOG, |dialog| {
                dialog.text(body).button(CLOSE_DIALOG, "Close")
            });
        }
        if let Some(id) = &self.confirming {
            if let Some(key) = page.keys.iter().find(|key| &key.id == id) {
                screen = screen.confirm(
                    key.label.clone(),
                    "Run this on the paired computer?",
                    ("confirm-run", "Run"),
                    ("cancel-run", "Cancel"),
                );
            }
        }
        screen.build()
    }
    /// Which computer this deck is paired with, as a sentence, whether or
    /// not it is answering.
    fn pairing(&self) -> String {
        if self.address == "local" {
            return "Preview only. Pair to run commands.".to_owned();
        }
        if self.address.is_empty() {
            return "Not paired with a computer yet.".to_owned();
        }
        // A past confirmation is still on disk when a computer rejects a
        // rotated code. Keep the address visible without claiming success.
        if self.trouble == Some(Trouble::Refused) {
            return format!("Computer: {}", self.address);
        }
        if !self.confirmed {
            return format!("Pairing with {} · Not confirmed yet", self.address);
        }
        format!("Paired with {}.", self.address)
    }

    /// The name a pad goes by, for a line about what pressing it did.
    fn label_of(&self, id: &str) -> String {
        self.deck
            .pages
            .iter()
            .flat_map(|page| page.keys.iter())
            .find(|key| key.id == id)
            .map_or_else(|| "That pad".to_owned(), |key| key.label.clone())
    }

    /// What this deck is connected to, as a sentence.
    fn connection(&self) -> String {
        if self.address == "local" || self.address.is_empty() {
            return self.pairing();
        }
        match self.trouble {
            None => self.pairing(),
            Some(Trouble::Offline) => "This reader is not on Wi-Fi.".to_owned(),
            Some(Trouble::Unreachable) => format!("{} is not answering.", self.address),
            Some(Trouble::Slow) => format!("{} is slow to answer.", self.address),
            Some(Trouble::Refused) => format!("{} refused this pairing.", self.address),
            Some(Trouble::NoDeck) => format!("{} has no deck yet.", self.address),
            Some(Trouble::Unreadable) => {
                format!("{} sent an answer Deck cannot use.", self.address)
            }
        }
    }

    /// The address as typed, cleaned, with the helper's port filled in when
    /// none was given. `None` when it could not be an address.
    fn accept_address(typed: &str) -> Option<String> {
        let typed: String = typed.split_whitespace().collect();
        let typed = typed
            .strip_prefix("https://")
            .unwrap_or(&typed)
            .trim_end_matches('/')
            .to_owned();
        if typed.is_empty()
            || !typed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
        {
            return None;
        }
        let has_port = if typed.starts_with('[') {
            typed.contains("]:")
        } else {
            typed.contains(':')
        };
        Some(if has_port {
            typed
        } else {
            format!("{typed}:{DEFAULT_PORT}")
        })
    }

    /// The code as typed, if it is one `kobo sidekick init` could have made.
    fn accept_code(typed: &str) -> Option<String> {
        let code = typed.trim().to_ascii_lowercase();
        (code.chars().count() == CODE_LENGTH && code.chars().all(|c| c.is_ascii_alphanumeric()))
            .then_some(code)
    }

    fn result_prefix(&self) -> ScreenBuilder {
        let screen = ScreenBuilder::new("deck-result")
            .top_bar("Deck")
            .owns_back(true);
        let Some((label, result)) = &self.result else {
            return screen.heading("No result");
        };
        let status = match (result.status.as_str(), result.exit) {
            ("running", _) => "Still running".to_owned(),
            ("ok", Some(exit)) => format!("Finished · exit {exit}"),
            ("failed", Some(exit)) => format!("Failed · exit {exit}"),
            ("ok", None) => "Finished".to_owned(),
            _ => "Failed".to_owned(),
        };
        screen.heading(label).secondary(status)
    }

    fn result_pages(&self, context: &Context) -> Vec<Vec<String>> {
        let Some((_, result)) = &self.result else {
            return Vec::new();
        };
        let text = if result.tail.is_empty() {
            "This command produced no output."
        } else {
            &result.tail
        };
        let paragraphs: Vec<_> = text
            .split('\n')
            .map(|paragraph| (0, 0, kobo_sdk::QuoteRole::Body, paragraph))
            .collect();
        context
            .paginate_tagged_under(&paragraphs, false, &self.result_prefix().build())
            .into_iter()
            .map(|page| page.into_iter().map(|(_, _, _, text)| text).collect())
            .collect()
    }

    fn result_screen(&self, context: &Context) -> Screen {
        let pages = self.result_pages(context);
        let page = self.result_page.min(pages.len().saturating_sub(1));
        // The heading and exit status occupy the first page; continuation
        // pages keep the command name in chrome, matching the SDK paginator.
        let mut screen = if page == 0 {
            self.result_prefix()
        } else {
            ScreenBuilder::new("deck-result")
                .top_bar(
                    self.result
                        .as_ref()
                        .map_or("Deck", |(label, _)| label.as_str()),
                )
                .owns_back(true)
        };
        if let Some(paragraphs) = pages.get(page) {
            for paragraph in paragraphs {
                screen = screen.text(paragraph);
            }
        }
        // Tapping a key that has just run opens what it said, so this is the
        // way to run it again from here rather than waiting out the result.
        if self.result_key.is_some() && self.address != "local" {
            screen = screen.button("run-again", "Run again");
        }
        if pages.len() > 1 {
            screen = screen
                .page_turns("result-previous", "result-next")
                .page_position(
                    u16::try_from(page + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        screen.build()
    }
    /// Leaves the computer alone for a moment, then looks again.
    fn wait(&mut self, cx: &mut Context) {
        if self.address == "local" || self.task.is_some() {
            return;
        }
        self.task = cx.spawn(Task::Sleep {
            seconds: BETWEEN_LOOKS,
        });
        self.pending = Some(Pending::Wait);
    }

    /// Takes an answer from the host, which is the one to try first from
    /// now on. The pause between looks is not an answer.
    ///
    /// The first answer a pairing gets is also what confirms it, and that is
    /// written down so the deck still knows after a restart.
    fn host_answered(&mut self, cx: &mut Context) {
        if let Some(record) = self.hosts.answered() {
            cx.store().save(HOSTS, record);
        }
        if !self.confirmed && !self.address.is_empty() && self.address != "local" {
            self.confirmed = true;
            let record = kobo_dial::confirmed_record(&self.address, &self.code);
            self.confirmed_record = Some(record.clone().into_bytes());
            cx.store().save(CONFIRMED, record);
        }
    }

    /// Sends a look that found no computer at this host to the other one,
    /// straight away, and says whether it did. Only a look: a press is never
    /// sent twice.
    fn looked_elsewhere(
        &mut self,
        cx: &mut Context,
        pending: Option<&Pending>,
        error: TaskError,
    ) -> bool {
        if matches!(pending, Some(Pending::Poll)) && self.hosts.failed(error) {
            self.poll(cx);
            return true;
        }
        false
    }

    /// The host every request goes to now.
    fn host(&self) -> &str {
        match self.hosts.current() {
            "" => &self.address,
            host => host,
        }
    }

    fn poll(&mut self, cx: &mut Context) {
        if self.address == "local" {
            return;
        }
        if self.task.is_none() {
            self.task = cx.spawn(Task::Fetch {
                url: format!(
                    "https://{}/deck?version={}&token={}",
                    self.host(),
                    self.deck.version,
                    self.code
                ),
                offset: 0,
                max_bytes: 512 * 1024,
                credential: None,
                headers: vec![],
            });
            self.pending = Some(Pending::Poll);
        }
    }
    /// Lets go of whatever the deck was waiting on, so a press or a result
    /// read is the one request it tracks.
    ///
    /// The deck holds one task at a time. Starting another over the top used
    /// to forget the first without stopping it: a look at a computer that had
    /// gone away kept trying to connect long after the banner said so, and a
    /// wait between looks finished into nothing.
    fn drop_outstanding(&mut self, cx: &mut Context) {
        if let Some(task) = self.task.take() {
            cx.cancel(task);
        }
        // A finished key whose output was still being read is read again on
        // the next look, so its line under the deck is not lost.
        if let Some(Pending::Note(id)) = self.pending.take() {
            self.watching.get_or_insert(id);
        }
    }

    fn press(&mut self, cx: &mut Context, id: &str, confirmed: bool) {
        if self.address == "local" {
            self.said = Some(PREVIEW_PRESS.into());
            return;
        }
        self.drop_outstanding(cx);
        let task = cx.spawn(Task::Post {
            url: format!("https://{}/deck/press?token={}", self.host(), self.code),
            body: format!("{{\"key\":\"{id}\",\"confirmed\":{confirmed}}}"),
            content_type: "application/json".into(),
            credential: None,
            headers: vec![],
            max_bytes: 4096,
        });
        // A tap either goes out or says why it did not. The key used to turn
        // to "running" and stay that way when the runtime had no room for
        // another request, with nothing sent at all.
        let Some(task) = task else {
            self.said = Some(STILL_TALKING.into());
            return;
        };
        if let Some(key) = self
            .deck
            .pages
            .iter_mut()
            .flat_map(|page| page.keys.iter_mut())
            .find(|key| key.id == id)
        {
            "running".clone_into(&mut key.state);
        }
        self.said = None;
        self.task = Some(task);
        self.pending = Some(Pending::Press(id.to_owned()));
    }
    fn result(&mut self, cx: &mut Context, id: &str) {
        self.drop_outstanding(cx);
        let task = cx.spawn(Task::Fetch {
            url: format!(
                "https://{}/deck/result?key={id}&token={}",
                self.host(),
                self.code
            ),
            offset: 0,
            max_bytes: 4096,
            credential: None,
            headers: vec![],
        });
        if task.is_none() {
            self.said = Some(STILL_TALKING.into());
            return;
        }
        self.said = None;
        self.task = task;
        self.pending = Some(Pending::Result(id.to_owned()));
    }

    /// The pairing screens' taps, and Pairing in the deck's top bar.
    fn pairing_action(&mut self, cx: &mut Context, a: ActionId) -> bool {
        if matches!(self.view, View::Address | View::Code) {
            if let Some(event) = self.entry.handle(a) {
                if let Typing::Submitted(text) = event {
                    self.submitted(cx, &text);
                }
                self.show(cx);
                return true;
            }
            if a == ActionId::BACK {
                // Back steps out of the typing: code to address, and address
                // to the deck that was working before Pairing was chosen.
                if self.view == View::Code {
                    self.view = View::Address;
                } else if let Some((address, code)) = self.previous.take() {
                    self.confirmed =
                        kobo_dial::confirms(self.confirmed_record.as_deref(), &address, &code);
                    self.address = address;
                    self.code = code;
                    self.view = View::Grid;
                    self.poll(cx);
                }
                self.entry_error = None;
                self.show(cx);
                return true;
            }
        }
        if a == action_id("enter-address") {
            // Opened with what is known, because the usual repair is a new
            // code for the same computer.
            let known = self
                .previous
                .as_ref()
                .map(|(address, _)| address.clone())
                .unwrap_or_default();
            // An address has no spaces and needs its dots and colon, so its
            // field opens on the keys the runtime keeps for addresses.
            self.entry.close();
            self.entry = TextEntry::new().address();
            self.entry.open_with(known);
            self.show(cx);
            return true;
        }
        if a == action_id("enter-code") {
            self.entry.close();
            self.entry = TextEntry::new();
            self.entry.open();
            self.show(cx);
            return true;
        }
        if a == action_id("repair") && self.view == View::Grid {
            self.change_pairing(cx);
            return true;
        }
        false
    }

    /// Run again under a result: the same press the key would have made,
    /// asking first when the key asks first.
    fn run_again(&mut self, cx: &mut Context, a: ActionId) -> bool {
        if a == action_id("run-again") && self.view == View::Result {
            if let Some(id) = self.result_key.take() {
                self.view = View::Grid;
                self.result = None;
                self.result_page = 0;
                let confirm = self
                    .deck
                    .pages
                    .iter()
                    .flat_map(|page| page.keys.iter())
                    .find(|key| key.id == id)
                    .map(|key| key.confirm);
                match confirm {
                    Some(true) => self.confirming = Some(id),
                    Some(false) => self.press(cx, &id, false),
                    None => {
                        self.said = Some(
                            "That pad changed on your computer. The deck is refreshing.".into(),
                        );
                        self.poll(cx);
                    }
                }
            }
            self.show(cx);
            return true;
        }
        false
    }

    /// Starts typing a new pairing, keeping the one in use to come back to.
    fn change_pairing(&mut self, cx: &mut Context) {
        if !self.address.is_empty() && self.address != "local" {
            self.previous = Some((self.address.clone(), self.code.clone()));
        }
        self.entry.close();
        self.entry_error = None;
        self.notice = None;
        self.said = None;
        self.view = View::Address;
        self.show(cx);
    }

    /// Takes a typed address or code. A refused one stays on its own step with
    /// the reason above it, instead of being saved and failing later as an
    /// unreachable computer.
    fn submitted(&mut self, cx: &mut Context, text: &str) {
        if self.view == View::Address {
            if let Some(address) = Self::accept_address(text) {
                self.address = address;
                self.entry_error = None;
                self.view = View::Code;
            } else {
                self.entry_error = Some("That is not an address. Enter the one kobo sidekick init printed, like 192.168.1.20.");
            }
            return;
        }
        let Some(code) = Self::accept_code(text) else {
            self.entry_error = Some("A pairing code is six letters and digits. Enter the one kobo sidekick init printed.");
            return;
        };
        self.code = code;
        // A pairing typed here names one host, whatever the computer wrote
        // before.
        self.hosts = kobo_dial::Hosts::one(self.address.clone());
        self.entry_error = None;
        self.previous = None;
        self.trouble = None;
        self.notice = None;
        self.said = None;
        // Confirmed only if the computer has answered this very address and
        // code before: whatever it said to another pairing does not count.
        self.confirmed =
            kobo_dial::confirms(self.confirmed_record.as_deref(), &self.address, &self.code);
        // What the last key did on the old pairing says nothing about this one.
        self.last = None;
        cx.store()
            .save(PAIRED, format!("{}|{}", self.address, self.code));
        self.view = View::Grid;
        // Whatever was in flight belongs to the old pairing.
        self.drop_outstanding(cx);
        self.watching = None;
        self.poll(cx);
    }

    fn restore_page(&mut self) {
        self.page = self
            .deck
            .pages
            .iter()
            .position(|p| Some(&p.name) == self.active_page.as_ref())
            .unwrap_or(0);
        if self.deck.pages.len() < 2 {
            self.tools_menu = false;
            self.page_menu = false;
        }
    }

    fn poll_landed(&mut self, cx: &mut Context, raw: &str) {
        if let Some(deck) = decode(raw) {
            self.notice = deck.error.clone();
            self.deck = deck;
            self.restore_page();
            cx.store().cache(CACHE, raw);
        }
        // A key this reader started has finished: read what it
        // said so the line under the deck acknowledges it,
        // without dragging the reader to the result screen.
        if let Some(watched) = self.watching.take() {
            let finished = self
                .deck
                .pages
                .iter()
                .flat_map(|page| page.keys.iter())
                .any(|key| key.id == watched && (key.state == "ok" || key.state == "failed"));
            if finished {
                self.task = cx.spawn(Task::Fetch {
                    url: format!(
                        "https://{}/deck/result?key={watched}&token={}",
                        self.host(),
                        self.code
                    ),
                    offset: 0,
                    max_bytes: 4096,
                    credential: None,
                    headers: vec![],
                });
                self.pending = Some(Pending::Note(watched));
            } else {
                self.watching = Some(watched);
            }
        }
        self.wait(cx);
    }

    /// Puts `trouble`'s advice in the banner if the banner is already
    /// saying why the computer did not answer, and leaves it alone if not.
    fn restate_banner(&mut self, trouble: Trouble) {
        let advising = self
            .notice
            .as_deref()
            .is_some_and(|notice| Trouble::ALL.iter().any(|known| known.advice() == notice));
        if advising {
            self.notice = Some(trouble.advice().into());
        }
    }

    /// Takes a request the computer did not answer.
    fn failed(&mut self, cx: &mut Context, pending: Option<Pending>, error: TaskError) {
        let trouble = Trouble::of(error);
        self.trouble = Some(trouble);
        // Still worth looking again, but not immediately: a computer
        // that is not there answers a request a second just as fast
        // as it answers none. After a press or a result read too:
        // the deck used to stop looking there, and its banner stayed
        // up after the computer came back until Refresh was tapped.
        self.wait(cx);
        match pending {
            // A tap that did not get through says so in the line
            // above the pads, which the tap does not move. No banner
            // goes up for it: that is left to the next look, as it is
            // when the computer goes away between taps. One already up
            // is brought up to date, so it does not say the computer
            // was slow beside a line saying it is not answering.
            Some(Pending::Press(id)) => {
                self.restate_banner(trouble);
                if let Some(key) = self
                    .deck
                    .pages
                    .iter_mut()
                    .flat_map(|page| page.keys.iter_mut())
                    .find(|key| key.id == id)
                {
                    "idle".clone_into(&mut key.state);
                }
                self.said = Some(format!(
                    "{} was not sent. {}",
                    self.label_of(&id),
                    self.connection()
                ));
            }
            Some(Pending::Result(id)) => {
                self.restate_banner(trouble);
                self.said = Some(format!(
                    "{}'s output did not arrive. {}",
                    self.label_of(&id),
                    self.connection()
                ));
            }
            _ => self.notice = Some(trouble.advice().into()),
        }
    }

    fn note_landed(&mut self, cx: &mut Context, id: &str, raw: &str) {
        if let Some(result) = decode_result(raw) {
            let label = self
                .deck
                .pages
                .iter()
                .flat_map(|page| page.keys.iter())
                .find(|key| key.id == id)
                .map_or_else(|| "Command".to_owned(), |key| key.label.clone());
            self.last = Some(summarise(&label, &result));
        }
        self.wait(cx);
    }
}
impl KoboApp for App {
    fn home_display(&self) -> Option<kobo_sdk::HomeDisplay> {
        (!matches!(self.view, View::Opening)).then(|| {
            let pages = self.deck.pages.len();
            let keys: usize = self.deck.pages.iter().map(|p| p.keys.len()).sum();
            kobo_sdk::HomeDisplay::new(
                "Computer controls",
                format!("{keys} {}", if keys == 1 { "key" } else { "keys" }),
                format!("{pages} {}", if pages == 1 { "page" } else { "pages" }),
            )
        })
    }

    fn on_start(&mut self, cx: &mut Context) {
        // The hosts first, so they are in hand when the pairing arrives and
        // its first look goes out.
        cx.store().load(ACTIVE_PAGE);
        cx.store().load(HOSTS);
        cx.store().load(CONFIRMED);
        cx.store().load(PAIRED);
        cx.store().load_cached(CACHE);
        self.show(cx);
    }
    fn on_store(&mut self, cx: &mut Context, result: StoreResult) {
        if let StoreResult::Loaded { key, value } = result {
            if key == ACTIVE_PAGE {
                self.active_page = value.and_then(|raw| String::from_utf8(raw).ok());
                self.restore_page();
                if self.view == View::Grid {
                    self.show(cx);
                }
                return;
            }
            if key == HOSTS {
                self.hosts_record = value;
                return;
            }
            if key == CONFIRMED {
                self.confirmed_record = value;
                return;
            }
            if key == PAIRED {
                // Both halves are trimmed and a bare address gets the port,
                // so a pairing saved by an older Deck, or written by the
                // computer, opens the same way a freshly typed one does.
                let remembered = value
                    .and_then(|v| String::from_utf8(v).ok())
                    .and_then(|raw| {
                        let (address, code) = raw.split_once('|')?;
                        let code = code.trim();
                        if address.trim() == "local" {
                            return Some(("local".to_owned(), code.to_owned()));
                        }
                        Some((Self::accept_address(address)?, code.to_owned()))
                    })
                    .filter(|(_, code)| !code.is_empty());
                if let Some((address, code)) = remembered {
                    self.hosts = kobo_dial::Hosts::paired(
                        &address,
                        self.hosts_record.as_deref(),
                        Self::accept_address,
                    );
                    self.confirmed =
                        kobo_dial::confirms(self.confirmed_record.as_deref(), &address, &code);
                    self.address = address;
                    self.code = code;
                    self.view = View::Grid;
                    self.poll(cx);
                } else if self.view == View::Opening {
                    self.view = View::Address;
                }
            } else if key == cache_key(CACHE) {
                if let Some(raw) = value.and_then(|v| String::from_utf8(v).ok()) {
                    if let Some(deck) = decode(&raw) {
                        self.deck = deck;
                        self.restore_page();
                    }
                }
            }
            self.show(cx);
        }
    }
    fn on_foreground(&mut self, cx: &mut Context) {
        match self.view {
            // A look that was cancelled while the panel was elsewhere would
            // otherwise leave a deck that never updates again.
            View::Grid if self.task.is_none() => self.poll(cx),
            // `kobo sidekick init` may have paired this reader, or `kobo deck
            // push` left a preview, while Deck sat on its pairing screen. The
            // pads come with it: without them a preview opened on an empty
            // grid until Deck was restarted.
            View::Address if self.previous.is_none() && !self.entry.is_open() => {
                cx.store().load(HOSTS);
                cx.store().load(CONFIRMED);
                cx.store().load(PAIRED);
                cx.store().load_cached(CACHE);
            }
            _ => {}
        }
    }
    fn on_task(&mut self, cx: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.task != Some(task) {
            return;
        }
        self.task = None;
        let pending = self.pending.take();
        match outcome {
            TaskOutcome::Completed(bytes) => {
                if !matches!(pending, Some(Pending::Wait) | None) {
                    self.host_answered(cx);
                }
                if self.trouble.take().is_some() {
                    self.notice = None;
                    // A press that did not reach the computer is old news
                    // once the computer answers again.
                    self.said = None;
                }
                let raw = String::from_utf8_lossy(&bytes).into_owned();
                match pending {
                    Some(Pending::Poll) => {
                        self.poll_landed(cx, &raw);
                    }
                    Some(Pending::Wait) => self.poll(cx),
                    Some(Pending::Press(id)) => {
                        let outcome = kobo_json::parse(&raw)
                            .ok()
                            .and_then(|value| {
                                value
                                    .get("outcome")
                                    .and_then(kobo_json::Value::as_str)
                                    .map(str::to_owned)
                            })
                            .unwrap_or_else(|| "gone".to_owned());
                        match outcome.as_str() {
                            "started" => {
                                self.said = None;
                                self.watching = Some(id);
                            }
                            "needs-confirm" => self.confirming = Some(id),
                            "busy" => self.said = Some("That command is still running.".into()),
                            "full" => {
                                self.said = Some(
                                    "Four commands are already running. Tap again when one finishes."
                                        .into(),
                                );
                            }
                            // Too long for the line, and only fixed on the
                            // computer, so it is said where it has to be
                            // closed.
                            "unavailable" => {
                                self.dialog = Some(("Your computer has no deck", NO_DECK));
                            }
                            _ => {
                                self.said = Some(
                                    "That pad changed on your computer. The deck is refreshing."
                                        .into(),
                                );
                            }
                        }
                        self.poll(cx);
                    }
                    Some(Pending::Note(id)) => {
                        self.note_landed(cx, &id, &raw);
                    }
                    Some(Pending::Result(id)) => {
                        if let Some(result) = decode_result(&raw) {
                            let label = self
                                .deck
                                .pages
                                .iter()
                                .flat_map(|page| page.keys.iter())
                                .find(|key| key.id == id)
                                .map_or_else(|| "Command".to_owned(), |key| key.label.clone());
                            self.last = Some(summarise(&label, &result));
                            self.result = Some((label, result));
                            self.result_key = Some(id);
                            self.result_page = 0;
                            self.view = View::Result;
                        } else {
                            self.said = Some("That result is no longer available.".into());
                        }
                    }
                    None => {}
                }
            }
            TaskOutcome::Failed(error) if self.looked_elsewhere(cx, pending.as_ref(), error) => {}
            TaskOutcome::Failed(error) => self.failed(cx, pending, error),
            TaskOutcome::Cancelled => {}
        }
        self.show(cx);
    }
    fn on_page_turn(&mut self, cx: &mut Context, forward: bool) {
        if self.page_menu {
            self.on_action(
                cx,
                action_id(if forward { "pages-next" } else { "pages-prev" }),
            );
        } else if self.view == View::Result {
            self.on_action(
                cx,
                action_id(if forward {
                    "result-next"
                } else {
                    "result-previous"
                }),
            );
        }
    }
    fn on_action(&mut self, cx: &mut Context, a: ActionId) {
        if self.page_controls(a) {
            self.show(cx);
            return;
        }
        if a == action_id("pair-preview") && self.address == "local" {
            self.view = View::Address;
            self.notice = None;
            self.show(cx);
            return;
        }
        if a == action_id(CLOSE_DIALOG) {
            self.dialog = None;
            self.show(cx);
            return;
        }
        if self.pairing_action(cx, a) || self.run_again(cx, a) {
            return;
        }
        if a == action_id("confirm-run") {
            if let Some(id) = self.confirming.take() {
                self.press(cx, &id, true);
            }
            self.show(cx);
            return;
        }
        if a == action_id("cancel-run") {
            self.confirming = None;
            self.show(cx);
            return;
        }
        if a == action_id("retry") {
            self.notice = None;
            self.said = None;
            self.poll(cx);
            self.show(cx);
            return;
        }
        if self.view == View::Result
            && (a == action_id("result-previous") || a == action_id("result-next"))
        {
            let last = self.result_pages(cx).len().saturating_sub(1);
            let current = self.result_page.min(last);
            self.result_page = if a == action_id("result-next") {
                current.saturating_add(1).min(last)
            } else {
                current.saturating_sub(1)
            };
            self.show(cx);
            return;
        }
        if a == action_id("back") || (a == ActionId::BACK && self.view == View::Result) {
            self.view = View::Grid;
            self.result = None;
            self.result_key = None;
            self.result_page = 0;
            self.poll(cx);
            self.show(cx);
            return;
        }
        for (index, page) in self.deck.pages.iter().enumerate() {
            if a == action_id(&format!("page-{}", page.name))
                || a == action_id(&format!("switch-{index}"))
            {
                self.active_page = Some(page.name.clone());
                cx.store().save(ACTIVE_PAGE, page.name.clone());
                self.said = None;
                self.page = index;
                self.last = None;
                self.show(cx);
                return;
            }
            for key in &page.keys {
                if a == action_id(&format!("press-{}", key.id)) {
                    if self.address == "local" {
                        // A preview runs nothing, so a pad that asks first
                        // has nothing to ask about.
                        let id = key.id.clone();
                        self.press(cx, &id, false);
                    } else if key.state == "running" {
                        self.said = Some("That command is still running.".into());
                    } else if key.state == "failed" || key.state == "ok" {
                        // A key that has already run opens what it said. It
                        // used to do that only when it had failed, so the
                        // output of everything that worked was unreachable.
                        let id = key.id.clone();
                        self.result(cx, &id);
                    } else if key.confirm {
                        self.confirming = Some(key.id.clone());
                    } else {
                        let id = key.id.clone();
                        self.press(cx, &id, false);
                    }
                    self.show(cx);
                    return;
                }
            }
        }
    }
}
/// One line about what a command did, for the deck to carry under its keys.
fn summarise(label: &str, result: &RunResult) -> String {
    match (result.status.as_str(), result.exit) {
        ("running", _) => format!("{label} is still running."),
        ("ok", Some(0) | None) => format!("{label} finished."),
        ("ok", Some(exit)) => format!("{label} finished, exit {exit}."),
        (_, Some(exit)) => format!("{label} failed, exit {exit}. Tap it to read the output."),
        _ => format!("{label} failed. Tap it to read the output."),
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("deck", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("deck: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{summarise, App, Pending, View, BETWEEN_LOOKS, CONFIRMED, HOSTS, PAIRED};
    use crate::model::{decode, RunResult};
    use kobo_sdk::{
        action_id, ActionId, AppRunner, Command, StoreResult, Task, TaskError, TaskId, TaskOutcome,
    };

    const LAYOUT: &str = r#"{"version":"2","pages":[{"name":"Build","keys":[
        {"id":"test","label":"Test","detail":"cargo test","confirm":false,"state":"idle"},
        {"id":"deploy","label":"Deploy","detail":"ship it","confirm":true,"state":"idle"}]}]}"#;

    #[test]
    fn static_preview_does_not_dispatch_a_command_or_claim_it_is_running() {
        let mut app = App {
            address: "local".into(),
            ..App::default()
        };
        let mut context = kobo_sdk::Context::default();
        app.press(&mut context, "fixture-pad", false);
        assert!(context.take_commands().is_empty());
        assert!(app.task.is_none());
        assert!(app.pending.is_none());
        assert!(app.said.as_deref().unwrap().contains("Preview only"));
    }

    /// A deck paired with a computer, with the layout that computer sent.
    fn paired() -> (AppRunner<App>, Vec<Command>) {
        let mut runner = AppRunner::new(App::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: Some(b"192.168.1.5:8080|code".to_vec()),
        });
        let task = runner.app().task.expect("the deck asked for its keys");
        let commands =
            runner.task_outcome(task, TaskOutcome::Completed(LAYOUT.as_bytes().to_vec()));
        (runner, commands)
    }

    /// What a batch of commands started, if it started anything.
    fn started(commands: &[Command]) -> Option<Task> {
        commands.iter().rev().find_map(|command| match command {
            Command::Spawn { work, .. } => Some(work.clone()),
            _ => None,
        })
    }

    /// The identifier of whatever is in flight.
    fn in_flight(runner: &AppRunner<App>) -> Option<TaskId> {
        runner.app().task
    }

    #[test]
    fn the_deck_says_which_computer_it_is_talking_to_and_whether_it_is_answering() {
        let (runner, _) = paired();
        let said = runner.app().connection();
        assert!(said.contains("192.168.1.5:8080"), "{said}");
        assert!(said.starts_with("Paired"), "{said}");

        let unreachable = App {
            address: "192.168.1.5:8080".into(),
            trouble: Some(super::Trouble::Unreachable),
            ..App::default()
        };
        assert!(unreachable.connection().contains("not answering"));

        let local = App {
            address: "local".into(),
            ..App::default()
        };
        assert!(local.connection().contains("Preview only"));
        assert!(App::default().connection().contains("Not paired"));
    }

    #[test]
    fn the_deck_waits_between_looks_rather_than_asking_again_at_once() {
        // It used to ask the moment an answer landed: three hundred and
        // seventy requests went out in the ten seconds it took to notice,
        // which on a device whose radio is the largest draw on the battery is
        // a way to flatten a charge while nothing is happening.
        let (runner, commands) = paired();
        let waiting = started(&commands).expect("something was started after the deck arrived");
        assert_eq!(
            waiting,
            Task::Sleep {
                seconds: BETWEEN_LOOKS
            },
            "the deck asked the computer again immediately"
        );
        assert_eq!(runner.app().pending, Some(Pending::Wait));
    }

    #[test]
    fn a_started_key_is_acknowledged_under_the_deck_when_it_finishes() {
        let (mut runner, _) = paired();
        runner.action(action_id("press-test"));
        let post = in_flight(&runner).expect("the press went out");
        runner.task_outcome(
            post,
            TaskOutcome::Completed(br#"{"outcome":"started"}"#.to_vec()),
        );
        assert_eq!(runner.app().watching.as_deref(), Some("test"));
        let poll = in_flight(&runner).expect("the deck looked again after the start");
        let finished = r#"{"version":"3","pages":[{"name":"Build","keys":[
            {"id":"test","label":"Test","detail":"cargo test","confirm":false,"state":"ok"},
            {"id":"deploy","label":"Deploy","detail":"ship it","confirm":true,"state":"idle"}]}]}"#;
        let commands =
            runner.task_outcome(poll, TaskOutcome::Completed(finished.as_bytes().to_vec()));
        let note = started(&commands).expect("the deck asked what the key said");
        match note {
            Task::Fetch { url, .. } => assert!(url.contains("/deck/result?key=test"), "{url}"),
            other => panic!("expected a result fetch, started {other:?}"),
        }
        assert_eq!(runner.app().pending, Some(Pending::Note("test".into())));
        let note_task = in_flight(&runner).expect("the result read is in flight");
        runner.task_outcome(
            note_task,
            TaskOutcome::Completed(
                br#"{"status":"ok","exit":0,"tail":"deck companion check passed"}"#.to_vec(),
            ),
        );
        assert_eq!(runner.app().last.as_deref(), Some("Test finished."));
        assert_eq!(
            runner.app().view,
            View::Grid,
            "the note must not drag the reader off the grid"
        );
    }

    #[test]
    fn a_pad_pressed_between_looks_stops_the_wait_rather_than_leaving_it_running() {
        let (mut runner, _) = paired();
        let waiting = in_flight(&runner).expect("the deck is waiting between looks");
        let commands = runner.action(action_id("press-test"));
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Cancel(task) if *task == waiting)),
            "the wait was left running under the press"
        );
        assert!(matches!(started(&commands), Some(Task::Post { .. })));
    }

    #[test]
    fn after_a_press_the_computer_did_not_answer_the_deck_keeps_looking_for_it() {
        let (mut runner, _) = paired();
        runner.action(action_id("press-test"));
        let post = in_flight(&runner).expect("the press went out");
        let commands = runner.task_outcome(post, TaskOutcome::Failed(TaskError::Unreachable));
        // Said in the line above the pads, which the press does not move.
        assert_eq!(
            runner.app().said.as_deref(),
            Some("Test was not sent. 192.168.1.5:8080 is not answering.")
        );
        assert_eq!(runner.app().notice, None, "a banner went up over the pads");
        assert_eq!(
            started(&commands),
            Some(Task::Sleep {
                seconds: BETWEEN_LOOKS
            }),
            "the deck stopped looking for its computer"
        );
        // The next look that lands takes the banner down.
        let waiting = in_flight(&runner).expect("waiting to look again");
        runner.task_outcome(waiting, TaskOutcome::Completed(Vec::new()));
        let poll = in_flight(&runner).expect("looked again");
        runner.task_outcome(poll, TaskOutcome::Completed(LAYOUT.as_bytes().to_vec()));
        assert_eq!(runner.app().trouble, None);
        assert_eq!(runner.app().notice, None);
        assert_eq!(runner.app().said, None);
    }

    /// Where every pad sits on the panel.
    fn pad_places(app: &App) -> Vec<kobo_ui::Rect> {
        let layout = app.screen(&kobo_sdk::Context::default()).layout_with(
            &kobo_sdk::CLARA_BW_METRICS,
            &kobo_sdk::Chrome::measuring(true),
        );
        ["press-test", "press-deploy"]
            .iter()
            .map(|pad| layout.rect_of_action(action_id(pad)).expect("a pad"))
            .collect()
    }

    /// A tapped preview pad used to swap the line above the pads for a
    /// banner, which pushed every pad down under the finger.
    #[test]
    fn a_tapped_preview_pad_answers_in_the_line_and_moves_nothing() {
        let mut runner = AppRunner::new(App {
            address: "local".into(),
            view: View::Grid,
            deck: decode(LAYOUT).expect("a layout"),
            ..App::default()
        });
        let before = pad_places(runner.app());
        runner.action(action_id("press-test"));
        assert_eq!(runner.app().said.as_deref(), Some(super::PREVIEW_PRESS));
        assert_eq!(runner.app().notice, None);
        assert_eq!(pad_places(runner.app()), before);
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(drawn.contains(super::PREVIEW_PRESS), "{drawn}");
    }

    /// With the banner already saying the computer is not answering, a press
    /// that could not be sent used to change nothing on the panel at all.
    #[test]
    fn a_press_that_did_not_get_through_says_so_with_the_pads_still() {
        let (mut runner, _) = paired();
        runner.action(action_id("retry"));
        let look = in_flight(&runner).expect("a look");
        runner.task_outcome(look, TaskOutcome::Failed(TaskError::Unreachable));
        let before = pad_places(runner.app());
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(drawn.contains("Your computer is not answering."), "{drawn}");
        runner.action(action_id("press-test"));
        let post = in_flight(&runner).expect("the press went out");
        runner.task_outcome(post, TaskOutcome::Failed(TaskError::Unreachable));
        assert_eq!(pad_places(runner.app()), before);
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(
            drawn.contains("Test was not sent. 192.168.1.5:8080 is not answering."),
            "{drawn}"
        );
        // A banner already up is brought up to date with the press, so it
        // never says the computer was slow beside a line saying it is gone.
        runner.action(action_id("retry"));
        let look = in_flight(&runner).expect("a look");
        runner.task_outcome(look, TaskOutcome::Failed(TaskError::TimedOut));
        runner.action(action_id("press-test"));
        let post = in_flight(&runner).expect("the press went out");
        runner.task_outcome(post, TaskOutcome::Failed(TaskError::Unreachable));
        assert!(runner
            .app()
            .notice
            .as_deref()
            .is_some_and(|notice| notice.starts_with("Your computer is not answering.")));
    }

    /// A press the computer has no deck for needs something done on the
    /// computer, so it is said in a dialogue that is closed, not a banner.
    #[test]
    fn a_press_the_computer_has_no_deck_for_opens_a_dialogue_with_one_way_out() {
        let (mut runner, _) = paired();
        let before = pad_places(runner.app());
        runner.action(action_id("press-test"));
        let post = in_flight(&runner).expect("the press went out");
        runner.task_outcome(
            post,
            TaskOutcome::Completed(br#"{"outcome":"unavailable"}"#.to_vec()),
        );
        assert_eq!(runner.app().notice, None);
        let screen = runner.app().screen(&kobo_sdk::Context::default());
        let overlay = screen.overlay.as_ref().expect("a dialogue");
        assert_eq!(overlay.title, "Your computer has no deck");
        assert_eq!(pad_places(runner.app()), before);
        runner.action(action_id(super::CLOSE_DIALOG));
        assert!(runner
            .app()
            .screen(&kobo_sdk::Context::default())
            .overlay
            .is_none());
    }

    /// A pairing the computer has never answered is not called paired, and
    /// the first answer is written down so a restart still knows.
    #[test]
    fn a_pairing_is_not_confirmed_until_the_computer_answers_and_stays_confirmed() {
        let mut runner = AppRunner::new(App::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: Some(b"127.0.0.1:9331|abc234".to_vec()),
        });
        assert_eq!(
            runner.app().pairing(),
            "Pairing with 127.0.0.1:9331 · Not confirmed yet"
        );
        let look = in_flight(&runner).expect("a look");
        runner.task_outcome(look, TaskOutcome::Failed(TaskError::Unreachable));
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(drawn.contains("Not confirmed yet"), "{drawn}");
        assert!(!drawn.contains("Paired with"), "{drawn}");
        let waiting = in_flight(&runner).expect("waiting to look again");
        runner.task_outcome(waiting, TaskOutcome::Completed(Vec::new()));
        assert!(!runner.app().confirmed, "a pause is not an answer");
        let look = in_flight(&runner).expect("a look");
        let commands =
            runner.task_outcome(look, TaskOutcome::Completed(LAYOUT.as_bytes().to_vec()));
        assert_eq!(runner.app().pairing(), "Paired with 127.0.0.1:9331.");
        let saved = commands
            .iter()
            .find_map(|command| match command {
                Command::Store(kobo_sdk::StoreRequest::Save { key, value }) if key == CONFIRMED => {
                    Some(value.clone())
                }
                _ => None,
            })
            .expect("the confirmation was written down");

        // After a restart the record is read before the pairing.
        let mut runner = AppRunner::new(App::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: CONFIRMED.into(),
            value: Some(saved.clone()),
        });
        runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: Some(b"127.0.0.1:9331|abc234".to_vec()),
        });
        assert_eq!(runner.app().pairing(), "Paired with 127.0.0.1:9331.");

        // A new code for the same computer is a new pairing.
        let mut runner = AppRunner::new(App::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: CONFIRMED.into(),
            value: Some(saved),
        });
        runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: Some(b"127.0.0.1:9331|xyz789".to_vec()),
        });
        assert!(runner.app().pairing().ends_with("Not confirmed yet"));
    }

    #[test]
    fn a_new_pairing_lets_go_of_the_request_still_out_to_the_old_computer() {
        let (mut runner, _) = paired();
        let waiting = in_flight(&runner).expect("the deck is waiting between looks");
        runner.task_outcome(waiting, TaskOutcome::Completed(Vec::new()));
        let old_look = in_flight(&runner).expect("a look at the old computer is out");
        runner.action(action_id("repair"));
        runner.action(action_id("enter-address"));
        runner.app_mut().view = View::Code;
        let mut context = kobo_sdk::Context::default();
        runner.app_mut().submitted(&mut context, "abc234");
        let commands = context.take_commands();
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Cancel(task) if *task == old_look)),
            "the old computer was still being dialled"
        );
    }

    #[test]
    fn a_key_that_asks_first_does_not_run_until_it_is_answered() {
        let (mut runner, _) = paired();
        let asked = runner.action(action_id("press-deploy"));
        assert_eq!(runner.app().confirming.as_deref(), Some("deploy"));
        assert!(
            !matches!(started(&asked), Some(Task::Post { .. })),
            "a command that asks first was sent before it was answered"
        );
        let cancelled = runner.action(action_id("cancel-run"));
        assert_eq!(runner.app().confirming, None);
        assert!(
            !matches!(started(&cancelled), Some(Task::Post { .. })),
            "cancelling ran it anyway"
        );

        runner.action(action_id("press-deploy"));
        let confirmed = runner.action(action_id("confirm-run"));
        assert!(
            matches!(started(&confirmed), Some(Task::Post { .. })),
            "answering the question did not run it"
        );
    }

    #[test]
    fn a_key_that_has_run_opens_what_it_said() {
        // It used to do that only when the command had failed, so everything
        // that worked said nothing at all.
        let (mut runner, _) = paired();
        for key in runner
            .app_mut()
            .deck
            .pages
            .iter_mut()
            .flat_map(|page| page.keys.iter_mut())
        {
            "ok".clone_into(&mut key.state);
        }
        runner.action(action_id("press-test"));
        let task = in_flight(&runner).expect("the deck asked what the command said");
        runner.task_outcome(
            task,
            TaskOutcome::Completed(
                br#"{"status":"ok","exit":0,"tail":"14 tests passed"}"#.to_vec(),
            ),
        );
        assert_eq!(runner.app().view, View::Result);
        assert_eq!(runner.app().last.as_deref(), Some("Test finished."));
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(drawn.contains("14 tests passed"), "{drawn}");
    }

    #[test]
    fn a_bare_address_is_dialled_on_the_helpers_port() {
        assert_eq!(
            App::accept_address(" 192.168.1.20 ").as_deref(),
            Some("192.168.1.20:9331")
        );
        assert_eq!(
            App::accept_address("192.168.1.20:9400").as_deref(),
            Some("192.168.1.20:9400")
        );
        assert_eq!(
            App::accept_address("https://studio.local/").as_deref(),
            Some("studio.local:9331")
        );
        assert_eq!(
            App::accept_address("[fe80::1]").as_deref(),
            Some("[fe80::1]:9331")
        );
        assert_eq!(App::accept_address("not an/address"), None);
        assert_eq!(App::accept_code(" ABC234 ").as_deref(), Some("abc234"));
        assert_eq!(App::accept_code("abc"), None);
    }

    const AT_HOME: &str = "192.168.1.5:9331";
    const ANYWHERE: &str = "studio.example.ts.net:9331";

    /// Deck opened on what `kobo sidekick init` writes for a computer on a
    /// tailnet, with `hosts` as the hosts record.
    fn paired_at_both(hosts: &str) -> AppRunner<App> {
        let mut runner = AppRunner::new(App::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: HOSTS.into(),
            value: Some(hosts.as_bytes().to_vec()),
        });
        runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: Some(format!("{AT_HOME}|abc234").into_bytes()),
        });
        runner
    }

    fn looked_at(commands: &[Command]) -> Option<String> {
        match started(commands) {
            Some(Task::Fetch { url, .. }) => Some(url),
            _ => None,
        }
    }

    #[test]
    fn a_computer_not_at_its_first_host_is_looked_for_at_the_other_at_once() {
        let mut runner = paired_at_both(&format!("{AT_HOME}\n{ANYWHERE}"));
        assert_eq!(runner.app().host(), AT_HOME);
        let look = in_flight(&runner).expect("a look");
        let commands = runner.task_outcome(look, TaskOutcome::Failed(TaskError::Unreachable));
        let url = looked_at(&commands).expect("the other host is asked, without a pause");
        assert!(
            url.starts_with(&format!("https://{ANYWHERE}/deck?")),
            "{url}"
        );
        assert_eq!(runner.app().trouble, None, "nothing is said yet");
        let look = in_flight(&runner).expect("a look at the other host");
        let commands =
            runner.task_outcome(look, TaskOutcome::Completed(LAYOUT.as_bytes().to_vec()));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                if key == HOSTS && value == format!("{ANYWHERE}\n{AT_HOME}").as_bytes()
        )));
        // A press goes where the deck was last answered.
        let commands = runner.action(action_id("press-test"));
        match started(&commands) {
            Some(Task::Post { url, .. }) => {
                assert!(
                    url.starts_with(&format!("https://{ANYWHERE}/deck/press?")),
                    "{url}"
                );
            }
            other => panic!("expected the press, got {other:?}"),
        }
    }

    #[test]
    fn a_press_the_computer_did_not_answer_is_never_sent_to_the_other_host() {
        let mut runner = paired_at_both(&format!("{AT_HOME}\n{ANYWHERE}"));
        let look = in_flight(&runner).expect("a look");
        runner.task_outcome(look, TaskOutcome::Completed(LAYOUT.as_bytes().to_vec()));
        runner.action(action_id("press-test"));
        let post = in_flight(&runner).expect("the press went out");
        let commands = runner.task_outcome(post, TaskOutcome::Failed(TaskError::Unreachable));
        assert_eq!(
            started(&commands),
            Some(Task::Sleep {
                seconds: BETWEEN_LOOKS
            })
        );
    }

    #[test]
    fn a_refused_code_or_a_slow_computer_is_said_rather_than_taken_elsewhere() {
        for error in [
            TaskError::Unauthorized,
            TaskError::TimedOut,
            TaskError::Offline,
        ] {
            let mut runner = paired_at_both(&format!("{AT_HOME}\n{ANYWHERE}"));
            let look = in_flight(&runner).expect("a look");
            let commands = runner.task_outcome(look, TaskOutcome::Failed(error));
            assert_eq!(
                started(&commands),
                Some(Task::Sleep {
                    seconds: BETWEEN_LOOKS
                }),
                "{error:?}"
            );
            assert!(runner.app().trouble.is_some(), "{error:?}");
        }
    }

    #[test]
    fn a_pairing_without_a_hosts_record_or_with_another_computers_looks_at_one_host() {
        for hosts in ["", "10.0.0.4:9331\nother.example.ts.net:9331"] {
            let mut runner = paired_at_both(hosts);
            let look = in_flight(&runner).expect("a look");
            let commands = runner.task_outcome(look, TaskOutcome::Failed(TaskError::Unreachable));
            assert_eq!(
                started(&commands),
                Some(Task::Sleep {
                    seconds: BETWEEN_LOOKS
                }),
                "{hosts:?}"
            );
        }
    }

    #[test]
    fn the_pairing_an_older_deck_reads_is_unchanged_when_there_are_two_hosts() {
        // An older Deck reads `address|code` alone and never asks for the
        // hosts, which live under their own key.
        let record = format!("{AT_HOME}|abc234");
        let (address, code) = record.split_once('|').expect("one bar");
        assert_eq!(App::accept_address(address).as_deref(), Some(AT_HOME));
        assert_eq!(code.trim(), "abc234");
    }

    #[test]
    fn a_pairing_saved_without_a_port_still_connects() {
        let mut runner = AppRunner::new(App::default());
        runner.start();
        let commands = runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: Some(b"192.168.1.5|abc234\n".to_vec()),
        });
        match started(&commands) {
            Some(Task::Fetch { url, .. }) => {
                assert!(url.starts_with("https://192.168.1.5:9331/deck?"), "{url}");
                assert!(url.ends_with("token=abc234"), "{url}");
            }
            other => panic!("expected the deck to be fetched, started {other:?}"),
        }
    }

    #[test]
    fn each_failure_names_its_own_cause_and_fix() {
        let (mut runner, _) = paired();
        let cases = [
            (TaskError::Unauthorized, "pairing code", "refused"),
            (TaskError::NotFound, "kobo deck init", "no deck"),
            (TaskError::Unreachable, "kobo sidekick run", "not answering"),
            (TaskError::Offline, "Wi-Fi", "not on Wi-Fi"),
            (TaskError::TimedOut, "asleep", "slow"),
        ];
        let mut seen = Vec::new();
        for (error, advice, line) in cases {
            runner.action(action_id("retry"));
            let task = in_flight(&runner).expect("a look is in flight");
            runner.task_outcome(task, TaskOutcome::Failed(error));
            let notice = runner.app().notice.clone().expect("a notice");
            assert!(notice.contains(advice), "{error:?}: {notice}");
            assert!(runner.app().connection().contains(line), "{error:?}");
            assert!(!seen.contains(&notice), "two causes share {notice}");
            seen.push(notice);
        }
        // A pairing problem is never blamed on the network or the address.
        assert!(!seen[0].contains("Wi-Fi") && !seen[0].contains("not answering"));
    }

    #[test]
    fn a_rejected_code_no_longer_shows_paired_on_a_previously_confirmed_deck() {
        let (mut runner, _) = paired();
        runner.action(action_id("retry"));
        let task = in_flight(&runner).unwrap();
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(drawn.contains("Computer: 192.168.1.5:8080"), "{drawn}");
        assert!(drawn.contains("pairing code"), "{drawn}");
        assert!(!drawn.contains("Paired with"), "{drawn}");
    }

    #[test]
    fn an_offline_deck_says_it_is_not_on_wi_fi_once() {
        let (mut runner, _) = paired();
        runner.action(action_id("retry"));
        let task = in_flight(&runner).expect("a look is in flight");
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Offline));
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert_eq!(drawn.matches("not on Wi-Fi").count(), 1, "{drawn}");
        assert!(drawn.contains("Paired with 192.168.1.5:8080."), "{drawn}");
    }

    #[test]
    fn change_pairing_starts_from_the_deck_and_back_returns_to_it() {
        let (mut runner, _) = paired();
        runner.action(action_id("repair"));
        assert_eq!(runner.app().view, View::Address);
        runner.action(action_id("enter-address"));
        assert_eq!(runner.app().entry.text(), "192.168.1.5:8080");
        runner.cancel_text();
        runner.action(ActionId::BACK);
        assert_eq!(runner.app().view, View::Grid);
        assert_eq!(runner.app().code, "code");
    }

    #[test]
    fn the_address_opens_on_the_address_keys_and_both_fields_say_where_their_answer_comes_from() {
        let (mut runner, _) = paired();
        runner.action(action_id("repair"));
        let asked = runner.action(action_id("enter-address"));
        let Some(kobo_sdk::DeviceRequest::TypeText { kind, hint, .. }) =
            kobo_sdk::keyboard::testing::asked(&asked)
        else {
            panic!("the reader's keyboard was not asked for the address")
        };
        assert_eq!(*kind, kobo_sdk::FieldKind::Address);
        assert!(hint.contains("kobo sidekick init"), "{hint}");
        runner.type_text("192.168.1.9");
        let asked = runner.action(action_id("enter-code"));
        let Some(kobo_sdk::DeviceRequest::TypeText { kind, hint, .. }) =
            kobo_sdk::keyboard::testing::asked(&asked)
        else {
            panic!("the reader's keyboard was not asked for the code")
        };
        assert_eq!(*kind, kobo_sdk::FieldKind::Text);
        assert!(hint.contains("six letters and digits"), "{hint}");
        runner.type_text("NEW234");
        assert_eq!(runner.app().view, View::Grid);
    }

    #[test]
    fn a_new_code_typed_after_change_pairing_is_saved_and_used() {
        let (mut runner, _) = paired();
        runner.action(action_id("repair"));
        runner
            .app_mut()
            .submitted(&mut kobo_sdk::Context::default(), "192.168.1.9");
        assert_eq!(runner.app().view, View::Code);
        let mut context = kobo_sdk::Context::default();
        runner.app_mut().submitted(&mut context, "zz");
        assert!(runner.app().entry_error.is_some(), "a short code was taken");
        runner.app_mut().submitted(&mut context, "NEW234");
        assert_eq!(runner.app().view, View::Grid);
        let saved = context.take_commands().into_iter().any(|command| {
            matches!(
                command,
                Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                    if key == PAIRED && value == b"192.168.1.9:9331|new234"
            )
        });
        assert!(saved, "the new pairing was not saved");
    }

    #[test]
    fn a_finished_key_can_be_run_again_from_its_result() {
        let (mut runner, _) = paired();
        for key in runner
            .app_mut()
            .deck
            .pages
            .iter_mut()
            .flat_map(|page| page.keys.iter_mut())
        {
            "ok".clone_into(&mut key.state);
        }
        runner.action(action_id("press-test"));
        let task = in_flight(&runner).expect("the result read");
        runner.task_outcome(
            task,
            TaskOutcome::Completed(br#"{"status":"ok","exit":0,"tail":"done"}"#.to_vec()),
        );
        assert_eq!(runner.app().view, View::Result);
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(drawn.contains("Run again"), "{drawn}");
        let commands = runner.action(action_id("run-again"));
        match started(&commands) {
            Some(Task::Post { url, body, .. }) => {
                assert!(url.contains("/deck/press"), "{url}");
                assert!(body.contains("\"confirmed\":false"), "{body}");
            }
            other => panic!("Run again did not press the key: {other:?}"),
        }
        assert_eq!(runner.app().view, View::Grid);
    }

    #[test]
    fn a_full_computer_is_told_apart_from_a_busy_key() {
        let (mut runner, _) = paired();
        runner.action(action_id("press-test"));
        let post = in_flight(&runner).expect("the press went out");
        runner.task_outcome(
            post,
            TaskOutcome::Completed(br#"{"outcome":"full"}"#.to_vec()),
        );
        let said = runner.app().said.clone().unwrap_or_default();
        assert!(said.contains("Four commands"), "{said}");
    }

    #[test]
    fn pairing_screens_fit_the_panel_at_every_text_size() {
        use kobo_ui::{Chrome, DisplayMetrics, TextScale, CLARA_BW_METRICS};
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            };
            // Built through a runner, as on a reader. The runner installs the
            // face the runtime measures with; without one, a run that reached
            // this test first measured in the bitmap fallback and passed a
            // screen that ran off the panel in the real face.
            let runner = kobo_sdk::AppRunner::with_metrics(App::default(), metrics);
            let context = runner.context();
            for (view, error) in [
                (View::Address, None),
                (View::Address, Some("That is not an address. Enter the one kobo sidekick init printed, like 192.168.1.20.")),
                (View::Code, Some("A pairing code is six letters and digits. Enter the one kobo sidekick init printed.")),
            ] {
                let app = App {
                    view,
                    entry_error: error,
                    previous: Some(("192.168.1.5:9331".into(), "abc234".into())),
                    ..App::default()
                };
                let screen = app.screen(&context);
                let errors: Vec<_> = screen
                    .diagnostics(&metrics, &Chrome::measuring(true))
                    .issues
                    .into_iter()
                    .filter(|issue| issue.severity == kobo_sdk::DiagnosticSeverity::Error)
                    .collect();
                assert!(errors.is_empty(), "{view:?} {text_scale:?}: {errors:#?}");
            }
        }
    }

    #[test]
    fn what_a_command_did_is_said_in_one_line() {
        let ran = RunResult {
            status: "ok".into(),
            exit: Some(0),
            tail: String::new(),
        };
        assert_eq!(summarise("Test", &ran), "Test finished.");
        let failed = RunResult {
            status: "failed".into(),
            exit: Some(7),
            tail: String::new(),
        };
        assert!(summarise("Deploy", &failed).contains("exit 7"));
        assert!(summarise("Deploy", &failed).contains("read the output"));
    }

    /// A reader that has never been paired, sitting on the pairing steps.
    fn unpaired() -> AppRunner<App> {
        let mut runner = AppRunner::new(App::default());
        runner.start();
        runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: None,
        });
        runner.store_result(StoreResult::Loaded {
            key: kobo_sdk::cache_key(super::CACHE),
            value: None,
        });
        runner
    }

    /// The preview `kobo deck push` leaves on an unpaired reader.
    fn preview() -> AppRunner<App> {
        let mut runner = unpaired();
        runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
        runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: Some(b"local|preview".to_vec()),
        });
        runner.store_result(StoreResult::Loaded {
            key: kobo_sdk::cache_key(super::CACHE),
            value: Some(LAYOUT.as_bytes().to_vec()),
        });
        runner
    }

    #[test]
    fn pads_pushed_while_deck_is_on_the_pairing_steps_are_drawn_when_it_comes_back() {
        let runner = preview();
        assert_eq!(runner.app().view, View::Grid);
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(
            drawn.contains("Test") && drawn.contains("Deploy"),
            "{drawn}"
        );
    }

    #[test]
    fn a_pad_that_asks_first_does_not_ask_to_run_in_a_preview() {
        let mut runner = preview();
        let commands = runner.action(action_id("press-deploy"));
        assert_eq!(runner.app().confirming, None);
        assert!(
            started(&commands).is_none(),
            "the preview started something"
        );
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert!(
            !drawn.contains("Run this on the paired computer?"),
            "{drawn}"
        );
    }

    #[test]
    fn a_tapped_preview_pad_says_it_is_a_preview_once() {
        let mut runner = preview();
        runner.action(action_id("press-test"));
        let drawn = format!("{:?}", runner.app().screen(&kobo_sdk::Context::default()));
        assert_eq!(drawn.matches("Preview only").count(), 1, "{drawn}");
    }

    #[test]
    fn the_deck_the_computer_sent_is_the_deck_that_is_drawn() {
        let deck = decode(LAYOUT).expect("layout");
        assert_eq!(deck.pages[0].keys.len(), 2);
        let app = App {
            deck,
            address: "192.168.1.5:8080".into(),
            view: View::Grid,
            ..App::default()
        };
        let drawn = format!("{:?}", app.screen(&kobo_sdk::Context::default()));
        assert!(
            drawn.contains("Test") && drawn.contains("Deploy"),
            "{drawn}"
        );
        // Places nobody has assigned stay as paper: only the keys the
        // computer sent are drawn.
        assert_eq!(drawn.matches("label: \"\"").count(), 0, "{drawn}");
    }
}

#[cfg(test)]
mod ui_review_tests;

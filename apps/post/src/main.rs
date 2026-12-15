mod protocol;

use kobo_sdk::keyboard::{Keyboard, Pressed, TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, FieldKind, Glyph, KoboApp, Screen, ScreenBuilder,
    Space, StoreResult, TaskError, TaskId, TaskOutcome,
};
use protocol::{Letter, Reply, ReplyState};
use std::process::ExitCode;

const GATEWAY: &str = "gateway";
const CACHE: &str = "letters";
const DRAFTS: &str = "drafts";
const OUTBOX: &str = "outbox";
/// How many letters the gateway last said it holds. Kept beside the cache,
/// because the cached list alone opened as "0 letters" with letters on it.
const TOTAL: &str = "letters-total";
const REFRESH: &str = "refresh";
const OLDER: &str = "older";
const NEWER: &str = "newer";
const REPLY: &str = "reply";
const RETRY: &str = "retry";
const GATEWAY_URL: &str = "gateway-url";
/// What Check again says when nothing has arrived. It is answered by checking
/// again, so the banner that says it carries that action.
const NO_GATEWAY_YET: &str =
    "No gateway has arrived from the computer yet. Run the command, then check again.";

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum View {
    #[default]
    Opening,
    Setup,
    Inbox,
    Letter,
    Compose,
}

/// How much of the connect screen the panel has room for, most first.
#[derive(Clone, Copy)]
enum Shape {
    Marked,
    Plain,
    Compact,
    /// Held sideways at the largest sizes with a banner up: the heading and
    /// the first sentence give way, and what to do stays.
    Short,
}

#[derive(Default)]
struct Post {
    view: View,
    gateway: String,
    letters: Vec<Letter>,
    places: Vec<(String, usize)>,
    total: usize,
    drafts: Vec<(String, String)>,
    outbox: Vec<Reply>,
    open: usize,
    /// The reply being written. Drawn by the app rather than the runtime,
    /// because every key saves the draft: a letter half written survives
    /// Back, a flat battery and a closed cover, and the runtime's field
    /// answers only once, with nothing on Back.
    keyboard: Keyboard,
    /// The gateway address, typed on the runtime's keyboard.
    address: TextEntry,
    /// The address shown in the setup field until it is saved.
    draft: String,
    /// Why the typed address was refused, said under its field.
    address_error: Option<String>,
    sending: Option<TaskId>,
    fetching: Option<TaskId>,
    fetching_page: usize,
    page_index: usize,
    advance_on_fetch: bool,
    loaded: bool,
    /// What the screen says about the last thing that happened, at the
    /// level its meaning asks for: a sent reply is a success and a refused
    /// one an error, so the two never look alike.
    notice: Option<(BannerLevel, String)>,
    /// The owner tapped Check again on setup and is owed an answer.
    checking: bool,
}

impl Post {
    /// The real cause of a failed request, in the gateway's terms.
    fn problem(&self, error: TaskError) -> kobo_sdk::failure::Problem {
        problem_at(&self.gateway, error)
    }

    /// The notice as a banner, at its own level.
    fn banner(screen: ScreenBuilder, notice: Option<&(BannerLevel, String)>) -> ScreenBuilder {
        match notice {
            Some((level, text)) => screen.banner(*level, text),
            None => screen,
        }
    }

    /// Whether the notice is the answer to a Check again that found nothing.
    fn checked(&self) -> bool {
        self.notice
            .as_ref()
            .is_some_and(|(_, text)| text == NO_GATEWAY_YET)
    }

    fn show(&self, c: &mut Context) {
        let built = match self.view {
            View::Opening => ScreenBuilder::new("post-opening")
                .top_bar("Post")
                .activity("Opening", None)
                .build(),
            View::Setup => self.setup(c),
            View::Inbox => self.inbox(c),
            View::Letter => self.letter(c),
            View::Compose => self.compose(),
        };
        c.set_screen(built.with_own_back(matches!(self.view, View::Letter | View::Compose)));
    }

    /// The first screen, until a gateway is set up.
    ///
    /// Laid out as every connect screen is: what the owner needs to read
    /// first under the top bar, then what Post needs and the one command
    /// that gives it, with Check again directly under the command. Once a
    /// check has found nothing, Check again is the action of the banner that
    /// says so, and the button under the command goes, so it is offered
    /// once. Typing the address here comes last, for an owner without a
    /// computer to hand. Where the panel has no room, held sideways at the
    /// larger text sizes, the mark goes first, then the heading is set as a
    /// section, and last, with a banner up at the largest sizes, the heading
    /// and the sentence about Hermes give way to one line saying what to do;
    /// the command and every control stay.
    fn setup(&self, context: &Context) -> Screen {
        const TEXT: &str = "Post reads letters from your Hermes gateway. Run this on your computer. It asks for the address and a token.";
        if self.address.is_open() {
            return ScreenBuilder::new("post-setup")
                .top_bar("Post")
                .text_entry(&self.address, "Gateway address", "Save gateway")
                .build();
        }
        let checked = self.checked();
        let build = |shape: Shape| {
            let mut screen = Self::banner(
                ScreenBuilder::new("post-setup").top_bar("Post"),
                self.notice.as_ref(),
            );
            if checked {
                screen = screen.banner_action("check-again", "Check again");
            }
            screen = match shape {
                Shape::Marked => screen.splash(Some(Glyph::Chat), "Connect a gateway", TEXT),
                Shape::Plain => screen.splash(None, "Connect a gateway", TEXT),
                Shape::Compact => screen.section("Connect a gateway").secondary(TEXT),
                Shape::Short => screen.secondary("Run this on your computer to connect a gateway."),
            }
            .command("kobo connect post");
            if !checked {
                screen = screen.primary_button("check-again", "Check again");
            }
            screen = screen
                .field(GATEWAY_URL, &self.draft, "https://hermes.example.net")
                .field_label("Gateway address")
                .field_kind(FieldKind::Address);
            if let Some(error) = &self.address_error {
                screen = screen.field_error(error);
            }
            screen.build()
        };
        let metrics = context.metrics();
        [Shape::Marked, Shape::Plain, Shape::Compact]
            .into_iter()
            .map(build)
            .find(|screen| {
                !screen
                    .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
            })
            .unwrap_or_else(|| build(Shape::Short))
    }

    fn inbox_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let mut pages = Vec::new();
        let mut page = Vec::new();
        for index in 0..self.letters.len() {
            page.push(index);
            let candidate = self.inbox_page(&page, pages.len());
            if page.len() > 1
                && candidate
                    .diagnostics(&context.metrics(), &kobo_sdk::Chrome::measuring(true))
                    .has_errors()
            {
                page.pop();
                pages.push(page);
                page = vec![index];
            }
        }
        if !page.is_empty() {
            pages.push(page);
        }
        pages
    }

    fn inbox(&self, context: &Context) -> Screen {
        let pages = self.inbox_pages(context);
        let current = self.page_index.min(pages.len().saturating_sub(1));
        self.inbox_page(pages.get(current).map_or(&[], Vec::as_slice), current)
    }

    fn inbox_page(&self, indices: &[usize], page: usize) -> Screen {
        let mut s = Self::banner(
            ScreenBuilder::new("post-inbox")
                .top_bar("Post")
                .top_bar_action(REFRESH, "Check"),
            self.notice.as_ref(),
        );
        let queued = self
            .outbox
            .iter()
            .filter(|reply| matches!(reply.state, ReplyState::Queued | ReplyState::Sending))
            .count();
        if queued > 0 {
            s = s.text(if queued == 1 {
                "1 reply waiting to be sent.".into()
            } else {
                format!("{queued} replies waiting to be sent.")
            });
        }
        if self.letters.is_empty() {
            s = s.splash(
                Some(Glyph::Chat),
                "No letters yet",
                "Letters appear here when your Hermes gateway delivers one.",
            );
        } else {
            s = s.rows(indices.iter().map(|&n| {
                let letter = &self.letters[n];
                (
                    format!("letter.{n}"),
                    letter.title.clone(),
                    excerpt(&letter.body),
                    Glyph::Chat,
                )
            }));
        }
        s.text(format!(
            "Page {} · {}",
            page + 1,
            letter_count(self.known_total())
        ))
        .spacer(Space::Small)
        .action_bar([("newer", "Newer"), ("older", "Older")])
        .build()
    }

    /// A page of a letter before anything is set on it.
    fn letter_head(letter: &Letter) -> ScreenBuilder {
        ScreenBuilder::new("post-letter")
            .top_bar(&letter.title)
            .reading(true)
            .owns_back(true)
    }

    /// The head of a letter's first page: the reply's status and the notice.
    fn letter_prefix(&self, letter: &Letter) -> ScreenBuilder {
        let mut screen = Self::letter_head(letter);
        if let Some(reply) = self
            .outbox
            .iter()
            .find(|reply| reply.letter_id == letter.id)
        {
            screen = screen.text(format!("Your reply: {}.", reply.state.label()));
        }
        Self::banner(screen, self.notice.as_ref())
    }

    /// The letter's pages. The reply's status and the last notice head the
    /// first page only, so only the first page gives up room for them.
    ///
    /// They were measured off every page and drawn at the head of every
    /// page, so a sent reply repeated "Your reply: Delivered." and its banner
    /// over each page of a long letter, and its seven pages became eight.
    fn letter_pages(&self, context: &Context, letter: &Letter) -> Vec<Vec<String>> {
        let metrics = context.metrics();
        kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::with_reading_scale(metrics.text_scale, || {
                let prefix = self.letter_prefix(letter).build();
                let chrome = kobo_sdk::Chrome::for_screen(&prefix, false, None);
                let used = prefix.layout_with(&metrics, &chrome).content_used();
                let mut area = metrics.prose_area_in(true, true, kobo_ui::Face::Reading);
                // The reply action has a reserved bottom band.
                area.height = area
                    .height
                    .saturating_sub(metrics.page_position_band())
                    .saturating_sub(area.gap)
                    .max(1);
                let body = kobo_ui::normalise_breaks(&letter.body);
                let paragraphs: Vec<_> = body
                    .split("\n\n")
                    .map(|paragraph| (0, 0, kobo_ui::QuoteRole::Body, paragraph))
                    .collect();
                kobo_ui::paginate_tagged_below(&paragraphs, &metrics, area, used)
                    .into_iter()
                    .map(|page| page.into_iter().map(|(_, _, _, text)| text).collect())
                    .collect()
            })
        })
    }

    fn letter(&self, context: &mut Context) -> Screen {
        let Some(letter) = self.letters.get(self.open) else {
            return self.inbox(context);
        };
        let pages = self.letter_pages(context, letter);
        let index = letter_page(&pages, self.place(&letter.id));
        let mut screen = if index == 0 {
            self.letter_prefix(letter)
        } else {
            Self::letter_head(letter)
        };
        if let Some(paragraphs) = pages.get(index) {
            for paragraph in paragraphs {
                screen = screen.text_with_web_links(paragraph);
            }
        }
        let write = if self
            .outbox
            .iter()
            .any(|reply| reply.letter_id == letter.id && reply.state == ReplyState::Rejected)
        {
            "Edit your reply"
        } else if self.drafts.iter().any(|(id, _)| *id == letter.id) {
            "Continue your reply"
        } else {
            "Write a reply"
        };
        if pages.len() > 1 {
            screen = screen
                .page_turns("previous-page", "next-page")
                .page_position(
                    u16::try_from(index + 1).unwrap_or(u16::MAX),
                    u16::try_from(pages.len()).unwrap_or(u16::MAX),
                );
        }
        screen.bottom_action(REPLY, write).build()
    }

    fn compose(&self) -> Screen {
        let s = ScreenBuilder::new("post-compose")
            .top_bar("Reply")
            .heading("Write a reply")
            .field("reply-body", self.keyboard.text(), "Your reply");
        Self::banner(s, self.notice.as_ref())
            .keyboard(&self.keyboard, "Send letter")
            .build()
    }

    /// How many letters the inbox holds, as far as this reader knows: what
    /// the gateway last said, and never fewer than are cached here.
    fn known_total(&self) -> usize {
        self.total.max(self.letters.len())
    }

    fn place(&self, id: &str) -> usize {
        self.places
            .iter()
            .find(|(letter, _)| letter == id)
            .map_or(0, |(_, place)| *place)
    }

    fn set_place(&mut self, id: &str, place: usize) {
        if let Some(entry) = self.places.iter_mut().find(|(letter, _)| letter == id) {
            entry.1 = place;
        } else {
            self.places.push((id.to_owned(), place));
        }
    }

    fn draft(&self, id: &str) -> Option<&str> {
        self.drafts
            .iter()
            .find(|(letter, _)| letter == id)
            .map(|(_, body)| body.as_str())
    }

    fn save_draft(&mut self, c: &mut Context, id: &str, body: &str) {
        if body.trim().is_empty() {
            self.drafts.retain(|(letter, _)| letter != id);
        } else if let Some(entry) = self.drafts.iter_mut().find(|(letter, _)| letter == id) {
            body.clone_into(&mut entry.1);
        } else {
            self.drafts.push((id.to_owned(), body.to_owned()));
        }
        c.store()
            .save(DRAFTS, protocol::encode_drafts(&self.drafts));
    }

    fn save_cache(&self, c: &mut Context) {
        c.store()
            .save(CACHE, protocol::encode_cache(&self.letters, &self.places));
    }

    fn save_outbox(&self, c: &mut Context) {
        c.store()
            .save(OUTBOX, protocol::encode_outbox(&self.outbox));
    }

    fn check(&mut self, c: &mut Context) {
        if self.fetching.is_none() {
            self.fetching = c.spawn(protocol::letters_page(&self.gateway, 1));
            self.fetching_page = 1;
            // A progress banner only fits while the list is empty.
            self.notice = if self.letters.is_empty() {
                Some((BannerLevel::Info, "Checking for letters…".into()))
            } else {
                None
            };
            self.show(c);
        }
        self.flush_replies(c);
    }

    fn flush_replies(&mut self, c: &mut Context) {
        if self.sending.is_some() || self.gateway.is_empty() {
            return;
        }
        let Some(next) = self
            .outbox
            .iter_mut()
            .find(|reply| reply.state == ReplyState::Queued)
        else {
            return;
        };
        next.state = ReplyState::Sending;
        let reply = next.clone();
        if let Some(task) = c.spawn(protocol::send_reply(&self.gateway, &reply)) {
            self.sending = Some(task);
            self.save_outbox(c);
            self.show(c);
        }
    }

    fn fetch_outcome(&mut self, c: &mut Context, out: TaskOutcome) {
        match out {
            TaskOutcome::Completed(bytes) => {
                if let Some((total, found)) = protocol::page(&bytes) {
                    let first_new = self.letters.len();
                    self.total = total;
                    if self.fetching_page == 1 {
                        self.letters = found;
                        self.page_index = 0;
                    } else {
                        let known: Vec<String> =
                            self.letters.iter().map(|l| l.id.clone()).collect();
                        self.letters
                            .extend(found.into_iter().filter(|l| !known.contains(&l.id)));
                    }
                    self.loaded = true;
                    self.notice = None;
                    if self.advance_on_fetch {
                        self.advance_on_fetch = false;
                        let pages = self.inbox_pages(c);
                        // A new batch can fill the previous display page. Land
                        // on its first new letter instead of skipping that page.
                        self.page_index = pages
                            .iter()
                            .position(|page| page.contains(&first_new))
                            .unwrap_or_else(|| pages.len().saturating_sub(1));
                    }
                    self.save_cache(c);
                    c.store().save(TOTAL, total.to_string().into_bytes());
                } else {
                    // The gateway is the owner's own, and one that answers
                    // with something else needs its address or its setup
                    // looked at; waiting will not mend it.
                    self.notice = Some((
                        BannerLevel::Error,
                        "The gateway answered with something other than letters. Your cached list is unchanged."
                            .into(),
                    ));
                }
            }
            TaskOutcome::Failed(e) => {
                let problem = self.problem(e);
                self.notice = Some((
                    problem.level(),
                    if self.letters.is_empty() {
                        problem.message
                    } else {
                        format!("{} Your cached letters are still here.", problem.message)
                    },
                ));
            }
            TaskOutcome::Cancelled => {}
        }
        self.show(c);
    }

    fn send_outcome(&mut self, c: &mut Context, out: TaskOutcome) {
        let completed = matches!(out, TaskOutcome::Completed(_));
        let Some(sent) = self
            .outbox
            .iter_mut()
            .find(|r| r.state == ReplyState::Sending)
        else {
            return;
        };
        match out {
            TaskOutcome::Completed(bytes) => {
                if protocol::reply_outcome(&bytes).is_some() {
                    sent.state = ReplyState::Delivered;
                    self.notice = Some((BannerLevel::Success, "Sent to Hermes.".into()));
                } else {
                    sent.state = ReplyState::Queued;
                    self.notice = Some((
                        BannerLevel::Attention,
                        "Couldn't read the gateway's answer. The reply stays queued.".into(),
                    ));
                }
            }
            TaskOutcome::Failed(TaskError::NotFound) => {
                sent.state = ReplyState::Rejected;
                self.notice = Some((
                    BannerLevel::Error,
                    "Reply rejected: the letter no longer exists on the gateway. Edit and send again."
                        .into(),
                ));
            }
            TaskOutcome::Failed(TaskError::TooLarge) => {
                sent.state = ReplyState::Rejected;
                self.notice = Some((
                    BannerLevel::Error,
                    "Reply too long for the gateway. Shorten and send again.".into(),
                ));
            }
            TaskOutcome::Failed(e @ (TaskError::NoCredential | TaskError::Unauthorized)) => {
                sent.state = ReplyState::Queued;
                let problem = problem_at(&self.gateway, e);
                self.notice = Some((problem.level(), problem.message));
            }
            TaskOutcome::Failed(TaskError::RateLimited(_)) => {
                sent.state = ReplyState::Queued;
                self.notice = Some((
                    BannerLevel::Attention,
                    "Rate limited by the gateway. The reply sends on the next check.".into(),
                ));
            }
            TaskOutcome::Failed(_) | TaskOutcome::Cancelled => {
                sent.state = ReplyState::Queued;
                self.notice = Some((
                    BannerLevel::Attention,
                    "Reply still queued. It sends on the next connection.".into(),
                ));
            }
        }
        let delivered = completed && sent.state == ReplyState::Delivered;
        self.save_outbox(c);
        self.show(c);
        // Only a delivered reply opens the gate for the next one; a failure
        // waits for the next check rather than retrying in a hot loop.
        if delivered {
            self.flush_replies(c);
        }
    }

    fn submit_reply(&mut self, c: &mut Context, letter_id: &str, text: &str) {
        if let Some(reply) = Reply::new(&self.gateway, letter_id, text) {
            self.outbox
                .retain(|old| old.letter_id != letter_id || old.state != ReplyState::Rejected);
            self.save_draft(c, letter_id, "");
            self.outbox.push(reply);
            self.save_outbox(c);
            self.keyboard.clear();
            // Back on the letter's first page, which is where the reply's
            // status and what became of it are said.
            self.set_place(letter_id, 0);
            self.save_cache(c);
            self.view = View::Letter;
            self.notice = Some((
                BannerLevel::Info,
                "Reply queued; sending on this connection.".into(),
            ));
            self.show(c);
            self.flush_replies(c);
        } else {
            // An empty reply is refused for being empty: it used to be told
            // the length limit, which says nothing to someone who wrote none.
            let why = if text.trim().is_empty() {
                "This reply is empty. Write something, then send it."
            } else {
                "This reply is too long to send. Shorten it to 32,000 characters or fewer."
            };
            self.notice = Some((BannerLevel::Error, why.into()));
            self.show(c);
        }
    }

    fn submit_gateway(&mut self, c: &mut Context, text: &str) {
        if text.starts_with("https://") {
            text.clone_into(&mut self.gateway);
            c.store().save(GATEWAY, self.gateway.clone().into_bytes());
            self.view = View::Inbox;
            self.draft.clear();
            self.address_error = None;
            self.show(c);
            self.check(c);
        } else {
            text.clone_into(&mut self.draft);
            // The field now says what is wrong; a banner still saying no
            // gateway has arrived would answer a question nobody asked.
            if self.checked() {
                self.notice = None;
            }
            self.address_error =
                Some("Enter the secure https address of your Hermes gateway.".into());
            self.show(c);
        }
    }

    /// The gateway field on setup: tapping it opens the runtime's keyboard,
    /// and its answer is the address. True when `a` was the field's.
    fn setup_action(&mut self, c: &mut Context, a: ActionId) -> bool {
        if let Some(typing) = self.address.handle(a) {
            if let Typing::Submitted(text) = typing {
                self.submit_gateway(c, &text);
            } else {
                self.show(c);
            }
            return true;
        }
        if a == action_id(GATEWAY_URL) {
            // An empty field opens on the scheme every address needs.
            self.address = TextEntry::new().address();
            self.address.open_with(if self.draft.is_empty() {
                "https://"
            } else {
                &self.draft
            });
            self.show(c);
            return true;
        }
        false
    }

    fn open_compose(&mut self, c: &mut Context) {
        if let Some(letter) = self.letters.get(self.open) {
            let rejected = self
                .outbox
                .iter()
                .find(|reply| reply.letter_id == letter.id && reply.state == ReplyState::Rejected)
                .map(|reply| reply.body.clone());
            let draft = self.draft(&letter.id).map(str::to_owned);
            self.keyboard = Keyboard::with_text(rejected.or(draft).unwrap_or_default());
            self.view = View::Compose;
            self.notice = None;
            self.show(c);
        }
    }
}

fn problem_at(gateway: &str, error: TaskError) -> kobo_sdk::failure::Problem {
    let service = kobo_sdk::failure::Service::new("Hermes")
        .fixed_by("Run kobo connect post on your computer.");
    let service = if gateway.is_empty() {
        service
    } else {
        service.at(gateway)
    };
    service.explain(error)
}

/// The start of a letter as one line for the inbox: line breaks become
/// spaces, and a long start ends at a whole word with an ellipsis.
fn excerpt(text: &str) -> String {
    const LIMIT: usize = 72;
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= LIMIT {
        return flat;
    }
    let cut: String = flat.chars().take(LIMIT).collect();
    let whole = cut
        .rsplit_once(' ')
        .map_or(cut.as_str(), |(words, _)| words);
    format!("{}…", whole.trim_end_matches([',', ';', ':', '.', ' ']))
}

fn letter_count(count: usize) -> String {
    if count == 1 {
        "1 letter".into()
    } else {
        format!("{count} letters")
    }
}

fn page_words(page: &[String]) -> usize {
    page.iter()
        .map(|paragraph| paragraph.split_whitespace().count())
        .sum()
}

// A word offset survives display-size changes.
fn letter_page(pages: &[Vec<String>], position: usize) -> usize {
    let mut end = 0;
    for (index, page) in pages.iter().enumerate() {
        end += page_words(page);
        if position < end {
            return index;
        }
    }
    pages.len().saturating_sub(1)
}

impl KoboApp for Post {
    fn on_foreground(&mut self, c: &mut Context) {
        if self.view == View::Setup {
            c.store().load(GATEWAY);
        }
    }

    fn on_resume(&mut self, c: &mut Context) {
        self.on_foreground(c);
    }

    fn on_start(&mut self, c: &mut Context) {
        c.store().load(GATEWAY);
        c.store().load(CACHE);
        c.store().load(DRAFTS);
        c.store().load(OUTBOX);
        c.store().load(TOTAL);
        self.show(c);
    }

    fn on_store(&mut self, c: &mut Context, r: StoreResult) {
        let StoreResult::Loaded { key, value } = r else {
            return;
        };
        if key == GATEWAY {
            self.gateway = value
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or_default();
            // A gateway saved by `kobo connect post` while setup was showing:
            // the inbox opens without a restart.
            if self.view == View::Setup {
                if self.gateway.is_empty() {
                    if std::mem::take(&mut self.checking) {
                        self.notice = Some((BannerLevel::Attention, NO_GATEWAY_YET.into()));
                        self.show(c);
                    }
                } else {
                    self.checking = false;
                    self.notice = None;
                    self.view = View::Inbox;
                    self.show(c);
                    self.check(c);
                }
                return;
            }
        } else if key == CACHE {
            if let Some(bytes) = value {
                if let Some((letters, places)) = protocol::decode_cache(&bytes) {
                    self.letters = letters;
                    self.places = places;
                }
            }
        } else if key == DRAFTS {
            if let Some(bytes) = value {
                if let Some(drafts) = protocol::decode_drafts(&bytes) {
                    self.drafts = drafts;
                }
            }
        } else if key == OUTBOX {
            if let Some(bytes) = value {
                if let Some(outbox) = protocol::decode_outbox(&bytes) {
                    self.outbox = outbox;
                }
            }
        } else if key == TOTAL {
            // A check that has already answered knows better than the store.
            if !self.loaded {
                if let Some(total) = value
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|text| text.trim().parse().ok())
                {
                    self.total = total;
                }
            }
            if self.view == View::Inbox {
                self.show(c);
            }
        }
        if self.view == View::Opening {
            self.view = if self.gateway.is_empty() {
                View::Setup
            } else {
                View::Inbox
            };
            self.show(c);
            if self.view == View::Inbox {
                self.check(c);
            }
        }
    }

    fn on_action(&mut self, c: &mut Context, a: ActionId) {
        if a == ActionId::BACK || a == action_id("back") {
            // What was said about a letter or its reply stays with it. The
            // inbox drew "Sent to Hermes." over the list it had nothing to
            // do with.
            if matches!(self.view, View::Letter | View::Compose) {
                self.notice = None;
            }
            self.view = View::Inbox;
            self.show(c);
            return;
        }
        if self.view == View::Setup && a == action_id("check-again") {
            self.notice = None;
            self.checking = true;
            c.store().load(GATEWAY);
            return;
        }
        if self.view == View::Setup && self.setup_action(c, a) {
            return;
        }
        if self.view == View::Compose {
            if let Some(key) = self.keyboard.press(a) {
                if matches!(key, Pressed::Edited | Pressed::Shifted) {
                    if let Some(letter) = self.letters.get(self.open) {
                        let id = letter.id.clone();
                        let body = self.keyboard.text().to_owned();
                        self.save_draft(c, &id, &body);
                    }
                    self.show(c);
                }
                if matches!(key, Pressed::Submitted) {
                    let text = self.keyboard.text().trim().to_owned();
                    if let Some(letter) = self.letters.get(self.open) {
                        let id = letter.id.clone();
                        self.submit_reply(c, &id, &text);
                    }
                }
                return;
            }
        }
        if a == action_id(REFRESH) {
            self.check(c);
        } else if a == action_id(OLDER) && self.view == View::Inbox {
            let target = self.page_index + 1;
            if target < self.inbox_pages(c).len() {
                self.page_index = target;
                self.show(c);
            } else if self.letters.len() < self.total && self.fetching.is_none() {
                self.fetching_page = self.letters.len().div_ceil(protocol::PER_PAGE) + 1;
                self.fetching = c.spawn(protocol::letters_page(&self.gateway, self.fetching_page));
                self.advance_on_fetch = true;
            }
        } else if a == action_id(NEWER) && self.view == View::Inbox {
            self.page_index = self.page_index.saturating_sub(1);
            self.show(c);
        } else if a == action_id(REPLY) && self.view == View::Letter {
            self.open_compose(c);
        } else if a == action_id(RETRY) {
            for reply in &mut self.outbox {
                if reply.state == ReplyState::Rejected {
                    reply.state = ReplyState::Queued;
                }
            }
            self.save_outbox(c);
            self.flush_replies(c);
            self.show(c);
        }
        if self.view == View::Inbox {
            if let Some(n) =
                (0..self.letters.len()).find(|n| a == action_id(&format!("letter.{n}")))
            {
                self.open = n;
                self.view = View::Letter;
                self.notice = None;
                self.show(c);
            }
        } else if self.view == View::Letter
            && (a == action_id("previous-page") || a == action_id("next-page"))
        {
            if let Some(letter) = self.letters.get(self.open) {
                let pages = self.letter_pages(c, letter);
                let current = letter_page(&pages, self.place(&letter.id));
                let next = if a == action_id("next-page") {
                    (current + 1).min(pages.len().saturating_sub(1))
                } else {
                    current.saturating_sub(1)
                };
                if next != current {
                    let place: usize = pages.iter().take(next).map(|p| page_words(p)).sum();
                    let id = letter.id.clone();
                    self.set_place(&id, place);
                    self.save_cache(c);
                }
            }
            self.show(c);
        }
    }

    fn on_task(&mut self, c: &mut Context, id: TaskId, out: TaskOutcome) {
        if self.fetching == Some(id) {
            self.fetching = None;
            self.fetch_outcome(c, out);
            return;
        }
        if self.sending == Some(id) {
            self.sending = None;
            self.send_outcome(c, out);
        }
    }
}

fn main() -> ExitCode {
    kobo_sdk::run("post", Post::default())
        .map_or_else(|_| ExitCode::FAILURE, |()| ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_rows_fit_panel() {
        let app = Post {
            view: View::Inbox,
            letters: vec![
                Letter {
                    id: "1".into(),
                    title: "Morning letter".into(),
                    body: "A completed note from Hermes.".into()
                };
                8
            ],
            ..Default::default()
        };
        assert!(!app.inbox(&Context::default()).layout().nodes.is_empty());
    }

    #[test]
    fn a_long_letter_pages_and_resumes() {
        let mut c = Context::default();
        let body = "One sentence per line.\n\n".repeat(120);
        let mut app = Post {
            view: View::Letter,
            letters: vec![Letter {
                id: "long".into(),
                title: "A long letter".into(),
                body: body.clone(),
            }],
            ..Default::default()
        };
        let pages = app.letter_pages(&c, &app.letters[0]);
        assert!(pages.len() > 1);
        app.on_action(&mut c, action_id("next-page"));
        let place = app.place("long");
        assert!(place > 0);
        // A reflow at a different size still lands on the same words.
        let changed = app.letter_pages(&Context::default(), &app.letters[0]);
        let offset = page_words(&pages[0]);
        let target = letter_page(&changed, offset);
        let start: usize = changed.iter().take(target).map(|p| page_words(p)).sum();
        assert!(start <= offset && start + page_words(&changed[target]) > offset);
        assert_eq!(letter_page(&pages, place), 1);
    }

    #[test]
    fn a_sent_reply_is_said_once_at_the_head_of_the_letter_and_not_carried_to_the_inbox() {
        let mut c = Context::default();
        let letter = Letter {
            id: "long".into(),
            title: "A long letter".into(),
            body: "Steam rises from the spout while the street outside is still.\n\n".repeat(60),
        };
        let mut app = Post {
            view: View::Letter,
            gateway: "https://gateway.example".into(),
            letters: vec![letter.clone()],
            ..Default::default()
        };
        let quiet = app.letter_pages(&c, &letter).len();
        let mut reply = Reply::new("https://gateway.example", "long", "Thanks.").unwrap();
        reply.state = ReplyState::Delivered;
        app.outbox.push(reply);
        app.notice = Some((BannerLevel::Success, "Sent to Hermes.".into()));
        let pages = app.letter_pages(&c, &letter);
        assert!(
            pages.len() <= quiet + 1,
            "{quiet} pages became {}: the status took room on every page",
            pages.len()
        );
        assert_eq!(
            pages.iter().map(|page| page_words(page)).sum::<usize>(),
            page_words(&[letter.body.clone()]),
            "words were lost"
        );
        let first = format!("{:?}", app.letter(&mut c));
        assert!(first.contains("Your reply: Delivered."), "{first}");
        assert!(first.contains("Sent to Hermes."), "{first}");
        app.on_action(&mut c, action_id("next-page"));
        let second = format!("{:?}", app.letter(&mut c));
        assert!(
            !second.contains("Your reply:"),
            "the status is on page two too"
        );
        assert!(
            !second.contains("Sent to Hermes."),
            "the banner is on page two too"
        );

        app.on_action(&mut c, ActionId::BACK);
        assert!(app.view == View::Inbox);
        assert_eq!(
            app.notice, None,
            "the letter's banner followed it to the inbox"
        );
    }

    #[test]
    fn a_restart_restores_inbox_drafts_and_outbox() {
        let mut c = Context::default();
        let mut app = Post {
            gateway: "https://gateway.example".into(),
            letters: vec![Letter {
                id: "dawn".into(),
                title: "Morning note".into(),
                body: "Tea first.".into(),
            }],
            ..Default::default()
        };
        app.open = 0;
        app.save_draft(&mut c, "dawn", "Hello from the reader");
        let reply = Reply::new("https://gateway.example", "dawn", "Tea first.").unwrap();
        app.outbox.push(reply.clone());
        app.save_outbox(&mut c);
        app.save_cache(&mut c);

        let mut fresh = Post::default();
        fresh.on_store(
            &mut c,
            StoreResult::Loaded {
                key: CACHE.into(),
                value: Some(protocol::encode_cache(&app.letters, &app.places)),
            },
        );
        fresh.on_store(
            &mut c,
            StoreResult::Loaded {
                key: DRAFTS.into(),
                value: Some(protocol::encode_drafts(&app.drafts)),
            },
        );
        fresh.on_store(
            &mut c,
            StoreResult::Loaded {
                key: OUTBOX.into(),
                value: Some(protocol::encode_outbox(&app.outbox)),
            },
        );
        assert_eq!(fresh.letters, app.letters);
        assert_eq!(
            fresh.drafts,
            vec![("dawn".to_string(), "Hello from the reader".to_string())]
        );
        assert_eq!(fresh.outbox, vec![reply]);
    }

    #[test]
    fn a_cached_inbox_counts_its_letters_before_the_gateway_answers() {
        let mut c = Context::default();
        let letter = |n: usize| Letter {
            id: format!("{n}"),
            title: format!("Note {n}"),
            body: "Tea first.".into(),
        };
        let mut app = Post {
            view: View::Inbox,
            letters: (0..14).map(letter).collect(),
            ..Default::default()
        };
        let drawn = format!("{:?}", app.inbox(&c));
        assert!(drawn.contains("Page 1 · 14 letters"), "{drawn}");
        // What the gateway last said it holds comes back after a restart.
        app.on_store(
            &mut c,
            StoreResult::Loaded {
                key: TOTAL.into(),
                value: Some(b"40".to_vec()),
            },
        );
        let drawn = format!("{:?}", app.inbox(&c));
        assert!(drawn.contains("Page 1 · 40 letters"), "{drawn}");
        assert_eq!(letter_count(1), "1 letter");
    }

    #[test]
    fn an_empty_reply_is_refused_for_being_empty_not_for_its_length() {
        let mut c = Context::default();
        let mut app = Post {
            view: View::Compose,
            letters: vec![Letter {
                id: "dawn".into(),
                title: "Morning note".into(),
                body: "Tea first.".into(),
            }],
            ..Default::default()
        };
        app.submit_reply(&mut c, "dawn", "   ");
        let (_, said) = app.notice.clone().expect("the empty reply was refused");
        assert!(said.contains("empty"), "{said}");
        assert!(!said.contains("32,000"), "{said}");
        assert!(app.outbox.is_empty());
    }

    #[test]
    fn an_inbox_excerpt_is_one_line_that_ends_on_a_whole_word() {
        assert_eq!(excerpt("Dear Sam,\n\nThe kettle"), "Dear Sam, The kettle");
        let long =
            "The kettle takes its time this morning, and the light comes slowly over the hill";
        let cut = excerpt(long);
        assert!(cut.ends_with('…'), "{cut}");
        assert!(long.starts_with(cut.trim_end_matches('…')), "{cut}");
        assert!(cut.chars().count() <= 73, "{cut}");
        assert!(!cut.contains('\n'));
        assert_eq!(
            cut,
            "The kettle takes its time this morning, and the light comes slowly over…"
        );
    }

    #[test]
    fn a_refused_address_takes_the_no_gateway_yet_banner_down() {
        let mut c = Context::default();
        let mut app = Post {
            view: View::Setup,
            notice: Some((BannerLevel::Attention, NO_GATEWAY_YET.into())),
            ..Default::default()
        };
        app.submit_gateway(&mut c, "http://gateway.example");
        assert!(app.notice.is_none());
        assert!(app.address_error.is_some());
    }

    #[test]
    fn a_rejected_reply_retries_with_the_same_key() {
        let mut reply = Reply::new("https://gateway.example", "dawn", "Tea first.").unwrap();
        reply.state = ReplyState::Rejected;
        let mut app = Post {
            gateway: "https://gateway.example".into(),
            outbox: vec![reply.clone()],
            ..Default::default()
        };
        let mut c = Context::default();
        app.on_action(&mut c, action_id(RETRY));
        assert_eq!(app.outbox[0].state, ReplyState::Sending);
        assert_eq!(app.outbox[0].id, reply.id);
    }
}

#[cfg(test)]
mod ui_review_tests;

#[cfg(test)]
mod large_text_tests {
    use super::*;

    fn panels() -> impl Iterator<Item = kobo_sdk::DisplayMetrics> {
        [(1072, 1448, 300), (1264, 1680, 300), (1404, 1872, 227)]
            .into_iter()
            .flat_map(|(width, height, pixels_per_inch)| {
                [kobo_ui::TextScale::Default, kobo_ui::TextScale::Largest]
                    .into_iter()
                    .map(move |text_scale| kobo_sdk::DisplayMetrics {
                        width,
                        height,
                        pixels_per_inch,
                        text_scale,
                    })
            })
    }
    fn fits(screen: &Screen, metrics: kobo_sdk::DisplayMetrics) {
        let diagnostics = screen.diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true));
        assert!(
            !diagnostics.has_errors(),
            "{metrics:?}: {:#?}",
            diagnostics.issues
        );
    }

    #[test]
    fn older_fetch_lands_on_the_first_new_letter_even_when_it_fills_the_current_page() {
        for metrics in panels() {
            let runner = kobo_sdk::AppRunner::with_metrics(Post::default(), metrics);
            let mut context = runner.context();
            let mut app = Post {
                total: 10,
                view: View::Inbox,
                fetching_page: 2,
                advance_on_fetch: true,
                letters: (0..5)
                    .map(|n| Letter {
                        id: format!("old-{n}"),
                        title: format!("Old letter {n}"),
                        body: "The kettle takes its time.\n\nSteam rises from the spout while the street outside is still. A letter like this is read slowly.".into(),
                    })
                    .collect(),
                ..Post::default()
            };
            app.page_index = app.inbox_pages(&context).len() - 1;
            app.fetch_outcome(&mut context, TaskOutcome::Completed(
                br#"{"total":10,"items":[{"id":"new-5","title":"First new letter","body":"A newly fetched note."},{"id":"new-6","title":"New letter six","body":"A short note."},{"id":"new-7","title":"New letter seven","body":"A short note."},{"id":"new-8","title":"New letter eight","body":"A short note."},{"id":"new-9","title":"New letter nine","body":"A short note."}]}"#.to_vec()));
            let pages = app.inbox_pages(&context);
            assert!(pages[app.page_index].contains(&5));
            let screen = app.inbox(&context);
            fits(&screen, metrics);
            assert!(screen
                .layout_with(&metrics, &kobo_sdk::Chrome::measuring(true))
                .rect_of_action(action_id("letter.5"))
                .is_some());
        }
    }

    #[test]
    fn inbox_rows_have_distinct_reachable_targets_on_measured_pages() {
        for metrics in panels() {
            let app = Post {
                view: View::Inbox, total: 12,
                letters: (0..12).map(|n| Letter { id: format!("letter-{n}"),
                    title: format!("Letter number {n}"),
                    body: "The kettle takes its time.\n\nSteam rises while the street outside is still.".into()
                }).collect(), ..Post::default()
            };
            let runner = kobo_sdk::AppRunner::with_metrics(app, metrics);
            let mut app = Post {
                letters: runner.app().letters.clone(),
                total: 12,
                ..Post::default()
            };
            let pages = app.inbox_pages(&runner.context());
            assert_eq!(
                pages.iter().flatten().copied().collect::<Vec<_>>(),
                (0..12).collect::<Vec<_>>()
            );
            for (page, indices) in pages.iter().enumerate() {
                app.page_index = page;
                let screen = app.inbox(&runner.context());
                fits(&screen, metrics);
                let layout = screen.layout_with(&metrics, &kobo_sdk::Chrome::measuring(true));
                for &index in indices {
                    let action = action_id(&format!("letter.{index}"));
                    let rect = layout.rect_of_action(action).expect("visible letter");
                    assert_eq!(
                        layout.hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                        Some(action)
                    );
                }
            }
            let setup = app.setup(&runner.context());
            fits(&setup, metrics);
            let text = setup
                .layout_with(&metrics, &kobo_sdk::Chrome::measuring(true))
                .nodes
                .iter()
                .flat_map(|node| node.text_lines.iter())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            assert!(text.contains("Run this on your computer."), "{text}");
            // The whole command, so a clipped command fails here.
            assert!(text.contains("kobo connect post"), "{text}");
            for (notice, error) in [
                (Some(NO_GATEWAY_YET), None),
                (
                    None,
                    Some("Enter the secure https address of your Hermes gateway."),
                ),
            ] {
                let app = Post {
                    view: View::Setup,
                    notice: notice.map(|text| (BannerLevel::Attention, text.into())),
                    address_error: error.map(Into::into),
                    draft: "http://hermes.example.net".into(),
                    ..Default::default()
                };
                fits(&app.setup(&runner.context()), metrics);
            }
        }
    }

    #[test]
    fn the_gateway_is_typed_on_the_runtime_and_a_wrong_scheme_is_said_under_the_field() {
        let mut runner = kobo_sdk::AppRunner::new(Post {
            view: View::Setup,
            ..Default::default()
        });
        let commands = runner.action(action_id(GATEWAY_URL));
        assert!(commands.iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Device(kobo_sdk::DeviceRequest::TypeText {
                kind: FieldKind::Address,
                initial,
                submit,
                ..
            }) if initial == "https://" && submit == "Save gateway"
        )));
        runner.type_text("http://hermes.example.net");
        let setup = runner.app().setup(&runner.context());
        assert!(
            setup.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Field { value, error: Some(error), .. }
                    if value == "http://hermes.example.net" && error.contains("https")
            )),
            "{setup:?}"
        );
        runner.action(action_id(GATEWAY_URL));
        let commands = runner.type_text("https://hermes.example.net");
        assert!(commands.iter().any(|command| matches!(
            command,
            kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == GATEWAY
        )));
        assert!(runner.app().view == View::Inbox);
    }

    #[test]
    fn a_check_that_found_nothing_carries_check_again_on_its_banner() {
        let app = Post {
            view: View::Setup,
            notice: Some((BannerLevel::Attention, NO_GATEWAY_YET.into())),
            ..Default::default()
        };
        let setup = app.setup(&Context::default());
        assert!(
            setup.nodes.iter().any(|node| matches!(
                node,
                kobo_sdk::Node::Banner { action: Some(action), .. }
                    if action.action == action_id("check-again")
            )),
            "{setup:?}"
        );
        assert!(setup
            .top_bar
            .as_ref()
            .is_some_and(|bar| bar.actions.is_empty()));
    }

    /// Where each part of the connect screen is drawn, in reading order.
    fn connect_order(screen: &Screen) -> Vec<&'static str> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Banner { .. } => Some("banner"),
                kobo_sdk::Node::Splash { .. } | kobo_sdk::Node::Section { .. } => Some("heading"),
                kobo_sdk::Node::Quote { .. } => Some("command"),
                kobo_sdk::Node::Button {
                    action,
                    emphasis: kobo_ui::Emphasis::Primary,
                    ..
                } if *action == action_id("check-again") => Some("check again"),
                kobo_sdk::Node::Field { .. } => Some("field"),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_connect_screen_reads_banner_then_command_then_check_again_with_nothing_in_the_bar() {
        let context = Context::default();
        let first = Post {
            view: View::Setup,
            ..Default::default()
        }
        .setup(&context);
        assert_eq!(
            connect_order(&first),
            ["heading", "command", "check again", "field"],
            "{first:?}"
        );
        assert!(first
            .top_bar
            .as_ref()
            .is_some_and(|bar| bar.actions.is_empty()));
        let checked = Post {
            view: View::Setup,
            notice: Some((BannerLevel::Attention, NO_GATEWAY_YET.into())),
            ..Default::default()
        }
        .setup(&context);
        assert_eq!(
            connect_order(&checked),
            ["banner", "heading", "command", "field"],
            "Check again moves onto the banner: {checked:?}"
        );
    }

    #[test]
    fn every_connect_state_fits_a_clara_at_every_text_size_held_either_way() {
        for text_scale in kobo_ui::TextScale::STEPS {
            for (width, height) in [(1072, 1448), (1448, 1072)] {
                let metrics = kobo_sdk::DisplayMetrics {
                    width,
                    height,
                    text_scale,
                    ..kobo_sdk::CLARA_BW_METRICS
                };
                let runner = kobo_sdk::AppRunner::with_metrics(Post::default(), metrics);
                let context = runner.context();
                for (notice, error) in [
                    (None, None),
                    (Some((BannerLevel::Attention, NO_GATEWAY_YET)), None),
                    (
                        None,
                        Some("Enter the secure https address of your Hermes gateway."),
                    ),
                    (
                        Some((
                            BannerLevel::Error,
                            "Hermes did not accept your account. Run kobo connect post on your computer.",
                        )),
                        None,
                    ),
                ] {
                    let app = Post {
                        view: View::Setup,
                        notice: notice.map(|(level, text)| (level, text.into())),
                        address_error: error.map(Into::into),
                        draft: "http://hermes.example.net".into(),
                        ..Default::default()
                    };
                    let screen = app.setup(&context);
                    fits(&screen, metrics);
                    let layout = screen.layout_with(&metrics, &kobo_sdk::Chrome::measuring(true));
                    let text = layout
                        .nodes
                        .iter()
                        .flat_map(|node| node.text_lines.iter())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ");
                    assert!(
                        text.replace('\u{2011}', "-").contains("kobo connect post"),
                        "{text_scale:?} {width}x{height}: {text}"
                    );
                    assert!(layout.rect_of_action(action_id("check-again")).is_some()
                        || app.notice.is_some());
                    assert!(layout.rect_of_action(action_id(GATEWAY_URL)).is_some());
                }
            }
        }
    }

    #[test]
    fn a_sent_reply_is_a_success_and_a_refused_one_an_error() {
        let mut context = Context::default();
        let reply = Reply::new("https://gateway.example", "dawn", "Tea first.").unwrap();
        let mut sending = reply.clone();
        sending.state = ReplyState::Sending;
        let mut app = Post {
            gateway: "https://gateway.example".into(),
            outbox: vec![sending.clone()],
            ..Default::default()
        };
        app.send_outcome(
            &mut context,
            TaskOutcome::Completed(br#"{"status":"accepted"}"#.to_vec()),
        );
        assert_eq!(
            app.notice,
            Some((BannerLevel::Success, "Sent to Hermes.".into()))
        );
        let mut app = Post {
            gateway: "https://gateway.example".into(),
            outbox: vec![sending],
            ..Default::default()
        };
        app.send_outcome(&mut context, TaskOutcome::Failed(TaskError::NotFound));
        assert_eq!(
            app.notice.as_ref().map(|(level, _)| *level),
            Some(BannerLevel::Error)
        );
    }
}

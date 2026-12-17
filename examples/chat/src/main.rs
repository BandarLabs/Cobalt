//! A chat client for a device with no keyboard worth the name.
//!
//! Three screens and one rule. The rule is that the reader should have to
//! type as little as possible: typing here means hunting for keys on a panel
//! that takes tens of milliseconds a repaint, so the model is asked to offer
//! tappable answers wherever a question genuinely has them, and those answers
//! are drawn with the same [`ScreenBuilder::choose`] a native screen would
//! use. It is asked just as firmly not to do that every turn, because a
//! conversation that answers every remark with a menu is a form.
//!
//! ## The key
//!
//! This application never sees it. [`Task::Post`] carries the *name* of a
//! secret; the runtime resolves that against its own directory and attaches
//! the `Authorization` header itself. Nothing here reads it, holds it, logs
//! it, or could put it in a crash dump, and a test asserts the request body
//! contains nothing key-shaped.
//!
//! ## Why nothing moves
//!
//! There is no spinner and no animation, here or anywhere in this system.
//! Waiting is stated once with [`ScreenBuilder::activity`] and the panel then
//! holds that image at zero power until there is something new to say.

mod conversation;

use conversation::{Conversation, Provider, Reply, Role, Turn, PROVIDERS};
use kobo_sdk::exports::{Export, Format as ExportFormat};
use kobo_sdk::failure;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, Glyph, KoboApp, LogLevel, Screen, ScreenBuilder,
    Space, StoreResult, Task, TaskError, TaskId, TaskOutcome,
};
use std::process::ExitCode;
use unicode_segmentation::UnicodeSegmentation;

/// Display-only fragments; persisted/provider turns remain unchanged.
#[derive(Clone)]
struct TurnPart {
    turn: usize,
    text: String,
}

/// Rough line-width estimate used only to seed measured transcript pages.
const COLUMNS: usize = 48;

/// Initial page budget; complete screen measurement refines it and splits
/// oversized turns without altering stored conversation text.
const TRANSCRIPT_LINES: usize = 12;

/// The longest option label drawn on a choice row.
const MAX_OPTION_LABEL: usize = 44;

const TYPE: &str = "type";
const TALK: &str = "talk";
const SERVICE: &str = "service";
/// Where the chosen provider is remembered between sessions.
const CHOSEN: &str = "provider";
const CHOICES: [&str; 3] = ["service-0", "service-1", "service-2"];
/// The service list's page turns. Three services fit on one page at most
/// sizes; held sideways at the largest text, they take two.
const SERVICES_BACK: &str = "services-back";
const SERVICES_NEXT: &str = "services-next";
const CANCEL: &str = "cancel";
const RETRY: &str = "retry";
const CONTINUE: &str = "continue";
/// What a tap on Continue says, in the reader's name.
///
/// Sent as an ordinary message rather than by asking the service to extend
/// its last reply, because none of the three accepts the second kind any
/// more, and shown in the transcript as what it is: the reader asking for
/// the rest.
const CONTINUE_MESSAGE: &str = "Continue where you stopped.";
const MORE: &str = "more";
const NEW: &str = "new";
const CONFIRM_NEW: &str = "confirm-new";
const KEEP: &str = "keep";
const EXPORT: &str = "export";
const EARLIER: &str = "earlier";
const LATER: &str = "later";
const OPTIONS: [&str; conversation::MAX_OPTIONS] = [
    "option-0", "option-1", "option-2", "option-3", "option-4", "option-5",
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Talking,
    Composing,
    /// Which service to talk to. Its own screen rather than a sheet, because
    /// the answer changes what every subsequent request looks like and the
    /// reader should see it stated rather than glimpse it.
    Choosing,
    /// A request is in flight. The transcript stays on the panel underneath,
    /// because replacing it with a waiting screen would cost a full repaint
    /// to show less than was there before.
    Waiting,
}

/// What the application calls itself, in the one place it says so.
const TITLE: &str = "Chat";

/// The three destinations, in one place so that no screen can disagree with
/// another about where the bar goes or what is on it.
const DESTINATIONS: [(&str, &str); 3] =
    [(TALK, "Conversation"), (TYPE, "Type"), (SERVICE, "Service")];

#[derive(Default)]
struct Chat {
    conversation: Conversation,
    /// The message being typed, on the reader's own keyboard.
    entry: TextEntry,
    view: View,
    /// Which page of the service list is showing.
    service_page: u16,
    /// Which service the next request goes to.
    ///
    /// The application still never sees a key. This picks the endpoint, the
    /// body shape, and the *name* of the secret the runtime resolves; if the
    /// runtime holds no secret under that name the request is refused, which
    /// is the honest answer.
    provider: Provider,
    task: Option<TaskId>,
    /// What went wrong, if anything. Always recoverable: it is drawn as a
    /// banner above a screen that still has every control it had before.
    trouble: Option<String>,
    /// Whether the transcript's own menu is open.
    menu_open: bool,
    /// Whether the reader has been asked to confirm starting over.
    confirming_new: bool,
    /// How many pages back from the newest the reader is reading. Zero while
    /// a conversation is underway; older pages are for reading back.
    pages_back: usize,
    /// A copy being prepared for the paired computer, when asked for one.
    export: Option<Export>,
    /// Whether the saved choice of service has been read back, so replies
    /// saved without their writer are signed with the right one.
    chosen_known: bool,
}

impl Chat {
    fn show(&self, context: &mut Context) {
        // The keyboard and the service list are both destinations reached from
        // the transcript, so Back returns to the transcript before it leaves.
        // A menu, a confirmation and an export are layers over it, so Back
        // lifts them first.
        let owns_back = matches!(self.view, View::Composing | View::Choosing)
            || self.menu_open
            || self.confirming_new
            || self.export.is_some();
        context.set_screen(self.screen_for(context).with_own_back(owns_back));
    }

    #[cfg(test)]
    fn screen(&self) -> Screen {
        self.screen_for(&Context::default())
    }

    fn screen_for(&self, context: &Context) -> Screen {
        if let Some(export) = &self.export {
            return export.screen();
        }
        match self.view {
            View::Composing => self.compose(),
            View::Choosing => self.choosing(),
            View::Talking | View::Waiting => {
                let pages = self.measured_pages(context);
                self.transcript_page(
                    &pages,
                    if self.view == View::Waiting {
                        0
                    } else {
                        self.pages_back
                    },
                )
            }
        }
    }

    /// The conversation, newest last, with whatever can be answered by tapping.
    fn measured_pages(&self, context: &Context) -> Vec<Vec<TurnPart>> {
        let turns = self.conversation.turns();
        let metrics = context.metrics();
        let mut pages: Vec<Vec<TurnPart>> = transcript_pages(turns, self.page_budget())
            .into_iter()
            .map(|(first, end)| {
                (first..end)
                    .map(|turn| TurnPart {
                        turn,
                        text: display_text(&turns[turn]),
                    })
                    .collect()
            })
            .collect();
        let mut page = 0;
        while page < pages.len() {
            let screen = self.transcript_page(&pages, pages.len() - 1 - page);
            if screen
                .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true))
                .issues
                .iter()
                .any(|issue| {
                    matches!(
                        issue.kind,
                        kobo_sdk::LayoutIssueKind::ContentOverflow { .. }
                            | kobo_sdk::LayoutIssueKind::Clipped
                            | kobo_sdk::LayoutIssueKind::InteractiveOffscreen
                            | kobo_sdk::LayoutIssueKind::TextOverflow
                    )
                })
            {
                if pages[page].len() > 1 {
                    let rest = pages[page].split_off(1);
                    pages.insert(page + 1, rest);
                    continue;
                }
                let part = &mut pages[page][0];
                if let Some(split) = split_turn_text(&part.text) {
                    let next = TurnPart {
                        turn: part.turn,
                        text: part.text.split_off(split),
                    };
                    pages.insert(page + 1, vec![next]);
                    continue;
                }
            }
            page += 1;
        }
        pages
    }

    fn transcript_page(&self, pages: &[Vec<TurnPart>], pages_back: usize) -> Screen {
        // The keyboard is a destination rather than a button in the flow. A
        // button underneath a transcript moves every time the transcript
        // grows, which on a panel this slow means the control walks out from
        // under a finger that is already on its way down.
        let mut screen = ScreenBuilder::new("chat")
            .top_bar(TITLE)
            .nav_bar(0, DESTINATIONS);
        let turns = self.conversation.turns();
        if !turns.is_empty() {
            screen = screen.top_bar_overflow(
                MORE,
                self.menu_open,
                [(NEW, "New conversation"), (EXPORT, "Save a copy")],
            );
        }
        if let Some((level, notice)) = self.notice() {
            screen = screen.banner(level, notice);
        }

        // Nothing scrolls on this panel, so a long transcript is paged
        // rather than trimmed away: every turn stays reachable, and the
        // newest page is where the conversation happens.
        let latest = pages.len().saturating_sub(1);
        let page = latest.saturating_sub(pages_back.min(latest));
        let on_latest = page >= latest;
        if turns.is_empty() {
            // Centred under a mark rather than ranged left at the top: this
            // is the first thing anybody sees, and a lone paragraph in the
            // corner of a 1448-pixel panel reads as a page that failed.
            //
            // The key comes first because without it nothing here works,
            // and the reader used to learn that only after typing a whole
            // question on this keyboard and waiting for it to be refused.
            // The command sits in the sentence rather than in a command
            // block: a splash centres itself above anything chained after
            // it, which left the command alone at the foot of the panel.
            screen = screen.splash(
                Some(Glyph::Chat),
                "Nothing said yet",
                format!(
                    "This uses your own {} key. Add it once from your computer with \
                     kobo secret set {}, then tap Type. Answers you can tap appear as \
                     buttons.",
                    self.provider.label(),
                    self.provider.key()
                ),
            );
        }

        if let Some(parts) = pages.get(page) {
            for (position, part) in parts.iter().enumerate() {
                if position > 0 {
                    screen = screen.spacer(Space::Small);
                }
                screen = draw_turn(screen, &turns[part.turn], &part.text, self.provider.label());
            }
        }
        if pages.len() > 1 {
            screen = screen.page_turns(EARLIER, LATER).page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }

        let offered = self.offered();
        match self.view {
            _ if !on_latest => {}
            View::Waiting => {
                // A labelled state of the conversation, not a paragraph
                // trailing the last turn, so a reply that is on its way is not
                // mistaken for one that has arrived. An indeterminate activity
                // rather than a transfer: the model announces no length to
                // count towards, and a transfer captions itself in bytes,
                // which would print "0 B" for something that is not bytes.
                screen = screen
                    .section("Reply")
                    .activity("Reaching the model", None)
                    .cancellable(CANCEL, "Cancel");
            }
            _ if !offered.is_empty() => {
                // The whole point of the application: an answer that can be
                // tapped, with typing still one tap away for anything the
                // model did not think of. The choice's prompt is promoted to a
                // section so the answers read as a group under a rule rather
                // than a heading floating a hair above the first button.
                screen = screen
                    .section("Tap an answer")
                    .choose(
                        "",
                        offered
                            .iter()
                            .enumerate()
                            .map(|(index, option)| (OPTIONS[index], label(option))),
                    )
                    .or_type(TYPE, "Type something else...");
            }
            _ => {}
        }

        if on_latest && self.view != View::Waiting && self.can_retry() {
            screen = screen.outlined_button(RETRY, "Try again");
        }
        if on_latest && self.view != View::Waiting && self.conversation.reply_cut_short() {
            screen = screen.button(CONTINUE, "Continue the answer");
        }
        if self.confirming_new {
            screen = screen.confirm(
                "New conversation",
                "Start over? What was said so far is replaced.",
                (CONFIRM_NEW, "Start over"),
                (KEEP, "Keep talking"),
            );
        }
        screen.build()
    }

    /// The message, typed on the reader's own keyboard.
    ///
    /// The runtime draws the field and the keys over this screen and keeps
    /// its title, so the hint is the one place left to say which service
    /// the message goes to while it is being written.
    fn compose(&self) -> Screen {
        ScreenBuilder::new("chat-compose")
            .top_bar(TITLE)
            .owns_back(true)
            .text_entry_with_hint(
                &self.entry,
                "Type a message",
                &format!("Goes to {}.", self.provider.label()),
                "Send",
            )
            .build()
    }

    /// The service chooser.
    ///
    /// One answer from three, drawn by the runtime as an option list, so the
    /// service in use carries the runtime's own mark rather than an icon
    /// this application picked to stand for "chosen".
    fn choosing(&self) -> Screen {
        let chosen = self.chosen_index();
        ScreenBuilder::new("chat-service")
            .top_bar("Service")
            .nav_bar(2, DESTINATIONS)
            .secondary("Add a service key from your computer, for example kobo secret set openai.")
            .option_list(
                "",
                self.service_page,
                SERVICES_BACK,
                SERVICES_NEXT,
                PROVIDERS
                    .iter()
                    .enumerate()
                    .map(|(index, provider)| (CHOICES[index], provider.label(), provider.model())),
            )
            .chosen(chosen)
            .build()
    }

    /// Where the service in use sits in the list.
    fn chosen_index(&self) -> usize {
        PROVIDERS
            .iter()
            .position(|provider| *provider == self.provider)
            .unwrap_or(0)
    }

    /// How many pages the service list takes on this panel at this size.
    fn service_pages(context: &Context) -> u16 {
        u16::try_from(kobo_sdk::options_pages(
            PROVIDERS.len(),
            &context.metrics(),
            true,
        ))
        .unwrap_or(1)
    }

    /// The answers the newest reply offered, if it offered any.
    ///
    /// Recomputed from the transcript rather than stored, so there is exactly
    /// one copy of the truth: what is drawn and what a tap sends are read out
    /// of the same string by the same parser.
    fn offered(&self) -> Vec<String> {
        match self.conversation.last() {
            Some(turn) if turn.role == Role::Assistant => Reply::read(&turn.text).options,
            _ => Vec::new(),
        }
    }

    /// How many estimated lines of transcript one page holds right now.
    ///
    /// The failure banner and its way back ride on the newest page and are
    /// not lines of transcript, so while trouble is on the panel each page
    /// carries fewer turns. Without this the banner and the Try again button
    /// pushed one another's neighbours off the panel at the larger text
    /// scales, and the way back was exactly what was no longer visible.
    fn page_budget(&self) -> usize {
        if self.notice().is_some() {
            TRANSCRIPT_LINES.saturating_sub(5)
        } else {
            TRANSCRIPT_LINES
        }
    }

    /// Whether the last thing that happened was a question that never got an
    /// answer, which is the only situation where resending is what the reader
    /// means by trying again.
    ///
    /// Read off the transcript rather than off the failure: the failure is
    /// not saved, and a visit to the keyboard or the service list used to
    /// clear it and take Try again with it, leaving a question with no way
    /// to send it again.
    fn can_retry(&self) -> bool {
        self.task.is_none()
            && self
                .conversation
                .last()
                .is_some_and(|turn| turn.role == Role::You)
    }

    /// The banner over the transcript: what went wrong, or, for a question
    /// left unanswered when the failure itself is no longer known, that much.
    fn notice(&self) -> Option<(BannerLevel, String)> {
        if let Some(trouble) = &self.trouble {
            return Some((BannerLevel::Attention, trouble.clone()));
        }
        self.can_retry().then(|| {
            (
                BannerLevel::Info,
                "Your last message has not been answered.".to_owned(),
            )
        })
    }

    fn say(&mut self, context: &mut Context, text: impl AsRef<str>) {
        self.conversation.push(Role::You, text);
        self.pages_back = 0;
        self.persist(context);
        self.submit(context);
    }

    /// Keeps the transcript where a restart can find it. Saving is silent:
    /// the panel already shows exactly what was said.
    fn persist(&self, context: &mut Context) {
        context
            .store()
            .save(conversation::STATE, self.conversation.encode());
    }

    /// Hands the whole conversation to the runtime.
    ///
    /// The body is built here and the credential is not: `secret` is a name,
    /// and the runtime is what turns it into a header. There is no blocking
    /// alternative, which is the reason the screen stays live and the reader
    /// can still cancel.
    fn submit(&mut self, context: &mut Context) {
        let work = Task::Post {
            url: self.provider.endpoint().to_owned(),
            body: self.conversation.request_body(self.provider),
            content_type: "application/json".to_owned(),
            credential: Some(self.provider.credential()),
            headers: self.provider.headers(),
            max_bytes: conversation::MAX_REPLY_BYTES,
        };
        if let Some(task) = context.spawn(work) {
            self.task = Some(task);
            self.view = View::Waiting;
            self.trouble = None;
        } else {
            self.view = View::Talking;
            self.trouble = Some("Something else is still being sent.".to_owned());
        }
        self.show(context);
    }

    /// Handles a tap on the transcript's own layer: its menu, the
    /// start-over confirmation and the copy for the paired computer. Returns
    /// whether it was one.
    fn transcript_layer(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(NEW) {
            self.confirming_new = true;
        } else if action == action_id(CONFIRM_NEW) {
            self.confirming_new = false;
            self.conversation = Conversation::default();
            self.pages_back = 0;
            self.trouble = None;
            self.persist(context);
        } else if action == action_id(KEEP) {
            self.confirming_new = false;
        } else if action == action_id(EXPORT) {
            let text = self.conversation.transcript_text(self.provider.label());
            match Export::new("Chat conversation", ExportFormat::Text, text.into_bytes()) {
                Ok(mut export) => {
                    export.begin(context);
                    self.export = Some(export);
                }
                Err(error) => self.trouble = Some(error),
            }
        } else {
            return false;
        }
        self.show(context);
        true
    }

    /// Opens the service list and turns its pages. Returns whether the
    /// action was one of those.
    fn services(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(SERVICE) {
            // Opens on the page holding the service in use, so its mark is
            // on the panel rather than a page turn away.
            let per_page = kobo_sdk::options_per_page(&context.metrics(), true).max(1);
            self.service_page = u16::try_from(self.chosen_index() / per_page).unwrap_or(0);
            self.view = View::Choosing;
        } else if self.view == View::Choosing
            && (action == action_id(SERVICES_BACK) || action == action_id(SERVICES_NEXT))
        {
            let last = Self::service_pages(context).saturating_sub(1);
            self.service_page = if action == action_id(SERVICES_BACK) {
                self.service_page.saturating_sub(1)
            } else {
                self.service_page.saturating_add(1).min(last)
            };
        } else {
            return false;
        }
        self.show(context);
        true
    }

    /// Handles the answer from the reader's keyboard. Returns whether it
    /// was one.
    ///
    /// Sending nothing comes back as backing out, and both return to the
    /// transcript, because the runtime hands back no text for either.
    fn typing(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(typing) = self.entry.handle(action) else {
            return false;
        };
        match typing {
            Typing::Submitted(text) => {
                self.view = View::Talking;
                self.say(context, text);
            }
            Typing::Changed => self.show(context),
            Typing::Cancelled | Typing::Saved | Typing::Refused(_) => {
                self.view = View::Talking;
                self.show(context);
            }
        }
        true
    }
}

/// Draws one turn as a byline over its body, so the two sides of the
/// conversation are told apart by who is named above each block and by a small
/// indent on the reply, rather than by a "You:" glued to the front of a
/// sentence. The reader's own words sat at depth 0 under "You"; the reply sits
/// one level in under the service that wrote it, which is the only place the
/// panel says which key answered.
/// Prefer a nearby word boundary, falling back to a complete grapheme for
/// long unbroken words. Retain every byte, including boundary whitespace.
fn split_turn_text(text: &str) -> Option<usize> {
    let count = text.graphemes(true).count();
    let (middle, _) = text.grapheme_indices(true).nth(count / 2)?;
    if middle == 0 {
        return None;
    }
    Some(
        text.grapheme_indices(true)
            .take(count / 2)
            .filter(|(_, grapheme)| grapheme.chars().all(char::is_whitespace))
            .map(|(offset, grapheme)| offset + grapheme.len())
            .filter(|offset| *offset >= middle / 2)
            .last()
            .unwrap_or(middle),
    )
}

fn display_text(turn: &Turn) -> String {
    match turn.role {
        Role::You => turn.text.clone(),
        Role::Assistant => {
            let paragraphs = Reply::read(&turn.text).paragraphs;
            if paragraphs.is_empty() {
                "(an answer to tap, below)".into()
            } else {
                paragraphs.join("\n\n")
            }
        }
    }
}

fn draw_turn(screen: ScreenBuilder, turn: &Turn, text: &str, unsigned: &str) -> ScreenBuilder {
    match turn.role {
        Role::You => screen.byline(0, "You").quote(0, text),
        Role::Assistant => text.split("\n\n").fold(
            screen.byline(1, turn.by.map_or(unsigned, |by| by.label()).to_owned()),
            |screen, paragraph| screen.quote(1, paragraph),
        ),
    }
}

/// The transcript cut into pages that each fit the panel, oldest page first.
///
/// Seeded from newest to oldest. Measured pagination then splits oversized
/// turns into display-only fragments, including the newest turn when needed.
fn transcript_pages(turns: &[Turn], budget: usize) -> Vec<(usize, usize)> {
    let mut pages = Vec::new();
    let mut end = turns.len();
    let mut used = 0;
    let mut first = turns.len();
    for index in (0..turns.len()).rev() {
        let lines = turn_lines(&turns[index]);
        if first < end && used + lines > budget {
            pages.push((first, end));
            end = first;
            used = 0;
        }
        used += lines;
        first = index;
    }
    if first < end {
        pages.push((first, end));
    }
    pages.reverse();
    pages
}

/// About how many lines a turn will occupy once the renderer has wrapped it.
///
/// Counts the byline as a line of its own, because a turn now carries one and a
/// budget that ignored it would keep one turn too many and push the newest off
/// the bottom -- the one failure this whole trim exists to prevent.
fn turn_lines(turn: &Turn) -> usize {
    let paragraphs = match turn.role {
        Role::You => vec![turn.text.clone()],
        Role::Assistant => Reply::read(&turn.text).paragraphs,
    };
    let body = paragraphs
        .iter()
        .map(|paragraph| paragraph.chars().count().div_ceil(COLUMNS).max(1))
        .sum::<usize>()
        .max(1);
    body + 1
}

/// Shortens an option so it stays one line on a choice row.
fn label(option: &str) -> String {
    if option.chars().count() <= MAX_OPTION_LABEL {
        return option.to_owned();
    }
    let mut short = option
        .chars()
        .take(MAX_OPTION_LABEL - 1)
        .collect::<String>();
    short.push('…');
    short
}

/// What to put in front of the reader when the runtime could not carry out the
/// request. Every one of these leaves the conversation intact and something to
/// tap, because a chat client that dead-ends on a flat battery or a lapsed key
/// is a chat client that has to be restarted to be used again.
///
/// The shared account wording is used for everything but two causes, where
/// this application knows more than the SDK can. The endpoints here are
/// fixed, so a refusal that is not about the key is never "check the server
/// address": what does arrive as a 404 is a model the service has retired,
/// fixed by an update to this app, and some services answer an empty balance
/// with a 400. A bad key is answered with a 401, so the key is not among the
/// causes named for either.
fn explain(error: TaskError, provider: Provider) -> String {
    let service = provider.label();
    let fix = format!(
        "Add a key from your computer: kobo secret set {}.",
        provider.key()
    );
    let problem = failure::Service::new(service).fixed_by(&fix).explain(error);
    match problem.cause {
        failure::Cause::NotFound => format!(
            "{service} turned the request down. It may have retired the model this app asks \
             for, or the account may be out of credit. Check Store for an update, or choose \
             another service."
        ),
        // A spent balance arrives as "slow down" from some services, so the
        // second sentence is the one that matters when waiting does not help.
        failure::Cause::RateLimited => format!(
            "{service} is turning requests away for now. Wait a minute and try again. If it \
             keeps happening, check the account has credit."
        ),
        _ => problem.message,
    }
}

impl KoboApp for Chat {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(CHOSEN);
        context.store().load(conversation::STATE);
        self.show(context);
    }

    /// Restores the remembered service and the saved conversation.
    ///
    /// A first run, a cleared store and a refusal all land on the default,
    /// because none of them is a reason to put an error in front of someone
    /// who only wanted to ask a question.
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        // A copy on its way out answers on its own keys; the transcript and
        // the chosen service are never handed to it.
        if let Some(export) = self.export.as_mut() {
            let key = match &result {
                StoreResult::Loaded { key, .. } | StoreResult::Saved { key } => key.as_str(),
                _ => "",
            };
            if key != CHOSEN && key != conversation::STATE && export.on_save(context, key, &result)
            {
                self.show(context);
                return;
            }
        }
        if let StoreResult::Loaded { key, value } = result {
            if key == CHOSEN {
                let restored = value
                    .as_deref()
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .map(Provider::from_key)
                    .unwrap_or_default();
                self.chosen_known = true;
                if restored != self.provider {
                    self.provider = restored;
                    self.show(context);
                }
                self.conversation.sign_unsigned(self.provider);
            } else if key == conversation::STATE {
                if let Some(mut restored) = value.as_deref().and_then(Conversation::restore) {
                    // Signed now only if the service in use is known; if it
                    // has not loaded yet, it signs them when it does.
                    if self.chosen_known {
                        restored.sign_unsigned(self.provider);
                    }
                    self.conversation = restored;
                    self.pages_back = 0;
                    self.show(context);
                }
            }
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(export) = self.export.as_mut() {
            if export.on_shelf(context, name, &result) {
                self.show(context);
            }
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            // From the keyboard, Back puts it away and goes no further.
            self.entry.close();
            // A menu, a confirmation and an export are layers over the
            // transcript; the keyboard and the service list are destinations
            // reached from it. Back lifts or leaves one layer at a time.
            if self.menu_open {
                self.menu_open = false;
            } else if self.confirming_new {
                self.confirming_new = false;
            } else if self.export.is_some() {
                self.export = None;
            } else {
                self.view = View::Talking;
            }
            self.show(context);
            return;
        }
        if self.view == View::Composing && self.typing(context, action) {
            return;
        }
        if action == action_id(MORE) {
            self.menu_open = !self.menu_open;
            self.show(context);
            return;
        }
        // A tap anywhere else closes the menu it came from.
        self.menu_open = false;

        if self.export.is_some() {
            if action == action_id("export-confirm") || action == action_id("export-retry") {
                if let Some(export) = self.export.as_mut() {
                    export.begin(context);
                }
                self.show(context);
            }
            return;
        }

        if self.transcript_layer(context, action) {
            return;
        }

        if action == action_id(TALK) {
            // The nav bar names where it already is; on the service list the
            // same destination is the way back to the transcript. Answering
            // it there cost nothing but the refresh the tap asked for.
            if self.view == View::Choosing || self.menu_open {
                self.menu_open = false;
                self.view = View::Talking;
                self.show(context);
            }
            return;
        }

        if action == action_id(TYPE) {
            // The failure stays: backing out of the keyboard returns to the
            // same unanswered question, still saying why.
            self.view = View::Composing;
            self.entry.open();
            self.show(context);
            return;
        }

        if self.services(context, action) {
            return;
        }

        if let Some(index) = CHOICES.iter().position(|name| action == action_id(name)) {
            if let Some(&provider) = PROVIDERS.get(index) {
                // Replies saved before their writer was kept are signed with
                // the service that wrote them before another takes over.
                if self.conversation.sign_unsigned(self.provider) {
                    self.persist(context);
                }
                self.provider = provider;
                context
                    .store()
                    .save(CHOSEN, provider.key().as_bytes().to_vec());
                self.view = View::Talking;
                self.trouble = None;
                self.show(context);
            }
            return;
        }

        if action == action_id(CANCEL) {
            if let Some(task) = self.task {
                context.cancel(task);
            }
            return;
        }

        if action == action_id(RETRY) && self.can_retry() {
            self.submit(context);
            return;
        }

        if action == action_id(CONTINUE) && self.conversation.reply_cut_short() {
            self.say(context, CONTINUE_MESSAGE);
            return;
        }

        if action == action_id(EARLIER) || action == action_id(LATER) {
            let count = self.measured_pages(context).len();
            if count > 1 {
                let latest = count - 1;
                let back = self.pages_back.min(latest);
                self.pages_back = if action == action_id(EARLIER) {
                    (back + 1).min(latest)
                } else {
                    back.saturating_sub(1)
                };
                self.show(context);
            }
            return;
        }

        if let Some(index) = OPTIONS.iter().position(|name| action == action_id(name)) {
            // Read back out of the transcript, so an option can only ever send
            // text the model actually offered.
            if let Some(option) = self.offered().get(index) {
                self.say(context, option.clone());
            }
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.task != Some(task) {
            return;
        }
        self.task = None;
        self.view = View::Talking;
        match outcome {
            TaskOutcome::Completed(bytes) => {
                match conversation::read_completion(&bytes, self.provider) {
                    Ok(reply) => {
                        self.conversation.push_reply(reply, self.provider);
                        self.pages_back = 0;
                        self.persist(context);
                        self.trouble = None;
                    }
                    Err(trouble) => self.trouble = Some(trouble),
                }
            }
            TaskOutcome::Failed(error) => {
                // The kind of failure, never the conversation: what the reader
                // said is theirs and has no business in the system log.
                context.log(LogLevel::Warn, format!("chat request failed: {error}"));
                self.trouble = Some(explain(error, self.provider));
            }
            TaskOutcome::Cancelled => {
                self.trouble = Some("That question was cancelled.".to_owned());
            }
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("chat", Chat::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("chat: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PROVIDERS;
    use super::{
        conversation::Provider,
        conversation::{Role, Turn},
        transcript_pages, Chat, View, CHOICES, CHOSEN, COLUMNS, CONTINUE, CONTINUE_MESSAGE,
        EARLIER, OPTIONS, RETRY, SERVICE, TALK, TRANSCRIPT_LINES, TYPE,
    };
    use kobo_sdk::keyboard::testing::{asked, cancel_text, type_text};
    use kobo_sdk::{
        action_id, ActionId, Command, Context, KoboApp, Screen, StoreRequest, StoreResult, Task,
        TaskId, TaskOutcome,
    };
    use kobo_ui::{Chrome, LayoutKind, QuoteRole, CLARA_BW_METRICS};

    /// Runs one callback and hands back what the application asked for.
    fn act(chat: &mut Chat, action: &str) -> Vec<Command> {
        let mut context = Context::default();
        chat.on_action(&mut context, action_id(action));
        context.take_commands()
    }

    fn started() -> (Chat, Context) {
        let mut chat = Chat::default();
        let mut context = Context::default();
        chat.on_start(&mut context);
        (chat, context)
    }

    /// The one `Task::Post` in a batch of commands, if there is one.
    fn posted(commands: &[Command]) -> Option<(String, Option<String>)> {
        commands.iter().find_map(|command| match command {
            Command::Spawn {
                work: Task::Post {
                    body, credential, ..
                },
                ..
            } => Some((
                body.clone(),
                credential.as_ref().map(|held| held.secret.clone()),
            )),
            _ => None,
        })
    }

    fn last_screen(commands: &[Command]) -> Screen {
        commands
            .iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen.clone()),
                _ => None,
            })
            .expect("the application painted something")
    }

    /// Every line of text the panel would show, in order.
    fn shown(screen: &Screen) -> Vec<String> {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .nodes
            .iter()
            .flat_map(|node| node.text_lines.clone())
            .collect()
    }

    fn reply(text: &str) -> TaskOutcome {
        let body = kobo_json::ObjectBuilder::new()
            .set(
                "choices",
                vec![kobo_json::ObjectBuilder::new().set(
                    "message",
                    kobo_json::ObjectBuilder::new()
                        .set("role", "assistant")
                        .set("content", text),
                )],
            )
            .build()
            .to_json();
        TaskOutcome::Completed(body.into_bytes())
    }

    /// Types `text` on the reader's keyboard and taps send.
    fn type_and_send(chat: &mut Chat, text: &str) -> Vec<Command> {
        act(chat, TYPE);
        let mut context = Context::default();
        type_text(chat, &mut context, text);
        context.take_commands()
    }

    #[test]
    fn typing_a_message_sends_the_whole_conversation_and_names_a_secret_it_never_reads() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let (body, secret) = posted(&commands).expect("the message was sent");
        assert_eq!(secret.as_deref(), Some("openai"));
        assert!(body.contains("hello"));
        // The promise the whole application rests on: a name went out, not a
        // key, and nothing key-shaped is anywhere near the body.
        assert!(!body.contains("sk-"), "{body}");
        assert!(!body.contains("Authorization"), "{body}");
    }

    #[test]
    fn backing_out_of_the_keyboard_returns_to_the_conversation_and_sends_nothing() {
        let (mut chat, _) = started();
        act(&mut chat, TYPE);
        let mut context = Context::default();
        cancel_text(&mut chat, &mut context);
        let commands = context.take_commands();
        assert_eq!(chat.view, View::Talking);
        assert!(!chat.entry.is_open(), "the keyboard was left open");
        assert!(posted(&commands).is_none(), "backing out sent a message");
    }

    #[test]
    fn the_message_is_typed_on_the_reader_s_keyboard_and_says_which_service_it_goes_to() {
        let (mut chat, _) = started();
        act(&mut chat, SERVICE);
        act(&mut chat, CHOICES[1]);
        let commands = act(&mut chat, TYPE);
        let Some(kobo_sdk::DeviceRequest::TypeText {
            prompt,
            hint,
            submit,
            ..
        }) = asked(&commands)
        else {
            panic!("the reader's keyboard was not asked for")
        };
        assert_eq!(prompt, "Type a message");
        assert_eq!(hint, "Goes to Anthropic.");
        assert_eq!(submit, "Send");
    }

    #[test]
    fn a_reply_offering_options_puts_them_on_the_panel_as_taps() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "what next");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(
            &mut context,
            task,
            reply("Where shall we start?\n{\"options\":[\"The beginning\",\"The end\"]}"),
        );
        let screen = last_screen(&context.take_commands());
        let lines = shown(&screen);
        assert!(lines.iter().any(|line| line.contains("Where shall we")));
        assert!(lines.iter().any(|line| line.contains("The beginning")));
        // And nothing of the machinery that carried them.
        assert!(
            !lines.iter().any(|line| line.contains("options")),
            "{lines:?}"
        );
    }

    #[test]
    fn tapping_an_option_sends_it_as_the_next_message() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "what next");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(
            &mut context,
            task,
            reply("Where shall we start?\n{\"options\":[\"The beginning\",\"The end\"]}"),
        );
        let commands = act(&mut chat, OPTIONS[1]);
        let (body, _) = posted(&commands).expect("the tap sent a message");
        assert!(body.contains("The end"), "{body}");
        assert_eq!(
            chat.conversation.last().map(|turn| turn.role),
            Some(Role::You)
        );
    }

    #[test]
    fn a_reply_that_ignores_the_format_is_read_as_prose_and_never_as_json() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "tell me something");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(
            &mut context,
            task,
            reply("Bleak House was serialised in twenty parts.\n{\"opts\": broken"),
        );
        let lines = shown(&last_screen(&context.take_commands()));
        assert!(lines.iter().any(|line| line.contains("twenty parts")));
        assert!(
            !lines.iter().any(|line| line.contains('{')),
            "raw JSON reached the panel: {lines:?}"
        );
    }

    #[test]
    fn a_failed_request_leaves_a_banner_and_a_way_to_try_again() {
        // Every error in this application is recoverable. A chat client that
        // has to be restarted after one lapsed connection is one the reader
        // will not come back to.
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(
            &mut context,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        let screen = last_screen(&context.take_commands());
        // Asserted against the SDK's own wording rather than a copy of it, so
        // this test cannot pass while the reader is shown something else.
        let expected = kobo_sdk::failure::Service::new("OpenAI")
            .explain(kobo_sdk::TaskError::Unreachable)
            .message;
        assert!(
            shown(&screen).join(" ").contains(&expected),
            "the banner did not carry {expected:?}"
        );
        let retry = screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id("retry"));
        assert!(retry.is_some(), "there is no way back from a failed send");
        let commands = act(&mut chat, "retry");
        assert!(posted(&commands).is_some(), "trying again sent nothing");
    }

    /// Looking at the keyboard or the service list and coming back leaves
    /// the unanswered question with its Try again, and a restart does too.
    /// Both used to clear it, and the question could not be sent again.
    #[test]
    fn an_unanswered_question_keeps_try_again_through_the_keyboard_the_service_list_and_a_restart()
    {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(
            &mut context,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::Unreachable),
        );
        for (opened, left) in [(TYPE, "back"), (SERVICE, TALK)] {
            let _opened = act(&mut chat, opened);
            let mut context = Context::default();
            let back = if left == "back" {
                kobo_sdk::ActionId::BACK
            } else {
                action_id(left)
            };
            chat.on_action(&mut context, back);
            assert!(chat.can_retry(), "{opened} took Try again away");
            assert!(chat.trouble.is_some(), "{opened} took away what went wrong");
        }

        let mut restarted = Chat::default();
        let mut context = Context::default();
        restarted.on_start(&mut context);
        restarted.on_store(
            &mut context,
            StoreResult::Loaded {
                key: super::conversation::STATE.to_owned(),
                value: Some(chat.conversation.encode()),
            },
        );
        let screen = last_screen(&context.take_commands());
        let words = shown(&screen).join(" ");
        assert!(words.contains("has not been answered"), "{words}");
        assert!(screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id(RETRY))
            .is_some());
    }

    /// A reply is by-lined with the service that wrote it, whichever is
    /// chosen afterwards.
    #[test]
    fn choosing_another_service_leaves_earlier_replies_by_lined_as_they_were() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(&mut context, task, reply("Hello there."));
        let _chosen = act(&mut chat, CHOICES[2]);
        assert_eq!(chat.provider, Provider::Gemini);
        let words = shown(&chat.screen()).join(" ");
        assert!(words.contains("OpenAI"), "{words}");
        assert!(!words.contains("Google Gemini"), "{words}");
    }

    #[test]
    fn waiting_is_stated_once_and_never_animated() {
        // There are no spinners anywhere in this system: every frame of one
        // would be a full panel refresh.
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        assert_eq!(chat.view, View::Waiting);
        let layout = last_screen(&commands).layout_with(&CLARA_BW_METRICS, &Chrome::default());
        assert!(layout
            .nodes
            .iter()
            .any(|node| node.kind == LayoutKind::ActivityLabel));
    }

    #[test]
    fn an_empty_message_is_not_sent_and_returns_to_the_conversation() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "   ");
        assert!(posted(&commands).is_none());
        assert_eq!(chat.view, View::Talking);
    }

    #[test]
    fn the_newest_message_is_always_on_the_panel_however_long_the_conversation() {
        // Nothing scrolls on an E Ink panel, so a transcript that overflows
        // has pushed the only line the reader is waiting for off the bottom.
        let mut chat = Chat::default();
        for index in 0..40 {
            chat.conversation
                .push(Role::You, format!("question {index}"));
            chat.conversation.push(
                Role::Assistant,
                "A long answer that runs on for a while so that it certainly wraps onto \
                 more than one line of the panel, several times over.",
            );
        }
        chat.conversation.push(Role::You, "the newest question");
        let layout = chat
            .screen()
            .layout_with(&CLARA_BW_METRICS, &Chrome::default());
        let newest = layout
            .nodes
            .iter()
            .rfind(|node| {
                node.text_lines
                    .iter()
                    .any(|line| line.contains("the newest question"))
            })
            .expect("the newest message is drawn at all");
        assert!(
            newest.rect.y + newest.rect.height <= CLARA_BW_METRICS.height,
            "the newest message is off the bottom of the panel: {:?}",
            newest.rect
        );
    }

    #[test]
    fn a_reply_of_several_paragraphs_becomes_several_nodes() {
        // The renderer wraps words but treats a quote as one paragraph, so a
        // blank line in the model's answer would vanish and two paragraphs
        // would run together into a wall of text. Splitting them here is what
        // keeps a long answer readable on this panel.
        let mut chat = Chat::default();
        chat.conversation
            .push(Role::Assistant, "First paragraph.\n\nSecond paragraph.");
        let paragraphs = chat
            .screen()
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::Quote(_, QuoteRole::Body)))
            .filter(|node| {
                node.text_lines
                    .iter()
                    .any(|line| line.contains("paragraph."))
            })
            .count();
        assert_eq!(paragraphs, 2, "the two paragraphs ran together");
    }

    #[test]
    fn a_long_transcript_is_paged_rather_than_trimmed_away() {
        let turns = (0..30)
            .map(|index| Turn {
                role: Role::You,
                text: format!("message {index} {}", "x".repeat(COLUMNS)),
                by: None,
            })
            .collect::<Vec<_>>();
        let pages = transcript_pages(&turns, TRANSCRIPT_LINES);
        assert!(pages.len() > 1, "nothing was paged");
        let (first, end) = pages[0];
        assert_eq!(first, 0, "the earliest turns are not on a page");
        assert!(end > first, "the first page is empty");
        let (_, end) = pages.last().copied().unwrap_or((0, 0));
        assert_eq!(end, turns.len(), "the newest turn is not on a page");
    }

    #[test]
    fn every_page_fits_its_panel_at_every_text_scale() {
        // The promise the pages make: no turn is dropped off the top of an
        // overfull page. Every page is checked, because which one is fullest
        // depends on where the measured split falls at each size.
        let mut chat = Chat::default();
        for index in 0..24 {
            chat.conversation
                .push(Role::You, format!("question {index}"));
            chat.conversation.push(
                Role::Assistant,
                "A reply long enough to wrap onto more than one line of a panel \
                 that is only a few inches across, which is the whole point.",
            );
        }
        // The fullest page is the one carrying a failure: the banner and the
        // way to try again take room the turns budget has to give back.
        chat.conversation.push(Role::You, "question that failed");
        // Every failure this application words for itself, because the
        // longest of them is the one that decides whether the page fits.
        for error in [
            kobo_sdk::TaskError::NoCredential,
            kobo_sdk::TaskError::NotFound,
            kobo_sdk::TaskError::Unauthorized,
            kobo_sdk::TaskError::RateLimited(60),
        ] {
            chat.trouble = Some(super::explain(error, Provider::Gemini));
            assert!(
                chat.can_retry(),
                "the worst page is the one with a way back"
            );
            for scale in kobo_ui::TextScale::STEPS {
                let mut metrics = CLARA_BW_METRICS;
                metrics.text_scale = scale;
                // The pages are split by measuring against the context the
                // screen is built with, so they are built for the size they
                // are checked at. A default context split them for the
                // default size, and the larger sizes were checked against
                // pages nobody had split for them.
                let context = kobo_sdk::AppRunner::with_metrics(Chat::default(), metrics).context();
                let pages = chat.measured_pages(&context).len();
                for page in 0..pages {
                    chat.pages_back = pages - 1 - page;
                    let layout = chat
                        .screen_for(&context)
                        .layout_with(&metrics, &Chrome::measuring(true));
                    for node in &layout.nodes {
                        assert!(
                            node.rect.y + node.rect.height <= metrics.height,
                            "page {page} at {scale:?} with {error:?} overflows: {:?} past {}",
                            node.kind,
                            metrics.height
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn one_enormous_turn_is_still_shown_rather_than_trimmed_away_entirely() {
        // Otherwise a single long reply would leave a blank screen, which
        // reads as a crash rather than as a long answer.
        let turns = vec![Turn {
            role: Role::You,
            text: "y".repeat(COLUMNS * TRANSCRIPT_LINES * 4),
            by: None,
        }];
        assert_eq!(transcript_pages(&turns, TRANSCRIPT_LINES).len(), 1);
    }

    #[test]
    fn paging_reaches_the_earliest_turns_and_a_reply_returns_to_the_end() {
        let mut chat = Chat::default();
        for index in 0..8 {
            chat.conversation
                .push(Role::You, format!("question {index}"));
            chat.conversation.push(
                Role::Assistant,
                "A reply long enough to wrap onto more than one line of a panel \
                 that is only a few inches across, which is the whole point.",
            );
        }
        let screen = chat.screen();
        assert_eq!(
            screen.page_turns.map(|turns| turns.previous),
            Some(action_id(EARLIER)),
            "a paged transcript offers the way back"
        );
        let mut context = Context::default();
        let mut lines = Vec::new();
        for _ in 0..14 {
            chat.on_action(&mut context, action_id(EARLIER));
            lines = shown(&last_screen(&context.take_commands()));
            if lines.iter().any(|line| line.contains("question 0")) {
                break;
            }
        }
        assert!(
            lines.iter().any(|line| line.contains("question 0")),
            "the earliest turn was never reached: {lines:?}"
        );
        // Asking something new lands the reader back on the newest page.
        let mut context = Context::default();
        chat.say(&mut context, "a fresh question");
        let lines = shown(&chat.screen());
        assert!(lines.iter().any(|line| line.contains("a fresh question")));
        assert!(
            !lines.iter().any(|line| line.contains("question 0")),
            "a new message did not return to the end"
        );
    }

    #[test]
    fn the_conversation_is_saved_and_comes_back_after_a_restart() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(&mut context, task, reply("Hello to you too."));
        let saved = context
            .take_commands()
            .iter()
            .find_map(|command| match command {
                Command::Store(StoreRequest::Save { key, value })
                    if key == super::conversation::STATE =>
                {
                    Some(value.clone())
                }
                _ => None,
            })
            .expect("the reply was saved");
        // A restart is a fresh application handed the saved bytes.
        let mut restored = Chat::default();
        let mut context = Context::default();
        restored.on_store(
            &mut context,
            StoreResult::Loaded {
                key: super::conversation::STATE.to_owned(),
                value: Some(saved),
            },
        );
        let lines = shown(&restored.screen());
        assert!(lines.iter().any(|line| line.contains("hello")));
        assert!(lines.iter().any(|line| line.contains("Hello to you too.")));
    }

    #[test]
    fn a_cancelled_question_can_be_sent_again_with_one_tap() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(&mut context, task, TaskOutcome::Cancelled);
        let screen = last_screen(&context.take_commands());
        assert!(shown(&screen).iter().any(|line| line.contains("cancelled")));
        assert!(screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id("retry"))
            .is_some());
        let commands = act(&mut chat, "retry");
        assert!(posted(&commands).is_some(), "the question was not resent");
    }

    #[test]
    fn a_missing_key_is_answered_with_how_to_install_one() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(
            &mut context,
            task,
            TaskOutcome::Failed(kobo_sdk::TaskError::NoCredential),
        );
        let lines = shown(&last_screen(&context.take_commands()));
        assert!(
            lines.join(" ").contains("kobo secret set openai"),
            "the guidance did not name the command: {lines:?}"
        );
    }

    #[test]
    fn the_key_a_conversation_needs_is_named_before_anything_is_typed() {
        // The reader used to learn that a key was needed only after typing a
        // whole question on this keyboard and waiting for it to be refused.
        let (_, mut context) = started();
        let lines = shown(&last_screen(&context.take_commands())).join(" ");
        assert!(lines.contains("OpenAI key"), "{lines}");
        assert!(lines.contains("kobo secret set openai"), "{lines}");
    }

    #[test]
    fn a_refused_request_names_the_retired_model_and_never_blames_the_key() {
        for provider in PROVIDERS {
            let advice = super::explain(kobo_sdk::TaskError::NotFound, provider);
            assert!(!advice.contains("key"), "{provider:?}: {advice}");
            assert!(advice.contains("retired"), "{provider:?}: {advice}");
            assert!(advice.contains("Store"), "{provider:?}: {advice}");
            assert!(advice.starts_with(provider.label()), "{advice}");
        }
        // A 401 is the one refusal that really is the key, and it says how
        // to replace it rather than how to check it.
        let advice = super::explain(kobo_sdk::TaskError::Unauthorized, Provider::Anthropic);
        assert!(advice.contains("kobo secret set anthropic"), "{advice}");
    }

    #[test]
    fn a_reply_that_reached_its_length_limit_offers_to_continue_and_continue_asks_for_the_rest() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "how do I make bread");
        let task = spawned(&commands);
        let mut context = Context::default();
        let cut = kobo_json::ObjectBuilder::new()
            .set(
                "choices",
                vec![kobo_json::ObjectBuilder::new()
                    .set(
                        "message",
                        kobo_json::ObjectBuilder::new()
                            .set("role", "assistant")
                            .set("content", "First you mix the flour and"),
                    )
                    .set("finish_reason", "length")],
            )
            .build()
            .to_json();
        chat.on_task(&mut context, task, TaskOutcome::Completed(cut.into_bytes()));
        let screen = last_screen(&context.take_commands());
        assert!(
            screen
                .layout_with(&CLARA_BW_METRICS, &Chrome::default())
                .rect_of_action(action_id(CONTINUE))
                .is_some(),
            "a cut-off answer had no way on"
        );
        let commands = act(&mut chat, CONTINUE);
        let (body, _) = posted(&commands).expect("continue sent a message");
        assert!(body.contains(CONTINUE_MESSAGE), "{body}");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(&mut context, task, reply("the water, then knead it."));
        let screen = last_screen(&context.take_commands());
        assert!(
            screen
                .layout_with(&CLARA_BW_METRICS, &Chrome::default())
                .rect_of_action(action_id(CONTINUE))
                .is_none(),
            "a finished answer still offered to continue"
        );
    }

    #[test]
    fn a_copy_of_the_conversation_is_prepared_for_the_computer() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(&mut context, task, reply("Hi."));
        let commands = act(&mut chat, "more");
        let _ = commands;
        act(&mut chat, super::EXPORT);
        let export = chat.export.as_ref().expect("a copy was prepared");
        assert_eq!(export.offer().format, super::ExportFormat::Text);
        assert!(export.offer().bytes > 0);
        // Its page names it in words, not by a file name with a hyphen in it.
        assert_eq!(export.offer().title, "Chat conversation");
        assert!(shown(&chat.screen())
            .iter()
            .any(|line| line.contains("Chat conversation")));
        // Back lifts the export layer and returns the transcript.
        let mut context = Context::default();
        chat.on_action(&mut context, ActionId::BACK);
        assert!(chat.export.is_none());
        let lines = shown(&chat.screen());
        assert!(lines.iter().any(|line| line.contains("hello")));
    }

    #[test]
    fn starting_over_asks_first_and_then_clears() {
        let (mut chat, _) = started();
        type_and_send(&mut chat, "hello");
        act(&mut chat, super::NEW);
        assert!(chat.confirming_new, "no confirmation was asked");
        let commands = act(&mut chat, super::CONFIRM_NEW);
        assert!(chat.conversation.turns().is_empty());
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Store(StoreRequest::Save { key, .. })
                if key == super::conversation::STATE
        )));
    }

    #[test]
    fn a_conversation_with_nothing_in_it_says_so_and_offers_the_keyboard() {
        let (chat, mut context) = started();
        let screen = last_screen(&context.take_commands());
        assert!(shown(&screen)
            .iter()
            .any(|line| line.contains("Nothing said yet")));
        assert!(screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id(TYPE))
            .is_some());
        assert!(chat.conversation.turns().is_empty());
    }

    #[test]
    fn the_way_to_the_keyboard_never_moves_however_long_the_conversation_gets() {
        // The original defect this system has already been bitten by: a
        // control below text that reflows walks down the panel as the text
        // grows, so the finger that was aimed at it lands on whatever took
        // its place. The keyboard is reached from a bar pinned to the panel
        // for exactly that reason, and this asserts the rectangle rather than
        // the intention.
        let (mut chat, mut context) = started();
        let empty = chat
            .screen()
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id(TYPE))
            .expect("the empty conversation offers the keyboard");
        for turn in 0..12 {
            chat.conversation.push(Role::You, format!("message {turn}"));
            chat.conversation.push(
                Role::Assistant,
                "A reply long enough to wrap onto more than one line of a panel \
                 that is only a few inches across, which is the whole point.",
            );
        }
        let full = chat
            .screen()
            .layout_with(&CLARA_BW_METRICS, &Chrome::default())
            .rect_of_action(action_id(TYPE))
            .expect("a full conversation still offers the keyboard");
        assert_eq!(empty, full, "the keyboard moved as the transcript grew");
        assert!(
            full.height >= CLARA_BW_METRICS.touch_target_minimum(),
            "the way to the keyboard is too small to tap: {full:?}"
        );
        let _ = &mut context;
    }

    #[test]
    fn the_service_screen_s_conversation_destination_leads_back() {
        // The nav bar is on the chooser too, and the destination that names
        // the transcript was dead there: a tap on Conversation from Service
        // repainted nothing and went nowhere.
        let (mut chat, _) = started();
        act(&mut chat, SERVICE);
        assert_eq!(chat.view, View::Choosing);
        let commands = act(&mut chat, TALK);
        assert_eq!(chat.view, View::Talking);
        assert!(!commands.is_empty(), "the way back repainted nothing");
    }

    /// The identifier the application handed to `Context::spawn`.
    fn spawned(commands: &[Command]) -> TaskId {
        commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn { task, .. } => Some(*task),
                _ => None,
            })
            .expect("a task was spawned")
    }

    #[test]
    fn an_outcome_for_some_other_task_is_ignored() {
        // Tasks report back exactly once, but nothing stops a stale outcome
        // arriving after a cancel, and mistaking one for a reply would put
        // another application's answer into this conversation.
        let (mut chat, _) = started();
        type_and_send(&mut chat, "hello");
        let mut context = Context::default();
        chat.on_task(&mut context, TaskId(999), reply("not for you"));
        assert!(context.take_commands().is_empty());
        assert_eq!(chat.view, View::Waiting);
    }

    #[test]
    fn the_conversation_survives_a_cancel_so_the_question_can_be_asked_again() {
        let (mut chat, _) = started();
        let commands = type_and_send(&mut chat, "hello");
        let task = spawned(&commands);
        let mut context = Context::default();
        chat.on_task(&mut context, task, TaskOutcome::Cancelled);
        assert!(chat.can_retry());
        assert_eq!(
            chat.conversation.turns().len(),
            1,
            "a cancel threw the question away"
        );
    }

    /// The whole point of naming the credential header: the request goes
    /// straight to the service the reader picked, with that service's key in
    /// that service's header and that service's body shape.
    #[test]
    fn choosing_a_service_changes_where_the_next_question_goes() {
        let (mut chat, _) = started();
        act(&mut chat, SERVICE);
        assert_eq!(chat.view, View::Choosing);

        let saved = act(&mut chat, CHOICES[1]);
        assert_eq!(chat.provider, Provider::Anthropic);
        assert!(
            saved.iter().any(|command| matches!(
                command,
                Command::Store(StoreRequest::Save { key, value })
                    if key == CHOSEN && value == Provider::Anthropic.key().as_bytes()
            )),
            "the choice was not remembered"
        );

        let commands = type_and_send(&mut chat, "hello");
        let request = commands
            .iter()
            .find_map(|command| match command {
                Command::Spawn {
                    work:
                        Task::Post {
                            url,
                            credential,
                            headers,
                            ..
                        },
                    ..
                } => Some((url.clone(), credential.clone(), headers.clone())),
                _ => None,
            })
            .expect("a question was asked");
        assert_eq!(request.0, Provider::Anthropic.endpoint());
        let credential = request.1.expect("a credential");
        assert_eq!(credential.header_name(), "x-api-key");
        assert_eq!(credential.secret, "anthropic");
        assert!(request
            .2
            .iter()
            .any(|header| header.name == "anthropic-version"));
    }

    /// The chooser has to say which service is already in use, and it has to
    /// say it with something the panel can actually draw: a tick character in
    /// the label rendered as a missing-glyph box on the device.
    #[test]
    fn the_service_in_use_is_marked_and_no_label_carries_a_symbol() {
        let (mut chat, _) = started();
        act(&mut chat, SERVICE);
        act(&mut chat, CHOICES[1]);
        act(&mut chat, SERVICE);
        let screen = chat.screen();
        let Some(kobo_sdk::Node::Options {
            options, selected, ..
        }) = screen
            .nodes
            .iter()
            .find(|node| matches!(node, kobo_sdk::Node::Options { .. }))
        else {
            unreachable!("the chooser is an option list")
        };
        assert_eq!(*selected, Some(1), "the service in use is not marked");
        for (index, option) in options.iter().enumerate() {
            assert_eq!(option.label, PROVIDERS[index].label());
            assert_eq!(option.summary, PROVIDERS[index].model());
            assert!(option.label.is_ascii());
        }
    }

    #[test]
    fn the_remembered_service_comes_back_and_a_stale_one_does_not() {
        let (mut chat, _) = started();
        let mut context = Context::default();
        chat.on_store(
            &mut context,
            StoreResult::Loaded {
                key: CHOSEN.to_owned(),
                value: Some(Provider::Gemini.key().as_bytes().to_vec()),
            },
        );
        assert_eq!(chat.provider, Provider::Gemini);

        // A value naming a service that no longer exists is not a reason to
        // put an error in front of someone who wanted to ask a question.
        let mut chat = Chat::default();
        let mut context = Context::default();
        chat.on_store(
            &mut context,
            StoreResult::Loaded {
                key: CHOSEN.to_owned(),
                value: Some(b"a-service-that-was-removed".to_vec()),
            },
        );
        assert_eq!(chat.provider, Provider::OpenAi);
    }

    /// The bar carries three destinations now, and it still must not move: a
    /// control that walks down the panel as the transcript grows is one that
    /// leaves from under a finger already on its way down.
    #[test]
    fn the_bar_is_in_the_same_place_however_long_the_conversation_is() {
        let bar = |chat: &Chat| {
            chat.screen()
                .layout_with(&CLARA_BW_METRICS, &Chrome::default())
                .nodes
                .iter()
                .filter(|node| {
                    matches!(
                        node.kind,
                        LayoutKind::NavDestination(..) | LayoutKind::NavDestinationSelected(..)
                    )
                })
                .map(|node| node.rect)
                .collect::<Vec<_>>()
        };
        let (mut chat, _) = started();
        let empty = bar(&chat);
        assert_eq!(empty.len(), 3, "three destinations");
        for index in 0..12 {
            chat.conversation
                .push(Role::You, format!("question {index}"));
            chat.conversation
                .push(Role::Assistant, "A reasonably long answer. ".repeat(6));
        }
        assert_eq!(bar(&chat), empty, "the bar moved as the transcript grew");
    }
    #[test]
    fn the_service_list_opens_on_the_page_that_holds_the_service_in_use() {
        let metrics = kobo_ui::DisplayMetrics {
            text_scale: kobo_ui::TextScale::Largest,
            width: 1448,
            height: 1072,
            pixels_per_inch: 300,
        };
        let mut runner = kobo_sdk::AppRunner::with_metrics(Chat::default(), metrics);
        // Counted once the runner has put the reader's own faces in place,
        // because the rows on a page are counted in them.
        let per_page = kobo_sdk::options_per_page(&runner.context().metrics(), true).max(1);
        runner.app_mut().provider = PROVIDERS[2];
        runner.action(action_id(SERVICE));
        assert_eq!(
            usize::from(runner.app().service_page),
            2 / per_page,
            "the list opened away from the service in use"
        );
        runner.action(action_id(super::SERVICES_BACK));
        runner.action(action_id(super::SERVICES_BACK));
        assert_eq!(runner.app().service_page, 0);
        for _ in 0..4 {
            runner.action(action_id(super::SERVICES_NEXT));
        }
        assert_eq!(
            usize::from(runner.app().service_page),
            (PROVIDERS.len() - 1) / per_page,
            "the list turned past its last page"
        );
    }

    #[test]
    fn service_rows_fit_and_select_their_provider_at_every_text_size() {
        // Exercise the 300ppi panel geometries in portrait and logical landscape.
        // The Elipsa 227ppi profile is verified in its own native-renderer
        // process: an installed real-font typesetter retains its initial PPI.
        for (width, height, pixels_per_inch) in [
            (1072, 1448, 300),
            (1448, 1072, 300),
            (1264, 1680, 300),
            (1680, 1264, 300),
        ] {
            for scale in kobo_ui::TextScale::STEPS {
                let metrics = kobo_ui::DisplayMetrics {
                    text_scale: scale,
                    width,
                    height,
                    pixels_per_inch,
                };
                let mut runner = kobo_sdk::AppRunner::with_metrics(Chat::default(), metrics);
                let per_page = kobo_sdk::options_per_page(&metrics, true).max(1);
                for (index, provider) in PROVIDERS.iter().enumerate() {
                    runner.app_mut().view = View::Choosing;
                    runner.app_mut().service_page = u16::try_from(index / per_page).unwrap();
                    let screen = runner
                        .app()
                        .screen_for(&runner.context())
                        .with_own_back(true);
                    let chrome = kobo_ui::Chrome::for_screen(
                        &screen,
                        false,
                        kobo_ui::Chrome::measuring(true).status,
                    );
                    let diagnostics = screen.diagnostics(&metrics, &chrome);
                    assert!(
                        !diagnostics.has_errors(),
                        "{width}x{height} {pixels_per_inch}ppi {scale:?}: {:?}",
                        diagnostics.issues
                    );
                    let action = action_id(CHOICES[index]);
                    let rect = diagnostics
                        .layout
                        .rect_of_action(action)
                        .expect("provider row");
                    assert_eq!(
                        diagnostics
                            .layout
                            .hit_test(rect.x + rect.width / 2, rect.y + rect.height / 2),
                        Some(action)
                    );
                    let commands = runner.action(action);
                    assert_eq!(runner.app().provider, *provider);
                    assert!(commands.iter().any(|command| matches!(command,Command::Store(StoreRequest::Save{key,value}) if key==CHOSEN && value==provider.key().as_bytes())));
                }
            }
        }
    }
}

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
    fn the_first_screen_with_its_key_command_fits_every_panel() {
        for metrics in panels() {
            for provider in conversation::PROVIDERS {
                let app = Chat {
                    provider,
                    ..Chat::default()
                };
                let runner = kobo_sdk::AppRunner::with_metrics(app, metrics);
                let pages = runner.app().measured_pages(&runner.context());
                fits(&runner.app().transcript_page(&pages, 0), metrics);
            }
        }
    }

    #[test]
    fn a_long_answer_that_was_cut_short_keeps_its_continue_on_every_panel() {
        for metrics in panels() {
            let mut app = Chat::default();
            app.conversation.push(Role::You, "how do I make bread");
            app.conversation.push_reply(
                conversation::Completion {
                    text: "Mix the flour, water, salt and yeast, then knead it. ".repeat(30),
                    cut_short: true,
                },
                Provider::OpenAi,
            );
            let runner = kobo_sdk::AppRunner::with_metrics(app, metrics);
            let pages = runner.app().measured_pages(&runner.context());
            let latest = runner.app().transcript_page(&pages, 0);
            fits(&latest, metrics);
            assert!(
                latest
                    .layout_with(&metrics, &kobo_sdk::Chrome::measuring(true))
                    .rect_of_action(action_id(CONTINUE))
                    .is_some(),
                "{metrics:?}: Continue fell off the newest page"
            );
        }
    }

    #[test]
    fn seeded_conversation_keeps_every_turn_on_measured_pages() {
        for metrics in panels() {
            let mut app = Chat::default();
            for index in 0..8 {
                app.conversation
                    .push(Role::You, format!("question {index}"));
                app.conversation.push(Role::Assistant,
                    "A reply long enough to wrap onto more than one line of a panel that is only a few inches across, which is the whole point.");
            }
            let runner = kobo_sdk::AppRunner::with_metrics(app, metrics);
            let pages = runner.app().measured_pages(&runner.context());
            assert_eq!(
                pages
                    .iter()
                    .flatten()
                    .map(|part| part.turn)
                    .collect::<Vec<_>>(),
                (0..16).collect::<Vec<_>>()
            );
            for page in 0..pages.len() {
                fits(&runner.app().transcript_page(&pages, page), metrics);
            }
        }
    }
}

#[cfg(test)]
mod long_turn_regression_tests {
    use super::*;
    #[test]
    fn long_single_turn_fits_every_page() {
        for role in [Role::You, Role::Assistant] {
            let metrics = kobo_sdk::DisplayMetrics {
                text_scale: kobo_ui::TextScale::Largest,
                ..kobo_ui::CLARA_BW_METRICS
            };
            let mut app = Chat::default();
            app.conversation.push(
                role,
                "A normal long answer with explanatory prose. ".repeat(40),
            );
            let runner = kobo_sdk::AppRunner::with_metrics(app, metrics);
            let pages = runner.app().measured_pages(&runner.context());
            assert!(pages.len() > 1);
            let expected = display_text(&runner.app().conversation.turns()[0]);
            let actual: String = pages
                .iter()
                .flatten()
                .map(|part| part.text.as_str())
                .collect();
            assert_eq!(
                actual, expected,
                "pagination must preserve the entire displayed turn"
            );
            let mut offset = 0;
            let boundaries: Vec<_> = expected
                .grapheme_indices(true)
                .map(|(index, _)| index)
                .chain([expected.len()])
                .collect();
            for part in pages.iter().flatten() {
                assert!(boundaries.contains(&offset));
                offset += part.text.len();
            }
            assert_eq!(offset, expected.len());
            for page in 0..pages.len() {
                let screen = runner.app().transcript_page(&pages, page);
                assert!(
                    !screen
                        .diagnostics(&metrics, &kobo_ui::Chrome::measuring(true))
                        .has_errors(),
                    "page {page}: {:?}",
                    screen
                        .diagnostics(&metrics, &kobo_ui::Chrome::measuring(true))
                        .issues
                );
            }
        }
    }

    #[test]
    fn long_turns_preserve_graphemes_and_latest_controls() {
        let metrics = kobo_sdk::DisplayMetrics {
            text_scale: kobo_ui::TextScale::Largest,
            ..kobo_ui::CLARA_BW_METRICS
        };
        for state in [View::Talking, View::Waiting] {
            let mut app = Chat {
                view: state,
                ..Chat::default()
            };
            app.conversation.push(
                Role::Assistant,
                format!(
                    "{}\n{{\"options\":[\"Continue\",\"Explain\"]}}",
                    "Words and e\u{301} and \u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}. ".repeat(80)
                ),
            );
            let runner = kobo_sdk::AppRunner::with_metrics(app, metrics);
            let pages = runner.app().measured_pages(&runner.context());
            let expected = display_text(&runner.app().conversation.turns()[0]);
            assert_eq!(
                pages
                    .iter()
                    .flatten()
                    .map(|part| part.text.as_str())
                    .collect::<String>(),
                expected
            );
            let boundaries: Vec<_> = expected
                .grapheme_indices(true)
                .map(|(index, _)| index)
                .chain([expected.len()])
                .collect();
            let mut offset = 0;
            for part in pages.iter().flatten() {
                assert!(boundaries.contains(&offset));
                offset += part.text.len();
            }
            for back in 0..pages.len() {
                let screen = runner.app().transcript_page(&pages, back);
                let layout = screen.layout_with(&metrics, &kobo_ui::Chrome::measuring(true));
                let action = if state == View::Waiting {
                    CANCEL
                } else {
                    OPTIONS[0]
                };
                assert_eq!(
                    layout.rect_of_action(action_id(action)).is_some(),
                    back == 0
                );
                // Unsupported emoji remain explicit renderer diagnostics, not
                // a reason to split every grapheme into a separate page.
                assert!(!screen
                    .diagnostics(&metrics, &kobo_ui::Chrome::measuring(true))
                    .issues
                    .iter()
                    .any(|issue| matches!(
                        issue.kind,
                        kobo_sdk::LayoutIssueKind::Clipped
                            | kobo_sdk::LayoutIssueKind::TextOverflow
                            | kobo_sdk::LayoutIssueKind::ContentOverflow { .. }
                            | kobo_sdk::LayoutIssueKind::InteractiveOffscreen
                    )));
            }
            assert!(pages.len() < 80);
        }
    }
}

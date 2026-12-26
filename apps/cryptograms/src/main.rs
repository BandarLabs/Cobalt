//! Quotations in a letter for letter code, to be worked out on one page.
//!
//! The quotation and the alphabet are always on the panel together. A letter
//! goes in everywhere its code letter stands, which is one change of the
//! screen for one tap.

mod art;
mod game;
mod ink;
mod quotes;
mod recover;
mod saved;
mod sheet;

use art::{Contents, Counts, Keys, Page, Plan};
use game::{Entered, History, Progress};
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DialogAction, DisplayMetrics, KoboApp, Orientation,
    Screen, ScreenBuilder, StoreResult,
};
use kobo_state::draft::{Draft, Status};
use quotes::{capital, small, Part, Quote, PARTS};
use sheet::{link, room_on, Link, Sheet};
use std::process::ExitCode;

const NAME: &str = "cryptograms";
const TITLE: &str = "Cryptograms";
/// Where the handles of the pictures are counted from. The alphabet has its
/// own, since it is on the page with the code.
const PICTURE: u32 = 100;
const KEYS: u32 = 200;

/// What the menu holds after New game.
const MENU: [(&str, &str); 4] = [
    ("show", "Show a letter"),
    ("mistakes", "Show mistakes"),
    ("restart", "Clear all letters"),
    ("list", "Cryptograms"),
];

const RULES: &str = "Each letter of a quotation has been changed for another, the same one all through. If Q stands for E, every Q is an E. No letter stands for itself. Spaces and marks are as they were printed.\n\nThe code is under the lines. Tap a letter of it, then tap what you take it for in the alphabet. The letter goes in everywhere, and the next empty place is chosen. Letters already used are faint.\n\nA letter alone is nearly always A or I. A letter after an apostrophe is often S or T. Counts lists the code letters by how often they appear, with the commonest letters of all the quotations here to hold them against.\n\nNothing is said about mistakes until you ask. Show mistakes, in More, puts a line through each wrong letter. Show a letter puts in the right one for the chosen place.\n\nUndo takes back the last change. Clear empties the chosen place.\n\nThe author and the work are given when the quotation is solved. The list has three parts. The longer quotations with more short words come first, and are easier.\n\nYour letters are saved as you go.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    List,
    Board,
    Counts,
    Restart,
    Rules,
}

struct Cryptograms {
    quotes: &'static [Quote],
    games: Vec<Progress>,
    current: usize,
    view: View,
    history: History,
    /// Code letters marked wrong, until their letter is changed.
    struck: [bool; 26],
    /// The answer to the last tap, in place of the count of the code letter.
    notice: Option<String>,
    loaded: bool,
    load_error: Option<String>,
    set_aside: recover::SetAside,
    draft: Draft,
    active: Option<u64>,
    menu: Menu,
    /// The first cryptogram on the page of the list that is open.
    list_at: usize,
    rules_page: usize,
    rules_from_list: bool,
}

impl Default for Cryptograms {
    fn default() -> Self {
        let quotes = quotes::all();
        Self {
            quotes,
            games: vec![Progress::default(); quotes.len()],
            current: 0,
            view: View::List,
            history: History::default(),
            struck: [false; 26],
            notice: None,
            loaded: false,
            load_error: None,
            set_aside: recover::SetAside::default(),
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("empty draft"),
            active: None,
            menu: Menu::default(),
            list_at: 0,
            rules_page: 0,
            rules_from_list: false,
        }
    }
}

/// Adds the turns at the foot, which a list of one page goes without.
fn turns(screen: ScreenBuilder, name: &str, page: usize, pages: usize) -> ScreenBuilder {
    if pages < 2 {
        return screen;
    }
    screen
        .page_turns(format!("{name}-previous"), format!("{name}-next"))
        .page_position(
            u16::try_from(page + 1).unwrap_or(1),
            u16::try_from(pages).unwrap_or(1),
        )
}

/// What a page says where the runtime would take no picture of it.
fn undrawn(screen: ScreenBuilder) -> ScreenBuilder {
    screen.text("The page could not be drawn. Close the app and open it again.")
}

fn times(count: usize) -> String {
    match count {
        1 => "once".into(),
        2 => "twice".into(),
        more => format!("{more} times"),
    }
}

impl Cryptograms {
    fn quote(&self) -> &'static Quote {
        &self.quotes[self.current]
    }

    fn game(&self) -> &Progress {
        &self.games[self.current]
    }

    fn title(&self) -> String {
        format!("Cryptogram {}", self.current + 1)
    }

    fn save(&mut self, context: &mut Context) {
        let playing = self.view != View::List;
        self.draft
            .replace(saved::encode(
                self.quotes,
                &self.games,
                self.current,
                playing,
            ))
            .expect("bounded record");
        self.pump(context);
    }

    fn pump(&mut self, context: &mut Context) {
        if let Some(write) = self.draft.begin() {
            self.active = Some(write.revision);
            context.store().save(saved::KEY, write.bytes);
        }
    }

    fn show(&self, context: &mut Context) {
        let screen = self.screen(context);
        context.set_screen(screen);
    }

    /// The page as it stands. A picture on it goes out through `context` on
    /// the way.
    fn screen(&self, context: &mut Context) -> Screen {
        match self.view {
            _ if !self.loaded => self.opening_screen(context),
            View::List => self.list_screen(context),
            View::Board if self.game().solved(self.quote()) => self.finished_screen(context),
            View::Board => self.board_screen(context),
            View::Counts => self.counts_screen(context),
            View::Restart => self.restart_screen(),
            View::Rules => self.rules_screen(context),
        }
    }

    fn opening_screen(&self, context: &Context) -> Screen {
        let head = || ScreenBuilder::new(NAME).top_bar(TITLE);
        match &self.load_error {
            Some(error) => self.set_aside.screen(
                head,
                &context.metrics(),
                error,
                &recover::Wording {
                    title: "Cannot open progress",
                    kept: "Your saved letters have been kept.",
                    explain: "What was saved stays on the reader as a separate copy, and every cryptogram starts again empty.",
                },
            ),
            None => head().text("Opening cryptograms…").build(),
        }
    }

    /// Says that the last change is not on the disk, above whatever is shown.
    /// The cryptogram stays open under it, since no letter is lost while the
    /// app is.
    fn warned(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if matches!(self.draft.status(), Status::Failed(_)) {
            screen
                .banner(
                    BannerLevel::Attention,
                    "Not saved. The reader may be full. Remove something, then retry.",
                )
                .banner_action("retry-save", "Retry saving")
        } else {
            screen
        }
    }

    // The list.

    /// The list round its picture.
    fn list_page(&self, sheet: Sheet, page: usize, pages: usize) -> Screen {
        let solved = self.games.iter().filter(|game| game.solved_once).count();
        let screen = self
            .warned(
                ScreenBuilder::new(NAME)
                    .top_bar(TITLE)
                    .top_bar_action(chrome::RULES, chrome::RULES_LABEL),
            )
            .secondary(format!("{solved} of {} solved", self.quotes.len()));
        turns(sheet.on(screen), "list", page, pages).build()
    }

    fn contents(&self, metrics: &DisplayMetrics) -> Contents {
        let room = room_on(metrics, |sheet| self.list_page(sheet, 0, 99));
        Contents::new(metrics, metrics.content_width(), room)
    }

    /// The first cryptogram of every page of the list. A part of the list
    /// always starts a page of its own.
    fn page_starts(&self, contents: &Contents) -> Vec<usize> {
        (0..PARTS.len())
            .map(|index| Part::at(index, self.quotes.len()))
            .flat_map(|part| (part.start..part.end).step_by(contents.count()))
            .collect()
    }

    /// Which of those pages is open.
    fn page_open(&self, starts: &[usize]) -> usize {
        let after = starts.partition_point(|start| *start <= self.list_at);
        after.saturating_sub(1)
    }

    fn list_screen(&self, context: &mut Context) -> Screen {
        let contents = self.contents(&context.metrics());
        let starts = self.page_starts(&contents);
        let page = self.page_open(&starts);
        let first = starts[page];
        let part = Part::holding(first, self.quotes.len());
        let canvas = contents.draw(self.quotes, &self.games, &part, first);
        let mut links: Vec<Link> = (0..PARTS.len())
            .map(|index| link(&format!("part-{index}"), contents.tab(index)))
            .collect();
        links.extend(
            (first..part.end.min(first + contents.count()))
                .enumerate()
                .map(|(slot, index)| link(&format!("quote-{index}"), contents.place(slot))),
        );
        match Sheet::new(context, PICTURE, &canvas, &links) {
            Some(sheet) => self.list_page(sheet, page, starts.len()),
            None => undrawn(ScreenBuilder::new(NAME).top_bar(TITLE)).build(),
        }
    }

    fn open_list(&mut self) {
        self.view = View::List;
        self.list_at = self.current;
    }

    /// The next cryptogram down the list with nothing in it, then the next one
    /// not solved, going round to the top.
    fn next_quote(&self) -> Option<usize> {
        let count = self.quotes.len();
        let after = || (1..count).map(|step| (self.current + step) % count);
        after()
            .find(|index| !self.games[*index].started() && !self.games[*index].solved_once)
            .or_else(|| after().find(|index| !self.games[*index].solved_once))
    }

    fn open(&mut self, index: usize) {
        self.current = index.min(self.quotes.len().saturating_sub(1));
        self.history.clear();
        self.struck = [false; 26];
        self.notice = None;
        self.view = View::Board;
    }

    // The cryptogram.

    /// One line over the code: the answer to the last tap, or how often the
    /// chosen code letter appears.
    fn line(&self) -> String {
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        let code = self.game().code(self.quote());
        let count = times(self.quote().counts()[code]);
        match self.game().guesses[code] {
            Some(guess) => format!(
                "{} appears {count}, taken for {}.",
                capital(code),
                capital(guess)
            ),
            None => format!("{} appears {count}.", capital(code)),
        }
    }

    fn board_head(&self, line: &str) -> ScreenBuilder {
        let screen =
            ScreenBuilder::new(NAME)
                .owns_back(true)
                .game_top_bar(self.title(), self.menu, MENU);
        self.warned(screen).secondary(line)
    }

    fn board_foot(screen: ScreenBuilder) -> ScreenBuilder {
        screen.game_actions(true, [("clear", "Clear"), ("counts", "Counts")])
    }

    /// The room left for the code between the line over it and the alphabet
    /// at its full size.
    fn code_room(&self, metrics: &DisplayMetrics) -> i32 {
        const SPARE: i32 = 8;
        let head = self.board_head(FILLED);
        let whole = room_on(metrics, |sheet| {
            let code = Sheet::blank(SPARE);
            Self::board_foot(sheet.on(code.on(head.clone()).fill())).build()
        });
        let keys = Keys::new(metrics, metrics.content_width());
        whole + SPARE - keys.height - metrics.tenth_mm(30)
    }

    fn board_screen(&self, context: &mut Context) -> Screen {
        let quote = self.quote();
        let metrics = context.metrics();
        let plan = Plan::new(
            &metrics,
            metrics.content_width(),
            self.code_room(&metrics),
            &quote.text,
        );
        let canvas = art::draw(
            &plan,
            &Page {
                quote,
                guesses: &self.game().guesses,
                at: self.game().at,
                struck: &self.struck,
            },
        );
        let screen = self.board_head(&self.line());
        let links: Vec<Link> = plan
            .places
            .iter()
            .enumerate()
            .map(|(index, place)| link(&format!("place-{index}"), *place))
            .collect();
        let screen = match Sheet::new(context, PICTURE, &canvas, &links) {
            Some(sheet) => sheet.on(screen),
            None => undrawn(screen),
        };
        // The alphabet stands at the foot whatever the length of the
        // quotation, so that a letter is always in the same place.
        let keys = Keys::new(&metrics, metrics.content_width());
        let chosen = self.game().guesses[self.game().code(quote)];
        let canvas = keys.draw(&self.game().guesses, chosen);
        let links: Vec<Link> = (0..26)
            .map(|letter| link(&format!("key-{}", small(letter)), keys.place(letter)))
            .collect();
        let screen = screen.fill();
        let screen = match Sheet::new(context, KEYS, &canvas, &links) {
            Some(sheet) => sheet.on(screen),
            None => undrawn(screen),
        };
        Self::board_foot(screen).build()
    }

    /// The solved quotation in reading type, with where it comes from.
    fn finished_screen(&self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let next = self.next_quote();
        let dress = |sheet: Sheet| {
            let screen = sheet.on(self.board_head(&self.help_line()));
            if next.is_some() {
                screen.bottom_action("next", "Next cryptogram").build()
            } else {
                screen.bottom_action("list", "Cryptograms").build()
            }
        };
        let room = room_on(&metrics, dress);
        let canvas = art::finished(&metrics, (metrics.content_width(), room), self.quote());
        Sheet::new(context, PICTURE, &canvas, &[]).map_or_else(
            || undrawn(self.board_head(&self.help_line())).build(),
            dress,
        )
    }

    /// What help a solved cryptogram took.
    fn help_line(&self) -> String {
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        let game = self.game();
        let letters = match game.shown {
            0 => None,
            1 => Some("1 letter shown".to_owned()),
            more => Some(format!("{more} letters shown")),
        };
        let mistakes = match game.checked {
            0 => None,
            count => Some(format!("mistakes shown {}", times(count as usize))),
        };
        let help: Vec<String> = letters.into_iter().chain(mistakes).collect();
        if help.is_empty() {
            "Solved with nothing shown.".into()
        } else {
            format!("Solved. {}.", sentence(&help.join(", ")))
        }
    }

    fn counts_screen(&self, context: &mut Context) -> Screen {
        let quote = self.quote();
        let metrics = context.metrics();
        let commonest: Vec<String> = quotes::commonest(self.quotes, 9)
            .into_iter()
            .map(String::from)
            .collect();
        let head = ScreenBuilder::new(NAME)
            .owns_back(true)
            .top_bar("Counts")
            .secondary(format!(
                "Commonest letters in all {} quotations: {}",
                self.quotes.len(),
                commonest.join(" ")
            ));
        let room = room_on(&metrics, |sheet| sheet.on(head.clone()).build());
        let counts = Counts::new(&metrics, metrics.content_width(), room, quote);
        let canvas = counts.draw(quote, &self.game().guesses);
        let links: Vec<Link> = counts
            .lines
            .iter()
            .map(|(code, place)| link(&format!("code-{}", small(*code)), *place))
            .collect();
        match Sheet::new(context, PICTURE, &canvas, &links) {
            Some(sheet) => sheet.on(head).build(),
            None => undrawn(head).build(),
        }
    }

    fn restart_screen(&self) -> Screen {
        ScreenBuilder::new(NAME)
            .top_bar(self.title())
            .owns_back(true)
            .confirmation(
                "Clear all letters?",
                "A cryptogram you have solved keeps its title on the list.",
                DialogAction::new("confirm-restart", "Clear all"),
                DialogAction::new("board", "Keep them"),
            )
            .build()
    }

    fn rules_screen(&self, context: &Context) -> Screen {
        let pages = context.paginate(RULES, true);
        let page = self.rules_page.min(pages.len().saturating_sub(1));
        let mut screen = ScreenBuilder::new(NAME)
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true);
        for paragraph in pages.get(page).into_iter().flatten() {
            screen = screen.text(paragraph);
        }
        turns(screen, "rules", page, pages.len()).build()
    }

    // Taps.

    fn answer(&mut self, entered: Entered) {
        self.notice = match entered {
            Entered::Set | Entered::Solved => None,
            Entered::Moved { from } => Some(format!(
                "Taken from {}, which is empty again.",
                capital(from)
            )),
            Entered::FilledWithMistakes => Some(FILLED.into()),
        };
    }

    fn enter(&mut self, letter: usize) {
        let quote = self.quote();
        let game = &mut self.games[self.current];
        self.history.remember(game);
        self.struck[game.code(quote)] = false;
        let entered = game.enter(quote, letter);
        if let Entered::Moved { from } = entered {
            self.struck[from] = false;
        }
        self.answer(entered);
    }

    fn shared_tap(&mut self, tap: Tap) {
        match tap {
            Tap::Menu => {}
            Tap::Undo => {
                if self.history.undo(&mut self.games[self.current]) {
                    self.struck = [false; 26];
                } else {
                    self.notice = Some(chrome::NOTHING_TO_UNDO.into());
                }
            }
            Tap::Rules => {
                self.rules_page = 0;
                self.rules_from_list = self.view == View::List;
                self.view = View::Rules;
            }
            Tap::NewGame => {
                if let Some(next) = self.next_quote() {
                    self.open(next);
                } else {
                    self.notice = Some("Every other cryptogram is solved.".into());
                }
            }
        }
    }

    fn board_tap(&mut self, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let quote = self.quote();
        if is("list") {
            self.open_list();
            return;
        }
        if is("restart") {
            if self.game().started() {
                self.view = View::Restart;
            } else {
                self.notice = Some("There are no letters to clear.".into());
            }
            return;
        }
        if self.game().solved(quote) {
            if is("next") {
                if let Some(next) = self.next_quote() {
                    self.open(next);
                }
            } else if is("show") || is("mistakes") {
                self.notice = Some("This one is solved.".into());
            }
            return;
        }
        if is("counts") {
            self.view = View::Counts;
        } else if is("clear") {
            let game = &mut self.games[self.current];
            let code = game.code(quote);
            if game.guesses[code].is_some() {
                self.history.remember(game);
                game.clear(quote);
                self.struck[code] = false;
            } else {
                self.notice = Some("This place is already empty.".into());
            }
        } else if is("show") {
            let game = &mut self.games[self.current];
            self.history.remember(game);
            let (code, entered) = game.show_letter(quote);
            self.struck[code] = false;
            self.answer(entered);
            if matches!(entered, Entered::Set | Entered::Moved { .. }) {
                self.notice = Some(format!(
                    "{} stands for {}.",
                    capital(code),
                    capital(quote.meaning(code))
                ));
            }
        } else if is("mistakes") {
            self.show_mistakes();
        } else if let Some(letter) = (0..26).find(|letter| is(&format!("key-{}", small(*letter)))) {
            self.enter(letter);
        } else if let Some(place) =
            (0..quote.letters().count()).find(|place| is(&format!("place-{place}")))
        {
            self.games[self.current].at = place;
        }
    }

    fn show_mistakes(&mut self) {
        let quote = self.quote();
        let game = &mut self.games[self.current];
        if game.guesses.iter().all(Option::is_none) {
            self.notice = Some("No letters are in yet.".into());
            return;
        }
        let wrong = game.mistakes(quote);
        game.checked = game.checked.saturating_add(1);
        self.struck = [false; 26];
        for code in &wrong {
            self.struck[*code] = true;
        }
        self.notice = Some(match wrong.len() {
            0 => "No mistakes so far.".into(),
            1 => "1 letter is wrong and has a line through it.".into(),
            more => format!("{more} letters are wrong and have a line through them."),
        });
    }

    fn turn(page: &mut usize, pages: usize, name: &str, action: ActionId) {
        if action == action_id(&format!("{name}-previous")) {
            *page = page.saturating_sub(1);
        } else if action == action_id(&format!("{name}-next")) {
            *page = (*page + 1).min(pages.saturating_sub(1));
        }
    }

    fn back(&mut self) {
        match self.view {
            View::List => {}
            View::Board => self.open_list(),
            View::Rules if self.rules_from_list => self.view = View::List,
            View::Rules | View::Counts | View::Restart => self.view = View::Board,
        }
    }

    /// Reads one tap on a screen that is open and saved or saving.
    fn tapped(&mut self, context: &Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if matches!(self.view, View::Board | View::List) {
            // The answer to one tap goes with the next.
            self.notice = None;
            if let Some(tap) = self.menu.read(action) {
                self.shared_tap(tap);
                return;
            }
        }
        if action == ActionId::BACK || is("board") {
            self.back();
            return;
        }
        match self.view {
            View::List => {
                if let Some(index) =
                    (0..self.quotes.len()).find(|index| is(&format!("quote-{index}")))
                {
                    self.open(index);
                } else if let Some(part) =
                    (0..PARTS.len()).find(|index| is(&format!("part-{index}")))
                {
                    self.list_at = Part::at(part, self.quotes.len()).start;
                } else {
                    let starts = self.page_starts(&self.contents(&context.metrics()));
                    let mut page = self.page_open(&starts);
                    Self::turn(&mut page, starts.len(), "list", action);
                    self.list_at = starts[page];
                }
            }
            View::Board => self.board_tap(action),
            View::Counts => {
                let coded = self.quote().coded();
                if let Some(place) = coded
                    .iter()
                    .position(|code| is(&format!("code-{}", small(*code))))
                {
                    self.games[self.current].at = place;
                    self.view = View::Board;
                }
            }
            View::Restart => {
                if is("confirm-restart") {
                    self.games[self.current].restart();
                    self.open(self.current);
                }
            }
            View::Rules => {
                let pages = context.paginate(RULES, true).len();
                Self::turn(&mut self.rules_page, pages, "rules", action);
            }
        }
    }
}

/// Said when no place is empty and the quotation is not yet right. It is the
/// longest line over the code, so the room is measured with it.
const FILLED: &str = "Filled in, with mistakes. More has Show mistakes.";

/// The same words with their first letter as a sentence has it.
fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

impl KoboApp for Cryptograms {
    fn on_start(&mut self, context: &mut Context) {
        context.set_orientation(Orientation::Portrait);
        context.store().load(saved::KEY);
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != saved::KEY || self.loaded {
            return;
        }
        match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => match saved::decode(self.quotes, &bytes) {
                Ok(record) => {
                    self.games = record.games;
                    self.current = record.current;
                    self.draft = Draft::restored(bytes, saved::LIMIT).expect("validated record");
                    self.loaded = true;
                    self.load_error = None;
                    if record.playing {
                        self.view = View::Board;
                    } else {
                        self.open_list();
                    }
                }
                Err(error) => {
                    self.load_error = Some(error.to_string());
                    self.set_aside.hold(bytes);
                }
            },
            StoreResult::Loaded { value: None, .. } => {
                self.loaded = true;
                self.load_error = None;
            }
            _ => self.load_error = Some("Storage could not be read.".into()),
        }
        self.show(context);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.set_aside.on_keys(context, saved::KEY, result) {
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(kept) = self.set_aside.on_save(key, &result) {
            // With the copy made, the record is forgotten, so that opening
            // the app again finds the list and not the same failure.
            if kept {
                self.loaded = true;
                self.load_error = None;
                context.store().forget(saved::KEY);
            }
            self.show(context);
            return;
        }
        if key != saved::KEY {
            return;
        }
        let Some(revision) = self.active.take() else {
            return;
        };
        self.draft.finish(
            revision,
            if matches!(result, StoreResult::Saved { .. }) {
                Ok(())
            } else {
                Err("Storage could not be written.".into())
            },
        );
        self.pump(context);
        // An ordinary save changes nothing on the page, and drawing it again
        // would cost the panel a second refresh for every letter put in.
        if matches!(self.draft.status(), Status::Failed(_)) {
            self.show(context);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.pump(context);
    }

    fn can_suspend(&self) -> bool {
        !self.loaded || matches!(self.draft.status(), Status::Saved)
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if !self.loaded {
            if self.set_aside.action(context, action) {
                self.show(context);
            } else if action == action_id("retry-load")
                && !self.set_aside.busy()
                && self.load_error.take().is_some()
            {
                self.set_aside.clear();
                context.store().load(saved::KEY);
                self.show(context);
            }
            return;
        }
        if action == action_id("retry-save") {
            self.draft.retry();
            self.pump(context);
            self.show(context);
            return;
        }
        let before = (self.games.clone(), self.current, self.view == View::List);
        self.tapped(context, action);
        if before != (self.games.clone(), self.current, self.view == View::List) {
            self.save(context);
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run(NAME, Cryptograms::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cryptograms: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;

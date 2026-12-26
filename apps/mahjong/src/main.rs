//! Mahjong Solitaire: take a layout apart by matching free pairs of tiles.
//!
//! The table is one picture. A tap picks a tile up and a second takes the
//! pair, and each tap sends the picture once. Deals are numbered and built
//! backwards, so every one of them can be cleared.
mod board;
mod hints;
mod pages;
mod recover;
mod saved;
mod shapes;
mod table;
#[cfg(test)]
mod tests;

use board::{Game, Step, DEALS};
use hints::Outlook;
use kobo_pieces::{Canvas, Tiles};
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Chrome, Context, DisplayMetrics, KoboApp, PictureHandle,
    PictureLink, Screen, ScreenBuilder, StoreResult, TilePicture,
};
use kobo_state::draft::{Draft, Status};
use pages::{Choice, Won};
use saved::Shelf;
use std::process::ExitCode;
use table::{Chart, Plan, TABLE};

/// The table, sent again for each new position.
const BOARD: PictureHandle = PictureHandle(1);
/// The whole set in order.
const SET: PictureHandle = PictureHandle(2);
/// Stands in for the first while the room there is for it is measured.
const PROBE: PictureHandle = PictureHandle(9);
/// Taller than any panel: a picture takes whatever height the page has left.
const TALLEST_MM: u16 = 600;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    Play,
    #[default]
    New,
    Number,
    Restart,
    Rules,
}

/// Everything the picture depends on, so a menu opening over it does not draw
/// and send it again.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Look {
    Table {
        game: Game,
        held: Vec<usize>,
        shade: bool,
        size: (i32, i32),
    },
    Choice(Choice),
    Won(Won, (i32, i32)),
}

/// Puts the picture on its page. It is measured against the panel and reaches
/// the bezel, so what it is measured with has to be one that stops at the
/// bar under it.
fn with_picture(
    screen: ScreenBuilder,
    picture: TilePicture,
    links: Vec<PictureLink>,
) -> ScreenBuilder {
    if picture.handle == PROBE {
        screen.unframed_picture(picture, TALLEST_MM)
    } else {
        screen.full_bleed_picture(picture, TALLEST_MM)
    }
    .picture_links(links)
}

/// The pages that are a picture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    Table,
    Choice,
    Won,
}

type Shown = (Look, TilePicture, Vec<PictureLink>);

#[derive(Default)]
struct Pictures {
    /// The height left for the picture, and what that was measured for: the
    /// panel, the page, and whether a warning stands over it.
    room: Option<(DisplayMetrics, Page, bool, (i32, i32))>,
    shown: Option<Shown>,
    set: Option<(i32, i32, TilePicture)>,
    /// The six layouts, drawn small for a page of this size.
    small: Option<((i32, i32), Vec<Canvas>)>,
}

struct Mahjong {
    shelf: Shelf,
    view: View,
    menu: Menu,
    /// The layout the New game page is set to.
    setup: usize,
    entry: String,
    held: Option<usize>,
    /// The pair a hint points at. A tap on either takes both.
    hinted: Option<(usize, usize)>,
    /// The way to win the last hint found, so the next one goes on with it.
    line: Vec<(usize, usize)>,
    /// What the last tap came to: a sentence, or the tile it was about and
    /// what is known of it.
    notice: Option<(String, String)>,
    rules_page: usize,
    pictures: Pictures,
    draft: Draft,
    active: Option<u64>,
    loaded: bool,
    load_error: Option<String>,
    set_aside: recover::SetAside,
}

impl Default for Mahjong {
    fn default() -> Self {
        Self {
            shelf: Shelf::default(),
            view: View::default(),
            menu: Menu::default(),
            setup: 0,
            entry: String::new(),
            held: None,
            hinted: None,
            line: Vec::new(),
            notice: None,
            rules_page: 0,
            pictures: Pictures::default(),
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("bounded empty draft"),
            active: None,
            loaded: false,
            load_error: None,
            set_aside: recover::SetAside::default(),
        }
    }
}

fn counted(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn layout_name(layout: usize) -> &'static str {
    shapes::all().get(layout).map_or("", |shape| shape.name)
}

impl Mahjong {
    fn save(&mut self, context: &mut Context) {
        match saved::encode(&self.shelf) {
            Ok(bytes) => {
                // The record's own bound is the draft's, so it always fits.
                let _ = self.draft.replace(bytes);
                self.pump(context);
            }
            Err(_) => {
                self.say("This game is too long to save. Start a new one.");
            }
        }
    }

    fn pump(&mut self, context: &mut Context) {
        if let Some(write) = self.draft.begin() {
            self.active = Some(write.revision);
            context.store().save(saved::KEY, write.bytes);
        }
    }

    fn save_failed(&self) -> bool {
        matches!(self.draft.status(), Status::Failed(_))
    }

    /// Opens the table, or the page to start a game from when there is none.
    fn open_table(&mut self) {
        self.view = if self.shelf.game.is_some() {
            View::Play
        } else {
            View::New
        };
    }

    // ---- Pictures ----

    /// The size of picture that fills what the bars and the line above leave.
    ///
    /// The height is asked of the layout itself, with a picture far too tall,
    /// so it is right at every text size and on every panel.
    fn picture_size(&mut self, context: &Context, page: Page) -> (i32, i32) {
        let metrics = context.metrics();
        let failed = self.save_failed();
        if let Some((.., size)) = self
            .pictures
            .room
            .filter(|&(known, of, banner, _)| known == metrics && of == page && banner == failed)
        {
            return size;
        }
        let action = action_id(TABLE);
        let whole = PictureLink {
            action,
            x: 0,
            y: 0,
            width: 1,
            height: 20_000,
        };
        let picture = TilePicture::new(PROBE, 1, 20_000);
        let screen = match (page, &self.shelf.game) {
            (Page::Table, Some(game)) => self.table_screen(game, picture, vec![whole]),
            (Page::Won, Some(game)) => self.won_screen(game, picture, vec![whole]),
            _ => self.new_page(picture, vec![whole]),
        };
        let height = screen
            .layout_with(&metrics, &Chrome::measuring(true))
            .rect_of_action(action)
            .map_or(0, |rect| rect.height);
        let size = (metrics.width.max(200), height.max(200));
        self.pictures.room = Some((metrics, page, failed, size));
        size
    }

    /// The picture for a page, drawn and handed over only if it has changed.
    fn picture(
        &mut self,
        context: &mut Context,
        look: Look,
    ) -> Option<(TilePicture, Vec<PictureLink>)> {
        if let Some((_, picture, links)) = self
            .pictures
            .shown
            .as_ref()
            .filter(|(shown, ..)| *shown == look)
        {
            return Some((*picture, links.clone()));
        }
        let (size, grey, links) = match &look {
            Look::Table {
                game,
                held,
                shade,
                size,
            } => {
                let plan = Plan::new(game.shape(), size.0, size.1);
                let tiles = Tiles::new(plan.tile.0, plan.tile.1, plan.thick);
                (
                    *size,
                    plan.draw(game, &tiles, held, *shade),
                    plan.links(game),
                )
            }
            Look::Choice(choice) => {
                let known = self.pictures.small.take();
                let known = known.filter(|(size, _)| *size == choice.size);
                let small = known.map_or_else(|| choice.small(), |(_, small)| small);
                let grey = choice.draw(&small);
                self.pictures.small = Some((choice.size, small));
                (choice.size, grey, choice.links())
            }
            Look::Won(won, size) => (*size, won.draw(*size), Vec::new()),
        };
        let picture = put(context, BOARD, size, grey)?;
        self.pictures.shown = Some((look, picture, links.clone()));
        Some((picture, links))
    }

    /// The whole set in order, as wide as the page and no taller than half
    /// of it, which leaves room for the words.
    fn draw_set(&mut self, context: &mut Context) -> Option<TilePicture> {
        let metrics = context.metrics();
        if let Some((width, height, picture)) = self.pictures.set {
            if (width, height) == (metrics.width, metrics.height) {
                return Some(picture);
            }
        }
        let width = metrics.width - 2 * metrics.screen_margin();
        let chart = Chart::new(width, metrics.height / 2);
        let tiles = Tiles::new(chart.tile.0, chart.tile.1, chart.thick);
        let grey = chart.draw(&tiles).into_grey();
        let picture = put(context, SET, (chart.width, chart.height), grey)?;
        self.pictures.set = Some((metrics.width, metrics.height, picture));
        Some(picture)
    }

    // ---- What a tap does ----

    fn touch(&mut self, tile: usize) {
        let held = self.held.take();
        let hinted = self.hinted.take();
        let Some(game) = &self.shelf.game else {
            return;
        };
        if let Some((a, b)) = hinted.filter(|&(a, b)| tile == a || tile == b) {
            self.play(Step::Pair(a, b));
            return;
        }
        match held {
            // The same tile again puts it back.
            Some(held) if held == tile => {}
            Some(held) if game.can(held, tile) => self.play(Step::Pair(held, tile)),
            _ => self.held = Some(tile),
        }
    }

    fn play(&mut self, step: Step) {
        let Some(game) = &mut self.shelf.game else {
            return;
        };
        if !game.play(step) {
            self.say(if step == Step::Shuffle {
                "No shuffle of these can be won. Undo."
            } else {
                "This game has no room for more moves."
            });
            return;
        }
        if game.won() {
            let layout = game.layout;
            self.shelf.add_win(layout);
        } else if game.pairs() == 0 {
            self.say("No pairs left. Undo or shuffle.");
        } else if step == Step::Shuffle {
            self.say("Shuffled. It can still be won.");
        }
    }

    fn hint(&mut self) {
        self.held = None;
        self.hinted = None;
        let Some(game) = &self.shelf.game else {
            return;
        };
        let Some(((a, b), outlook)) = game.hint(&mut self.line) else {
            self.say("No pairs left. Undo or shuffle.");
            return;
        };
        let name = capital(&game.kinds[a].name());
        self.hinted = Some((a, b));
        let known = match outlook {
            Outlook::Open => "a win is still open",
            Outlook::Lost => "no win from here",
            Outlook::Unsure => "a pair",
        };
        self.notice = Some((name, known.to_owned()));
    }

    // ---- Pages ----

    /// Puts a sentence over the table until the next tap.
    fn say(&mut self, text: &str) {
        self.notice = Some((text.to_owned(), String::new()));
    }

    /// The two ends of the line over the table. It never wraps, so the table
    /// keeps its size.
    fn line(&self, game: &Game) -> (String, String) {
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        if let Some(tile) = self.held {
            return (capital(&game.kinds[tile].name()), "in hand".to_owned());
        }
        let pairs = counted(game.pairs(), "pair", "pairs");
        match game.last_pair() {
            Some(kind) => (
                format!("Last pair: {}", kind.name()),
                format!("{pairs} free, {} left", game.left()),
            ),
            None => (
                format!("{pairs} free"),
                format!("{} left", counted(game.left(), "tile", "tiles")),
            ),
        }
    }

    /// The table's page round a picture, which may be only a stand-in to
    /// measure with.
    fn table_screen(&self, game: &Game, picture: TilePicture, links: Vec<PictureLink>) -> Screen {
        let screen = self.play_page(game);
        let (line, value) = self.line(game);
        // Alone, a sentence has the whole width of the page.
        let screen = if value.is_empty() {
            screen.section(line)
        } else {
            screen.section_with_value(line, value)
        };
        with_picture(screen, picture, links)
            .game_actions(true, [("hint", "Hint"), ("shuffle", "Shuffle")])
            .build()
    }

    /// The bar at the top of a game, and the warning when it is not saved.
    fn play_page(&self, game: &Game) -> ScreenBuilder {
        let screen = ScreenBuilder::new("mahjong").game_top_bar(
            format!("{} {}", game.shape().name, game.number),
            self.menu,
            [
                ("restart", "Restart deal"),
                (
                    "shade",
                    if self.shelf.shade {
                        "Do not shade blocked tiles"
                    } else {
                        "Shade blocked tiles"
                    },
                ),
            ],
        );
        if self.save_failed() {
            screen
                .banner(BannerLevel::Error, "This game is not saved.")
                .banner_action("retry-save", "Retry saving")
        } else {
            screen
        }
    }

    fn won_words(&self, game: &Game) -> Won {
        let wins = usize::try_from(self.shelf.wins(game.layout)).unwrap_or(usize::MAX);
        Won {
            title: format!("{} {}", game.shape().name, game.number),
            line: format!("All {} tiles taken", game.on.len()),
            tally: format!("{} on this layout", counted(wins, "win", "wins")),
        }
    }

    fn won_screen(&self, game: &Game, picture: TilePicture, links: Vec<PictureLink>) -> Screen {
        let next = format!("Deal {}", self.shelf.next(game.layout));
        with_picture(self.play_page(game), picture, links)
            .action_bar([
                ("choose", chrome::NEW_GAME_LABEL.to_owned()),
                ("next", next),
            ])
            .build()
    }

    fn in_progress(&self) -> Option<&Game> {
        self.shelf.game.as_ref().filter(|game| !game.won())
    }

    fn choice(&self, size: (i32, i32)) -> Choice {
        let line = self
            .in_progress()
            .filter(|game| game.started())
            .map_or_else(String::new, |game| {
                format!(
                    "{} {} has {} left. Starting another deal replaces it.",
                    game.shape().name,
                    game.number,
                    counted(game.left(), "tile", "tiles")
                )
            });
        Choice {
            chosen: self.setup,
            wins: std::array::from_fn(|layout| self.shelf.wins(layout)),
            line,
            size,
        }
    }

    /// The page a layout is chosen on, round its picture.
    fn new_page(&self, picture: TilePicture, links: Vec<PictureLink>) -> Screen {
        let has_game = self.shelf.game.is_some();
        let screen = ScreenBuilder::new("mahjong")
            .top_bar(if has_game {
                chrome::NEW_GAME_LABEL
            } else {
                "Mahjong Solitaire"
            })
            .owns_back(has_game);
        let screen = with_picture(screen, picture, links);
        let next = self.shelf.next(self.setup);
        // Three controls leave each a third of the page, which at the largest
        // sizes holds a word or two.
        match self.in_progress() {
            Some(_) => screen.action_bar([
                ("number", "Number".to_owned()),
                ("start", format!("Deal {next}")),
                ("continue", "Continue".to_owned()),
            ]),
            None => screen.action_bar([
                ("number", "Choose a deal".to_owned()),
                ("start", format!("Start deal {next}")),
            ]),
        }
        .build()
    }

    fn show_choice(&mut self, context: &mut Context) -> Screen {
        self.view = View::New;
        let size = self.picture_size(context, Page::Choice);
        let look = Look::Choice(self.choice(size));
        let (picture, links) = self
            .picture(context, look)
            .unwrap_or((TilePicture::new(BOARD, 1, 1), Vec::new()));
        self.new_page(picture, links)
    }

    fn number_screen(&self) -> Screen {
        let mut screen = ScreenBuilder::new("mahjong")
            .top_bar(format!("{} deal", layout_name(self.setup)))
            .owns_back(true)
            .section_with_value("Deal number", "1 to 9,999")
            .heading(if self.entry.is_empty() {
                "Type a number"
            } else {
                self.entry.as_str()
            })
            .grid_with_selection(
                3,
                false,
                [
                    "1", "2", "3", "4", "5", "6", "7", "8", "9", "clear", "0", "delete",
                ]
                .map(|key| {
                    let label = match key {
                        "clear" => "Clear",
                        "delete" => "Delete",
                        digit => digit,
                    };
                    (format!("key-{key}"), label, false)
                }),
            );
        if let Ok(number) = self.entry.parse::<u32>() {
            screen = screen.primary_button("start-typed", format!("Start deal {number}"));
        }
        screen.build()
    }

    fn type_key(&mut self, action: ActionId) {
        let digit = ('0'..='9').find(|digit| action == action_id(&format!("key-{digit}")));
        if action == action_id("key-clear") {
            self.entry.clear();
        } else if action == action_id("key-delete") {
            self.entry.pop();
        } else if let Some(digit) = digit {
            // Four figures at most and no leading nought, so whatever is
            // typed is a deal there is.
            if self.entry.len() < 4 && !(self.entry.is_empty() && digit == '0') {
                self.entry.push(digit);
            }
        }
    }

    fn restart_screen(&self) -> Screen {
        let (number, left) = self.shelf.game.as_ref().map_or((0, None), |game| {
            (game.number, game.started().then(|| game.left()))
        });
        ScreenBuilder::new("mahjong")
            .top_bar("Mahjong Solitaire")
            .owns_back(true)
            .heading(format!("Restart deal {number}?"))
            .text(match left {
                None => "The same tiles are dealt again.".to_owned(),
                Some(left) => format!(
                    "The same tiles are dealt again. This game has {} left and cannot be brought back.",
                    counted(left, "tile", "tiles")
                ),
            })
            .divider()
            .action_pair(
                ("confirm-restart", "Restart deal"),
                ("play", "Keep playing"),
            )
            .build()
    }

    /// The first page is the tiles themselves. The words follow it.
    fn rules_screen(&self, context: &Context, set: Option<TilePicture>) -> Screen {
        let pages = context.paginate(RULES, true);
        let place = |number: usize| u16::try_from(number).unwrap_or(u16::MAX);
        let mut screen = ScreenBuilder::new("mahjong")
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true)
            .page_position(place(self.rules_page + 1), place(pages.len() + 1))
            .action_bar([("rules-previous", "Previous"), ("rules-next", "Next")]);
        if let Some(page) = self.rules_page.checked_sub(1) {
            for paragraph in pages.get(page).into_iter().flatten() {
                screen = screen.text(paragraph);
            }
            return screen.build();
        }
        screen = screen.text(TILES);
        if let Some(set) = set {
            screen = screen.unframed_picture(set, TALLEST_MM);
        }
        screen.build()
    }

    fn loading_screen(&self, context: &Context) -> Screen {
        let head = || ScreenBuilder::new("mahjong").top_bar("Mahjong Solitaire");
        match &self.load_error {
            Some(error) => self.set_aside.screen(
                head,
                &context.metrics(),
                error,
                &recover::Wording {
                    title: "Cannot open your game",
                    kept: "Your saved game has been kept.",
                    explain: "Your saved game stays on the Kobo as a separate copy, and Mahjong Solitaire starts again with none.",
                },
            ),
            None => head().text("Opening your game…").build(),
        }
    }

    fn show(&mut self, context: &mut Context) {
        let screen = if self.loaded {
            match self.view {
                View::Play => self.play_screen(context),
                View::New => self.show_choice(context),
                View::Number => self.number_screen(),
                View::Restart => self.restart_screen(),
                View::Rules => {
                    let set = self.draw_set(context);
                    self.rules_screen(context, set)
                }
            }
        } else {
            self.loading_screen(context)
        };
        context.set_screen(screen);
    }

    fn play_screen(&mut self, context: &mut Context) -> Screen {
        let Some(game) = self.shelf.game.clone() else {
            return self.show_choice(context);
        };
        let won = game.won();
        let size = self.picture_size(context, if won { Page::Won } else { Page::Table });
        let look = if won {
            Look::Won(self.won_words(&game), size)
        } else {
            Look::Table {
                game: game.clone(),
                held: match (self.hinted, self.held) {
                    (Some((a, b)), _) => vec![a, b],
                    (None, Some(tile)) => vec![tile],
                    (None, None) => Vec::new(),
                },
                shade: self.shelf.shade,
                size,
            }
        };
        match self.picture(context, look) {
            Some((picture, links)) if won => self.won_screen(&game, picture, links),
            Some((picture, links)) => self.table_screen(&game, picture, links),
            None => self.show_choice(context),
        }
    }

    // ---- Taps ----

    fn start(&mut self, number: u32) {
        self.shelf.start(self.setup, number);
        self.held = None;
        self.hinted = None;
        self.view = View::Play;
    }

    fn play_action(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("retry-save") {
            self.draft.retry();
            self.pump(context);
        } else if is("restart") {
            self.view = View::Restart;
        } else if is("shade") {
            self.shelf.shade = !self.shelf.shade;
        } else if is("hint") {
            self.hint();
        } else if is("shuffle") {
            self.held = None;
            self.hinted = None;
            self.play(Step::Shuffle);
        } else if is("choose") {
            if let Some(game) = &self.shelf.game {
                self.setup = game.layout;
            }
            self.view = View::New;
        } else if is("next") {
            if let Some(layout) = self.shelf.game.as_ref().map(|game| game.layout) {
                self.setup = layout;
                self.start(self.shelf.next(layout));
            }
        } else if is(TABLE) {
            self.say("That is not a free tile. See Rules.");
        } else if let Some(game) = &self.shelf.game {
            if let Some(tile) = Plan::read(game, action) {
                self.touch(tile);
            }
        }
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        match self.view {
            View::Play => match self.menu.read(action) {
                Some(Tap::Menu) => {}
                Some(Tap::Undo) => {
                    self.held = None;
                    self.hinted = None;
                    if !self.shelf.game.as_mut().is_some_and(Game::undo) {
                        self.say(chrome::NOTHING_TO_UNDO);
                    }
                }
                Some(Tap::Rules) => {
                    self.rules_page = 0;
                    self.view = View::Rules;
                }
                Some(Tap::NewGame) => {
                    if let Some(game) = &self.shelf.game {
                        self.setup = game.layout;
                    }
                    self.view = View::New;
                }
                None => self.play_action(context, action),
            },
            View::New => {
                if let Some(layout) = (0..6).find(|at| is(&format!("layout-{at}"))) {
                    self.setup = layout;
                } else if is("number") {
                    self.entry.clear();
                    self.view = View::Number;
                } else if is("start") {
                    self.start(self.shelf.next(self.setup));
                } else if is("continue") || action == ActionId::BACK {
                    self.open_table();
                }
            }
            View::Number => {
                if action == ActionId::BACK {
                    self.view = View::New;
                } else if is("start-typed") {
                    let typed = self.entry.parse::<u32>().ok();
                    if let Some(number) = typed.filter(|number| (1..=DEALS).contains(number)) {
                        self.start(number);
                    }
                } else {
                    self.type_key(action);
                }
            }
            View::Restart => {
                if is("confirm-restart") {
                    if let Some(game) = &mut self.shelf.game {
                        *game = Game::new(game.layout, game.number);
                    }
                    self.held = None;
                    self.hinted = None;
                    self.view = View::Play;
                } else if is("play") || action == ActionId::BACK {
                    self.view = View::Play;
                }
            }
            View::Rules => {
                let last = context.paginate(RULES, true).len();
                if is("rules-next") {
                    self.rules_page = (self.rules_page + 1).min(last);
                } else if is("rules-previous") {
                    self.rules_page = self.rules_page.saturating_sub(1);
                } else if action == ActionId::BACK {
                    self.open_table();
                }
            }
        }
    }
}

fn put(
    context: &mut Context,
    handle: PictureHandle,
    (width, height): (i32, i32),
    grey: Vec<u8>,
) -> Option<TilePicture> {
    let size = |value: i32| u32::try_from(value).ok();
    context.put_picture(handle, size(width)?, size(height)?, grey)
}

const TILES: &str = "Two tiles match when they are the same. The three suits are characters, dots and bamboo, each from one to nine. The last row is the four winds, east, south, west and north, then the red, green and white dragons.";

const RULES: &str = "Take the layout apart two matching tiles at a time. The game is won when none are left.

A tile is free when nothing lies on it, not even in part, and there is no tile against its left side or none against its right. Only free tiles can be taken.

Tap a free tile to pick it up. It is lifted, with a heavy line round it. Tap a free tile that matches it to take both, or tap it again to put it back.

Tiles that are not free yet are printed on grey. Do not shade blocked tiles, under the three dots, prints them all alike. The pair taken last is named over the table, and shown in a corner where the layout leaves one empty.

There are two or four of most tiles. When four are left and more than two are free, which two you take first can decide the game.

Hint lifts a pair, and a tap on either takes both. It also says when a win is still open, or when every way has been tried and none is left.

Shuffle lays the tiles that are left out again in the same places, in a way that can still be won. Undo takes a shuffle back too, and goes all the way to the first move, even after closing the app.

Every deal is built backwards from an empty table, a pair at a time, so there is always at least one way to win it. Deals are numbered, and the same number always lays out the same tiles.";

impl KoboApp for Mahjong {
    fn on_start(&mut self, context: &mut Context) {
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
            } => match saved::decode(&bytes) {
                Ok(read) => {
                    self.shelf = read;
                    self.draft = Draft::restored(bytes, saved::LIMIT).expect("validated record");
                    self.loaded = true;
                    self.load_error = None;
                    if let Some(game) = &self.shelf.game {
                        self.setup = game.layout;
                    }
                    self.open_table();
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
            // With the unreadable record copied, an empty one is written at
            // once, so reopening does not find the same failure.
            if kept {
                self.loaded = true;
                self.load_error = None;
                self.save(context);
            }
            self.show(context);
            return;
        }
        if key != saved::KEY {
            return;
        }
        if let Some(revision) = self.active.take() {
            let was_failed = self.save_failed();
            let answer = if matches!(result, StoreResult::Saved { .. }) {
                Ok(())
            } else {
                Err("Storage could not be written.".into())
            };
            self.draft.finish(revision, answer);
            self.pump(context);
            // A save that went well changes nothing on the page.
            if was_failed || self.save_failed() {
                self.show(context);
            }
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
        let before = self.shelf.clone();
        self.notice = None;
        self.act(context, action);
        if before != self.shelf {
            self.save(context);
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("mahjong", Mahjong::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mahjong: {error}");
            ExitCode::FAILURE
        }
    }
}

//! Klondike, `FreeCell` and Spider, drawn as a printed pack on one picture.
//!
//! A tap picks cards up, a second tap puts them down, and each tap sends the
//! table once. Nothing is random: deals are numbered, and New game goes to the
//! next number, so a deal can be played again or passed to somebody else.
mod deals;
mod hints;
mod pages;
mod recover;
mod rules;
mod saved;
mod table;
#[cfg(test)]
mod tests;
mod words;

use kobo_pieces::Deck;
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Chrome, Context, DisplayMetrics, KoboApp, PictureHandle,
    PictureLink, Screen, ScreenBuilder, StoreResult, TilePicture,
};
use kobo_state::draft::{Draft, Status};
use pages::{Band, Choice, Won};
use rules::{Game, Place, Step, Table, Variant};
use saved::Shelf;
use std::process::ExitCode;
use table::{Layout, Spread, Touch};
use words::{
    capital, card_name, counted, grouped, FREECELL_RULES, KLONDIKE_RULES, SHARED_RULES,
    SPIDER_RULES,
};

/// The one picture the app draws, sent again for each new position.
const TABLE: PictureHandle = PictureHandle(1);
/// Stands in for it while the room there is for it is measured.
const PROBE: PictureHandle = PictureHandle(9);
/// Taller than any panel: the table takes whatever height the page has left.
const TALLEST_MM: u16 = 600;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Play,
    New,
    Number,
    Restart,
    Rules,
    /// One column spread out, to reach a card deep in it.
    Spread(usize),
}

/// Everything the picture depends on, so a menu opening over the table does
/// not draw and send it again.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Look {
    Table(Position),
    Choice(Choice),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Position {
    table: Table,
    held: Option<(Place, usize)>,
    marked: Vec<Place>,
    spread: Option<usize>,
    size: (i32, i32),
}

#[derive(Debug)]
struct Shown {
    look: Look,
    picture: TilePicture,
    links: Vec<PictureLink>,
}

/// What the height left for the picture depends on.
type Frame = (DisplayMetrics, bool, bool, bool, bool);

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

struct Solitaire {
    shelf: Shelf,
    view: View,
    menu: Menu,
    /// The game the New game page is set to.
    setup: Variant,
    entry: String,
    held: Option<(Place, usize)>,
    /// Where a hint says the cards in hand should go.
    hinted: Option<Place>,
    /// Cards the last tap moved without asking where to: where they lay, how
    /// many, and where they went.
    sent: Option<(Place, usize, Place)>,
    /// What the last tap came to: a sentence, or the cards it was about and
    /// what became of them.
    notice: Option<(String, String)>,
    rules_page: usize,
    room: Option<(Frame, (i32, i32))>,
    layout: Option<Layout>,
    shown: Option<Shown>,
    draft: Draft,
    active: Option<u64>,
    loaded: bool,
    load_error: Option<String>,
    set_aside: recover::SetAside,
}

impl Default for Solitaire {
    fn default() -> Self {
        Self {
            shelf: Shelf::default(),
            view: View::New,
            menu: Menu::default(),
            setup: Variant::KlondikeThree,
            entry: String::new(),
            held: None,
            hinted: None,
            sent: None,
            notice: None,
            rules_page: 0,
            room: None,
            layout: None,
            shown: None,
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("bounded empty draft"),
            active: None,
            loaded: false,
            load_error: None,
            set_aside: recover::SetAside::default(),
        }
    }
}

impl Solitaire {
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

    // ---- The table ----

    fn won(&self) -> bool {
        self.shelf.game().is_some_and(|game| game.table.won())
    }

    /// Opens the table, or the page to start a game from when there is none.
    fn open_table(&mut self) {
        self.view = if self.shelf.game().is_some() {
            View::Play
        } else {
            View::New
        };
    }

    /// The size of picture that fills what the bars and the line above leave.
    ///
    /// The height is asked of the layout itself, with a picture far too tall,
    /// so it is right at every text size and on every panel.
    fn picture_size(&mut self, context: &Context) -> (i32, i32) {
        let metrics = context.metrics();
        let spread = matches!(self.view, View::Spread(_));
        let new = self.view == View::New;
        let frame = (metrics, self.save_failed(), self.won(), spread, new);
        if let Some((_, size)) = self.room.filter(|(known, _)| *known == frame) {
            return size;
        }
        let action = action_id("table");
        let whole = PictureLink {
            action,
            x: 0,
            y: 0,
            width: 1,
            height: 20_000,
        };
        let picture = TilePicture::new(PROBE, 1, 20_000);
        let screen = if new {
            self.new_screen(picture, vec![whole])
        } else {
            self.table_screen(picture, vec![whole])
        };
        let height = screen
            .layout_with(&metrics, &Chrome::measuring(true))
            .rect_of_action(action)
            .map_or(0, |rect| rect.height);
        let size = (metrics.width.max(200), height.max(200));
        self.room = Some((frame, size));
        size
    }

    /// The picture for a page, drawn and handed over only if it has changed.
    fn picture(
        &mut self,
        context: &mut Context,
        look: Look,
        size: (i32, i32),
        draw: impl FnOnce(&mut Self, &Look) -> (Vec<u8>, Vec<PictureLink>),
    ) -> Option<(TilePicture, Vec<PictureLink>)> {
        if let Some(shown) = self.shown.as_ref().filter(|shown| shown.look == look) {
            return Some((shown.picture, shown.links.clone()));
        }
        let (grey, links) = draw(self, &look);
        let picture = context.put_picture(
            TABLE,
            u32::try_from(size.0).ok()?,
            u32::try_from(size.1).ok()?,
            grey,
        )?;
        self.shown = Some(Shown {
            look,
            picture,
            links: links.clone(),
        });
        Some((picture, links))
    }

    fn draw_table(&mut self, context: &mut Context) -> Option<(TilePicture, Vec<PictureLink>)> {
        let size = self.picture_size(context);
        let table = self.shelf.game()?.table.clone();
        let spread = match self.view {
            View::Spread(column) => Some(column),
            _ => None,
        };
        let marked = match (self.held, self.hinted) {
            (_, Some(place)) => vec![place],
            (Some((from, count)), None) => table.targets(from, count),
            (None, None) => Vec::new(),
        };
        let look = Look::Table(Position {
            table,
            held: self.held,
            marked,
            spread,
            size,
        });
        self.picture(context, look, size, |app, look| match look {
            Look::Table(position) => app.draw_position(position),
            Look::Choice(_) => (Vec::new(), Vec::new()),
        })
    }

    fn draw_position(&mut self, look: &Position) -> (Vec<u8>, Vec<PictureLink>) {
        let (width, height) = look.size;
        let table = &look.table;
        if table.won() {
            let suits = pages::suits(table.variant, &table.runs);
            return (self.won_words().draw(&suits, look.size), Vec::new());
        }
        if let Some(column) = look.spread {
            let cards = &table.columns[column];
            let spread = Spread::new(cards.len(), table.down[column], width, height);
            let held = look.held.map_or(0, |(_, count)| count);
            let grey = spread.draw(cards, &Deck::new(spread.card_width()), held);
            return (grey, spread.links());
        }
        let deck = Deck::new(Layout::card_width(table.variant, width, height));
        let layout = Layout::new(table, &deck, width, height);
        let grey = layout.draw(table, &deck, look.held, &look.marked);
        let links = layout.links(table);
        self.layout = Some(layout);
        (grey, links)
    }

    fn won_words(&self) -> Won {
        let Some(game) = self.shelf.game() else {
            return Won {
                title: String::new(),
                line: String::new(),
                tally: String::new(),
            };
        };
        let variant = game.variant();
        let what = if variant.is_spider() {
            "Every run is finished"
        } else {
            "Every card is home"
        };
        let detail = match variant.detail() {
            "" => String::new(),
            detail => format!(", {detail}"),
        };
        let moves = match game.moves() {
            1 => "1 move".to_owned(),
            moves => format!(
                "{} moves",
                grouped(u32::try_from(moves).unwrap_or(u32::MAX))
            ),
        };
        Won {
            title: format!("{} {}", variant.name(), grouped(game.number)),
            line: format!("{what} in {moves}"),
            tally: match self.shelf.wins(variant) {
                1 => format!("1 deal won{detail}"),
                wins => format!("{} deals won{detail}", grouped(wins)),
            },
        }
    }

    fn draw_choice(&mut self, context: &mut Context) -> Option<(TilePicture, Vec<PictureLink>)> {
        let size = self.picture_size(context);
        let open = saved::family(self.setup);
        let band = |family: usize| {
            let chosen = if family == open {
                self.setup
            } else {
                self.shelf.chosen[family]
            };
            let game = self.shelf.games[family].as_ref();
            let line = if let Some(game) = game.filter(|game| !game.table.won()) {
                let moves = match game.moves() {
                    0 => "not begun".to_owned(),
                    moves => format!("{} in", counted(moves, "move", "moves")),
                };
                format!("Deal {} is open, {moves}", grouped(game.number))
            } else {
                let next = grouped(self.shelf.next(chosen));
                let last = grouped(chosen.deals());
                match self.shelf.wins(chosen) {
                    0 => format!("Next is deal {next} of {last}"),
                    wins => format!("Next is deal {next} of {last}, {} won", grouped(wins)),
                }
            };
            Band { chosen, line }
        };
        let look = Look::Choice(Choice {
            bands: [band(0), band(1), band(2)],
            open,
            size,
        });
        self.picture(context, look, size, |_, look| match look {
            Look::Choice(choice) => (choice.draw(), choice.links()),
            Look::Table(_) => (Vec::new(), Vec::new()),
        })
    }

    // ---- What a tap does ----

    fn touch(&mut self, touch: Touch) {
        let held = self.held.take();
        let sent = self.sent.take();
        self.hinted = None;
        let place = match touch {
            Touch::Stock => return self.turn(),
            Touch::Card { column, .. } => Place::Column(column),
            Touch::Place(place) => place,
        };
        if let Some((from, count)) = held {
            if from != place && self.put(from, count, place) {
                return;
            }
        }
        if sent.is_some_and(|sent| self.take_back(sent, touch, place)) {
            return;
        }
        self.pick(touch, place, held);
    }

    /// A second tap on cards that moved at once asks for another place for
    /// them: they go back to where they lay, in hand, with every place they
    /// can go marked. `false` when there is no other.
    fn take_back(
        &mut self,
        (from, count, to): (Place, usize, Place),
        touch: Touch,
        place: Place,
    ) -> bool {
        let Some(game) = self.shelf.game_mut().filter(|_| place == to) else {
            return false;
        };
        if let (Touch::Card { at, .. }, Place::Column(column)) = (touch, to) {
            if at + count < game.table.columns[column].len() {
                return false;
            }
        }
        let mut before = game.clone();
        let was_cell = matches!(to, Place::Cell(_));
        let other = before.undo()
            && before.table.targets(from, count).into_iter().any(|place| {
                place != to
                    && !(was_cell && matches!(place, Place::Cell(_)))
                    && !(before.table.leaves_a_gap(from, count) && before.table.is_gap(place))
            });
        if other {
            *game = before;
            self.held = Some((from, count));
        }
        other
    }

    /// Puts the cards in hand down on a place, if they can go there.
    fn put(&mut self, from: Place, count: usize, to: Place) -> bool {
        let Some(game) = self.shelf.game() else {
            return false;
        };
        let table = &game.table;
        let to = match to {
            // A card knows its own suit's place, whichever one was tapped.
            Place::Home(_) if count == 1 => table.home_for(from).unwrap_or(to),
            to => to,
        };
        let wanted = Step::Move { from, to, count };
        // Between two columns with cards in them the ranks leave one number
        // that fits, so the whole run counts as picked up whichever of its
        // cards was tapped. Anywhere else the player's own number stands.
        let most = match (from, to) {
            (Place::Column(a), Place::Column(b)) if !table.columns[b].is_empty() => {
                table.longest(a)
            }
            _ => 0,
        };
        let fitting = std::iter::once(wanted)
            .chain((1..=most).map(|count| Step::Move { from, to, count }))
            .find(|&step| table.can(step));
        fitting.is_some_and(|step| self.play(step))
    }

    fn pick(&mut self, touch: Touch, place: Place, before: Option<(Place, usize)>) {
        let Some(game) = self.shelf.game() else {
            return;
        };
        let table = &game.table;
        let count = match (touch, place) {
            (_, Place::Column(column)) => {
                let cards = table.columns[column].len();
                let at = match touch {
                    Touch::Card { at, .. } => at,
                    _ => cards.saturating_sub(1),
                };
                let wanted = cards - at.min(cards);
                // A tap on a card that cannot be moved from there means the
                // run that can, which is nearly always what was aimed at.
                let count = if table.lift(place, wanted).is_some() {
                    wanted
                } else {
                    table.longest(column)
                };
                count.min(table.carries(Place::Waste))
            }
            _ => usize::from(table.lift(place, 1).is_some()),
        };
        if count == 0 {
            let text = match before {
                Some((from, count)) => (self.held_name(from, count), "cannot go there".to_owned()),
                None => (Self::nothing_there(place).to_owned(), String::new()),
            };
            self.notice = Some(text);
            return;
        }
        if before == Some((place, count)) {
            if let Place::Column(column) = place {
                if self.tight(place) {
                    self.held = before;
                    self.view = View::Spread(column);
                    return;
                }
            }
            // The second tap on a single card sends it home if it can go.
            if let Some(to) = table.home_for(place).filter(|_| count == 1) {
                self.play(Step::Move {
                    from: place,
                    to,
                    count,
                });
            }
            return;
        }
        if before.is_none() && !self.tight(place) && self.move_at_once(place, count) {
            return;
        }
        self.held = Some((place, count));
    }

    /// Plays the move a tap means without asking where to, if there is one, or
    /// says that the cards can go nowhere. `false` leaves them to be picked up.
    fn move_at_once(&mut self, from: Place, count: usize) -> bool {
        let Some(table) = self.shelf.game().map(|game| &game.table) else {
            return false;
        };
        // A card that is home is brought down on purpose or not at all.
        if matches!(from, Place::Home(_)) {
            return false;
        }
        let best = table
            .best_place(from, count)
            .filter(|_| self.shelf.one_tap)
            .map(|to| Step::Move { from, to, count });
        let step = best.or_else(|| table.only_move(from, count)).or_else(|| {
            table
                .only_other_part(from)
                .filter(|_| table.targets(from, count).is_empty())
        });
        if let Some(step) = step {
            if let Step::Move { from, to, count } = step {
                self.sent = Some((from, count, to));
            }
            return self.play(step);
        }
        if table.best_place(from, count).is_some() {
            return false;
        }
        let name = self.held_name(from, count);
        self.notice = Some((name, "has nowhere to go".to_owned()));
        true
    }

    /// Whether a column has closed up so far that its cards are hard to hit.
    fn tight(&self, place: Place) -> bool {
        matches!(place, Place::Column(at)
            if self.layout.as_ref().is_some_and(|layout| layout.is_tight(at)))
    }

    /// The cards in a run, by the one at its head.
    fn held_name(&self, from: Place, count: usize) -> String {
        let name = self
            .shelf
            .game()
            .and_then(|game| game.table.lift(from, count))
            .map_or_else(String::new, |cards| capital(&card_name(cards[0])));
        if count > 1 {
            format!("{name} and {} more", count - 1)
        } else {
            name
        }
    }

    const fn nothing_there(place: Place) -> &'static str {
        match place {
            Place::Column(_) => "This column is empty.",
            Place::Cell(_) => "This cell is free.",
            Place::Waste => "Tap the stock to turn a card.",
            Place::Home(_) => "Each suit is built up here from its ace.",
        }
    }

    /// Makes a move and sees to what comes of it.
    fn play(&mut self, step: Step) -> bool {
        let safe = self.shelf.send_safe;
        let Some(game) = self.shelf.game_mut() else {
            return false;
        };
        if game.full() {
            self.say("This game has no room for more moves.");
            return true;
        }
        if !game.play(step) {
            return false;
        }
        // A card brought back down must not go straight up again.
        let returned = matches!(
            step,
            Step::Move {
                from: Place::Home(_),
                ..
            }
        );
        if safe && !returned {
            game.follow();
        }
        self.settle();
        true
    }

    /// Counts a win, or says that there is nothing left to do.
    fn settle(&mut self) {
        let Some(game) = self.shelf.game() else {
            return;
        };
        let variant = game.variant();
        if game.table.won() {
            self.shelf.add_win(variant);
        } else if game.table.stuck() {
            self.say("No moves left. Undo, or start a new game.");
        }
    }

    fn turn(&mut self) {
        let Some(table) = self.shelf.game().map(|game| &game.table) else {
            return;
        };
        if table.can(Step::Turn) {
            self.play(Step::Turn);
            return;
        }
        let text = if table.stock.is_empty() {
            "The stock is empty."
        } else {
            "Fill the empty columns before dealing."
        };
        self.say(text);
    }

    fn hint(&mut self) {
        self.held = None;
        self.hinted = None;
        let Some(table) = self.shelf.game().map(|game| &game.table) else {
            return;
        };
        let Some(step) = table.hint() else {
            self.say("No useful move found. Undo goes back.");
            return;
        };
        let Step::Move { from, to, count } = step else {
            let text = if table.variant.is_spider() {
                "Deal a row."
            } else {
                "Turn the stock."
            };
            self.say(text);
            return;
        };
        let onto = match to {
            Place::Home(_) => "goes home".to_owned(),
            Place::Cell(_) => "to a free cell".to_owned(),
            Place::Waste => String::new(),
            Place::Column(at) => table.columns[at].last().map_or_else(
                || "to the empty column".to_owned(),
                |&card| format!("to the {}", card_name(card)),
            ),
        };
        let name = self.held_name(from, count);
        self.notice = Some((name, onto));
        self.held = Some((from, count));
        self.hinted = Some(to);
    }

    fn send_home(&mut self) {
        let sent = self.shelf.game_mut().is_some_and(Game::send_home);
        if sent {
            self.settle();
        } else {
            self.say("No card can go home yet.");
        }
    }

    fn undo(&mut self) {
        if !self.shelf.game_mut().is_some_and(Game::undo) {
            self.say(chrome::NOTHING_TO_UNDO);
        }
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
        let table = &game.table;
        if let Some((from, count)) = self.held {
            let then = if self.tight(from) {
                "tap again to spread"
            } else {
                "in hand"
            };
            return (self.held_name(from, count), then.to_owned());
        }
        let state = if table.variant.is_spider() {
            format!("{} left to deal", counted(table.rows_left(), "row", "rows"))
        } else if table.variant == Variant::FreeCell {
            counted(table.free_cells(), "free cell", "free cells")
        } else if table.turned > 0 && table.turned == table.stock.len() {
            "Tap the stock to go through it again".to_owned()
        } else {
            let left = table.stock.len() - table.turned;
            format!("{} in the stock", counted(left, "card", "cards"))
        };
        (state, counted(game.moves(), "move", "moves"))
    }

    fn more_items(&self) -> [(&'static str, &'static str); 3] {
        [
            ("restart", "Restart deal"),
            (
                "one-tap",
                if self.shelf.one_tap {
                    "Ask when there is a choice"
                } else {
                    "Always move at once"
                },
            ),
            (
                "send-safe",
                if self.shelf.send_safe {
                    "Stop sending cards home"
                } else {
                    "Send safe cards home"
                },
            ),
        ]
    }

    /// The table's page round a picture, which may be only a stand-in to
    /// measure with.
    fn table_screen(&self, picture: TilePicture, links: Vec<PictureLink>) -> Screen {
        let Some(game) = self.shelf.game() else {
            return ScreenBuilder::new("solitaire").build();
        };
        let variant = game.variant();
        let title = format!("{} {}", variant.name(), game.number);
        let spread = matches!(self.view, View::Spread(_));
        let mut screen = ScreenBuilder::new("solitaire");
        screen = if spread {
            screen.top_bar(title).owns_back(true)
        } else {
            screen.game_top_bar(title, self.menu, self.more_items())
        };
        if self.save_failed() {
            screen = screen
                .banner(BannerLevel::Error, "This game is not saved.")
                .banner_action("retry-save", "Retry saving");
        }
        let (line, value) = if spread {
            ("Tap the card to pick up from".to_owned(), String::new())
        } else {
            self.line(game)
        };
        // Alone, a sentence has the whole width of the page. A finished game
        // says what there is to say in the picture.
        let won = game.table.won();
        screen = if won {
            screen
        } else if value.is_empty() {
            screen.section(line)
        } else {
            screen.section_with_value(line, value)
        };
        screen = with_picture(screen, picture, links);
        if spread {
            return screen.build();
        }
        if won {
            let next = format!("Deal {}", grouped(self.shelf.next(variant)));
            return screen
                .action_bar([
                    ("choose", chrome::NEW_GAME_LABEL.to_owned()),
                    ("next", next),
                ])
                .build();
        }
        let third = if variant.is_spider() {
            ("deal-row", "Deal a row")
        } else {
            ("send-home", "Send home")
        };
        screen.game_actions(true, [("hint", "Hint"), third]).build()
    }

    fn in_progress(&self) -> Option<&Game> {
        self.shelf.games[saved::family(self.setup)]
            .as_ref()
            .filter(|game| !game.table.won())
    }

    /// The page a game is started from, round its picture.
    fn new_screen(&self, picture: TilePicture, links: Vec<PictureLink>) -> Screen {
        let open = self.shelf.game().is_some();
        let screen = ScreenBuilder::new("solitaire")
            .top_bar(if open {
                chrome::NEW_GAME_LABEL
            } else {
                "Solitaire"
            })
            .owns_back(open);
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

    fn number_screen(&self) -> Screen {
        let last = self.setup.deals();
        let typed = self.entry.parse::<u32>().ok();
        let mut screen = ScreenBuilder::new("solitaire")
            .top_bar(format!("{} deal", self.setup.name()))
            .owns_back(true)
            .section_with_value("Deal number", format!("1 to {}", grouped(last)))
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
        if let Some((notice, _)) = &self.notice {
            screen = screen.secondary(notice);
        }
        if let Some(number) = typed.filter(|&number| self.setup.has(number)) {
            screen = screen.primary_button("start-typed", format!("Start deal {number}"));
        }
        screen.build()
    }

    fn type_key(&mut self, action: ActionId) {
        if action == action_id("key-clear") {
            self.entry.clear();
        } else if action == action_id("key-delete") {
            self.entry.pop();
        } else if let Some(digit) =
            ('0'..='9').find(|digit| action == action_id(&format!("key-{digit}")))
        {
            if self.entry.is_empty() && digit == '0' {
                return;
            }
            let longest = self.setup.deals().to_string().len();
            if self.entry.len() < longest {
                self.entry.push(digit);
            }
        }
        let typed = self.entry.parse::<u32>().ok();
        if let Some(number) = typed.filter(|&number| !self.setup.has(number)) {
            let last = self.setup.deals();
            self.say(&if number > last {
                format!("The last deal is {}.", grouped(last))
            } else {
                format!(
                    "Deal {} has not been won, so it is left out.",
                    grouped(number)
                )
            });
        }
    }

    fn restart_screen(&self) -> Screen {
        let (number, moves) = self
            .shelf
            .game()
            .map_or((0, 0), |game| (game.number, game.moves()));
        ScreenBuilder::new("solitaire")
            .top_bar("Solitaire")
            .owns_back(true)
            .heading(format!("Restart deal {number}?"))
            .text(match moves {
                0 => "The same cards are dealt again.".to_owned(),
                1 => "The same cards are dealt again. The move so far cannot be brought back."
                    .to_owned(),
                _ => format!(
                    "The same cards are dealt again. The {moves} moves so far cannot be brought back."
                ),
            })
            .divider()
            .action_pair(
                ("confirm-restart", "Restart deal"),
                ("play", "Keep playing"),
            )
            .build()
    }

    fn rules_pages(&self, context: &Context) -> Vec<Vec<String>> {
        let game = self.shelf.game().map_or(self.setup, Game::variant);
        let own = match saved::family(game) {
            0 => KLONDIKE_RULES,
            1 => FREECELL_RULES,
            _ => SPIDER_RULES,
        };
        context.paginate(&format!("{own}\n\n{SHARED_RULES}"), true)
    }

    fn rules_screen(&self, context: &Context) -> Screen {
        let pages = self.rules_pages(context);
        let current = self.rules_page.min(pages.len().saturating_sub(1));
        let place = |number: usize| u16::try_from(number).unwrap_or(u16::MAX);
        let mut screen = ScreenBuilder::new("solitaire")
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true)
            .page_position(place(current + 1), place(pages.len()))
            .action_bar([("rules-previous", "Previous"), ("rules-next", "Next")]);
        for paragraph in pages.get(current).into_iter().flatten() {
            screen = screen.text(paragraph);
        }
        screen.build()
    }

    fn loading_screen(&self, context: &Context) -> Screen {
        let head = || ScreenBuilder::new("solitaire").top_bar("Solitaire");
        match &self.load_error {
            Some(error) => self.set_aside.screen(
                head,
                &context.metrics(),
                error,
                &recover::Wording {
                    title: "Cannot open your games",
                    kept: "Your saved games have been kept.",
                    explain: "Your saved games stay on the Kobo as a separate copy, and Solitaire starts again with none.",
                },
            ),
            None => head().text("Opening your games…").build(),
        }
    }

    fn show_choice(&mut self, context: &mut Context) -> Screen {
        self.view = View::New;
        let (picture, links) = self
            .draw_choice(context)
            .unwrap_or((TilePicture::new(TABLE, 1, 1), Vec::new()));
        self.new_screen(picture, links)
    }

    fn show(&mut self, context: &mut Context) {
        let screen = if self.loaded {
            match self.view {
                View::Play | View::Spread(_) => match self.draw_table(context) {
                    Some((picture, links)) => self.table_screen(picture, links),
                    None => self.show_choice(context),
                },
                View::New => self.show_choice(context),
                View::Number => self.number_screen(),
                View::Restart => self.restart_screen(),
                View::Rules => self.rules_screen(context),
            }
        } else {
            self.loading_screen(context)
        };
        context.set_screen(screen);
    }

    // ---- Taps ----

    fn start(&mut self, number: u32) {
        self.shelf.start(self.setup, number);
        self.held = None;
        self.view = View::Play;
    }

    fn play_action(&mut self, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("restart") {
            self.view = View::Restart;
        } else if is("one-tap") {
            self.shelf.one_tap = !self.shelf.one_tap;
        } else if is("send-safe") {
            self.shelf.send_safe = !self.shelf.send_safe;
        } else if is("hint") {
            self.hint();
        } else if is("send-home") {
            self.held = None;
            self.hinted = None;
            self.send_home();
        } else if is("deal-row") {
            self.held = None;
            self.hinted = None;
            self.turn();
        } else if is("choose") {
            if let Some(variant) = self.shelf.game().map(Game::variant) {
                self.setup = variant;
            }
            self.view = View::New;
        } else if is("next") {
            if let Some(variant) = self.shelf.game().map(Game::variant) {
                self.setup = variant;
                self.start(self.shelf.next(variant));
            }
        } else {
            let touch = self
                .layout
                .as_ref()
                .zip(self.shelf.game())
                .and_then(|(layout, game)| layout.read(&game.table, action));
            if let Some(touch) = touch {
                self.touch(touch);
            }
        }
    }

    fn new_action(&mut self, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if let Some(family) = pages::BANDS.iter().position(|name| is(name)) {
            self.setup = self.shelf.chosen[family];
        } else if let Some(variant) = Variant::ALL.into_iter().find(|v| is(v.key())) {
            self.setup = variant;
            self.shelf.chosen[saved::family(variant)] = variant;
        } else if is("number") {
            self.entry.clear();
            self.view = View::Number;
        } else if is("start") {
            self.start(self.shelf.next(self.setup));
        } else if is("continue") {
            self.shelf.open = Some(saved::family(self.setup));
            self.held = None;
            self.open_table();
        } else if action == ActionId::BACK {
            self.open_table();
        }
    }

    fn spread_action(&mut self, column: usize, action: ActionId) {
        let Some(game) = self.shelf.game() else {
            return;
        };
        let table = &game.table;
        let cards = table.columns[column].len();
        let spread = Spread::new(cards, table.down[column], 200, 200);
        if let Some(at) = spread.read(action) {
            let place = Place::Column(column);
            let count = cards - at;
            if table.lift(place, count).is_some() && count <= table.carries(Place::Waste) {
                self.held = Some((place, count));
            } else {
                self.held = None;
                let name = capital(&card_name(table.columns[column][at]));
                self.notice = Some((name, "cannot be picked up yet".to_owned()));
            }
            self.view = View::Play;
        } else if action == ActionId::BACK {
            self.view = View::Play;
        }
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        // The warning is over the table and over a spread column alike.
        if is("retry-save") {
            self.draft.retry();
            self.pump(context);
            return;
        }
        match self.view {
            View::Play => match self.menu.read(action) {
                Some(Tap::Menu) => {}
                Some(Tap::Undo) => {
                    self.held = None;
                    self.hinted = None;
                    self.undo();
                }
                Some(Tap::Rules) => {
                    self.rules_page = 0;
                    self.view = View::Rules;
                }
                Some(Tap::NewGame) => {
                    if let Some(variant) = self.shelf.game().map(Game::variant) {
                        self.setup = variant;
                    }
                    self.view = View::New;
                }
                None => self.play_action(action),
            },
            View::Spread(column) => self.spread_action(column, action),
            View::New => self.new_action(action),
            View::Number => {
                if action == ActionId::BACK {
                    self.view = View::New;
                } else if is("start-typed") {
                    let typed = self.entry.parse::<u32>().ok();
                    if let Some(number) = typed.filter(|&number| self.setup.has(number)) {
                        self.start(number);
                    }
                } else {
                    self.type_key(action);
                }
            }
            View::Restart => {
                if is("confirm-restart") {
                    if let Some(game) = self.shelf.game_mut() {
                        *game = Game::new(game.variant(), game.number);
                    }
                    self.held = None;
                    self.view = View::Play;
                } else if is("play") || action == ActionId::BACK {
                    self.view = View::Play;
                }
            }
            View::Rules => {
                let last = self.rules_pages(context).len().saturating_sub(1);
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

impl KoboApp for Solitaire {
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
                    if let Some(variant) = self.shelf.game().map(Game::variant) {
                        self.setup = variant;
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
        let sent = self.sent;
        self.act(context, action);
        // Only the very next tap can still be about the cards that moved.
        if self.sent == sent {
            self.sent = None;
        }
        if before != self.shelf {
            self.save(context);
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("solitaire", Solitaire::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("solitaire: {error}");
            ExitCode::FAILURE
        }
    }
}

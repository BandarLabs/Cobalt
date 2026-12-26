//! Every page of the app.
//!
//! The three pages with a board share one shape: a line of facts, the board,
//! and a foot that gives way to the arrows while a stone is on offer. The
//! board is the largest that leaves room for both feet, so it keeps its size
//! and its place from the first move to the last.

use kobo_sdk::prelude::*;
use kobo_sdk::{
    BandAlign, BannerLevel, Chrome, DisplayMetrics, Glyph, PictureHandle, SlotWidth, TilePicture,
};
use kobo_ui::PictureLink;

use crate::cover::{self, Card, Lead, Part, Small};
use crate::draw::{self, Marks, Players, Sheet, Wanted, Window};
use crate::lessons;
use crate::masters;
use crate::problems::Set;
use crate::reading;
use crate::rules::{halves, Board, Counting, Stone};
use crate::table::{computer_plays, Ending, Opponent, Stage, Table, SIZES};
use crate::thinker::Level;
use crate::{App, Asking, Drawn, Page};

const BOARD: PictureHandle = PictureHandle(1);
const ARROWS: PictureHandle = PictureHandle(2);
/// The first page and the graph, which are one picture each.
pub const COVER: PictureHandle = PictureHandle(3);

/// The names of the four arrows, in the order they are drawn.
pub const NUDGES: [&str; 4] = ["nudge-left", "nudge-up", "nudge-down", "nudge-right"];

/// How many problems are on one page of a list, six across and six down.
pub const LIST_PAGE: usize = 36;

/// How wide the strip of arrows is, in tenths of a millimetre: room for four
/// targets a finger finds without looking.
const ARROWS_WIDE: u16 = 440;

type Slot<'a> = (
    SlotWidth,
    Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder + 'a>,
);

const RULES: &[&str] = &[
    "Black plays first, and the players take turns to place one stone where two lines cross. A \
     stone does not move once it is played.",
    "The empty points next to a stone along the lines are its liberties. Stones of one colour \
     that touch along the lines form a chain and share their liberties. A chain with no liberty \
     left is captured and comes off the board.",
    "You may not play a stone that would have no liberty, unless it captures something.",
    "Ko: you may not play a move that brings the whole board back to what it was after an \
     earlier move. Play somewhere else first.",
    "You may pass instead of playing. When both players pass one after the other, the game \
     stops. Groups that could not have avoided capture are dead and come off the board.",
    "Counting by area: each side counts its stones on the board and the empty points that only \
     its stones surround. White usually adds 7.5 points for playing second.",
    "Counting by territory, as in Japan: each side counts only the empty points it surrounds, \
     and the stones it has captured or that are dead. White usually adds 6.5 points. The two \
     ways nearly always agree on who won.",
    "With a handicap, Black\u{2019}s extra stones are set out first and White plays first. White \
     then adds half a point and, when counting by area, one more for each of those stones.",
    "The problems without answers are from the books Xuanxuan Qijing, of 1347, and Gokyo Shumyo, \
     of 1812. V\u{ed}t Brunner copied them out and has given them away at tsumego.tasuki.org since \
     2004.",
    "Nineteen of the old games are from masame, copyright 2026 Sylvain Rey, under the MIT Licence:",
    "Permission is hereby granted, free of charge, to any person obtaining a copy of this software \
     and associated documentation files (the \u{201c}Software\u{201d}), to deal in the Software without \
     restriction, including without limitation the rights to use, copy, modify, merge, publish, \
     distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the \
     Software is furnished to do so, subject to the following conditions:",
    "The above copyright notice and this permission notice shall be included in all copies or \
     substantial portions of the Software.",
    "The Software is provided \u{201c}as is\u{201d}, without warranty of any kind, express or implied, \
     including but not limited to the warranties of merchantability, fitness for a particular \
     purpose and noninfringement. In no event shall the authors or copyright holders be liable for \
     any claim, damages or other liability, whether in an action of contract, tort or otherwise, \
     arising from, out of or in connection with the Software or the use or other dealings in the \
     Software.",
];

pub fn page_number(leaf: usize) -> u16 {
    u16::try_from(leaf + 1).unwrap_or(u16::MAX)
}

/// A board and everything around it, before it is known how large the board
/// may be.
pub struct Around<'a> {
    /// The page up to the board: its bars and its line of facts.
    pub head: &'a dyn Fn() -> ScreenBuilder,
    /// The actions at the foot, two or three of them.
    pub foot: &'a dyn Fn(ScreenBuilder) -> ScreenBuilder,
    /// The tallest the foot can get, where it does not always say the same.
    pub tallest: Option<&'a dyn Fn(ScreenBuilder) -> ScreenBuilder>,
    pub window: Window,
    pub letters: bool,
    /// A question laid over the page: its title, its words, the answer that
    /// goes ahead and the one that leaves things as they are.
    pub ask: Option<(&'static str, &'static str, &'static str, &'static str)>,
}

impl App {
    /// Draws the page being shown.
    pub fn show(&mut self, context: &mut Context) {
        let screen = match self.page {
            Page::Opening => ScreenBuilder::new("go-opening")
                .top_bar("Go")
                .secondary("Opening")
                .build(),
            Page::Home => self.home(context),
            Page::Setup => self.setup_page(context),
            Page::Game => self.game_page(context),
            Page::Rules => self.rules_page(context),
            Page::Sets => self.sets_page(context),
            Page::List(set) => self.list_page(set),
            Page::Problem => self.problem_page(context),
            Page::Old => self.old_page(context),
            Page::Lessons => self.lessons_page(context),
            Page::Lesson => self.lesson_page(context),
            Page::Masters => self.masters_page(context),
            Page::Graph => self.graph_page(context),
            Page::Records => self.records_page(context),
            Page::Games => self.games_page(context),
            Page::Record => self.record_page(context),
            Page::Comment => self.comment_page(context),
            Page::GoTo => self.go_to_page(context),
        };
        context.set_screen(screen);
    }

    /// Keeps the page showing inside what there is, now that it is known.
    pub fn turn_to(&mut self, pages: usize) -> usize {
        self.leaf = self.leaf.min(pages.saturating_sub(1));
        self.leaf
    }

    fn unsaved(&self) -> bool {
        self.game_unsaved || self.progress_unsaved
    }

    // Home and setup.

    /// The first page: one picture of what there is, with its parts as
    /// buttons, over a bar of the rest.
    fn home(&mut self, context: &mut Context) -> Screen {
        let mut head = ScreenBuilder::new("go-home").top_bar("Go");
        if self.unread {
            head = head.banner(
                BannerLevel::Error,
                "Your solved problems could not be read. Close Go and open it again.",
            );
        } else if self.unsaved() {
            head = head
                .banner(
                    BannerLevel::Error,
                    "Your last change is not saved. The reader may be full.",
                )
                .banner_action("retry", "Retry saving");
        }
        let notice = self.note.as_ref().or(self.library.notice.as_ref());
        if let Some(notice) = notice {
            head = head.secondary(kobo_sdk::drawable(notice));
        }
        let playing = self.table.is_some();
        let foot = |screen: ScreenBuilder| {
            // With no game on the board, the page's own button starts one, and
            // a second beside it would be the same thing twice.
            let begin = playing.then_some(("new", "New game"));
            screen.action_bar(
                begin
                    .into_iter()
                    .chain([("records", "Your records"), ("rules", "Rules")]),
            )
        };
        let lead = self.home_lead();
        let cards = self.home_cards();
        let metrics = context.metrics();
        let size = picture_room(context, &|probe| {
            foot(place_picture(head.clone(), &metrics, probe, vec![]))
        });
        let scale = metrics.text_scale.percent().min(125);
        let name = format!("home {size:?} {scale} {lead:?} {cards:?}");
        let composed = self.compose(context, name, size, |kit| {
            cover::home(kit, size, scale, &lead, &cards)
        });
        match composed {
            Some((picture, parts)) => {
                foot(place_picture(head, &metrics, picture, links(&parts))).build()
            }
            // Only a panel of no size at all gets here.
            None => foot(head.rows([("learn", "Learn", "", Glyph::Book)])).build(),
        }
    }

    /// The board at the head of the first page: the game being played, or the
    /// last one, or somewhere to begin.
    fn home_lead(&self) -> Lead {
        let Some(table) = &self.table else {
            let (board, last) = reading::position("ear-reddening-1846", 127);
            return Lead {
                action: "new",
                small: Small {
                    window: Window::whole(board.lines()),
                    board,
                    last,
                },
                title: "Start a game".to_owned(),
                facts: vec![
                    "Against the computer on 9 or 13 lines, or two players on any board".to_owned(),
                ],
                turn: None,
                button: "New game",
            };
        };
        let game = &table.game;
        let lines = game.board().lines();
        let against = match table.opponent {
            Opponent::Computer => format!("Computer, {}", table.level.name()),
            Opponent::Person => "Two players".to_owned(),
        };
        let mut facts = vec![format!("{lines} lines"), against];
        let over = matches!(table.stage, Stage::Over(_));
        if !over {
            facts.insert(0, format!("Move {}", game.moves().len() + 1));
        }
        Lead {
            action: "continue",
            small: Small {
                window: Window::whole(lines),
                board: game.board().clone(),
                last: game.last_stone(),
            },
            title: match table.stage {
                Stage::Playing => format!("{} to play", game.turn().name()),
                Stage::Counting => "Being counted".to_owned(),
                Stage::Over(_) => table.result(),
            },
            facts,
            turn: (table.stage == Stage::Playing).then(|| game.turn()),
            button: if over { "Look at it" } else { "Continue" },
        }
    }

    fn home_cards(&self) -> Vec<Card> {
        let lesson = lessons::Pupil::new(self.due_lesson());
        let problem = self.due_problem();
        let solved = self.progress.solved.len();
        let (board, last) = reading::position("dosaku-shunchi-1684", 110);
        let mut cards = vec![Card {
            action: "learn",
            small: Small {
                window: Window::whole(9),
                board: lesson.board,
                last: None,
            },
            title: "Learn",
            fact: match self.progress.learned.len() {
                0 => format!("{} short lessons", lessons::ALL.len()),
                learned => format!("{learned} of {} done", lessons::ALL.len()),
            },
        }];
        if let Some(problem) = problem {
            cards.push(Card {
                action: "problems",
                small: Small {
                    window: squared(problem.window),
                    board: problem.board.clone(),
                    last: None,
                },
                title: "Problems",
                fact: if solved == 0 {
                    let all = Set::ALL.into_iter().map(|set| self.listed(set).len());
                    format!("{} to solve", all.sum::<usize>())
                } else {
                    format!("{solved} solved")
                },
            });
        }
        cards.push(Card {
            action: "masters",
            small: Small {
                window: Window::whole(board.lines()),
                board,
                last,
            },
            title: "Old games",
            fact: format!("{} from 1682 on", masters::ALL.len()),
        });
        cards
    }

    /// A page drawn as one picture, drawn again only when something on it has
    /// changed.
    pub fn compose(
        &mut self,
        context: &mut Context,
        name: String,
        (width, height): (i32, i32),
        draw: impl FnOnce(&mut draw::Kit) -> (Vec<u8>, Vec<Part>),
    ) -> Option<(TilePicture, Vec<Part>)> {
        if let Some((_, picture, parts)) = self.composed.as_ref().filter(|kept| kept.0 == name) {
            return Some((*picture, parts.clone()));
        }
        let side = |pixels: i32| u32::try_from(pixels).unwrap_or(0);
        let (grey, parts) = draw(&mut self.kit);
        let picture = context.put_picture(COVER, side(width), side(height), grey)?;
        self.composed = Some((name, picture, parts.clone()));
        Some((picture, parts))
    }

    /// The setup page, without its headings where the panel is too small for
    /// them. Every choice says what it is without one.
    fn setup_page(&self, context: &Context) -> Screen {
        let chrome = Chrome::measuring(true);
        let fits = |screen: &Screen| !screen.diagnostics(&context.metrics(), &chrome).has_errors();
        [Room::Plenty, Room::Some]
            .into_iter()
            .map(|room| self.setup_choices(room))
            .find(fits)
            .unwrap_or_else(|| self.setup_choices(Room::Little))
    }

    fn setup_choices(&self, room: Room) -> Screen {
        let setup = self.setup;
        let computer = setup.opponent == Opponent::Computer;
        let headed = |screen: ScreenBuilder, title: &str| {
            if room == Room::Plenty {
                screen.section(title)
            } else {
                screen
            }
        };
        let mut screen = ScreenBuilder::new("go-setup")
            .top_bar("New game")
            .owns_back(true);
        screen = headed(screen, "Board").segmented(
            SIZES
                .iter()
                .position(|&lines| lines == setup.lines)
                .unwrap_or(0),
            SIZES.map(|lines| (format!("lines-{lines}"), format!("{lines} lines"))),
        );
        screen = headed(screen, "Opponent").segmented(
            usize::from(!computer),
            [("computer", "Computer"), ("person", "Two players")],
        );
        if computer {
            screen = screen.segmented(
                Level::ALL
                    .iter()
                    .position(|&level| level == setup.level)
                    .unwrap_or(0),
                Level::ALL.map(|level| (level.action(), level.name())),
            );
            if room != Room::Little {
                screen = screen.secondary(match setup.level {
                    Level::Easy => "Takes and saves stones, and does not look far ahead.",
                    Level::Medium => "Reads ladders and knows the common shapes.",
                    Level::Hard => "Plays like Medium, with up to 14 seconds a move.",
                });
            }
            screen = headed(screen, "Your stones").segmented(
                usize::from(setup.side == Stone::White),
                [("black", "Play Black"), ("white", "Play White")],
            );
        } else if !computer_plays(setup.lines) {
            screen = screen.secondary("The computer is too weak on 19 lines to be worth playing.");
        }
        let handicap = match setup.handicap {
            0 => "No handicap".to_owned(),
            stones => format!("Black starts with {stones} stones"),
        };
        screen = headed(screen, "Handicap")
            .stepper(handicap, "less", Glyph::Minus, "more", Glyph::Plus)
            .stepper_ends(
                setup.handicap > 0,
                setup.handicap < crate::rules::most_handicap(setup.lines),
            );
        let (less, more) = setup.komi_ends();
        screen = headed(screen, "Counting")
            .segmented(
                usize::from(setup.counting == Counting::Territory),
                [("area", "Count area"), ("territory", "Count territory")],
            )
            .stepper(
                format!("White adds {} points", halves(setup.komi_halves)),
                "komi-less",
                Glyph::Minus,
                "komi-more",
                Glyph::Plus,
            )
            .stepper_ends(less, more);
        let replaced = self.table.as_ref().filter(|table| {
            !table.game.moves().is_empty() && !matches!(table.stage, Stage::Over(_))
        });
        if let Some(table) = replaced {
            screen = screen.secondary(format!(
                "This replaces the game you are playing, at move {}.",
                table.game.moves().len()
            ));
        }
        screen.primary_button("start", "Start game").build()
    }

    // The board, which three pages share.

    /// Builds a page round a board of the right size and hands the board over
    /// if it has changed.
    pub fn board_page(
        &mut self,
        context: &mut Context,
        around: &Around<'_>,
        board: &Board,
        mut marks: Marks,
    ) -> Screen {
        let metrics = context.metrics();
        let offered = self.ghost.is_some();
        if let (Some(point), Page::Game, Some(table)) = (self.ghost, self.page, &self.table) {
            marks.ghost = Some((point, table.game.turn()));
        } else if let Some(point) = self.ghost {
            marks.ghost = Some((point, self.ghost_colour()));
        }
        let sheet = Sheet::new(
            &metrics,
            Self::board_room(context, around),
            Wanted {
                window: around.window,
                letters: around.letters && !self.progress.bare,
                players: marks.players.is_some(),
            },
        );
        let arrows = self.arrows(context, &metrics);
        let same = self
            .drawn
            .as_ref()
            .filter(|drawn| drawn.sheet == sheet && drawn.board == *board && drawn.marks == marks)
            .map(|drawn| drawn.picture);
        let picture = same.or_else(|| {
            let side = |pixels: i32| u32::try_from(pixels).unwrap_or(0);
            let picture = context.put_picture(
                BOARD,
                side(sheet.width),
                side(sheet.height),
                draw::board(&mut self.kit, &sheet, board, &marks),
            );
            self.drawn = picture.map(|picture| Drawn {
                sheet,
                board: board.clone(),
                marks,
                picture,
            });
            picture
        });
        let (Some(picture), Some(arrows)) = (picture, arrows) else {
            // Only a panel of no size at all gets here.
            return (around.head)()
                .secondary("The board could not be drawn. Close Go and open it again.")
                .build();
        };
        let page = place_board((around.head)(), &metrics, picture);
        let page = if offered {
            ghost_foot(page.fill(), &metrics, arrows)
        } else {
            (around.foot)(page)
        };
        match around.ask {
            Some((title, question, yes, no)) => page
                .confirm_loss(title, question, ("yes", yes), ("no", no))
                .build(),
            None => page.build(),
        }
    }

    /// The height left for the board under either foot.
    fn board_room(context: &Context, around: &Around<'_>) -> i32 {
        let metrics = context.metrics();
        let probe = TilePicture::new(BOARD, 100, 1);
        let foot = around.tallest.unwrap_or(around.foot);
        let plain = foot(place_board((around.head)(), &metrics, probe)).build();
        let offered = ghost_foot(
            place_board((around.head)(), &metrics, probe),
            &metrics,
            TilePicture::new(ARROWS, 100, arrows_tall(&metrics)),
        )
        .build();
        let room = |screen: &Screen| {
            let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
            // A little is kept back for what rounding takes.
            layout.content.height - layout.content_used() - metrics.tenth_mm(10)
        };
        room(&plain).min(room(&offered)).max(metrics.width / 3)
    }

    fn arrows(&mut self, context: &mut Context, metrics: &DisplayMetrics) -> Option<TilePicture> {
        if self.arrows.is_none() {
            // A shade narrower than its place, so that it is never scaled.
            let width = metrics.tenth_mm(i32::from(ARROWS_WIDE) - 10);
            let height = arrows_tall(metrics);
            self.arrows = context.put_picture(
                ARROWS,
                u32::try_from(width).unwrap_or(0),
                height,
                draw::arrows(width, i32::try_from(height).unwrap_or(0)),
            );
        }
        self.arrows
    }

    fn game_page(&mut self, context: &mut Context) -> Screen {
        let Some(table) = self.table.clone() else {
            return self.home(context);
        };
        let steady_lines = table.game.board().lines() == 9;
        let status = self.game_status(&table);
        let large = large_words(context);
        let menu = self.menu;
        let confirm = self.progress.confirm;
        let playing = table.stage == Stage::Playing;
        let keepable = matches!(table.stage, Stage::Over(_)) && !table.kept;
        let letters = letters_choice(self.progress.bare);
        let head = || {
            let mut more: Vec<(&str, &str)> = Vec::new();
            if playing {
                more.push(("advice", "Show a move"));
                more.push(("guess", "Who is ahead"));
            }
            if keepable {
                more.push(("keep", "Keep record"));
            }
            more.push(letters);
            // Larger boards always wait for a second tap, so there is no
            // choice to offer on them.
            if steady_lines {
                more.push((
                    "confirm",
                    if confirm {
                        "Play at the first tap"
                    } else {
                        "Confirm each stone"
                    },
                ));
            }
            if playing {
                more.push(("give-up", "Give up"));
            }
            let (title, line) = told(large, "Go", &status);
            let screen = ScreenBuilder::new("go-game")
                .game_top_bar(title, menu, more)
                .owns_back(true);
            facts(screen, line, "")
        };
        let stage = table.stage;
        let foot = |screen: ScreenBuilder| match stage {
            Stage::Playing => screen.game_actions(true, [("pass", "Pass")]),
            Stage::Counting => {
                screen.action_bar([("play-on", "Play on"), ("done", "Accept count")])
            }
            Stage::Over(_) => {
                screen.action_bar([("review", "Go through it"), ("again", "Rematch")])
            }
        };
        let counted = matches!(table.stage, Stage::Counting | Stage::Over(Ending::Counted))
            && self.undertaker.is_none();
        let marks = Marks {
            last: table.game.last_stone(),
            ko: if playing { table.game.ko() } else { None },
            shown: self.advice.map(|point| (point, table.game.turn())),
            owners: if counted {
                table.game.board().owners(&table.dead)
            } else {
                self.guess.clone().unwrap_or_default()
            },
            dead: if counted {
                table.dead.clone()
            } else {
                Vec::new()
            },
            players: Some(players(&table)),
            ..Marks::default()
        };
        let around = Around {
            head: &head,
            foot: &foot,
            tallest: None,
            window: Window::whole(table.game.board().lines()),
            letters: true,
            ask: (self.asking == Some(Asking::GiveUp)).then_some((
                "Give up this game?",
                "The other side wins. The game can still be kept as a record.",
                "Give up",
                "Play on",
            )),
        };
        self.board_page(context, &around, table.game.board(), marks)
    }

    fn game_status(&self, table: &Table) -> String {
        if let Some(note) = &self.note {
            return note.clone();
        }
        if self.game_unsaved {
            return "This game is not saved".to_owned();
        }
        match table.stage {
            Stage::Playing if self.advising => "Looking for a move".to_owned(),
            Stage::Playing if self.guessing => "Looking at the whole board".to_owned(),
            Stage::Playing if table.computers_turn() => "Computer is thinking".to_owned(),
            Stage::Playing => {
                let turn = table.game.turn().name();
                match self.ghost {
                    Some(point) => {
                        let place = draw::name(point, table.game.board().lines());
                        format!("{turn} at {place}?")
                    }
                    None => format!("{turn} to play"),
                }
            }
            Stage::Counting if self.undertaker.is_some() => "Finding dead stones".to_owned(),
            Stage::Counting => "Tap any group that is dead".to_owned(),
            Stage::Over(_) => table.result(),
        }
    }

    fn rules_page(&mut self, context: &Context) -> Screen {
        let pages = context.paginate(&RULES.join("\n\n"), true);
        let leaf = self.turn_to(pages.len());
        text_page("go-rules", "Rules", &pages, leaf)
    }
}

/// Puts the board on the page, with every part of it answering a tap.
fn place_board(
    screen: ScreenBuilder,
    metrics: &DisplayMetrics,
    picture: TilePicture,
) -> ScreenBuilder {
    let (width, height) = picture.source;
    let whole = PictureLink {
        action: ActionId::PICTURE_POINT,
        x: 0,
        y: 0,
        width,
        height,
    };
    place_picture(screen, metrics, picture, vec![whole])
}

/// Puts a picture as wide as the panel on the page, pixel for pixel.
pub fn place_picture(
    screen: ScreenBuilder,
    metrics: &DisplayMetrics,
    picture: TilePicture,
    links: Vec<PictureLink>,
) -> ScreenBuilder {
    // Allowed a little more than it needs: a picture one pixel too tall for
    // its limit is scaled, and its lines blur.
    let tall = millimetres(metrics, i32::try_from(picture.source.1).unwrap_or(0));
    screen
        .full_bleed_picture(picture, tall)
        .picture_links(links)
}

/// How much the page of choices can say about itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Room {
    /// Headings, and what the strength means.
    Plenty,
    /// No headings: every choice says what it is.
    Some,
    /// The choices alone.
    Little,
}

/// How large a picture may be that has a page to itself, once whatever else is
/// on the page has its place.
pub fn picture_room(context: &Context, page: &dyn Fn(TilePicture) -> ScreenBuilder) -> (i32, i32) {
    let metrics = context.metrics();
    let layout = page(TilePicture::new(COVER, 100, 1))
        .build()
        .layout_with(&metrics, &Chrome::measuring(true));
    let room = layout.content.height - layout.content_used() - metrics.tenth_mm(10);
    (metrics.width, room.max(metrics.width / 2))
}

/// The parts of the first page as the buttons they are.
pub fn links(parts: &[Part]) -> Vec<PictureLink> {
    let side = |pixels: i32| u32::try_from(pixels).unwrap_or(0);
    let link = |part: &Part| PictureLink {
        action: action_id(&part.action),
        x: side(part.x),
        y: side(part.y),
        width: side(part.width),
        height: side(part.height),
    };
    parts.iter().map(link).collect()
}

/// A part of a board made square, for a page that shows small boards side by
/// side: as much more of the board as it takes, towards the middle first.
pub fn squared(window: Window) -> Window {
    let side = window.columns.max(window.rows).min(window.lines);
    let start = |from: usize, count: usize| {
        if from == 0 {
            0
        } else {
            (from + count).saturating_sub(side).min(window.lines - side)
        }
    };
    Window {
        lines: window.lines,
        left: start(window.left, window.columns),
        top: start(window.top, window.rows),
        columns: side,
        rows: side,
    }
}

/// The two sides for the strip over the board.
fn players(table: &Table) -> Players {
    let name = |side: Stone| match table.opponent {
        Opponent::Computer if side == table.side => "You".to_owned(),
        Opponent::Computer => "Computer".to_owned(),
        Opponent::Person => side.name().to_owned(),
    };
    let counted = matches!(table.stage, Stage::Counting | Stage::Over(Ending::Counted));
    let score = table.score();
    Players {
        names: [name(Stone::Black), name(Stone::White)],
        taken: table.game.taken(),
        points: counted.then(|| [score.black.to_string(), score.white_total()]),
        turn: (table.stage == Stage::Playing).then(|| table.game.turn()),
        between: between(table),
    }
}

/// The entry of the menu that puts the letters round the board on or off.
pub const fn letters_choice(bare: bool) -> (&'static str, &'static str) {
    if bare {
        ("letters", "Show coordinates")
    } else {
        ("letters", "Hide coordinates")
    }
}

/// A height in whole millimetres with a little to spare. A millimetre is not a
/// whole number of pixels, so a tall board is out by several if one is divided
/// by the other.
fn millimetres(metrics: &DisplayMetrics, pixels: i32) -> u16 {
    (1..u16::MAX)
        .find(|&tall| metrics.tenth_mm(i32::from(tall) * 10) > pixels)
        .map_or(u16::MAX, |tall| tall + 1)
}

fn arrows_tall(metrics: &DisplayMetrics) -> u32 {
    u32::try_from(metrics.touch_target_default()).unwrap_or(1)
}

/// The foot while a stone is on offer: four arrows to move it, and the one
/// button that plays it.
fn ghost_foot(
    screen: ScreenBuilder,
    metrics: &DisplayMetrics,
    arrows: TilePicture,
) -> ScreenBuilder {
    let (width, height) = arrows.source;
    let slot = width / 4;
    let links = NUDGES
        .iter()
        .zip(0_u32..)
        .map(|(name, index)| PictureLink {
            action: action_id(name),
            x: index * slot,
            y: 0,
            width: slot,
            height,
        })
        .collect();
    let tall = millimetres(metrics, metrics.touch_target_default());
    let slots: [Slot<'_>; 2] = [
        (
            SlotWidth::Fixed(ARROWS_WIDE),
            Box::new(move |slot: ScreenBuilder| {
                slot.unframed_picture(arrows, tall).picture_links(links)
            }),
        ),
        (
            SlotWidth::Fill,
            Box::new(|slot: ScreenBuilder| slot.primary_button("play-here", "Play here")),
        ),
    ];
    screen.band(BandAlign::Middle, slots)
}

/// Whether the reader has asked for words so large that a sentence does not fit
/// beside the buttons at the top.
pub fn large_words(context: &Context) -> bool {
    context.metrics().text_scale.percent() > 115
}

/// What stands at the top and on the line under it. What is happening goes
/// where the name of the page would, which leaves its line to the board, unless
/// the words are too large to fit there.
pub const fn told<'a>(large: bool, name: &'a str, status: &'a str) -> (&'a str, &'a str) {
    if large {
        (name, status)
    } else {
        (status, "")
    }
}

/// The line of facts over a board.
pub fn facts(screen: ScreenBuilder, status: &str, aside: &str) -> ScreenBuilder {
    if status.is_empty() {
        screen
    } else if aside.is_empty() {
        screen.section(status)
    } else {
        screen.section_with_value(status, aside)
    }
}

pub fn text_page(id: &str, title: &str, pages: &[Vec<String>], leaf: usize) -> Screen {
    let mut screen = ScreenBuilder::new(id).top_bar(title).owns_back(true);
    for paragraph in pages.get(leaf).into_iter().flatten() {
        screen = screen.text(paragraph.as_str());
    }
    if pages.len() > 1 {
        screen = screen
            .page_turns("page-back", "page-on")
            .page_position(page_number(leaf), page_number(pages.len() - 1));
    }
    screen.build()
}

/// What stands between the two players: the move, or how the count was made.
fn between(table: &Table) -> String {
    let moves = table.game.moves().len();
    match table.stage {
        Stage::Playing if moves == 0 => format!("White adds {}", halves(table.komi_halves)),
        Stage::Playing => format!("Move {}", moves + 1),
        Stage::Over(Ending::Resigned(_)) => format!("Move {moves}"),
        Stage::Counting | Stage::Over(Ending::Counted) => match table.counting {
            Counting::Area => "By area".to_owned(),
            Counting::Territory => "By territory".to_owned(),
        },
    }
}

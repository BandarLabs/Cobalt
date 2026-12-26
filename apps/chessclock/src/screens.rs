//! Every page but the first, which is in `home.rs`.

use crate::chart;
use crate::edit::{self, Draft, METHODS};
use crate::face::{Button, Face, Kind, Layout, Look, State};
use crate::keep::{Outcome, Pace, Record};
use crate::presets::{self, count, length, Group};
use crate::timing::{Method, Player};
use crate::{ChessClock, Naming, Page, Stopped, Tab};
use kobo_sdk::{
    action_id, BannerLevel, Chrome, Context, DenyReason, DisplayMetrics, Glyph, Orientation,
    PictureHandle, Position, Screen, ScreenBuilder, Space, TilePicture,
};
use kobo_ui::{LayoutKind, PictureLink, Rect};

// Not typeset: these say Black with a filled dot and White with an open one,
// so like a board they stay as drawn on a dark screen.
pub const FACE: PictureHandle = PictureHandle(1);
const CHART: PictureHandle = PictureHandle::typeset(3);
const PREVIEW: PictureHandle = PictureHandle(4);
/// A stand-in is only measured and never shown.
const STAND_IN: PictureHandle = PictureHandle(u32::MAX);

/// The halves of the clock, left before right and upper before lower.
pub const SIDES: [&str; 2] = ["side-first", "side-second"];

pub const GROUPS: [(Group, &str, &str); 3] = [
    (Group::Chess, "group-chess", "Chess"),
    (Group::Go, "group-go", "Go"),
    (Group::Own, "group-own", "Yours"),
];
pub const LAYOUTS: [(Layout, &str, &str); 3] = [
    (Layout::Between, "lie-between", "Between you"),
    (Layout::Beside, "lie-beside", "Side by side"),
    (Layout::Above, "lie-above", "Stacked"),
];
pub const PACES: [(Pace, &str, &str); 3] = [
    (Pace::Second, "pace-second", "Every second"),
    (Pace::TenSeconds, "pace-ten", "10 seconds"),
    (Pace::Minute, "pace-minute", "Every minute"),
];
pub const WARNINGS: [(u64, &str, &str); 5] = [
    (0, "warn-off", "Off"),
    (10_000, "warn-10", "10 s"),
    (30_000, "warn-30", "30 s"),
    (60_000, "warn-60", "1 min"),
    (300_000, "warn-300", "5 min"),
];
pub const CORRECTIONS: [(i64, &str, &str); 4] = [
    (1_000, "by-1", "1 s"),
    (10_000, "by-10", "10 s"),
    (60_000, "by-60", "1 min"),
    (300_000, "by-300", "5 min"),
];
pub const OUTCOMES: [(Outcome, &str); 4] = [
    (Outcome::Won(Player::White), "won-white"),
    (Outcome::Won(Player::Black), "won-black"),
    (Outcome::Draw, "won-draw"),
    (Outcome::None, "won-none"),
];

/// How far down `segmented` the current value is. One that is not offered
/// fills none.
fn place<T: PartialEq, U>(options: &[(T, &str, U)], value: &T) -> usize {
    options
        .iter()
        .position(|(option, ..)| option == value)
        .unwrap_or(usize::MAX)
}

/// A height in whole millimetres with a little to spare. A millimetre is not
/// a whole number of pixels, and a picture cut by one would be drawn smaller.
pub fn millimetres(metrics: &DisplayMetrics, pixels: i32) -> u16 {
    (1..1_000)
        .find(|&tall| metrics.tenth_mm(i32::from(tall) * 10) > pixels)
        .map_or(1_000, |tall| tall + 1)
}

/// The width and height a picture may have on the page `build` makes. The
/// runtime places everything, so the layout itself is asked, with a stand-in
/// too wide for the page and then one too tall.
pub fn room(metrics: &DisplayMetrics, build: impl Fn(TilePicture) -> Screen) -> (i32, i32) {
    let placed = |width, height| {
        build(TilePicture::new(STAND_IN, width, height))
            .layout_with(metrics, &Chrome::measuring(true))
            .nodes
            .iter()
            .find(|node| matches!(node.kind, LayoutKind::Picture(_)))
            .map_or(Rect::default(), |node| node.rect)
    };
    (
        placed(10_000, 10).width.max(1),
        placed(10, 10_000).height.max(1),
    )
}

/// How far down a picture that fills the page still answers a tap.
fn answers(metrics: &DisplayMetrics, build: &impl Fn(TilePicture) -> Screen) -> i32 {
    let layout =
        build(TilePicture::new(STAND_IN, 10, 10)).layout_with(metrics, &Chrome::measuring(true));
    let top = layout
        .nodes
        .iter()
        .find(|node| matches!(node.kind, LayoutKind::Picture(_)))
        .map_or(0, |node| node.rect.y);
    layout.content.y + layout.content.height - top
}

/// Whether everything on a page has its place on the panel.
fn fits(metrics: &DisplayMetrics, screen: &Screen) -> bool {
    let chrome = Chrome::measuring(true);
    let layout = screen.layout_with(metrics, &chrome);
    layout.content_used() <= layout.content.height
        && !screen.diagnostics(metrics, &chrome).has_errors()
}

/// Pixels to a millimetre.
#[allow(
    clippy::cast_precision_loss,
    reason = "a few hundred pixels at the most"
)]
pub fn unit(metrics: &DisplayMetrics) -> f32 {
    metrics.pixels_per_inch as f32 / 25.4
}

pub fn whole(size: i32) -> u32 {
    u32::try_from(size).unwrap_or(1)
}

pub fn link(name: &str, area: crate::face::Area) -> PictureLink {
    PictureLink {
        action: action_id(name),
        x: whole(area.x),
        y: whole(area.y),
        width: whole(area.width),
        height: whole(area.height),
    }
}

/// The result in a heading, with the names the players gave.
pub fn result(record: &Record) -> String {
    let name = |player| kobo_sdk::drawable(record.name(player)).into_owned();
    match record.outcome {
        Outcome::Won(player) if record.by_flag => format!("{} won on time", name(player)),
        Outcome::Won(player) => format!("{} won", name(player)),
        Outcome::Draw => "A draw".to_owned(),
        Outcome::None => "No result".to_owned(),
    }
}

/// A length of time in a list of facts, to the tenth of a second when it is
/// short.
fn exactly(ms: u64) -> String {
    if ms < 60_000 {
        format!("{}.{} s", ms / 1_000, ms % 1_000 / 100)
    } else {
        let seconds = ms / 1_000;
        let (hours, minutes, rest) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
        if hours > 0 {
            format!("{hours} h {minutes} min")
        } else {
            format!("{minutes} min {rest} s")
        }
    }
}

impl ChessClock {
    pub fn screen(&mut self, context: &mut Context, now: u64) -> Screen {
        if self.entry.is_open() {
            return self.typing_page();
        }
        match self.page {
            Page::Home => self.home_page(context),
            Page::Board => self.board_page(context, now),
            Page::Menu => self.menu_page(context, now),
            Page::Correct => self.correct_page(context, now),
            Page::Result(which) => self.result_page(context, which, now),
            Page::Games => self.games_page(context),
            Page::Settings => self.settings_page(context),
            Page::Edit => self.edit_page(context),
        }
    }

    fn typing_page(&self) -> Screen {
        let (title, hint) = match self.naming {
            Some(Naming::Player(player)) => (player.word(), "Name"),
            _ => ("Clock", "Name of the clock"),
        };
        ScreenBuilder::new("typing")
            .top_bar(title)
            .owns_back(true)
            .text_entry(&self.entry, hint, "Keep")
            .build()
    }

    // The clock.

    fn board_title(&self) -> String {
        let Some(record) = &self.record else {
            return "Chess Clock".to_owned();
        };
        let game = &record.game;
        if self.save_failed {
            return SAVE_FAILED.to_owned();
        }
        if let Some(player) = game.fell().filter(|_| game.over()) {
            return format!("{} is out of time", kobo_sdk::drawable(record.name(player)));
        }
        if game.running() || !game.started() {
            let clock = format!(
                "{} {}",
                kobo_sdk::drawable(&record.clock.name),
                presets::shorthand(&record.clock.control)
            );
            // What matters comes first, where a narrow bar still shows it.
            return match self.awake_refused {
                Some(DenyReason::WithheldForBattery) => {
                    format!("Low battery. Stops if the reader sleeps. {clock}")
                }
                Some(_) => format!("Stops if the reader sleeps. {clock}"),
                None => clock,
            };
        }
        let at = record
            .when
            .and_then(|when| kobo_sdk::when::spoken(when, self.time.wall()?))
            .map(|said| {
                // "Today, 21:14" is "at 21:14" to someone reading it today.
                said.strip_prefix("Today, ").map_or_else(
                    || format!(" {}", said.to_lowercase()),
                    |time| format!(" at {time}"),
                )
            })
            .unwrap_or_default();
        match self.stopped {
            Stopped::ByHand => format!("Stopped{at}"),
            Stopped::Left => format!("Stopped{at}, when the app was left"),
            Stopped::Slept => format!("Stopped{at}, when the reader slept"),
            Stopped::Closed => format!("Stopped{at}, when the app closed"),
        }
    }

    /// `alone` leaves nothing on the panel but the clock, up to its edges. A
    /// tap there is a press like any other, and the bar is drawn down from its
    /// edge of the reader with a finger.
    fn board_with(
        title: String,
        picture: Option<(TilePicture, u16)>,
        links: Vec<PictureLink>,
        alone: bool,
    ) -> Screen {
        let screen = ScreenBuilder::new("board")
            .top_bar(title)
            .top_bar_glyph("more", "More", Glyph::MoreVertical)
            .owns_back(true);
        match picture {
            Some((picture, tall)) => screen
                .full_bleed_picture(picture, tall)
                .picture_links(links),
            None => screen.text("There is no memory left to draw the clock. Close another app."),
        }
        .build()
        .with_reading(alone)
        .with_auto_hidden_top_bar(alone)
        .with_taps_to_the_edge(alone)
    }

    fn board_page(&mut self, context: &mut Context, now: u64) -> Screen {
        let metrics = context
            .metrics()
            .oriented(if self.settings.layout.sideways() {
                Orientation::Landscape
            } else {
                Orientation::Portrait
            });
        let clock = |picture| {
            Self::board_with(
                "Clock".to_owned(),
                Some((picture, 1_000)),
                Vec::new(),
                false,
            )
        };
        let mut size = room(&metrics, clock);
        // The picture could go on to the edge of the panel, but the runtime
        // takes no taps in the last few millimetres, and a half that is drawn
        // where it does not answer would lose somebody a press.
        size.1 = size.1.min(answers(&metrics, &clock));
        // While the clock runs the bar is away, every tap up to the edges is
        // the clock's, and it has the whole panel with one margin all round.
        // The face leaves a quarter of that over the halves by itself.
        let alone = self.running();
        let mut bare = (0, 0);
        if alone {
            let margin = crate::face::margin(unit(&metrics));
            bare = (margin - margin / 4, margin);
            size.1 = metrics.height - bare.0 - bare.1;
        }
        self.draw_face(context, size, unit(&metrics), bare, now);
        let mut links = Vec::new();
        if let Some(face) = &self.face {
            // The margins belong to the halves beside them.
            let below = |area: crate::face::Area| {
                let end = area.y + area.height;
                let foot = if end == size.1 { bare.1 } else { 0 };
                let y = if area.y == 0 { 0 } else { area.y + bare.0 };
                crate::face::Area {
                    y,
                    height: end + bare.0 + foot - y,
                    ..area
                }
            };
            links.extend(
                SIDES
                    .iter()
                    .zip(face.sides())
                    .map(|(name, area)| link(name, below(area))),
            );
            // Later links lie over earlier ones. The button is there before
            // the start too, where it does nothing, so that a tap on it does
            // not set a clock going.
            let button = face.button_area();
            let y = button.y + bare.0;
            links.push(link("button", crate::face::Area { y, ..button }));
        }
        let picture = self
            .picture
            .map(|picture| (picture, millimetres(&metrics, size.1 + bare.0 + bare.1)));
        Self::board_with(self.board_title(), picture, links, alone)
    }

    // A stopped clock.

    /// Each line says what it will do. Where the text is too large for that,
    /// the lines stand without it.
    fn menu_page(&self, context: &Context, now: u64) -> Screen {
        let whole = self.menu_with(now, true);
        if fits(&context.metrics(), &whole) {
            whole
        } else {
            self.menu_with(now, false)
        }
    }

    fn menu_with(&self, now: u64, explained: bool) -> Screen {
        let screen = ScreenBuilder::new("menu")
            .top_bar(self.board_title())
            .owns_back(true);
        let Some(record) = &self.record else {
            return screen.build();
        };
        let game = &record.game;
        let mut rows: Vec<(&str, String, String, Glyph)> = Vec::new();
        if let Some(player) = game.pressed_last() {
            let name = kobo_sdk::drawable(record.name(player));
            rows.push((
                "undo",
                "Undo the last press".to_owned(),
                format!("{name} is to move, and the time since is charged to {name}"),
                Glyph::Previous,
            ));
            rows.push((
                "take-back",
                "Take a move back".to_owned(),
                format!("Both clocks return to where {name} began to think"),
                Glyph::Refresh,
            ));
        }
        rows.push((
            "correct",
            "Correct the times".to_owned(),
            format!(
                "White {}, Black {}",
                presets::figures(game.left(Player::White, now).time),
                presets::figures(game.left(Player::Black, now).time)
            ),
            Glyph::Clock,
        ));
        if !game.turns().is_empty() {
            rows.push((
                "end",
                "End the game".to_owned(),
                "Note the result and see the time each move took".to_owned(),
                Glyph::Check,
            ));
        }
        if game.started() {
            rows.push((
                "again",
                "Start again".to_owned(),
                if game.turns().is_empty() {
                    "Both clocks are set back to the start".to_owned()
                } else {
                    "This game goes to Games".to_owned()
                },
                Glyph::Play,
            ));
        }
        rows.push((
            "settings",
            "Settings".to_owned(),
            "How the clock lies, its face, and the names".to_owned(),
            Glyph::Settings,
        ));
        if !explained {
            for row in &mut rows {
                row.2.clear();
            }
        }
        let screen = screen.rows(rows);
        if game.over() {
            screen.build()
        } else {
            screen
                .bottom_action(
                    "board",
                    if game.started() {
                        "Back to the clock"
                    } else {
                        "Clock"
                    },
                )
                .build()
        }
    }

    fn correct_page(&self, context: &mut Context, now: u64) -> Screen {
        let Some(record) = &self.record else {
            return ScreenBuilder::new("correct").build();
        };
        let game = &record.game;
        let build = |picture: Option<(TilePicture, u16)>| {
            let mut screen = ScreenBuilder::new("correct")
                .top_bar("Correct the times")
                .owns_back(true)
                .section("Each tap gives or takes")
                .segmented(
                    place(&CORRECTIONS, &self.correction),
                    CORRECTIONS.map(|(_, name, label)| (name, label)),
                );
            for player in Player::BOTH {
                screen = screen
                    .stepper(
                        format!(
                            "{}  {}",
                            kobo_sdk::drawable(record.name(player)),
                            presets::figures(game.left(player, now).time)
                        ),
                        correct_name(player, false),
                        Glyph::Minus,
                        correct_name(player, true),
                        Glyph::Plus,
                    )
                    .stepper_ends(
                        game.can_adjust(player, -self.correction),
                        game.can_adjust(player, self.correction),
                    );
            }
            if let Some((picture, tall)) = picture {
                screen = screen.spacer(Space::Large).unframed_picture(picture, tall);
            }
            screen.build()
        };
        let looks = self.look(0, now).zip(self.look(1, now));
        let picture = looks.and_then(|(first, second)| {
            let space = room(&context.metrics(), |picture| build(Some((picture, 1_000))));
            self.miniature(context, space, [first, second], Button::None)
        });
        build(picture)
    }

    // How a game went.

    fn result_page(&mut self, context: &mut Context, which: Option<usize>, now: u64) -> Screen {
        let metrics = context.metrics();
        let record = match which {
            Some(at) => self.games.get(at),
            None => self.record.as_ref(),
        };
        let (Some(record), Some(tools)) = (record, &self.tools) else {
            return ScreenBuilder::new("result")
                .top_bar("Game")
                .owns_back(true)
                .build();
        };
        let when = record
            .when
            .and_then(|when| kobo_sdk::when::spoken(when, self.time.wall()?));
        let turns = record.game.turns_so_far(now);
        let names = Player::BOTH.map(|player| kobo_sdk::drawable(record.name(player)).into_owned());
        let build = |picture: Option<(TilePicture, u16)>, facts_in: Told| {
            let mut screen = ScreenBuilder::new("result")
                .top_bar(format!(
                    "{} {}",
                    kobo_sdk::drawable(&record.clock.name),
                    presets::shorthand(&record.clock.control)
                ))
                .owns_back(true);
            if which.is_some() {
                screen = screen.top_bar_glyph("remove", "Remove", Glyph::Trash);
            }
            screen = screen.heading(result(record));
            let moves = record
                .game
                .moves(Player::White)
                .max(record.game.moves(Player::Black));
            let mut line = count(u64::from(moves), "move");
            if let Some(when) = &when {
                line = format!("{line}. {when}.");
            }
            screen = screen.secondary(line);
            if let Some((picture, tall)) = picture {
                screen = screen
                    .spacer(Space::Small)
                    .unframed_picture(picture, tall)
                    .spacer(Space::Small);
            }
            if facts_in != Told::Nothing {
                let short = facts_in == Told::Briefly;
                screen = screen.facts(facts(record, &names, now, short));
            }
            let options = OUTCOMES.map(|(outcome, name)| {
                let label = match outcome {
                    Outcome::Won(player) => player.word(),
                    Outcome::Draw => "Draw",
                    Outcome::None => "None",
                };
                (name, label)
            });
            let chosen = OUTCOMES
                .iter()
                .position(|(outcome, _)| *outcome == record.outcome)
                .unwrap_or(3);
            screen = screen.section("Winner").segmented(chosen, options);
            if which.is_none() {
                screen = screen.action_pair(("again", "Play again"), ("done", "Done"));
            }
            screen.build()
        };
        let space = room(&metrics, |picture| {
            build(Some((picture, 1_000)), Told::Fully)
        });
        let unit = unit(&metrics);
        let least = metrics.tenth_mm(180);
        // A chart too low to read is left out, and the figures stay.
        if turns.is_empty() || space.1 < least {
            for told in [Told::Fully, Told::Briefly] {
                let page = build(None, told);
                if fits(&metrics, &page) {
                    return page;
                }
            }
            return build(None, Told::Nothing);
        }
        let size = (space.0, space.1.min(metrics.tenth_mm(620)));
        let canvas = chart::draw(tools, &turns, [&names[0], &names[1]], size, unit);
        let picture = context.put_picture(
            CHART,
            whole(size.0),
            whole(size.1),
            canvas.pixels().to_vec(),
        );
        build(
            picture.map(|picture| (picture, millimetres(&metrics, size.1))),
            Told::Fully,
        )
    }

    fn games_page(&mut self, context: &mut Context) -> Screen {
        let mut top = ScreenBuilder::new("games").top_bar("Games").owns_back(true);
        if self.removed.is_some() {
            top = top
                .banner(BannerLevel::Info, "The game is removed.")
                .banner_action("put-back", "Undo");
        }
        if self.games.is_empty() {
            return top
                .splash(
                    Some(Glyph::Clock),
                    "No games yet",
                    "A game comes here when it ends, with its result and the time each move took.",
                )
                .build();
        }
        let wall = self.time.wall();
        let lines: Vec<(String, String)> = self
            .games
            .iter()
            .map(|record| {
                let name = |player| record.name(player).to_owned();
                let (white, black) = (name(Player::White), name(Player::Black));
                let title = match record.outcome {
                    Outcome::Won(Player::White) => format!("{white} beat {black}"),
                    Outcome::Won(Player::Black) => format!("{black} beat {white}"),
                    Outcome::Draw => format!("{white} and {black} drew"),
                    Outcome::None => format!("{white} and {black}, no result"),
                };
                let mut line = format!(
                    "{} {}, {}",
                    record.clock.name,
                    presets::shorthand(&record.clock.control),
                    count(u64::from(record.game.moves(record.game.first())), "move")
                );
                if let Some(when) = record
                    .when
                    .zip(wall)
                    .and_then(|(when, now)| kobo_sdk::when::spoken(when, now))
                {
                    line = format!("{line}, {}", when.to_lowercase());
                }
                (
                    context.clamped_row(&kobo_sdk::drawable(&title), 2, false),
                    context.clamped_row(&kobo_sdk::drawable(&line), 2, false),
                )
            })
            .collect();
        let measured: Vec<(&str, &str)> = lines
            .iter()
            .map(|(title, line)| (title.as_str(), line.as_str()))
            .collect();
        let layout = context.paginate_rows_under(
            &measured,
            false,
            Position::AtTheFoot,
            &top.clone().build(),
        );
        self.pages = layout.len().max(1);
        self.games_page = self.games_page.min(self.pages - 1);
        let shown = layout.get(self.games_page).cloned().unwrap_or_default();
        let rows = shown.into_iter().map(|at| {
            let (title, line) = lines[at].clone();
            let glyph = match self.games[at].outcome {
                Outcome::Won(Player::Black) => Glyph::BlackDisc,
                Outcome::Won(Player::White) => Glyph::WhiteDisc,
                _ => Glyph::Minus,
            };
            (game_name(at), title, line, glyph)
        });
        let mut screen = top.rows(rows);
        if self.pages > 1 {
            let number = |page: usize| u16::try_from(page).unwrap_or(u16::MAX);
            screen = screen
                .page_turns("previous", "next")
                .page_position(number(self.games_page + 1), number(self.pages));
        }
        screen.build()
    }

    pub fn turn_page(&mut self, forward: bool) {
        self.games_page = if forward {
            (self.games_page + 1).min(self.pages - 1)
        } else {
            self.games_page.saturating_sub(1)
        };
    }

    // How the clock is liked.

    /// The clock as it lies on the table, drawn small in the room it has, and
    /// its height for the page. Nothing where it would be too small to read.
    fn miniature(
        &self,
        context: &mut Context,
        space: (i32, i32),
        looks: [Look; 2],
        button: Button,
    ) -> Option<(TilePicture, u16)> {
        let tools = self.tools.as_ref()?;
        let metrics = context.metrics();
        let layout = self.settings.layout;
        // As the panel is, on its side or upright.
        let (across, down) = if layout.sideways() {
            (metrics.height, metrics.width)
        } else {
            (metrics.width, metrics.height)
        };
        let tall = space
            .1
            .min(metrics.tenth_mm(560))
            .min(space.0 * down / across);
        if tall < metrics.tenth_mm(200) {
            return None;
        }
        let size = (tall * across / down, tall);
        #[allow(clippy::cast_precision_loss, reason = "sizes of a panel")]
        let shrunk = unit(&metrics) * tall as f32 / down as f32;
        // Shrunk with everything on it, so that it is the clock and not a
        // drawing of one.
        let mut face = Face::small(layout, self.settings.kind, size, shrunk);
        face.show(tools, looks, button);
        let picture = context.put_picture(
            PREVIEW,
            whole(size.0),
            whole(size.1),
            face.pixels().to_vec(),
        )?;
        Some((picture, millimetres(&metrics, tall)))
    }

    /// A half of the clock in the middle of a game, to show the settings by.
    fn sample(&self, at: usize) -> Look {
        let player = self.player_at(at);
        let (state, time) = if player == Player::White {
            (State::Waiting, 512_000)
        } else {
            (State::Running, 246_000)
        };
        Look {
            state,
            fallen: false,
            time: presets::figures(time),
            tenths: None,
            hands: time,
            name: kobo_sdk::drawable(self.settings.name(player)).into_owned(),
            white: player == Player::White,
            note: if self.settings.moves {
                "14 moves".to_owned()
            } else {
                String::new()
            },
            warned: false,
            whole: self.settings.whole,
        }
    }

    fn look_tab(&self, context: &mut Context, top: &ScreenBuilder) -> Screen {
        let settings = &self.settings;
        let build = |picture: Option<(TilePicture, u16)>| {
            let mut screen = top.clone();
            if let Some((picture, tall)) = picture {
                screen = screen.spacer(Space::Small).unframed_picture(picture, tall);
            }
            screen
                .section("How it lies")
                .segmented(
                    place(&LAYOUTS, &settings.layout),
                    LAYOUTS.map(|(_, name, label)| (name, label)),
                )
                .section("Face")
                .segmented(
                    usize::from(settings.kind == Kind::Dials),
                    [("figures", "Figures"), ("dials", "Dials")],
                )
                .section("Above 20 minutes, show the time")
                .segmented(
                    place(&PACES, &settings.pace),
                    PACES.map(|(_, name, label)| (name, label)),
                )
                .build()
        };
        let space = room(&context.metrics(), |picture| build(Some((picture, 1_000))));
        let looks = [self.sample(0), self.sample(1)];
        build(self.miniature(context, space, looks, Button::Pause))
    }

    fn settings_page(&self, context: &mut Context) -> Screen {
        let whole = self.settings_with(context, true);
        if fits(&context.metrics(), &whole) {
            whole
        } else {
            self.settings_with(context, false)
        }
    }

    fn settings_with(&self, context: &mut Context, explained: bool) -> Screen {
        let why = |words: &'static str| if explained { words } else { "" };
        let settings = &self.settings;
        let top = ScreenBuilder::new("settings")
            .top_bar("Settings")
            .owns_back(true)
            .tabs(
                match self.tab {
                    Tab::Look => 0,
                    Tab::Play => 1,
                    Tab::Players => 2,
                },
                [
                    ("tab-look", "Look"),
                    ("tab-play", "Play"),
                    ("tab-players", "Players"),
                ],
            );
        match self.tab {
            Tab::Look => self.look_tab(context, &top),
            Tab::Play => top
                .section("Mark a half when its time is down to")
                .segmented(
                    place(&WARNINGS, &settings.warn),
                    WARNINGS.map(|(_, name, label)| (name, label)),
                )
                .toggle(
                    "whole",
                    "Turn the whole half black",
                    why("Clearer from afar, and slower to change"),
                    settings.whole,
                )
                .toggle(
                    "freeze",
                    "Stop both clocks when a flag falls",
                    why("Off, the other player can go on"),
                    settings.freeze,
                )
                .toggle(
                    "moves",
                    "Count the moves",
                    why("Shown under each time"),
                    settings.moves,
                )
                .toggle(
                    "buttons",
                    "Page buttons press the clock",
                    why("Either one, for whoever is to move"),
                    settings.buttons,
                )
                .build(),
            Tab::Players => {
                let name = |player: Player| {
                    let name = &settings.names[player.index()];
                    if name.is_empty() {
                        "No name".to_owned()
                    } else {
                        kobo_sdk::drawable(name).into_owned()
                    }
                };
                let (second, summary) = if settings.layout == Layout::Above {
                    ("White has the lower half", "Off, White has the upper one")
                } else {
                    ("White has the right half", "Off, White has the left one")
                };
                top.rows([
                    (
                        "name-white",
                        "White".to_owned(),
                        name(Player::White),
                        Glyph::WhiteDisc,
                    ),
                    (
                        "name-black",
                        "Black".to_owned(),
                        name(Player::Black),
                        Glyph::BlackDisc,
                    ),
                    (
                        "swap-names",
                        "Swap the colours".to_owned(),
                        why("Each name goes to the other colour").to_owned(),
                        Glyph::Refresh,
                    ),
                ])
                .toggle("sides", second, why(summary), settings.white_second)
                .build()
            }
        }
    }

    // A clock of one's own.

    fn edit_time(screen: ScreenBuilder, draft: &Draft, explained: bool) -> ScreenBuilder {
        let why = |words: &'static str| if explained { words } else { "" };
        let control = &draft.clock.control;
        let [white, black] = control.time;
        let mut screen = if draft.odds {
            let screen = stepper(screen, format!("White, {}", length(white)), "white");
            stepper(screen, format!("Black, {}", length(black)), "black")
        } else {
            stepper(screen, length(white), "both")
        };
        screen = screen.toggle(
            "odds",
            "A different time for each",
            why("One player gives the other odds"),
            draft.odds,
        );
        // The sand in an hourglass cannot be added to.
        if control.method == Method::Hourglass {
            return screen;
        }
        screen = screen.toggle(
            "stage",
            "More time after some moves",
            why("Added when the last of them is made"),
            !control.stages.is_empty(),
        );
        if let Some(stage) = control.stages.first() {
            screen = stepper(screen, format!("After move {}", stage.after), "after");
            screen = stepper(screen, format!("{} more", length(stage.add)), "add");
        }
        screen
    }

    fn edit_method(screen: ScreenBuilder, method: Method, explained: bool) -> ScreenBuilder {
        let at = edit::method_place(method);
        let half = |from: usize| {
            METHODS[from..from + 3]
                .iter()
                .enumerate()
                .map(move |(place, label)| (format!("method-{}", from + place), *label))
        };
        let screen = screen
            .segmented(at, half(0))
            .segmented(at.checked_sub(3).unwrap_or(usize::MAX), half(3));
        let screen = match method {
            Method::Increment(0) => stepper(screen, "Nothing added".to_owned(), "each"),
            Method::Increment(ms) | Method::Delay(ms) | Method::Bronstein(ms) => {
                stepper(screen, length(ms), "each")
            }
            Method::Hourglass => screen,
            Method::Byoyomi { periods, period } => {
                let screen = stepper(screen, count(u64::from(periods), "period"), "many");
                stepper(screen, length(period), "each")
            }
            Method::Canadian { stones, time } => {
                let screen = stepper(screen, count(u64::from(stones), "stone"), "many");
                stepper(screen, length(time), "each")
            }
        };
        if explained {
            screen.text(rule(method))
        } else {
            screen
        }
    }

    /// The clock in words stands at the foot where the page has room for it.
    /// With the largest text and every line of the form open, it has not, and
    /// on the smallest panel the lines under the switches go as well.
    fn edit_page(&self, context: &Context) -> Screen {
        let metrics = context.metrics();
        for (in_words, explained) in [(true, true), (false, true)] {
            let page = self.edit_with(in_words, explained);
            if fits(&metrics, &page) {
                return page;
            }
        }
        self.edit_with(false, false)
    }

    fn edit_with(&self, in_words: bool, explained: bool) -> Screen {
        let Some(draft) = &self.draft else {
            return ScreenBuilder::new("edit").top_bar("Clock").build();
        };
        let control = &draft.clock.control;
        let mut screen = ScreenBuilder::new("edit")
            .top_bar(if draft.replaces.is_some() {
                "Change a clock"
            } else {
                "New clock"
            })
            .owns_back(true);
        if draft.replaces.is_some() {
            screen = screen.top_bar_glyph("delete-clock", "Remove", Glyph::Trash);
        }
        if draft.full {
            screen = screen.banner(BannerLevel::Attention, FULL);
        }
        screen = screen.tabs(
            draft.tab,
            [
                ("edit-0", "Time"),
                ("edit-1", "Each move"),
                ("edit-2", "Name"),
            ],
        );
        screen = match draft.tab {
            0 => Self::edit_time(screen, draft, explained),
            1 => Self::edit_method(screen, control.method, explained),
            _ => screen
                .rows([(
                    "name-clock",
                    kobo_sdk::drawable(&draft.clock.name).into_owned(),
                    "Tap to type another name".to_owned(),
                    Glyph::Note,
                )])
                .toggle(
                    "black-first",
                    "Black moves first",
                    "As at Go",
                    draft.clock.first == Player::Black,
                ),
        };
        if in_words {
            screen = screen.divider().text(presets::words(control));
        }
        screen
            .bottom_action("keep-clock", "Keep this clock")
            .build()
    }
}

/// A value with a minus and a plus, whose taps are `name-less` and
/// `name-more`.
fn stepper(screen: ScreenBuilder, label: String, name: &str) -> ScreenBuilder {
    screen.stepper(
        label,
        format!("{name}-less"),
        Glyph::Minus,
        format!("{name}-more"),
        Glyph::Plus,
    )
}

const FULL: &str = "Yours holds nine clocks. Remove one there to keep this one.";
pub const SAVE_FAILED: &str = "The game could not be saved. Free some space on the reader.";

pub fn plate_name(at: usize) -> String {
    format!("plate-{at}")
}

/// The minus or the plus of a player on the page that corrects the times.
pub const fn correct_name(player: Player, more: bool) -> &'static str {
    match (player, more) {
        (Player::White, false) => "take-white",
        (Player::White, true) => "give-white",
        (Player::Black, false) => "take-black",
        (Player::Black, true) => "give-black",
    }
}

pub fn game_name(at: usize) -> String {
    format!("game-{at}")
}

/// What a way of timing does, in the words of its rule.
const fn rule(method: Method) -> &'static str {
    match method {
        Method::Increment(0) => "When the main time is gone, the game is lost.",
        Method::Increment(_) => "The time is added before every move. What is not used is kept.",
        Method::Delay(_) => {
            "The main time waits this long at the start of a move. What is not used is lost."
        }
        Method::Bronstein(_) => {
            "What a move took is given back after it, up to this much. The rest is lost."
        }
        Method::Hourglass => {
            "The time one player uses goes to the other. The two times always add up to the same."
        }
        Method::Byoyomi { .. } => {
            "After the main time. A period is whole again after a move made inside it, and lost \
             when it runs out. The game is lost with the last one."
        }
        Method::Canadian { .. } => {
            "After the main time. Play this many stones in this time, and the time is whole \
             again for the next ones."
        }
    }
}

/// How much of the figures a result page has room for under large text.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Told {
    Fully,
    Briefly,
    Nothing,
}

/// What each player had left and how they used the rest. The short list is
/// for a page set in the largest text.
fn facts(record: &Record, names: &[String; 2], now: u64, short: bool) -> Vec<(String, String)> {
    let game = &record.game;
    let turns = game.turns_so_far(now);
    Player::BOTH
        .into_iter()
        .map(|player| {
            let spent = || {
                turns
                    .iter()
                    .filter(|turn| turn.0 == player)
                    .map(|turn| turn.1)
            };
            let left = presets::figures(game.left(player, now).time);
            let many = u64::try_from(spent().count()).unwrap_or(1).max(1);
            let said = if short || spent().next().is_none() {
                format!("{left} left")
            } else {
                format!(
                    "{left} left, {} a move, longest {}",
                    exactly(spent().sum::<u64>() / many),
                    exactly(spent().max().unwrap_or(0))
                )
            };
            (names[player.index()].clone(), said)
        })
        .collect()
}

//! A chess clock for two people at one board.
//!
//! The reader lies beside the board or between the players, and each presses
//! their own half. Time is only ever read from the reader's steady clock, at
//! the moment a press is handled and at the moment a figure is drawn. The
//! sleeping tasks that wake the app each second decide when it looks at that
//! clock and never what it says, so a late one makes a figure late and
//! leaves the time right.

mod chart;
mod dial;
mod edit;
mod face;
mod game;
mod grid;
mod home;
mod ink;
mod keep;
mod letters;
mod numerals;
mod presets;
mod screens;
mod taps;
mod timing;

use edit::Draft;
use face::{Button, Face, Look, State, Tools};
use game::{Game, Tapped};
use keep::{Outcome, Record, Settings, MOST_GAMES};
use kobo_sdk::clock::{Clock as _, Snapshot, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, Context, DenyReason, DeviceRequest, DeviceResult, KoboApp, Orientation,
    StoreResult, Task, TaskId, TaskOutcome, TilePicture,
};
use presets::{Clock, Group};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use timing::{Method, Player};

const APP: &str = "chessclock";

/// How long the reader is asked to stay awake, and how often it is asked
/// again while a clock runs. The first is longer so that one late answer
/// cannot let it sleep.
const AWAKE: Duration = Duration::from_secs(300);
const AWAKE_AGAIN: u64 = 60_000;
/// The running time is written down this often, so that a reader that stops
/// without warning loses no more than this.
const WRITTEN: u64 = 10_000;
/// Above this much time the figures may be shown less often than each second.
const PLENTY: u64 = 20 * 60_000;
/// How long after a press nothing else is drawn. The panel takes about half a
/// second to settle, and the runtime holds a second drawing in the same place
/// until it has. A press made in that wait would be heard late.
const SETTLES: u64 = 700;
/// Below this a clock that is standing still shows tenths of a second.
const TENTHS: u64 = 20_000;

/// Where the time comes from. A test has its own.
trait Moments {
    /// Milliseconds on a clock that is never set and never goes back.
    fn ticks(&self) -> u64;
    /// The time of day, when the reader knows it.
    fn wall(&self) -> Option<Snapshot>;
}

struct ReaderTime {
    started: Instant,
    wall: SystemClock,
}

impl Moments for ReaderTime {
    fn ticks(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn wall(&self) -> Option<Snapshot> {
        self.wall.now().ok()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    Home,
    Board,
    /// What can be done with a stopped clock.
    Menu,
    Correct,
    /// The end of the game on the clock, or of an older one.
    Result(Option<usize>),
    Games,
    Settings,
    Edit,
}

/// Why the clock is standing still.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Stopped {
    ByHand,
    Left,
    Slept,
    Closed,
}

/// What a line of typing is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Naming {
    Player(Player),
    Clock,
}

/// A tab of the settings page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Look,
    Play,
    Players,
}

struct ChessClock {
    time: Box<dyn Moments>,
    tools: Option<Tools>,
    settings: Settings,
    record: Option<Record>,
    games: Vec<Record>,
    /// Records still to be read, so that nothing is shown before it is known.
    waiting: u8,
    page: Page,
    behind: Vec<Page>,
    stopped: Stopped,
    tab: Tab,
    games_page: usize,
    pages: usize,
    draft: Option<Draft>,
    entry: TextEntry,
    naming: Option<Naming>,
    /// How much a correction gives or takes, in milliseconds.
    correction: i64,
    /// A game just removed from the list, to be put back.
    removed: Option<(usize, Record)>,
    removed_clock: Option<(usize, Clock)>,
    face: Option<Face>,
    /// The face of the other size: the clock grows when it starts and makes
    /// room for the bar when it stops.
    other_face: Option<Face>,
    grid: Option<home::Grid>,
    picture: Option<TilePicture>,
    sideways: Option<bool>,
    /// Sleeping tasks and the moments they end.
    wakes: Vec<(TaskId, u64)>,
    asked_awake: Option<u64>,
    awake_refused: Option<DenyReason>,
    written: u64,
    /// The game has changed since it was last sent to be saved.
    unwritten: Option<u64>,
    /// When a half was last pressed.
    pressed: u64,
    save_failed: bool,
}

impl ChessClock {
    fn new(time: Box<dyn Moments>) -> Self {
        Self {
            time,
            tools: Tools::open().ok(),
            settings: Settings::default(),
            record: None,
            games: Vec::new(),
            waiting: 3,
            page: Page::Home,
            behind: Vec::new(),
            stopped: Stopped::ByHand,
            tab: Tab::default(),
            games_page: 0,
            pages: 1,
            draft: None,
            entry: TextEntry::new(),
            naming: None,
            correction: 60_000,
            removed: None,
            removed_clock: None,
            face: None,
            other_face: None,
            grid: None,
            picture: None,
            sideways: None,
            wakes: Vec::new(),
            asked_awake: None,
            awake_refused: None,
            written: 0,
            unwritten: None,
            pressed: 0,
            save_failed: false,
        }
    }

    // Going from page to page.

    fn go(&mut self, page: Page) {
        self.behind.push(self.page);
        self.page = page;
    }

    fn back(&mut self) {
        self.page = self.behind.pop().unwrap_or(Page::Home);
        self.draft = self.draft.take().filter(|_| self.page == Page::Edit);
    }

    /// Goes to a page with only the first page behind it.
    fn go_from_home(&mut self, page: Page) {
        self.page = page;
        self.behind = if page == Page::Home {
            Vec::new()
        } else {
            vec![Page::Home]
        };
    }

    // Writing things down.

    /// Notes that the game is to be written down as it stands at `now`.
    fn write_game(&mut self, now: u64) {
        self.unwritten = Some(now);
        if let Some(record) = &mut self.record {
            // A flag that no longer stands has settled nothing.
            if record.by_flag && record.game.fell().is_none() {
                record.outcome = Outcome::None;
                record.by_flag = false;
            }
        }
    }

    /// Writes the game down if it has changed. It goes after the drawing,
    /// so that the paper answers a press first.
    fn flush(&mut self, context: &mut Context) {
        let Some(now) = self.unwritten.take() else {
            return;
        };
        self.written = now;
        if let Some(bytes) = keep::write_game(self.record.as_ref(), now) {
            context.store().save(keep::GAME, bytes);
        }
    }

    fn write_games(&self, context: &mut Context) {
        if let Some(bytes) = keep::write_games(&self.games) {
            context.store().save(keep::GAMES, bytes);
        }
    }

    fn write_settings(&self, context: &mut Context) {
        if let Some(bytes) = keep::write_settings(&self.settings) {
            context.store().save(keep::SETTINGS, bytes);
        }
    }

    fn stamp(&mut self) {
        let when = self.time.wall().map(|now| now.unix_millis);
        if let Some(record) = &mut self.record {
            record.when = when.or(record.when);
        }
    }

    // The clock.

    fn clocks(&self, group: Group) -> Vec<Clock> {
        match group {
            Group::Chess => presets::chess(),
            Group::Go => presets::go(),
            Group::Own => self.settings.own.clone(),
        }
    }

    const fn place_of(group: Group) -> usize {
        match group {
            Group::Chess => 0,
            Group::Go => 1,
            Group::Own => 2,
        }
    }

    fn chosen(&self) -> Option<Clock> {
        let group = self.settings.group;
        let clocks = self.clocks(group);
        let at = self.settings.chosen[Self::place_of(group)];
        clocks.get(at).or(clocks.first()).cloned()
    }

    /// Puts a clock on the board, ready for the first press.
    fn set_up(&mut self, context: &mut Context, clock: Clock, now: u64) {
        self.file_away(context);
        self.record = Some(Record {
            game: Game::new(clock.control.clone(), clock.first, self.settings.freeze),
            clock,
            names: self.settings.names.clone(),
            outcome: Outcome::None,
            by_flag: false,
            when: None,
            running: false,
        });
        self.stamp();
        self.write_game(now);
        self.go_from_home(Page::Board);
        self.asked_awake = None;
    }

    /// Moves the game on the clock to the games that are over. One in which
    /// nothing has happened is let go.
    fn file_away(&mut self, context: &mut Context) {
        let Some(record) = self.record.take() else {
            return;
        };
        if !record.game.turns().is_empty() || record.game.fell().is_some() {
            self.games.insert(0, record);
            self.games.truncate(MOST_GAMES);
            self.write_games(context);
        }
    }

    fn running(&self) -> bool {
        self.record
            .as_ref()
            .is_some_and(|record| record.game.running())
    }

    fn halt(&mut self, now: u64, why: Stopped) {
        let was = self
            .record
            .as_mut()
            .is_some_and(|record| record.game.stop(now));
        if was {
            self.stopped = why;
            self.stamp();
            self.fallen();
            self.write_game(now);
        }
    }

    /// Notes a win on time, where the flag settled the game.
    fn fallen(&mut self) {
        if let Some(record) = &mut self.record {
            if let (true, Some(player), Outcome::None) =
                (record.game.over(), record.game.fell(), record.outcome)
            {
                record.outcome = Outcome::Won(player.other());
                record.by_flag = true;
            }
        }
    }

    /// The player whose half this is.
    const fn player_at(&self, place: usize) -> Player {
        if (place == 0) == self.settings.white_second {
            Player::Black
        } else {
            Player::White
        }
    }

    fn press(&mut self, player: Player, now: u64) {
        let Some(record) = &mut self.record else {
            return;
        };
        match record.game.tap(player, now) {
            Tapped::Nothing => {}
            Tapped::Started | Tapped::Passed => {
                self.pressed = now;
                self.stamp();
                self.write_game(now);
            }
            Tapped::Fell => {
                self.fallen();
                self.stamp();
                self.write_game(now);
            }
        }
    }

    /// The button between the halves.
    fn button(&mut self, context: &mut Context, now: u64) {
        let Some(record) = &mut self.record else {
            return;
        };
        if !record.game.started() {
            // Either half starts the clock. The button only shows its place.
        } else if record.game.running() {
            self.halt(now, Stopped::ByHand);
        } else if record.game.over() {
            self.go(Page::Result(None));
        } else {
            record.game.go_on(now);
            self.stay_awake(context, now);
            self.write_game(now);
        }
    }

    fn stay_awake(&mut self, context: &mut Context, now: u64) {
        // The owner has said no, and the runtime will not ask them again
        // until the app is opened again.
        if self.awake_refused == Some(DenyReason::PolicyRejected) {
            return;
        }
        self.asked_awake = Some(now);
        context.device().keep_awake(AWAKE);
    }

    /// Sees that something will wake the app when the figures next change.
    ///
    /// A sleep is a whole number of seconds long. Each one ends a little
    /// late, and a line of them one after another would fall behind by all
    /// of those together. Three are kept going instead, a second apart, so
    /// that each is three seconds long and there is a third of the loss.
    fn arrange_wakes(&mut self, context: &mut Context, now: u64) {
        let Some(record) = self.record.as_ref().filter(|record| record.game.running()) else {
            return;
        };
        let game = &record.game;
        let left = game.left(game.turn(), now);
        let wanted: Vec<u64> = if self.seldom(left.time, left.delay) {
            let step = self.settings.pace.step();
            let to_change = (left.time - 1) % step + 1;
            vec![to_change.clamp(1_000, WRITTEN).div_ceil(1_000)]
        } else {
            vec![1, 2, 3]
        };
        for seconds in wanted {
            let due = now + seconds * 1_000;
            if self.wakes.iter().any(|(_, at)| at.abs_diff(due) < 500) {
                continue;
            }
            let Ok(seconds) = u32::try_from(seconds) else {
                continue;
            };
            if let Some(task) = context.spawn(Task::Sleep { seconds }) {
                self.wakes.push((task, due));
            }
        }
    }

    const fn seldom(&self, time: u64, delay: u64) -> bool {
        time > PLENTY && delay == 0 && self.settings.pace.step() > 1_000
    }

    /// Everything that follows from the time having moved on.
    fn keep_time(&mut self, context: &mut Context, now: u64) {
        let fell = self
            .record
            .as_mut()
            .is_some_and(|record| record.game.look(now));
        if fell {
            self.fallen();
            self.stamp();
            self.write_game(now);
        }
        if self.running() {
            if now.saturating_sub(self.written) >= WRITTEN {
                self.write_game(now);
            }
            if self
                .asked_awake
                .is_none_or(|asked| asked + AWAKE_AGAIN <= now)
            {
                self.stay_awake(context, now);
            }
        }
        self.arrange_wakes(context, now);
    }

    // What the halves show.

    /// The time on a half, in milliseconds, rounded the way it is shown.
    fn shown(&self, game: &Game, player: Player, now: u64) -> u64 {
        let left = game.left(player, now);
        if !(game.running() && player == game.turn() && self.seldom(left.time, left.delay)) {
            return left.time;
        }
        // Held at the last whole step, and never above where the turn began.
        let step = self.settings.pace.step();
        let began = game.control().left(game.hand(player), 0).time;
        left.time.div_ceil(step).saturating_mul(step).min(began)
    }

    fn look(&self, place: usize, now: u64) -> Option<Look> {
        let record = self.record.as_ref()?;
        let game = &record.game;
        let player = self.player_at(place);
        let left = game.left(player, now);
        let mine = player == game.turn();
        let state = if !game.started() {
            State::Ready
        } else if game.running() {
            if mine {
                State::Running
            } else {
                State::Waiting
            }
        } else {
            State::Stopped(mine)
        };
        let shown = self.shown(game, player, now);
        let still = matches!(state, State::Stopped(_)) && !left.flagged && left.time < TENTHS;
        let (time, tenths) = if still {
            let tenths = left.time.div_ceil(100);
            (
                presets::figures(tenths / 10 * 1_000),
                char::from_digit(u32::try_from(tenths % 10).unwrap_or(0), 10),
            )
        } else {
            (presets::figures(shown), None)
        };
        // The long hand moves by the width of itself in about ten seconds.
        let hands = if left.flagged {
            0
        } else {
            shown.div_ceil(5_000).max(1) * 5_000
        };
        let warned = self.settings.warn > 0
            && game.started()
            && !left.flagged
            && (left.overtime.is_some() && Self::last_of(game.control().method, left)
                || left.overtime.is_none()
                    && left.time <= self.settings.warn
                    && !Self::has_overtime(game.control().method));
        Some(Look {
            state,
            fallen: left.flagged,
            time,
            tenths,
            hands,
            name: kobo_sdk::drawable(record.name(player)).into_owned(),
            white: player == Player::White,
            note: self.note(game, player, left, state),
            warned,
            whole: self.settings.whole,
        })
    }

    const fn has_overtime(method: Method) -> bool {
        matches!(method, Method::Byoyomi { .. } | Method::Canadian { .. })
    }

    /// The end is near in overtime when the last period is running.
    const fn last_of(method: Method, left: timing::Left) -> bool {
        match (method, left.overtime) {
            (Method::Byoyomi { .. }, Some(over)) => over.count == 1,
            (Method::Canadian { .. }, Some(over)) => over.left < 60_000,
            _ => false,
        }
    }

    fn note(&self, game: &Game, player: Player, left: timing::Left, state: State) -> String {
        if left.flagged {
            return "Out of time".to_owned();
        }
        if state == State::Ready {
            return if player == game.first() {
                "First to move".to_owned()
            } else {
                "Tap to start".to_owned()
            };
        }
        if left.delay > 0 && state != State::Waiting {
            return format!("Waits {}", left.delay.div_ceil(1_000));
        }
        if let Some(over) = left.overtime {
            return match game.control().method {
                Method::Byoyomi { .. } if over.count == 1 => "Last period".to_owned(),
                Method::Byoyomi { .. } => format!("{} periods", over.count),
                _ => presets::count(u64::from(over.count), "stone"),
            };
        }
        if !self.settings.moves {
            return String::new();
        }
        let moves = game.moves(player);
        match game.control().next_stage(game.hand(player)) {
            Some(all) => format!("{moves} of {all} moves"),
            None if moves == 0 => String::new(),
            None => presets::count(u64::from(moves), "move"),
        }
    }

    /// Draws the clock in the room it has, with so much bare paper over and
    /// under it, and hands it over if it changed.
    fn draw_face(
        &mut self,
        context: &mut Context,
        size: (i32, i32),
        unit: f32,
        (over, under): (i32, i32),
        now: u64,
    ) {
        let (layout, kind) = (self.settings.layout, self.settings.kind);
        let fits = |face: &Option<Face>| {
            face.as_ref()
                .is_some_and(|face| face.matches(layout, kind, size))
        };
        if !fits(&self.face) {
            std::mem::swap(&mut self.face, &mut self.other_face);
            if !fits(&self.face) {
                self.face = Some(Face::new(layout, kind, size, unit));
            }
            self.picture = None;
        }
        let (Some(first), Some(second)) = (self.look(0, now), self.look(1, now)) else {
            return;
        };
        let button = self
            .record
            .as_ref()
            .map_or(Button::None, |record| match &record.game {
                // Shown before the start, so that both players have seen where
                // a running clock is stopped. While it runs there is nothing
                // on the panel but the two halves.
                game if !game.started() => Button::Pause,
                game if game.running() => Button::None,
                game if game.over() => Button::Done,
                _ => Button::GoOn,
            });
        let (Some(face), Some(tools)) = (&mut self.face, &self.tools) else {
            return;
        };
        if face.show(tools, [first, second], button) || self.picture.is_none() {
            let (width, height) = face.size();
            let bare = |rows: i32| usize::try_from(width * rows).unwrap_or(0);
            let drawn = bare(over) + face.pixels().len();
            let mut pixels = Vec::with_capacity(drawn + bare(under));
            pixels.resize(bare(over), ink::PAPER);
            pixels.extend_from_slice(face.pixels());
            pixels.resize(drawn + bare(under), ink::PAPER);
            let height = over + height + under;
            if let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) {
                self.picture = context.put_picture(screens::FACE, width, height, pixels);
            }
        }
    }

    fn show(&mut self, context: &mut Context, now: u64) {
        if self.waiting > 0 {
            return;
        }
        let sideways = self.page == Page::Board && self.settings.layout.sideways();
        if self.sideways != Some(sideways) {
            self.sideways = Some(sideways);
            context.set_orientation(if sideways {
                Orientation::Landscape
            } else {
                Orientation::Portrait
            });
        }
        // Asked while the clock still stands. The first time, the runtime puts
        // a question to the owner, and nobody's time should run under it.
        if self.page == Page::Board && self.asked_awake.is_none() {
            self.stay_awake(context, now);
        }
        let screen = self.screen(context, now);
        context.set_screen(screen);
        self.flush(context);
    }

    /// A tap that belongs to the clock itself. Says whether it was one.
    fn on_board(&mut self, context: &mut Context, action: ActionId, now: u64) -> bool {
        for (place, name) in screens::SIDES.into_iter().enumerate() {
            if action == action_id(name) {
                self.press(self.player_at(place), now);
                return true;
            }
        }
        if action == action_id("button") {
            self.button(context, now);
        } else if action == action_id("more") {
            self.halt(now, Stopped::ByHand);
            self.go(Page::Menu);
        } else if action == ActionId::BACK {
            if self.running() {
                // The way out stops the clock first. Nobody leaves a running
                // game by brushing the edge of the reader.
                self.halt(now, Stopped::ByHand);
            } else {
                self.go_from_home(Page::Home);
            }
        } else {
            return false;
        }
        true
    }

    fn typed(&mut self, context: &mut Context, text: &str) {
        let name = keep::short_name(text);
        match self.naming.take() {
            Some(Naming::Player(player)) => {
                self.settings.names[player.index()].clone_from(&name);
                self.write_settings(context);
                if let Some(record) = &mut self.record {
                    record.names[player.index()] = name;
                    let now = self.time.ticks();
                    self.write_game(now);
                }
            }
            Some(Naming::Clock) => {
                if let Some(draft) = &mut self.draft {
                    if !name.is_empty() {
                        draft.clock.name = name;
                    }
                }
            }
            None => {}
        }
    }
}

impl KoboApp for ChessClock {
    fn on_start(&mut self, context: &mut Context) {
        for key in [keep::SETTINGS, keep::GAME, keep::GAMES] {
            context.store().load(key);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let bytes = match result {
            StoreResult::Loaded { value, .. } => value,
            _ => None,
        };
        let bytes = bytes.as_deref();
        match key {
            keep::SETTINGS => self.settings = keep::read_settings(bytes),
            keep::GAMES => self.games = keep::read_games(bytes),
            keep::GAME => self.record = keep::read_game(bytes),
            _ => return,
        }
        self.waiting = self.waiting.saturating_sub(1);
        if self.waiting > 0 {
            return;
        }
        if let Some(record) = &mut self.record {
            // It was running when the app stopped without a word. It comes
            // back standing at the last time that was written.
            if record.running {
                record.running = false;
                self.stopped = Stopped::Closed;
            }
            self.fallen();
            self.go_from_home(Page::Board);
        }
        let now = self.time.ticks();
        self.show(context, now);
    }

    fn on_save(&mut self, context: &mut Context, _key: &str, result: StoreResult) {
        let failed = !matches!(result, StoreResult::Saved { .. });
        if failed != self.save_failed {
            self.save_failed = failed;
            let now = self.time.ticks();
            self.show(context, now);
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        // Before anything else: this is the moment a press is charged at.
        let now = self.time.ticks();
        if self.waiting > 0 {
            return;
        }
        if self.page == Page::Board {
            self.on_board(context, action, now);
        } else if let Some(typing) = self.entry.handle(action) {
            match typing {
                Typing::Submitted(text) => self.typed(context, &text),
                Typing::Cancelled => self.naming = None,
                _ => {}
            }
        } else {
            self.act(context, action, now);
        }
        self.keep_time(context, now);
        self.show(context, now);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        let now = self.time.ticks();
        if self.waiting > 0 {
            return;
        }
        if self.page == Page::Board {
            // The runtime says which way a button turns pages and not which
            // edge it is on, so either one is a press by whoever is to move.
            let turn = self
                .record
                .as_ref()
                .filter(|record| record.game.running() || !record.game.started())
                .map(|record| record.game.turn());
            let Some(player) = turn.filter(|_| self.settings.buttons) else {
                return;
            };
            self.press(player, now);
            self.keep_time(context, now);
        } else if self.page == Page::Games {
            self.turn_page(forward);
        } else {
            return;
        }
        self.show(context, now);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, _outcome: TaskOutcome) {
        let now = self.time.ticks();
        self.wakes.retain(|(known, _)| *known != task);
        let was = self.running();
        self.keep_time(context, now);
        let settling = self.running() && now < self.pressed + SETTLES;
        if settling {
            // What was due to be drawn is drawn a second later.
            if let Some(task) = context.spawn(Task::Sleep { seconds: 1 }) {
                self.wakes.push((task, now + 1_000));
            }
        } else if was && self.page == Page::Board {
            self.show(context, now);
        }
        self.flush(context);
    }

    fn on_device_result(
        &mut self,
        context: &mut Context,
        request: DeviceRequest,
        result: DeviceResult,
    ) {
        if let DeviceRequest::KeepAwake { .. } = request {
            let refused = match result {
                DeviceResult::Denied(reason) => Some(reason),
                _ => None,
            };
            if refused != self.awake_refused {
                self.awake_refused = refused;
                let now = self.time.ticks();
                self.show(context, now);
            }
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        let now = self.time.ticks();
        self.halt(now, Stopped::Left);
        self.flush(context);
    }

    fn on_suspend(&mut self, context: &mut Context) {
        let now = self.time.ticks();
        self.halt(now, Stopped::Slept);
        // Nothing that was going to wake the app outlives a sleep.
        self.wakes.clear();
        // What the clock will say is drawn before the reader sleeps, because
        // that is what will be on the paper until it wakes.
        self.show(context, now);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        let now = self.time.ticks();
        // Another app may have needed the memory the pictures were in.
        self.picture = None;
        self.grid = None;
        self.show(context, now);
    }

    fn on_resume(&mut self, context: &mut Context) {
        let now = self.time.ticks();
        self.show(context, now);
    }

    fn on_exit(&mut self, context: &mut Context) {
        let now = self.time.ticks();
        self.halt(now, Stopped::Closed);
        self.flush(context);
    }
}

fn main() -> ExitCode {
    let time = ReaderTime {
        started: Instant::now(),
        wall: SystemClock::reader(),
    };
    match kobo_sdk::run(APP, ChessClock::new(Box::new(time))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-chessclock: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod time_tests;

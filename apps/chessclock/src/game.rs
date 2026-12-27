//! One game on the clock, kept as what happened in it.
//!
//! The game is the list of its presses, each with the time its turn took.
//! Everything else is worked out from that list, so taking back a press is
//! taking it off the list, and a saved game cannot disagree with itself.

use crate::timing::{Control, Hand, Left, Method, Player};

/// The longest correction one step may make to a clock, a day, so a damaged
/// record cannot overflow the sums.
const MOST: u64 = 24 * 3_600_000;
/// The longest turn a record may hold.
pub const LONGEST_TURN: u64 = 7 * 24 * 3_600_000;
/// More presses than any game has. A record past it is damaged.
pub const MOST_EVENTS: usize = 4_000;

/// A turn cannot be ended sooner than this after it began. Nobody answers a
/// move in less, and two hands that come down together are one press: the
/// first ends a turn, and the second must not end the one that follows.
pub const TOO_SOON: u64 = 150;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// The player to move ended a turn that had lasted this long.
    Press(u64),
    /// An arbiter gave or took time while the clock was stopped.
    Adjust(Player, i64),
}

/// What became of a tap on the clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tapped {
    /// The first turn began.
    Started,
    /// The turn passed to the other player.
    Passed,
    /// The time had run out before the tap, so the flag fell instead.
    Fell,
    /// It was not this player's turn, or the clock is stopped.
    Nothing,
}

#[derive(Clone, Debug)]
pub struct Game {
    control: Control,
    first: Player,
    events: Vec<Event>,
    /// Whether a fallen flag stops the clock.
    freeze: bool,
    /// What each player had when the present turn began.
    hands: [Hand; 2],
    turn: Player,
    started: bool,
    /// How much of the present turn passed before the clock last started.
    spent: u64,
    /// When the clock last started, or nothing while it is stopped.
    since: Option<u64>,
    /// Whose flag fell first.
    fell: Option<Player>,
}

impl Game {
    pub fn new(control: Control, first: Player, freeze: bool) -> Self {
        let hands = Player::BOTH.map(|player| control.hand(player));
        Self {
            control,
            first,
            events: Vec::new(),
            freeze,
            hands,
            turn: first,
            started: false,
            spent: 0,
            since: None,
            fell: None,
        }
    }

    /// A game from its record, stopped. `None` when the record holds more
    /// than a game can.
    pub fn restored(
        control: Control,
        first: Player,
        freeze: bool,
        events: Vec<Event>,
        started: bool,
        spent: u64,
    ) -> Option<Self> {
        let sound = |event: &Event| match event {
            Event::Press(spent) => *spent <= LONGEST_TURN,
            Event::Adjust(_, by) => by.unsigned_abs() <= MOST,
        };
        if events.len() > MOST_EVENTS || spent > LONGEST_TURN || !events.iter().all(sound) {
            return None;
        }
        let mut game = Self::new(control, first, freeze);
        game.events = events;
        game.started = started || !game.events.is_empty();
        game.spent = spent;
        game.replay();
        Some(game)
    }

    /// Works the game out again from the start.
    fn replay(&mut self) {
        self.hands = Player::BOTH.map(|player| self.control.hand(player));
        self.turn = self.first;
        self.fell = None;
        for at in 0..self.events.len() {
            self.apply(self.events[at]);
        }
        self.settle();
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Press(spent) => {
                let mover = self.turn;
                let before = self.hands[mover.index()];
                if self.control.left(before, spent).flagged {
                    self.fell.get_or_insert(mover);
                }
                self.hands[mover.index()] = self.control.after_move(before, spent);
                if self.control.method == Method::Hourglass {
                    // Only what was on the glass can run through it.
                    let ran = spent.min(before.main);
                    self.hands[mover.other().index()].main += ran;
                }
                self.turn = mover.other();
            }
            Event::Adjust(player, by) => {
                let hand = &mut self.hands[player.index()];
                hand.main = hand.main.saturating_add_signed(by);
                if by > 0 && hand.flagged {
                    hand.flagged = false;
                    // Periods that ran out do not come back with a minute.
                    if self.fell == Some(player) {
                        self.fell = None;
                    }
                }
            }
        }
    }

    /// Holds a turn that ran past its end to its end, when that is agreed.
    fn settle(&mut self) {
        let limit = self.control.limit(self.hands[self.turn.index()]);
        if self.started && self.spent >= limit {
            self.fell.get_or_insert(self.turn);
            if self.freeze {
                self.spent = limit;
                self.since = None;
            }
        }
    }

    pub const fn control(&self) -> &Control {
        &self.control
    }

    pub const fn first(&self) -> Player {
        self.first
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub const fn turn(&self) -> Player {
        self.turn
    }

    pub const fn started(&self) -> bool {
        self.started
    }

    pub const fn running(&self) -> bool {
        self.since.is_some()
    }

    pub const fn freezes(&self) -> bool {
        self.freeze
    }

    /// Changes whether a fallen flag stops the clock.
    pub fn set_freeze(&mut self, freeze: bool) {
        self.freeze = freeze;
        self.settle();
    }

    pub const fn fell(&self) -> Option<Player> {
        self.fell
    }

    /// Whether the clock is held by a fallen flag.
    pub const fn over(&self) -> bool {
        self.freeze && self.fell.is_some()
    }

    pub fn moves(&self, player: Player) -> u32 {
        self.hands[player.index()].moves
    }

    pub fn hand(&self, player: Player) -> Hand {
        self.hands[player.index()]
    }

    /// How long the present turn has lasted at `now`.
    pub fn spent(&self, now: u64) -> u64 {
        self.spent + self.since.map_or(0, |since| now.saturating_sub(since))
    }

    /// What `player` has at `now`.
    pub fn left(&self, player: Player, now: u64) -> Left {
        let spent = self.spent(now);
        let hand = self.hands[player.index()];
        if player == self.turn {
            return self.control.left(hand, spent);
        }
        let mut left = self.control.left(hand, 0);
        if self.control.method == Method::Hourglass {
            left.time += spent.min(self.hands[self.turn.index()].main);
        }
        // Not this player's turn, so no delay is running.
        left.delay = 0;
        left
    }

    /// Lets the flag fall if the time has run out. Says whether it fell now.
    pub fn look(&mut self, now: u64) -> bool {
        let before = self.fell;
        if self.running() {
            let spent = self.spent(now);
            let limit = self.control.limit(self.hands[self.turn.index()]);
            if spent >= limit {
                self.fell.get_or_insert(self.turn);
                if self.freeze {
                    self.spent = limit;
                    self.since = None;
                }
            }
        }
        before.is_none() && self.fell.is_some()
    }

    /// `player` tapped their side at `now`.
    ///
    /// Before the first move either side starts the clock of the player who
    /// moves first, because there is only one right answer.
    pub fn tap(&mut self, player: Player, now: u64) -> Tapped {
        if !self.started {
            self.started = true;
            self.since = Some(now);
            return Tapped::Started;
        }
        if self.since.is_none() || player != self.turn || self.spent(now) < TOO_SOON {
            return Tapped::Nothing;
        }
        self.look(now);
        if self.over() {
            return Tapped::Fell;
        }
        if self.events.len() >= MOST_EVENTS {
            return Tapped::Nothing;
        }
        let event = Event::Press(self.spent(now));
        self.events.push(event);
        self.apply(event);
        self.spent = 0;
        self.since = Some(now);
        Tapped::Passed
    }

    /// Stops the clock at `now`. Says whether it was running.
    pub fn stop(&mut self, now: u64) -> bool {
        // Asked before the flag is looked at: a flag that falls at this very
        // moment stops the clock too, and that has to be noted like any stop.
        let was = self.since.is_some();
        self.look(now);
        self.spent = self.spent(now);
        self.since = None;
        was
    }

    /// Starts the clock again for the player whose turn it was.
    pub fn go_on(&mut self, now: u64) {
        if self.started && !self.over() && self.since.is_none() {
            self.since = Some(now);
        }
    }

    fn last_press(&self) -> Option<usize> {
        self.events
            .iter()
            .rposition(|event| matches!(event, Event::Press(_)))
    }

    /// Whoever made the last press.
    pub fn pressed_last(&self) -> Option<Player> {
        self.last_press().map(|_| self.turn.other())
    }

    /// Takes back the last press as though it had not been made: the turn
    /// goes on, and the time since is counted as part of it. Only while the
    /// clock is stopped.
    pub fn undo_press(&mut self) -> bool {
        self.take_back(true)
    }

    /// Goes back to the start of the last finished turn, both clocks with
    /// it. For a move the two agree to take back.
    pub fn back_one_move(&mut self) -> bool {
        self.take_back(false)
    }

    fn take_back(&mut self, keep_time: bool) -> bool {
        let Some(at) = self.last_press().filter(|_| self.since.is_none()) else {
            return false;
        };
        let Event::Press(spent) = self.events.remove(at) else {
            return false;
        };
        self.spent = if keep_time { spent + self.spent } else { 0 };
        self.replay();
        true
    }

    /// Whether [`Self::adjust`] would do anything.
    pub fn can_adjust(&self, player: Player, by: i64) -> bool {
        let mut next = self.clone();
        next.adjust(player, by)
    }

    /// Gives a player time or takes it, while the clock is stopped.
    ///
    /// Refused when it would take more than there is: an arbiter ends a game
    /// by its result and not by a correction.
    pub fn adjust(&mut self, player: Player, by: i64) -> bool {
        if self.since.is_some() || by.unsigned_abs() > MOST || self.events.len() >= MOST_EVENTS {
            return false;
        }
        if by < 0 {
            let hand = self.hands[player.index()];
            let left = self.left(player, 0);
            if left.overtime.is_some()
                || left.flagged
                || left.time <= by.unsigned_abs()
                || hand.main <= by.unsigned_abs()
            {
                return false;
            }
        }
        self.events.push(Event::Adjust(player, by));
        // Corrections made one after another are one line of the record.
        if let [.., Event::Adjust(a, x), Event::Adjust(b, y)] = self.events[..] {
            if a == b && (x + y).unsigned_abs() <= MOST {
                self.events.pop();
                self.events.pop();
                if x + y != 0 {
                    self.events.push(Event::Adjust(a, x + y));
                }
            }
        }
        self.replay();
        true
    }

    /// Every turn with the unfinished one after them, when it has begun.
    pub fn turns_so_far(&self, now: u64) -> Vec<(Player, u64)> {
        let mut turns = self.turns();
        let spent = self.spent(now);
        if spent > 0 {
            turns.push((self.turn, spent));
        }
        turns
    }

    /// How long each finished turn took, in the order they were played.
    pub fn turns(&self) -> Vec<(Player, u64)> {
        let mut mover = self.first;
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Press(spent) => {
                    let turn = (mover, *spent);
                    mover = mover.other();
                    Some(turn)
                }
                Event::Adjust(..) => None,
            })
            .collect()
    }
}

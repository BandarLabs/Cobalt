//! The rules of time, with no clock in them.
//!
//! Nothing here counts seconds. A turn is a number of milliseconds that has
//! passed since it began, and what a player has left is worked out from that
//! number and from what they had when the turn began. The same sum is done
//! for every figure drawn and for the press that ends the turn, so what is
//! shown and what is kept cannot come apart, however late or often a figure
//! is drawn.

/// One of the two people playing. In Go, Black has the first turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Player {
    White,
    Black,
}

impl Player {
    pub const BOTH: [Self; 2] = [Self::White, Self::Black];

    pub const fn index(self) -> usize {
        match self {
            Self::White => 0,
            Self::Black => 1,
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Self::White => Self::Black,
            Self::Black => Self::White,
        }
    }

    pub const fn word(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Black => "Black",
        }
    }
}

/// What is given for a move, or what follows the main time. All times are in
/// milliseconds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    /// Added before every move, the first one included, and kept if it is
    /// not used. Zero is sudden death.
    Increment(u64),
    /// The main time waits this long at the start of every move.
    Delay(u64),
    /// The same allowance as a delay, shown inside the main time: what was
    /// used of it is given back after the move, and never more.
    Bronstein(u64),
    /// The time one player uses is given to the other.
    Hourglass,
    /// After the main time, a number of periods. One that is not used up is
    /// whole again for the next move. One that runs out is gone.
    Byoyomi { periods: u32, period: u64 },
    /// After the main time, a number of stones to play in one stretch of
    /// time. When they are played there is a new stretch.
    Canadian { stones: u32, time: u64 },
}

/// Time added once a player has made a number of moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stage {
    pub after: u32,
    pub add: u64,
}

/// Everything that is agreed before a game.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Control {
    /// The main time of White and of Black.
    pub time: [u64; 2],
    pub method: Method,
    pub stages: Vec<Stage>,
}

/// Where a player stands once the main time has run out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Overtime {
    /// What is left of this period, or of this stretch of stones.
    pub left: u64,
    /// The periods left with this one, or the stones still to play in it.
    pub count: u32,
}

/// What a player has at the start of a turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hand {
    pub main: u64,
    pub overtime: Option<Overtime>,
    pub moves: u32,
    /// All the time this player has thought, the finished turns only.
    pub used: u64,
    pub flagged: bool,
}

/// What a player has at some moment inside a turn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Left {
    /// The time on the clock face: the main time, or the overtime once the
    /// main time has gone.
    pub time: u64,
    pub overtime: Option<Overtime>,
    /// What is left of a delay before the main time starts to move.
    pub delay: u64,
    pub flagged: bool,
}

impl Method {
    /// The whole overtime a player starts with.
    const fn overtime(self) -> Option<Overtime> {
        match self {
            Self::Byoyomi { periods, period } => Some(Overtime {
                left: period,
                count: periods,
            }),
            Self::Canadian { stones, time } => Some(Overtime {
                left: time,
                count: stones,
            }),
            _ => None,
        }
    }
}

impl Control {
    /// What `player` has before the first move.
    ///
    /// An increment is given before each move and not after it, so the first
    /// move has one too. A Bronstein delay is put on the clock the same way.
    /// Without that a player with two seconds left and a delay of five would
    /// lose after two, which the delay is there to prevent.
    pub fn hand(&self, player: Player) -> Hand {
        let given = match self.method {
            Method::Increment(bonus) | Method::Bronstein(bonus) => bonus,
            _ => 0,
        };
        Hand {
            main: self.time[player.index()] + given,
            overtime: None,
            moves: 0,
            used: 0,
            flagged: false,
        }
    }

    /// How long a turn that starts with `hand` can last before the flag
    /// falls.
    pub fn limit(&self, hand: Hand) -> u64 {
        if hand.flagged {
            return 0;
        }
        let overtime = hand.overtime.or(self.method.overtime());
        hand.main
            + match (self.method, overtime) {
                (Method::Delay(delay), _) => delay,
                (Method::Byoyomi { period, .. }, Some(over)) => u64::from(over.count) * period,
                (Method::Canadian { .. }, Some(over)) => over.left,
                _ => 0,
            }
    }

    /// What is left of `hand` once `spent` of the turn has passed.
    pub fn left(&self, hand: Hand, spent: u64) -> Left {
        let limit = self.limit(hand);
        if spent >= limit {
            return Left {
                time: 0,
                overtime: self
                    .method
                    .overtime()
                    .map(|_| Overtime { left: 0, count: 0 }),
                delay: 0,
                flagged: true,
            };
        }
        let mut delay = 0;
        let mut charged = spent;
        if let Method::Delay(waits) = self.method {
            charged = spent.saturating_sub(waits);
            delay = waits.saturating_sub(spent);
        }
        if charged < hand.main {
            return Left {
                time: hand.main - charged,
                overtime: None,
                delay,
                flagged: false,
            };
        }
        let past = charged - hand.main;
        let Some(over) = hand.overtime.or(self.method.overtime()) else {
            // The main time has gone and the delay has not.
            return Left {
                time: 0,
                overtime: None,
                delay,
                flagged: false,
            };
        };
        let over = match self.method {
            Method::Byoyomi { period, .. } if period > 0 => Overtime {
                left: period - past % period,
                count: over
                    .count
                    .saturating_sub(u32::try_from(past / period).unwrap_or(u32::MAX)),
            },
            _ => Overtime {
                left: over.left.saturating_sub(past),
                count: over.count,
            },
        };
        Left {
            time: over.left,
            overtime: Some(over),
            delay,
            flagged: false,
        }
    }

    /// What `hand` is once a turn of `spent` has been finished with a move.
    ///
    /// A flag that has fallen stays down. Such a player may go on, when the
    /// two have agreed to play on, and is given nothing more.
    pub fn after_move(&self, hand: Hand, spent: u64) -> Hand {
        let left = self.left(hand, spent);
        let mut next = Hand {
            moves: hand.moves + 1,
            used: hand.used + spent,
            ..hand
        };
        if left.flagged {
            next.main = 0;
            next.overtime = left.overtime;
            next.flagged = true;
            return next;
        }
        next.main = hand.main.saturating_sub(spent);
        match self.method {
            Method::Increment(bonus) => next.main += bonus,
            Method::Bronstein(delay) => next.main += spent.min(delay),
            Method::Delay(delay) => {
                next.main = hand.main.saturating_sub(spent.saturating_sub(delay));
            }
            Method::Hourglass => {}
            Method::Byoyomi { period, .. } => {
                next.overtime = left.overtime.map(|over| Overtime {
                    left: period,
                    ..over
                });
            }
            Method::Canadian { stones, time } => {
                next.overtime = left.overtime.map(|over| {
                    if over.count > 1 {
                        Overtime {
                            count: over.count - 1,
                            ..over
                        }
                    } else {
                        Overtime {
                            left: time,
                            count: stones,
                        }
                    }
                });
            }
        }
        // A player who still had main time keeps an overtime that an arbiter
        // put them back from.
        if next.overtime.is_none() {
            next.overtime = hand.overtime;
        }
        for stage in &self.stages {
            if stage.after == next.moves {
                next.main += stage.add;
            }
        }
        next
    }

    /// The move this player has to reach for the next time to be added.
    pub fn next_stage(&self, hand: Hand) -> Option<u32> {
        self.stages
            .iter()
            .map(|stage| stage.after)
            .filter(|after| *after > hand.moves)
            .min()
    }
}

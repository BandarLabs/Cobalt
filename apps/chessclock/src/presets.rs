//! The clocks that come with the app, and how any clock is put into words.

use crate::timing::{Control, Method, Player, Stage};

const SECOND: u64 = 1_000;
const MINUTE: u64 = 60 * SECOND;

/// A clock with a name, to be chosen from the first page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clock {
    pub name: String,
    pub control: Control,
    /// Who has the first move: White at chess, Black at Go.
    pub first: Player,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Group {
    #[default]
    Chess,
    Go,
    Own,
}

fn clock(name: &str, minutes: u64, method: Method, stages: &[(u32, u64)]) -> Clock {
    Clock {
        name: name.to_owned(),
        control: Control {
            time: [minutes * MINUTE; 2],
            method,
            stages: stages
                .iter()
                .map(|&(after, minutes)| Stage {
                    after,
                    add: minutes * MINUTE,
                })
                .collect(),
        },
        first: Player::White,
    }
}

const fn plus(seconds: u64) -> Method {
    Method::Increment(seconds * SECOND)
}

/// The chess clocks, nine of them, quickest first.
pub fn chess() -> Vec<Clock> {
    vec![
        clock("Bullet", 1, plus(0), &[]),
        clock("Bullet", 2, plus(1), &[]),
        clock("Blitz", 3, plus(2), &[]),
        clock("Blitz", 5, plus(0), &[]),
        clock("Rapid", 10, plus(5), &[]),
        clock("Rapid", 15, plus(10), &[]),
        clock("Club", 60, plus(15), &[]),
        clock("Classical", 90, plus(30), &[]),
        clock("Two stages", 90, plus(30), &[(40, 30)]),
    ]
}

/// The Go clocks, and the two others in which the time is not simply added.
pub fn go() -> Vec<Clock> {
    let go = |name: &str, minutes, method| Clock {
        first: Player::Black,
        ..clock(name, minutes, method, &[])
    };
    let byoyomi = |periods, seconds| Method::Byoyomi {
        periods,
        period: seconds * SECOND,
    };
    let canadian = |stones, minutes| Method::Canadian {
        stones,
        time: minutes * MINUTE,
    };
    vec![
        go("Quick", 5, byoyomi(3, 20)),
        go("Short", 10, byoyomi(3, 30)),
        go("Club", 30, byoyomi(5, 30)),
        go("Long", 60, byoyomi(5, 60)),
        go("Canadian", 20, canadian(15, 5)),
        go("Canadian", 45, canadian(20, 5)),
    ]
}

/// What stands under Yours at first: one clock for each way of timing that
/// the other two pages leave out. They are the owner's to change or remove.
pub fn examples() -> Vec<Clock> {
    let mut odds = clock("Odds", 5, plus(0), &[]);
    odds.control.time[1] = 2 * MINUTE;
    vec![
        clock("Delay", 60, Method::Delay(5 * SECOND), &[]),
        clock("Bronstein", 25, Method::Bronstein(10 * SECOND), &[]),
        clock("Hourglass", 5, Method::Hourglass, &[]),
        odds,
    ]
}

/// `ms` as a length of time in as few words as it takes.
pub fn length(ms: u64) -> String {
    let seconds = ms / SECOND;
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut parts = Vec::new();
    if hours > 0 && minutes == 0 && rest == 0 {
        parts.push(count(hours, "hour"));
    } else if seconds >= 60 {
        parts.push(count(seconds / 60, "minute"));
    }
    if rest > 0 || seconds == 0 {
        parts.push(count(rest, "second"));
    }
    parts.join(" ")
}

pub fn count(many: u64, thing: &str) -> String {
    if many == 1 {
        format!("1 {thing}")
    } else {
        format!("{many} {thing}s")
    }
}

/// A time on a clock face: `1:28:07`, `9:59`, `0:07`. Seconds that have begun
/// are shown whole, so a clock shows nothing left only when nothing is.
pub fn figures(ms: u64) -> String {
    let seconds = ms.div_ceil(SECOND);
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{rest:02}")
    } else {
        format!("{minutes}:{rest:02}")
    }
}

/// Minutes as they are written on a wall chart: `15`, or `1:30` when there
/// are seconds.
fn short(ms: u64) -> String {
    if ms % MINUTE == 0 {
        (ms / MINUTE).to_string()
    } else {
        figures(ms)
    }
}

/// The clock in figures, as players write it: `15+10`, or `40/90+30` when
/// more time comes after a number of moves.
pub fn shorthand(control: &Control) -> String {
    let [white, black] = control.time;
    let mut text = match control.stages.first() {
        Some(stage) => format!("{}/{}", stage.after, short(white)),
        None => short(white),
    };
    if white != black {
        text = format!("{text}:{}", short(black));
    }
    match control.method {
        // Two times side by side already say that nothing is added.
        Method::Increment(0) if white != black => text,
        Method::Increment(bonus) => format!("{text}+{}", bonus / SECOND),
        Method::Delay(wait) | Method::Bronstein(wait) => format!("{text} d{}", wait / SECOND),
        Method::Hourglass => text,
        Method::Byoyomi { periods, period } => {
            format!("{text}+{periods}\u{d7}{}", period / SECOND)
        }
        Method::Canadian { stones, time } => format!("{text}+{}/{stones}", short(time)),
    }
}

/// The clock in a sentence or two, for the first page.
pub fn words(control: &Control) -> String {
    let [white, black] = control.time;
    let mut text = if white == black {
        format!("{} each", length(white))
    } else {
        format!("White has {}, Black {}", length(white), length(black))
    };
    text.push_str(&match control.method {
        Method::Increment(0) => String::new(),
        Method::Increment(bonus) => format!(", {} more before every move", length(bonus)),
        Method::Delay(wait) => {
            format!(", and the clock waits {} at every move", length(wait))
        }
        Method::Bronstein(wait) => format!(
            ", and up to {} used is given back after every move",
            length(wait)
        ),
        Method::Hourglass => ". The time one player uses goes to the other".to_owned(),
        Method::Byoyomi { periods, period } => format!(
            ", then {} of {}",
            count(u64::from(periods), "period"),
            length(period)
        ),
        Method::Canadian { stones, time } => format!(
            ", then {} in every {}",
            count(u64::from(stones), "stone"),
            length(time)
        ),
    });
    text.push('.');
    for stage in &control.stages {
        text.push_str(&format!(
            " After move {}, {} more.",
            stage.after,
            length(stage.add)
        ));
    }
    text
}

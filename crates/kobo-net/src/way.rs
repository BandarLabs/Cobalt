//! When each step of a request was taken, for an application that asks.
//!
//! A page's scripts may ask how its files came: how long the name took, the
//! connection, the server's thinking and the answer itself. Only whoever talks
//! to the server knows, and that is the runtime, while the scripts run in the
//! browser. So a framed request may carry the word [`WANTED`], and the answer
//! to it then says in one line, right behind the first, what is known.
//!
//! The clock that never goes back has no numbers that a program could hand to
//! another. So each step is told as how long it was before the answer was
//! handed over, together with the time by the clock on the wall when that was.
//! That one can be set in between. Whoever reads it therefore holds it against
//! what it knows itself, which is that nothing happened before it asked, and
//! believes nothing of it where that does not fit.
//!
//! What is not known is left out. Nothing here is a guess.

use std::cell::Cell;
use std::fmt::Write as _;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The line of a framed request that asks for this, and the beginning of the
/// one that answers it. No header can have such a name, so no server can send
/// one that looks like it.
pub(crate) const WANTED: &str = ":way";

/// How far apart the two clocks may seem, as one is read a moment after the
/// other and both are told in whole steps.
const NEAR: Duration = Duration::from_millis(1);

/// How a connection was opened.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Connected {
    /// When the address of the host was asked for, and when it was known.
    pub(crate) named: Option<(Instant, Instant)>,
    pub(crate) from: Instant,
    /// When the two sides began to agree on a cipher.
    pub(crate) safe: Instant,
    pub(crate) to: Instant,
}

/// What is known of one request so far.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Steps {
    /// Nothing for one that went over a connection that was there.
    pub(crate) line: Option<Connected>,
    pub(crate) asked: Option<Instant>,
    /// The first word ahead of the answer.
    pub(crate) early: Option<Instant>,
    /// The first and the last byte of the answer.
    pub(crate) first: Option<Instant>,
    pub(crate) last: Option<Instant>,
    /// What was spoken, in the words of ALPN.
    pub(crate) speaks: Option<&'static str>,
    /// How long the body was that came, where it was packed.
    pub(crate) packed: Option<usize>,
}

/// Where the steps of a request are noted while it is under way.
#[derive(Debug, Default)]
pub(crate) struct Notes(Cell<Steps>);

impl Notes {
    pub(crate) fn note(&self, note: impl FnOnce(&mut Steps)) {
        let mut steps = self.0.get();
        note(&mut steps);
        self.0.set(steps);
    }

    /// The line that tells of them, written at this moment by both clocks.
    pub(crate) fn line(&self, now: Instant, wall: SystemTime) -> String {
        let steps = self.0.get();
        let ago = |at: Instant| now.saturating_duration_since(at).as_micros();
        let at = wall.duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut line = format!("{WANTED} at={}", at.as_micros());
        if let Some(opened) = steps.line {
            if let Some((from, to)) = opened.named {
                let _ = write!(line, " named={},{}", ago(from), ago(to));
            }
            let (from, safe, to) = (ago(opened.from), ago(opened.safe), ago(opened.to));
            let _ = write!(line, " line={from},{safe},{to}");
        }
        for (name, step) in [
            ("asked", steps.asked),
            ("early", steps.early),
            ("first", steps.first),
            ("last", steps.last),
        ] {
            if let Some(step) = step {
                let _ = write!(line, " {name}={}", ago(step));
            }
        }
        if let Some(speaks) = steps.speaks {
            let _ = write!(line, " speaks={speaks}");
        }
        if let Some(packed) = steps.packed {
            let _ = write!(line, " packed={packed}");
        }
        line.push('\n');
        line
    }
}

/// How one request went, by the clock of whoever reads it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Told {
    /// When the address of the host was asked for, and when it was known.
    pub named: Option<(Instant, Instant)>,
    /// When a connection was begun, when the two sides began to agree on a
    /// cipher, and when it was ready. Nothing for a request that went over one
    /// that was there.
    pub line: Option<(Instant, Instant, Instant)>,
    /// When the request left.
    pub asked: Option<Instant>,
    /// When the server first said something ahead of its answer.
    pub early: Option<Instant>,
    /// The first and the last byte of its answer.
    pub first: Option<Instant>,
    pub last: Option<Instant>,
    /// What was spoken, in the words of ALPN.
    pub speaks: Option<&'static str>,
    /// How many bytes came in place of the body, if it was packed.
    pub packed: Option<usize>,
}

/// Takes the line about the way off the front of what follows the first line of
/// an answer. It is only there for whoever has asked for it.
pub(crate) fn split(rest: &[u8]) -> (Option<&str>, &[u8]) {
    let said = rest
        .strip_prefix(WANTED.as_bytes())
        .and_then(|said| said.strip_prefix(b" "));
    let Some(said) = said else {
        return (None, rest);
    };
    match said.iter().position(|&byte| byte == b'\n') {
        Some(end) => (std::str::from_utf8(&said[..end]).ok(), &said[end + 1..]),
        None => (None, rest),
    }
}

/// Reads such a line at `now`, which is `wall` by the other clock. `sent` is
/// when the request was given to the runtime.
pub(crate) fn read(line: &str, sent: Instant, now: Instant, wall: SystemTime) -> Option<Told> {
    let words = || {
        line.split_ascii_whitespace()
            .filter_map(|word| word.split_once('='))
    };
    let (_, at) = words().find(|(name, _)| *name == "at")?;
    let at = UNIX_EPOCH.checked_add(Duration::from_micros(at.parse().ok()?))?;
    let since = wall.checked_add(NEAR)?.duration_since(at).ok()?;
    let written = now.checked_sub(since.saturating_sub(NEAR))?;
    let place = |ago: &str| {
        let ago = Duration::from_micros(ago.parse().ok()?);
        let step = written.checked_sub(ago)?;
        (step + NEAR >= sent).then(|| step.max(sent))
    };
    let mut told = Told::default();
    for (name, value) in words() {
        let mut parts = value.split(',');
        let mut next = || place(parts.next()?);
        match name {
            "named" => told.named = Some((next()?, next()?)),
            "line" => told.line = Some((next()?, next()?, next()?)),
            "asked" => told.asked = Some(next()?),
            "early" => told.early = Some(next()?),
            "first" => told.first = Some(next()?),
            "last" => told.last = Some(next()?),
            "speaks" => {
                let known = ["h2", "http/1.1", "http/1.0"];
                told.speaks = known.into_iter().find(|known| *known == value);
            }
            "packed" => told.packed = value.parse().ok(),
            // One that a later runtime has added.
            _ => {}
        }
    }
    Some(told)
}

#[cfg(test)]
mod tests {
    use super::{read, split, Connected, Notes, Told};
    use std::time::{Duration, Instant, SystemTime};

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// A request that was given out at `sent`, with its answer 100 ms later.
    fn line_of(sent: Instant, wall: SystemTime) -> String {
        let at = |after| sent + ms(after);
        let notes = Notes::default();
        notes.note(|steps| {
            steps.line = Some(Connected {
                named: Some((at(1), at(5))),
                from: at(5),
                safe: at(20),
                to: at(40),
            });
            steps.asked = Some(at(41));
            steps.first = Some(at(80));
        });
        notes.note(|steps| {
            steps.last = Some(at(95));
            steps.speaks = Some("h2");
            steps.packed = Some(1234);
        });
        notes.line(at(100), wall + ms(100))
    }

    #[test]
    fn what_was_noted_is_read_by_the_clock_of_another_program() {
        let (sent, wall) = (Instant::now(), SystemTime::now());
        let line = line_of(sent, wall);
        let whole = format!("{line}server: x\n\n");
        let (said, rest) = split(whole.as_bytes());
        assert_eq!(rest, b"server: x\n\n");
        // It lay there for a while before anybody read it.
        let told = read(said.unwrap(), sent, sent + ms(700), wall + ms(700)).unwrap();
        let near = |step: Option<Instant>, after: u64| {
            let step = step.unwrap().saturating_duration_since(sent);
            step + ms(1) > ms(after) && step < ms(after + 1)
        };
        let (from, safe, to) = told.line.unwrap();
        assert!(near(Some(from), 5) && near(Some(safe), 20) && near(Some(to), 40));
        assert!(near(told.named.map(|n| n.0), 1) && near(told.named.map(|n| n.1), 5));
        assert!(near(told.asked, 41) && near(told.first, 80) && near(told.last, 95));
        assert_eq!((told.speaks, told.packed), (Some("h2"), Some(1234)));
        // The server has said nothing ahead of its answer.
        assert_eq!(told.early, None);
    }

    #[test]
    fn nothing_is_believed_when_the_clock_on_the_wall_was_set_meanwhile() {
        let (sent, wall) = (Instant::now(), SystemTime::now());
        let line = line_of(sent, wall);
        let (said, _) = split(line.as_bytes());
        let read = |wall| read(said.unwrap(), sent, sent + ms(150), wall);
        assert!(read(wall + ms(150)).is_some());
        assert_eq!(read(wall + ms(60_000)), None);
        assert_eq!(read(wall - ms(60_000)), None);
    }

    #[test]
    fn a_line_that_is_not_one_says_nothing_and_a_new_word_in_it_does_no_harm() {
        let (now, wall) = (Instant::now(), SystemTime::now());
        let read = |line: &str| read(line, now, now, wall);
        for bad in ["", "asked=1", "at=x", "at=1 asked=2"] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
        let at = wall.duration_since(SystemTime::UNIX_EPOCH).unwrap();
        let at = format!("at={} later=9 speaks=gopher", at.as_micros());
        assert_eq!(read(&at), Some(Told::default()));
        for bad in ["line=0", "line=0,0", "asked=", "last=-1", "named=a,b"] {
            assert_eq!(read(&format!("{at} {bad}")), None, "{bad}");
        }
        assert_eq!(split(b"accept: x\n\n"), (None, &b"accept: x\n\n"[..]));
        assert_eq!(split(b":way at=1"), (None, &b":way at=1"[..]));
    }
}

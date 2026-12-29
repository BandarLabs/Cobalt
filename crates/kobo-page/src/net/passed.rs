//! What happens on the way to an answer: servers that send a request on, the
//! line that is opened, words before the answer itself. Only `performance`
//! tells of that, and only as far as whoever fetches things says it.

use super::{Head, Trip};
use std::time::{Duration, Instant};

/// Something that happened to a request before its answer.
#[derive(Clone, Debug)]
pub enum Passed {
    /// A line to the server stands: when it was begun, when the two began to
    /// agree on a cipher, when it was ready, and what is spoken over it in the
    /// words of ALPN.
    Line {
        from: Instant,
        safe: Option<Instant>,
        to: Instant,
        speaks: String,
    },
    /// The first bytes of the request went out.
    Asked(Instant),
    /// A server said something ahead of its answer.
    Early(Instant),
    /// A server has sent it on to another address. All of the above is said
    /// anew for that.
    LedOn { at: Instant, head: Head, to: String },
    /// The answer was kept from an earlier time. `asked` when a server has said
    /// first that it still holds.
    Kept { asked: bool },
    /// So many bytes came over the line in place of the body, as it was packed.
    Packed(usize),
}

impl Passed {
    /// The same by a clock that is ahead of the one it was told by.
    pub(super) fn later(self, by: Duration) -> Passed {
        match self {
            Passed::Line {
                from,
                safe,
                to,
                speaks,
            } => Passed::Line {
                from: from + by,
                safe: safe.map(|at| at + by),
                to: to + by,
                speaks,
            },
            Passed::Asked(at) => Passed::Asked(at + by),
            Passed::Early(at) => Passed::Early(at + by),
            Passed::LedOn { at, head, to } => Passed::LedOn {
                at: at + by,
                head,
                to,
            },
            other => other,
        }
    }
}

/// One that has sent a request on.
#[derive(Clone, Debug)]
pub struct Hop {
    /// Whose it was, and that of the address it led to.
    pub from: String,
    pub to: String,
    /// When it had answered.
    pub at: Instant,
    /// Whom it lets know how long that took.
    allows: Option<String>,
}
impl Hop {
    pub fn new(from: &str, to: &str, at: Instant, head: Option<&Head>) -> Hop {
        let allows = head.and_then(|h| h.header("timing-allow-origin"));
        Hop {
            from: crate::url::origin(from),
            to: crate::url::origin(to),
            at,
            allows: allows.map(String::from),
        }
    }
    /// Says of one whose answer was looked at by the page itself whether that
    /// had anything against being known.
    pub(super) fn is_said(&mut self, open: bool) {
        self.allows = open.then(|| "*".into());
    }
    /// Whether an origin may know of it.
    pub fn lets(&self, who: &str) -> bool {
        lets(self.allows.as_deref(), who)
    }
}
/// Whether `Timing-Allow-Origin` names an origin.
pub fn lets(allows: Option<&str>, who: &str) -> bool {
    let mut all = allows.unwrap_or("").split(',').map(str::trim);
    all.any(|o| o == "*" || !who.is_empty() && o == who)
}

/// What is known of the way.
#[derive(Clone, Debug, Default)]
pub struct Road {
    pub hops: Vec<Hop>,
    /// When the last line was begun, made safe and ready.
    pub line: Option<(Instant, Option<Instant>, Instant)>,
    pub speaks: String,
    pub asked: Option<Instant>,
    pub early: Option<Instant>,
    /// It was kept, and whether a server was asked about it all the same.
    pub kept: Option<bool>,
    pub packed: Option<usize>,
}
/// More steps than any browser follows.
const HOPS: usize = 64;
impl Trip {
    /// Whom a server sees asking. After a way over several sites that is nobody
    /// in particular.
    pub(super) fn who(&self) -> &str {
        let all = &self.road.hops;
        let is_lost = all.iter().any(|h| h.from != self.from && h.to != h.from);
        match is_lost {
            true => "null",
            false => &self.from,
        }
    }
    pub(super) fn passed(&mut self, what: Passed) {
        match what {
            Passed::Line {
                from,
                safe,
                to,
                speaks,
            } => {
                self.road.line = Some((from, safe, to));
                self.road.speaks = speaks;
            }
            Passed::Asked(at) => self.road.asked = Some(at),
            Passed::Early(at) => {
                self.road.early.get_or_insert(at);
            }
            Passed::LedOn { at, head, to } => {
                let here = self.there.clone().unwrap_or_else(|| self.url.clone());
                let is_own = crate::url::origin(&here) == self.from;
                let allows = lets(head.header("timing-allow-origin"), self.who());
                self.open &= allows || is_own && self.road.hops.iter().all(|h| h.from == h.to);
                self.led(Hop::new(&here, &to, at, Some(&head)), at);
                self.there = Some(to);
            }
            Passed::Kept { asked } => self.road.kept = Some(asked),
            Passed::Packed(n) => self.road.packed = Some(n),
        }
    }
    /// It goes on to somewhere else at this time.
    pub(super) fn led(&mut self, hop: Hop, at: Instant) {
        self.turned = Some(at);
        if self.road.hops.len() < HOPS {
            self.road.hops.push(hop);
        }
        (self.road.line, self.road.asked, self.road.early) = (None, None, None);
    }
    /// Whether all servers on the way were of one site, or have nothing against
    /// that this one knows of them.
    pub fn is_known_to(&self, who: &str) -> bool {
        self.road
            .hops
            .iter()
            .all(|h| h.lets(who) || h.from == who && h.to == who)
    }
    /// Leaves nothing of the way but its last step, as if that were the first.
    pub fn forget_way(&mut self) {
        if let Some(at) = self.turned.take() {
            self.start = at;
        }
        self.road.hops.clear();
    }
    /// Whether it never left this site.
    pub fn stayed_at(&self, who: &str) -> bool {
        self.road.hops.iter().all(|h| h.from == who && h.to == who)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn led(from: &str, to: &str, allows: Option<&str>) -> Hop {
        let all = allows.map(|a| ("Timing-Allow-Origin".to_string(), a.to_string()));
        let head = Head {
            headers: all.into_iter().collect(),
            ..Head::default()
        };
        Hop::new(from, to, kobo_js::clock::now(), Some(&head))
    }
    #[test]
    fn a_server_lets_those_know_that_it_names() {
        let h = led(
            "https://a.example/x",
            "https://b.example/",
            Some("https://b.example, https://c.example"),
        );
        assert!(h.lets("https://c.example"));
        assert!(!h.lets("https://a.example"));
        assert!(led("https://a.example/", "https://b.example/", Some("*")).lets("null"));
        assert!(!led("https://a.example/", "https://b.example/", None).lets("https://b.example"));
        // One without a name is not whoever is not named.
        assert!(!led("https://a.example/", "https://b.example/", Some("")).lets(""));
    }
}

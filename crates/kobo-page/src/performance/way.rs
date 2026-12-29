//! What an entry says of how something was loaded. Its moments come from the
//! engine itself and, as far as they are known, from whoever fetched it.

use super::{all_served, entry_of, part, tenths, STEP};
use crate::fetch::mime::Mime;
use crate::net::Trip;
use kobo_js::{Call, Res, Value, Vm};
use std::time::Instant;

// The moments of a request, in the order in which they come.
pub const TURN_START: u32 = 0;
pub const TURN_END: u32 = 1;
pub const FETCH: u32 = 2;
pub const LINE: u32 = 3;
pub const SAFE: u32 = 4;
pub const READY: u32 = 5;
pub const ASKED: u32 = 6;
/// The first word of an answer, be it the answer itself or one ahead of it.
pub const FIRST: u32 = 7;
pub const EARLY: u32 = 8;
pub const HEAD: u32 = 9;
pub const END: u32 = 10;
// What else there is to say.
pub const WORKER: u32 = 11;
pub const TRANSFER: u32 = 12;
pub const ENCODED: u32 = 13;
pub const DECODED: u32 = 14;
pub const STATUS: u32 = 15;
pub const INITIATOR: u32 = 16;
pub const DELIVERY: u32 = 17;
pub const PROTOCOL: u32 = 18;
pub const TYPE: u32 = 19;
pub const PACKING: u32 = 20;
pub const BLOCKING: u32 = 21;
pub const SERVER: u32 = 22;
// Two more moments: when the address of the server was asked for, and known.
pub const NAMED: u32 = 23;
pub const KNOWN: u32 = 24;

/// The size of a head is said to be this, as nobody is to learn it.
const HEADERS: usize = 300;

/// A request on the clock of the window that is told of it.
pub struct Way<'a> {
    pub trip: &'a Trip,
    pub start: f64,
    /// Zero for the document of a window as long as it is coming.
    pub end: f64,
    /// It is the document of the window that is told.
    pub is_own: bool,
}
impl Way<'_> {
    fn after(&self, at: Instant) -> f64 {
        let took = at.saturating_duration_since(self.trip.start);
        let at = tenths(self.start + took.as_secs_f64() * 1e3);
        let at = if self.end > 0.0 { at.min(self.end) } else { at };
        at.max(self.first())
    }
    /// When it began. The clock of a window begins with its document, but there
    /// zero is the word for what has never happened.
    fn first(&self) -> f64 {
        match self.is_own {
            true => self.start.max(STEP),
            false => self.start,
        }
    }
    pub fn at(&self, what: u32) -> f64 {
        let t = self.trip;
        // What happened on the way is for those who may know of all of it.
        let turned = t.turned.filter(|_| t.open).map(|at| self.after(at));
        let fetch = turned.unwrap_or(self.first());
        let line = t.road.line;
        match what {
            TURN_START => turned.map_or(0.0, |_| self.first()),
            TURN_END => turned.unwrap_or(0.0),
            FETCH => fetch,
            END => self.end,
            // Of an answer that never came there is no more to say.
            _ if !t.open || t.head.is_none() => 0.0,
            // One that goes over a line that was there took no time for it.
            NAMED => t.road.named.map_or(self.at(LINE), |n| self.after(n.0)),
            KNOWN => t.road.named.map_or(self.at(LINE), |n| self.after(n.1)),
            LINE => line.map_or(fetch, |l| self.after(l.0)),
            SAFE if !t.is_safe => 0.0,
            SAFE => line.map_or(fetch, |l| self.after(l.1.unwrap_or(l.0))),
            READY => line.map_or(fetch, |l| self.after(l.2)),
            ASKED => match t.road.asked {
                Some(at) => self.after(at),
                None => self.at(READY),
            },
            FIRST => t.road.early.or(t.head).map_or(0.0, |at| self.after(at)),
            EARLY => t.road.early.map_or(0.0, |at| self.after(at)),
            HEAD => t.head.map_or(0.0, |at| self.after(at)),
            _ => 0.0,
        }
    }
    /// How many bytes there were of something: of all that was sent, or of the
    /// body as it was packed or unpacked.
    fn size(&self, what: u32) -> usize {
        let t = self.trip;
        if !t.open || t.head.is_none() {
            return 0;
        }
        let packed = t.road.packed.unwrap_or(t.size);
        match (what, t.road.kept) {
            (DECODED, _) => t.size,
            (ENCODED, _) => packed,
            (_, Some(false)) => 0,
            (_, Some(true)) => HEADERS,
            _ => packed.saturating_add(HEADERS),
        }
    }
    fn text(&self, what: u32) -> String {
        let t = self.trip;
        match what {
            INITIATOR if self.is_own => "navigation".into(),
            INITIATOR => t.initiator.into(),
            DELIVERY if t.open && t.road.kept == Some(false) => "cache".into(),
            PROTOCOL if t.open => t.road.speaks.clone(),
            TYPE if t.readable => {
                let kind = t.kind.as_deref().and_then(Mime::parse);
                kind.map_or(String::new(), |k| k.minimal())
            }
            PACKING if t.readable => packing(t.packing.as_deref().unwrap_or("")),
            _ => String::new(),
        }
    }
}
/// The name of a way to pack something, or that it is none of those that are
/// known. What else a server says there could be a message to somebody.
fn packing(said: &str) -> String {
    let said = said.trim().to_ascii_lowercase();
    match &*said {
        "" | "gzip" | "deflate" | "br" | "zstd" | "dcb" | "dcz" => said,
        "x-gzip" => "gzip".into(),
        _ if said.contains(',') => "multiple".into(),
        _ => "@unknown".into(),
    }
}

/// The getters of `PerformanceResourceTiming`.
pub fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    enum Told {
        Number(f64),
        Text(String),
        Served(String),
    }
    let p = part(vm);
    let (ended, is_early) = (p.way_end, p.is_early);
    let e = entry_of(vm, c.this)?;
    let is_own = e.kind == "navigation";
    let told = match &e.trip {
        // A document that nobody had to be asked for.
        None => match c.data {
            INITIATOR if is_own => Told::Text("navigation".into()),
            BLOCKING => Told::Text("non-blocking".into()),
            INITIATOR..=PACKING => Told::Text(String::new()),
            SERVER => Told::Served(String::new()),
            _ => Told::Number(0.0),
        },
        Some(t) => {
            let end = if is_own { ended } else { e.start + e.duration };
            let way = Way {
                trip: t,
                start: e.start,
                end,
                is_own,
            };
            match c.data {
                TRANSFER..=DECODED => Told::Number(way.size(c.data) as f64),
                STATUS if t.readable => Told::Number(f64::from(t.status)),
                STATUS => Told::Number(0.0),
                // It says so even if that was kept from an earlier visit.
                DELIVERY if is_own && is_early => Told::Text("navigational-prefetch".into()),
                BLOCKING if t.blocks && !is_own => Told::Text("blocking".into()),
                BLOCKING => Told::Text("non-blocking".into()),
                INITIATOR..=PACKING => Told::Text(way.text(c.data)),
                SERVER => {
                    let line = t.server.clone().filter(|_| t.open);
                    Told::Served(line.unwrap_or_default())
                }
                _ => Told::Number(way.at(c.data)),
            }
        }
    };
    match told {
        Told::Number(n) => Ok(Value::num(n)),
        Told::Text(s) => Ok(vm.new_str(&s)),
        Told::Served(line) => all_served(vm, &line),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{Hop, Road};
    use std::time::Duration;

    fn trip() -> (Trip, Instant) {
        let start = kobo_js::clock::now();
        let mut t = Trip::of_page(0, "https://a.example/", start);
        t.head = Some(start + Duration::from_millis(50));
        t.size = 1000;
        (t, start)
    }
    fn way(trip: &Trip) -> Way<'_> {
        Way {
            trip,
            start: 20.0,
            end: 90.0,
            is_own: false,
        }
    }
    #[test]
    fn a_way_that_nobody_told_of_has_no_length() {
        let (t, _) = trip();
        let w = way(&t);
        let all = [
            TURN_START, FETCH, LINE, SAFE, READY, ASKED, EARLY, FIRST, END,
        ];
        let all = all.map(|what| w.at(what));
        assert_eq!(all, [0.0, 20.0, 20.0, 20.0, 20.0, 20.0, 0.0, 70.0, 90.0]);
        assert_eq!([w.at(NAMED), w.at(KNOWN)], [20.0, 20.0]);
        assert_eq!([w.size(TRANSFER), w.size(ENCODED)], [1300, 1000]);
    }
    #[test]
    fn each_step_of_a_way_that_is_known_is_told() {
        let (mut t, start) = trip();
        let at = |ms| start + Duration::from_millis(ms);
        t.turned = Some(at(10));
        t.road = Road {
            hops: vec![Hop::new(
                "https://a.example",
                "https://a.example",
                at(10),
                None,
            )],
            named: Some((at(10), at(11))),
            line: Some((at(11), Some(at(12)), at(14))),
            speaks: "h2".into(),
            asked: Some(at(15)),
            early: Some(at(30)),
            first: Some(at(50)),
            last: Some(at(70)),
            kept: None,
            packed: Some(400),
        };
        let w = way(&t);
        let all = [
            TURN_START, TURN_END, FETCH, LINE, SAFE, READY, ASKED, FIRST, HEAD,
        ];
        let all = all.map(|what| w.at(what));
        assert_eq!(all, [20.0, 30.0, 30.0, 31.0, 32.0, 34.0, 35.0, 50.0, 70.0]);
        assert_eq!([w.at(NAMED), w.at(KNOWN)], [30.0, 31.0]);
        let sizes = [TRANSFER, ENCODED, DECODED].map(|what| w.size(what));
        assert_eq!(sizes, [700, 400, 1000]);
        assert_eq!(w.text(PROTOCOL), "h2");
    }
    #[test]
    fn of_a_server_that_has_something_against_it_only_the_ends_are_told() {
        let (mut t, start) = trip();
        t.turned = Some(start + Duration::from_millis(10));
        t.open = false;
        let w = way(&t);
        let all = [TURN_START, FETCH, LINE, SAFE, ASKED, FIRST, END].map(|what| w.at(what));
        assert_eq!(all, [0.0, 20.0, 0.0, 0.0, 0.0, 0.0, 90.0]);
        assert_eq!(w.size(TRANSFER), 0);
    }
    #[test]
    fn what_was_kept_took_nothing_from_the_network() {
        let (mut t, _) = trip();
        t.road.kept = Some(false);
        assert_eq!(way(&t).size(TRANSFER), 0);
        assert_eq!(way(&t).size(DECODED), 1000);
        assert_eq!(way(&t).text(DELIVERY), "cache");
        t.road.kept = Some(true);
        assert_eq!(way(&t).size(TRANSFER), 300);
        assert_eq!(way(&t).text(DELIVERY), "");
    }
}

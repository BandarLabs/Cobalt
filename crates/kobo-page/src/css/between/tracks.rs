//! Lists of tracks: `grid-template-columns` and `grid-template-rows`.
//!
//! Two lists go together where they have as many tracks and the same
//! repetitions. Each track then goes by itself, and one that is told in another
//! way than the other changes halfway. The names of the lines have nothing
//! between them, so all of them are those of the nearer list.

use super::{zip, Op};
use crate::css::decl::{commas, words};
use crate::css::value::{self, number};

/// A track, or tracks that come a number of times.
enum Part {
    Track(String),
    Repeat(String, List),
}
/// What a list has in it, and the names on the lines around each of that.
struct List {
    names: Vec<String>,
    parts: Vec<Part>,
}
impl List {
    /// `None` for tracks that come as often as there is room, and for those of
    /// a grid further out: nobody knows here how many of them there are.
    fn read(t: &str) -> Option<List> {
        let mut out = List {
            names: vec![String::new()],
            parts: Vec::new(),
        };
        for w in words(t) {
            if w.starts_with('[') {
                let last = out.names.last_mut()?;
                if !last.is_empty() {
                    last.push(' ');
                }
                last.push_str(&w);
                continue;
            }
            out.parts.push(match within(&w, "repeat") {
                Some(inner) => {
                    let (count, rest) = inner.split_once(',')?;
                    let count = count.trim();
                    if count.starts_with("auto-") {
                        return None;
                    }
                    Part::Repeat(count.into(), List::read(rest.trim())?)
                }
                None if matches!(&*w, "none" | "subgrid" | "masonry") => return None,
                None => Part::Track(w),
            });
            out.names.push(String::new());
        }
        (!out.parts.is_empty()).then_some(out)
    }
    /// The parts of two lists together, between the names of this one.
    fn with(&self, a: &List, b: &List, op: Op) -> Option<String> {
        if a.parts.len() != b.parts.len() {
            return None;
        }
        let mut out: Vec<String> = Vec::with_capacity(self.names.len() * 2);
        let say = |names: &String, out: &mut Vec<String>| {
            if !names.is_empty() {
                out.push(names.clone());
            }
        };
        for (i, (x, y)) in a.parts.iter().zip(&b.parts).enumerate() {
            say(self.names.get(i)?, &mut out);
            out.push(match (x, y, self.parts.get(i)?) {
                (Part::Track(x), Part::Track(y), _) => track(x, y, op),
                (Part::Repeat(m, x), Part::Repeat(n, y), Part::Repeat(_, own)) if m == n => {
                    format!("repeat({m}, {})", own.with(x, y, op)?)
                }
                _ => return None,
            });
        }
        say(self.names.last()?, &mut out);
        Some(out.join(" "))
    }
}
fn within<'a>(w: &'a str, name: &str) -> Option<&'a str> {
    w.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')')
}
/// The one of two that have nothing between them which is there by now.
fn nearer<'a, T: ?Sized>(a: &'a T, b: &'a T, op: Op) -> &'a T {
    match op {
        Op::Mix(t) if t < 0.5 => a,
        _ => b,
    }
}
fn track(a: &str, b: &str, op: Op) -> String {
    let ends = |t: &str| -> Option<[String; 2]> {
        let all = commas(within(t, "minmax")?);
        match all[..] {
            [least, most] => Some([least.trim().into(), most.trim().into()]),
            _ => None,
        }
    };
    if let (Some([a, b]), Some([c, d])) = (ends(a), ends(b)) {
        return format!("minmax({}, {})", size(&a, &c, op), size(&b, &d, op));
    }
    if let (Some(a), Some(b)) = (within(a, "fit-content"), within(b, "fit-content")) {
        return format!("fit-content({})", size(a, b, op));
    }
    size(a, b, op)
}
/// Lengths go with lengths and parts of the room with such parts, and neither
/// of them is ever less than nothing.
fn size(a: &str, b: &str, op: Op) -> String {
    let part = |t: &str| value::single(t).filter(|n| n.1 == "fr").map(|n| n.0);
    if let (Some(x), Some(y)) = (part(a), part(b)) {
        return number(op.numbers(x, y).max(0.0)) + "fr";
    }
    let is_word = |t: &str| t.starts_with("minmax(") || t.starts_with("fit-content(");
    let both = match part(a).is_some() || part(b).is_some() || is_word(a) || is_word(b) {
        true => None,
        false => zip(a, b, op, false),
    };
    match both {
        Some(t) => match value::single(&t) {
            Some((n, unit)) if n < 0.0 => format!("0{unit}"),
            _ => t,
        },
        None => nearer(a, b, op).into(),
    }
}
pub(super) fn both(a: &str, b: &str, op: Op) -> Option<String> {
    let (a, b) = (List::read(a)?, List::read(b)?);
    nearer(&a, &b, op).with(&a, &b, op)
}

#[cfg(test)]
mod tests {
    use super::{both, Op};

    fn mix(a: &str, b: &str, t: f64) -> String {
        both(a, b, Op::Mix(t)).unwrap_or_else(|| "nothing".into())
    }
    #[test]
    fn each_track_goes_to_the_one_in_its_place() {
        assert_eq!(mix("10px 20px", "20px 40px", 0.5), "15px 30px");
        assert_eq!(mix("10px 20px", "30px 40px", -1.0), "0px 0px");
        assert_eq!(mix("1fr 1fr", "2fr auto", 0.4), "1.4fr 1fr");
        assert_eq!(mix("1fr 1fr", "2fr auto", 0.6), "1.6fr auto");
        assert_eq!(mix("10px", "1fr", 0.4), "10px");
        assert_eq!(mix("10px 20px", "20px", 0.5), "nothing");
        assert_eq!(mix("none", "20px", 0.5), "nothing");
        assert_eq!(
            mix(
                "minmax(10px, 1fr) fit-content(10px)",
                "minmax(20px, auto) max-content",
                0.4
            ),
            "minmax(14px, 1fr) fit-content(10px)"
        );
    }
    #[test]
    fn names_of_lines_are_those_of_the_nearer_list() {
        let (a, b) = ("1fr [a b] 1fr [d]", "3fr [c] 3fr");
        assert_eq!(mix(a, b, 0.25), "1.5fr [a b] 1.5fr [d]");
        assert_eq!(mix(a, b, 0.5), "2fr [c] 2fr");
    }
    #[test]
    fn repetitions_go_together_when_they_come_equally_often() {
        let (a, b) = (
            "1fr repeat(2, 2fr auto 30px) 1fr",
            "2fr repeat(2, 3fr 30px 40px) 2fr",
        );
        assert_eq!(mix(a, b, 0.6), "1.6fr repeat(2, 2.6fr 30px 36px) 1.6fr");
        assert_eq!(mix("repeat(2, 1px)", "repeat(3, 1px)", 0.5), "nothing");
        assert_eq!(mix("repeat(2, 1px)", "1px 1px", 0.5), "nothing");
        let fills = "repeat(auto-fill, 10px)";
        assert_eq!(mix(fills, fills, 0.5), "nothing");
    }
    #[test]
    fn tracks_add_up_where_they_are_alike() {
        let add = |a: &str, b: &str| both(a, b, Op::Add);
        assert_eq!(add("1fr 10px", "2fr 20px").as_deref(), Some("3fr 30px"));
        assert_eq!(add("1fr 1fr", "3fr auto").as_deref(), Some("4fr auto"));
        assert_eq!(add("1fr 1fr", "3fr"), None);
    }
}

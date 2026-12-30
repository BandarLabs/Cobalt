//! What lies between two shapes, whichever way each of them is told.

use super::{path, shape, zip, Op};
use crate::css::decl::{commas, words};
use crate::css::value::{self, number};

/// So many steps of a shape are looked at. One with more goes over at once.
const MOST: usize = 4096;

/// Two shapes that take the same steps have others between them, and so do two
/// of one kind. They have to be drawn by the same box.
pub fn both(name: &str, a: &str, b: &str, op: Op) -> Option<String> {
    let usual = match name {
        "shape-outside" => "margin-box",
        _ => "border-box",
    };
    let ((a, of), (b, other)) = (parts(a, usual)?, parts(b, usual)?);
    if of != other {
        return None;
    }
    let made = one(&a, &b, op)?;
    Some(match of == usual {
        true => made,
        false => format!("{made} {of}"),
    })
}
/// The function, and the box it is drawn by.
fn parts(t: &str, usual: &str) -> Option<(String, String)> {
    let (shapes, boxes): (Vec<_>, Vec<_>) = words(t).into_iter().partition(|w| w.contains('('));
    let [one] = &shapes[..] else { return None };
    let of = boxes.first().map_or(usual, |b| b);
    Some((one.clone(), of.to_string()))
}
fn inner<'t>(t: &'t str, name: &str) -> Option<&'t str> {
    let t = t.strip_prefix(name)?.strip_prefix('(')?;
    t.strip_suffix(')')
}
fn one(a: &str, b: &str, op: Op) -> Option<String> {
    let kind = |t: &str| t.split('(').next().unwrap_or("").to_string();
    match (&*kind(a), &*kind(b)) {
        ("path", "path") => path::both(a, b, op),
        ("shape" | "path", "shape" | "path") => {
            let told_by_path = a.starts_with("path") || b.starts_with("path");
            if told_by_path && op == Op::Add {
                return None;
            }
            steps(a, b, op)
        }
        ("polygon", "polygon") => polygon(inner(a, "polygon")?, inner(b, "polygon")?, op),
        ("circle" | "ellipse", _) => {
            let (a, b) = (shape(a), shape(b));
            // How far it is to a side is no length.
            let by_side = |t: &str| t.contains("-side") || t.contains("-corner");
            if by_side(&a) || by_side(&b) {
                return None;
            }
            let all = zip(&a, &b, op, false)?;
            // No circle is smaller than a dot.
            let (size, at) = all.split_once(" at ")?;
            let (kind, size) = size.split_once('(')?;
            let size: Vec<String> = words(size).into_iter().map(at_least_none).collect();
            Some(format!("{kind}({} at {at}", size.join(" ")))
        }
        ("inset", "inset") => {
            let all = zip(&shape(a), &shape(b), op, false)?;
            let (sides, round) = all.strip_suffix(')')?.split_once(" round ")?;
            let round: Vec<String> = words(round).into_iter().map(at_least_none).collect();
            Some(format!("{sides} round {})", round.join(" ")))
        }
        _ => zip(a, b, op, false),
    }
}
fn at_least_none(w: String) -> String {
    match value::single(&w) {
        Some((n, u)) if n < 0.0 => number(0.0) + &u,
        _ => w,
    }
}
/// Corners may be round, and are not where nothing is said of it.
fn polygon(a: &str, b: &str, op: Op) -> Option<String> {
    fn read(t: &str) -> (bool, String, Vec<&str>) {
        let mut all = commas(t);
        let first = all.first().map(|w| words(w)).unwrap_or_default();
        let is_head = |w: &String| matches!(&**w, "nonzero" | "evenodd" | "round");
        if !first.first().is_some_and(is_head) {
            return (false, "0px".into(), all);
        }
        all.remove(0);
        let at = first.iter().position(|w| w == "round");
        let round = at.and_then(|i| first.get(i + 1)).cloned();
        let round = round.unwrap_or_else(|| "0px".into());
        (first[0] == "evenodd", round, all)
    }
    let ((rule, r, a), (other, q, b)) = (read(a), read(b));
    if rule != other || a.len() != b.len() {
        return None;
    }
    let round = at_least_none(zip(&r, &q, op, false)?);
    let mut all = Vec::with_capacity(a.len() + 1);
    let head = match (rule, &*round) {
        (true, "0px") => Some("evenodd".to_string()),
        (true, r) => Some(format!("evenodd round {r}")),
        (false, "0px") => None,
        (false, r) => Some(format!("round {r}")),
    };
    all.extend(head);
    for (a, b) in a.iter().zip(&b) {
        all.push(zip(a, b, op, false)?);
    }
    Some(format!("polygon({})", all.join(", ")))
}
/// A drawn line or a `shape()`, each step as that one says it.
fn steps(a: &str, b: &str, op: Op) -> Option<String> {
    let ((rule, a), (other, b)) = (told(a)?, told(b)?);
    if rule != other || a.len() != b.len() || a.len() > MOST {
        return None;
    }
    let mut out = Vec::with_capacity(a.len());
    for (a, b) in a.iter().zip(&b) {
        let step = match (arc(a), arc(b)) {
            (Some(a), Some(b)) => arcs(&a, &b, op)?,
            (None, None) => zip(a, b, op, false)?,
            _ => return None,
        };
        out.push(step);
    }
    let rule = if rule { "evenodd " } else { "" };
    Some(format!("shape({rule}{})", out.join(", ")))
}
/// Whether it is filled by the even and odd rule, and its steps in words.
fn told(t: &str) -> Option<(bool, Vec<String>)> {
    if let Some(args) = inner(t, "shape") {
        let (rule, args) = match args.strip_prefix("evenodd ") {
            Some(rest) => (true, rest),
            None => (false, args.strip_prefix("nonzero ").unwrap_or(args)),
        };
        let all = commas(args).into_iter().map(|s| s.trim().to_string());
        return Some((rule, all.collect()));
    }
    let (rule, d) = path::parts(t)?;
    let mut out: Vec<String> = Vec::new();
    for (kind, n) in path::said(d)? {
        let how = match kind.is_ascii_lowercase() {
            true => "by",
            false => "to",
        };
        let px = |i: usize| number(n.get(i).copied().unwrap_or(0.0)) + "px";
        let at = |i: usize| format!("{} {}", px(i), px(i + 1));
        out.push(match kind.to_ascii_uppercase() {
            'M' if out.is_empty() => format!("from {}", at(0)),
            'M' => format!("move {how} {}", at(0)),
            'L' => format!("line {how} {}", at(0)),
            'H' => format!("hline {how} {}", px(0)),
            'V' => format!("vline {how} {}", px(0)),
            'C' => format!("curve {how} {} with {} / {}", at(4), at(0), at(2)),
            'Q' => format!("curve {how} {} with {}", at(2), at(0)),
            'S' => format!("smooth {how} {} with {}", at(2), at(0)),
            'T' => format!("smooth {how} {}", at(0)),
            'A' => {
                let is = |i: usize| n.get(i).is_some_and(|x| *x != 0.0);
                let large = if is(3) { " large" } else { "" };
                let way = if is(4) { " cw" } else { "" };
                let turned = number(n.get(2).copied().unwrap_or(0.0));
                let (end, radii) = (at(5), at(0));
                format!("arc {how} {end} of {radii}{way}{large} rotate {turned}deg")
            }
            _ => "close".into(),
        });
    }
    Some((rule.starts_with("evenodd"), out))
}
/// An arc with all that may go without saying.
struct Arc {
    /// `arc to 1px 2px`
    end: String,
    radii: Vec<String>,
    /// Whether it goes with the clock, and whether the long way.
    flags: [bool; 2],
    turned: String,
}
fn arc(t: &str) -> Option<Arc> {
    if !t.starts_with("arc ") {
        return None;
    }
    let all = words(t);
    let of = all.iter().position(|w| w == "of")?;
    let has = |t: &str| all.iter().any(|w| w == t);
    let turned = all.iter().position(|w| w == "rotate");
    let turned = turned.and_then(|i| all.get(i + 1)).cloned();
    let is_said = |w: &str| ["cw", "ccw", "small", "large", "rotate"].contains(&w);
    let radii = all[of + 1..].iter().take_while(|w| !is_said(w));
    Some(Arc {
        end: all[..of].join(" "),
        radii: radii.cloned().collect(),
        flags: [has("cw"), has("large")],
        turned: turned.unwrap_or_else(|| "0deg".into()),
    })
}
fn arcs(a: &Arc, b: &Arc, op: Op) -> Option<String> {
    // One length for both ways is said twice where the other says two.
    let long = a.radii.len().max(b.radii.len());
    let radii = |all: &[String]| -> Option<Vec<String>> {
        let last = all.last()?;
        Some(
            (0..long)
                .map(|i| all.get(i).unwrap_or(last).clone())
                .collect(),
        )
    };
    let (x, y) = (radii(&a.radii)?.join(" "), radii(&b.radii)?.join(" "));
    let mut out = format!(
        "{} of {}",
        zip(&a.end, &b.end, op, false)?,
        zip(&x, &y, op, false)?
    );
    // As soon as there is any of it on the way, there is all of it.
    for (i, word) in ["cw", "large"].into_iter().enumerate() {
        let part = |yes: bool| f64::from(u8::from(yes));
        if op.numbers(part(a.flags[i]), part(b.flags[i])) > 0.0 {
            out = format!("{out} {word}");
        }
    }
    let turned = zip(&a.turned, &b.turned, op, false)?;
    if turned != "0deg" {
        out = format!("{out} rotate {turned}");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{both, Op};

    fn mix(a: &str, b: &str, t: f64) -> String {
        both("clip-path", a, b, Op::Mix(t)).unwrap_or_else(|| "nothing".into())
    }
    #[test]
    fn a_shape_goes_over_into_a_path_with_the_same_steps() {
        let line = "shape(from 5px 5px, hline to 5px, vline to -5px, close)";
        assert_eq!(
            mix(line, "path(\"M 15 15 H 25 V -15 Z\")", 0.5),
            "shape(from 10px 10px, hline to 15px, vline to -10px, close)"
        );
        assert_eq!(mix(line, "path(\"M 15 15 h 25 V -15 Z\")", 0.5), "nothing");
        assert_eq!(
            mix(
                "path(\"M 5 5 q 0 80 10 10\")",
                "shape(from 15% 15px, curve by 20% 0px with 10% 60px)",
                0.5
            ),
            "shape(from calc(7.5% + 2.5px) 10px, curve by calc(10% + 5px) 5px with 5% 70px)"
        );
    }
    #[test]
    fn an_arc_goes_the_long_way_as_long_as_there_is_any_of_that_left() {
        let mix = |t: f64| {
            mix(
                "shape(from 0px 0px, arc to 10px 0px of 10px 20px large)",
                "shape(from 0px 0px, arc to 20px 0px of 20px cw rotate 40deg)",
                t,
            )
        };
        assert_eq!(
            mix(0.5),
            "shape(from 0px 0px, arc to 15px 0px of 15px 20px cw large rotate 20deg)"
        );
        assert!(!mix(1.0).contains("large") && !mix(-0.5).contains("cw"));
    }
    #[test]
    fn only_shapes_of_one_box_have_others_between_them() {
        assert_eq!(mix("inset(10px)", "inset(30px) margin-box", 0.5), "nothing");
        assert_eq!(
            mix("inset(10px) padding-box", "inset(30px) padding-box", 0.5),
            "inset(20px 20px 20px 20px round 0px 0px 0px 0px / 0px 0px 0px 0px) padding-box"
        );
        assert_eq!(
            mix("inset(10px round 5px)", "inset(0px)", 2.0),
            "inset(-10px -10px -10px -10px round 0px 0px 0px 0px / 0px 0px 0px 0px)"
        );
    }
    #[test]
    fn corners_become_round_and_circles_do_not_shrink_below_nothing() {
        let round = "polygon(round 8px, 0px 0px, 9px 0px)";
        assert_eq!(
            mix("polygon(0px 0px, 9px 0px)", round, 0.5),
            "polygon(round 4px, 0px 0px, 9px 0px)"
        );
        assert_eq!(
            mix("circle(10px at 0px 0px)", "circle(20px at 5px 0px)", -2.0),
            "circle(0px at -10px 0px)"
        );
        let (a, b) = (
            "circle(farthest-side at 0px 0px)",
            "circle(farthest-side at 5px 5%)",
        );
        assert_eq!(mix(a, b, 0.5), "nothing");
    }
}

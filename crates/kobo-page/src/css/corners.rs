//! Shorthands for the corners of a box: how round they are, and in the new ones
//! also what shape they have.

use super::decl::{sides, words};
use super::grammar::{self, Out};
use super::value::Cur;
use kobo_dom::token::{Tok, Token};

const ROUND: &str = "round";
/// How far a corner reaches if nobody says so.
const SHARP: &str = "0px";

fn whole(g: &'static str, toks: &[Tok]) -> Option<Out> {
    let mut cur = Cur::new(toks);
    let out = grammar::read(&grammar::grammar(g), &mut cur)?;
    cur.done().then_some(out)
}
/// One value for each of `n` corners, where what is left out is like the one
/// across from it, and that like the first.
fn spread(all: &[String], n: usize) -> Option<Vec<String>> {
    let first = all.first().filter(|_| all.len() <= n)?;
    let get = |i: usize| match i {
        3 => all.get(3).or(all.get(1)).unwrap_or(first),
        i => all.get(i).unwrap_or(first),
    };
    Some((0..n).map(|i| get(i).clone()).collect())
}
/// How far each of `n` corners reaches, across and, after a slash, down.
pub fn radii(toks: &[Tok], n: usize) -> Option<Vec<String>> {
    let slash = toks.iter().position(|t| t.t == Token::Delim('/'));
    let read = |toks: &[Tok]| spread(&whole("<lp+>{1,4}", toks)?.words, n);
    let (across, down) = match slash {
        Some(i) => (read(&toks[..i])?, read(&toks[i + 1..])?),
        // One corner alone may name both without a slash.
        None if n == 1 => {
            let both = spread(&whole("<lp+>{1,2}", toks)?.words, 2)?;
            (vec![both[0].clone()], vec![both[1].clone()])
        }
        None => {
            let across = read(toks)?;
            (across.clone(), across)
        }
    };
    let one = |(a, d): (String, String)| match a == d {
        true => a,
        false => format!("{a} {d}"),
    };
    Some(across.into_iter().zip(down).map(one).collect())
}
/// The radii of `n` corners and then their shapes. Either may come first, and
/// one of them may be missing.
pub fn read(toks: &[Tok], n: usize) -> Option<Vec<String>> {
    let shape = grammar::grammar("<corner-shape>");
    // As many shapes as there are, and where they end.
    let shapes = |from: usize| -> (Vec<String>, usize) {
        let mut cur = Cur { toks, at: from };
        let mut all = Vec::new();
        while !cur.done() && all.len() < n {
            let mut next = cur;
            let Some(out) = grammar::read(&shape, &mut next) else {
                break;
            };
            all.push(out.text());
            cur = next;
        }
        (all, cur.at)
    };
    let (mut said, end) = shapes(0);
    let mut rest = toks.get(end..)?;
    if said.is_empty() {
        let is_shape = |t: &Tok| match &t.t {
            Token::Ident(_) => true,
            Token::Function(f) => f.eq_ignore_ascii_case("superellipse"),
            _ => false,
        };
        // Words within the arithmetic of a length are none of ours.
        let mut depth = 0usize;
        let from = toks.iter().position(|t| {
            if depth == 0 && is_shape(t) {
                return true;
            }
            match &t.t {
                Token::Close(_) => depth = depth.saturating_sub(1),
                t => depth += usize::from(t.closer().is_some()),
            }
            false
        });
        if let Some(from) = from {
            let (all, end) = shapes(from);
            if all.is_empty() || end < toks.len() {
                return None;
            }
            said = all;
            rest = &toks[..from];
        }
    }
    let mut out = match rest.is_empty() {
        true if said.is_empty() => return None,
        true => vec![SHARP.to_string(); n],
        false => radii(rest, n)?,
    };
    if said.is_empty() {
        said.push(ROUND.into());
    }
    out.extend(spread(&said, n)?);
    Some(out)
}
/// The radii of some corners as a shorthand says them.
pub fn put_radii(v: &[&str]) -> String {
    let all: Vec<Vec<String>> = v.iter().map(|x| words(x)).collect();
    let across: Vec<String> = all.iter().filter_map(|w| w.first().cloned()).collect();
    let down: Vec<String> = all.iter().filter_map(|w| w.last().cloned()).collect();
    if across == down {
        sides(&across)
    } else {
        format!("{} / {}", sides(&across), sides(&down))
    }
}
/// The other way round from [`read`]: with nothing in it that goes without
/// saying.
pub fn put(v: &[&str]) -> String {
    let (radii, shapes) = v.split_at(v.len() / 2);
    let is_round = |s: &&str| matches!(*s, ROUND | "superellipse(1)");
    let far = match radii {
        [one] => (*one).to_string(),
        all => put_radii(all),
    };
    if shapes.iter().all(is_round) {
        return far;
    }
    let shapes: Vec<String> = shapes.iter().map(|s| (*s).to_string()).collect();
    match radii.iter().all(|r| *r == SHARP) {
        true => sides(&shapes),
        false => format!("{} {far}", sides(&shapes)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn again(text: &str, n: usize) -> String {
        let toks = crate::css::value::tokens(text);
        let toks: Vec<Tok> = toks.into_iter().filter(|t| t.t != Token::White).collect();
        let all = read(&toks, n).unwrap_or_default();
        match all.is_empty() {
            true => String::new(),
            false => put(&all.iter().map(|s| &**s).collect::<Vec<_>>()),
        }
    }

    #[test]
    fn corners_are_said_with_their_shape_first_and_nothing_twice() {
        for (n, given, want) in [
            (4, "10px bevel", "bevel 10px"),
            (4, "round", "0px"),
            (4, "10px 20px / 5px bevel", "bevel 10px 20px / 5px"),
            (
                4,
                "bevel square bevel square 10px / 100%",
                "bevel square 10px / 100%",
            ),
            (4, "0% bevel", "bevel 0%"),
            (
                2,
                "10px 20px / 5px bevel scoop",
                "bevel scoop 10px 20px / 5px",
            ),
            (2, "round 10% / 2rem", "10% / 2rem"),
            (1, "10px / 5px notch", "notch 10px 5px"),
            (1, "10px / 10px notch", "notch 10px"),
            (
                1,
                "superellipse(-0.5) 30% 10px",
                "superellipse(-0.5) 30% 10px",
            ),
        ] {
            assert_eq!(again(given, n), want, "{given}");
        }
    }
    #[test]
    fn corners_with_too_much_or_something_else_in_them_are_refused() {
        for (n, given) in [
            (4, "10px round 5px"),
            (4, "round / 10px"),
            (2, "1px 2px 3px"),
            (2, "10px round / 20px bevel"),
            (2, "bevel scoop round"),
            (1, "10px 5px / 3px"),
            (1, "4px / normal"),
            (1, "auto"),
            (1, ""),
        ] {
            assert_eq!(again(given, n), "", "{given}");
        }
    }
}

//! `AccentColor` and `AccentColorText`, which are what `accent-color` says
//! where they stand, and only without that what the system chose.

use super::cascade::{self, Key};
use super::color::{self, Around, Color, Rgba};
use super::value::Env;
use kobo_dom::token::Token;
use kobo_js::Vm;
use std::rc::Rc;

const NAME: &str = "accentcolor";
const WRITTEN: &str = "accentcolortext";

/// Whether there is one of them in a value, as the engine keeps it.
pub fn is_in(text: &str) -> bool {
    text.contains(NAME)
}
/// The accent of an element, unless it is up to the system.
pub fn of(vm: &mut Vm, k: Key) -> Option<Rgba> {
    let text = cascade::named(vm, k, "accent-color");
    if &*text == "auto" {
        return None;
    }
    let b = cascade::base(vm, k);
    let around = Around {
        current: b.color,
        dark: b.dark,
    };
    color::parse_with(&text, &b.env)?.resolve(&around)
}
/// A value with the accent in place of the two names.
pub fn put_in(text: &str, accent: Option<Rgba>) -> String {
    let Some(accent) = accent else {
        return text.into();
    };
    let mut out = String::new();
    let mut from = 0;
    for t in kobo_dom::token::all(text) {
        let Token::Ident(w) = &t.t else { continue };
        let color = if w.eq_ignore_ascii_case(NAME) {
            Some(accent)
        } else if w.eq_ignore_ascii_case(WRITTEN) {
            Color::Contrast(Box::new(Color::Known(accent))).resolve(&Around::NOBODY)
        } else {
            None
        };
        if let Some(c) = color {
            out.push_str(&text[from..t.from]);
            out.push_str(&c.write());
            from = t.to;
        }
    }
    out.push_str(&text[from..]);
    out
}
/// The value of a property of an element with its accent in it. In
/// `accent-color` the names are about the element around.
pub fn filled(vm: &mut Vm, k: Key, name: &str, text: &str) -> String {
    let whose = match name {
        "accent-color" => cascade::above(vm, k),
        _ => Some(k),
    };
    let accent = whose.and_then(|k| of(vm, k));
    put_in(text, accent)
}
/// The same for the color of the text, which is needed before anything else is
/// known of an element: `said` is what its rules say of `accent-color`, with
/// nothing in it for the initial value. What is `currentcolor` there is the
/// color further out, for the own one hangs on it.
pub fn in_color(
    vm: &mut Vm,
    k: Key,
    text: &str,
    said: Option<Option<Rc<str>>>,
    (around, env): (&Around, &Env),
) -> String {
    let outer = |vm: &mut Vm| cascade::above(vm, k).and_then(|u| of(vm, u));
    let accent = match said {
        None => outer(vm),
        Some(None) => None,
        Some(Some(own)) => {
            let own = match is_in(&own) {
                true => {
                    let outer = outer(vm);
                    put_in(&own, outer)
                }
                false => own.to_string(),
            };
            match own == "auto" {
                true => None,
                false => color::parse_with(&own, env).and_then(|c| c.resolve(around)),
            }
        }
    };
    put_in(text, accent)
}

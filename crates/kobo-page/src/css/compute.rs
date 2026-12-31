//! From the value a declaration gives to the one a script reads: lengths in
//! pixels, colors as numbers, words that stand for others replaced.

use super::asking::Asking;
use super::cascade::{self, above, Base, Key};
use super::color::{Around, Color};
use super::grammar::{resolve_math, rewrite};
use super::props;
use super::value::{self as v, number, Env};
use crate::page::page;
use kobo_dom::ns;
use kobo_dom::token::{write_string, Token};
use kobo_js::Vm;
use std::rc::Rc;

/// The words for sizes of fonts, with what they come to.
pub const SIZES: [(&str, f64); 8] = [
    ("xx-small", 9.0),
    ("x-small", 10.0),
    ("small", 13.0),
    ("medium", 16.0),
    ("large", 18.0),
    ("x-large", 24.0),
    ("xx-large", 32.0),
    ("xxx-large", 48.0),
];
/// The same for text of a typewriter.
pub const TYPED: [f64; 8] = [9.0, 10.0, 12.0, 13.0, 16.0, 20.0, 26.0, 39.0];
/// The number of the word that a size is told by.
pub fn size_word(t: &str) -> Option<usize> {
    let t = if t == "math" { "medium" } else { t };
    SIZES.iter().position(|w| w.0 == t)
}
pub fn font_size(t: &str, outer: &Env) -> f64 {
    let by_word = match t {
        t if size_word(t).is_some() => SIZES[size_word(t).unwrap_or(3)].1,
        "larger" => outer.em * 1.2,
        "smaller" => outer.em / 1.2,
        _ => -1.0,
    };
    if by_word >= 0.0 {
        return by_word.min(LARGEST);
    }
    let size = share(t, outer, outer.em).unwrap_or(outer.em);
    size.max(0.0).min(LARGEST)
}
/// No letters are larger. Each element may be a multiple of the one around it,
/// which would soon be more than there are numbers for.
const LARGEST: f64 = 33_554_432.0;
/// How many times as large `zoom` makes things.
pub fn zoom(t: &str) -> f64 {
    let by = match v::single(t) {
        Some((n, u)) if u.is_empty() => n,
        Some((n, u)) if u == "%" => n / 100.0,
        _ => 1.0,
    };
    if by > 0.0 {
        by.clamp(0.01, 100.0)
    } else {
        1.0
    }
}
/// A value with all lengths in it so many times as large, but for those that
/// hang on the font, which is as large already.
pub(super) fn zoomed(t: &str, by: f64) -> String {
    rewrite(t, |c| match c.next()? {
        Token::Dimension(n, u) => match v::unit(u)? {
            ("em" | "ex" | "ch" | "cap" | "ic" | "lh", _) => None,
            (u, v::Kind::Length) => Some(number(n.value * by) + u),
            _ => None,
        },
        _ => None,
    })
}
/// The same for what a transformation does. Those that are told as a matrix
/// have lengths in them that do not look like any.
pub fn zoomed_moves(t: &str, by: f64) -> String {
    let t = zoomed(t, by);
    if by == 1.0 || !t.contains("matrix") {
        return t;
    }
    rewrite(&t, |c| {
        let name = match c.next()? {
            Token::Function(f) => f.to_ascii_lowercase(),
            _ => return None,
        };
        let many = match &*name {
            "matrix" => 6,
            "matrix3d" => 16,
            _ => return None,
        };
        c.at -= 1;
        let mut inner = c.enter()?;
        let mut all = Vec::with_capacity(many);
        while !inner.done() {
            match inner.next()? {
                Token::Number(n) => all.push(n.value),
                Token::Comma => {}
                _ => return None,
            }
        }
        if all.len() != many {
            return None;
        }
        let (moves, shares) = match many {
            6 => (4..6, None),
            _ => (12..15, Some([3, 7, 11])),
        };
        all[moves].iter_mut().for_each(|x| *x *= by);
        for i in shares.into_iter().flatten() {
            all[i] /= by;
        }
        let all: Vec<String> = all.into_iter().map(number).collect();
        Some(format!("{name}({})", all.join(", ")))
    })
}
/// The lengths of lines in drawings, where a number stands for as many pixels.
fn zoomed_lines(t: &str, by: f64) -> String {
    // In a sum numbers say how often a length is taken.
    if t.contains('(') {
        return zoomed(t, by);
    }
    let t = rewrite(t, |c| match c.next()? {
        Token::Number(n) => Some(number(n.value * by)),
        _ => None,
    });
    zoomed(&t, by)
}
/// What a script is told of a value: as if nothing were zoomed.
pub fn unzoomed(name: &str, t: &str, by: f64) -> String {
    let Some((m, is_flat)) = super::matrix::read(t).filter(|_| name == "transform") else {
        return zoomed(t, 1.0 / by);
    };
    let mut m = m;
    m[12..15].iter_mut().for_each(|x| *x /= by);
    for i in [3, 7, 11] {
        m[i] *= by;
    }
    super::matrix::write(&m, is_flat)
}
/// A length with constant pixel and percentage terms. Only accept sums
/// reduced to those terms. Sampling a few widths cannot distinguish a
/// percentage from e.g. rounding that percentage to the nearest pixel.
pub fn linear_length(text: &str, env: &Env) -> Option<(f64, f64)> {
    use v::{Calc, Cur, Kind};
    let tokens = v::tokens(text);
    let mut cur = Cur::new(&tokens);
    let (expr, Kind::Length) = Calc::read(&mut cur, Some(Kind::Length))? else {
        return None;
    };
    if !cur.done() {
        return None;
    }
    let expr = expr.resolve(env);
    let terms = match &expr {
        Calc::Sum(terms) => terms.as_slice(),
        term => std::slice::from_ref(term),
    };
    let (mut px, mut percent) = (0.0, 0.0);
    for term in terms {
        match term {
            Calc::Num(n, "px") => px += n,
            Calc::Num(n, "%") => percent += n,
            _ => return None,
        }
    }
    (px.is_finite() && percent.is_finite()).then_some((px, percent / 100.0))
}

/// A length with percentages of a whole, in pixels.
pub fn share(t: &str, env: &Env, whole: f64) -> Option<f64> {
    let t = resolve_math(t, env);
    if let Some((n, u)) = v::single(&t) {
        return match &*u {
            "px" => Some(n),
            "%" => Some(n / 100.0 * whole),
            "" if n == 0.0 => Some(0.0),
            _ => None,
        };
    }
    // A sum of both: percentages become lengths, and it is worked out again.
    let t = rewrite(&t, |c| match c.next()? {
        Token::Percent(n) => Some(number(n.value / 100.0 * whole) + "px"),
        _ => None,
    });
    match v::single(&resolve_math(&t, env))? {
        (n, u) if u == "px" => Some(n),
        _ => None,
    }
}
/// `None` for `normal`.
/// How many times the height of the font lines are high, where that is said by
/// a number.
pub fn lines(t: &str, env: &Env) -> Option<f64> {
    let (n, unit) = v::single(&resolve_math(t, env))?;
    unit.is_empty().then_some(n)
}
pub fn line_height(t: &str, env: &Env) -> Option<f64> {
    if t == "normal" {
        return None;
    }
    if let Some((n, u)) = v::single(&resolve_math(t, env)) {
        if u.is_empty() {
            return Some(n * env.em);
        }
    }
    share(t, env, env.em)
}
pub fn font_weight(t: &str, outer: f64) -> f64 {
    match t {
        "normal" => 400.0,
        "bold" => 700.0,
        "bolder" => match outer {
            w if w < 350.0 => 400.0,
            w if w < 550.0 => 700.0,
            w => w.max(900.0),
        },
        "lighter" => match outer {
            w if w < 100.0 => w,
            w if w < 550.0 => 100.0,
            w if w < 750.0 => 400.0,
            _ => 700.0,
        },
        _ => plain_number(t).map_or(400.0, |n| n.clamp(1.0, 1000.0)),
    }
}
/// What a number comes to that has nothing to do with any length.
pub fn plain_number(t: &str) -> Option<f64> {
    let env = Env {
        em: 0.0,
        rem: 0.0,
        lh: 0.0,
        rlh: 0.0,
        width: 0.0,
        height: 0.0,
        letters: Default::default(),
        root_letters: Default::default(),
        around: [0.0; 2],
        vertical: false,
    };
    v::single(&resolve_math(t, &env)).map(|n| n.0)
}
/// A text with all colors in it as numbers.
pub fn colors(t: &str, around: &Around) -> String {
    colors_in(t, around, 0)
}
fn colors_in(t: &str, around: &Around, depth: usize) -> String {
    rewrite(t, |c| {
        if !matches!(
            c.peek()?,
            Token::Ident(_) | Token::Hash(..) | Token::Function(_)
        ) {
            return None;
        }
        if let Some(color) = Color::read(c) {
            return Some(color.resolve(around)?.write());
        }
        // The arguments can also be images. Only the selected image will be
        // resolved and loaded. Its gradients may contain commas and colors.
        if depth >= 32
            || !matches!(c.peek()?, Token::Function(f) if f.eq_ignore_ascii_case("light-dark"))
        {
            return None;
        }
        let mut inner = c.enter()?;
        while inner.peek()? != &Token::Comma {
            if inner.peek()?.closer().is_some() {
                inner.enter()?;
            } else {
                inner.next()?;
            }
        }
        let split = inner.at;
        let chosen = if around.dark {
            &inner.toks[split + 1..]
        } else {
            &inner.toks[..split]
        };
        let image = &t[chosen.first()?.from..chosen.last()?.to];
        // An image of nothing still takes space and suppresses a fallback
        // list marker, unlike the keyword 'none' on the property itself.
        let image = if image.eq_ignore_ascii_case("none") {
            "linear-gradient(transparent)"
        } else {
            image
        };
        Some(colors_in(image, around, depth + 1))
    })
}
/// The addresses of the pictures that a value names.
pub fn pictures_in(t: &str) -> Vec<String> {
    let mut out = Vec::new();
    if t.contains("url(") {
        rewrite(t, |c| {
            out.push(address(c)?);
            None
        });
    }
    out
}
fn address(c: &mut v::Cur) -> Option<String> {
    match c.peek()? {
        Token::Url(s) => {
            c.at += 1;
            Some(s.to_string())
        }
        Token::Function(f) if f.eq_ignore_ascii_case("url") => match c.enter()?.next()? {
            Token::Str(s) => Some(s.to_string()),
            _ => None,
        },
        _ => None,
    }
}
pub(super) fn addresses(t: &str, base: &str) -> String {
    if !t.contains("url(") || base.is_empty() {
        return t.into();
    }
    rewrite(t, |c| {
        let mut asking = String::new();
        let s = match c.peek()? {
            Token::Url(s) => {
                c.at += 1;
                s.to_string()
            }
            Token::Function(f) if f.eq_ignore_ascii_case("url") => {
                let mut inner = c.enter()?;
                let Token::Str(s) = inner.next()? else {
                    return None;
                };
                asking = Asking::read(&mut inner)?.text();
                s.to_string()
            }
            _ => return None,
        };
        // One into the page itself stays as it is.
        let full = if s.starts_with('#') || s.is_empty() {
            s
        } else {
            crate::url::resolve(base, &s).unwrap_or(s)
        };
        let mut out = String::from("url(");
        write_string(&mut out, &full);
        out.push_str(&asking);
        out.push(')');
        Some(out)
    })
}

/// What `justify-items` comes to where only `legacy` is said of it: what the
/// element around it says, if that is for all in it as `<center>` is.
fn outer_legacy(vm: &mut Vm, k: Key) -> String {
    let mut up = above(vm, k);
    while let Some(u) = up {
        let t = given_word(vm, u, "justify-items");
        match &*t {
            "legacy" => up = above(vm, u),
            t if t.starts_with("legacy ") => return t.into(),
            _ => break,
        }
    }
    "normal".into()
}
fn sibling(vm: &mut Vm, k: Key, name: &str) -> Rc<str> {
    cascade::value(vm, k, props::id(name))
}

/// Whether a property says how thick a line is that has a style as well.
pub fn is_line_width(name: &str) -> bool {
    name.ends_with("-width")
        && name != "border-image-width"
        && (name.starts_with("border-") || name.starts_with("outline-"))
}
/// How thick the lines in gaps are, one after the other. They are as thick as
/// they are said to be without a style too.
fn rule_widths(p: u16, t: &str, b: &Base) -> String {
    let t = rewrite(t, |c| match c.next()? {
        Token::Ident(w) if &**w != "auto" => {
            Some(line_width(&w.to_ascii_lowercase(), b.zoom, &b.env))
        }
        _ => None,
    });
    whole_lines(&in_range(p, resolve_math(&t, &b.env)))
}
/// How far letters lean, no more than half way round, and not at all when they
/// stand upright.
fn slanted(by: &str) -> String {
    let (n, unit) = v::single(by).unwrap_or((14.0, "deg".into()));
    let one = v::unit(&unit).map_or(1.0, |u| v::canonical(u.0).1);
    // What is written has six places, of which turning it leaves four.
    let turn = (n * one * 1e4).round() / 1e4;
    match turn == 0.0 || turn.is_nan() {
        true => "normal".into(),
        false => format!("oblique {}deg", number(turn.clamp(-90.0, 90.0))),
    }
}
/// Lines as thick as they can be drawn, with none that is less than one.
fn whole_lines(t: &str) -> String {
    rewrite(t, |c| match c.next()? {
        Token::Dimension(n, _) if n.value > 0.0 => {
            Some(v::dimension(n.value.floor().max(1.0), "px"))
        }
        _ => None,
    })
}
/// How thick a line is, whether or not it is drawn. The words are no lengths
/// that `zoom` has been at yet.
pub fn line_width(t: &str, zoom: f64, env: &Env) -> String {
    let word = match t {
        "thin" => 1.0,
        "medium" => 3.0,
        "thick" => 5.0,
        t => return resolve_math(t, env),
    };
    number(word * zoom) + "px"
}
/// Arithmetic may come to a number that the property does not take. It is
/// brought to the nearest that it does.
fn in_range(p: u16, t: String) -> String {
    let read = |t: &str| super::decl::parse(props::Prop::Long(p), t);
    let fits = |t: &str| read(t).is_some();
    if let Some(all) = read(&t) {
        return match &all[..] {
            // Whole numbers are only so large.
            [(_, one)] if !t.contains(|c: char| !(c.is_ascii_digit() || c == '-')) => {
                one.shown().into()
            }
            _ => t,
        };
    }
    if let Some(t) = only_where_needed(&t, fits) {
        return t;
    }
    let near = |low: f64, whole: bool| {
        super::grammar::rewrite(&t, |cur| {
            let (n, u) = match cur.peek()? {
                Token::Number(n) => (n.value, ""),
                Token::Percent(n) => (n.value, "%"),
                Token::Dimension(n, u) => (n.value, v::unit(u)?.0),
                // What is still to be worked out is left alone.
                Token::Function(f) if v::is_math(f) => {
                    let from = cur.at;
                    let all = cur.toks;
                    cur.at = v::close_of(all, from) + 1;
                    let to = all.get(cur.at - 1).map_or(t.len(), |t| t.to);
                    cur.at = cur.at.min(all.len());
                    return Some(t[all[from].from..to].into());
                }
                _ => return None,
            };
            cur.at += 1;
            let n = if whole { (n + 0.5).floor() } else { n };
            Some(v::dimension(n.max(low), u))
        })
    };
    let tries = [
        (f64::NEG_INFINITY, true),
        (0.0, false),
        (1.0, false),
        (0.0, true),
        (1.0, true),
    ];
    let mut tries = tries.into_iter().map(|(low, whole)| near(low, whole));
    tries.find(|t| fits(t)).unwrap_or(t)
}

/// Where some of the numbers may be below nothing and others may not, only the
/// latter are brought up to it.
fn only_where_needed(t: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    const MANY: usize = 32;
    let raised = |spared: &dyn Fn(usize) -> bool| {
        let mut many = 0;
        let text = super::grammar::rewrite(t, |cur| {
            let (n, u) = match cur.peek()? {
                Token::Number(n) => (n.value, ""),
                Token::Percent(n) => (n.value, "%"),
                Token::Dimension(n, u) => (n.value, v::unit(u)?.0),
                _ => return None,
            };
            if n >= 0.0 {
                return None;
            }
            many += 1;
            cur.at += 1;
            Some(v::dimension(if spared(many - 1) { n } else { 0.0 }, u))
        });
        (text, many)
    };
    let (none_below, many) = raised(&|_| false);
    if !(2..=MANY).contains(&many) || !fits(&none_below) {
        return None;
    }
    let spared: Vec<bool> = (0..many).map(|i| fits(&raised(&|k| k == i).0)).collect();
    let (text, _) = raised(&|k| spared.get(k).copied().unwrap_or(false));
    fits(&text).then_some(text)
}

/// A value that lies between others, or beyond them, brought to the nearest
/// that the property takes and written in its shortest form.
pub fn within(p: u16, t: &str) -> String {
    let t = in_range(p, t.to_string());
    let read = super::decl::parse(props::Prop::Long(p), &t);
    match read.as_deref() {
        Some([(_, one)]) => one.shown().to_string(),
        _ => t,
    }
}

/// What a given value comes to on an element.
pub fn value(vm: &mut Vm, k: Key, p: u16, t: &str, from: &str, b: &Base) -> String {
    let long = props::long(p);
    let name = long.name;
    let around = Around {
        current: b.color,
        dark: b.dark,
    };
    let larger;
    let t = match b.zoom == 1.0 {
        true => t,
        false => {
            larger = match name {
                "transform" => zoomed_moves(t, b.zoom),
                "stroke-width" | "stroke-dasharray" | "stroke-dashoffset" => {
                    zoomed_lines(t, b.zoom)
                }
                _ => zoomed(t, b.zoom),
            };
            &larger
        }
    };
    let accented;
    let t = match super::accent::is_in(t) && name != "color" {
        false => t,
        true => {
            accented = super::accent::filled(vm, k, name, t);
            &accented
        }
    };
    match name {
        "font-size" => return number(b.env.em) + "px",
        "color" => return b.color.write(),
        "font-weight" => return number(b.weight),
        "line-height" => {
            return match v::single(&resolve_math(t, &b.env)) {
                Some((n, u)) if u.is_empty() => number(n.max(0.0) * b.env.em) + "px",
                _ => line_height(t, &b.env).map_or(t.into(), |n| number(n.max(0.0)) + "px"),
            };
        }
        "math-depth" => return b.depth.to_string(),
        "d" if t != "none" => {
            let inner = t.split_once('"').and_then(|t| t.1.rsplit_once('"'));
            let steps = inner.map(|t| crate::svg::shape::steps(t.0).0);
            // All points are told from where the path begins to count.
            let all = crate::svg::shape::absolute(&steps.unwrap_or_default());
            return format!("path(\"{}\")", crate::svg::shape::joined(&all));
        }
        "display" => return display(vm, k, t),
        "scroll-marker-group" if matches!(t, "before" | "after") => return format!("{t} links"),
        "position" if !matches!(t, "absolute" | "fixed") && k.1 == 0 => {
            // What lies over the page is not in line with anything in it.
            if crate::popover::in_top_layer(page(vm), k.0) {
                return "absolute".into();
            }
        }
        // Only what opens something over the page can say this, and no style.
        "overlay" => {
            let is_over = k.1 == 0 && crate::popover::is_raised(page(vm), k.0);
            return if is_over { "auto" } else { "none" }.into();
        }
        "float" if t != "none" => {
            if matches!(&*sibling(vm, k, "position"), "absolute" | "fixed") {
                return "none".into();
            }
        }
        "content" if t == "normal" && k.1 != 0 => {
            let which = cascade::pseudo_name(vm, k.1);
            if which.is_some_and(|w| matches!(&*w.name, "before" | "after")) {
                return "none".into();
            }
        }
        "overflow-x" | "overflow-y" => {
            // One that scrolls makes the other one scroll as well, if that is
            // not told to cut off.
            let other = if name == "overflow-x" {
                "overflow-y"
            } else {
                "overflow-x"
            };
            if t == "visible" {
                let other = given_word(vm, k, other);
                if !matches!(&*other, "visible" | "clip") {
                    return "auto".into();
                }
            }
        }
        "text-align" if t == "match-parent" => {
            let mut up = above(vm, k);
            while let Some(u) = up.filter(|u| &*given_word(vm, *u, "text-align") == "match-parent")
            {
                up = above(vm, u);
            }
            let Some(u) = up else {
                return "start".into();
            };
            // The head of a column is in the middle, unless something around it
            // says where text goes. That is what this word is there for the
            // styles that every page has.
            if k.1 == 0 && page(vm).dom.is_html(k.0, &kobo_dom::local_name!("th")) {
                let around = sibling(vm, u, "text-align");
                return match &*around {
                    "start" => "center".into(),
                    a => a.into(),
                };
            }
            let direction = sibling(vm, u, "direction");
            return match (&*sibling(vm, u, "text-align"), &*direction) {
                ("start", "rtl") | ("end", "ltr") => "right".into(),
                ("start" | "end", _) => "left".into(),
                (a, _) => a.into(),
            };
        }
        "justify-items" if t == "legacy" => return outer_legacy(vm, k),
        // The newer words for the same two sides, which say that these are not
        // only for flexible boxes.
        "align-content" | "align-items" | "align-self" | "justify-content" | "justify-items"
        | "justify-self"
            if t.contains("flex-") =>
        {
            return t.replace("flex-", "flow-");
        }
        "word-spacing" if t == "normal" => return "0px".into(),
        _ if name.starts_with("corner-") => {
            return format!("superellipse({})", number(super::grammar::bend(t)));
        }
        // As long as time tells how far it is, that is as good as nothing.
        "animation-duration" if t.contains("auto") => {
            if &*sibling(vm, k, "animation-timeline") == "auto" {
                return t.replace("auto", "0s");
            }
        }
        "letter-spacing" if matches!(t, "0px" | "0") => return "normal".into(),
        "font-stretch" => {
            let known = [
                ("ultra-condensed", "50%"),
                ("extra-condensed", "62.5%"),
                ("condensed", "75%"),
                ("semi-condensed", "87.5%"),
                ("normal", "100%"),
                ("semi-expanded", "112.5%"),
                ("expanded", "125%"),
                ("extra-expanded", "150%"),
                ("ultra-expanded", "200%"),
            ];
            if let Some(k) = known.iter().find(|k| k.0 == t) {
                return k.1.into();
            }
            return as_length(t, true);
        }
        "min-width" | "min-height" | "min-block-size" | "min-inline-size" if t == "auto" => {
            // Only what is laid out by a flexible box or a grid keeps it.
            let mut up = above(vm, k);
            let mut display = up.map(|u| given_word(vm, u, "display"));
            while display.as_deref() == Some("contents") {
                up = up.and_then(|u| above(vm, u));
                display = up.map(|u| given_word(vm, u, "display"));
            }
            let is_item = !matches!(&*sibling(vm, k, "position"), "absolute" | "fixed")
                && !matches!(&*sibling(vm, k, "display"), "contents" | "none");
            let keeps = is_item && display.is_some_and(|d| has_items(&d));
            let keeps =
                (keeps || &*sibling(vm, k, "aspect-ratio") != "auto") && cascade::is_shown(vm, k.0);
            return if keeps { "auto" } else { "0px" }.into();
        }
        // What may be left out while nobody sees it keeps the size it had.
        "contain-intrinsic-width"
        | "contain-intrinsic-height"
        | "contain-intrinsic-block-size"
        | "contain-intrinsic-inline-size"
            if !t.starts_with("auto") && &*sibling(vm, k, "content-visibility") == "auto" =>
        {
            return format!("auto {}", in_range(p, resolve_math(t, &b.env)));
        }
        // The short words for them all.
        "contain" => {
            return match t {
                "layout style paint" => "content",
                "size layout style paint" => "strict",
                t => t,
            }
            .into()
        }
        "transform" if t != "none" => {
            let t = resolve_math(t, &b.env);
            return super::matrix::of(&t).unwrap_or(t);
        }
        "zoom" => {
            let t = resolve_math(t, &b.env);
            // Nothing at all has always meant that all stays as it is.
            return number(match v::single(&t) {
                Some((n, _)) if n <= 0.0 => 1.0,
                Some((n, u)) => n / if u == "%" { 100.0 } else { 1.0 },
                None => 1.0,
            });
        }
        "scale" if t != "none" => {
            let t = resolve_math(t, &b.env);
            let one = |w: &String| match v::single(w) {
                // What has no end is the largest number as it is written, and
                // not a share of it.
                Some((n, u)) if u == "%" && n.abs() < LARGEST * 0.99 => number(n / 100.0),
                Some((n, u)) if u == "%" => number(n),
                _ => w.clone(),
            };
            let all: Vec<String> = super::decl::words(&t).iter().map(one).collect();
            return all.join(" ");
        }
        "rotate" if t != "none" => return super::shorter::turn(&resolve_math(t, &b.env)),
        _ => {}
    }
    if name.ends_with("-rule-width") {
        return rule_widths(p, t, b);
    }
    if is_line_width(name) {
        if !name.starts_with("outline") && !is_drawn(vm, k, name) {
            return "0px".into();
        }
        let t = in_range(p, line_width(t, b.zoom, &b.env));
        return match name.starts_with("outline") {
            true => whole_lines(&t),
            false => t,
        };
    }
    let t = if t.bytes().any(|c| c.is_ascii_digit()) || t.contains("calc(") {
        let worked_out = resolve_math(t, &b.env);
        match t.contains('(') && t != worked_out {
            true => in_range(p, worked_out),
            false => worked_out,
        }
    } else {
        t.to_string()
    };
    let t = if long.colored() {
        colors(&t, &around)
    } else {
        t
    };
    let t = match name {
        "box-shadow" | "text-shadow" if t != "none" => shadows(&t, name, &around),
        "filter" | "backdrop-filter" if t.contains("drop-shadow(") => super::shorter::functions(
            &t,
            |n| n == "drop-shadow",
            |n, all| format!("{n}({})", shadows(all, "filter", &around)),
        ),
        _ => t,
    };
    let t = addresses(&t, from);
    let is_shape = match name {
        "clip-path" | "offset-path" | "object-view-box" => true,
        "shape-outside" => !crate::boxes::beside::is_picture(&t),
        _ => false,
    };
    if is_shape {
        return shape(&t, &b.env);
    }
    // What goes without saying is not said.
    let t = match name {
        "filter" | "backdrop-filter" => return super::shorter::filters(&t, true),
        _ => super::shorter::pictures(&t, true),
    };
    match name {
        // Tags go by their names, and the last of those that are alike counts.
        "font-feature-settings" | "font-variation-settings" if t != "normal" => {
            let tag = |s: &str| s.get(..6).unwrap_or(s).to_string();
            let mut all: Vec<(String, &str)> = Vec::new();
            for one in super::decl::commas(&t).into_iter().rev() {
                let one = one.trim();
                all.push((tag(one), one));
            }
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all.dedup_by(|b, a| a.0 == b.0);
            let all: Vec<&str> = all.iter().map(|a| a.1).collect();
            all.join(", ")
        }
        "font-size-adjust" if t.ends_with("from-font") => {
            let of = match &t[..t.len() - 9] {
                "cap-height " => "1cap",
                "ch-width " => "1ch",
                "ic-width " | "ic-height " => "1ic",
                _ => "1ex",
            };
            let one = v::single(&resolve_math(of, &b.env)).map_or(b.env.em, |n| n.0);
            let share = (one / b.env.em.max(f64::MIN_POSITIVE) * 1e4).round() / 1e4;
            t.replace("from-font", &number(share))
        }
        "letter-spacing" if t == "0px" => "normal".into(),
        "font-style" => match t.strip_prefix("oblique ") {
            Some(by) => slanted(by),
            None => t,
        },
        "position-area" => super::areas::computed(&t),
        "font-size-adjust" => match t.rsplit_once(' ') {
            Some((of, n)) if n.starts_with('-') => format!("{of} 0"),
            None if t.starts_with('-') => "0".into(),
            _ => t,
        },
        // Which shape is usual goes by the way of the lines.
        "text-emphasis-style" if matches!(&*t, "filled" | "open") => {
            let usual = match b.env.vertical {
                true => "sesame",
                false => "circle",
            };
            match &*t {
                "open" => format!("open {usual}"),
                _ => usual.into(),
            }
        }
        "text-decoration-thickness" | "text-underline-offset" | "flex-basis" => {
            let share = t
                .strip_prefix("calc(")
                .and_then(|t| t.strip_suffix("% + 0px)"));
            share.map_or(t.clone(), |n| format!("{n}%"))
        }
        "text-decoration-inset" if t.contains("% + 0px)") => {
            let one = |t: &String| {
                let share = t
                    .strip_prefix("calc(")
                    .and_then(|t| t.strip_suffix("% + 0px)"));
                share.map_or(t.clone(), |n| format!("{n}%"))
            };
            let mut all: Vec<String> = super::decl::words(&t).iter().map(one).collect();
            all.dedup();
            all.join(" ")
        }
        "animation-timing-function" | "transition-timing-function" if t.contains('(') => {
            let one = |t: &str| super::easing::Easing::written(t).unwrap_or(t.into());
            let all: Vec<String> = super::decl::commas(&t).into_iter().map(one).collect();
            all.join(", ")
        }
        "animation-range-start" | "animation-range-end" => super::decl::range(name, &t),
        "grid-row-start" | "grid-row-end" | "grid-column-start" | "grid-column-end" => {
            super::decl::grid_line(t)
        }
        // The two may be told either way round.
        "grid-lanes-direction" => match t.strip_suffix(" track-reverse fill-reverse") {
            Some(way) => format!("{way} fill-reverse track-reverse"),
            None => t,
        },
        "offset-anchor" | "offset-position" if t == "auto" || t == "normal" => t,
        "offset-anchor" | "offset-position" => places(&t, name),
        "offset-rotate" => match t.strip_prefix("reverse") {
            // The other way round is half a turn.
            Some(rest) => {
                let by = v::single(rest.trim()).map_or(0.0, |b| b.0);
                format!("auto {}deg", number(by + 180.0))
            }
            None => t,
        },
        "background-position-x"
        | "background-position-y"
        | "object-position"
        | "perspective-origin"
        | "transform-origin"
        | "-webkit-mask-position-x"
        | "-webkit-mask-position-y"
        | "mask-position" => {
            let t = places(&t, name);
            match t.strip_suffix(" 0px") {
                // How near it is is only said when it is not where the page is.
                Some(flat) if name == "transform-origin" && super::decl::words(&t).len() == 3 => {
                    flat.into()
                }
                _ => t,
            }
        }
        // Lines and shapes of drawings say plain numbers for pixels.
        "stroke-dashoffset" => as_length(&t, false),
        "stroke-width" | "r" | "rx" | "ry" | "perspective" => as_length(&t, true),
        "stroke-dasharray" => {
            let all: Vec<String> = t.split(", ").map(|d| as_length(d, true)).collect();
            all.join(", ")
        }
        "opacity"
        | "flood-opacity"
        | "stop-opacity"
        | "fill-opacity"
        | "stroke-opacity"
        | "shape-image-threshold" => match v::single(&t) {
            Some((n, u)) => number((if u == "%" { n / 100.0 } else { n }).clamp(0.0, 1.0)),
            None => t,
        },
        _ => t,
    }
}
/// Shadows with the color and the lengths that they may leave out.
fn shadows(t: &str, name: &str, around: &Around) -> String {
    let least = if name == "box-shadow" { 4 } else { 3 };
    let one = |part: &str| {
        let is_length = |w: &String| {
            let f = w.split_once('(');
            v::single(w).is_some() || f.is_some_and(|f| v::is_math(f.0))
        };
        let (mut lengths, rest): (Vec<_>, Vec<_>) =
            super::decl::words(part).into_iter().partition(is_length);
        while lengths.len() < least {
            lengths.push("0px".into());
        }
        // Nothing is less blurred than not at all.
        if v::single(&lengths[2]).is_some_and(|n| n.0 < 0.0) {
            lengths[2] = "0px".into();
        }
        let (inset, color): (Vec<_>, Vec<_>) = rest.into_iter().partition(|w| w == "inset");
        let color = color.into_iter().next();
        let color = color.unwrap_or_else(|| around.current.write());
        let all = std::iter::once(color).chain(lengths).chain(inset);
        all.collect::<Vec<_>>().join(" ")
    };
    let all: Vec<String> = super::decl::commas(t).into_iter().map(one).collect();
    all.join(", ")
}
/// Whether there is a line, by the name of its width.
fn is_drawn(vm: &mut Vm, k: Key, width: &str) -> bool {
    let style = width.replace("-width", "-style");
    !matches!(&*sibling(vm, k, &style), "none" | "hidden")
}
/// A plain number as pixels. `is_size` is for what cannot be below nothing.
fn as_length(t: &str, is_size: bool) -> String {
    let least = if is_size { 0.0 } else { f64::NEG_INFINITY };
    match v::single(t) {
        Some((n, u)) if u.is_empty() => number(n.max(least)) + "px",
        Some((n, u)) if n < least => number(least) + &u,
        _ => t.into(),
    }
}
/// A word as it was given, without what it comes to because of another one.
fn given_word(vm: &mut Vm, k: Key, name: &str) -> Rc<str> {
    cascade::given(vm, k, props::id(name))
}
/// A shape whose places are percentages, and boxes said in another way as the
/// `inset()` they are.
fn shape(t: &str, env: &Env) -> String {
    let all = super::decl::words(t).into_iter().map(|w| {
        let Some((name, args)) = w.split_once('(') else {
            return w;
        };
        let args = args.strip_suffix(')').unwrap_or(args);
        let words = super::decl::words(args);
        match name {
            "ray" | "circle" | "ellipse" => {
                let place = words.iter().position(|w| w == "at");
                let (size, place) = words.split_at(place.unwrap_or(words.len()));
                // No circle is smaller than a dot.
                let is_ray = name == "ray";
                let size = size.iter().map(|w| match v::single(w) {
                    Some((n, u)) if n < 0.0 && !is_ray => number(0.0) + &u,
                    _ => w.clone(),
                });
                let mut all: Vec<String> = size.collect();
                if let [at, place @ ..] = place {
                    all.push(at.clone());
                    all.push(places(&place.join(" "), "object-position"));
                }
                format!("{name}({})", all.join(" "))
            }
            "xywh" | "rect" => {
                let end = words.iter().position(|w| w == "round");
                let (box_, round) = words.split_at(end.unwrap_or(words.len()));
                let [a, b, c, d] = box_ else { return w };
                let from_far = |t: &str| match t {
                    "auto" => "0%".into(),
                    "0px" => "100%".into(),
                    t => resolve_math(&format!("calc(100% - ({t}))"), env),
                };
                let sum = |a: &String, b: &String| match (&**a, &**b) {
                    ("0px", x) | (x, "0px") => x.to_string(),
                    _ => format!("{a} + {b}"),
                };
                let near = |t: &str| match t {
                    "auto" => "0%".to_string(),
                    t => t.into(),
                };
                let four = match name {
                    "rect" => [near(a), from_far(b), from_far(c), near(d)],
                    _ => [
                        b.clone(),
                        from_far(&sum(a, c)),
                        from_far(&sum(b, d)),
                        a.clone(),
                    ],
                };
                let mut args = super::decl::sides(&four);
                for w in round {
                    args.push(' ');
                    args += w;
                }
                format!("inset({args})")
            }
            "shape" => {
                let steps = super::decl::commas(args).into_iter();
                let steps: Vec<String> = steps.map(|s| points(&super::decl::words(s))).collect();
                format!("shape({})", steps.join(", "))
            }
            _ => w,
        }
    });
    all.collect::<Vec<_>>().join(" ")
}
/// A step of a `shape()` with percentages for the names of places.
fn points(words: &[String]) -> String {
    let is_named = |w: &String| {
        let sides = ["left", "right", "top", "bottom", "center"];
        sides.contains(&&**w) || w.starts_with("x-") || w.starts_with("y-")
    };
    let is_line = words.first().is_some_and(|w| w == "hline" || w == "vline");
    let name = if is_line { "-x" } else { "object-position" };
    // A place goes from one of these words to the next.
    let is_between = |w: &String| ["from", "to", "by", "with", "/", "of", "rotate"].contains(&&**w);
    let mut out: Vec<String> = Vec::new();
    for part in words.split_inclusive(is_between) {
        let (place, end) = match part.split_last() {
            Some((w, before)) if is_between(w) => (before, Some(w)),
            _ => (part, None),
        };
        match place.iter().any(is_named) {
            true => out.push(places(&place.join(" "), name)),
            false => out.extend(place.iter().cloned()),
        }
        out.extend(end.cloned());
    }
    out.join(" ")
}
/// Words for places as percentages.
pub fn places(t: &str, name: &str) -> String {
    // One of the two sides on its own, or both.
    let is_one = name.ends_with("-x") || name.ends_with("-y");
    let one = |w: &str| match w {
        "left" | "top" | "x-start" | "y-start" => "0%".to_string(),
        "center" => "50%".into(),
        "right" | "bottom" | "x-end" | "y-end" => "100%".into(),
        w => w.into(),
    };
    let from = |side: &str, by: &String| match (side, v::single(by)) {
        ("left" | "top", _) => by.clone(),
        // From the far side, `right 10px`.
        (_, Some((n, u))) if u == "%" => number(100.0 - n) + "%",
        (_, Some((n, u))) if n < 0.0 => format!("calc(100% + {}{u})", number(-n)),
        (_, Some((0.0, _))) => "100%".into(),
        _ => format!("calc(100% - {by})"),
    };
    let is_side = |w: &str| matches!(w, "left" | "right" | "top" | "bottom");
    let out: Vec<String> = super::decl::commas(t)
        .into_iter()
        .map(|part| {
            let words = super::decl::words(part.trim());
            let mut all: Vec<String> = match &words[..] {
                [side, by] if is_one && is_side(side) && !is_side(by) && by != "center" => {
                    vec![from(side, by)]
                }
                [a, x, b, y] if !is_one && is_side(a) && is_side(b) => {
                    vec![from(a, x), from(b, y)]
                }
                w => w.iter().map(|w| one(w)).collect(),
            };
            if !is_one && all.len() == 1 {
                all.push("50%".into());
            }
            all.join(" ")
        })
        .collect();
    out.join(", ")
}
/// Whether what is in such a box is laid out as its items.
fn has_items(display: &str) -> bool {
    let all = ["flex", "grid", "grid-lanes"];
    all.contains(&display.strip_prefix("inline-").unwrap_or(display))
}
/// Whether a box lays out what is in it as a formula does.
pub fn is_formula_part(vm: &mut Vm, k: Key, display: &str) -> bool {
    let e = page(vm).dom.element(k.0);
    let is_one = k.1 == 0 && e.is_some_and(|e| e.name.ns == ns!(mathml));
    is_one && matches!(display, "math" | "inline math" | "block math")
}
/// Whether an element stands in a part of a formula.
pub fn is_formula_item(vm: &mut Vm, k: Key) -> bool {
    let mut up = above(vm, k);
    while let Some(u) = up {
        let d = given_word(vm, u, "display");
        if &*d != "contents" {
            return is_formula_part(vm, u, &d);
        }
        up = above(vm, u);
    }
    false
}
/// Boxes that float, are placed by hand or stand in a flexible box or a grid
/// are blocks, and so is the outermost.
fn display(vm: &mut Vm, k: Key, t: &str) -> String {
    if k.1 == 0 && cascade::is_form_in_table(&page(vm).dom, k.0) {
        return "none".into();
    }
    if k.1 != 0 {
        // Lines and letters are parts of a text, whatever a page calls them.
        let which = cascade::pseudo_name(vm, k.1);
        let floats = |vm: &mut Vm| &*sibling(vm, k, "float") != "none";
        match which.as_deref().map(|w| &*w.name) {
            Some("first-line") => return "inline".into(),
            Some("first-letter") if floats(vm) => return "block".into(),
            Some("first-letter") => return "inline".into(),
            Some("marker") => {
                let place = cascade::named(vm, (k.0, 0), "list-style-position");
                let is_inside = &*place == "inside";
                return if is_inside { "inline" } else { "block" }.into();
            }
            _ => {}
        }
    }
    let is_math = |vm: &mut Vm| {
        let e = page(vm).dom.element(k.0);
        k.1 == 0 && e.is_some_and(|e| e.name.ns == ns!(mathml))
    };
    let t = match t {
        // Elsewhere it is a word like `flow`.
        "math" | "inline math" if !is_math(vm) => "inline",
        "block math" if !is_math(vm) => "block",
        "-webkit-box" | "-webkit-inline-box"
            if &*given_word(vm, k, "-webkit-box-orient") == "vertical"
                && &*given_word(vm, k, "continue") != "normal" =>
        {
            match t {
                "-webkit-box" => "flow-root",
                _ => "inline-block",
            }
        }
        t => t,
    };
    if t == "contents" && is_math(vm) {
        // Nothing would know then what is above what.
        return "none".into();
    }
    if matches!(t, "none" | "contents") {
        // Those that have a layer of their own have a box for it as well.
        let is_apart =
            |vm: &mut Vm| above(vm, k).is_none() || crate::popover::in_top_layer(page(vm), k.0);
        return if t == "contents" && k.1 == 0 && is_apart(vm) {
            "block"
        } else {
            t
        }
        .into();
    }
    let mut up = above(vm, k);
    let is_root = up.is_none() && page(vm).dom.is_element(k.0);
    if k.1 != 0 && cascade::pseudo_name(vm, k.1).is_some_and(|w| w.steers()) {
        // The box it goes into is not that of its element, and only the layout
        // knows which one it is.
        up = None;
    }
    let mut block = is_root
        || matches!(&*sibling(vm, k, "position"), "absolute" | "fixed")
        || &*sibling(vm, k, "float") != "none";
    while let (false, Some(u)) = (block, up) {
        let d = given_word(vm, u, "display");
        if &*d == "contents" {
            up = above(vm, u);
            continue;
        }
        block = has_items(&d);
        break;
    }
    if !block {
        // Lines that go another way cannot be a part of the one around them.
        return match up {
            Some(u) if t == "inline" && has_other_lines(vm, k, u) => "inline-block",
            _ => t,
        }
        .into();
    }
    as_block(t).into()
}
/// The `display` of something that has a line of its own.
pub fn as_block(t: &str) -> &str {
    match t {
        "inline"
        | "inline-block"
        | "run-in"
        | "table-row-group"
        | "table-header-group"
        | "table-footer-group"
        | "table-row"
        | "table-cell"
        | "table-column-group"
        | "table-column"
        | "table-caption"
        | "ruby-base"
        | "ruby-text"
        | "ruby-base-container"
        | "ruby-text-container" => "block",
        "inline-table" => "table",
        "inline-flex" => "flex",
        "inline-grid" => "grid",
        "inline-grid-lanes" => "grid-lanes",
        "-webkit-inline-box" => "-webkit-box",
        "ruby" => "block ruby",
        "math" => "block math",
        t => t,
    }
}
/// Whether an element says of itself that its lines go another way than those
/// of the one around it.
fn has_other_lines(vm: &mut Vm, k: Key, up: Key) -> bool {
    if cascade::is_taken_over(vm, k, props::id("writing-mode")) {
        return false;
    }
    let e = page(vm).dom.element(k.0);
    if e.is_some_and(|e| e.name.ns == ns!(svg)) {
        return false;
    }
    let way = |b: Rc<Base>| (b.mode.vertical, b.mode.block_from_far, b.mode.upward);
    way(cascade::base(vm, k)) != way(cascade::base(vm, up))
}
/// What a value taken over from outside comes to, which for a few is not the
/// same.
pub fn inherited(vm: &mut Vm, k: Key, p: u16, outer: Rc<str>) -> Rc<str> {
    inherited_as(vm, k, p, outer, k)
}
/// The same where the element `k` says something else of the property itself,
/// so that it has to be asked of `said` how it was said further out.
pub fn inherited_as(vm: &mut Vm, k: Key, p: u16, outer: Rc<str>, said: Key) -> Rc<str> {
    let mut outer = outer;
    let Some(up) = above(vm, k) else {
        return outer;
    };
    let is_colored = props::long(p).colored() && props::long(p).name != "color";
    if is_colored {
        // The color of the text is taken over as those words, and is that of
        // this element then.
        let b = cascade::base(vm, k);
        if cascade::base(vm, up).color != b.color {
            let given = cascade::given(vm, k, p);
            if given.contains("currentcolor") {
                return value(vm, k, p, &given, "", &b).into();
            }
        }
    }
    // Lengths as if there were no zoom are what is taken over.
    let (own, around) = (cascade::zoom(vm, k), cascade::zoom(vm, up));
    if own != around {
        outer = match props::long(p).name {
            "transform" => zoomed_moves(&outer, own / around),
            _ => zoomed(&outer, own / around),
        }
        .into();
    }
    match props::long(p).name {
        "display" => display(vm, k, &outer).into(),
        "overlay" => {
            let b = cascade::base(vm, k);
            value(vm, k, p, "none", "", &b).into()
        }
        "font-size" | "color" | "font-weight" => outer,
        "line-height" => {
            // A number is taken over as such, and only then becomes a length.
            let b = cascade::base(vm, k);
            if &*outer == "normal" {
                return outer;
            }
            let times = |t: &str| v::single(t).filter(|n| n.1.is_empty()).map(|n| n.0);
            match said == k {
                true => (number(b.env.lh) + "px").into(),
                false => times(&cascade::given(vm, said, p))
                    .map_or(outer, |n| (number(n * b.env.em) + "px").into()),
            }
        }
        // A line that is not drawn has no width, but tells what it was given.
        name if name.starts_with("border-") && is_line_width(name) => {
            if !is_drawn(vm, k, name) {
                return "0px".into();
            }
            let (t, at) = cascade::given_at(vm, said, p);
            let b = cascade::base(vm, at);
            let t = match b.zoom == 1.0 {
                true => t,
                false => zoomed(&t, b.zoom).into(),
            };
            let t = line_width(&t, b.zoom, &b.env);
            let t = match own == b.zoom {
                true => t,
                false => zoomed(&t, own / b.zoom),
            };
            in_range(p, t).into()
        }
        _ => outer,
    }
}
/// Lengths alone, for whoever needs a number.
pub fn pixels(t: &str) -> Option<f64> {
    match v::single(t)? {
        (n, u) if u == "px" => Some(n),
        _ => None,
    }
}

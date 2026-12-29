//! From the value a declaration gives to the one a script reads: lengths in
//! pixels, colors as numbers, words that stand for others replaced.

use super::cascade::{self, above, Base, Key};
use super::color::{Around, Color};
use super::grammar::{resolve_math, rewrite};
use super::props;
use super::value::{self as v, number, Env};
use crate::page::page;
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
fn zoomed(t: &str, by: f64) -> String {
    rewrite(t, |c| match c.next()? {
        Token::Dimension(n, u) => match v::unit(u)? {
            ("em" | "ex" | "ch" | "cap" | "ic" | "lh", _) => None,
            (u, v::Kind::Length) => Some(number(n.value * by) + u),
            _ => None,
        },
        _ => None,
    })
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
        _ => v::single(&resolve_math(
            t,
            &Env {
                em: 0.0,
                rem: 0.0,
                lh: 0.0,
                rlh: 0.0,
                width: 0.0,
                height: 0.0,
                letters: Default::default(),
                root_letters: Default::default(),
                around: [0.0; 2],
            },
        ))
        .map_or(400.0, |n| n.0.clamp(1.0, 1000.0)),
    }
}
/// A text with all colors in it as numbers.
pub fn colors(t: &str, around: &Around) -> String {
    rewrite(t, |c| {
        let color = match c.peek()? {
            Token::Ident(_) | Token::Hash(..) | Token::Function(_) => Color::read(c)?,
            _ => return None,
        };
        Some(color.resolve(around)?.write())
    })
}
fn addresses(t: &str, base: &str) -> String {
    if !t.contains("url(") || base.is_empty() {
        return t.into();
    }
    rewrite(t, |c| {
        let s = match c.peek()? {
            Token::Url(s) => {
                c.at += 1;
                s.to_string()
            }
            Token::Function(f) if f.eq_ignore_ascii_case("url") => match c.enter()?.next()? {
                Token::Str(s) => s.to_string(),
                _ => return None,
            },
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
        out.push(')');
        Some(out)
    })
}

fn sibling(vm: &mut Vm, k: Key, name: &str) -> Rc<str> {
    cascade::value(vm, k, props::id(name))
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
            larger = zoomed(t, b.zoom);
            &larger
        }
    };
    match name {
        "font-size" => return number(b.env.em) + "px",
        "color" => return b.color.write(),
        "font-weight" => return number(b.weight),
        "line-height" => {
            return match v::single(&resolve_math(t, &b.env)) {
                Some((n, u)) if u.is_empty() => number(n * b.env.em) + "px",
                _ => line_height(t, &b.env).map_or(t.into(), |n| number(n) + "px"),
            };
        }
        "math-depth" => return b.depth.to_string(),
        "display" => return display(vm, k, t),
        "position" if !matches!(t, "absolute" | "fixed") && k.1 == 0 => {
            // What lies over the page is not in line with anything in it.
            if crate::popover::in_top_layer(page(vm), k.0) {
                return "absolute".into();
            }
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
            // One that scrolls makes the other one scroll as well.
            let other = if name == "overflow-x" {
                "overflow-y"
            } else {
                "overflow-x"
            };
            if matches!(t, "visible" | "clip") {
                let other = given_word(vm, k, other);
                if !matches!(&*other, "visible" | "clip") {
                    return if t == "visible" { "auto" } else { "hidden" }.into();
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
            let direction = sibling(vm, u, "direction");
            return match (&*sibling(vm, u, "text-align"), &*direction) {
                ("start", "rtl") | ("end", "ltr") => "right".into(),
                ("start" | "end", _) => "left".into(),
                (a, _) => a.into(),
            };
        }
        "word-spacing" if t == "normal" => return "0px".into(),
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
        }
        "min-width" | "min-height" | "min-block-size" | "min-inline-size" if t == "auto" => {
            // Only what is laid out by a flexible box or a grid keeps it.
            let up = above(vm, k).map(|u| given_word(vm, u, "display"));
            let keeps = up.is_some_and(|d| d.ends_with("flex") || d.ends_with("grid"));
            let keeps =
                (keeps || &*sibling(vm, k, "aspect-ratio") != "auto") && cascade::is_shown(vm, k.0);
            return if keeps { "auto" } else { "0px" }.into();
        }
        "transform" if t != "none" => {
            let t = resolve_math(t, &b.env);
            return super::matrix::of(&t).unwrap_or(t);
        }
        "zoom" => {
            let t = resolve_math(t, &b.env);
            return number(match v::single(&t) {
                Some((n, u)) => n.max(0.0) / if u == "%" { 100.0 } else { 1.0 },
                None => 1.0,
            });
        }
        "scale" if t != "none" => {
            let t = resolve_math(t, &b.env);
            let one = |w: &String| match v::single(w) {
                Some((n, u)) if u == "%" => number(n / 100.0),
                _ => w.clone(),
            };
            let all: Vec<String> = super::decl::words(&t).iter().map(one).collect();
            return all.join(" ");
        }
        "rotate" if t != "none" => return super::shorter::turn(&resolve_math(t, &b.env)),
        _ => {}
    }
    if name.ends_with("-width")
        && name != "border-image-width"
        && (name.starts_with("border-")
            || name.starts_with("outline-")
            || name.starts_with("column-rule"))
    {
        let style = format!("{}style", &name[..name.len() - "width".len()]);
        let style = sibling(vm, k, &style);
        if matches!(&*style, "none" | "hidden") && !name.starts_with("outline") {
            return "0px".into();
        }
        // These are no lengths that `zoom` has been at yet.
        let word = match t {
            "thin" => 1.0,
            "medium" => 3.0,
            "thick" => 5.0,
            t => return resolve_math(t, &b.env),
        };
        return number(word * b.zoom) + "px";
    }
    let t = if t.bytes().any(|c| c.is_ascii_digit()) || t.contains("calc(") {
        resolve_math(t, &b.env)
    } else {
        t.to_string()
    };
    let t = if long.colored() {
        colors(&t, &around)
    } else {
        t
    };
    let t = addresses(&t, from);
    if matches!(name, "clip-path" | "offset-path" | "shape-outside") {
        return shape(&t, &b.env);
    }
    // What goes without saying is not said.
    let t = match name {
        "filter" | "backdrop-filter" => return super::shorter::filters(&t, true),
        _ => super::shorter::pictures(&t, true),
    };
    match name {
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
        | "mask-position" => places(&t, name),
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
                    t => resolve_math(&format!("calc(100% - ({t}))"), env),
                };
                let near = |t: &str| match t {
                    "auto" => "0%".to_string(),
                    t => t.into(),
                };
                let four = match name {
                    "rect" => [near(a), from_far(b), from_far(c), near(d)],
                    _ => [
                        b.clone(),
                        from_far(&format!("{a} + {c}")),
                        from_far(&format!("{b} + {d}")),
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
            _ => w,
        }
    });
    all.collect::<Vec<_>>().join(" ")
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
/// Boxes that float, are placed by hand or stand in a flexible box or a grid
/// are blocks, and so is the outermost.
fn display(vm: &mut Vm, k: Key, t: &str) -> String {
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
    let mut block = is_root
        || matches!(&*sibling(vm, k, "position"), "absolute" | "fixed")
        || &*sibling(vm, k, "float") != "none";
    while let (false, Some(u)) = (block, up) {
        let d = given_word(vm, u, "display");
        if &*d == "contents" {
            up = above(vm, u);
            continue;
        }
        block = d.ends_with("flex") || d.ends_with("grid");
        break;
    }
    if !block {
        return t.into();
    }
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
        | "ruby-text-container" => "block".into(),
        "inline-table" => "table".into(),
        "inline-flex" => "flex".into(),
        "inline-grid" => "grid".into(),
        "-webkit-inline-box" => "-webkit-box".into(),
        "ruby" => "block ruby".into(),
        "math" => "block math".into(),
        t => t.into(),
    }
}
/// What a value taken over from outside comes to, which for a few is not the
/// same.
pub fn inherited(vm: &mut Vm, k: Key, p: u16, outer: Rc<str>) -> Rc<str> {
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
        outer = zoomed(&outer, own / around).into();
    }
    match props::long(p).name {
        "display" => display(vm, k, &outer).into(),
        "font-size" | "color" | "font-weight" => outer,
        "line-height" => {
            // A number is taken over as such, and only then becomes a length.
            let b = cascade::base(vm, k);
            if &*outer == "normal" {
                return outer;
            }
            (number(b.env.lh) + "px").into()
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

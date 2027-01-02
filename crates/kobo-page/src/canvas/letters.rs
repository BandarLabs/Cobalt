//! Text on a canvas: what the properties of the context say of it, how wide it
//! is, and where it goes.

use super::path::flat;
use super::{this, State, METRICS};
use crate::css::cascade;
use crate::css::compute;
use crate::css::decl::Block;
use crate::css::value::{self, number, Env, Kind};
use crate::fonts::read;
use crate::fonts::{self, Words};
use crate::idl::{need, new_object};
use crate::page::page;
use kobo_dom::NodeId;
use kobo_flow::style::Font;
use kobo_js::{Call, Res, Value, Vm};
use kobo_paint::canvas::{self, FillRule, Transform};
use kobo_paint::scene::{Image, Rect};
use std::cell::RefCell;
use std::collections::HashMap;

/// What text is written in before a script says anything.
pub const USUAL: &str = "10px sans-serif";

/// Whether a value hangs on more than itself, which nothing on a canvas may.
pub fn is_borrowed(text: &str) -> bool {
    let word = text.trim();
    let all = ["inherit", "initial", "unset", "revert", "revert-layer"];
    let functions = ["var(", "env(", "attr(", "if("];
    all.iter().any(|w| w.eq_ignore_ascii_case(word))
        || (text.contains('(') && {
            let text = text.to_ascii_lowercase();
            functions.iter().any(|f| text.contains(f))
        })
}
/// What lengths come to on the canvas of an element: those of its styles, or
/// for one without a place the usual ones.
fn around(vm: &mut Vm, element: Option<NodeId>) -> Env {
    let element = element.filter(|&n| cascade::is_styled(vm, n));
    if let Some(n) = element {
        return cascade::base(vm, (n, 0)).env;
    }
    let (width, height) = (page(vm).options.width, page(vm).options.height);
    Env {
        em: 10.0,
        rem: 16.0,
        lh: 12.0,
        rlh: 19.2,
        width: f64::from(width),
        height: f64::from(height),
        letters: Default::default(),
        root_letters: Default::default(),
        around: [f64::from(width), f64::from(height)],
        vertical: false,
    }
}
/// A font as the context tells it, with its size in pixels. `None` for a text
/// that names none.
pub fn named(vm: &mut Vm, element: Option<NodeId>, text: &str) -> Option<String> {
    if is_borrowed(text) {
        return None;
    }
    let mut b = Block::default();
    if !b.set("font", text, false) {
        return None;
    }
    let family = b.value("font-family");
    let is_free = |f: &str| {
        let words = [
            "inherit",
            "initial",
            "unset",
            "revert",
            "revert-layer",
            "default",
        ];
        !words.iter().any(|w| w.eq_ignore_ascii_case(f.trim()))
    };
    if family.is_empty() || !family.split(',').all(is_free) {
        return None;
    }
    let env = around(vm, element);
    let size = compute::font_size(&b.value("font-size"), &env);
    let mut out = String::new();
    let mut add = |t: &str| {
        out.push_str(t);
        out.push(' ');
    };
    for name in ["font-style", "font-variant-caps"] {
        match &*b.value(name) {
            "" | "normal" => {}
            t => add(t),
        }
    }
    match compute::font_weight(&b.value("font-weight"), 400.0) {
        400.0 => {}
        700.0 => add("bold"),
        w => add(&number(w)),
    }
    match &*b.value("font-stretch") {
        "" | "normal" | "100%" => {}
        t => add(t),
    }
    add(&format!("{}px", number(size)));
    out.push_str(&family);
    Some(out)
}
/// A length as the context tells it, in the unit it was told in.
pub fn length(text: &str) -> Option<String> {
    let (n, unit) = value::single(text)?;
    if unit.is_empty() {
        return (n == 0.0).then(|| "0px".into());
    }
    let is_length = value::unit(&unit).is_some_and(|u| u.1 == Kind::Length);
    (is_length && n.is_finite()).then(|| number(n) + &unit)
}

/// The font that the context has now. A chart writes a hundred words in one of
/// a few fonts, so those that were read are kept.
fn font(vm: &mut Vm, now: &State, element: Option<NodeId>) -> Font {
    thread_local! {
        static ALL: RefCell<HashMap<String, Font>> = RefCell::default();
    }
    let text = now.text(vm, "font").unwrap_or_else(|| USUAL.into());
    let known = ALL.with_borrow(|all| all.get(&text).cloned());
    let mut font = known.unwrap_or_else(|| {
        let made = read::shorthand(&text, 10.0).unwrap_or_default();
        ALL.with_borrow_mut(|all| {
            if all.len() >= 64 {
                all.clear();
            }
            all.insert(text, made.clone());
        });
        made
    });
    let said = ["fontVariantCaps", "fontStretch", "fontKerning"].map(|n| now.text(vm, n));
    if said.iter().flatten().any(|t| t != "normal" && t != "auto") {
        let [caps, stretch, kerning] = said;
        let old = font.details.take();
        read::more(&mut font, |name| {
            let own = match name {
                "font-variant-caps" => &caps,
                "font-stretch" => &stretch,
                "font-kerning" => &kerning,
                _ => &None,
            };
            own.as_deref().unwrap_or("normal").into()
        });
        // What the font itself asked for comes first, and this counts more.
        if let (Some(old), Some(new)) = (&old, &mut font.details) {
            let mut both = (**new).clone();
            both.features.splice(..0, old.features.iter().copied());
            *new = std::rc::Rc::new(both);
        }
        font.details = font.details.or(old);
    }
    let forms = forms(vm, now, element);
    if !forms.is_empty() {
        let mut details = font.details.as_deref().cloned().unwrap_or_default();
        details.forms = forms;
        font.details = Some(std::rc::Rc::new(details));
    }
    for (room, name) in [&mut font.letter, &mut font.word]
        .into_iter()
        .zip(["letterSpacing", "wordSpacing"])
    {
        let Some(text) = now.text(vm, name) else {
            continue;
        };
        let em = f64::from(font.size);
        let env = Env {
            em,
            lh: em * 1.2,
            ..around(vm, None)
        };
        *room = compute::share(&text, &env, 0.0).unwrap_or(0.0) as f32;
    }
    font
}
/// The language whose forms of the letters are wanted: the one that the context
/// was told, or else that of the text around the canvas.
fn forms(vm: &mut Vm, now: &State, element: Option<NodeId>) -> &'static str {
    match now.text(vm, "lang") {
        Some(t) if t != "inherit" => return read::forms_of(&t),
        _ => {}
    }
    let Some(n) = element else { return "" };
    let p = page(vm);
    let own = crate::focus::flat_ancestors(p, n)
        .find_map(|a| p.dom.attr(a, &kobo_dom::local_name!("lang")));
    own.map_or("", |t| read::forms_of(&t.to_str()))
}
fn is_leftward(vm: &mut Vm, now: &State, element: Option<NodeId>) -> bool {
    match now.text(vm, "direction").as_deref() {
        Some("rtl") => true,
        Some("ltr") => false,
        _ => element.is_some_and(|n| crate::css::value(vm, n, "direction") == "rtl"),
    }
}

/// A text ready to be drawn or measured.
struct Line {
    words: Words,
    /// How much of its width is before the point it is drawn at.
    part: f32,
    /// How far below that point the letters stand.
    down: f32,
}
/// Reuse the string the VM already produced for ordinary text. NUL must
/// neither draw a missing glyph nor advance the pen, even in fallback fonts.
fn spaced(mut text: String) -> String {
    if text.bytes().any(|b| b < b' ') {
        text.retain(|c| c != '\0');
        if text.contains(['\t', '\n', '\r', '\x0B', '\x0C']) {
            return text.replace(['\t', '\n', '\r', '\x0B', '\x0C'], " ");
        }
    }
    text
}
/// How much of a text is before the point it is drawn at.
fn part_before(vm: &mut Vm, now: &State, leftward: bool) -> f32 {
    match now.text(vm, "textAlign").as_deref() {
        Some("center") => 0.5,
        Some("right") => 1.0,
        Some("end") if !leftward => 1.0,
        None | Some("start") if leftward => 1.0,
        _ => 0.0,
    }
}
/// How far below that point its letters stand, by how far a square of the
/// font's size reaches up and down and where the other lines are.
fn below_point(
    vm: &mut Vm,
    now: &State,
    [up, below]: [f32; 2],
    hanging: f32,
    ideographic: f32,
) -> f32 {
    match now.text(vm, "textBaseline").as_deref() {
        Some("top") => up,
        Some("hanging") => hanging,
        Some("middle") => (up - below) / 2.0,
        Some("bottom") => -below,
        Some("ideographic") => ideographic,
        _ => 0.0,
    }
}
fn line(vm: &mut Vm, now: &State, element: Option<NodeId>, text: &str) -> Option<Line> {
    let leftward = is_leftward(vm, now, element);
    let font = font(vm, now, element);
    let words = fonts::words(vm, &font, text, Some(leftward))?;
    let part = part_before(vm, now, leftward);
    let l = &words.lines;
    let down = below_point(vm, now, l.square, l.hanging, l.ideographic);
    Some(Line { words, part, down })
}
/// What a text comes to: the outline of its letters, and those signs that a
/// program lends pictures for, each with its place among the letters.
pub struct Drawing {
    pub outline: Option<canvas::Path>,
    pub pictures: Vec<(Image, Rect)>,
    pub place: Transform,
}
/// `fillText` and `strokeText`. `None` when there is nothing to draw.
pub fn drawn(vm: &mut Vm, c: &Call) -> Res<Option<Drawing>> {
    this(vm, c)?;
    need(vm, c, 3)?;
    let v = c.arg(vm, 0);
    let text = spaced(vm.to_text(v)?);
    let mut n = [0.0, 0.0, f64::INFINITY];
    for (i, n) in n.iter_mut().enumerate() {
        let v = c.arg(vm, i + 1);
        if i < 2 || !v.is_undefined() {
            *n = vm.to_number(v)?;
        }
    }
    let [x, y, most] = n;
    let context = this(vm, c)?;
    let (element, now) = (context.element(), context.now.clone());
    if !x.is_finite() || !y.is_finite() || most.is_nan() || most <= 0.0 {
        return Ok(None);
    }
    let Some(line) = line(vm, &now, element, &text) else {
        return Ok(None);
    };
    let w = &line.words;
    // One that is too wide is pressed together.
    let press = (most as f32 / w.width.max(1e-3)).min(1.0);
    let place = Transform::from_scale(press, 1.0)
        .post_translate(x as f32 - w.width * press * line.part, y as f32 + line.down)
        .post_concat(flat(&now.place));
    let by = place.sx.hypot(place.ky).max(place.kx.hypot(place.sy));
    // Pictures have no edge that a line could go along.
    let (pictures, runs) = match c.data {
        0 => w.book.apart(&w.runs, by),
        _ => (Vec::new(), w.runs.clone()),
    };
    Ok(Some(Drawing {
        outline: canvas::letters(&w.book, &runs, &place),
        pictures,
        place,
    }))
}

/// What `measureText` tells, by the numbers its names come with: how wide the
/// text is, how far the letters reach to the left, to the right, up and down,
/// the same for the font as a whole and for a square of its size, and where
/// the lines are that letters of other scripts stand on or hang from.
pub struct Metrics(pub [f64; 12]);
crate::idl::plain_data!(Metrics);

/// `measureText`
pub fn measure(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let text = spaced(vm.to_text(v)?);
    let context = this(vm, c)?;
    let (element, now) = (context.element(), context.now.clone());
    let m = match line(vm, &now, element, &text) {
        Some(l) => {
            let w = &l.words;
            let at = &w.lines;
            // The shapes are in units of the font, and coming from there leaves
            // a hair that no script expects.
            let hairless = |x: f32| (x * 4096.0).round() / 4096.0;
            let [left, top, right, bottom] = w.book.ink_of(&w.runs).map(hairless);
            let before = w.width * l.part;
            [
                w.width,
                before - left,
                right - before,
                -top - l.down,
                bottom + l.down,
                at.ascent - l.down,
                at.descent + l.down,
                at.square[0] - l.down,
                at.square[1] + l.down,
                at.hanging - l.down,
                -l.down,
                at.ideographic - l.down,
            ]
            .map(f64::from)
            // A line at its own height is at 0 and not a hair below.
            .map(|x| x + 0.0)
        }
        None => {
            let leftward = is_leftward(vm, &now, element);
            let part = f64::from(part_before(vm, &now, leftward));
            let mut m = guessed(&text, f64::from(font(vm, &now, element).size));
            let square = [m[7] as f32, m[8] as f32];
            let down = below_point(vm, &now, square, m[9] as f32, m[11] as f32);
            m[1] += m[0] * part;
            m[2] -= m[0] * part;
            // What reaches up counts from the point, and what reaches down.
            for (i, m) in m.iter_mut().enumerate().skip(3) {
                *m += f64::from(if matches!(i, 4 | 6 | 8) { down } else { -down });
            }
            m
        }
    };
    Ok(new_object(vm, &METRICS, Metrics(m)).into())
}
/// Without fonts, letters are taken to be half as wide as the font is high, and
/// those of the scripts of East Asia as wide as that.
fn guessed(text: &str, size: f64) -> [f64; 12] {
    let each = |c: char| match c as u32 {
        0x1100..=0x11ff | 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff => 1.0,
        0xff00..=0xff60 | 0x1f000..=0x3ffff => 1.0,
        _ => 0.5,
    };
    let wide = size * text.chars().map(each).sum::<f64>();
    let high = if wide > 0.0 { size } else { 0.0 };
    [
        wide,
        0.0,
        wide,
        high * 0.7,
        high * 0.2,
        size * 0.9,
        size * 0.2,
        size * 0.9 / 1.1,
        size * 0.2 / 1.1,
        size * 0.7,
        0.0,
        -size * 0.2,
    ]
}
/// The rule for filling letters.
pub const RULE: FillRule = FillRule::Winding;

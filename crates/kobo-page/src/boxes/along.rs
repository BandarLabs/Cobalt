//! Boxes that stand somewhere along a line: `offset-path` and what goes with
//! it.
//!
//! The line is in the box that an element is placed in, so where the element
//! stands by itself has to be known to say how far it is moved. A path written
//! out is the exception: that begins at the corner of the element. Movement
//! along the line is not seen here, but pages also use one to put things in a
//! circle.

use crate::css::cascade::{self, Key};
use crate::css::compute::share;
use crate::css::decl::{commas, words};
use crate::css::grammar;
use crate::css::matrix::{self, M};
use crate::css::props;
use crate::css::value::Env;
use crate::page::page;
use crate::svg::shape::{self, Outline};
use kobo_dom::token::{Token, Tokenizer};
use kobo_js::Vm;
use kobo_paint::scene::Bend;
use std::rc::Rc;

type P = [f64; 2];

/// What the matrix hangs on beside the size of the element.
#[derive(Clone, Copy, Debug, Default)]
pub struct Around {
    /// The size of the box around it, with its borders.
    pub size: P,
    /// From the top on.
    pub border: [f64; 4],
    pub padding: [f64; 4],
    /// Where the corner of the element is in it.
    pub at: P,
}
impl Around {
    /// One of its boxes, by its corner and its size.
    fn area(&self, which: Area) -> (P, P) {
        let mut off = [0.0; 4];
        for (i, off) in off.iter_mut().enumerate() {
            if which != Area::Border {
                *off += self.border[i];
            }
            if which == Area::Content {
                *off += self.padding[i];
            }
        }
        let [w, h] = self.size;
        let size = [w - off[1] - off[3], h - off[0] - off[2]];
        ([off[3], off[0]], size.map(|x| x.max(0.0)))
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Area {
    Border,
    Padding,
    Content,
}
#[derive(Clone, PartialEq, Debug)]
enum Line {
    /// A path that was written out, or that of a drawing.
    Own(Rc<Outline>),
    Ray {
        angle: f64,
        /// Up to where it goes.
        to: String,
        /// The whole element is to stay within that.
        is_contained: bool,
        from: Option<[String; 2]>,
    },
    /// A shape, still in words as it goes by the size of the box.
    Shape(String),
    /// The edge of the box, with how round its corners are.
    Edge([String; 4], [f64; 4]),
}
#[derive(Clone, PartialEq, Debug)]
enum From {
    /// The middle.
    Usual,
    /// Where the element is.
    Here,
    At([String; 2]),
}
#[derive(Clone, PartialEq, Debug)]
pub struct Along {
    line: Line,
    within: Area,
    distance: String,
    /// It looks the way the line goes.
    turns: bool,
    /// In degrees.
    angle: f64,
    /// `None` for the place that a `transform` goes about.
    anchor: Option<[String; 2]>,
    from: From,
}

/// What styles say of it. `None` without a line, and then the others say
/// nothing either.
pub fn read(vm: &mut Vm, k: Key) -> Option<Along> {
    if !cascade::names(vm, k).has(props::id("offset-path")) {
        return None;
    }
    let path = cascade::named(vm, k, "offset-path");
    let mut line = None;
    let mut within = None;
    for w in words(&path) {
        let (name, args) = match w.split_once('(') {
            Some((name, args)) => (name, args.trim_end_matches(')')),
            None => (&*w, ""),
        };
        match name {
            "none" => return None,
            "content-box" | "fill-box" => within = Some(Area::Content),
            "padding-box" => within = Some(Area::Padding),
            "border-box" | "stroke-box" | "view-box" => within = Some(Area::Border),
            "path" => {
                let d = string(args)?;
                line = Some(Line::Own(Rc::new(Outline::of_path(&d))));
            }
            "url" => line = Some(Line::Own(Rc::new(drawn(vm, k, &string(args)?)))),
            "ray" => line = Some(ray(args)),
            _ => line = Some(Line::Shape(w.clone())),
        }
    }
    let line = match line {
        Some(l) => l,
        None => {
            let (round, bent) = corners(vm, k);
            Line::Edge(round, bent)
        }
    };
    let turned = cascade::named(vm, k, "offset-rotate");
    let (mut turns, mut angle) = (false, 0.0);
    for w in words(&turned) {
        match &*w {
            "auto" => turns = true,
            "reverse" => {
                turns = true;
                angle += 180.0;
            }
            w => angle += degrees(w),
        }
    }
    let anchor = cascade::named(vm, k, "offset-anchor");
    let from = cascade::named(vm, k, "offset-position");
    Some(Along {
        line,
        within: within.unwrap_or(Area::Border),
        distance: cascade::named(vm, k, "offset-distance").to_string(),
        turns,
        angle,
        anchor: place(&words(&anchor)),
        from: match &*from {
            "normal" => From::Usual,
            "auto" => From::Here,
            t => place(&words(t)).map_or(From::Usual, From::At),
        },
    })
}
fn place(w: &[String]) -> Option<[String; 2]> {
    match w {
        [x, y] => Some([x.clone(), y.clone()]),
        _ => None,
    }
}
fn string(t: &str) -> Option<String> {
    Tokenizer::new(t).find_map(|t| match t.t {
        Token::Str(s) => Some(s.to_string()),
        _ => None,
    })
}
/// An angle in the unit it was given in. A turn too many changes nothing, but
/// the sine of a number that long would.
fn degrees(t: &str) -> f64 {
    let Some((n, unit)) = crate::css::value::single(t) else {
        return 0.0;
    };
    let n = match &*unit {
        "grad" => n * 0.9,
        "rad" => n.to_degrees(),
        "turn" => (n % 1.0) * 360.0,
        _ => n,
    };
    match n.is_finite() {
        true => n % 360.0,
        false => 0.0,
    }
}
fn ray(args: &str) -> Line {
    let mut angle = 0.0;
    let mut to = "closest-side".to_string();
    let mut is_contained = false;
    let all = words(args);
    let (said, from) = split_at_word(&all, "at");
    for w in said {
        match &**w {
            "contain" => is_contained = true,
            "sides" | "closest-side" | "farthest-side" | "closest-corner" | "farthest-corner" => {
                to = w.clone()
            }
            w => angle = degrees(w),
        }
    }
    Line::Ray {
        angle,
        to,
        is_contained,
        from: from.and_then(place),
    }
}
/// What comes before a word, and what after it if it is there.
fn split_at_word<'a>(all: &'a [String], word: &str) -> (&'a [String], Option<&'a [String]>) {
    match all.iter().position(|w| w == word) {
        Some(i) => (&all[..i], Some(&all[i + 1..])),
        None => (all, None),
    }
}
/// The line of a drawing in the same tree. One that is missing is a line
/// without length.
fn drawn(vm: &mut Vm, k: Key, address: &str) -> Outline {
    let nowhere = || Outline(vec![vec![(0.0, 0.0)]]);
    let dom = &page(vm).dom;
    let doc = dom.document(dom.node(k.0).doc);
    let own = doc.map_or("", |d| d.url.split('#').next().unwrap_or(""));
    let id = match address.split_once('#') {
        Some((of, id)) if of.is_empty() || of == own => id,
        _ => return nowhere(),
    };
    let root = dom.root(k.0);
    let found = dom.by_id(root, &id.into());
    let shapes = [
        "path", "line", "polyline", "polygon", "rect", "circle", "ellipse",
    ];
    let is_one = |n: &kobo_dom::NodeId| {
        let e = dom.element(*n);
        e.is_some_and(|e| e.name.ns == kobo_dom::ns!(svg) && shapes.contains(&&*e.name.local))
    };
    match found.filter(is_one) {
        Some(n) => shape::outline(vm, n),
        None => nowhere(),
    }
}
/// How round the corners of the box around an element are, and how they are
/// bent: see [`grammar::bend`].
fn corners(vm: &mut Vm, k: Key) -> ([String; 4], [f64; 4]) {
    let position = cascade::named(vm, k, "position");
    let is_out = matches!(&*position, "absolute" | "fixed");
    let mut at = cascade::above(vm, k);
    while let Some(up) = at {
        let holds = match is_out {
            true => &*cascade::named(vm, up, "position") != "static",
            false => !matches!(&*cascade::named(vm, up, "display"), "inline" | "contents"),
        };
        if holds {
            break;
        }
        at = cascade::above(vm, up);
    }
    let names = [
        "border-top-left-radius",
        "border-top-right-radius",
        "border-bottom-right-radius",
        "border-bottom-left-radius",
    ];
    let mut said = |n: &str| match at {
        Some(up) if cascade::names(vm, up).has(props::id(n)) => {
            Some(cascade::named(vm, up, n).to_string())
        }
        _ => None,
    };
    let round = names.map(|n| said(n).unwrap_or_else(|| "0px".into()));
    let bent = super::shapes::BENT.map(|n| said(n).map_or(1.0, |t| grammar::bend(&t)));
    (round, bent)
}

/// Works out shares of a box of some size.
pub(super) struct Room<'a> {
    pub env: &'a Env,
    pub size: P,
}
impl Room<'_> {
    fn x(&self, t: &str) -> Option<f64> {
        share(t, self.env, self.size[0])
    }
    fn y(&self, t: &str) -> Option<f64> {
        share(t, self.env, self.size[1])
    }
    fn place(&self, w: &[String]) -> Option<P> {
        let is_down = |t: &str| matches!(t, "top" | "bottom" | "y-start" | "y-end");
        let is_across = |t: &str| matches!(t, "left" | "right" | "x-start" | "x-end");
        match w {
            // These two may be said the other way round.
            [y, x] if is_down(y) || is_across(x) => Some([self.x(&word(x))?, self.y(&word(y))?]),
            [x, y] => Some([self.x(&word(x))?, self.y(&word(y))?]),
            [x] if is_down(x) => Some([self.size[0] / 2.0, self.y(&word(x))?]),
            [x] => Some([self.x(&word(x))?, self.size[1] / 2.0]),
            // `right 10px bottom 20%`
            [a, x, b, y] => {
                let [w, h] = self.size;
                let far = |side: &str, t: f64, whole: f64| match side {
                    "right" | "bottom" => whole - t,
                    _ => t,
                };
                Some([far(a, self.x(x)?, w), far(b, self.y(y)?, h)])
            }
            _ => None,
        }
    }
}
fn word(t: &str) -> String {
    match t {
        "left" | "top" | "x-start" | "y-start" => "0%",
        "center" => "50%",
        "right" | "bottom" | "x-end" | "y-end" => "100%",
        t => t,
    }
    .into()
}

/// Whether a place in a box is in what the shape of its `clip-path` leaves.
/// `margin` is what is around the box, and `zoom` enlarges a path that is
/// written out.
pub fn is_within(clip: &str, zoom: f64, env: &Env, own: &Around, margin: [f64; 4], at: P) -> bool {
    let (from, size, shape) = cut_from(clip, own, margin);
    let (x, y) = (at[0] - from[0], at[1] - from[1]);
    let Some(shape) = shape else {
        return (0.0..size[0]).contains(&x) && (0.0..size[1]).contains(&y);
    };
    let args = shape.split_once('(').map_or("", |a| a.1);
    let odd = args.trim_start().starts_with("evenodd");
    // What we cannot read hides nothing.
    outline_of(&shape, zoom, env, size).is_none_or(|o| o.takes(x, y, odd))
}
/// The rectangle around all that a `clip-path` leaves, from the corner of the
/// box: left, top, width and height. `None` for one that we cannot read.
pub fn bounds(
    clip: &str,
    zoom: f64,
    env: &Env,
    own: &Around,
    margin: [f64; 4],
) -> Option<[f64; 4]> {
    let (from, size, shape) = cut_from(clip, own, margin);
    let Some(shape) = shape else {
        return Some([from[0], from[1], size[0], size[1]]);
    };
    let all = outline_of(&shape, zoom, env, size)?;
    let mut out = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for &(x, y) in all.0.iter().flatten() {
        out = [out[0].min(x), out[1].min(y), out[2].max(x), out[3].max(y)];
    }
    let [left, top, right, bottom] = out;
    if left > right || top > bottom {
        return Some([from[0], from[1], 0.0, 0.0]);
    }
    Some([left + from[0], top + from[1], right - left, bottom - top])
}
/// Which box a `clip-path` is measured by, as its corner and its size, and the
/// shape if it says more than that.
fn cut_from(clip: &str, own: &Around, margin: [f64; 4]) -> (P, P, Option<String>) {
    let mut area = Area::Border;
    let mut shape = None;
    let (mut from, mut size) = ([0.0; 2], own.size);
    for w in words(clip) {
        match &*w {
            "content-box" | "fill-box" => area = Area::Content,
            "padding-box" => area = Area::Padding,
            "border-box" | "stroke-box" | "view-box" => {}
            "half-border-box" => {
                let half = own.border.map(|b| b / 2.0);
                from = [half[3], half[0]];
                size = [
                    (size[0] - half[1] - half[3]).max(0.0),
                    (size[1] - half[0] - half[2]).max(0.0),
                ];
            }
            "margin-box" => {
                from = [-margin[3], -margin[0]];
                size[0] += margin[1] + margin[3];
                size[1] += margin[0] + margin[2];
            }
            _ => shape = Some(w),
        }
    }
    if area != Area::Border {
        (from, size) = own.area(area);
    }
    (from, size, shape.map(|w| w.to_string()))
}
/// The outline of a shape in a box of some size.
fn outline_of(shape: &str, zoom: f64, env: &Env, size: P) -> Option<Outline> {
    if let Some(args) = shape.strip_prefix("path(") {
        let d = string(args.strip_suffix(')').unwrap_or(args)).unwrap_or_default();
        let mut line = Outline::of_path(&d);
        for p in line.0.iter_mut().flatten() {
            *p = (p.0 * zoom, p.1 * zoom);
        }
        return Some(line);
    }
    let middle = [size[0] / 2.0, size[1] / 2.0];
    outline(shape, &Room { env, size }, middle)
}

impl Along {
    /// The matrix that takes an element there, about its corner. `origin` is
    /// the place that its `transform` goes about.
    pub fn matrix(&self, env: &Env, size: P, origin: P, around: &Around) -> M {
        let anchor = match &self.anchor {
            Some([x, y]) => {
                let own = Room { env, size };
                [own.x(x).unwrap_or(0.0), own.y(y).unwrap_or(0.0)]
            }
            None => origin,
        };
        let (at, way) = self
            .place(env, size, around)
            .filter(|(at, way)| at.iter().chain([way]).all(|x| x.is_finite()))
            .unwrap_or_default();
        let by = |[x, y]: P| {
            let mut m = matrix::ONE;
            (m[12], m[13]) = (x, y);
            m
        };
        let angle = self.angle + if self.turns { way } else { 0.0 };
        let (sin, cos) = match angle.rem_euclid(360.0) {
            // Exactly, so that boxes stay on whole pixels.
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            a => a.to_radians().sin_cos(),
        };
        let mut turn = matrix::ONE;
        (turn[0], turn[1], turn[4], turn[5]) = (cos, sin, -sin, cos);
        let to = by([at[0] - origin[0], at[1] - origin[1]]);
        let back = by([origin[0] - anchor[0], origin[1] - anchor[1]]);
        matrix::times(&matrix::times(&to, &turn), &back)
    }
    /// Where on the line it is, from the corner of the element, and the way
    /// the line goes there in degrees.
    fn place(&self, env: &Env, own: P, around: &Around) -> Option<(P, f64)> {
        if let Line::Own(line) = &self.line {
            return along(line, &self.distance, env);
        }
        let (corner, size) = around.area(self.within);
        let room = Room { env, size };
        // From here on all is seen from the corner of that box.
        let here = [around.at[0] - corner[0], around.at[1] - corner[1]];
        let start = match &self.from {
            From::Usual => [size[0] / 2.0, size[1] / 2.0],
            From::Here => here,
            From::At([x, y]) => [room.x(x)?, room.y(y)?],
        };
        let (at, way) = match &self.line {
            Line::Ray {
                angle,
                to,
                is_contained,
                from,
            } => {
                let start = match from {
                    Some(p) => room.place(p)?,
                    None => start,
                };
                let (x, y) = angle.to_radians().sin_cos();
                let way = [x, -y];
                let mut long = reach(to, start, way, size);
                if *is_contained {
                    long = (long - own[0].max(own[1]) / 2.0).max(0.0);
                }
                let far = share(&self.distance, env, long)?;
                let at = [start[0] + way[0] * far, start[1] + way[1] * far];
                (at, angle - 90.0)
            }
            Line::Shape(t) => along(&outline(t, &room, start)?, &self.distance, env)?,
            Line::Edge(round, bent) => {
                let mut radii = [[0.0; 2]; 4];
                for ((r, t), bent) in radii.iter_mut().zip(round).zip(bent) {
                    *r = match *bent == f64::INFINITY {
                        // The corner itself.
                        true => [0.0; 2],
                        false => round_of(&words(t), &room)?,
                    };
                }
                let edge = bent_box([0.0, 0.0, size[0], size[1]], radii, bent);
                along(&edge, &self.distance, env)?
            }
            Line::Own(_) => return None,
        };
        Some(([at[0] - here[0], at[1] - here[1]], way))
    }
}
/// How long a ray is.
fn reach(to: &str, [x, y]: P, way: P, [w, h]: P) -> f64 {
    let sides = [x, y, w - x, h - y].map(f64::abs);
    let corners = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]].map(|c| (c[0] - x).hypot(c[1] - y));
    let least = |all: [f64; 4]| all.into_iter().fold(f64::INFINITY, f64::min);
    let most = |all: [f64; 4]| all.into_iter().fold(0.0, f64::max);
    match to {
        "farthest-side" => most(sides),
        "closest-corner" => least(corners),
        "farthest-corner" => most(corners),
        "sides" => {
            // To the edge that it meets, if it begins within the box.
            if !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y) {
                return 0.0;
            }
            let until = |from: f64, by: f64, whole: f64| match by {
                b if b.abs() < 1e-9 => f64::INFINITY,
                b if b > 0.0 => (whole - from) / b,
                b => from / -b,
            };
            until(x, way[0], w).min(until(y, way[1], h))
        }
        _ => least(sides),
    }
}
/// A place on a line and the way that goes there. A line that comes back to
/// where it began is gone round again and again, and another one ends.
fn along(line: &Outline, distance: &str, env: &Env) -> Option<(P, f64)> {
    let parts = &line.0;
    let first = parts.first()?.first()?;
    let whole = line.length();
    let far = share(distance, env, whole)?;
    let is_closed = parts.len() == 1 && parts[0].len() > 1 && parts[0].last() == Some(first);
    let far = match is_closed && whole > 0.0 {
        // All the way round is not the same as not at all.
        true if far == whole => far,
        true => far.rem_euclid(whole),
        false => far.clamp(0.0, whole),
    };
    let mut left = far;
    let mut last = ([first.0, first.1], 0.0);
    for part in parts {
        // Ends that meet have the line go on.
        let ring = is_closed && part.len() > 2;
        for (i, p) in part.windows(2).enumerate() {
            let (a, b) = (p[0], p[1]);
            let long = (b.0 - a.0).hypot(b.1 - a.1);
            if long <= 0.0 {
                continue;
            }
            let t = (left / long).min(1.0);
            let at = [a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t];
            if left <= long {
                return Some((at, way(part, i, t, ring)));
            }
            left -= long;
            last = (at, way(part, i, 1.0, ring));
        }
    }
    Some(last)
}
/// The way a line goes so far along one of its pieces. Curves were cut into
/// straight ones, and what goes along one is not to turn in steps, so that
/// between pieces with hardly a bend between them the way goes over evenly.
fn way(part: &[(f64, f64)], i: usize, t: f64, ring: bool) -> f64 {
    const BEND: f64 = 20.0;
    let pieces = part.len() - 1;
    let of = |i: usize| {
        let (a, b) = (part[i], part[i + 1]);
        (b != a).then(|| (b.1 - a.1).atan2(b.0 - a.0).to_degrees())
    };
    let own = of(i).unwrap_or(0.0);
    let turn = |other: Option<usize>| {
        let by = (of(other?)? - own + 540.0).rem_euclid(360.0) - 180.0;
        (by.abs() < BEND).then_some(by / 2.0)
    };
    let before = turn(match i {
        0 => ring.then_some(pieces - 1),
        i => Some(i - 1),
    });
    let after = turn(match i + 1 {
        i if i < pieces => Some(i),
        _ => ring.then_some(0),
    });
    // At its ends a curve bends on as it does within.
    let before = before.or(after.map(|a| -a)).unwrap_or(0.0);
    let after = after.unwrap_or(-before);
    own + before * (1.0 - t) + after * t
}

// ---- Shapes as lines ----

fn round_of(w: &[String], room: &Room) -> Option<P> {
    let y = w.get(1).or(w.first())?;
    Some([room.x(w.first()?)?.max(0.0), room.y(y)?.max(0.0)])
}
/// A box with round corners, from the end of the first corner on.
fn rounded(place: [f64; 4], radii: [P; 4]) -> Outline {
    bent_box(place, radii, &[1.0; 4])
}
/// The same with corners that need not be parts of ellipses.
fn bent_box([x, y, w, h]: [f64; 4], mut radii: [P; 4], bent: &[f64; 4]) -> Outline {
    // Two that do not have room beside each other all get smaller.
    let [a, b, c, d] = radii;
    let fits = |whole: f64, both: f64| if both > whole { whole / both } else { 1.0 };
    let by = fits(w, a[0] + b[0])
        .min(fits(w, d[0] + c[0]))
        .min(fits(h, a[1] + d[1]))
        .min(fits(h, b[1] + c[1]));
    radii.iter_mut().flatten().for_each(|r| *r *= by);
    let [a, b, c, d] = radii;
    let (far, low) = (x + w, y + h);
    let arc = |n: usize, r: P, to: P| {
        if bent[n] == 1.0 || r[0] == 0.0 || r[1] == 0.0 {
            return format!("A{} {} 0 0 1 {} {}", r[0], r[1], to[0], to[1]);
        }
        // A straight one has no points on the way, and the others have one
        // where those that go to a corner turn.
        const MANY: usize = 32;
        let many = if bent[n] == 0.0 { 1 } else { MANY };
        let bend = Bend::new(bent[n] as f32);
        let corner = [[x, y], [far, y], [far, low], [x, low]][n];
        let middle = [
            corner[0] + if n == 0 || n == 3 { r[0] } else { -r[0] },
            corner[1] + if n < 2 { r[1] } else { -r[1] },
        ];
        let mut out = String::new();
        for i in 1..=many {
            let part = i as f32 / many as f32;
            let at = bend.at(if n % 2 == 0 { part } else { 1.0 - part });
            let p = [0, 1].map(|k| middle[k] + (corner[k] - middle[k]) * f64::from(at[k]));
            out += &format!("L{} {}", p[0], p[1]);
        }
        out
    };
    let path = [
        format!("M{} {}H{}", x + a[0], y, far - b[0]),
        arc(1, b, [far, y + b[1]]),
        format!("V{}", low - c[1]),
        arc(2, c, [far - c[0], low]),
        format!("H{}", x + d[0]),
        arc(3, d, [x, low - d[1]]),
        format!("V{}", y + a[1]),
        arc(0, a, [x + a[0], y]),
        "Z".into(),
    ];
    Outline::of_path(&path.concat())
}
/// One to four values for the four sides or corners.
fn four(w: &[String]) -> Option<[&str; 4]> {
    let at = |i: usize| w.get(i).map(|w| &**w);
    let first = at(0)?;
    let second = at(1).unwrap_or(first);
    let third = at(2).unwrap_or(first);
    Some([first, second, third, at(3).unwrap_or(second)])
}
fn outline(t: &str, room: &Room, start: P) -> Option<Outline> {
    let (name, args) = t.split_once('(')?;
    let args = args.strip_suffix(')')?;
    let all = words(args);
    let [w, h] = room.size;
    match name {
        "circle" | "ellipse" => {
            let (radii, at) = split_at_word(&all, "at");
            let [x, y] = match at {
                Some(p) => room.place(p)?,
                None => start,
            };
            let one = |t: Option<&String>, i: usize| {
                let is_circle = name == "circle";
                let sides = [[x.abs(), (w - x).abs()], [y.abs(), (h - y).abs()]];
                let beside: &[P] = if is_circle { &sides } else { &sides[i..=i] };
                let beside = beside.iter().flatten().copied();
                let word = t.map_or("closest-side", |t| t);
                if matches!(word, "closest-side" | "farthest-side") {
                    return Some(match word {
                        "closest-side" => beside.fold(f64::INFINITY, f64::min),
                        _ => beside.fold(0.0, f64::max),
                    });
                }
                if matches!(word, "closest-corner" | "farthest-corner") {
                    let far = reach(word, [x, y], [0.0; 2], room.size);
                    // An ellipse keeps the shape it has with the sides.
                    let near = word == "closest-corner";
                    let side = |s: P| if near { s[0].min(s[1]) } else { s[0].max(s[1]) };
                    return Some(match is_circle {
                        true => far,
                        false => side(sides[i]) * std::f64::consts::SQRT_2,
                    });
                }
                match is_circle {
                    true => share(word, room.env, w.hypot(h) / std::f64::consts::SQRT_2),
                    false => share(word, room.env, [w, h][i]),
                }
            };
            let first = one(radii.first(), 0)?.max(0.0);
            let second = match name {
                "circle" => first,
                _ => one(radii.get(1), 1)?.max(0.0),
            };
            let ends = [x + first, x - first];
            Some(Outline::of_path(&format!(
                "M{0} {y}A{first} {second} 0 0 1 {1} {y}A{first} {second} 0 0 1 {0} {y}Z",
                ends[0], ends[1]
            )))
        }
        "polygon" => {
            let mut d = String::new();
            for p in commas(args) {
                let p = words(p.trim());
                let [x, y] = &p[..] else { continue };
                let sign = if d.is_empty() { 'M' } else { 'L' };
                d += &format!("{sign}{} {}", room.x(x)?, room.y(y)?);
            }
            Some(Outline::of_path(&(d + "Z")))
        }
        "inset" | "rect" | "xywh" => {
            let (sides, round) = split_at_word(&all, "round");
            let [left, top, right, low] = match name {
                "inset" => {
                    let [t, r, b, l] = four(sides)?;
                    [room.x(l)?, room.y(t)?, w - room.x(r)?, h - room.y(b)?]
                }
                "rect" => {
                    let [t, r, b, l] = four(sides)?;
                    let or = |t: &str, usual: f64, share: Option<f64>| match t {
                        "auto" => Some(usual),
                        _ => share,
                    };
                    let (x, y) = (or(l, 0.0, room.x(l))?, or(t, 0.0, room.y(t))?);
                    let right = or(r, w, room.x(r))?.max(x);
                    [x, y, right, or(b, h, room.y(b))?.max(y)]
                }
                _ => {
                    let [x, y, w, h] = sides else { return None };
                    let (x, y) = (room.x(x)?, room.y(y)?);
                    [x, y, x + room.x(w)?, y + room.y(h)?]
                }
            };
            let mut radii = [[0.0; 2]; 4];
            if let Some(round) = round {
                let (a, b) = split_at_word(round, "/");
                let (a, b) = (four(a)?, four(b.unwrap_or(a))?);
                for i in 0..4 {
                    radii[i] = [room.x(a[i])?.max(0.0), room.y(b[i])?.max(0.0)];
                }
            }
            let size = [(right - left).max(0.0), (low - top).max(0.0)];
            Some(rounded([left, top, size[0], size[1]], radii))
        }
        "shape" => steps(args, room),
        _ => None,
    }
}
/// What a `path()` or a `shape()` holds within a box of some size, as one line
/// around all of its parts, with the ways between them there and back.
pub fn ring(t: &str, size: P) -> Option<Vec<[f32; 2]>> {
    let (name, args) = t.get(..=t.rfind(')')?)?.split_once('(')?;
    let args = args.strip_suffix(')')?;
    let env = &crate::scene::read::plain();
    let line = match name {
        "path" => Outline::of_path(&string(args.get(args.find('"')?..)?)?),
        "shape" => steps(args, &Room { env, size })?,
        _ => return None,
    };
    let mut parts = line.0;
    parts.retain(|p| p.len() > 2);
    // One part in another is a hole when they go the other way round.
    const MANY: usize = 64;
    if args.starts_with("evenodd") && parts.len() <= MANY {
        let around = |p: &[(f64, f64)]| {
            let sides = p.iter().zip(p.iter().cycle().skip(1));
            sides.map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>() > 0.0
        };
        let ways: Vec<bool> = (0..parts.len())
            .map(|i| {
                let (x, y) = parts[i][0];
                let others = parts.iter().enumerate().filter(|(k, _)| *k != i);
                let holds = |p: &Vec<(f64, f64)>| Outline(vec![p.clone()]).holds(x, y);
                (others.filter(|(_, p)| holds(p)).count() % 2 == 1) == around(&parts[i])
            })
            .collect();
        let turned = parts.iter_mut().zip(ways).filter(|(_, turns)| *turns);
        turned.for_each(|(p, _)| p.reverse());
    }
    let start = *parts.first()?.first()?;
    let all = parts
        .iter()
        .flat_map(|p| p.iter().chain(p.first()).chain([&start]));
    Some(all.map(|p| [p.0 as f32, p.1 as f32]).collect())
}
/// `shape()`, whose steps are those of a path in words.
fn steps(args: &str, room: &Room) -> Option<Outline> {
    use std::fmt::Write;
    let mut d = String::new();
    // Where the last step ended, and where the part began.
    let (mut now, mut begun) = ([0.0; 2], [0.0; 2]);
    let plus = |a: P, b: P| [a[0] + b[0], a[1] + b[1]];
    for step in commas(args) {
        let all = words(step.trim());
        let all: &[String] = match all.first().map(|w| &**w) {
            Some("nonzero" | "evenodd") => &all[1..],
            _ => &all,
        };
        let Some((what, rest)) = all.split_first() else {
            continue;
        };
        if what == "close" {
            d.push('Z');
            now = begun;
            continue;
        }
        if what == "from" {
            begun = room.place(rest)?;
            now = begun;
            let _ = write!(d, "M{} {}", now[0], now[1]);
            continue;
        }
        let (how, rest) = rest.split_first()?;
        let from = if how == "by" { now } else { [0.0; 2] };
        let word_at = ["with", "of"]
            .iter()
            .find_map(|w| rest.iter().position(|r| r == w));
        let (end, more) = rest.split_at(word_at.unwrap_or(rest.len()));
        let more = more.get(1..).unwrap_or(&[]);
        let end = match &**what {
            "hline" => [from[0] + room.x(&word(end.first()?))?, now[1]],
            "vline" => [now[0], from[1] + room.y(&word(end.first()?))?],
            _ => plus(from, room.place(end)?),
        };
        // A control point is told from where the end is told from, unless it
        // says otherwise.
        let control = |w: &[String]| -> Option<P> {
            let (at, of) = split_at_word(w, "from");
            let from = match of.and_then(|w| w.first()).map(|w| &**w) {
                Some("start") => now,
                Some("end") => end,
                Some("origin") => [0.0; 2],
                _ => from,
            };
            Some(plus(from, room.place(at)?))
        };
        let mut held = String::new();
        let letter = match &**what {
            "move" => 'M',
            "line" | "hline" | "vline" => 'L',
            "curve" | "smooth" => {
                let (a, b) = split_at_word(more, "/");
                let mut many = 0;
                for p in [Some(a), b].into_iter().flatten().filter(|p| !p.is_empty()) {
                    let [x, y] = control(p)?;
                    let _ = write!(held, "{x} {y} ");
                    many += 1;
                }
                match (what == "curve", many) {
                    (true, 2) => 'C',
                    (true, _) => 'Q',
                    (false, 0) => 'T',
                    (false, _) => 'S',
                }
            }
            "arc" => {
                let is_long = |w: &&String| share(w, room.env, 1.0).is_some();
                let round = &more[..more.iter().take_while(is_long).count()];
                let radii = match round {
                    [r] => {
                        let [w, h] = room.size;
                        let across = w.hypot(h) / std::f64::consts::SQRT_2;
                        [share(r, room.env, across)?; 2]
                    }
                    _ => round_of(round, room)?,
                };
                let has = |t: &str| more.iter().any(|w| w == t);
                let turned = split_at_word(more, "rotate").1;
                let turned = turned.and_then(|t| t.first()).map_or(0.0, |t| degrees(t));
                let _ = write!(
                    held,
                    "{} {} {turned} {} {} ",
                    radii[0],
                    radii[1],
                    u8::from(has("large")),
                    u8::from(has("cw"))
                );
                'A'
            }
            _ => return None,
        };
        let _ = write!(d, "{letter}{held}{} {}", end[0], end[1]);
        now = end;
        if what == "move" {
            begun = now;
        }
    }
    Some(Outline::of_path(&d))
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};

    fn place(style: &str) -> String {
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0}}#a{{position:relative;width:200px;height:100px}}\
             #b{{position:absolute;left:10px;top:20px;width:20px;height:10px;{style}}}</style>\
             <div id=a><div id=b></div></div>"
        );
        let options = Options {
            width: 536,
            height: 600,
            book: Some(std::rc::Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(&html);
        p.end();
        let said = p.eval(
            "(() => { let r = b.getBoundingClientRect(); \
             return [r.x, r.y, r.width, r.height].map(Math.round).join() })()",
        );
        said.expect("it answers").trim_matches('"').to_string()
    }
    #[test]
    fn a_way_is_told_without_what_goes_without_saying() {
        use crate::svg::shape::written_out;
        let path = written_out("m10,20 30-5zM.50 1");
        assert_eq!(path.as_deref(), Some("m 10 20 l 30 -5 Z M 0.5 1"));
        for wrong in ["", "L 1 2", "M 1", "M 1 2 A 1 2 3", "M 1 2 z 3", "M 1 2 é"] {
            assert_eq!(written_out(wrong), None, "{wrong}");
        }
    }
    #[test]
    fn a_control_point_is_told_from_where_it_says() {
        let bend = |from: &str| {
            let t = format!("shape(from 10px 10px, curve by 40px 0px with 0px 20px {from}, close)");
            let all = super::ring(&t, [100.0, 100.0]).unwrap_or_default();
            all.iter().fold(0.0f32, |low, p| low.max(p[1]))
        };
        // Halfway between the ends and the point that bends it.
        assert!((bend("") - 20.0).abs() < 0.5, "{}", bend(""));
        assert!((bend("from end") - 20.0).abs() < 0.5);
        assert!((bend("from origin") - 15.0).abs() < 0.5);
    }
    #[test]
    fn the_edge_of_a_box_goes_along_its_corners_as_they_are_bent() {
        let long = |bent: f64| {
            let place = [0.0, 0.0, 100.0, 100.0];
            super::bent_box(place, [[50.0; 2]; 4], &[bent; 4]).length()
        };
        assert!((long(0.0) - 200.0 * std::f64::consts::SQRT_2).abs() < 0.01);
        assert!((long(f64::NEG_INFINITY) - 400.0).abs() < 0.01);
        // One that goes inwards is as long as the usual one.
        assert!((long(-1.0) - long(1.0)).abs() < 0.5);
    }
    #[test]
    fn a_path_begins_at_the_corner_of_what_goes_along_it() {
        let to = "offset-path:path('M 0 0 H 50 V 50');offset-distance:100%;";
        // Its middle is there, and it looks down as the path does.
        assert_eq!(place(to), "55,60,10,20");
        let still = format!("{to}offset-rotate:0deg;offset-anchor:0 0");
        assert_eq!(place(&still), "60,70,20,10");
    }
    #[test]
    fn a_ring_is_laid_out_in_the_box_around() {
        let ring = "offset-path:circle(40px at 100px 50px);offset-rotate:0deg;";
        assert_eq!(place(&format!("{ring}offset-distance:0")), "130,45,20,10");
        assert_eq!(place(&format!("{ring}offset-distance:25%")), "90,85,20,10");
        // It looks along the ring, and not along a piece of a line in it.
        let turned = "offset-path:circle(40px at 100px 50px);offset-distance:0";
        assert_eq!(place(turned), "135,40,10,20");
        // More than once round goes on.
        assert_eq!(place(&format!("{ring}offset-distance:150%")), "50,45,20,10");
    }
    #[test]
    fn a_ray_goes_as_far_as_the_side_it_is_told() {
        let ray = "offset-path:ray(90deg farthest-side);offset-distance:50%;";
        assert_eq!(place(ray), "140,45,20,10");
        let from = "offset-path:ray(180deg sides at 0 0);offset-distance:100%;offset-rotate:0deg";
        assert_eq!(place(from), "-10,95,20,10");
    }
    #[test]
    fn what_a_page_says_wrong_moves_nothing_and_breaks_nothing() {
        for t in [
            "offset-path:url(#none)",
            "offset-path:circle(0px at 1e30px 1e30px);offset-distance:1e30%",
            "offset-path:shape(from 0 0, close);offset-distance:50%",
            "offset-path:path('M 1e300 0 L -1e300 1e300');offset-distance:-1e300px",
            "offset-path:ray(1e30turn);offset-distance:calc(infinity * 1px)",
        ] {
            place(t);
        }
        assert_eq!(
            place("offset-path:ray(90px);offset-distance:9px"),
            "10,20,20,10"
        );
    }
}

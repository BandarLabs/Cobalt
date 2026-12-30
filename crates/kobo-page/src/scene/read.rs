//! Computed values, which are text, as the numbers a painter wants.

use crate::css::color::{self, Around, Color as Written, Rgba, Space, BLACK};
use crate::css::compute;
use crate::css::value::{self as v, tokens, Cur, Env};
use kobo_dom::token::{Num, Tok, Token};
use kobo_paint::scene::{Brush, Color, Rect};
use std::rc::Rc;

pub const CLEAR: Color = Color([0; 4]);

/// A length that may hang on the size of something.
#[derive(Clone, Debug, PartialEq)]
pub enum Size {
    Auto,
    /// So many pixels and a share of the whole.
    Sum(f32, f32),
    /// One that takes more working out than a sum.
    Text(Rc<str>),
}
pub const NONE: Size = Size::Sum(0.0, 0.0);
impl Size {
    pub fn of(&self, whole: f32) -> f32 {
        match self {
            Size::Auto => 0.0,
            Size::Sum(px, part) => px + part * whole,
            Size::Text(t) => {
                compute::share(t, &plain(), f64::from(whole)).map_or(0.0, |x| x as f32)
            }
        }
    }
    pub fn is_auto(&self) -> bool {
        *self == Size::Auto
    }
}
/// Lengths are in pixels by the time they are read here.
pub(crate) fn plain() -> Env {
    Env {
        em: 16.0,
        rem: 16.0,
        lh: 18.0,
        rlh: 18.0,
        width: 0.0,
        height: 0.0,
        letters: Default::default(),
        root_letters: Default::default(),
        around: [0.0; 2],
        vertical: false,
    }
}

pub fn px(t: &str) -> f32 {
    let n = t.strip_suffix("px").and_then(|n| n.parse().ok());
    n.or_else(|| compute::pixels(t).map(|x| x as f32))
        .filter(|x: &f32| x.is_finite())
        .unwrap_or(0.0)
}
pub fn number(t: &str) -> Option<f32> {
    t.parse().ok().filter(|x: &f32| x.is_finite())
}
pub fn size(t: &str) -> Option<Size> {
    let toks = tokens(t);
    let mut c = Cur::new(&toks);
    let s = read_size(&mut c)?;
    c.done().then_some(s)
}
pub fn read_size(c: &mut Cur) -> Option<Size> {
    let at = c.at;
    let s = match c.next()? {
        Token::Dimension(n, u) if u.eq_ignore_ascii_case("px") => Size::Sum(n.value as f32, 0.0),
        Token::Number(n) if n.value == 0.0 => NONE,
        Token::Percent(n) => Size::Sum(0.0, n.value as f32 / 100.0),
        Token::Ident(w) if w.eq_ignore_ascii_case("auto") => Size::Auto,
        Token::Function(f) if v::is_math(&f.to_ascii_lowercase()) => {
            c.at = at;
            let inner = c.enter()?;
            sum(inner).unwrap_or_else(|| Size::Text(written(&c.toks[at..c.at]).into()))
        }
        _ => {
            c.at = at;
            return None;
        }
    };
    Some(s)
}
/// `50% + 10px`, which is what most sums come to.
fn sum(mut c: Cur) -> Option<Size> {
    let (mut px, mut part) = (0.0, 0.0);
    let mut sign = 1.0;
    loop {
        match c.next()? {
            Token::Dimension(n, u) if u.eq_ignore_ascii_case("px") => px += sign * n.value as f32,
            Token::Percent(n) => part += sign * n.value as f32 / 100.0,
            _ => return None,
        }
        sign = match c.next() {
            None => return Some(Size::Sum(px, part)),
            Some(Token::Delim('+')) => 1.0,
            Some(Token::Delim('-')) => -1.0,
            _ => return None,
        };
    }
}
/// Tokens as text again.
fn written(toks: &[kobo_dom::token::Tok]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for t in toks {
        let _ = match &t.t {
            Token::Ident(s) => write!(out, "{s} "),
            Token::Function(s) => write!(out, "{s}("),
            Token::Number(n) => write!(out, "{} ", n.value),
            Token::Percent(n) => write!(out, "{}% ", n.value),
            Token::Dimension(n, u) => write!(out, "{}{u} ", n.value),
            Token::Delim(c) => write!(out, "{c} "),
            Token::Comma => write!(out, ", "),
            Token::Open(c) | Token::Close(c) => write!(out, "{c} "),
            _ => Ok(()),
        };
    }
    out
}

pub fn read_color(c: &mut Cur) -> Option<Color> {
    read_rgba(c).map(|c| shown(&c))
}
/// A color with all that was said about it.
fn read_rgba(c: &mut Cur) -> Option<Rgba> {
    let around = Around {
        current: BLACK,
        dark: false,
    };
    let at = c.at;
    let rgba = Written::read(c).and_then(|w| w.resolve(&around));
    if rgba.is_none() {
        c.at = at;
    }
    rgba
}
/// A color as a screen shows it.
fn shown(rgba: &Rgba) -> Color {
    let rgb = rgba.to(Space::Rgb);
    let byte = |x: Option<f64>, by: f64| (x.unwrap_or(0.0) * by).round().clamp(0.0, 255.0) as u8;
    Color([
        byte(rgb.parts[0], 1.0),
        byte(rgb.parts[1], 1.0),
        byte(rgb.parts[2], 1.0),
        byte(rgb.alpha, 255.0),
    ])
}
/// Assign rule colors to the gaps. Reserve fixed values on both sides of
/// an auto repeat. Never expand a CSS repeat beyond the actual gap count.
pub fn rule_colors(text: &str, count: usize, fallback: Color) -> Vec<Color> {
    use crate::css::decl::commas;
    let mut fixed = Vec::with_capacity(count);
    let mut auto = None;
    for entry in commas(text) {
        if fixed.len() == count {
            break;
        }
        let Some(args) = entry
            .strip_prefix("repeat(")
            .and_then(|s| s.strip_suffix(')'))
        else {
            fixed.push(color(entry).unwrap_or(fallback));
            continue;
        };
        let fields = commas(args);
        let values: Vec<_> = fields[1..]
            .iter()
            .map(|s| color(s).unwrap_or(fallback))
            .collect();
        if fields[0] == "auto" {
            auto = Some((fixed.len(), values));
        } else {
            let copies = fields[0].parse::<usize>().unwrap_or(count);
            let n = copies.saturating_mul(values.len()).min(count - fixed.len());
            fixed.extend(values.into_iter().cycle().take(n));
        }
    }
    if let Some((at, values)) = auto {
        let n = count - fixed.len();
        fixed.splice(at..at, values.into_iter().cycle().take(n));
    }
    let period = fixed.len();
    for i in period..count {
        fixed.push(if period == 0 {
            fallback
        } else {
            fixed[i % period]
        });
    }
    fixed
}

pub fn color(t: &str) -> Option<Color> {
    // The spelling nearly all of them have.
    if let Some(inner) = t.strip_prefix("rgb(").and_then(|t| t.strip_suffix(')')) {
        let mut n = inner.split(", ").map(str::parse::<u8>);
        if let (Some(Ok(r)), Some(Ok(g)), Some(Ok(b)), None) =
            (n.next(), n.next(), n.next(), n.next())
        {
            return Some(Color([r, g, b, 255]));
        }
    }
    // How a canvas keeps them.
    if let Some(all) = t.strip_prefix('#').filter(|h| h.len() == 6) {
        let is_hex = all.bytes().all(|b| b.is_ascii_hexdigit());
        if let (true, Ok(n)) = (is_hex, u32::from_str_radix(all, 16)) {
            let [_, r, g, b] = n.to_be_bytes();
            return Some(Color([r, g, b, 255]));
        }
    }
    let toks = tokens(t);
    let mut c = Cur::new(&toks);
    read_color(&mut c)
}
pub fn is_clear(c: Color) -> bool {
    c.0[3] == 0
}

/// The parts of a list with commas between them.
pub fn parts<'t, 'a>(toks: &'t [kobo_dom::token::Tok<'a>]) -> Vec<Cur<'t, 'a>> {
    let mut out = Vec::new();
    let mut nest = v::Nest::default();
    let mut from = 0;
    for (i, t) in toks.iter().enumerate() {
        if t.t == Token::Comma && !nest.is_open() {
            out.push(Cur::new(&toks[from..i]));
            from = i + 1;
        }
        nest.see(&t.t);
    }
    if from < toks.len() {
        out.push(Cur::new(&toks[from..]));
    }
    out
}

/// A shadow of a box or of text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub offset: [f32; 2],
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}
/// The same for text of a color of its own. `given` is what a style says,
/// maybe one further out: where that names no color, or only the color of the
/// text, it is that of this one.
pub fn shadows_of(t: &str, given: &str, own: Color) -> Vec<Shadow> {
    let toks = tokens(given);
    let has_color = |c: &Cur| {
        c.toks.iter().any(|t| match &t.t {
            Token::Hash(..) => true,
            Token::Ident(w) => {
                !w.eq_ignore_ascii_case("inset") && !w.eq_ignore_ascii_case("currentcolor")
            }
            Token::Function(f) => !v::is_math(&f.to_ascii_lowercase()),
            _ => false,
        })
    };
    let told: Vec<bool> = parts(&toks).iter().map(has_color).collect();
    if told.iter().all(|t| *t) {
        return shadows(t);
    }
    let toks = tokens(t);
    let all = parts(&toks);
    if all.len() != told.len() {
        return shadows(t);
    }
    let one = |(c, is_told): (Cur, bool)| {
        read_shadow(c).map(|s| match is_told {
            true => s,
            false => Shadow { color: own, ..s },
        })
    };
    let all = all.into_iter().zip(told).filter_map(one);
    all.filter(|s| !is_clear(s.color)).collect()
}
/// Shadows, the uppermost first.
pub fn shadows(t: &str) -> Vec<Shadow> {
    if t == "none" {
        return Vec::new();
    }
    let toks = tokens(t);
    let all = parts(&toks).into_iter().filter_map(read_shadow);
    all.filter(|s| !is_clear(s.color)).collect()
}
fn read_shadow(mut c: Cur) -> Option<Shadow> {
    let (mut color, mut inset, mut n) = (Color([0, 0, 0, 255]), false, Vec::new());
    while !c.done() {
        if c.take_word("inset") {
            inset = true;
        } else if let Some(s) = read_size(&mut c) {
            n.push(s.of(0.0));
        } else {
            color = read_color(&mut c)?;
        }
    }
    let at = |i: usize| n.get(i).copied().unwrap_or(0.0);
    (n.len() >= 2).then(|| Shadow {
        offset: [at(0), at(1)],
        blur: at(2).max(0.0),
        spread: at(3),
        color,
        inset,
    })
}

// ---- Pictures that are worked out ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reach {
    Closest,
    Farthest,
}
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    /// Degrees clockwise from the top.
    Along(f32),
    /// Towards sides or a corner: right and down are 1.
    Towards(f32, f32),
    Out {
        circle: bool,
        /// How far it goes: up to which side, or up to which corner.
        reach: Reach,
        corner: bool,
        radii: Option<[Size; 2]>,
        at: [Size; 2],
    },
    Around {
        from: f32,
        at: [Size; 2],
    },
}
#[derive(Clone, Debug, PartialEq)]
struct Stop {
    /// `None` for a mark between two colors that says where the middle is.
    color: Option<Rgba>,
    at: Option<Size>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    shape: Shape,
    stops: Vec<Stop>,
    repeats: bool,
    /// The space colors are mixed in and the way round its hues, where that is
    /// not the plain way from one red, green and blue to the next.
    way: Option<(Space, &'static str)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    None,
    Address(Rc<str>),
    Gradient(Rc<Gradient>),
}
/// One picture of `background-image` and its like. The pictures of a set are
/// meant for screens of different density; `density` is that of this one.
pub fn read_picture(c: &mut Cur, density: f32) -> Option<Picture> {
    if c.take_word("none") {
        return Some(Picture::None);
    }
    match c.peek()? {
        Token::Url(s) => {
            c.at += 1;
            return Some(Picture::Address((&**s).into()));
        }
        Token::Str(s) => {
            c.at += 1;
            return Some(Picture::Address((&**s).into()));
        }
        Token::Function(_) => {}
        _ => return None,
    }
    let name = c.function()?;
    let mut inner = c.enter()?;
    let name = name.trim_start_matches("-webkit-");
    match name {
        "url" | "src" => match inner.next()? {
            Token::Str(s) => Some(Picture::Address((&**s).into())),
            _ => None,
        },
        "image-set" => image_set(inner, density),
        // One color is a gradient that stays the same all the way.
        "image" => match read_rgba(&mut inner) {
            Some(c) => Some(Picture::Gradient(Rc::new(Gradient {
                shape: Shape::Along(180.0),
                stops: vec![Stop {
                    color: Some(c),
                    at: None,
                }],
                repeats: false,
                way: None,
            }))),
            None => read_picture(&mut inner, density),
        },
        "cross-fade" => {
            let all = parts(inner.toks);
            let last = all
                .into_iter()
                .filter_map(|mut c| read_picture(&mut c, density));
            last.last()
        }
        _ => gradient(name, inner).map(|g| Picture::Gradient(Rc::new(g))),
    }
}
fn image_set(inner: Cur, density: f32) -> Option<Picture> {
    let mut best: Option<(f32, Picture)> = None;
    for mut c in parts(inner.toks) {
        let Some(p) = read_picture(&mut c, density) else {
            continue;
        };
        let mut x = 1.0;
        while let Some(t) = c.next() {
            if let Token::Dimension(n, u) = t {
                x = n.value as f32
                    * match &*u.to_ascii_lowercase() {
                        "dpi" => 1.0 / 96.0,
                        "dpcm" => 2.54 / 96.0,
                        _ => 1.0,
                    };
            }
        }
        // The least dense one that is dense enough, or the densest.
        let better = match &best {
            None => true,
            Some((b, _)) if *b < density => x > *b,
            Some((b, _)) => x >= density && x < *b,
        };
        if better {
            best = Some((x, p));
        }
    }
    best.map(|b| b.1)
}

fn angle(t: &Token) -> Option<f32> {
    match t {
        Token::Dimension(n, u) => {
            let by = match &*u.to_ascii_lowercase() {
                "deg" => 1.0,
                "grad" => 0.9,
                "rad" => 180.0 / std::f32::consts::PI,
                "turn" => 360.0,
                _ => return None,
            };
            Some(n.value as f32 * by)
        }
        Token::Number(n) if n.value == 0.0 => Some(0.0),
        _ => None,
    }
}
/// `left 10px top 20%`, `center`, `10px 50%`: shares of the room there is.
pub fn read_place(c: &mut Cur) -> Option<[Size; 2]> {
    #[derive(Clone)]
    enum Part {
        Word(char),
        Size(Size),
    }
    let mut all: Vec<Part> = Vec::new();
    while all.len() < 4 {
        let word = c.word();
        let short = match word.as_deref() {
            Some("left") => Some('l'),
            Some("right") => Some('r'),
            Some("top") => Some('t'),
            Some("bottom") => Some('b'),
            Some("center") => Some('c'),
            _ => None,
        };
        if let Some(w) = short {
            c.at += 1;
            all.push(Part::Word(w));
        } else if word.is_none() {
            match read_size(c) {
                Some(s) => all.push(Part::Size(s)),
                None => break,
            }
        } else {
            break;
        }
    }
    if all.is_empty() {
        return None;
    }
    let half = Size::Sum(0.0, 0.5);
    let mut out: [Option<Size>; 2] = [None, None];
    let mut i = 0;
    while i < all.len() {
        let next = match all.get(i + 1) {
            Some(Part::Size(s)) if all.len() > 2 => Some(s.clone()),
            _ => None,
        };
        match &all[i] {
            Part::Word(w) => {
                let near = next.clone().unwrap_or(NONE);
                let far = match &near {
                    Size::Sum(px, part) => Size::Sum(-px, 1.0 - part),
                    s => s.clone(),
                };
                match w {
                    'l' => out[0] = Some(near),
                    'r' => out[0] = Some(far),
                    't' => out[1] = Some(near),
                    'b' => out[1] = Some(far),
                    _ => {
                        // It is for the axis no other word is about.
                        let other = all
                            .iter()
                            .enumerate()
                            .any(|(j, p)| j != i && matches!(p, Part::Word('l' | 'r')));
                        let axis = usize::from(other || (i > 0 && out[0].is_some()));
                        out[axis] = Some(half.clone());
                    }
                }
                if next.is_some() {
                    i += 1;
                }
            }
            Part::Size(s) => {
                let axis = usize::from(out[0].is_some() || i > 0);
                out[axis] = Some(s.clone());
            }
        }
        i += 1;
    }
    let [x, y] = out;
    Some([x.unwrap_or(half.clone()), y.unwrap_or(half)])
}

fn gradient(name: &str, inner: Cur) -> Option<Gradient> {
    let (repeats, name) = match name.strip_prefix("repeating-") {
        Some(n) => (true, n),
        None => (false, name),
    };
    let center = || [Size::Sum(0.0, 0.5), Size::Sum(0.0, 0.5)];
    let mut all = parts(inner.toks);
    let head = all.first_mut()?;
    let is_color = read_color(&mut head.clone()).is_some();
    let mut shape = match name {
        "linear-gradient" => Shape::Along(180.0),
        "radial-gradient" => Shape::Out {
            circle: false,
            reach: Reach::Farthest,
            corner: true,
            radii: None,
            at: center(),
        },
        "conic-gradient" => Shape::Around {
            from: 0.0,
            at: center(),
        },
        _ => return None,
    };
    let mut way = None;
    if !is_color {
        read_shape(head, &mut shape, &mut way)?;
        all.remove(0);
    }
    let conic = matches!(shape, Shape::Around { .. });
    let mut stops = Vec::new();
    for mut c in all {
        let color = read_rgba(&mut c);
        let turned = if conic {
            in_turns(&c.toks[c.at..])
        } else {
            None
        };
        if let Some(t) = &turned {
            c = Cur::new(t);
        }
        let mut places = Vec::new();
        while !c.done() {
            match read_size(&mut c) {
                Some(s) => places.push(s),
                None => return None,
            }
        }
        // One color with two places is there twice.
        if places.is_empty() {
            stops.push(Stop { color, at: None });
        }
        for p in places {
            stops.push(Stop { color, at: Some(p) });
        }
    }
    // Colors that are not told in the old ways are mixed as the eye sees them.
    let is_new = |s: &Stop| s.color.is_some_and(|c| c.space != Space::Rgb);
    if way.is_none() && stops.iter().any(is_new) {
        way = Some((Space::Oklab, "shorter"));
    }
    let way = way.filter(|w| w.0 != Space::Srgb && w.0 != Space::Rgb);
    (stops.len() >= 2 || stops.first().is_some_and(|s| s.color.is_some())).then_some(Gradient {
        shape,
        stops,
        repeats,
        way,
    })
}
/// The same with shares of a whole turn for angles, if there are any.
fn in_turns<'a>(toks: &[Tok<'a>]) -> Option<Vec<Tok<'a>>> {
    let is_angle = |t: &Tok| matches!(&t.t, Token::Dimension(..)) && angle(&t.t).is_some();
    if !toks.iter().any(is_angle) {
        return None;
    }
    let mut out = toks.to_vec();
    for t in &mut out {
        let part = match &t.t {
            Token::Dimension(n, _) => angle(&t.t).map(|a| (*n, f64::from(a) / 3.6)),
            _ => None,
        };
        if let Some((n, value)) = part {
            t.t = Token::Percent(Num { value, ..n });
        }
    }
    Some(out)
}
fn read_shape(
    c: &mut Cur,
    shape: &mut Shape,
    way: &mut Option<(Space, &'static str)>,
) -> Option<()> {
    let mut sizes = Vec::new();
    while !c.done() {
        let word = c.word();
        match (word.as_deref(), &mut *shape) {
            (Some("in"), _) => {
                c.at += 1;
                let space = color::space_named(&c.word()?)?;
                c.at += 1;
                let all = ["shorter", "longer", "increasing", "decreasing"];
                let hue = all.into_iter().find(|h| c.take_word(h));
                if hue.is_some() {
                    c.take_word("hue");
                }
                *way = Some((space, hue.unwrap_or("shorter")));
            }
            (Some("to"), Shape::Along(_) | Shape::Towards(..)) => {
                c.at += 1;
                let (mut x, mut y) = (0.0, 0.0);
                while let Some(w) = c.word() {
                    match &*w {
                        "left" => x = -1.0,
                        "right" => x = 1.0,
                        "top" => y = -1.0,
                        "bottom" => y = 1.0,
                        _ => break,
                    }
                    c.at += 1;
                }
                *shape = Shape::Towards(x, y);
            }
            (Some("at"), Shape::Out { at, .. } | Shape::Around { at, .. }) => {
                c.at += 1;
                *at = read_place(c)?;
            }
            (Some("from"), Shape::Around { from, .. }) => {
                c.at += 1;
                *from = angle(c.next()?)?;
            }
            (
                Some(w),
                Shape::Out {
                    circle,
                    reach,
                    corner,
                    ..
                },
            ) => {
                match w {
                    "circle" => *circle = true,
                    "ellipse" => *circle = false,
                    "closest-side" => (*reach, *corner) = (Reach::Closest, false),
                    "farthest-side" => (*reach, *corner) = (Reach::Farthest, false),
                    "closest-corner" => (*reach, *corner) = (Reach::Closest, true),
                    "farthest-corner" => (*reach, *corner) = (Reach::Farthest, true),
                    _ => return None,
                }
                c.at += 1;
            }
            (None, Shape::Along(a)) => *a = angle(c.next()?)?,
            (None, Shape::Out { .. }) => sizes.push(read_size(c)?),
            _ => return None,
        }
    }
    if let Shape::Out { circle, radii, .. } = shape {
        match &sizes[..] {
            [] => {}
            [r] => {
                *circle = true;
                *radii = Some([r.clone(), r.clone()]);
            }
            [x, y, ..] => *radii = Some([x.clone(), y.clone()]),
        }
    }
    Some(())
}

impl Gradient {
    /// The brush that fills a box with it.
    pub fn brush(&self, to: Rect) -> Brush {
        let ([x, y], [w, h]) = (to.at, to.size);
        match &self.shape {
            Shape::Along(_) | Shape::Towards(..) => {
                let a = match self.shape {
                    Shape::Along(a) => a.to_radians(),
                    // A corner is met by the line across the other diagonal.
                    Shape::Towards(dx, dy) if dx != 0.0 && dy != 0.0 => (dx * h).atan2(-dy * w),
                    Shape::Towards(dx, dy) => dx.atan2(-dy),
                    _ => 0.0,
                };
                let (s, c) = a.sin_cos();
                let length = (w * s).abs() + (h * c).abs();
                let middle = [x + w / 2.0, y + h / 2.0];
                let point = |t: f32| {
                    let d = (t - 0.5) * length;
                    [middle[0] + d * s, middle[1] - d * c]
                };
                let (stops, a, b) = self.spread(length);
                Brush::Linear {
                    from: point(a),
                    to: point(b),
                    stops,
                    repeats: self.repeats,
                }
            }
            Shape::Out {
                circle,
                reach,
                corner,
                radii,
                at,
            } => {
                let c = [at[0].of(w), at[1].of(h)];
                let radii = match radii {
                    Some([a, b]) => [a.of(w).max(0.0), b.of(h).max(0.0)],
                    None => reaching(c, [w, h], *circle, *reach, *corner),
                };
                let (stops, a, b) = self.spread(radii[0]);
                // It can only begin at its middle.
                let (stops, end) = match a == 0.0 {
                    true => (stops, b),
                    false => {
                        let moved = stops.iter().map(|s| ((a + s.0 * (b - a)) / b, s.1));
                        let moved: Vec<_> = moved.collect();
                        (within(moved), b)
                    }
                };
                Brush::Radial {
                    at: [x + c[0], y + c[1]],
                    radii: radii.map(|r| (r * end).max(0.01)),
                    stops,
                    repeats: self.repeats,
                }
            }
            Shape::Around { from, at } => {
                let (stops, a, b) = self.spread(1.0);
                let mut full: Vec<(f32, Color)> =
                    stops.iter().map(|s| (a + s.0 * (b - a), s.1)).collect();
                if self.repeats && b - a > 0.001 {
                    let one = full.clone();
                    let first = -(a / (b - a)).ceil() as i32;
                    let last = ((1.0 - a) / (b - a)).ceil() as i32;
                    full = (first..last.min(first + 400))
                        .flat_map(|i| one.iter().map(move |s| (s.0 + i as f32 * (b - a), s.1)))
                        .collect();
                }
                Brush::Conic {
                    at: [x + at[0].of(w), y + at[1].of(h)],
                    angle: from.to_radians(),
                    stops: within(full),
                    repeats: false,
                }
            }
        }
    }
    /// Colors with their places from 0 to 1 between the first and the last of
    /// them, and where those two are, for a way of this length.
    fn spread(&self, length: f32) -> (Vec<(f32, Color)>, f32, f32) {
        let share = |s: &Size| match s {
            Size::Sum(px, part) if length > 0.0 => px / length + part,
            Size::Sum(_, part) => *part,
            s if length > 0.0 => s.of(length) / length,
            _ => 0.0,
        };
        let mut at: Vec<Option<f32>> = self
            .stops
            .iter()
            .map(|s| s.at.as_ref().map(share))
            .collect();
        let n = at.len();
        at[0] = at[0].or(Some(0.0));
        at[n - 1] = at[n - 1].or(Some(1.0));
        // None comes before the one ahead of it.
        let mut most = f32::NEG_INFINITY;
        for a in at.iter_mut().flatten() {
            most = most.max(*a);
            *a = most;
        }
        let mut i = 0;
        while i < n {
            if at[i].is_some() {
                i += 1;
                continue;
            }
            let end = (i..n).find(|&j| at[j].is_some()).unwrap_or(n - 1);
            let (a, b) = (at[i - 1].unwrap_or(0.0), at[end].unwrap_or(1.0));
            let steps = (end - i + 1) as f32;
            for (k, x) in at[i..end].iter_mut().enumerate() {
                *x = Some(a + (b - a) * (k + 1) as f32 / steps);
            }
            i = end;
        }
        let at: Vec<f32> = at.into_iter().map(|a| a.unwrap_or(0.0)).collect();
        let mut out: Vec<(f32, Color)> = Vec::new();
        // The last color, and a mark after it that says where the middle is.
        let mut last: Option<(f32, Rgba)> = None;
        let mut mark = None;
        for (s, &at) in self.stops.iter().zip(&at) {
            let Some(c) = s.color else {
                mark = Some(at);
                continue;
            };
            match last {
                Some((a, from)) if self.way.is_some() || mark.is_some() => {
                    self.bend(&mut out, (a, from), (at, c), mark);
                }
                _ => out.push((at, shown(&c))),
            }
            (last, mark) = (Some((at, c)), None);
        }
        if out.is_empty() {
            return (vec![(0.0, CLEAR), (1.0, CLEAR)], 0.0, 1.0);
        }
        let out = without_dark_edges(out);
        let (a, b) = (out[0].0, out[out.len() - 1].0);
        if b - a <= 1e-6 {
            // All of them in one place: one color before it and one after.
            let (first, last) = (out[0].1, out[out.len() - 1].1);
            let at = a.clamp(0.0, 1.0);
            return match self.repeats {
                true => (vec![(0.0, last), (1.0, last)], 0.0, 1.0),
                false => (
                    vec![(0.0, first), (at, first), (at, last), (1.0, last)],
                    0.0,
                    1.0,
                ),
            };
        }
        let scaled = out.iter().map(|s| ((s.0 - a) / (b - a), s.1)).collect();
        (scaled, a, b)
    }
    /// The way from one color to the next where it is not a straight one: as
    /// many colors between them as it takes for nobody to see a difference.
    fn bend(
        &self,
        out: &mut Vec<(f32, Color)>,
        (a, from): (f32, Rgba),
        (b, to): (f32, Rgba),
        mark: Option<f32>,
    ) {
        let long = b - a;
        // Halfway in color need not be halfway in place.
        let power = mark.filter(|_| long > 0.0).map(|m| {
            let middle = ((m - a) / long).clamp(0.001, 0.999);
            0.5f64.ln() / f64::from(middle).ln()
        });
        let at = |t: f64| {
            let t = power.map_or(t, |p| t.powf(p));
            shown(&color::along(
                from,
                to,
                t,
                self.way.unwrap_or((Space::Rgb, "shorter")),
            ))
        };
        let (first, end) = (at(0.0), at(1.0));
        // A part that a color leaves open is that of its neighbor, and there
        // may be another on each side.
        if out.last().map(|s| s.1) != Some(first) {
            out.push((a, first));
        }
        // A page with very many colors has them close together anyway.
        let deep = if self.stops.len() > 64 { 2 } else { 6 };
        let mut open = vec![(1.0, end, deep)];
        let (mut t, mut c) = (0.0, first);
        while let Some(&(next, there, deep)) = open.last() {
            let is_straight = [0.25, 0.5, 0.75].iter().all(|&k| {
                let (is, straight) = (at(t + (next - t) * k), mix(c, there, k as f32));
                is.0.iter().zip(straight.0).all(|(x, y)| x.abs_diff(y) <= 1)
            });
            if deep > 0 && long > 0.0 && !is_straight {
                let middle = t + (next - t) / 2.0;
                if let Some(o) = open.last_mut() {
                    o.2 = deep - 1;
                }
                open.push((middle, at(middle), deep - 1));
                continue;
            }
            open.pop();
            out.push((a + long * next as f32, there));
            (t, c) = (next, there);
        }
    }
}
/// The two radii that reach a side or a corner.
fn reaching(c: [f32; 2], size: [f32; 2], circle: bool, reach: Reach, corner: bool) -> [f32; 2] {
    let pick = |a: f32, b: f32| match reach {
        Reach::Closest => a.min(b),
        Reach::Farthest => a.max(b),
    };
    let sides: [f32; 2] = std::array::from_fn(|i| pick(c[i].abs(), (size[i] - c[i]).abs()));
    match (circle, corner) {
        (true, false) => [pick(sides[0], sides[1]); 2],
        (true, true) => [sides[0].hypot(sides[1]); 2],
        (false, false) => sides,
        // The same proportions as the one that reaches the sides.
        (false, true) => sides.map(|s| s * std::f32::consts::SQRT_2),
    }
}
/// Only what lies from 0 to 1, with the colors that are there at both ends.
fn within(all: Vec<(f32, Color)>) -> Vec<(f32, Color)> {
    let at = |t: f32| {
        let next = all.iter().position(|s| s.0 >= t);
        match next {
            None => all[all.len() - 1].1,
            Some(0) => all[0].1,
            Some(i) => {
                let ((a, from), (b, to)) = (all[i - 1], all[i]);
                mix(from, to, if b > a { (t - a) / (b - a) } else { 1.0 })
            }
        }
    };
    let mut out = vec![(0.0, at(0.0))];
    out.extend(all.iter().filter(|s| (0.0..=1.0).contains(&s.0)));
    out.push((1.0, at(1.0)));
    out
}
fn mix(a: Color, b: Color, t: f32) -> Color {
    let (x, y) = (f32::from(a.0[3]) / 255.0, f32::from(b.0[3]) / 255.0);
    let alpha = x + (y - x) * t;
    let part = |i: usize| {
        if alpha <= 0.0 {
            return b.0[i];
        }
        let c = f32::from(a.0[i]) * x * (1.0 - t) + f32::from(b.0[i]) * y * t;
        (c / alpha).round().clamp(0.0, 255.0) as u8
    };
    Color([part(0), part(1), part(2), (alpha * 255.0).round() as u8])
}
/// What is not seen has no color of its own, or the way there from white
/// would go through grey.
fn without_dark_edges(all: Vec<(f32, Color)>) -> Vec<(f32, Color)> {
    // A single transparent stop has no neighbors to borrow a color from.
    // It still paints the whole gradient.
    if all.len() < 2 || all.iter().all(|s| s.1 .0[3] != 0) {
        return all;
    }
    let mut out = Vec::with_capacity(all.len() + 2);
    let clear = |c: Color| Color([c.0[0], c.0[1], c.0[2], 0]);
    for (i, s) in all.iter().enumerate() {
        if s.1 .0[3] != 0 {
            out.push(*s);
            continue;
        }
        let before = i.checked_sub(1).map(|i| clear(all[i].1));
        let after = all.get(i + 1).map(|s| clear(s.1));
        out.extend([before, after].into_iter().flatten().map(|c| (s.0, c)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(t: &str) -> Picture {
        let toks = tokens(t);
        read_picture(&mut Cur::new(&toks), 2.0).expect("a picture")
    }
    fn brush(t: &str, w: f32, h: f32) -> Brush {
        let Picture::Gradient(g) = picture(t) else {
            panic!("no gradient")
        };
        g.brush(Rect {
            at: [0.0, 0.0],
            size: [w, h],
        })
    }
    const RED: Color = Color([255, 0, 0, 255]);
    const BLUE: Color = Color([0, 0, 255, 255]);

    #[test]
    fn a_gradient_runs_from_its_first_color_to_its_last() {
        let Brush::Linear {
            from, to, stops, ..
        } = brush("linear-gradient(to right, red 10px, blue 90%)", 100.0, 50.0)
        else {
            panic!("not linear")
        };
        assert!((from[0] - 10.0).abs() < 0.01 && (to[0] - 90.0).abs() < 0.01);
        assert_eq!(stops, [(0.0, RED), (1.0, BLUE)]);
    }
    #[test]
    fn colors_without_a_place_are_spread_evenly() {
        let Brush::Linear { stops, .. } = brush("linear-gradient(red, blue, red)", 10.0, 50.0)
        else {
            panic!("not linear")
        };
        assert_eq!(stops[1], (0.5, BLUE));
    }
    #[test]
    fn a_gradient_with_only_a_transparent_stop_stays_clear() {
        let Brush::Linear { stops, .. } = brush("linear-gradient(transparent)", 10.0, 50.0) else {
            panic!("not linear")
        };
        assert!(stops.len() >= 2);
        assert!(stops.iter().all(|stop| stop.1 == CLEAR));
    }
    #[test]
    fn white_fades_to_nothing_without_a_shade_of_grey() {
        let Brush::Linear { stops, .. } = brush(
            "linear-gradient(rgb(255, 255, 255), rgba(0, 0, 0, 0))",
            10.0,
            50.0,
        ) else {
            panic!("not linear")
        };
        assert_eq!(stops[1].1, Color([255, 255, 255, 0]));
    }
    #[test]
    fn a_picture_of_one_color_has_it_everywhere() {
        let Brush::Linear { stops, .. } = brush("image(rgb(255, 0, 0))", 10.0, 10.0) else {
            panic!("not linear")
        };
        assert!(stops.iter().all(|s| s.1 == RED));
    }
    #[test]
    fn colors_go_the_long_way_round_when_asked_to() {
        let stops = |t: &str| match brush(t, 100.0, 10.0) {
            Brush::Linear { stops, .. } => stops,
            _ => panic!("not linear"),
        };
        let long = stops("linear-gradient(to right in hsl longer hue, red, blue)");
        let near = |t: f32| long.iter().find(|s| (s.0 - t).abs() < 0.001).map(|s| s.1);
        assert_eq!(near(0.25), Some(Color([255, 255, 0, 255])));
        assert_eq!(near(0.5), Some(Color([0, 255, 0, 255])));
        // The way there does not hang on how many colors it is told with.
        let parted = "linear-gradient(to right in hsl, red, rgb(0, 255, 0), blue)";
        assert_eq!(stops(parted), long);
        // As the eye sees it, the middle is not that of the numbers.
        let seen = stops("linear-gradient(in oklab, red, blue)");
        assert!(seen.len() > 3 && seen.len() <= 65, "{}", seen.len());
    }
    #[test]
    fn angles_and_shares_of_a_turn_add_up() {
        let Brush::Conic { stops, .. } = brush(
            "conic-gradient(red calc(12.5% + 45deg), blue 90deg)",
            10.0,
            10.0,
        ) else {
            panic!("not conic")
        };
        let at = stops.iter().position(|s| s.1 == BLUE).map(|i| stops[i].0);
        assert!((at.unwrap_or(0.0) - 0.25).abs() < 0.001, "{stops:?}");
    }
    #[test]
    fn a_repeating_cone_goes_all_the_way_round() {
        let Brush::Conic { stops, .. } =
            brush("repeating-conic-gradient(red 0deg, blue 90deg)", 10.0, 10.0)
        else {
            panic!("not conic")
        };
        assert_eq!(stops.iter().filter(|s| s.1 == RED).count(), 5);
    }
    #[test]
    fn the_picture_for_this_screen_is_taken_from_a_set() {
        let p = picture("image-set(url(\"a\") 1dppx, url(\"b\") 2x, url(\"c\") 3x)");
        assert_eq!(p, Picture::Address("b".into()));
    }
    #[test]
    fn a_place_may_be_told_from_the_far_side() {
        let toks = tokens("right 10px bottom 25%");
        let p = read_place(&mut Cur::new(&toks)).expect("a place");
        assert_eq!(p, [Size::Sum(-10.0, 1.0), Size::Sum(0.0, 0.75)]);
    }
    #[test]
    fn shadows_are_read_in_the_order_they_lie() {
        let s = shadows("rgba(0, 0, 0, 0.5) 1px 2px 3px 4px, rgb(255, 0, 0) 0px 0px 0px 0px inset");
        assert_eq!((s.len(), s[0].spread, s[1].inset), (2, 4.0, true));
    }
}

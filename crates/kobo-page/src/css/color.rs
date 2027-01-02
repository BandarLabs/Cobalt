//! Colors: reading, mixing and writing them.

use super::value::{is_math, number, Calc, Cur, Env, Kind, COLOR_PARTS, MOST, PART};
use kobo_dom::token::{Num, Tok, Token};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Space {
    /// Red, green and blue from 0 to 255 written the old way, `rgb(1, 2, 3)`.
    Rgb,
    Hsl,
    Hwb,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Srgb,
    SrgbLinear,
    DisplayP3,
    DisplayP3Linear,
    A98,
    ProPhoto,
    Rec2020,
    XyzD50,
    XyzD65,
}
use Space::*;

const NAMED_SPACES: &[(&str, Space)] = &[
    ("srgb", Srgb),
    ("srgb-linear", SrgbLinear),
    ("display-p3", DisplayP3),
    ("display-p3-linear", DisplayP3Linear),
    ("a98-rgb", A98),
    ("prophoto-rgb", ProPhoto),
    ("rec2020", Rec2020),
    ("xyz-d50", XyzD50),
    ("xyz-d65", XyzD65),
    ("xyz", XyzD65),
];
const MIX_SPACES: &[(&str, Space)] = &[
    ("lab", Lab),
    ("oklab", Oklab),
    ("hsl", Hsl),
    ("hwb", Hwb),
    ("lch", Lch),
    ("oklch", Oklch),
];

/// A color with all its parts known. A part may be `none`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgba {
    pub space: Space,
    pub parts: [Option<f64>; 3],
    pub alpha: Option<f64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Color {
    /// A name, of a color or of one the system chooses, in lower case.
    Word(&'static str),
    Known(Rgba),
    Mix {
        space: Space,
        hue: &'static str,
        all: Vec<(Color, Option<f64>)>,
    },
    /// Black or white, for what is written on this one.
    Contrast(Box<Color>),
    LightDark(Box<(Color, Color)>),
    /// One made from the parts of another, `rgb(from red r g calc(b + 9))`:
    /// the function, the other color, and what comes after it.
    From(&'static str, Box<Color>, String),
    /// One with sums among its parts, as text. The color it comes to is there
    /// unless only the element can work them out.
    Sums(String, Option<Rgba>),
}

/// What a color that is not a color by itself comes to.
#[derive(Clone, Copy)]
pub struct Around {
    pub current: Rgba,
    pub dark: bool,
}
impl Around {
    /// For colors that no element has a say in any more.
    pub const NOBODY: Around = Around {
        current: Rgba {
            space: Space::Rgb,
            parts: [Some(0.0); 3],
            alpha: Some(1.0),
        },
        dark: false,
    };
}
/// So far on the way from one color to another. Those that are said in the old
/// ways go there by their red, green and blue.
pub fn on_the_way(a: Rgba, b: Rgba, t: f64) -> Rgba {
    let space = match (a.space, b.space) {
        (Rgb, Rgb) => Rgb,
        _ => Oklab,
    };
    let mut out = between(a.to_mix(space), b.to_mix(space), t, "shorter");
    out.alpha = out.alpha.map(|a| a.clamp(0.0, 1.0));
    if space == Rgb && out.alpha == Some(0.0) {
        // Nothing is left of the color.
        out.parts = [Some(0.0); 3];
    }
    if space == Oklab {
        out.parts[0] = out.parts[0].map(|l| l.clamp(0.0, 1.0));
    }
    out
}
/// So far on the way from one color to another in a space that was asked for,
/// going round its hues in the way that was asked for.
pub fn along(a: Rgba, b: Rgba, t: f64, (space, hue): (Space, &str)) -> Rgba {
    between(a.to_mix(space), b.to_mix(space), t, hue)
}
/// The space colors are mixed in that has this name.
pub fn space_named(name: &str) -> Option<Space> {
    let mut all = NAMED_SPACES.iter().chain(MIX_SPACES);
    all.find(|s| s.0 == name).map(|s| s.1)
}
/// Two colors put together, each as much of it as is to be seen of it.
pub fn together(a: Rgba, b: Rgba) -> Rgba {
    let space = if a.space == b.space { a.space } else { Srgb };
    let (a, b) = (a.to(space), b.to(space));
    let (x, y) = (a.alpha.unwrap_or(0.0), b.alpha.unwrap_or(0.0));
    let alpha = (x + y).min(1.0);
    let (p, q) = (a.values(), b.values());
    let sum = |i: usize| match alpha {
        0.0 => 0.0,
        all => (p[i] * x + q[i] * y) / all,
    };
    Rgba {
        space,
        parts: [0, 1, 2].map(|i| Some(sum(i))),
        alpha: Some(alpha),
    }
}

fn rgb(n: u32) -> Rgba {
    let part = |shift: u32| Some(f64::from((n >> shift) & 255));
    Rgba {
        space: Rgb,
        parts: [part(16), part(8), part(0)],
        alpha: Some(1.0),
    }
}
pub const BLACK: Rgba = Rgba {
    space: Rgb,
    parts: [Some(0.0), Some(0.0), Some(0.0)],
    alpha: Some(1.0),
};

const NAMES: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];
/// Whether a color is the same wherever it is used: nothing in it hangs on the
/// color of the text or on what the system chose.
pub fn is_fixed(text: &str) -> bool {
    let mut words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
    words.all(|w| !matches!(w, "currentcolor" | "light-dark") && SYSTEM.iter().all(|s| s.0 != w))
}
/// The colors a system chooses, in light and in dark.
const SYSTEM: &[(&str, u32, u32)] = &[
    ("accentcolor", 0x000000, 0xFFFFFF),
    ("accentcolortext", 0xFFFFFF, 0x000000),
    ("activetext", 0xFF0000, 0xFF9E9E),
    ("buttonborder", 0x767676, 0x767676),
    ("buttonface", 0xEFEFEF, 0x6B6B6B),
    ("buttontext", 0x000000, 0xFFFFFF),
    ("canvas", 0xFFFFFF, 0x121212),
    ("canvastext", 0x000000, 0xFFFFFF),
    ("field", 0xFFFFFF, 0x3B3B3B),
    ("fieldtext", 0x000000, 0xFFFFFF),
    ("graytext", 0x808080, 0x808080),
    ("highlight", 0xB5D5FF, 0x3F638B),
    ("highlighttext", 0x000000, 0xFFFFFF),
    ("linktext", 0x0000EE, 0x9E9EFF),
    ("mark", 0xFFFF00, 0xFFFF00),
    ("marktext", 0x000000, 0x000000),
    ("selecteditem", 0x000000, 0xFFFFFF),
    ("selecteditemtext", 0xFFFFFF, 0x000000),
    ("visitedtext", 0x551A8B, 0xD0ADF0),
    // The names before these, which stand for them.
    ("activeborder", 0x767676, 0x767676),
    ("activecaption", 0xFFFFFF, 0x121212),
    ("appworkspace", 0xFFFFFF, 0x121212),
    ("background", 0xFFFFFF, 0x121212),
    ("buttonhighlight", 0xEFEFEF, 0x6B6B6B),
    ("buttonshadow", 0xEFEFEF, 0x6B6B6B),
    ("captiontext", 0x000000, 0xFFFFFF),
    ("inactiveborder", 0x767676, 0x767676),
    ("inactivecaption", 0xFFFFFF, 0x121212),
    ("inactivecaptiontext", 0x808080, 0x808080),
    ("infobackground", 0xFFFFFF, 0x121212),
    ("infotext", 0x000000, 0xFFFFFF),
    ("menu", 0xFFFFFF, 0x121212),
    ("menutext", 0x000000, 0xFFFFFF),
    ("scrollbar", 0xFFFFFF, 0x121212),
    ("threeddarkshadow", 0x767676, 0x767676),
    ("threedface", 0xEFEFEF, 0x6B6B6B),
    ("threedhighlight", 0x767676, 0x767676),
    ("threedlightshadow", 0x767676, 0x767676),
    ("threedshadow", 0x767676, 0x767676),
    ("window", 0xFFFFFF, 0x121212),
    ("windowframe", 0x767676, 0x767676),
    ("windowtext", 0x000000, 0xFFFFFF),
];

/// HTML's legacy color attributes use a different syntax from CSS.
/// <https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#legacy-colours>
pub(super) fn legacy(input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let text = input.trim_ascii();
    if text.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if text.len() <= 20 {
        let name = text.to_ascii_lowercase();
        if NAMES.binary_search_by_key(&name.as_str(), |n| n.0).is_ok() {
            return Some(name);
        }
    }
    if matches!(text.len(), 4 | 7)
        && text.starts_with('#')
        && text.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    {
        return Some(text.into());
    }
    // Each non-BMP character contributes two zeros. Count the leading
    // hash against the limit, then pad with zeros to three equal parts.
    let mut digits = [0u8; 129];
    let mut used = 0;
    for (i, c) in text.encode_utf16().take(128).enumerate() {
        if i == 0 && c == u16::from(b'#') {
            continue;
        }
        digits[used] = char::from_u32(c.into())
            .and_then(|c| c.to_digit(16))
            .unwrap_or(0) as u8;
        used += 1;
    }
    let size = used.max(1).div_ceil(3);
    let mut start = size.saturating_sub(8);
    while start + 2 < size && (0..3).all(|i| digits[i * size + start] == 0) {
        start += 1;
    }
    let channel = |i: usize| {
        let at = i * size + start;
        if size == 1 {
            digits[at]
        } else {
            digits[at] * 16 + digits[at + 1]
        }
    };
    Some(format!(
        "#{:02x}{:02x}{:02x}",
        channel(0),
        channel(1),
        channel(2)
    ))
}

fn word(name: &str) -> Option<&'static str> {
    match name {
        "currentcolor" => return Some("currentcolor"),
        "transparent" => return Some("transparent"),
        _ => {}
    }
    if let Ok(i) = NAMES.binary_search_by_key(&name, |n| n.0) {
        return Some(NAMES[i].0);
    }
    SYSTEM.iter().find(|s| s.0 == name).map(|s| s.0)
}

/// One part of a color function: a number, or a percentage of `whole`.
enum PartOf {
    None,
    Num(f64),
    Percent(f64),
}
/// The part that begins here, and the sum it is told in, if it is one. `Err`
/// for one that only the element can work out.
fn part(cur: &mut Cur, hue: bool) -> Option<(Result<PartOf, ()>, Option<String>)> {
    let sum = match cur.peek()? {
        Token::Function(_) => Calc::read(&mut cur.clone(), None).map(|c| c.0.write()),
        _ => None,
    };
    Some((part_alone(cur, hue)?, sum))
}
fn part_alone(cur: &mut Cur, hue: bool) -> Option<Result<PartOf, ()>> {
    let out = match cur.peek()? {
        Token::Ident(s) if s.eq_ignore_ascii_case("none") => PartOf::None,
        Token::Number(n) => PartOf::Num(n.value),
        Token::Percent(n) if !hue => PartOf::Percent(n.value),
        Token::Dimension(n, u) if hue => {
            let (u, k) = super::value::unit(u)?;
            if k != Kind::Angle {
                return None;
            }
            match Calc::Num(n.value, u).simplify() {
                Calc::Num(d, _) => PartOf::Num(d),
                _ => return None,
            }
        }
        Token::Function(f) if is_math(&f.to_ascii_lowercase()) => {
            let (c, kind) = Calc::read(cur, None)?;
            let good = match kind {
                Kind::Number => true,
                Kind::Percent => !hue,
                Kind::Angle => hue,
                _ => false,
            };
            if !good {
                return None;
            }
            // Not a number is taken as zero here.
            let finite = |n: f64| if n.is_nan() { 0.0 } else { n };
            return Some(match c {
                Calc::Num(n, "%") => Ok(PartOf::Percent(finite(n))),
                Calc::Num(n, _) => Ok(PartOf::Num(finite(n))),
                _ => Err(()),
            });
        }
        _ => return None,
    };
    cur.at += 1;
    Some(Ok(out))
}

impl Color {
    pub fn read(cur: &mut Cur) -> Option<Color> {
        let from = cur.at;
        let out = Color::read_inner(cur);
        if out.is_none() {
            cur.at = from;
        }
        out
    }
    fn read_inner(cur: &mut Cur) -> Option<Color> {
        match cur.peek()? {
            Token::Ident(s) => {
                let w = word(&s.to_ascii_lowercase())?;
                cur.at += 1;
                Some(Color::Word(w))
            }
            Token::Hash(s, _) => {
                let c = hex(s)?;
                cur.at += 1;
                Some(Color::Known(c))
            }
            Token::Function(s) => {
                let name = s.to_ascii_lowercase();
                match &*name {
                    "rgb" | "rgba" | "hsl" | "hsla" | "hwb" | "lab" | "lch" | "oklab" | "oklch"
                    | "color" => {
                        let mut inner = cur.enter()?;
                        match inner.take_word("from") {
                            true => from_other(&name, inner),
                            false => known(&name, inner, None),
                        }
                    }
                    "color-mix" => mix(cur.enter()?),
                    "alpha" => {
                        let mut inner = cur.enter()?;
                        inner.take_word("from").then(|| from_other(&name, inner))?
                    }
                    "contrast-color" => {
                        let mut inner = cur.enter()?;
                        let c = Color::read(&mut inner)?;
                        inner.done().then(|| Color::Contrast(Box::new(c)))
                    }
                    "light-dark" => {
                        let mut inner = cur.enter()?;
                        let light = Color::read(&mut inner)?;
                        if !inner.take(&Token::Comma) {
                            return None;
                        }
                        let dark = Color::read(&mut inner)?;
                        inner
                            .done()
                            .then(|| Color::LightDark(Box::new((light, dark))))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The color it comes to, `None` if a part cannot be told.
    pub fn resolve(&self, around: &Around) -> Option<Rgba> {
        Some(match self {
            Color::Word("currentcolor") => around.current,
            Color::Word("transparent") => Rgba {
                alpha: Some(0.0),
                ..BLACK
            },
            Color::Word(w) => match NAMES.binary_search_by_key(w, |n| n.0) {
                Ok(i) => rgb(NAMES[i].1),
                Err(_) => {
                    let s = SYSTEM.iter().find(|s| s.0 == *w)?;
                    rgb(if around.dark { s.2 } else { s.1 })
                }
            },
            Color::Known(c) => *c,
            Color::LightDark(b) => {
                let pick = if around.dark { &b.1 } else { &b.0 };
                pick.resolve(around)?
            }
            Color::Mix { space, hue, all } => {
                let all = all
                    .iter()
                    .map(|(c, p)| Some((c.resolve(around)?, *p)))
                    .collect::<Option<Vec<_>>>()?;
                blend(*space, hue, &all)?
            }
            Color::From(name, base, rest) => {
                made_from(name, base.resolve(around)?, &super::value::tokens(rest))?
            }
            // Black or white, whichever is read more easily on it.
            Color::Contrast(c) => {
                let light = c.resolve(around)?.xyz()[1];
                let on_white = 1.05 / (light + 0.05);
                let on_black = (light + 0.05) / 0.05;
                rgb(if on_white >= on_black { 0xFF_FFFF } else { 0 })
            }
            Color::Sums(_, c) => return *c,
        })
    }
    pub fn write(&self) -> String {
        match self {
            Color::Word(w) => (*w).into(),
            Color::Known(c) => c.write(),
            Color::LightDark(b) => format!("light-dark({}, {})", b.0.write(), b.1.write()),
            Color::From(name, base, rest) => format!("{name}(from {} {rest})", base.write()),
            Color::Sums(s, _) => s.clone(),
            Color::Contrast(c) => format!("contrast-color({})", c.write()),
            Color::Mix { space, hue, all } => {
                let name = NAMED_SPACES
                    .iter()
                    .chain(MIX_SPACES)
                    .find(|s| s.1 == *space)
                    .map_or("oklab", |s| s.0);
                let mut out = String::from("color-mix(");
                if name != "oklab" {
                    out += &format!("in {name}");
                    if *hue != "shorter" {
                        out += &format!(" {hue} hue");
                    }
                    out += ", ";
                }
                let parts: Vec<String> = all
                    .iter()
                    .enumerate()
                    .map(|(i, (c, p))| {
                        let hide = match (all.len(), i) {
                            (2, 0) => {
                                matches!((p, all[1].1), (Some(a), None) if *a == 50.0)
                                    || matches!((p, all[1].1), (Some(a), Some(b)) if *a == 50.0 && b == 50.0)
                            }
                            (2, 1) => match (all[0].1, p) {
                                (Some(a), Some(b)) => a + b == 100.0,
                                (None, Some(b)) => *b == 50.0,
                                _ => true,
                            },
                            _ => false,
                        };
                        match p {
                            Some(p) if !hide => format!("{} {}%", c.write(), number(*p)),
                            None if i == 0 && all.len() == 2 => match all[1].1 {
                                Some(b) if b != 50.0 => {
                                    format!("{} {}%", c.write(), number(100.0 - b))
                                }
                                _ => c.write(),
                            },
                            _ => c.write(),
                        }
                    })
                    .collect();
                // The second share goes without saying next to the first.
                out + &parts.join(", ") + ")"
            }
        }
    }
}

fn hex(s: &str) -> Option<Rgba> {
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    let (n, a) = match s.len() {
        3 | 4 => {
            let (n, a) = if s.len() == 4 {
                (n >> 4, n & 15)
            } else {
                (n, 15)
            };
            let double = ((n >> 8) * 17) << 16 | ((n >> 4) & 15) * 17 << 8 | (n & 15) * 17;
            (double, a * 17)
        }
        6 => (n, 255),
        8 => (n >> 8, n & 255),
        _ => return None,
    };
    Some(Rgba {
        alpha: Some(f64::from(a) / 255.0),
        ..rgb(n)
    })
}

/// `rgb()` and the other functions that spell out their parts.
/// `base` is there for a color that is made from another. It may lie outside of
/// what a screen shows, and is as clear as that other where nothing is said.
fn known(name: &str, mut cur: Cur, base: Option<&Rgba>) -> Option<Color> {
    let mut space = match name {
        "rgb" | "rgba" => Rgb,
        "hsl" | "hsla" => Hsl,
        "hwb" => Hwb,
        "lab" => Lab,
        "lch" => Lch,
        "oklab" => Oklab,
        "oklch" => Oklch,
        _ => {
            let w = cur.word()?;
            cur.at += 1;
            NAMED_SPACES.iter().find(|s| s.0 == w)?.1
        }
    };
    let is_hue = |i: usize| match space {
        Hsl | Hwb => i == 0,
        Lch | Oklch => i == 2,
        _ => false,
    };
    // What there is no more or less of.
    let within = |i: usize, n: f64| match (space, i) {
        (Lab | Lch, 0) => n.clamp(0.0, 100.0),
        (Oklab | Oklch, 0) => n.clamp(0.0, 1.0),
        (Hsl | Lch | Oklch, 1) => n.max(0.0),
        _ => n,
    };
    let mut parts = [None; 3];
    let mut commas = false;
    let mut later = false;
    let mut percents = 0;
    let mut nones = false;
    // The parts as they are said, for when there are sums among them.
    let mut told: Vec<String> = Vec::new();
    let mut has_sums = false;
    for (i, slot) in parts.iter_mut().enumerate() {
        if i > 0 {
            let comma = cur.take(&Token::Comma);
            if i == 1 {
                commas = comma && matches!(space, Rgb | Hsl);
            }
            if comma != commas {
                return None;
            }
        }
        let (p, sum) = part(&mut cur, is_hue(i))?;
        has_sums |= sum.is_some();
        let Ok(p) = p else {
            later = true;
            told.push(sum?);
            continue;
        };
        let scale = match (space, i) {
            (Rgb, _) => 255.0,
            (Hsl | Hwb, _) => 100.0,
            (Lab | Lch, 0) => 100.0,
            (Lab, _) => 125.0,
            (Lch, _) => 150.0,
            (Oklab | Oklch, 0) => 1.0,
            (Oklab | Oklch, _) => 0.4,
            _ => 1.0,
        };
        *slot = match p {
            PartOf::None => {
                nones = true;
                None
            }
            PartOf::Percent(p) => {
                percents += 1;
                Some(p / 100.0 * scale)
            }
            PartOf::Num(n) => Some(n),
        };
        if is_hue(i) {
            *slot = slot.map(|h| {
                // Without an end it goes nowhere in particular.
                match h.abs() < MOST {
                    true => h.rem_euclid(360.0),
                    false => 0.0,
                }
            });
        }
        *slot = slot.map(|n| within(i, n));
        let shown = slot.map(|n| match space {
            Rgb => n.clamp(0.0, 255.0).round(),
            _ => n,
        });
        told.push(sum.unwrap_or(shown.map_or("none".into(), number)));
    }
    if commas {
        let even = match space {
            Rgb => percents == 0 || percents == 3 || later,
            _ => percents == 2 || later,
        };
        if nones || !even {
            return None;
        }
    }
    let mut alpha = base.map_or(Some(1.0), |b| b.alpha);
    if !cur.done() {
        let sep = if commas {
            Token::Comma
        } else {
            Token::Delim('/')
        };
        if !cur.take(&sep) {
            return None;
        }
        let (p, sum) = part(&mut cur, false)?;
        has_sums |= sum.is_some();
        alpha = match p {
            Ok(PartOf::None) if commas => return None,
            Ok(PartOf::None) => {
                nones = true;
                None
            }
            Ok(PartOf::Num(n)) => Some(n),
            Ok(PartOf::Percent(p)) => Some(p / 100.0),
            Err(()) => {
                later = true;
                None
            }
        };
        let shown = alpha.map_or("none".into(), |a| number(a.clamp(0.0, 1.0)));
        match sum {
            Some(s) => told.push(s),
            None if shown != "1" => told.push(shown),
            None => {}
        }
        if !cur.done() {
            return None;
        }
    }
    let is_old = matches!(space, Rgb | Hsl | Hwb);
    let text = (later || has_sums && !is_old).then(|| {
        let alpha = told.split_off(3).pop();
        let alpha = alpha.map_or(String::new(), |a| format!(" / {a}"));
        let body = told.join(" ") + &alpha;
        match name {
            "color" => format!("color({} {body})", name_of(space)),
            _ => format!("{}({body})", name.trim_end_matches('a')),
        }
    });
    let sums = |c: Option<Rgba>| match text {
        Some(t) => Color::Sums(t, c),
        None => Color::Known(c.expect("it is all known")),
    };
    if later {
        return Some(sums(None));
    }
    let alpha = alpha.map(|a| a.clamp(0.0, 1.0));
    match space {
        Rgb if base.is_some() => {
            space = Srgb;
            parts = parts.map(|p| p.map(|p| p / 255.0));
        }
        Rgb if nones => {
            space = Srgb;
            parts = parts.map(|p| p.map(|p| p.clamp(0.0, 255.0) / 255.0));
        }
        Rgb => parts = parts.map(|p| p.map(|p| p.clamp(0.0, 255.0))),
        _ => {}
    }
    let c = Rgba {
        space,
        parts,
        alpha,
    };
    // These two have always been turned into red, green and blue at once, but
    // for the newer ones that leave a part open.
    let is_open = parts.contains(&None) || alpha.is_none();
    if matches!(space, Hsl | Hwb) && !is_open {
        let to = c.to(Srgb);
        if base.is_some() {
            return Some(Color::Known(to));
        }
        return Some(Color::Known(Rgba {
            space: Rgb,
            // A half that sums have made a hair less is still a half.
            parts: to.parts.map(|p| {
                let p = p.unwrap_or(0.0).clamp(0.0, 1.0);
                Some((p * 255.0 * 1e9).round() / 1e9)
            }),
            alpha: Some(alpha.unwrap_or(0.0)),
        }));
    }
    Some(sums(Some(c)))
}
fn name_of(space: Space) -> &'static str {
    let all = NAMED_SPACES.iter().chain(MIX_SPACES);
    all.into_iter()
        .find(|s| s.1 == space)
        .map_or("srgb", |s| s.0)
}

/// The functions that take the parts of another color, with what they call
/// them.
const PARTS_OF: &[(&str, Space, [&str; 3])] = &[
    ("rgb", Rgb, ["r", "g", "b"]),
    ("hsl", Hsl, ["h", "s", "l"]),
    ("hwb", Hwb, ["h", "w", "b"]),
    ("lab", Lab, ["l", "a", "b"]),
    ("lch", Lch, ["l", "c", "h"]),
    ("oklab", Oklab, ["l", "a", "b"]),
    ("oklch", Oklch, ["l", "c", "h"]),
    ("color", Srgb, ["r", "g", "b"]),
    ("alpha", Srgb, ["", "", ""]),
];
/// What comes after `from`: the other color, and then parts that may be told
/// by the names of its own.
fn from_other(name: &str, mut cur: Cur) -> Option<Color> {
    let name = match name {
        "rgba" => "rgb",
        "hsla" => "hsl",
        n => n,
    };
    let name = PARTS_OF.iter().find(|p| p.0 == name)?.0;
    let base = Color::read(&mut cur)?;
    let rest = &cur.toks[cur.at..];
    // Whether it can be read does not hang on the color it is made from.
    made_from(name, BLACK, rest)?;
    // In sums the names of parts have their place like any number.
    let mut rest = rest.to_vec();
    // One space has two names, and only the longer one is written.
    if let ("color", Some(Token::Ident(s))) = (name, rest.first().map(|t| &t.t)) {
        if s.eq_ignore_ascii_case("xyz") {
            rest[0].t = Token::Ident("xyz-d65".into());
        }
    }
    for t in &mut rest {
        let named = match &t.t {
            Token::Ident(w) => COLOR_PARTS.iter().find(|p| w.eq_ignore_ascii_case(p)),
            _ => None,
        };
        if let Some(p) = named {
            t.t = Token::Ident(format!("{PART}{p}").into());
        }
    }
    let rest = super::grammar::plain(&rest);
    Some(Color::From(name, Box::new(base), rest))
}
/// The names of the parts are replaced by what the color has there, and then
/// it reads like any other.
fn made_from(name: &str, base: Rgba, rest: &[Tok]) -> Option<Rgba> {
    let &(_, mut space, mut parts) = PARTS_OF.iter().find(|p| p.0 == name)?;
    if name == "color" {
        let first = Cur::new(rest).word()?;
        space = NAMED_SPACES.iter().find(|s| s.0 == first)?.1;
        if matches!(space, XyzD50 | XyzD65) {
            parts = ["x", "y", "z"];
        }
    }
    // Only how clear it is changes, so the rest stays where it is.
    let base = match (name, base.space) {
        ("alpha", Rgb) => base.to(Srgb),
        ("alpha", _) => base,
        _ => {
            let mut there = base.to(space);
            there.parts = there.parts.map(|p| Some(p.unwrap_or(0.0)));
            base.leave_open(there)
        }
    };
    let known_as = |word: &str, is_in_sum: bool| {
        let i = parts.iter().position(|p| word.eq_ignore_ascii_case(p));
        let part = match i {
            Some(i) => base.parts[i],
            None if word.eq_ignore_ascii_case("alpha") => base.alpha,
            None => return None,
        };
        let Some(part) = part.or(is_in_sum.then_some(0.0)) else {
            return Some(Token::Ident("none".into()));
        };
        // Sums leave tiny rests behind that would only be read as noise.
        Some(Token::Number(Num {
            value: (part * 1e10).round() / 1e10,
            int: false,
            signed: false,
        }))
    };
    let mut toks = rest.to_vec();
    let mut deep = 0;
    for t in &mut toks {
        let new = match &t.t {
            Token::Ident(w) => known_as(w, deep > 0),
            Token::Close(_) => {
                deep -= 1;
                None
            }
            other => {
                deep += i32::from(other.closer().is_some());
                None
            }
        };
        if let Some(new) = new {
            t.t = new;
        }
    }
    // Commas are the old way of writing, which has none of this.
    let mut c = Cur::new(rest);
    while !c.done() {
        if c.take(&Token::Comma) {
            return None;
        }
        if c.enter().is_none() {
            c.at += 1;
        }
    }
    if name == "alpha" {
        let mut c = Cur::new(&toks);
        if !c.take(&Token::Delim('/')) {
            return None;
        }
        let alpha = match part(&mut c, false)?.0 {
            Ok(PartOf::None) => None,
            Ok(PartOf::Num(n)) => Some(n.clamp(0.0, 1.0)),
            Ok(PartOf::Percent(p)) => Some((p / 100.0).clamp(0.0, 1.0)),
            Err(()) => base.alpha,
        };
        return c.done().then_some(Rgba { alpha, ..base });
    }
    let made = match known(name, Cur::new(&toks), Some(&base))? {
        Color::Known(c) | Color::Sums(_, Some(c)) => c,
        // A part that only the element can work out is taken as it is there.
        _ => return Some(base),
    };
    Some(match made.space {
        Rgb => Rgba {
            space: Srgb,
            parts: made.parts.map(|p| p.map(|p| p / 255.0)),
            ..made
        },
        _ => made,
    })
}

fn mix(mut cur: Cur) -> Option<Color> {
    let mut space = Oklab;
    let mut hue = "shorter";
    if cur.take_word("in") {
        let w = cur.word()?;
        cur.at += 1;
        space = NAMED_SPACES.iter().chain(MIX_SPACES).find(|s| s.0 == w)?.1;
        let how = ["shorter", "longer", "increasing", "decreasing"]
            .into_iter()
            .find(|h| cur.take_word(h));
        if let Some(h) = how {
            if !cur.take_word("hue") || !matches!(space, Hsl | Hwb | Lch | Oklch) {
                return None;
            }
            hue = h;
        }
        if !cur.take(&Token::Comma) {
            return None;
        }
    }
    let mut all = Vec::new();
    loop {
        let share = |cur: &mut Cur| match cur.peek() {
            Some(Token::Percent(n)) if (0.0..=100.0).contains(&n.value) => {
                cur.at += 1;
                Some(n.value)
            }
            Some(Token::Function(_)) => {
                let from = cur.at;
                match Calc::read(cur, None) {
                    Some((Calc::Num(n, "%"), _)) => Some(n.clamp(0.0, 100.0)),
                    _ => {
                        cur.at = from;
                        None
                    }
                }
            }
            _ => None,
        };
        let before = share(&mut cur);
        let c = Color::read(&mut cur)?;
        let p = before.or_else(|| share(&mut cur));
        all.push((c, p));
        if cur.done() {
            break;
        }
        if !cur.take(&Token::Comma) {
            return None;
        }
    }
    Some(Color::Mix { space, hue, all })
}
fn blend(space: Space, hue: &str, all: &[(Rgba, Option<f64>)]) -> Option<Rgba> {
    let given: f64 = all.iter().filter_map(|c| c.1).sum();
    let open = all.iter().filter(|c| c.1.is_none()).count();
    let rest = if open > 0 {
        (100.0 - given).max(0.0) / open as f64
    } else {
        0.0
    };
    let mut shares: Vec<f64> = all.iter().map(|c| c.1.unwrap_or(rest)).collect();
    let sum: f64 = shares.iter().sum();
    if sum == 0.0 {
        // As much of one as of another, but nothing of it is seen.
        shares.fill(1.0);
    }
    let mut so_far = all[0].0.to_mix(space);
    let mut weight = shares[0];
    for (c, w) in all[1..].iter().zip(&shares[1..]) {
        weight += w;
        let t = if weight == 0.0 { 0.0 } else { w / weight };
        so_far = between(so_far, c.0.to_mix(space), t, hue);
    }
    if sum < 100.0 {
        so_far.alpha = so_far.alpha.map(|a| a * sum / 100.0);
    }
    Some(match space {
        Hsl | Hwb if !so_far.parts.contains(&None) && so_far.alpha.is_some() => so_far.to(Srgb),
        _ => so_far,
    })
}
fn between(a: Rgba, b: Rgba, t: f64, how: &str) -> Rgba {
    let (alpha_a, alpha_b) = (a.alpha.or(b.alpha), b.alpha.or(a.alpha));
    let alpha = match (alpha_a, alpha_b) {
        (Some(x), Some(y)) => Some(x + (y - x) * t),
        _ => None,
    };
    let hue_at = match a.space {
        Hsl | Hwb => Some(0),
        Lch | Oklch => Some(2),
        _ => None,
    };
    let mut parts = [None; 3];
    for (i, out) in parts.iter_mut().enumerate() {
        let (Some(mut x), Some(mut y)) = (a.parts[i].or(b.parts[i]), b.parts[i].or(a.parts[i]))
        else {
            continue;
        };
        if hue_at == Some(i) {
            let d = y - x;
            match how {
                "shorter" if d > 180.0 => x += 360.0,
                "shorter" if d < -180.0 => y += 360.0,
                "longer" if d > 0.0 && d < 180.0 => x += 360.0,
                "longer" if d > -180.0 && d <= 0.0 => y += 360.0,
                "increasing" if d < 0.0 => y += 360.0,
                "decreasing" if d > 0.0 => x += 360.0,
                _ => {}
            }
            *out = Some((x + (y - x) * t).rem_euclid(360.0));
            continue;
        }
        let (wa, wb) = (alpha_a.unwrap_or(1.0), alpha_b.unwrap_or(1.0));
        let v = x * wa * (1.0 - t) + y * wb * t;
        *out = Some(match alpha {
            Some(0.0) | None => v,
            // No color is there more than wholly.
            Some(a) => v / a.min(1.0),
        });
    }
    Rgba {
        space: a.space,
        parts,
        alpha,
    }
}

type M = [[f64; 3]; 3];
fn times(m: &M, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}
const SRGB_XYZ: M = [
    [0.41239079926595934, 0.357584339383878, 0.1804807884018343],
    [0.21263900587151027, 0.715168678767756, 0.07219231536073371],
    [0.01933081871559182, 0.11919477979462598, 0.9505321522496607],
];
const XYZ_SRGB: M = [
    [3.2409699419045226, -1.537383177570094, -0.4986107602930034],
    [-0.9692436362808796, 1.8759675015077202, 0.04155505740717559],
    [
        0.05563007969699366,
        -0.20397695888897652,
        1.0569715142428786,
    ],
];
const P3_XYZ: M = [
    [0.4865709486482162, 0.26566769316909306, 0.1982172852343625],
    [0.2289745640697488, 0.6917385218365064, 0.079286914093745],
    [0.0, 0.04511338185890264, 1.043944368900976],
];
const XYZ_P3: M = [
    [2.493496911941425, -0.9313836179191239, -0.40271078445071684],
    [
        -0.8294889695615747,
        1.7626640603183463,
        0.023624685841943577,
    ],
    [
        0.03584583024378447,
        -0.07617238926804182,
        0.9568845240076872,
    ],
];
const A98_XYZ: M = [
    [0.5766690429101305, 0.1855582379065463, 0.1882286462349947],
    [0.29734497525053605, 0.6273635662554661, 0.07529145849399788],
    [0.02703136138641234, 0.07068885253582723, 0.9913375368376388],
];
const XYZ_A98: M = [
    [
        2.0415879038107465,
        -0.5650069742788596,
        -0.34473135077832956,
    ],
    [-0.9692436362808795, 1.8759675015077202, 0.04155505740717557],
    [
        0.013444280632031142,
        -0.11836239223101838,
        1.0151749943912054,
    ],
];
const PRO_XYZ50: M = [
    [0.7977666449006423, 0.13518129740053308, 0.0313477341283922],
    [0.2880748288194013, 0.711835234241873, 0.00008993693872564],
    [0.0, 0.0, 0.8251046025104602],
];
const XYZ50_PRO: M = [
    [
        1.3457868816471583,
        -0.25557208737979464,
        -0.05110186497554526,
    ],
    [-0.5446307051249019, 1.5082477428451468, 0.02052744743642139],
    [0.0, 0.0, 1.2119675456389452],
];
const REC_XYZ: M = [
    [0.6369580483012914, 0.14461690358620832, 0.1688809751641721],
    [0.2627002120112671, 0.6779980715188708, 0.05930171646986196],
    [0.0, 0.028072693049087428, 1.060985057710791],
];
const XYZ_REC: M = [
    [1.716651187971268, -0.355670783776392, -0.25336628137366],
    [-0.666684351832489, 1.616481236634939, 0.0157685458139111],
    [0.017639857445311, -0.042770613257809, 0.942103121235474],
];
const D65_D50: M = [
    [
        1.0479297925449969,
        0.022946870601609652,
        -0.05019226628920524,
    ],
    [
        0.02962780877005599,
        0.9904344267538799,
        -0.017073799063418826,
    ],
    [
        -0.009243040646204504,
        0.015055191490298152,
        0.7518742814281371,
    ],
];
const D50_D65: M = [
    [0.955473421488075, -0.02309845494876471, 0.06325924320057072],
    [
        -0.0283697093338637,
        1.0099953980813041,
        0.021041441191917323,
    ],
    [
        0.012314014864481998,
        -0.020507649298898964,
        1.330365926242124,
    ],
];
const XYZ_LMS: M = [
    [0.8190224379967030, 0.3619062600528904, -0.1288737815209879],
    [0.0329836539323885, 0.9292868615863434, 0.0361446663506424],
    [0.0481771893596242, 0.2642395317527308, 0.6335478284694309],
];
const LMS_XYZ: M = [
    [1.2268798758459243, -0.5578149944602171, 0.2813910456659647],
    [-0.0405757452148008, 1.1122868032803170, -0.0717110580655164],
    [-0.0763729366746601, -0.4214933324022432, 1.5869240198367816],
];
const LMS_OKLAB: M = [
    [0.2104542683093140, 0.7936177747023054, -0.0040720430116193],
    [1.9779985324311684, -2.4285922420485799, 0.4505937096174110],
    [0.0259040424655478, 0.7827717124575296, -0.8086757549230774],
];
const OKLAB_LMS: M = [
    [1.0, 0.3963377773761749, 0.2158037573099136],
    [1.0, -0.1055613458156586, -0.0638541728258133],
    [1.0, -0.0894841775298119, -1.2914855480194092],
];
const WHITE50: [f64; 3] = [0.9642956764295677, 1.0, 0.8251046025104602];

fn curve(x: f64, f: impl Fn(f64) -> f64) -> f64 {
    f(x.abs()).copysign(x)
}
fn srgb_linear(x: f64) -> f64 {
    curve(x, |x| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    })
}
fn srgb_curve(x: f64) -> f64 {
    curve(x, |x| {
        if x > 0.0031308 {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        } else {
            12.92 * x
        }
    })
}

impl Rgba {
    fn values(&self) -> [f64; 3] {
        self.parts.map(|p| p.unwrap_or(0.0))
    }
    /// Red, green and blue from 0 to 1, for what is said in them or in another
    /// way to name the same.
    fn screen(&self) -> Option<[f64; 3]> {
        let v = self.values();
        Some(match self.space {
            Rgb => v.map(|x| x / 255.0),
            Srgb => v,
            Hsl | Hwb => {
                let [h, s, l] = v;
                let hue = |sat: f64, light: f64| {
                    [0.0, 8.0, 4.0].map(|n| {
                        let k = (n + h / 30.0).rem_euclid(12.0);
                        light
                            - sat * light.min(1.0 - light) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
                    })
                };
                if self.space == Hsl {
                    hue(s / 100.0, l / 100.0)
                } else {
                    let (w, b) = (s / 100.0, l / 100.0);
                    if w + b >= 1.0 {
                        [w / (w + b); 3]
                    } else {
                        hue(1.0, 0.5).map(|x| x * (1.0 - w - b) + w)
                    }
                }
            }
            _ => return None,
        })
    }
    /// Light as an eye takes it in, by a white of 6500 degrees.
    fn xyz(&self) -> [f64; 3] {
        let v = self.values();
        match self.space {
            Rgb => times(&SRGB_XYZ, v.map(|x| srgb_linear(x / 255.0))),
            Srgb => times(&SRGB_XYZ, v.map(srgb_linear)),
            SrgbLinear => times(&SRGB_XYZ, v),
            DisplayP3 => times(&P3_XYZ, v.map(srgb_linear)),
            DisplayP3Linear => times(&P3_XYZ, v),
            A98 => times(&A98_XYZ, v.map(|x| curve(x, |x| x.powf(563.0 / 256.0)))),
            ProPhoto => {
                let lin = v.map(|x| {
                    curve(x, |x| {
                        if x <= 16.0 / 512.0 {
                            x / 16.0
                        } else {
                            x.powf(1.8)
                        }
                    })
                });
                times(&D50_D65, times(&PRO_XYZ50, lin))
            }
            Rec2020 => times(&REC_XYZ, v.map(|x| curve(x, |x| x.powf(2.4)))),
            XyzD65 => v,
            XyzD50 => times(&D50_D65, v),
            Hsl | Hwb => {
                let rgb = self.screen().expect("both are ways to say it");
                times(&SRGB_XYZ, rgb.map(srgb_linear))
            }
            Lab | Lch => {
                let [l, a, b] = if self.space == Lch { straight(v) } else { v };
                let fy = (l + 16.0) / 116.0;
                let f = [a / 500.0 + fy, fy, fy - b / 200.0];
                let k = 24389.0 / 27.0;
                let back = |f: f64| {
                    if f.powi(3) > 216.0 / 24389.0 {
                        f.powi(3)
                    } else {
                        (116.0 * f - 16.0) / k
                    }
                };
                let y = if l > 8.0 { fy.powi(3) } else { l / k };
                let xyz = [
                    back(f[0]) * WHITE50[0],
                    y * WHITE50[1],
                    back(f[2]) * WHITE50[2],
                ];
                times(&D50_D65, xyz)
            }
            Oklab | Oklch => {
                let lab = if self.space == Oklch { straight(v) } else { v };
                times(&LMS_XYZ, times(&OKLAB_LMS, lab).map(|x| x.powi(3)))
            }
        }
    }
    /// The same color in another space.
    #[must_use]
    pub fn to(&self, space: Space) -> Rgba {
        if space == self.space {
            return *self;
        }
        let xyz = self.xyz();
        // Between these four there is no need to go by way of the light, which
        // leaves half a step of a color a hair below the half.
        let near = self
            .screen()
            .filter(|_| matches!(space, Rgb | Srgb | Hsl | Hwb));
        let screen = || near.unwrap_or_else(|| times(&XYZ_SRGB, xyz).map(srgb_curve));
        let parts = match space {
            // A half that sums have made a hair less is still a half.
            Rgb => screen().map(|x| (x * 255.0 * 1e9).round() / 1e9),
            Srgb => screen(),
            SrgbLinear => times(&XYZ_SRGB, xyz),
            DisplayP3 => times(&XYZ_P3, xyz).map(srgb_curve),
            DisplayP3Linear => times(&XYZ_P3, xyz),
            A98 => times(&XYZ_A98, xyz).map(|x| curve(x, |x| x.powf(256.0 / 563.0))),
            ProPhoto => times(&XYZ50_PRO, times(&D65_D50, xyz)).map(|x| {
                curve(x, |x| {
                    if x >= 1.0 / 512.0 {
                        x.powf(1.0 / 1.8)
                    } else {
                        16.0 * x
                    }
                })
            }),
            Rec2020 => times(&XYZ_REC, xyz).map(|x| curve(x, |x| x.powf(1.0 / 2.4))),
            XyzD65 => xyz,
            XyzD50 => times(&D65_D50, xyz),
            Hsl | Hwb => {
                let [r, g, b] = screen();
                let (max, min) = (r.max(g).max(b), r.min(g).min(b));
                let d = max - min;
                let h = if d < 1e-9 {
                    0.0
                } else if max == r {
                    ((g - b) / d).rem_euclid(6.0) * 60.0
                } else if max == g {
                    ((b - r) / d + 2.0) * 60.0
                } else {
                    ((r - g) / d + 4.0) * 60.0
                };
                if space == Hwb {
                    [h, min * 100.0, (1.0 - max) * 100.0]
                } else {
                    let l = (max + min) / 2.0;
                    let s = if d < 1e-9 || l == 0.0 || l == 1.0 {
                        0.0
                    } else {
                        (max - l) / l.min(1.0 - l)
                    };
                    // Beyond what a screen shows it may be less than nothing,
                    // which is so much of the color across.
                    let h = if s < 0.0 { (h + 180.0) % 360.0 } else { h };
                    [h, s.abs() * 100.0, l * 100.0]
                }
            }
            Lab | Lch => {
                let v = times(&D65_D50, xyz);
                let f = [0, 1, 2].map(|i| {
                    let x: f64 = v[i] / WHITE50[i];
                    if x > 216.0 / 24389.0 {
                        x.cbrt()
                    } else {
                        (24389.0 / 27.0 * x + 16.0) / 116.0
                    }
                });
                let lab = [
                    116.0 * f[1] - 16.0,
                    500.0 * (f[0] - f[1]),
                    200.0 * (f[1] - f[2]),
                ];
                if space == Lch {
                    round(lab)
                } else {
                    lab
                }
            }
            Oklab | Oklch => {
                let lab = times(&LMS_OKLAB, times(&XYZ_LMS, xyz).map(f64::cbrt));
                if space == Oklch {
                    round(lab)
                } else {
                    lab
                }
            }
        };
        let mut out = Rgba {
            space,
            parts: parts.map(Some),
            alpha: self.alpha,
        };
        // Gray has no hue of its own.
        let gray = match space {
            Hsl => parts[1] < 1e-3,
            Hwb => parts[1] + parts[2] > 99.999,
            Lch => parts[1] < 0.0015,
            Oklch => parts[1] < 0.000004,
            _ => false,
        };
        if gray {
            out.parts[if matches!(space, Hsl | Hwb) { 0 } else { 2 }] = None;
        }
        out
    }
    /// For mixing, where a part that is missing stays so in a like space.
    fn to_mix(&self, space: Space) -> Rgba {
        self.leave_open(self.to(space))
    }
    /// The same color elsewhere without the parts that are missing here and
    /// mean the same there.
    fn leave_open(&self, mut there: Rgba) -> Rgba {
        let means = |s: Space| match s {
            Hsl => ["hue", "chroma", "light"],
            Hwb => ["hue", "white", "black"],
            Lab | Oklab => ["light", "a", "b"],
            Lch | Oklch => ["light", "chroma", "hue"],
            _ => ["red", "green", "blue"],
        };
        for (part, means_here) in self.parts.iter().zip(means(self.space)) {
            let same = means(there.space).iter().position(|m| *m == means_here);
            if let (None, Some(i)) = (part, same) {
                there.parts[i] = None;
            }
        }
        there
    }

    pub fn write(&self) -> String {
        let v = self.values();
        let mut alpha = self.alpha.map(|a| {
            // Two digits when they lead back to the same byte.
            let byte = (a * 255.0).round();
            let short = (byte / 255.0 * 100.0).round() / 100.0;
            if (short * 255.0).round() == byte && self.space == Rgb {
                number(short)
            } else if self.space == Rgb {
                number((byte / 255.0 * 1000.0).round() / 1000.0)
            } else {
                number(a)
            }
        });
        if self.space == Rgb {
            let [r, g, b] = v.map(|x| number(x.clamp(0.0, 255.0).round()));
            let a = alpha.take().unwrap_or("0".into());
            if a == "1" {
                return format!("rgb({r}, {g}, {b})");
            }
            return format!("rgba({r}, {g}, {b}, {a})");
        }
        let shown: Vec<String> = self
            .parts
            .iter()
            .map(|p| p.map_or("none".into(), short))
            .collect();
        let tail = match alpha {
            None => " / none".into(),
            Some(a) if a == "1" => String::new(),
            Some(a) => format!(" / {a}"),
        };
        let body = shown.join(" ") + &tail;
        match self.space {
            Lab => format!("lab({body})"),
            Lch => format!("lch({body})"),
            Oklab => format!("oklab({body})"),
            Oklch => format!("oklch({body})"),
            Hsl | Hwb => {
                let share = |i: usize| match i {
                    0 => shown[0].clone(),
                    i if shown[i] == "none" => shown[i].clone(),
                    i => format!("{}%", shown[i]),
                };
                let name = if self.space == Hsl { "hsl" } else { "hwb" };
                format!("{name}({} {} {}{tail})", share(0), share(1), share(2))
            }
            s => {
                let name = NAMED_SPACES
                    .iter()
                    .find(|x| x.1 == s)
                    .map_or("srgb", |x| x.0);
                format!("color({name} {body})")
            }
        }
    }
}
/// Lightness, chroma and hue to lightness and two axes, and back.
/// A part as it is written: six digits tell it well enough.
fn short(n: f64) -> String {
    if n.abs() >= MOST {
        let sign = if n < 0.0 { "-" } else { "" };
        return format!("calc({sign}infinity)");
    }
    let before = n.abs().max(1.0).log10().floor() as i32;
    let digits = 10f64.powi((5 - before).max(0));
    number(match before {
        0 => n,
        _ => (n * digits).round() / digits,
    })
}
fn straight([l, c, h]: [f64; 3]) -> [f64; 3] {
    let h = h.to_radians();
    [l, c * h.cos(), c * h.sin()]
}
fn round([l, a, b]: [f64; 3]) -> [f64; 3] {
    [l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

/// Reads a text that is one color.
pub fn parse(s: &str) -> Option<Color> {
    let toks = super::value::tokens(s);
    let mut cur = Cur::new(&toks);
    let c = Color::read(&mut cur)?;
    cur.done().then_some(c)
}
/// One whose parts hang on lengths, once those are known.
pub fn parse_with(s: &str, env: &Env) -> Option<Color> {
    match parse(s)? {
        Color::Sums(t, _) => parse(&super::grammar::resolve_math(&t, env)),
        c => Some(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(s: &str) -> String {
        parse(s).map_or("bad".into(), |c| c.write())
    }
    fn computed(s: &str) -> String {
        let around = Around {
            current: BLACK,
            dark: false,
        };
        let c = parse(s).and_then(|c| c.resolve(&around));
        c.map_or("bad".into(), |c| c.write())
    }

    #[test]
    fn the_same_color_is_written_the_same_way() {
        for s in [
            "#f00",
            "#FF0000ff",
            "rgb(100% 0% 0%)",
            "hsl(0, 100%, 50%)",
            "hwb(0 0% 0%)",
        ] {
            assert_eq!(shown(s), "rgb(255, 0, 0)", "{s}");
        }
        for (s, is) in [
            ("hwb(120 30% 50%)", "rgb(77, 128, 77)"),
            ("lch(10 20 1.28rad)", "lch(10 20 73.3386)"),
            ("lch(200 calc(50%) .5)", "lch(100 calc(50%) 0.5)"),
            ("lch(50 33554400 33554400)", "lch(50 calc(infinity) 0)"),
            (
                "color(from red xyz calc(x) y calc(z + 1))",
                "color(from red xyz-d65 calc(x) y calc(1 + z))",
            ),
        ] {
            assert_eq!(shown(s), is, "{s}");
        }
        assert_eq!(shown("Red"), "red");
        assert_eq!(shown("rgba(1,2,3,.5)"), "rgba(1, 2, 3, 0.5)");
        assert_eq!(shown("rgb(1 2, 3)"), "bad");
        assert_eq!(
            shown("oklch(50% .1 400deg / 50%)"),
            "oklch(0.5 0.1 40 / 0.5)"
        );
    }

    #[test]
    fn a_color_made_from_another_keeps_how_clear_that_one_is() {
        assert_eq!(
            computed("rgb(from rgb(10 20 30 / .4) r g b)"),
            "color(srgb 0.039216 0.078431 0.117647 / 0.4)"
        );
        assert_eq!(computed("alpha(from red / 0.5)"), "color(srgb 1 0 0 / 0.5)");
        assert_eq!(shown("alpha(from red)"), "bad");
    }
    #[test]
    fn the_color_that_stands_out_is_black_or_white() {
        assert_eq!(computed("contrast-color(white)"), "rgb(0, 0, 0)");
        assert_eq!(computed("contrast-color(navy)"), "rgb(255, 255, 255)");
    }

    #[test]
    fn half_of_two_colors_is_what_lies_between_them() {
        assert_eq!(
            computed("color-mix(in srgb, white 20%, black)"),
            "color(srgb 0.2 0.2 0.2)"
        );
        assert_eq!(
            computed("color-mix(in srgb, red, transparent)"),
            "color(srgb 1 0 0 / 0.5)"
        );
        assert_eq!(
            shown("color-mix(in hsl, red 30%, blue 70%)"),
            "color-mix(in hsl, red 30%, blue)"
        );
    }

    #[test]
    fn a_color_can_be_made_from_the_parts_of_another() {
        for (s, is) in [
            ("rgb(from red r g b)", "color(srgb 1 0 0)"),
            (
                "rgb(from #336699 b g r / 50%)",
                "color(srgb 0.6 0.4 0.2 / 0.5)",
            ),
            (
                "rgb(from red calc(r / 2 + 0.5) max(g, 51) 0)",
                "color(srgb 0.501961 0.2 0)",
            ),
            (
                "rgba(from rgb(0 0 0 / .4) r g b / calc(alpha / 2))",
                "color(srgb 0 0 0 / 0.2)",
            ),
            ("hsl(from red calc(h + 120) s l)", "color(srgb 0 1 0)"),
            (
                "oklch(from oklch(.5 .1 40) calc(l + .2) c none)",
                "oklch(0.7 0.1 none)",
            ),
            (
                "color(from color(xyz .1 .2 .3) xyz z y x)",
                "color(xyz-d65 0.3 0.2 0.1)",
            ),
            ("rgb(from rgb(from lime b g r) r g b)", "color(srgb 0 1 0)"),
        ] {
            assert_eq!(computed(s), is, "{s}");
        }
        for s in [
            "rgb(from red r, g, b)",
            "rgb(from r g b)",
            "hsl(from red r s l)",
        ] {
            assert_eq!(shown(s), "bad", "{s}");
        }
        assert_eq!(
            shown("RGB(from Red r g calc(b*2) / alpha)"),
            "rgb(from red r g calc(2 * b) / alpha)"
        );
    }

    #[test]
    fn a_color_survives_going_through_every_space() {
        let c = rgb(0x336699);
        for (_, s) in NAMED_SPACES.iter().chain(MIX_SPACES) {
            assert_eq!(c.to(*s).to(Rgb).write(), "rgb(51, 102, 153)", "{s:?}");
        }
    }
}

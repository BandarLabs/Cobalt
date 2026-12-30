//! From what CSS says of fonts to what [`kobo_paint::FontBook`] takes: the
//! descriptors of `@font-face`, and the properties that turn features of a
//! font on.

use crate::css::asking::Asking;
use crate::css::compute;
use crate::css::decl::{Block, Holds};
use crate::css::rules::FONT_FACE;
use crate::css::value::{tokens, Cur, Env};
use crate::url::Url;
use kobo_dom::token::Token;
use kobo_flow::style::{Font, FontDetails, Letters, Pictured};
use kobo_paint::fonts::matching::{names, Slope, Span};
use kobo_paint::fonts::web::{Rule, Source};
use std::rc::Rc;

/// What a rule or a `FontFace` says, as the faces are looked up by it.
/// Addresses start from `base`.
pub fn rule(b: &Block, base: &str) -> Rule {
    let family = names(&b.value("font-family")).next().unwrap_or_default();
    let text = |name: &str| match b.value(name) {
        t if t == "auto" => String::new(),
        t => t,
    };
    let part = |name: &str| {
        let t = text(name);
        let t = t.split(' ').next()?;
        Some(t.strip_suffix('%')?.parse::<f32>().ok()? / 100.0)
    };
    let pair = |t: &str, one: &dyn Fn(&str) -> f32, usual: f32| {
        let mut all = t.split(' ').filter(|w| !w.is_empty()).map(one);
        let a = all.next().unwrap_or(usual);
        let b = all.next().unwrap_or(a);
        (a.min(b), a.max(b))
    };
    let stretch = match text("font-stretch") {
        t if t.is_empty() => text("font-width"),
        t => t,
    };
    let is_sign = family.contains("icon") || family.contains("symbol");
    let hides = match &*b.value("font-display") {
        "block" => true,
        "" | "auto" => is_sign,
        _ => false,
    };
    Rule {
        weight: weights(&text("font-weight")),
        stretch: pair(&stretch, &self::stretch, 100.0),
        slope: slope(&text("font-style")),
        letters: letters(&b.value("unicode-range")).into(),
        sources: sources(&b.value("src"), base),
        ascent: part("ascent-override"),
        descent: part("descent-override"),
        gap: part("line-gap-override"),
        scale: part("size-adjust").unwrap_or(1.0),
        features: tagged(&b.value("font-feature-settings")),
        axes: tagged(&b.value("font-variation-settings")),
        hides,
        family,
    }
}
/// A block for the descriptors of a font.
pub fn descriptors() -> Block {
    Block::new(Holds::Descriptors(FONT_FACE))
}

/// The weights a face is for. Arithmetic may come to one that there is none of,
/// and then nothing is said.
fn weights(t: &str) -> (f32, f32) {
    let all = crate::css::decl::words(t);
    let one = |w: &String| match w.contains('(') {
        true => compute::plain_number(w).unwrap_or(400.0),
        false => compute::font_weight(w, 400.0),
    };
    let all: Vec<f64> = all.iter().map(one).collect();
    if !all.iter().all(|w| (1.0..=1000.0).contains(w)) {
        return (400.0, 400.0);
    }
    let a = all.first().map_or(400.0, |w| *w as f32);
    let b = all.get(1).map_or(a, |w| *w as f32);
    (a.min(b), a.max(b))
}
fn stretch(t: &str) -> f32 {
    match t {
        "ultra-condensed" => 50.0,
        "extra-condensed" => 62.5,
        "condensed" => 75.0,
        "semi-condensed" => 87.5,
        "semi-expanded" => 112.5,
        "expanded" => 125.0,
        "extra-expanded" => 150.0,
        "ultra-expanded" => 200.0,
        _ => t
            .strip_suffix('%')
            .and_then(|n| n.parse().ok())
            .unwrap_or(100.0),
    }
}
fn slope(t: &str) -> Slope {
    let angle = |w: &str| w.strip_suffix("deg")?.parse::<f32>().ok();
    let mut words = t.split(' ');
    match words.next() {
        Some("italic") => Slope::Italic,
        Some("oblique") => {
            let a = words.next().and_then(angle).unwrap_or(14.0);
            let b = words.next().and_then(angle).unwrap_or(a);
            Slope::Oblique(a.min(b), a.max(b))
        }
        _ => Slope::Normal,
    }
}
/// `U+0-7F, U+4??` as numbers in order.
fn letters(t: &str) -> Vec<Span> {
    let one = |part: &str| {
        let part = part.trim();
        let part = part.strip_prefix("U+").or(part.strip_prefix("u+"))?;
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let number = |s: &str, unknown| u32::from_str_radix(&s.replace('?', unknown), 16).ok();
        Some((number(a, "0")?, number(b, "F")?))
    };
    let mut all: Vec<Span> = t.split(',').filter_map(one).collect();
    all.sort_unstable();
    let mut out: Vec<Span> = Vec::with_capacity(all.len());
    for s in all {
        match out.last_mut() {
            Some(l) if s.0 <= l.1.saturating_add(1) => l.1 = l.1.max(s.1),
            _ => out.push(s),
        }
    }
    out
}
/// What a font may ask of whoever reads it, by the names pages have for it.
pub fn is_tech(name: &str) -> bool {
    const KNOWN: [&str; 4] = [
        "variations",
        "features-opentype",
        "color-colrv0",
        "color-colrv1",
    ];
    KNOWN.iter().any(|k| k.eq_ignore_ascii_case(name))
}
/// What an address says of how it is to be asked for. It goes behind the address,
/// after a sign that is in none, so that files asked for in several ways are
/// several files.
pub const HOW: char = '\0';
/// The part of a `url()` after the address.
fn how(cur: &mut Cur) -> String {
    let says = Asking::read(cur).unwrap_or_default();
    let all = [
        ("cross-origin", says.across.as_deref()),
        ("integrity", says.integrity.as_deref()),
        ("referrer-policy", says.policy),
    ];
    let said = |(name, says): &(&str, Option<&str>)| Some(format!("{HOW}{name}={}", (*says)?));
    all.iter().filter_map(said).collect()
}
/// The places to look in, without those in formats nothing here can read.
fn sources(t: &str, base: &str) -> Vec<Source> {
    const KNOWN: [&str; 10] = [
        "woff2",
        "woff",
        "truetype",
        "opentype",
        "collection",
        "woff2-variations",
        "woff-variations",
        "truetype-variations",
        "opentype-variations",
        "ttf",
    ];
    let toks = tokens(t);
    let mut cur = Cur::new(&toks);
    let base = Url::parse(base, None);
    let mut out = Vec::new();
    while !cur.done() {
        let mut source = None;
        let mut is_known = true;
        while !cur.done() && !cur.take(&Token::Comma) {
            let function = cur.function();
            if let Some(Token::Url(u)) = cur.peek() {
                source = Url::parse(u, base.as_ref()).map(|u| Source::Url(u.href().into()));
            }
            let Some(mut inner) = cur.enter() else {
                cur.next();
                continue;
            };
            if matches!(function.as_deref(), Some("url" | "src")) {
                let address = match inner.next() {
                    Some(Token::Str(s)) => Url::parse(s, base.as_ref()),
                    _ => None,
                };
                let how = how(&mut inner);
                source = address.map(|u| Source::Url((u.href().to_string() + &how).into()));
                continue;
            }
            let mut words = Vec::new();
            while let Some(t) = inner.next() {
                if let Token::Str(s) | Token::Ident(s) = t {
                    words.push(s.to_string());
                }
            }
            match function.as_deref() {
                Some("local") => source = Some(Source::Local(words.join(" "))),
                Some("format") => {
                    let is_one = |w: &String| KNOWN.contains(&&*w.to_ascii_lowercase());
                    is_known &= words.iter().any(is_one);
                }
                Some("tech") => is_known &= words.iter().all(|w| is_tech(w)),
                _ => {}
            }
        }
        out.extend(source.filter(|_| is_known));
    }
    out
}
/// `"wght" 650, "smcp" on`.
fn tagged<T: Setting>(t: &str) -> Vec<([u8; 4], T)> {
    let toks = tokens(t);
    let mut out: Vec<([u8; 4], T)> = Vec::new();
    for t in &toks {
        match &t.t {
            Token::Str(s) => {
                if let Ok(tag) = s.as_bytes().try_into() {
                    out.push((tag, T::from_number(1.0)));
                }
            }
            Token::Number(n) => {
                if let Some(last) = out.last_mut() {
                    last.1 = T::from_number(n.value);
                }
            }
            Token::Ident(w) if w.eq_ignore_ascii_case("off") => {
                if let Some(last) = out.last_mut() {
                    last.1 = T::from_number(0.0);
                }
            }
            _ => {}
        }
    }
    out
}
trait Setting {
    fn from_number(n: f64) -> Self;
}
impl Setting for u32 {
    fn from_number(n: f64) -> u32 {
        n as u32
    }
}
impl Setting for f32 {
    fn from_number(n: f64) -> f32 {
        n as f32
    }
}

/// The properties that [`more`] reads.
pub const MORE: [&str; 15] = [
    "font-feature-settings",
    "font-kerning",
    "font-optical-sizing",
    "font-size-adjust",
    "font-stretch",
    "font-synthesis-style",
    "font-synthesis-weight",
    "font-variant-alternates",
    "font-variant-caps",
    "font-variant-east-asian",
    "font-variant-emoji",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variant-position",
    "font-variation-settings",
];
/// Puts into a font what the less common properties say.
pub fn more(font: &mut Font, mut value: impl FnMut(&str) -> Rc<str>) {
    let mut d = FontDetails::default();
    if let Some(old) = &font.details {
        (d.keeps_halves, d.apart) = (old.keeps_halves, old.apart);
    }
    if &*value("font-kerning") == "none" {
        d.features.push((*b"kern", 0));
    }
    let words: [(&str, &[(&str, &[u8; 4], u32)]); 5] = [
        (
            "font-variant-ligatures",
            &[
                ("none", b"liga", 0),
                ("none", b"clig", 0),
                ("none", b"calt", 0),
                ("common-ligatures", b"liga", 1),
                ("common-ligatures", b"clig", 1),
                ("no-common-ligatures", b"liga", 0),
                ("no-common-ligatures", b"clig", 0),
                ("discretionary-ligatures", b"dlig", 1),
                ("no-discretionary-ligatures", b"dlig", 0),
                ("historical-ligatures", b"hlig", 1),
                ("no-historical-ligatures", b"hlig", 0),
                ("contextual", b"calt", 1),
                ("no-contextual", b"calt", 0),
            ],
        ),
        (
            "font-variant-caps",
            &[
                ("small-caps", b"smcp", 1),
                ("all-small-caps", b"smcp", 1),
                ("all-small-caps", b"c2sc", 1),
                ("petite-caps", b"pcap", 1),
                ("all-petite-caps", b"pcap", 1),
                ("all-petite-caps", b"c2pc", 1),
                ("unicase", b"unic", 1),
                ("titling-caps", b"titl", 1),
            ],
        ),
        (
            "font-variant-numeric",
            &[
                ("lining-nums", b"lnum", 1),
                ("oldstyle-nums", b"onum", 1),
                ("proportional-nums", b"pnum", 1),
                ("tabular-nums", b"tnum", 1),
                ("diagonal-fractions", b"frac", 1),
                ("stacked-fractions", b"afrc", 1),
                ("ordinal", b"ordn", 1),
                ("slashed-zero", b"zero", 1),
            ],
        ),
        (
            "font-variant-position",
            &[("sub", b"subs", 1), ("super", b"sups", 1)],
        ),
        (
            "font-variant-east-asian",
            &[
                ("jis78", b"jp78", 1),
                ("jis83", b"jp83", 1),
                ("jis90", b"jp90", 1),
                ("jis04", b"jp04", 1),
                ("simplified", b"smpl", 1),
                ("traditional", b"trad", 1),
                ("full-width", b"fwid", 1),
                ("proportional-width", b"pwid", 1),
                ("ruby", b"ruby", 1),
            ],
        ),
    ];
    for (name, known) in words {
        let t = value(name);
        for (_, tag, v) in known.iter().filter(|k| t.split(' ').any(|w| w == k.0)) {
            d.features.push((**tag, *v));
        }
    }
    d.features.extend(tagged(&value("font-feature-settings")));
    d.axes = tagged(&value("font-variation-settings"));
    d.optical = &*value("font-optical-sizing") != "none";
    d.fake_bold = &*value("font-synthesis-weight") != "none";
    d.fake_italic = &*value("font-synthesis-style") != "none";
    d.pictured = match &*value("font-variant-emoji") {
        "text" => Pictured::Never,
        "emoji" => Pictured::Always,
        _ => Pictured::Usual,
    };
    let adjust = value("font-size-adjust");
    if &*adjust != "none" {
        let (letters, share) = match adjust.split_once(' ') {
            Some(("ex-height", share)) => (Some(Letters::Small), share),
            Some(("cap-height", share)) => (Some(Letters::Capital), share),
            // The widths of letters are left as they are.
            Some(_) => (None, ""),
            None => (Some(Letters::Small), &*adjust),
        };
        d.adjust = letters.map(|l| (l, share.parse().ok()));
    }
    font.stretch = stretch(&value("font-stretch"));
    font.details = (d != FontDetails::default()).then(|| Rc::new(d));
}

/// Puts the features into a font that `font-variant-alternates` asks for.
/// What a name in it stands for is told for a block and a name, by the rules
/// for the families of the font.
pub fn alternates(font: &mut Font, text: &str, told: impl Fn(&str, &str) -> Option<Vec<u32>>) {
    let mut out: Vec<([u8; 4], u32)> = Vec::new();
    let numbered = |a: u8, b: u8, n: u32| {
        let digit = |n: u32| b'0' + n as u8;
        (1..=99)
            .contains(&n)
            .then(|| [a, b, digit(n / 10), digit(n % 10)])
    };
    for part in text.split(')') {
        let (kind, names) = part.split_once('(').unwrap_or((part, ""));
        let mut words = kind.split_whitespace();
        if words.any(|w| w == "historical-forms") {
            out.push((*b"hist", 1));
        }
        let kind = kind.split_whitespace().last().unwrap_or("");
        for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            let Some(numbers) = told(kind, name) else {
                continue;
            };
            let first = numbers.first().copied().unwrap_or(0);
            match kind {
                "stylistic" => out.push((*b"salt", first)),
                "swash" => out.extend([(*b"swsh", first), (*b"cswh", first)]),
                "ornaments" => out.push((*b"ornm", first)),
                "annotation" => out.push((*b"nalt", first)),
                "styleset" => {
                    let tags = numbers.iter().filter_map(|&n| numbered(b's', b's', n));
                    out.extend(tags.map(|t| (t, 1)));
                }
                "character-variant" => {
                    let value = numbers.get(1).copied().unwrap_or(1);
                    out.extend(numbered(b'c', b'v', first).map(|t| (t, value)));
                }
                _ => {}
            }
        }
    }
    if out.is_empty() {
        return;
    }
    let mut d = font.details.as_deref().cloned().unwrap_or_default();
    // Settings that name a feature itself come later and count more.
    out.append(&mut d.features);
    d.features = out;
    font.details = Some(Rc::new(d));
}

/// What a list of families ends with for a language that has faces of its own,
/// and an empty text for all others.
pub fn mark_of(language: &str) -> &'static str {
    let mut parts = language.split(['-', '_']);
    let first = parts.next().unwrap_or("");
    // Written in the letters of English it has no need of any others.
    if parts.any(|p| p.eq_ignore_ascii_case("latn")) {
        return "";
    }
    let known = [
        ("ja", ",:ja"),
        ("zh", ",:zh"),
        ("ko", ",:ko"),
        ("hi", ",:hi"),
        ("ur", ",:ur"),
    ];
    let is = |k: &&(&str, &str)| k.0.eq_ignore_ascii_case(first.trim());
    known.iter().find(is).map_or("", |k| k.1)
}
/// The languages for which a font may draw a few letters in another way than
/// for all others, or keep two apart that it would else put together.
pub fn forms_of(language: &str) -> &'static str {
    let first = language.split(['-', '_']).next().unwrap_or("").trim();
    let known = [
        "tr", "az", "tt", "ba", "kk", "crh", "ro", "mo", "sr", "mk", "bg", "nl", "ca", "pl", "lt",
        "mt", "se", "mr", "ne", "fa", "sd", "ks",
    ];
    let own = known.iter().find(|k| k.eq_ignore_ascii_case(first));
    own.copied().unwrap_or("")
}
/// The mark that a list ends with.
pub fn marked(family: &str) -> &str {
    family.rfind(",:").map_or("", |at| &family[at..])
}

/// The font that the text of a `font` property names, where an em is so many
/// pixels. `None` when it is none.
pub fn shorthand(text: &str, em: f64) -> Option<Font> {
    let mut b = Block::default();
    if !b.set("font", text, false) || b.value("font-family").is_empty() {
        return None;
    }
    let env = Env {
        em,
        rem: 16.0,
        lh: em * 1.2,
        rlh: 19.2,
        width: 0.0,
        height: 0.0,
        letters: Default::default(),
        root_letters: Default::default(),
        around: [0.0; 2],
        vertical: false,
    };
    let mut font = Font {
        family: b.value("font-family").to_ascii_lowercase().into(),
        size: compute::font_size(&b.value("font-size"), &env) as f32,
        weight: compute::font_weight(&b.value("font-weight"), 400.0) as f32,
        italic: !matches!(&*b.value("font-style"), "" | "normal"),
        ..Font::default()
    };
    more(&mut font, |name| b.value(name).into());
    Some(font)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_says_how_it_is_to_be_asked_for() {
        let t = "url(\"a.ttf\" referrer-policy(no-referrer) integrity('sha256-x')) format(ttf), \
                 url('b.ttf' cross-origin(anonymous))";
        let all = sources(t, "https://a.org/");
        let want = [
            "https://a.org/a.ttf\0integrity=sha256-x\0referrer-policy=no-referrer",
            "https://a.org/b.ttf\0cross-origin=anonymous",
        ];
        assert_eq!(all, want.map(|u| Source::Url(u.into())));
    }
    #[test]
    fn a_face_is_for_the_usual_weight_if_its_own_is_none() {
        assert_eq!(weights("300 100"), (100.0, 300.0));
        assert_eq!(weights("bold"), (700.0, 700.0));
        for t in ["", "calc(2000) calc(0)", "calc(NaN)"] {
            assert_eq!(weights(t), (400.0, 400.0), "{t}");
        }
    }
    #[test]
    fn a_rule_is_read_with_its_letters_and_the_sources_that_can_be_used() {
        let mut b = descriptors();
        for (name, value) in [
            ("font-family", "\"My Font\""),
            (
                "src",
                "local(\"My Font Bold\"), url(a.eot?#x) format('embedded-opentype'), \
                 url(\"../b.woff2\") format('woff2'), url(c.ttf)",
            ),
            ("font-weight", "100 900"),
            ("font-style", "oblique 0deg 10deg"),
            ("unicode-range", "U+4??, U+0-7f, U+80-ff"),
            ("ascent-override", "90%"),
        ] {
            assert!(b.set(name, value, false), "{name}");
        }
        let r = rule(&b, "https://a.org/css/x.css");
        assert_eq!(r.family, "my font");
        assert_eq!(r.weight, (100.0, 900.0));
        assert_eq!(r.slope, Slope::Oblique(0.0, 10.0));
        assert_eq!(&*r.letters, [(0, 0xff), (0x400, 0x4ff)]);
        assert_eq!((r.ascent, r.descent, r.scale), (Some(0.9), None, 1.0));
        assert_eq!(
            r.sources,
            [
                Source::Local("My Font Bold".into()),
                Source::Url("https://a.org/b.woff2".into()),
                Source::Url("https://a.org/css/c.ttf".into()),
            ]
        );
    }

    #[test]
    fn features_come_from_properties_and_settings() {
        let mut font = Font::default();
        more(&mut font, |n| {
            match n {
                "font-variant-numeric" => "tabular-nums slashed-zero",
                "font-feature-settings" => "\"ss01\", \"liga\" off",
                "font-stretch" => "condensed",
                _ => "normal",
            }
            .into()
        });
        let d = font.details.clone().unwrap();
        assert_eq!(font.stretch, 75.0);
        assert_eq!(
            d.features,
            [(*b"tnum", 1), (*b"zero", 1), (*b"ss01", 1), (*b"liga", 0)]
        );
        alternates(
            &mut font,
            "historical-forms styleset(wide, other)",
            |kind, name| (kind == "styleset" && name == "wide").then(|| vec![2, 14]),
        );
        let d = font.details.as_ref().unwrap();
        let first = [(*b"hist", 1), (*b"ss02", 1), (*b"ss14", 1), (*b"tnum", 1)];
        assert_eq!(d.features[..4], first);
        let f = shorthand("italic bold 2em/1.5 'A b', serif", 10.0).unwrap();
        assert_eq!((f.size, f.weight, f.italic), (20.0, 700.0, true));
        assert!(shorthand("nothing", 10.0).is_none());
    }
}

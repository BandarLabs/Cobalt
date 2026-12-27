//! What the elements of a formula are to the layout: which part each one is,
//! and what is known of the signs between them.

use crate::css::value;
use kobo_dom::{ns, Dom, LocalName, NodeId};
use kobo_flow::sums::{Part, Sign, Sum};

/// Whether an element belongs to a formula.
pub fn is_in(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.name.ns == ns!(mathml))
}
/// The formula that an element is in.
pub fn whole(dom: &Dom, n: NodeId) -> Option<NodeId> {
    let mut at = is_in(dom, n).then_some(n)?;
    while let Some(up) = dom.parent(at).filter(|u| is_in(dom, *u)) {
        at = up;
    }
    Some(at)
}
/// Those with letters in them. What is written in others is not shown.
fn has_letters(tag: &str) -> bool {
    matches!(
        tag,
        "mi" | "mn" | "mo" | "mtext" | "ms" | "annotation" | "annotation-xml"
    )
}
/// Whether text right in an element shows.
pub fn shows_text(dom: &Dom, n: NodeId) -> bool {
    !is_in(dom, n) || dom.local(n).is_some_and(|t| has_letters(t))
}
fn attr(dom: &Dom, n: NodeId, name: &str) -> Option<String> {
    dom.attr(n, &LocalName::from(name)).map(|v| v.to_str())
}
fn is(dom: &Dom, n: NodeId, name: &str) -> Option<bool> {
    let v = attr(dom, n, name)?;
    match &*v.trim().to_ascii_lowercase() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}
fn kids(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    let all = dom.children(n).filter(|k| dom.element(*k).is_some());
    all.collect()
}

/// What styles say of an element, as far as formulas want to know it.
pub struct Said {
    pub em: f32,
    /// The height of a small letter.
    pub ex: f32,
    /// `math-style: normal`, and `math-shift: compact`.
    pub open: bool,
    pub cramped: bool,
}
impl Said {
    /// A length as attributes of formulas have it.
    fn len(&self, t: &str) -> Option<f32> {
        let t = t.trim();
        let named = match t {
            "veryverythinmathspace" => 1.0,
            "verythinmathspace" => 2.0,
            "thinmathspace" => 3.0,
            "mediummathspace" => 4.0,
            "thickmathspace" => 5.0,
            "verythickmathspace" => 6.0,
            "veryverythickmathspace" => 7.0,
            _ => 0.0,
        };
        if named > 0.0 {
            return Some(named / 18.0 * self.em);
        }
        let (n, unit) = value::single(&t.to_ascii_lowercase())?;
        let by = match &*unit {
            "em" => self.em,
            "ex" => self.ex,
            "px" => 1.0,
            "pt" => 96.0 / 72.0,
            "pc" => 16.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            "" if n == 0.0 => 1.0,
            _ => return None,
        };
        Some((n as f32 * by).clamp(-1e5, 1e5))
    }
}

/// The part that an element of a formula is, `None` for what is laid out like
/// elsewhere.
pub fn part_of(dom: &Dom, n: NodeId, said: &Said) -> Option<Sum> {
    if !is_in(dom, n) {
        return None;
    }
    let len = |name: &str| attr(dom, n, name).and_then(|t| said.len(&t));
    let tag = dom.local(n)?;
    let count = kids(dom, n).len();
    let part = match &**tag {
        "math" => Part::Whole,
        "mi" | "mn" | "mtext" | "ms" => Part::Letters,
        // What stands in an annotation is a page of its own.
        "annotation" | "annotation-xml" | "mtable" | "mtr" => return None,
        "mo" => match sign(dom, n, said) {
            Some(s) => Part::Sign(s),
            None => Part::Letters,
        },
        "mspace" => Part::Room([
            len("width").unwrap_or(0.0),
            len("height").unwrap_or(0.0),
            len("depth").unwrap_or(0.0),
        ]),
        "mfrac" => {
            let line = attr(dom, n, "linethickness");
            Part::Fraction(line.and_then(|t| match &*t {
                "thin" => Some(0.02 * said.em),
                "thick" => Some(0.08 * said.em),
                t => said.len(t),
            }))
        }
        "msqrt" => Part::Root(false),
        "mroot" => Part::Root(true),
        "msub" if count == 2 => Part::Scripts([true, false]),
        "msup" if count == 2 => Part::Scripts([false, true]),
        "msubsup" if count == 3 => Part::Scripts([true, true]),
        "mmultiscripts" => {
            let all = kids(dom, n);
            let is_mark = |k: &NodeId| dom.local(*k).is_some_and(|t| &**t == "mprescripts");
            // The mark itself is none of the pairs.
            Part::Many(all.iter().position(is_mark).map(|n| n as u16))
        }
        "munder" | "mover" | "munderover"
            if count == if &**tag == "munderover" { 3 } else { 2 } =>
        {
            let has = [&**tag != "mover", &**tag != "munder"];
            Part::Limits(has, [under_mark(dom, n), over_mark(dom, n)])
        }
        "mpadded" => Part::Padded(
            [len("width"), len("height"), len("depth")],
            [
                len("lspace").unwrap_or(0.0).max(0.0),
                len("voffset").unwrap_or(0.0),
            ],
        ),
        "menclose" => {
            let of = attr(dom, n, "notation").unwrap_or("longdiv".into());
            let has = |w: &str| of.split_ascii_whitespace().any(|x| x == w);
            let all = has("box") || has("roundedbox") || has("circle");
            let long = has("longdiv") || has("actuarial");
            Part::Framed([
                all || has("top") || long,
                all || has("right") || has("actuarial") || has("madruwb"),
                all || has("bottom") || has("madruwb"),
                all || has("left") || has("longdiv"),
                has("horizontalstrike"),
            ])
        }
        _ => Part::Row,
    };
    Some(Sum {
        part,
        open: said.open,
        cramped: said.cramped,
    })
}
fn under_mark(dom: &Dom, n: NodeId) -> bool {
    is(dom, n, "accentunder").unwrap_or(false)
}
/// Whether what is above another one is a mark of it: an attribute says so, or
/// it is a sign that is nothing else.
pub fn over_mark(dom: &Dom, n: NodeId) -> bool {
    is(dom, n, "accent").unwrap_or_else(|| {
        let Some(&last) = kids(dom, n).last() else {
            return false;
        };
        dom.local(last).is_some_and(|t| &**t == "mo") && {
            let own = is(dom, last, "accent");
            own.unwrap_or_else(|| {
                letter(dom, last).is_some_and(|c| {
                    matches!(u32::from(c), 0x5e | 0x5f | 0x60 | 0x7e | 0xa8 | 0xaf | 0xb4 | 0xb8
                        | 0x2c6..=0x2df | 0x300..=0x36f | 0x203e | 0x20d0..=0x20ef)
                })
            })
        }
    })
}
/// The one letter in an element, if there is no more.
fn letter(dom: &Dom, n: NodeId) -> Option<char> {
    let text = dom.text_of(n).to_str();
    let mut all = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\u{fe0e}' | '\u{338}'));
    let c = all.next()?;
    all.next().is_none().then_some(c)
}

/// Where a sign stands to what is around it.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Before,
    Between,
    After,
}
fn form(dom: &Dom, n: NodeId) -> Form {
    if let Some(f) = attr(dom, n, "form") {
        match &*f.trim().to_ascii_lowercase() {
            "prefix" => return Form::Before,
            "infix" => return Form::Between,
            "postfix" => return Form::After,
            _ => {}
        }
    }
    // It may have letters above it, or be alone in a row.
    let mut at = n;
    for _ in 0..16 {
        let Some(up) = dom.parent(at).filter(|u| is_in(dom, *u)) else {
            break;
        };
        let tag = dom.local(up).map(|t| t.to_string()).unwrap_or_default();
        // Only those next to it are looked at, as a row may be of any length.
        let beside = |go: fn(&Dom, NodeId) -> Option<NodeId>, rooms_too: bool| {
            let mut k = go(dom, at);
            while let Some(n) = k {
                let is_room = dom.local(n).is_some_and(|t| &**t == "mspace");
                if dom.element(n).is_some() && (rooms_too || !is_room) {
                    return true;
                }
                k = go(dom, n);
            }
            false
        };
        let (before, after) = (|d: &Dom, n| d.node(n).prev, |d: &Dom, n| d.node(n).next);
        let is_row = !matches!(
            &*tag,
            "mfrac"
                | "msub"
                | "msup"
                | "msubsup"
                | "munder"
                | "mover"
                | "munderover"
                | "mroot"
                | "mmultiscripts"
                | "semantics"
                | "maction"
        );
        if !is_row {
            if beside(before, true) {
                return Form::Between;
            }
            at = up;
            continue;
        }
        return match (beside(before, false), beside(after, false)) {
            (false, false) if !matches!(&*tag, "math" | "mtd") => {
                at = up;
                continue;
            }
            (false, true) => Form::Before,
            (true, false) => Form::After,
            _ => Form::Between,
        };
    }
    Form::Between
}

/// What is known of a sign: the room around it in parts of 18 to the em, and
/// how it grows.
#[derive(Clone, Copy, Default)]
struct Known {
    apart: [u8; 2],
    grows: bool,
    even: bool,
    large: bool,
    moves: bool,
}
fn known(c: char, form: Form) -> Option<Known> {
    use Form::{After, Before, Between};
    let n = u32::from(c);
    let apart = |a, b| Known {
        apart: [a, b],
        ..Known::default()
    };
    let grows = |k: Known, even| Known {
        grows: true,
        even,
        ..k
    };
    let opens = matches!(
        n,
        0x28 | 0x5b
            | 0x7b
            | 0x2308
            | 0x230a
            | 0x2329
            | 0x2772
            | 0x27e6
            | 0x27e8
            | 0x27ea
            | 0x27ec
            | 0x27ee
            | 0x2983
            | 0x2985
            | 0x2997
            | 0x3008
            | 0x23b0
    );
    let closes = matches!(
        n,
        0x29 | 0x5d
            | 0x7d
            | 0x2309
            | 0x230b
            | 0x232a
            | 0x2773
            | 0x27e7
            | 0x27e9
            | 0x27eb
            | 0x27ed
            | 0x27ef
            | 0x2984
            | 0x2986
            | 0x2998
            | 0x3009
            | 0x23b1
    );
    let bars = matches!(n, 0x7c | 0x2016 | 0x2223 | 0x2225 | 0x2980);
    let sums = matches!(
        n,
        0x220f..=0x2211 | 0x22c0..=0x22c3 | 0x2140 | 0x2a00..=0x2a0a | 0x2a1d | 0x2a1e | 0x2afc | 0x2aff
    );
    let integrals = matches!(n, 0x222b..=0x2233 | 0x2a0b..=0x2a1c);
    Some(match form {
        Before => match n {
            _ if opens || bars => grows(apart(0, 0), true),
            _ if sums => Known {
                even: true,
                large: true,
                moves: true,
                ..apart(3, 3)
            },
            _ if integrals => Known {
                even: true,
                large: true,
                ..apart(3, 3)
            },
            0x221a..=0x221c => grows(apart(3, 0), true),
            0x2145 | 0x2146 | 0x2202 | 0x2207 => apart(3, 0),
            0x21
            | 0x2b
            | 0x2d
            | 0xac
            | 0xb1
            | 0x2018
            | 0x201c
            | 0x2200
            | 0x2201
            | 0x2203
            | 0x2204
            | 0x2212
            | 0x2213
            | 0x221f..=0x2222
            | 0x2234
            | 0x2235
            | 0x223c
            | 0x2310
            | 0x2319
            | 0x2795
            | 0x2796
            | 0x2aec
            | 0x2aed => apart(0, 0),
            _ => return None,
        },
        After => match n {
            _ if closes || bars => grows(apart(0, 0), true),
            0x5e
            | 0x5f
            | 0x7e
            | 0xaf
            | 0x2c6
            | 0x2c7
            | 0x2c9
            | 0x2cd
            | 0x2dc
            | 0x302
            | 0x303
            | 0x304
            | 0x305
            | 0x332
            | 0x203e
            | 0x23b4
            | 0x23b5
            | 0x23dc..=0x23e1 => grows(apart(0, 0), false),
            0x21
            | 0x22
            | 0x25
            | 0x26
            | 0x27
            | 0x60
            | 0xa8
            | 0xb0
            | 0xb2..=0xb4
            | 0xb8
            | 0xb9
            | 0x2ca
            | 0x2cb
            | 0x2d8..=0x2da
            | 0x2dd
            | 0x311
            | 0x2019
            | 0x201a
            | 0x201b
            | 0x201d
            | 0x201e
            | 0x201f
            | 0x2032..=0x2037
            | 0x2057
            | 0x20db
            | 0x20dc => apart(0, 0),
            _ => return None,
        },
        Between => match n {
            0x2061..=0x2064 => apart(0, 0),
            0x2c | 0x3b => apart(0, 3),
            0x3a => apart(0, 3),
            0x5c | 0x5f if form == Between => apart(0, 0),
            _ if bars => grows(apart(5, 5), true),
            0x2190..=0x21ff | 0x27f0..=0x27ff | 0x2900..=0x297f => grows(apart(5, 5), false),
            0x2b
            | 0x2d
            | 0xb1
            | 0x2212..=0x2214
            | 0x2216
            | 0x2227..=0x222a
            | 0x2238
            | 0x228c..=0x228e
            | 0x2293..=0x2296
            | 0x229d..=0x229f
            | 0x22bb..=0x22bd
            | 0x22ce
            | 0x22cf
            | 0x22d2
            | 0x22d3
            | 0x2795
            | 0x2796 => apart(4, 4),
            0x2f => apart(0, 0),
            0x25
            | 0x2a
            | 0x2e
            | 0xb7
            | 0xd7
            | 0xf7
            | 0x2022
            | 0x2043
            | 0x2044
            | 0x2206
            | 0x2215
            | 0x2217..=0x2219
            | 0x2240
            | 0x2297..=0x229b
            | 0x22a0
            | 0x22a1
            | 0x22a4
            | 0x22ba
            | 0x22c4..=0x22c7
            | 0x22c9..=0x22cc
            | 0x2305
            | 0x2306
            | 0x25cb
            | 0x2a1d
            | 0x2a2f
            | 0x2a3f => apart(3, 3),
            0x3c..=0x3e
            | 0x2208..=0x220d
            | 0x221d
            | 0x2224
            | 0x2226
            | 0x2236
            | 0x2237
            | 0x2239
            | 0x223a..=0x223f
            | 0x2241..=0x228b
            | 0x228f..=0x2292
            | 0x22a2
            | 0x22a3
            | 0x22a5..=0x22b8
            | 0x22c8
            | 0x22cd
            | 0x22d0
            | 0x22d1
            | 0x22d4..=0x22ff
            | 0x25b2..=0x25c3
            | 0x2a66..=0x2adf => apart(5, 5),
            _ => return None,
        },
    })
}
fn sign(dom: &Dom, n: NodeId, said: &Said) -> Option<Sign> {
    let c = letter(dom, n);
    let f = form(dom, n);
    let usual = Known {
        apart: [5, 5],
        ..Known::default()
    };
    let known = |c: char| {
        let all = [f, Form::Between, Form::After, Form::Before];
        all.into_iter().find_map(|f| known(c, f))
    };
    let k = c.and_then(known).unwrap_or(usual);
    let is_it = |name, usual| is(dom, n, name).unwrap_or(usual);
    let len = |name: &str| attr(dom, n, name);
    let apart = |name: &str, usual: u8| {
        let own = len(name).and_then(|t| said.len(&t));
        own.unwrap_or(f32::from(usual) / 18.0 * said.em)
    };
    let bound = |name: &str, usual: f32| {
        let Some(t) = len(name) else { return usual };
        // Without a unit it is as many times as large as the letters are.
        match (t.trim().parse::<f32>(), t.trim().strip_suffix('%')) {
            (Ok(x), _) if x.is_finite() => x * said.em,
            (_, Some(x)) => x.parse::<f32>().map_or(usual, |x| x / 100.0 * said.em),
            _ => said.len(&t).unwrap_or(usual),
        }
    };
    let large = is_it("largeop", k.large);
    Some(Sign {
        // Several letters never grow, though they may have room around them.
        letter: match c {
            Some('-') => '\u{2212}',
            c => c.unwrap_or('\0'),
        },
        apart: [apart("lspace", k.apart[0]), apart("rspace", k.apart[1])],
        grows: c.is_some() && is_it("stretchy", k.grows),
        even: is_it("symmetric", k.even),
        large: c.is_some() && large,
        moves: is_it("movablelimits", k.moves),
        bounds: [bound("minsize", 0.0), bound("maxsize", 1e6)],
    })
}

/// The letters of a text as they are drawn in a formula: a name of one letter
/// leans, and some attributes ask for letters of another shape.
pub fn shaped(dom: &Dom, n: NodeId, text: &str) -> Option<String> {
    if !is_in(dom, n) {
        return None;
    }
    let tag = dom.local(n)?;
    let one = || {
        let mut all = text.trim().chars();
        all.next().is_some() && all.next().is_none()
    };
    let asked = attr(dom, n, "mathvariant").map(|v| v.trim().to_ascii_lowercase());
    let shape = match (&**tag, asked.as_deref()) {
        ("mo", _) if text.trim() == "-" => return Some(text.replace('-', "\u{2212}")),
        ("mi" | "mn" | "mo" | "mtext" | "ms", Some(v)) if v != "normal" => match v {
            "italic" => 1,
            "bold" => 0,
            "bold-italic" => 2,
            "double-struck" => 8,
            "script" => 3,
            "bold-script" => 4,
            "fraktur" => 5,
            "bold-fraktur" => 7,
            "sans-serif" => 9,
            "monospace" => 13,
            _ => return None,
        },
        ("mi", None) if one() => 1,
        _ => return None,
    };
    Some(text.chars().map(|c| other_shape(c, shape)).collect())
}
/// The letter with the same meaning in one of the alphabets for formulas, by
/// the number of that.
fn other_shape(c: char, shape: u32) -> char {
    let n = u32::from(c);
    let at = match c {
        'A'..='Z' => n - 0x41,
        'a'..='z' => n - 0x61 + 26,
        '\u{391}'..='\u{3a9}'
        | '\u{3b1}'..='\u{3c9}'
        | '\u{2202}'
        | '\u{3d5}'
        | '\u{3f5}'
        | '\u{3d1}' => {
            let base = match shape {
                0 => 0x1d6a8,
                1 => 0x1d6e2,
                2 => 0x1d71c,
                _ => return c,
            };
            // Capitals of a name stand upright in most formulas, as those
            // that write them say when they do not.
            let at = match n {
                0x2202 => 51,
                0x3f5 => 52,
                0x3d1 => 53,
                0x3d5 => 55,
                0x3b1.. => n - 0x3b1 + 26,
                _ => n - 0x391,
            };
            return char::from_u32(base + at).unwrap_or(c);
        }
        '0'..='9' => {
            let base = match shape {
                0 => 0x1d7ce,
                8 => 0x1d7d8,
                9 => 0x1d7e2,
                13 => 0x1d7f6,
                _ => return c,
            };
            return char::from_u32(base + n - 0x30).unwrap_or(c);
        }
        _ => return c,
    };
    // Letters that were there before the alphabets have no second place.
    let elsewhere = match (shape, c) {
        (1, 'h') => '\u{210e}',
        (3, 'B') => '\u{212c}',
        (3, 'E') => '\u{2130}',
        (3, 'F') => '\u{2131}',
        (3, 'H') => '\u{210b}',
        (3, 'I') => '\u{2110}',
        (3, 'L') => '\u{2112}',
        (3, 'M') => '\u{2133}',
        (3, 'R') => '\u{211b}',
        (3, 'e') => '\u{212f}',
        (3, 'g') => '\u{210a}',
        (3, 'o') => '\u{2134}',
        (5, 'C') => '\u{212d}',
        (5, 'H') => '\u{210c}',
        (5, 'I') => '\u{2111}',
        (5, 'R') => '\u{211c}',
        (5, 'Z') => '\u{2128}',
        (8, 'C') => '\u{2102}',
        (8, 'H') => '\u{210d}',
        (8, 'N') => '\u{2115}',
        (8, 'P') => '\u{2119}',
        (8, 'Q') => '\u{211a}',
        (8, 'R') => '\u{211d}',
        (8, 'Z') => '\u{2124}',
        _ => '\0',
    };
    if elsewhere != '\0' {
        return elsewhere;
    }
    // Bold, slanted, both, script, its bold, black letter, double, bold black.
    let row = match shape {
        6 | 8 => 6,
        s => s,
    };
    char::from_u32(0x1d400 + row * 52 + at).unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage as Page, Options};
    use kobo_paint::scene::Item;
    use std::rc::Rc;

    fn page_of(body: &str) -> Page {
        let options = Options {
            width: 600,
            height: 800,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = Page::new("https://a.test/", options, net);
        let head = "<!DOCTYPE html><style>body{margin:0;font-size:20px}</style>";
        p.read(&format!("{head}{body}"));
        p.end();
        p
    }
    /// Left, top, right and bottom of an element.
    fn sides(p: &mut Page, id: &str) -> [f32; 4] {
        let code = format!(
            "(()=>{{let r=document.getElementById('{id}').getBoundingClientRect();\
             return [r.left,r.top,r.right,r.bottom].join(' ')}})()"
        );
        let text = p.eval(&code).expect("its sides");
        let all: Vec<f32> = text
            .split(' ')
            .map(|x| x.parse().expect("a number"))
            .collect();
        [all[0], all[1], all[2], all[3]]
    }
    fn is_near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0
    }
    /// How far to the right and down there is something to be seen.
    fn ends(p: &mut Page) -> [f32; 2] {
        let code = "(()=>{let r=document.createRange();r.selectNodeContents(document.body);\
             let a=[...r.getClientRects()].filter(r=>r.width);\
             return [Math.max(...a.map(r=>r.right)),Math.max(...a.map(r=>r.bottom))].join(' ')})()";
        let text = p.eval(code).expect("its ends");
        let (x, y) = text.split_once(' ').expect("two numbers");
        [x.parse().expect("a number"), y.parse().expect("a number")]
    }

    #[test]
    fn a_fraction_has_its_upper_part_above_the_lower_one_and_both_in_the_middle() {
        let mut p = page_of(
            "a <math><mfrac><mi id=n>a</mi><mrow id=d><mi>b</mi><mo>+</mo><mn>1</mn></mrow>
             </mfrac></math> b",
        );
        let (n, d) = (sides(&mut p, "n"), sides(&mut p, "d"));
        assert!(n[3] <= d[1] + 0.5, "{n:?} {d:?}");
        assert!(is_near(n[0] + n[2], d[0] + d[2]), "{n:?} {d:?}");
        // Without the room of a whole line it is smaller.
        assert!(d[3] - d[1] < 16.0, "{d:?}");
    }
    #[test]
    fn a_power_is_higher_and_smaller_and_an_index_lower() {
        let mut p = page_of(
            "<math><msubsup><mi id=x>x</mi><mi id=i>i</mi><mn id=n>2</mn></msubsup></math>",
        );
        let [x, i, n] = ["x", "i", "n"].map(|e| sides(&mut p, e));
        assert!(n[0] >= x[2] - 0.1 && i[0] >= x[2] - 0.1);
        assert!(n[1] < x[1] + 1.0 && n[3] < x[3] - 6.0, "{x:?} {n:?}");
        assert!(i[3] > x[3] - 1.0 && i[1] > x[1] + 6.0, "{x:?} {i:?}");
        assert!(is_near((n[3] - n[1]) / (x[3] - x[1]) * 10.0, 7.1));
    }
    #[test]
    fn the_limits_of_a_sum_stand_above_and_below_it_only_where_there_is_room() {
        let sum = "<munderover><mo id=s>\u{2211}</mo><mi id=u>i</mi><mi id=o>n</mi></munderover>";
        let mut p = page_of(&format!("<math display=block>{sum}</math>"));
        let [s, u, o] = ["s", "u", "o"].map(|e| sides(&mut p, e));
        assert!(
            o[3] <= s[1] + 1.0 && u[1] >= s[3] - 1.0,
            "{s:?} {u:?} {o:?}"
        );
        assert!(s[3] - s[1] > 25.0, "it is large: {s:?}");
        let mut p = page_of(&format!("<math>{sum}</math>"));
        let [s, u, o] = ["s", "u", "o"].map(|e| sides(&mut p, e));
        assert!(
            o[0] >= s[2] - 1.0 && u[0] >= s[2] - 1.0,
            "{s:?} {u:?} {o:?}"
        );
    }
    #[test]
    fn brackets_grow_with_what_is_between_them_unless_they_are_told_not_to() {
        let mut p = page_of(
            "<math display=block><mrow><mo id=a>(</mo><mfrac id=f><mi>a</mi><mi>b</mi></mfrac>
             <mo id=b stretchy=false>)</mo></mrow></math>",
        );
        let [a, b, f] = ["a", "b", "f"].map(|e| sides(&mut p, e));
        assert!(a[3] - a[1] >= 0.8 * (f[3] - f[1]), "{a:?} {f:?}");
        assert!(b[3] - b[1] <= 21.0, "{b:?}");
    }
    #[test]
    fn a_formula_stands_on_the_line_around_it() {
        let mut p = page_of(
            "<span id=t>x<img id=l style='width:1px;height:1px'></span>
             <math><mi>x</mi><mspace id=s width=1px height=1px></mspace></math>",
        );
        let (l, s) = (sides(&mut p, "l"), sides(&mut p, "s"));
        assert!(is_near(l[3], s[3]), "{l:?} {s:?}");
    }
    #[test]
    fn a_long_formula_goes_on_in_the_next_line_and_one_that_cannot_gets_smaller() {
        let many = "<mi>a</mi><mo>+</mo>".repeat(40);
        let mut p = page_of(&format!(
            "<div style='width:300px'><math display=block id=m>{many}<mi id=z>z</mi></math></div>"
        ));
        let (m, z) = (sides(&mut p, "m"), sides(&mut p, "z"));
        assert!(z[2] <= 301.0 && z[1] > 40.0, "{z:?}");
        assert!(m[3] >= z[3] - 1.0, "{m:?} {z:?}");
        let cells = "<mtd><mn>1234567</mn></mtd>".repeat(5);
        let mut p = page_of(&format!(
            "<div style='width:300px'><math display=block><mtable id=t><mtr>{cells}</mtr>
             </mtable></math></div>"
        ));
        let t = sides(&mut p, "t");
        assert!(t[0] >= -1.0 && t[2] <= 301.5, "{t:?}");
        // With more room it has its own size again.
        p.eval("document.querySelector('div').style.width='600px'")
            .expect("set");
        let wide = sides(&mut p, "t");
        assert!(wide[2] - wide[0] > 1.2 * (t[2] - t[0]), "{wide:?} {t:?}");
    }
    #[test]
    fn what_a_formula_was_written_from_is_not_shown() {
        let formula = "<mrow><mi>q</mi><mo>=</mo><mn>1</mn></mrow>";
        let alone = ends(&mut page_of(&format!("<math>{formula}</math>")));
        let both = ends(&mut page_of(&format!(
            "<math><semantics>{formula}<annotation encoding='application/x-tex'>q = 1</annotation>
             </semantics></math>"
        )));
        assert_eq!(alone, both);
    }
    #[test]
    fn a_sign_that_has_no_larger_form_is_still_there() {
        let mut p = page_of(
            "<math><mover><mrow id=b><mi>a</mi><mi>b</mi><mi>c</mi></mrow>
             <mo id=o stretchy=true>\u{21bc}</mo></mover></math>",
        );
        let (b, o) = (sides(&mut p, "b"), sides(&mut p, "o"));
        assert!(o[2] - o[0] > 5.0 && o[3] <= b[1] + 1.0, "{b:?} {o:?}");
    }
    #[test]
    fn marks_stand_close_above_their_letter() {
        let mut p = page_of(
            "<math><mover accent=true><mi id=x>x</mi><mo id=h stretchy=false>^</mo></mover>
             <mover accent=true><mi id=y>B</mi><mo id=i stretchy=false>^</mo></mover></math>",
        );
        let [x, h, y, i] = ["x", "h", "y", "i"].map(|e| sides(&mut p, e));
        let (low, high) = (x[1] - h[1], y[1] - i[1]);
        assert!(
            low.abs() < 3.0 && high > low + 3.0,
            "{x:?} {h:?} {y:?} {i:?}"
        );
    }
    #[test]
    fn what_is_in_a_cell_with_a_height_of_its_own_stands_where_it_is_asked_to() {
        let mut p = page_of(
            "<div style='display:table'><div style='display:table-row'>
             <div style='display:table-cell;height:100px;vertical-align:bottom'>
             <div id=a style='height:20px'></div></div>
             <div style='display:table-cell;height:80px;vertical-align:middle'>
             <div id=b style='height:20px'></div></div></div></div>",
        );
        assert_eq!(sides(&mut p, "a")[1], 80.0);
        assert_eq!(sides(&mut p, "b")[1], 40.0);
    }
    #[test]
    fn what_scripts_change_in_a_formula_is_seen() {
        let mut p =
            page_of("<math><msup><mi id=x>x</mi><mn id=n>2</mn></msup><mo id=o>=</mo></math>");
        let before = sides(&mut p, "o");
        p.eval("document.getElementById('n').textContent='1234'")
            .expect("set");
        let after = sides(&mut p, "o");
        assert!(after[0] > before[0] + 10.0, "{before:?} {after:?}");
        p.eval("document.getElementById('o').setAttribute('lspace','2em')")
            .expect("set");
        assert!(sides(&mut p, "o")[0] > after[0] + 20.0);
    }
    #[test]
    fn a_formula_within_very_many_others_is_no_harm() {
        let deep = "<msqrt><mrow><mfrac>".repeat(4000);
        let mut p = page_of(&format!("<math>{deep}<mi>x</mi>"));
        p.scene().expect("a page");
    }
    #[test]
    fn a_sign_knows_where_it_stands_whatever_room_is_beside_it() {
        // Before one thing it has no room around it, and between two it has.
        let mut p = page_of(
            "<math><mspace width=5px /><mo id=a>-</mo><mi id=x>x</mi><mo id=b>-</mo>
             <mi id=y>y</mi></math>",
        );
        let [a, x, b, y] = ["a", "x", "b", "y"].map(|e| sides(&mut p, e));
        assert!(x[0] - a[2] < 0.5, "{a:?} {x:?}");
        assert!(b[0] - x[2] > 3.0 && y[0] - b[2] > 3.0, "{x:?} {b:?} {y:?}");
    }
    #[test]
    fn styles_hold_in_formulas() {
        let mut p = page_of(
            "<style>#g{display:none} #c{color:#123456}</style>
             <math><mi id=g>g</mi><mi id=c>c</mi></math>",
        );
        let s = p.scene().expect("a page");
        let colors: Vec<_> = s
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Text(r) => Some(r.color.0),
                _ => None,
            })
            .collect();
        assert_eq!(colors, [[0x12, 0x34, 0x56, 0xff]]);
    }
}

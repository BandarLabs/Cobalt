//! What the elements of a formula are to the layout: which part each one is,
//! and what is known of the signs between them.

use super::signs::{is_flat, known, Form};
use crate::css::value;
use kobo_dom::{ns, Dom, LocalName, NodeId};
use kobo_flow::sums::{Far, Part, Sign, Sum};

/// Whether an element belongs to a formula.
pub fn is_in(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.name.ns == ns!(mathml))
}
/// Whether an element of a formula shows nothing, whatever is in it.
pub fn is_empty(dom: &Dom, n: NodeId) -> bool {
    is_in(dom, n) && dom.local(n).is_some_and(|t| &**t == "mspace")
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
    /// The same for one that may tell a share of what is usual. A number alone
    /// is one too.
    fn far(&self, t: &str) -> Option<Far> {
        let t = t.trim();
        let (n, by) = match t.strip_suffix('%') {
            Some(n) => (n, 0.01),
            None => (t, 1.0),
        };
        match n.parse::<f32>() {
            Ok(x) if x.is_finite() => Some(Far::Share((x * by).clamp(-1e4, 1e4))),
            // Names of spaces are for spaces.
            _ if t.ends_with("mathspace") => None,
            _ => self.len(t).map(Far::Px),
        }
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
    let part = match &**tag {
        "math" => Part::Whole,
        "mi" | "mn" | "ms" => Part::Letters,
        "mtext" => Part::Words,
        "mtd" => Part::Cell,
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
                "thin" => Some(Far::Px(0.02 * said.em)),
                "thick" => Some(Far::Px(0.08 * said.em)),
                t => said.far(t),
            }))
        }
        "msqrt" => Part::Root(false),
        "mroot" => Part::Root(true),
        "msub" => Part::Scripts([true, false]),
        "msup" => Part::Scripts([false, true]),
        "msubsup" => Part::Scripts([true, true]),
        "mmultiscripts" => Part::Many,
        // Anywhere else it is a row like any element that nobody knows.
        "mprescripts" if is_among_scripts(dom, n) => Part::Mark,
        "munder" | "mover" | "munderover" => {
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
fn is_among_scripts(dom: &Dom, n: NodeId) -> bool {
    let up = dom.parent(n).filter(|u| is_in(dom, *u));
    up.and_then(|u| dom.local(u))
        .is_some_and(|t| &**t == "mmultiscripts")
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
/// The one letter in an element, if there is no more. A line through it does
/// not count, and neither does what asks for a plain letter.
fn letter(dom: &Dom, n: NodeId) -> Option<char> {
    let text = dom.text_of(n).to_str();
    let mut all = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, '\u{fe0e}' | '\u{338}' | '\u{20d2}'));
    let c = all.next()?;
    all.next().is_none().then_some(c)
}
/// Whether there is nothing but room and words in an element. A sign beside it
/// does not stand beside a part of the formula.
fn is_room(dom: &Dom, n: NodeId, depth: u32) -> bool {
    dom.local(n).is_some_and(|t| match &**t {
        "mspace" | "mtext" => true,
        "mrow" | "mstyle" | "mphantom" | "mpadded" | "merror" => {
            let mut kids = dom.children(n).filter(|k| dom.element(*k).is_some());
            depth > 0 && kids.all(|k| is_room(dom, k, depth - 1))
        }
        _ => false,
    })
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
                if dom.element(n).is_some() && (rooms_too || !is_room(dom, n, 4)) {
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
                // What stands above, below or beside another one belongs to it.
                return match &*tag {
                    "mfrac" | "mroot" => Form::Between,
                    _ => Form::After,
                };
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
fn sign(dom: &Dom, n: NodeId, said: &Said) -> Option<Sign> {
    let c = letter(dom, n);
    let k = known(dom.text_of(n).to_str().trim(), form(dom, n));
    let is_it = |name, usual| is(dom, n, name).unwrap_or(usual);
    let apart = |name: &str, usual: u8| {
        let own = attr(dom, n, name).and_then(|t| said.len(&t));
        own.unwrap_or(f32::from(usual) / 18.0 * said.em)
    };
    let bound = |name: &str, usual: Far| {
        let own = attr(dom, n, name).and_then(|t| said.far(&t));
        own.unwrap_or(usual)
    };
    Some(Sign {
        // Several letters never grow, though they may have room around them.
        letter: match c {
            Some('-') => '\u{2212}',
            c => c.unwrap_or('\0'),
        },
        apart: [apart("lspace", k.apart[0]), apart("rspace", k.apart[1])],
        grows: c.is_some() && is_it("stretchy", k.grows()),
        flat: c.is_some_and(is_flat),
        even: is_it("symmetric", k.even()),
        large: c.is_some() && is_it("largeop", k.large()),
        moves: is_it("movablelimits", k.moves()),
        bounds: [
            bound("minsize", Far::Share(1.0)),
            bound("maxsize", Far::Px(1e6)),
        ],
    })
}

/// The one letter of a name as it is written in a formula. Longer names stand
/// upright, as they are words.
pub fn leaning(text: &str) -> Option<String> {
    let mut all = text.trim().chars();
    let c = all.next()?;
    all.next().is_none().then(|| other_shape(c, 1).to_string())
}
/// The letters of a text as they are drawn in a formula, where its attributes
/// ask for letters of another shape.
pub fn shaped(dom: &Dom, n: NodeId, text: &str) -> Option<String> {
    if !is_in(dom, n) {
        return None;
    }
    let tag = dom.local(n)?;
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
        | '\u{2207}'
        | '\u{3d1}'
        | '\u{3d5}'
        | '\u{3d6}'
        | '\u{3f0}'
        | '\u{3f1}'
        | '\u{3f4}'
        | '\u{3f5}' => {
            let base = match shape {
                0 => 0x1d6a8,
                1 => 0x1d6e2,
                2 => 0x1d71c,
                _ => return c,
            };
            // Capitals of a name stand upright in most formulas, as those
            // that write them say when they do not.
            let at = match n {
                0x3f4 => 17,
                0x2207 => 25,
                0x2202 => 51,
                0x3f5 => 52,
                0x3d1 => 53,
                0x3f0 => 54,
                0x3d5 => 55,
                0x3f1 => 56,
                0x3d6 => 57,
                0x3b1.. => n - 0x3b1 + 26,
                _ => n - 0x391,
            };
            return char::from_u32(base + at).unwrap_or(c);
        }
        // Without their dots, as marks take the place of those.
        '\u{131}' if shape == 1 => return '\u{1d6a4}',
        '\u{237}' if shape == 1 => return '\u{1d6a5}',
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
        page_with(body, false)
    }
    fn page_with(body: &str, fits_formulas: bool) -> Page {
        let options = Options {
            fits_formulas,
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
        let long = format!(
            "<div style='width:300px'><math display=block id=m>{many}<mi id=z>z</mi></math></div>"
        );
        // Who does not ask for that gets one long line at its own size.
        let mut p = page_of(&long);
        let (m, z) = (sides(&mut p, "m"), sides(&mut p, "z"));
        assert!(z[2] > 500.0 && z[1] < 30.0, "{z:?}");
        assert!(is_near(m[2] - m[0], 300.0) && m[0] == 0.0, "{m:?}");
        let mut p = page_with(&long, true);
        let (m, z) = (sides(&mut p, "m"), sides(&mut p, "z"));
        assert!(z[2] <= 301.0 && z[1] > 40.0, "{z:?}");
        assert!(m[3] >= z[3] - 1.0, "{m:?} {z:?}");
        let cells = "<mtd><mn>1234567</mn></mtd>".repeat(5);
        let table = format!(
            "<div style='width:300px'><math display=block><mtable id=t><mtr>{cells}</mtr>
             </mtable></math></div>"
        );
        let mut p = page_with(&table, true);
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
    #[test]
    fn a_part_with_too_many_or_too_few_in_it_is_a_row() {
        let mut p = page_of(
            "<math><msub><mi id=a>a</mi><mi id=b>b</mi><mi id=c>c</mi></msub>
             <mfrac><mi id=d>d</mi></mfrac></math>",
        );
        let all = ["a", "b", "c", "d"].map(|e| sides(&mut p, e));
        assert!(all.windows(2).all(|w| w[0][2] <= w[1][0] + 0.1), "{all:?}");
        assert!(is_near(all[1][3], all[2][3]), "{all:?}");
    }
    #[test]
    fn a_bracket_grows_with_what_is_nothing_but_room_beside_it() {
        let mut p = page_of(
            "<math><mrow><mo id=a>(</mo><mspace height=60px /></mrow></math>
             <math><mrow><mo id=b>(</mo><mspace height=5px /></mrow></math>",
        );
        let [a, b] = ["a", "b"].map(|e| sides(&mut p, e));
        assert!(a[3] - a[1] > 50.0 && b[3] - b[1] < 40.0, "{a:?} {b:?}");
    }
    #[test]
    fn a_part_that_is_wider_than_it_has_to_be_keeps_what_is_above_in_the_middle() {
        let mut p = page_of(
            "<math><mfrac id=f style='width:200px'><mi id=n>a</mi><mi>b</mi></mfrac></math>
             <math><mrow id=r style='min-width:90px'><mi>x</mi></mrow></math>
             <math dir=rtl><mrow id=o><mi id=x>x</mi><mi id=y
             style='margin-left:7px;margin-right:20px'>y</mi></mrow></math>",
        );
        let [f, n, r] = ["f", "n", "r"].map(|e| sides(&mut p, e));
        assert!(is_near(f[0] + f[2], n[0] + n[2]) && f[2] - f[0] >= 200.0);
        assert!(is_near(r[2] - r[0], 90.0), "{r:?}");
        // From the right to the left the room at each side stays there.
        let [o, x, y] = ["o", "x", "y"].map(|e| sides(&mut p, e));
        assert!(is_near(x[0] - y[2], 20.0) && is_near(y[0] - o[0], 7.0));
        assert!(is_near(o[2], x[2]), "{o:?} {x:?} {y:?}");
    }
    #[test]
    fn what_an_element_of_a_formula_says_counts_more_than_its_place() {
        let mut p = page_of(
            "<math><mfrac><mi id=a displaystyle=true>a</mi><mi id=b scriptlevel='+-1'>b</mi>
             </mfrac><mover id=o accent=true><mi id=c>c</mi><mo id=d>x</mo></mover></math>",
        );
        let of = "((e,n)=>getComputedStyle(document.getElementById(e))[n])";
        let said = format!(
            "[{of}('a','mathStyle'),{of}('b','mathDepth'),{of}('c','mathShift'),\
             {of}('d','mathDepth'),(o.removeAttribute('accent'),{of}('d','mathDepth')),\
             (o.prepend(document.createElementNS(o.namespaceURI,'mi')),{of}('c','mathDepth')),\
             CSS.supports('math-style','compact')].join()"
        );
        let got = p.eval(&said);
        assert_eq!(got.as_deref(), Ok("normal,1,compact,0,1,1,true"));
    }
    #[test]
    fn elements_of_formulas_that_nobody_knows_are_rows_and_none_stands_upright() {
        let mut p = page_of(
            "<math id=m style='writing-mode:vertical-rl'><a id=a href='#x'><mi id=x>x</mi>
             <mi id=y>y</mi></a><mrow id=r style='display:contents'><mi>z</mi></mrow>
             <mspace id=s><mi id=i>i</mi></mspace></math>",
        );
        let [x, y] = ["x", "y"].map(|e| sides(&mut p, e));
        assert!(x[2] <= y[0] + 0.1 && is_near(x[3], y[3]), "{x:?} {y:?}");
        let said = "[getComputedStyle(m).writingMode,getComputedStyle(a).display,\
                    getComputedStyle(r).display,i.getClientRects().length].join()";
        assert_eq!(
            p.eval(said).as_deref(),
            Ok("horizontal-tb,block math,none,0")
        );
    }
    #[test]
    fn a_link_in_a_formula_is_one_like_any_other() {
        let mut p = page_of(
            "<style>:link{color:rgb(1,2,3)}</style><math><a id=a href='/b?c#d' hreflang=en>
             <mi>x</mi></a><a id=n><mi>y</mi></a></math>",
        );
        let said = "[a.href,a.hash,a.search,a.hreflang,a.tabIndex,n.tabIndex,\
                    getComputedStyle(a).color,a,(a.focus(),document.activeElement===a),\
                    (n.focus(),document.activeElement===a)].join(' ')";
        assert_eq!(
            p.eval(said).as_deref(),
            Ok("https://a.test/b?c#d #d ?c en 0 0 rgb(1, 2, 3) \
                [object MathMLAnchorElement] true true")
        );
    }
    #[test]
    fn a_name_of_one_letter_leans_unless_somebody_minds() {
        let mut p = page_of(
            "<math><mi id=a>x</mi><mi id=b>sin</mi><mi id=c mathvariant=normal>x</mi>
             <mi id=d style='text-transform:none'>x</mi></math>",
        );
        let said = "[a,b,c,d].map(e=>(getSelection().selectAllChildren(e),\
                    getSelection().toString())).join()";
        assert_eq!(p.eval(said).as_deref(), Ok("\u{1d465},sin,x,x"));
    }
    #[test]
    fn a_line_is_as_thick_as_a_share_or_a_length_says_and_names_of_spaces_are_none() {
        let mut p = page_of(
            "<math><mfrac id=a><mi>a</mi><mi>b</mi></mfrac>
             <mfrac id=b linethickness=veryverythickmathspace><mi>a</mi><mi>b</mi></mfrac>
             <mfrac id=c linethickness=1000%><mi>a</mi><mi>b</mi></mfrac>
             <mfrac id=d linethickness=30px><mi>a</mi><mi>b</mi></mfrac></math>",
        );
        let high = |p: &mut Page, e| {
            let s = sides(p, e);
            s[3] - s[1]
        };
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|e| high(&mut p, e));
        assert!(a == b && c > a + 5.0 && d > a + 25.0, "{a} {b} {c} {d}");
    }
    #[test]
    fn what_a_formula_does_not_know_is_a_row_without_signs_of_its_own() {
        let mut p = page_of(
            "<math><mrow id=a><mn>1</mn><mn>2</mn></mrow><mfenced id=b><mn>1</mn><mn>2</mn></mfenced>
             <mprescripts id=c><mn>1</mn><mn>2</mn></mprescripts></math>",
        );
        let wide = |p: &mut Page, e| {
            let s = sides(p, e);
            s[2] - s[0]
        };
        let [a, b, c] = ["a", "b", "c"].map(|e| wide(&mut p, e));
        assert!(a > 5.0 && is_near(a, b) && is_near(a, c), "{a} {b} {c}");
    }
    #[test]
    fn a_cell_over_no_rows_goes_down_to_the_last_one() {
        let mut p = page_of(
            "<math><mtable><mtr><mtd rowspan=0 id=a><mn>1</mn></mtd><mtd id=b><mn>2</mn></mtd></mtr>
             <mtr><mtd><mn>3</mn></mtd></mtr><mtr id=c><mtd><mn>4</mn></mtd></mtr></mtable></math>",
        );
        let [a, b, c] = ["a", "b", "c"].map(|e| sides(&mut p, e));
        assert!(
            is_near(a[1], b[1]) && is_near(a[3], c[3]),
            "{a:?} {b:?} {c:?}"
        );
    }
    #[test]
    fn what_stands_in_a_part_of_a_formula_is_a_block_and_does_not_float() {
        let mut p = page_of(
            "<math><mtext id=m><span id=a style='float:right'>a</span><span id=b>b</span></mtext>
             </math>",
        );
        // Only the layout makes a block of it: scripts read what the page said,
        // and what floats is a block anywhere.
        let said = "[a,b].map(e=>getComputedStyle(e).display).join()";
        assert_eq!(p.eval(said).as_deref(), Ok("block,inline"));
        let [a, b] = ["a", "b"].map(|e| sides(&mut p, e));
        assert!(is_near(a[0], b[0]) && b[1] >= a[3] - 1.0, "{a:?} {b:?}");
    }
    #[test]
    fn a_link_in_a_formula_says_how_it_is_related() {
        let mut p = page_of("<math><a id=a href='#' rel='noopener x'><mi>x</mi></a></math>");
        let said = "a.relList.add('noreferrer');a.referrerPolicy='origin';\
                    [a.rel,a.relList.length,a.relList.supports('noopener'),\
                    a.getAttribute('referrerpolicy')].join()";
        assert_eq!(
            p.eval(said).as_deref(),
            Ok("noopener x noreferrer,3,true,origin")
        );
    }
}

//! What a property takes, said in the notation the standards use for it, and
//! the machine that reads values by it.
//!
//! `a b` one after the other, `a && b` both in any order, `a || b` one or
//! more in any order, `a | b` one of them, `?`, `*`, `+`, `#` and `{2,4}` for
//! how often, `<name>` for a kind of value and `<'name'>` for what another
//! property takes. Where one alternative begins like another the one that
//! reads furthest wins, so their order does not matter.

use super::color::Color;
use super::sized::Resized;
use super::value::{self, is_math, numeric, Calc, Cur, Env, Kind};
use kobo_dom::token::{write_ident, write_string, Tok, Token};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

pub enum G {
    Word(&'static str),
    Kind(&'static str),
    Named(&'static str),
    Prop(&'static str),
    Func(&'static str, Box<G>),
    Seq(Vec<G>),
    All(Vec<G>),
    Any(Vec<G>),
    One(Vec<G>),
    Rep {
        what: Box<G>,
        min: usize,
        max: usize,
        comma: bool,
    },
    Mark(char),
}

/// Grammars with a name of their own.
const NAMED: &[(&str, &str)] = &[
    (
        "position",
        "[ left | center | right | <lp> ] | [ [ left | center | right ] && [ top | center | bottom ] ] | [ left | center | right | <lp> ] [ top | center | bottom | <lp> ] | [ [ left | right ] <lp> ] && [ [ top | bottom ] <lp> ] | top | bottom | center [ left | right ]",
    ),
    // The middle of a turn has no distances from other sides, but may be told
    // how near it is.
    (
        "origin",
        "[ left | center | right | top | bottom | <lp> ] | [ [ left | center | right | <lp> ] [ top | center | bottom | <lp> ] | [ left | center | right ] && [ top | center | bottom ] | center [ left | right ] ] <length>?",
    ),
    // A background may leave out how far it is from one of its two sides.
    (
        "bg-position",
        "<position> | [ center | [ left | right ] <lp>? ] && [ center | [ top | bottom ] <lp>? ] | center [ left | right ] <lp>",
    ),
    (
        "image",
        "<single-image> | light-dark( [ none | <image> ] , [ none | <image> ] ) | image-set( <choice># ) | -webkit-image-set( <choice># )",
    ),
    (
        "cursor-image",
        "<url> | light-dark( [ none | <cursor-image> ] , [ none | <cursor-image> ] ) | image-set( <url-choice># ) | -webkit-image-set( <url-choice># )",
    ),
    (
        "single-image",
        "<url> | <gradient> | cross-fade( <faded># ) | -webkit-cross-fade( <any> ) | element( <any> ) | paint( <any> ) | image( [ <url> | <color> ] )",
    ),
    (
        "choice",
        "[ <single-image> | light-dark( [ none | <image> ] , [ none | <image> ] ) | <string> ] [ <resolution> || type( <string> ) ]?",
    ),
    (
        "url-choice",
        "[ <url> | <string> ] [ <resolution> || type( <string> ) ]?",
    ),
    (
        "faded",
        "[ <image> | <color> ] && <share>?",
    ),
    (
        "gradient",
        "linear-gradient( <linear> ) | repeating-linear-gradient( <linear> ) | radial-gradient( <radial> ) | repeating-radial-gradient( <radial> ) | conic-gradient( <conic> ) | repeating-conic-gradient( <conic> ) | -webkit-linear-gradient( <any> ) | -webkit-repeating-linear-gradient( <any> ) | -webkit-radial-gradient( <any> ) | -webkit-repeating-radial-gradient( <any> ) | -webkit-gradient( <any> )",
    ),
    (
        "linear",
        "[ [ [ <angle0> | to [ [ left | right ] || [ top | bottom ] ] ] || <between> ] , ]? <stops>",
    ),
    (
        "radial",
        "[ [ [ [ circle && [ <corner> | <length+> ]? | ellipse && [ <corner> | <lp+>{2} ]? | <corner> | <lp+>{2} | <length+> ] [ at <position> ]? | at <position> ] || <between> ] , ]? <stops>",
    ),
    (
        "corner",
        "closest-side | farthest-side | closest-corner | farthest-corner",
    ),
    (
        "conic",
        "[ [ [ from <angle0> [ at <position> ]? | at <position> ] || <between> ] , ]? <conic-stops>",
    ),
    (
        "between",
        "in [ [ hsl | hwb | lch | oklch ] [ [ shorter | longer | increasing | decreasing ] hue ]? | srgb | srgb-linear | display-p3 | a98-rgb | prophoto-rgb | rec2020 | lab | oklab | xyz | xyz-d50 | xyz-d65 ]",
    ),
    // A place between two colors stands between them, and never at an end.
    (
        "stops",
        "[ <color> && <lp>{1,2}? ] [ , [ <lp> , ]? [ <color> && <lp>{1,2}? ] ]*",
    ),
    (
        "conic-stops",
        "[ <color> && <ap>{1,2}? ] [ , [ <ap> , ]? [ <color> && <ap>{1,2}? ] ]*",
    ),
    (
        "line-style",
        "none | hidden | dotted | dashed | solid | double | groove | ridge | inset | outset",
    ),
    (
        "corner-shape",
        "round | scoop | bevel | notch | square | squircle | superellipse( <power> )",
    ),
    // Palettes of a font, and what lies between some of them.
    (
        "palette",
        "normal | light | dark | <dashed> | <palette-mix>",
    ),
    (
        "palette-mix",
        "palette-mix( <between> , [ <palette> && <share>? ]# )",
    ),
    ("line-width", "<length+> | thin | medium | thick"),
    // The lines in gaps, one after the other. Only one part of the list may be
    // said again until there is one for each gap.
    ("rule-color", "<color> | repeat( <integer1> , <color># )"),
    ("rule-style", "<line-style> | repeat( <integer1> , <line-style># )"),
    ("rule-width", "<line-width> | repeat( <integer1> , <line-width># )"),
    (
        "rule-colors",
        "[ <rule-color># , ]? repeat( auto , <color># ) [ , <rule-color># ]? | <rule-color>#",
    ),
    (
        "rule-styles",
        "[ <rule-style># , ]? repeat( auto , <line-style># ) [ , <rule-style># ]? | <rule-style>#",
    ),
    (
        "rule-widths",
        "[ <rule-width># , ]? repeat( auto , <line-width># ) [ , <rule-width># ]? | <rule-width>#",
    ),
    (
        "shape",
        "<basic-shape> | path( [ [ nonzero | evenodd ] , ]? <path-data> )",
    ),
    (
        "basic-shape",
        "inset( <lp>{1,4} <corners>? ) | xywh( <lp>{2} <lp+>{2} <corners>? ) | rect( [ <lp> | auto ]{4} <corners>? ) | circle( [ <lp+> | <reach> ]? [ at <position> ]? ) | ellipse( [ [ <lp+> | <reach> ]{2} ]? [ at <position> ]? ) | polygon( [ [ nonzero | evenodd ] [ round <length+> ]? , | round <length+> , ]? [ <lp> <lp> ]# ) | shape( [ nonzero | evenodd ]? from <position> , <shape-step># )",
    ),
    ("corners", "round <lp+>{1,4} [ / <lp+>{1,4} ]?"),
    (
        "reach",
        "closest-side | farthest-side | closest-corner | farthest-corner",
    ),
    (
        "shape-step",
        "[ move | line ] <step-end> | hline [ to [ <lp> | left | center | right | x-start | x-end ] | by <lp> ] | vline [ to [ <lp> | top | center | bottom | y-start | y-end ] | by <lp> ] | curve <step-end> with <control> [ / <control> ]? | smooth <step-end> [ with <control> ]? | arc <step-end> of <lp>{1,2} [ [ cw | ccw ] || [ large | small ] || rotate <angle0> ]? | close",
    ),
    ("step-end", "to <position> | by <lp>{2}"),
    (
        "control",
        "<position> | <lp>{2} from [ start | end | origin ]",
    ),
    (
        "ray",
        "ray( <angle> && [ <reach> | sides ]? && contain? && [ at <position> ]? )",
    ),
    ("box", "border-box | padding-box | content-box"),
    ("shape-box", "<box> | margin-box"),
    ("geometry-box", "<shape-box> | fill-box | stroke-box | view-box"),
    (
        "easing",
        "linear | ease | ease-in | ease-out | ease-in-out | step-start | step-end | cubic-bezier( <zero-to-one> , <number> , <zero-to-one> , <number> ) | steps( <integer2> , jump-none ) | steps( <integer1> [ , [ jump-start | jump-end | jump-both | start | end ] ]? ) | linear( <bends> )",
    ),
    ("shadow", "<color>? && [ <length>{2} <length+>? <length>? ]"),
    ("box-shadow", "<color>? && [ <length>{2} [ <length+> <length>? ]? ] && inset?"),
    ("text-shadow", "<color>? && [ <length>{2} <length+>? ]"),
    (
        "transform",
        "matrix( <number>#{6} ) | matrix3d( <number>#{16} ) | translate( <lp> [ , <lp> ]? ) | translateX( <lp> ) | translateY( <lp> ) | translateZ( <length> ) | translate3d( <lp> , <lp> , <length> ) | scale( <np>#{1,2} ) | scaleX( <np> ) | scaleY( <np> ) | scaleZ( <np> ) | scale3d( <np>#{3} ) | rotate( <angle0> ) | rotateX( <angle0> ) | rotateY( <angle0> ) | rotateZ( <angle0> ) | rotate3d( <number> , <number> , <number> , <angle0> ) | skew( <angle0> [ , <angle0> ]? ) | skewX( <angle0> ) | skewY( <angle0> ) | perspective( none | <length+> )",
    ),
    (
        "filter",
        "<url> | blur( <length+>? ) | brightness( <np+>? ) | contrast( <np+>? ) | grayscale( <np+>? ) | hue-rotate( <angle0>? ) | invert( <np+>? ) | opacity( <np+>? ) | saturate( <np+>? ) | sepia( <np+>? ) | drop-shadow( <color>? && [ <length>{2} <length+>? ] )",
    ),
    (
        "size",
        "auto | <lp+> | min-content | max-content | fit-content | fit-content( <lp+> ) | stretch | -webkit-fill-available | -webkit-fit-content | contain | <calc-size>",
    ),
    (
        "max-size",
        "none | <lp+> | min-content | max-content | fit-content | fit-content( <lp+> ) | stretch | -webkit-fill-available | -webkit-fit-content | contain | <calc-size-max>",
    ),
    ("inset", "auto | <lp>"),
    ("margin", "auto | <lp>"),
    (
        "content-position",
        "center | start | end | flow-start | flow-end | flex-start | flex-end",
    ),
    (
        "self-place",
        "center | start | end | self-start | self-end | flow-start | flow-end | flex-start | flex-end",
    ),
    (
        "self-position",
        "<self-place> | anchor-center",
    ),
    ("baseline", "baseline | first baseline | last baseline"),
    (
        "counter-style",
        "<ident> | symbols( [ cyclic | symbolic | fixed ]? <string>+ ) | symbols( [ numeric | alphabetic ] <string> <string>+ )",
    ),
    (
        "content-item",
        "<string> | <counter> | <image> | attr( <any> ) | open-quote | close-quote | no-open-quote | no-close-quote | leader( <any> ) | target-counter( <any> ) | target-counters( <any> ) | target-text( <any> ) | string( <any> )",
    ),
    (
        "track-breadth",
        "<lp+> | <flex> | min-content | max-content | auto",
    ),
    (
        "track-size",
        "<track-breadth> | minmax( [ <lp+> | min-content | max-content | auto ] , <track-breadth> ) | fit-content( <lp+> )",
    ),
    ("line-names", "<some-names>"),
    // What stands around tracks that come as often as there is room for them
    // has to be known in advance.
    (
        "fixed-size",
        "<lp+> | minmax( <lp+> , <track-breadth> ) | minmax( [ min-content | max-content | auto ] , <lp+> )",
    ),
    (
        "fixed-repeat",
        "repeat( <integer1> , [ <line-names>? <fixed-size> ]+ <line-names>? )",
    ),
    (
        "auto-repeat",
        "repeat( [ auto-fill | auto-fit ] , [ <line-names>? <track-size> ]+ <line-names>? )",
    ),
    (
        "auto-track-list",
        "[ <line-names>? [ <fixed-size> | <fixed-repeat> ] ]* <line-names>? <auto-repeat> [ <line-names>? [ <fixed-size> | <fixed-repeat> ] ]* <line-names>?",
    ),
    (
        "track-repeat",
        "repeat( <integer1> , [ <line-names>? <track-size> ]+ <line-names>? )",
    ),
    (
        "track-list",
        "[ <line-names>? [ <track-size> | <track-repeat> ] ]+ <line-names>?",
    ),
    (
        "tracks",
        "none | <auto-track-list> | <track-list> | subgrid [ <bracketed> | repeat( <integer1> , <bracketed>+ ) ]* [ repeat( auto-fill , <bracketed>+ ) [ <bracketed> | repeat( <integer1> , <bracketed>+ ) ]* ]? | masonry",
    ),
    (
        "grid-line",
        "auto | <grid-name> | [ <integer-not-zero> && <grid-name>? ] | [ span && [ <integer1> || <grid-name> ] ]",
    ),
    (
        "generic-size",
        "xx-small | x-small | small | medium | large | x-large | xx-large | xxx-large | smaller | larger",
    ),
    (
        "ratio",
        "<number+> [ / <number+> ]?",
    ),
    ("blend", "normal | multiply | screen | overlay | darken | lighten | color-dodge | color-burn | hard-light | soft-light | difference | exclusion | hue | saturation | color | luminosity"),
    ("paint", "none | context-fill | context-stroke | <url> [ none | <color> ]? | <color>"),
    ("timeline", "auto | none | <dashed> | scroll( [ [ nearest | root | self ] || [ block | inline | x | y ] ]? ) | view( [ [ block | inline | x | y ] || [ auto | <lp> ]{1,2} ]? )"),
    ("range", "normal | <lp> | [ cover | contain | entry | exit | entry-crossing | exit-crossing | scroll ] <lp>?"),
];

struct Reader<'g> {
    s: &'g str,
}
impl Reader<'static> {
    fn white(&mut self) {
        self.s = self.s.trim_start();
    }
    fn eat(&mut self, t: &str) -> bool {
        self.white();
        match self.s.strip_prefix(t) {
            Some(r) => {
                self.s = r;
                true
            }
            None => false,
        }
    }
    fn at_end(&mut self) -> bool {
        self.white();
        self.s.is_empty() || self.s.starts_with([']', ')'])
    }
    fn one(&mut self) -> G {
        self.level(0)
    }
    /// The four ways of joining, the loosest first.
    fn level(&mut self, n: usize) -> G {
        if n == 3 {
            let mut all = Vec::new();
            while !self.at_end() && !self.s.starts_with('|') && !self.s.starts_with("&&") {
                all.push(self.times());
            }
            return single(all, G::Seq);
        }
        let mut all = vec![self.level(n + 1)];
        loop {
            self.white();
            let here = match n {
                0 => self.s.starts_with('|') && !self.s.starts_with("||"),
                1 => self.s.starts_with("||"),
                _ => self.s.starts_with("&&"),
            };
            if !here {
                break;
            }
            self.s = &self.s[if n == 0 { 1 } else { 2 }..];
            all.push(self.level(n + 1));
        }
        single(
            all,
            match n {
                0 => G::One,
                1 => G::Any,
                _ => G::All,
            },
        )
    }
    fn times(&mut self) -> G {
        let mut g = self.atom();
        loop {
            let (min, max, comma, n) = match self.s.as_bytes().first() {
                Some(b'?') => (0, 1, false, 1),
                Some(b'*') => (0, usize::MAX, false, 1),
                Some(b'+') => (1, usize::MAX, false, 1),
                Some(b'#') if self.s[1..].starts_with('{') => {
                    let (min, max, n) = braces(&self.s[1..]);
                    (min, max, true, n + 1)
                }
                Some(b'#') => (1, usize::MAX, true, 1),
                Some(b'{') => {
                    let (min, max, n) = braces(self.s);
                    (min, max, false, n)
                }
                _ => return g,
            };
            self.s = &self.s[n..];
            g = G::Rep {
                what: Box::new(g),
                min,
                max,
                comma,
            };
        }
    }
    fn atom(&mut self) -> G {
        self.white();
        if self.eat("[") {
            let g = self.one();
            self.eat("]");
            return g;
        }
        if self.eat("<'") {
            let (name, rest) = self.s.split_once("'>").unwrap_or((self.s, ""));
            self.s = rest;
            return G::Prop(name);
        }
        if self.eat("<") {
            let (name, rest) = self.s.split_once('>').unwrap_or((self.s, ""));
            self.s = rest;
            return match NAMED.iter().find(|n| n.0 == name) {
                Some(n) => G::Named(n.0),
                None => G::Kind(name),
            };
        }
        if let Some(c) = self.s.chars().next().filter(|c| matches!(c, ',' | '/')) {
            self.s = &self.s[1..];
            return G::Mark(c);
        }
        let end = self
            .s
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(self.s.len());
        assert!(end > 0, "a grammar cannot be read at {:?}", self.s);
        let word = &self.s[..end];
        self.s = &self.s[end..];
        if self.s.starts_with('(') {
            self.s = &self.s[1..];
            let g = self.one();
            self.eat(")");
            return G::Func(word, Box::new(g));
        }
        G::Word(word)
    }
}
fn braces(s: &str) -> (usize, usize, usize) {
    let end = s.find('}').unwrap_or(s.len());
    let (a, b) = s[1..end]
        .split_once(',')
        .unwrap_or((&s[1..end], &s[1..end]));
    let max = if b.is_empty() {
        usize::MAX
    } else {
        b.parse().unwrap_or(1)
    };
    (a.parse().unwrap_or(0), max, end + 1)
}
fn single(mut all: Vec<G>, f: fn(Vec<G>) -> G) -> G {
    if all.len() == 1 {
        all.remove(0)
    } else {
        f(all)
    }
}

thread_local! {
    static READ: RefCell<HashMap<&'static str, Rc<G>>> = RefCell::new(HashMap::new());
}
/// A grammar, read the first time it is wanted.
pub fn grammar(text: &'static str) -> Rc<G> {
    if let Some(g) = READ.with(|r| r.borrow().get(text).cloned()) {
        return g;
    }
    let g = Rc::new(Reader { s: text }.one());
    READ.with(|r| r.borrow_mut().insert(text, g.clone()));
    g
}

/// What a value was read into: its words, and which of them belong to which
/// property when a shorthand was read.
#[derive(Default, Clone)]
pub struct Out {
    pub words: Vec<String>,
    pub parts: Vec<(&'static str, String)>,
}
impl Out {
    fn add(&mut self, o: Out) {
        self.words.extend(o.words);
        self.parts.extend(o.parts);
    }
    pub fn text(&self) -> String {
        join(&self.words)
    }
    pub fn part(&self, name: &str) -> Option<&str> {
        self.parts
            .iter()
            .find(|p| p.0 == name)
            .map(|p| p.1.as_str())
    }
}
fn join(words: &[String]) -> String {
    let mut out = String::new();
    for w in words {
        if !out.is_empty() && w != "," {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// Reads as much as the grammar takes. On `None` the place is not to be
/// trusted.
pub fn read(g: &G, cur: &mut Cur) -> Option<Out> {
    match g {
        G::Word(w) => cur.take_word(w).then(|| word(w)),
        G::Mark(c) => {
            let t = if *c == ',' {
                Token::Comma
            } else {
                Token::Delim(*c)
            };
            cur.take(&t).then(|| word(&c.to_string()))
        }
        G::Kind(k) => kind(k, cur).map(|s| Out {
            words: if s.is_empty() { vec![] } else { vec![s] },
            parts: vec![],
        }),
        G::Named(n) => {
            let text = NAMED.iter().find(|x| x.0 == *n)?.1;
            let mut out = read(&grammar(text), cur)?;
            if matches!(*n, "position" | "bg-position") && out.parts.is_empty() {
                let (across, down) = position(out.words);
                out.parts.push(("across", across.join(" ")));
                out.parts.push(("down", down.join(" ")));
                out.words = [across, down].concat();
            }
            if *n == "origin" {
                let near = out.words.split_off(out.words.len().min(2));
                let (across, down) = position(out.words);
                out.words = [across, down, near].concat();
            }
            if *n == "ratio" && out.words.len() == 1 {
                out.words.extend(["/".into(), "1".into()]);
            }
            Some(out)
        }
        G::Prop(p) => {
            let mut out = read(&grammar(super::props::grammar_of(p)?), cur)?;
            let text = out.text();
            out.parts.push((p, text));
            Some(out)
        }
        G::Func(name, inner) => {
            if !cur.function()?.eq_ignore_ascii_case(name) {
                return None;
            }
            let mut args = cur.enter()?;
            let out = read(inner, &mut args)?;
            if !args.done() {
                return None;
            }
            Some(Out {
                words: vec![format!("{name}({})", out.text())],
                // The place of a gradient's middle is not that of the picture.
                parts: Vec::new(),
            })
        }
        G::Seq(all) => {
            let mut out = Out::default();
            for g in all {
                out.add(read(g, cur)?);
            }
            Some(out)
        }
        G::One(all) => {
            let mut best: Option<(usize, Out)> = None;
            for g in all {
                let mut c = *cur;
                if let Some(o) = read(g, &mut c) {
                    if best.as_ref().is_none_or(|b| c.at > b.0) {
                        best = Some((c.at, o));
                    }
                }
            }
            let (at, out) = best?;
            cur.at = at;
            Some(out)
        }
        G::Any(all) | G::All(all) => {
            let mut found: Vec<Option<Out>> = all.iter().map(|_| None).collect();
            loop {
                // Of those not seen yet, the one that reads furthest.
                let mut best: Option<(usize, usize, Out)> = None;
                for (i, g) in all.iter().enumerate() {
                    if found[i].is_some() {
                        continue;
                    }
                    let mut c = *cur;
                    if let Some(o) = read(g, &mut c) {
                        if c.at > best.as_ref().map_or(cur.at, |b| b.0) {
                            best = Some((c.at, i, o));
                        }
                    }
                }
                let Some((at, i, o)) = best else { break };
                cur.at = at;
                found[i] = Some(o);
            }
            if matches!(g, G::All(_)) {
                for (f, g) in found.iter_mut().zip(all) {
                    if f.is_none() {
                        // It may be there without taking anything.
                        let mut c = Cur::new(&[]);
                        *f = Some(read(g, &mut c)?);
                    }
                }
            } else if found.iter().all(Option::is_none) {
                return None;
            }
            let mut out = Out::default();
            for o in found.into_iter().flatten() {
                out.add(o);
            }
            Some(out)
        }
        G::Rep {
            what,
            min,
            max,
            comma,
        } => {
            let mut out = Out::default();
            let mut n = 0;
            while n < *max {
                let mut c = *cur;
                if n > 0 && *comma && !c.take(&Token::Comma) {
                    break;
                }
                let Some(o) = read(what, &mut c) else { break };
                if c.at == cur.at {
                    break;
                }
                if n > 0 && *comma {
                    out.words.push(",".into());
                }
                cur.at = c.at;
                out.add(o);
                n += 1;
            }
            (n >= *min).then_some(out)
        }
    }
}
fn word(w: &str) -> Out {
    Out {
        words: vec![w.into()],
        parts: vec![],
    }
}
/// A place across comes before a place down, and what is left out is the
/// middle.
fn position(mut words: Vec<String>) -> (Vec<String>, Vec<String>) {
    let side = |w: &str| matches!(w, "left" | "right");
    let down = |w: &str| matches!(w, "top" | "bottom");
    let centre = || vec!["center".to_string()];
    match words.get(1) {
        None if down(&words[0]) => (centre(), words),
        None => (words, centre()),
        Some(w) if words[0] == "center" && side(w) => {
            words.remove(0);
            (words, centre())
        }
        Some(w) => {
            let far = side(&words[0]) && words.len() > 2 && !down(w) && w != "center";
            let rest = words.split_off(1 + usize::from(far));
            (words, rest)
        }
    }
}

/// A linked parameter without a colon takes its value from the element.
/// After a colon the value may be empty, or may contain commas of its own.
fn link_param(cur: &mut Cur) -> Option<String> {
    let mut out = match cur.peek()? {
        Token::Ident(name) if name.starts_with("--") => {
            cur.at += 1;
            let mut name = escaped(name);
            let ty = match cur.peek() {
                Some(Token::Function(f)) if f.eq_ignore_ascii_case("type") => {
                    Some(plain(cur.enter()?.toks))
                }
                Some(Token::Delim('<')) => {
                    let start = cur.at;
                    cur.at += 1;
                    if !matches!(cur.next()?, Token::Ident(_)) || !cur.take(&Token::Delim('>')) {
                        return None;
                    }
                    Some(plain(&cur.toks[start..cur.at]))
                }
                _ => None,
            };
            if let Some(ty) = ty {
                if !super::registry::is_syntax(&ty) {
                    return None;
                }
                name.push(' ');
                if ty.starts_with('<') && ty.ends_with('>') && !ty.contains('|') {
                    name += &ty;
                } else {
                    name += &format!("type({ty})");
                }
            }
            name
        }
        _ if cur.take_word("color") => "color".into(),
        _ if cur.take_word("accent-color") => "accent-color".into(),
        _ => return None,
    };
    if cur.take(&Token::Colon) {
        if !super::decl::keepable(&cur.toks[cur.at..]) {
            return None;
        }
        out += ": ";
        out += &anything(cur)?;
    }
    Some(out)
}
/// Everything up to the end, as it is written, with what is out of place in
/// any value refused.
fn anything(cur: &mut Cur) -> Option<String> {
    let rest = &cur.toks[cur.at..];
    if !sound(rest) {
        return None;
    }
    cur.at = cur.toks.len();
    Some(plain(rest))
}
/// Brackets within so many others are taken for broken. Whoever reads them
/// calls itself for each pair, and looks for the end of each.
pub const DEEPEST: usize = 200;
/// Whether brackets match and nothing in it is broken.
pub fn sound(toks: &[Tok]) -> bool {
    let mut open = Vec::new();
    for t in toks {
        if open.len() > DEEPEST {
            return false;
        }
        match &t.t {
            Token::BadStr | Token::BadUrl => return false,
            Token::Close(c) => {
                if open.pop() != Some(*c) {
                    return false;
                }
            }
            t => open.extend(t.closer()),
        }
    }
    true
}

const TURNS: [&str; 5] = [
    "flip-block",
    "flip-inline",
    "flip-start",
    "flip-x",
    "flip-y",
];
fn kind(k: &str, cur: &mut Cur) -> Option<String> {
    use Kind::*;
    let zero = Some(0.0);
    match k {
        "length" => numeric(cur, &[Length], None, false),
        "length+" => numeric(cur, &[Length], zero, false),
        "lp" => numeric(cur, &[Length, Percent], None, false),
        "lp+" => numeric(cur, &[Length, Percent], zero, false),
        "calc-size" => Resized::read(cur, &["auto"]).map(|r| r.write()),
        "calc-size-max" => Resized::read(cur, &[]).map(|r| r.write()),
        "calc-size-basis" => Resized::read(cur, &["auto", "content"]).map(|r| r.write()),
        "number" => numeric(cur, &[Number], None, false),
        "number+" => numeric(cur, &[Number], zero, false),
        "number1" => numeric(cur, &[Number], Some(1.0), false),
        "weight" => {
            let from = cur.at;
            let s = numeric(cur, &[Number], Some(1.0), false)?;
            match cur.toks[from].t {
                Token::Number(ref n) if n.value > 1000.0 => None,
                _ => Some(s),
            }
        }
        "integer" => numeric(cur, &[Number], None, true),
        "integer+" => numeric(cur, &[Number], zero, true),
        "integer2" => numeric(cur, &[Number], Some(2.0), true),
        // One place alone is no line.
        "bends" => read(&grammar("[ <number> && <percent>{0,2} ]#"), cur)
            .map(|o| o.text())
            .filter(|t| t.contains(',')),
        "integer1" => numeric(cur, &[Number], Some(1.0), true),
        "integer-not-zero" => numeric(cur, &[Number], None, true).filter(|s| s != "0"),
        "percent" => numeric(cur, &[Percent], None, false),
        "percent+" => numeric(cur, &[Percent], zero, false),
        "np" => numeric(cur, &[Number, Percent], None, false),
        "np+" => numeric(cur, &[Number, Percent], zero, false),
        "opacity" => {
            numeric(cur, &[Number, Percent], None, false).map(|s| match value::single(&s) {
                Some((n, u)) if u == "%" => value::number(n / 100.0),
                _ => s,
            })
        }
        "lnp+" => numeric(cur, &[Number, Length, Percent], zero, false),
        "lnp" => numeric(cur, &[Number, Length, Percent], None, false),
        // The lengths of dashes, with commas between them or without.
        "dashes" => {
            let mut all = Vec::new();
            loop {
                all.push(numeric(cur, &[Number, Length, Percent], zero, false)?);
                let has_comma = cur.peek() == Some(&Token::Comma);
                cur.at += usize::from(has_comma);
                if !has_comma && cur.done() {
                    return Some(all.join(", "));
                }
            }
        }
        "ln+" => numeric(cur, &[Number, Length], zero, false),
        "ln" => numeric(cur, &[Number, Length], None, false),
        "angle" => numeric(cur, &[Angle], None, false),
        // A bare zero has always been let through as an angle here.
        "angle0" | "ap" => match cur.peek()? {
            Token::Number(n) if n.value == 0.0 => {
                cur.at += 1;
                Some("0deg".into())
            }
            _ if k == "ap" => numeric(cur, &[Angle, Percent], None, false),
            _ => numeric(cur, &[Angle], None, false),
        },
        "style-name" => match &*cur.word()? {
            "none" => None,
            _ => kind("ident", cur),
        },
        "slant" => {
            if let Token::Dimension(n, u) = cur.peek()? {
                let turn =
                    super::value::unit(u).map_or(0.0, |u| n.value * super::value::canonical(u.0).1);
                if turn.abs() > 90.0 {
                    return None;
                }
            }
            kind("angle0", cur)
        }
        "language-tag" => match cur.peek()? {
            Token::Str(s) if s.is_ascii() && (1..=4).contains(&s.len()) => kind("string", cur),
            _ => None,
        },
        "time" => numeric(cur, &[Time], None, false),
        "time+" => numeric(cur, &[Time], zero, false),
        "resolution" => numeric(cur, &[Resolution], zero, false),
        "flex" => numeric(cur, &[Flex], zero, false),
        "color" => Color::read(cur).map(|c| c.write()),
        "string" => match cur.next()? {
            Token::Str(s) => {
                let mut out = String::new();
                write_string(&mut out, s);
                Some(out)
            }
            _ => None,
        },
        // The way of a movement is kept as it is understood, not as written.
        "path-data" => match cur.next()? {
            Token::Str(s) => {
                let mut out = String::new();
                write_string(&mut out, &crate::svg::shape::written_out(s)?);
                Some(out)
            }
            _ => None,
        },
        "url" => url(cur),
        "ident" | "grid-name" | "name" | "container-name" => match cur.next()? {
            Token::Ident(s) if !is_wide(s) && !s.eq_ignore_ascii_case("default") => {
                if k == "grid-name" && ["auto", "span"].iter().any(|w| s.eq_ignore_ascii_case(w))
                    || k.ends_with("name") && k != "grid-name" && s.eq_ignore_ascii_case("none")
                    || k == "container-name"
                        && ["and", "or", "not"]
                            .iter()
                            .any(|w| s.eq_ignore_ascii_case(w))
                {
                    return None;
                }
                Some(escaped(s))
            }
            _ => None,
        },
        // Both ends of a box, one after the other, are written as one word.
        "block-ends" => {
            let mut ends = [false; 2];
            while let Some(w) = cur.word() {
                let i = match &*w {
                    "block" if ends == [false; 2] => {
                        cur.at += 1;
                        return Some(w);
                    }
                    "block-start" => 0,
                    "block-end" => 1,
                    _ => break,
                };
                if std::mem::replace(&mut ends[i], true) {
                    return None;
                }
                cur.at += 1;
            }
            let word = match ends {
                [true, true] => "block",
                [true, false] => "block-start",
                [false, true] => "block-end",
                [false, false] => return None,
            };
            Some(word.into())
        }
        // Properties, of which a few words are none.
        "will-change" => kind("name", cur).filter(|w| {
            let is = |x: &&str| w.eq_ignore_ascii_case(x);
            !["auto", "all", "will-change"].iter().any(is)
        }),
        // Those of the engine's own are not for a page to say.
        "view-type" => kind("name", cur).filter(|w| !w.starts_with("-ua-")),
        "dashed" => match cur.next()? {
            Token::Ident(s) if s.starts_with("--") => Some(escaped(s)),
            _ => None,
        },
        "area" => {
            let two = [
                cur.word(),
                Cur {
                    at: cur.at + 1,
                    ..*cur
                }
                .word(),
            ];
            let words: Vec<&str> = two.iter().map_while(|w| w.as_deref()).collect();
            let read = |n: usize| Some((n, super::areas::canonical(words.get(..n)?)?));
            let (n, text) = read(2).or_else(|| read(1))?;
            cur.at += n;
            Some(text)
        }
        // Ways to turn a place over, each once.
        "turns" => {
            super::areas::hear_of_tries();
            let mut all: Vec<String> = Vec::new();
            while let Some(w) = cur.word().filter(|w| TURNS.contains(&&**w)) {
                if all.contains(&w) {
                    return None;
                }
                all.push(w);
                cur.at += 1;
            }
            (!all.is_empty()).then(|| all.join(" "))
        }
        "family" => family(cur),
        // One that a rule can speak of, which is none that every page has.
        "family-name" => {
            let is_word = matches!(cur.peek()?, Token::Ident(_));
            let name = family(cur)?;
            let is_general = |g: &&str| g.eq_ignore_ascii_case(&name);
            (!is_word || !GENERIC.iter().any(is_general)).then_some(name)
        }
        // A color that is the same wherever it is used.
        "fixed-color" => kind("color", cur).filter(|c| super::color::is_fixed(c)),
        // It may go on without end.
        "power" => match cur.peek()? {
            Token::Ident(s) => {
                let s = s.to_ascii_lowercase();
                cur.at += 1;
                matches!(&*s, "infinity" | "-infinity").then_some(s)
            }
            _ => kind("number", cur),
        },
        "zero-to-one" => kind("number", cur).filter(|t| {
            let n = value::single(t);
            n.is_none_or(|n| (0.0..=1.0).contains(&n.0))
        }),
        // Quotes only where the name would say something else without.
        "frames-name" => match cur.peek()? {
            Token::Str(s) => {
                let is_plain = !is_wide(s)
                    && !["none", "default"]
                        .iter()
                        .any(|w| s.eq_ignore_ascii_case(w));
                let mut out = String::new();
                match is_plain {
                    true => write_ident(&mut out, s),
                    false => write_string(&mut out, s),
                }
                cur.at += 1;
                (!s.is_empty()).then_some(out)
            }
            _ => kind("name", cur),
        },
        // Any word but those that mean something of their own.
        "scheme" => kind("ident", cur).filter(|w| {
            let is = |x: &&str| w.eq_ignore_ascii_case(x);
            !["normal", "only", "default"].iter().any(is) && !is_wide(w)
        }),
        "share" => kind("percent+", cur).filter(|t| {
            let n = value::single(t);
            n.is_none_or(|n| n.0 <= 100.0)
        }),
        "link-param" => link_param(cur),
        "any" => anything(cur),
        "display" => display(cur),
        "counter" => counter(cur),
        // Between tracks, no names are as good as nothing.
        "some-names" => kind("bracketed", cur).map(|s| if s == "[]" { String::new() } else { s }),
        "bracketed" => {
            if cur.peek()? != &Token::Open('[') {
                return None;
            }
            let mut inner = cur.enter()?;
            let mut names = Vec::new();
            while !inner.done() {
                names.push(kind("grid-name", &mut inner)?);
            }
            Some(format!("[{}]", names.join(" ")))
        }
        "feature-tag" => match cur.next()? {
            Token::Str(s) if s.len() == 4 && s.bytes().all(|b| (32..127).contains(&b)) => {
                let mut out = String::new();
                write_string(&mut out, s);
                Some(out)
            }
            _ => None,
        },
        "strings" => {
            // Rows of named areas, all of the same width.
            let mut out = Vec::new();
            let mut width = None;
            // From where to where each of them goes, and how many cells it has.
            let mut areas: HashMap<String, [usize; 5]> = HashMap::new();
            while let Some(Token::Str(s)) = cur.peek() {
                let cells = area_cells(s)?;
                if *width.get_or_insert(cells.len()) != cells.len() || cells.is_empty() {
                    return None;
                }
                let row = out.len();
                for (at, name) in cells.iter().enumerate().filter(|c| c.1 != ".") {
                    let a = areas.entry(name.clone());
                    let a = a.or_insert([row, row, at, at, 0]);
                    *a = [a[0], row, a[2].min(at), a[3].max(at), a[4] + 1];
                }
                let mut one = String::new();
                write_string(&mut one, &cells.join(" "));
                out.push(one);
                cur.at += 1;
            }
            let is_whole = |a: &[usize; 5]| (a[1] - a[0] + 1) * (a[3] - a[2] + 1) == a[4];
            (!out.is_empty() && areas.values().all(is_whole)).then(|| out.join(" "))
        }
        _ => {
            debug_assert!(false, "no kind of value is called {k}");
            None
        }
    }
}
fn area_cells(s: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for w in s.split_whitespace() {
        // Dots in a row are one empty cell.
        let mut rest = w;
        while !rest.is_empty() {
            let dots = rest.len() - rest.trim_start_matches('.').len();
            if dots > 0 {
                out.push(".".into());
                rest = &rest[dots..];
                continue;
            }
            let end = rest.find('.').unwrap_or(rest.len());
            let good = |c: char| c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii();
            if !rest[..end].chars().all(good) {
                return None;
            }
            out.push(rest[..end].into());
            rest = &rest[end..];
        }
    }
    Some(out)
}
pub fn escaped(s: &str) -> String {
    let mut out = String::new();
    write_ident(&mut out, s);
    out
}
/// The words that every property takes.
pub fn is_wide(s: &str) -> bool {
    WIDE.iter().any(|w| s.eq_ignore_ascii_case(w))
}
pub const WIDE: [&str; 6] = [
    "initial",
    "inherit",
    "unset",
    "revert",
    "revert-layer",
    "revert-rule",
];

fn url(cur: &mut Cur) -> Option<String> {
    let mut out = String::from("url(");
    match cur.peek()? {
        Token::Url(s) => {
            write_string(&mut out, s);
            cur.at += 1;
        }
        Token::Function(f) if ["url", "src"].iter().any(|n| f.eq_ignore_ascii_case(n)) => {
            let mut inner = cur.enter()?;
            let Token::Str(s) = inner.next()? else {
                return None;
            };
            write_string(&mut out, s);
            out.push_str(&super::asking::Asking::read(&mut inner)?.text());
        }
        _ => return None,
    }
    out.push(')');
    Some(out)
}
fn counter(cur: &mut Cur) -> Option<String> {
    let name = cur.function()?;
    if !matches!(&*name, "counter" | "counters") {
        return None;
    }
    let mut inner = cur.enter()?;
    let Token::Ident(id) = inner.next()? else {
        return None;
    };
    if is_wide(id) || id.eq_ignore_ascii_case("none") {
        return None;
    }
    let mut out = format!("{name}({}", escaped(id));
    if name == "counters" {
        if !inner.take(&Token::Comma) {
            return None;
        }
        let Token::Str(s) = inner.next()? else {
            return None;
        };
        out.push_str(", ");
        write_string(&mut out, s);
    }
    if inner.take(&Token::Comma) {
        let style = match inner.peek()? {
            Token::Ident(s) => {
                if is_wide(s) || s.eq_ignore_ascii_case("none") {
                    return None;
                }
                inner.at += 1;
                let low = s.to_ascii_lowercase();
                // The names the standards define are written small.
                if super::props::is_list_style(&low) {
                    low
                } else {
                    escaped(s)
                }
            }
            _ => read(&grammar("<counter-style>"), &mut inner)?.text(),
        };
        if style != "decimal" {
            out.push_str(", ");
            out.push_str(&style);
        }
    }
    if !inner.done() {
        return None;
    }
    out.push(')');
    Some(out)
}

/// A box said in several words, put the short way where there is one.
fn display(cur: &mut Cur) -> Option<String> {
    let (mut outside, mut inside, mut item) = (None, None, false);
    while let Some(w) = cur.word() {
        match &*w {
            "block" | "inline" | "run-in" if outside.is_none() => outside = Some(w),
            "flow" | "flow-root" | "table" | "flex" | "grid" | "grid-lanes" | "ruby" | "math"
                if inside.is_none() =>
            {
                inside = Some(w);
            }
            "list-item" if !item => item = true,
            "-webkit-flex" | "-webkit-inline-flex" if outside.is_none() && inside.is_none() => {
                cur.at += 1;
                return Some(w["-webkit-".len()..].into());
            }
            _ => return None,
        }
        cur.at += 1;
    }
    if outside.is_none() && inside.is_none() && !item {
        return None;
    }
    let inside = inside.unwrap_or_else(|| "flow".into());
    let default = if inside == "ruby" { "inline" } else { "block" };
    let outside = outside.unwrap_or_else(|| default.into());
    if item {
        if !matches!(&*inside, "flow" | "flow-root") {
            return None;
        }
        let mut out = Vec::new();
        out.extend((outside != "block").then_some(&*outside));
        out.extend((inside != "flow").then_some(&*inside));
        out.push("list-item");
        return Some(out.join(" "));
    }
    Some(match (&*outside, &*inside) {
        (o, "flow") => o.into(),
        ("inline", "flow-root") => "inline-block".into(),
        ("inline", "ruby") => "ruby".into(),
        ("inline", "math") => "math".into(),
        ("inline", i) => format!("inline-{i}"),
        ("block", i) if !matches!(i, "ruby" | "math") => i.into(),
        (o, i) => format!("{o} {i}"),
    })
}

/// Ranges of characters, each `U+` and hexadecimal digits, with commas between.
///
/// The tokens cut one into odd pieces: `U+1E00-1E9F` holds a number with an
/// exponent, and its digits are gone when it has become a number. So this goes
/// by the text the tokens were made of.
pub(super) fn ranges(src: &str, toks: &[Tok]) -> Option<String> {
    let mut out = String::new();
    for part in toks.split(|t| t.t == Token::Comma) {
        let first = part.iter().position(|t| t.t != Token::White)?;
        let last = part.iter().rposition(|t| t.t != Token::White)?;
        let mut text = String::new();
        for t in &part[first..=last] {
            let belongs = matches!(
                t.t,
                Token::Ident(_) | Token::Number(_) | Token::Dimension(..) | Token::Delim(_)
            );
            text += src.get(t.from..t.to).filter(|_| belongs)?;
        }
        if !out.is_empty() {
            out += ", ";
        }
        out += &range(&text)?;
    }
    (!out.is_empty()).then_some(out)
}
fn range(text: &str) -> Option<String> {
    let rest = text.strip_prefix(['u', 'U'])?.strip_prefix('+')?;
    let hex = |s: &str| {
        let is_one = matches!(s.len(), 1..=6) && s.bytes().all(|b| b.is_ascii_hexdigit());
        is_one.then(|| u32::from_str_radix(s, 16).ok()).flatten()
    };
    let known = rest.trim_end_matches('?').len();
    let (a, b) = match rest.split_once('-') {
        Some((a, b)) => (hex(a)?, hex(b)?),
        // A sign for any digit stands at the end only.
        None => {
            let (known, any) = rest.split_at(known);
            let with = |digit: &str| hex(&(known.to_string() + &digit.repeat(any.len())));
            (with("0")?, with("F")?)
        }
    };
    if a > b || b > 0x10_FFFF {
        return None;
    }
    Some(if a == b {
        format!("U+{a:X}")
    } else {
        format!("U+{a:X}-{b:X}")
    })
}

/// How a corner is bent, whichever way a style says it: see
/// [`kobo_paint::scene::Bend`].
pub fn bend(t: &str) -> f64 {
    let is = |k: &(&str, f64)| k.0 == t;
    if let Some(k) = BENDS.iter().find(|k| is(k)) {
        return k.1;
    }
    let inner = t.strip_prefix("superellipse(");
    match inner.and_then(|t| t.strip_suffix(')')).unwrap_or(t) {
        "infinity" => f64::INFINITY,
        "-infinity" => f64::NEG_INFINITY,
        n => value::single(n).map_or(1.0, |n| match n.0 {
            n if n.abs() >= value::MOST => n * f64::INFINITY,
            n => n,
        }),
    }
}
const BENDS: [(&str, f64); 6] = [
    ("round", 1.0),
    ("scoop", -1.0),
    ("bevel", 0.0),
    ("notch", f64::NEG_INFINITY),
    ("square", f64::INFINITY),
    ("squircle", 2.0),
];
const GENERIC: &[&str] = &[
    "serif",
    "sans-serif",
    "cursive",
    "fantasy",
    "monospace",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "math",
    "emoji",
    "fangsong",
    "kai",
    "khmer-mul",
    "nastaliq",
];
/// One family of a font: a string, or words that together are its name.
fn family(cur: &mut Cur) -> Option<String> {
    if let Some(f) = cur.function() {
        if f != "generic" {
            return None;
        }
        let mut inner = cur.enter()?;
        let w = inner.word()?;
        inner.at += 1;
        return inner.done().then(|| format!("generic({w})"));
    }
    if let Token::Str(s) = cur.peek()? {
        cur.at += 1;
        // Quotes only where the name would say something else without.
        let words: Vec<&str> = s.split(' ').collect();
        let plain = words.iter().all(|w| {
            let mut c = w.chars();
            let first = c
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_' || !c.is_ascii());
            let good = |c: char| c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii();
            (first
                || w.starts_with('-')
                    && w.len() > 1
                    && !w[1..].starts_with(|c: char| c.is_ascii_digit()))
                && w.chars().all(good)
        });
        let taken = words.len() == 1
            && (is_wide(s)
                || s.eq_ignore_ascii_case("default")
                || GENERIC.iter().any(|g| s.eq_ignore_ascii_case(g)));
        if plain && !taken {
            return Some(s.to_string());
        }
        let mut out = String::new();
        write_string(&mut out, s);
        return Some(out);
    }
    let mut words = Vec::new();
    while let Some(Token::Ident(s)) = cur.peek() {
        words.push(s.to_string());
        cur.at += 1;
    }
    match &words[..] {
        [] => None,
        [one] if is_wide(one) || one.eq_ignore_ascii_case("default") => None,
        [one] => {
            let g = GENERIC.iter().find(|g| one.eq_ignore_ascii_case(g));
            Some(g.map_or_else(|| escaped(one), |g| (*g).to_string()))
        }
        // One that every page has is a whole name.
        [one, ..] if GENERIC[..6].iter().any(|g| one.eq_ignore_ascii_case(g)) => None,
        all => Some(all.iter().map(|w| escaped(w)).collect::<Vec<_>>().join(" ")),
    }
}

/// Tokens as text, with white space the way it is usually written.
pub fn plain(toks: &[Tok]) -> String {
    let mut out = String::new();
    let mut cur = Cur::new(toks);
    let mut open = Vec::new();
    // What nobody will read is not looked at for sums, either.
    let is_sound = sound(toks);
    while !cur.done() {
        let i = cur.at;
        let gap = i > 0 && toks[i - 1].to < toks[i].from;
        let after_open = i > 0 && toks[i - 1].t.closer().is_some();
        let after_comma = i > 0 && toks[i - 1].t == Token::Comma;
        let t = &toks[i].t;
        if after_comma || (gap && !after_open && !matches!(t, Token::Comma | Token::Close(_))) {
            out.push(' ');
        }
        if let Some(f) = cur.function().filter(|_| is_sound) {
            if is_math(&f) {
                let mut c = cur;
                if let Some((v, _)) = Calc::read(&mut c, Some(Kind::Length)) {
                    let s = v.write();
                    // One part of a color, for which a page wrote a sum.
                    match value::COLOR_PARTS.contains(&&*s) {
                        true => out += &format!("calc({s})"),
                        false => out += &s,
                    }
                    cur = c;
                    continue;
                }
            }
        }
        write_token(&mut out, t);
        match t {
            Token::Close(_) => {
                open.pop();
            }
            t => open.extend(t.closer()),
        }
        cur.at += 1;
    }
    // What was left open at the end closes there.
    out.extend(open.into_iter().rev());
    out
}
fn write_token(out: &mut String, t: &Token) {
    match t {
        // The part of a color goes back to the name that a page gave it.
        Token::Ident(s) if s.starts_with(value::PART) => out.push_str(&s[1..]),
        Token::Ident(s) => write_ident(out, s),
        Token::Function(s) => {
            write_ident(out, s);
            out.push('(');
        }
        Token::At(s) => {
            out.push('@');
            write_ident(out, s);
        }
        Token::Hash(s, _) => {
            out.push('#');
            kobo_dom::token::write_name(out, s);
        }
        Token::Str(s) => write_string(out, s),
        Token::Url(s) => {
            out.push_str("url(");
            write_string(out, s);
            out.push(')');
        }
        Token::Delim(c) | Token::Open(c) | Token::Close(c) => out.push(*c),
        Token::Number(n) => {
            if n.signed && n.value >= 0.0 {
                out.push('+');
            }
            out.push_str(&value::number(n.value));
        }
        Token::Percent(n) => out.push_str(&value::dimension(n.value, "%")),
        Token::Dimension(n, u) => {
            out.push_str(&value::number(n.value));
            match value::unit(u) {
                Some((u, _)) => out.push_str(u),
                None => write_ident(out, u),
            }
        }
        Token::White => out.push(' '),
        Token::Cdo => out.push_str("<!--"),
        Token::Cdc => out.push_str("-->"),
        Token::Colon => out.push(':'),
        Token::Semicolon => out.push(';'),
        Token::Comma => out.push(','),
        Token::BadStr | Token::BadUrl => {}
    }
}

/// The text with some of its parts put differently: `f` may read a few tokens
/// and say what stands there instead.
pub fn rewrite(text: &str, mut f: impl FnMut(&mut Cur) -> Option<String>) -> String {
    let toks = value::tokens(text);
    let mut cur = Cur::new(&toks);
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    while !cur.done() {
        let from = cur.at;
        match f(&mut cur) {
            Some(s) => {
                out.push_str(&text[done..toks[from].from]);
                out.push_str(&s);
                done = toks[cur.at - 1].to;
            }
            None => cur.at = from + 1,
        }
    }
    out.push_str(&text[done..]);
    out
}
/// The text with its sums worked out and its lengths in pixels.
pub fn resolve_math(text: &str, env: &Env) -> String {
    rewrite(text, |cur| resolve_one(cur, env, Some(Kind::Length)))
}
/// The number, dimension or sum that begins here, with nothing in it that
/// hangs on a font or the window.
pub fn resolve_one(cur: &mut Cur, env: &Env, percent: Option<Kind>) -> Option<String> {
    let c = match cur.peek()? {
        Token::Dimension(n, u) => {
            let (u, k) = value::unit(u)?;
            if matches!(k, Kind::Flex) {
                return None;
            }
            cur.at += 1;
            Calc::Num(n.value, u)
        }
        Token::Function(f) if is_math(&f.to_ascii_lowercase()) => Calc::read(cur, percent)?.0,
        Token::Function(f) if f.eq_ignore_ascii_case("calc-size") => {
            let r = Resized::read(cur, &["auto", "content"])?;
            return Some(r.resolve(env).write());
        }
        _ => return None,
    };
    Some(match c.resolve(env) {
        Calc::Num(n, u) if n.is_finite() => value::dimension(n, u),
        // No angle is endless, and what is no number is nothing.
        Calc::Num(n, u) if n.is_nan() || u == "deg" => value::dimension(0.0, u),
        // As far as a length goes, and all else no further.
        Calc::Num(n, u) => value::dimension(value::MOST.copysign(n), u),
        c => c.write(),
    })
}

/// Reads a whole text by a grammar.
pub fn parse(g: &'static str, text: &str) -> Option<Out> {
    let toks = value::tokens(text);
    let mut cur = Cur::new(&toks);
    let out = read(&grammar(g), &mut cur)?;
    cur.done().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(g: &'static str, s: &str) -> Option<String> {
        parse(g, s).map(|o| o.text())
    }

    #[test]
    fn link_parameters_distinguish_omitted_values_from_empty_ones() {
        let g = super::super::props::grammar_of("link-parameters").unwrap();
        for valid in [
            "none",
            "param(--theme)",
            "param(--theme: )",
            "param(--: --)",
            "param(color), param(accent-color: blue)",
            "param(--Theme <color>: currentcolor)",
            "param(--theme type(<color> | <length>): orange)",
            "param(--theme: red, blue)",
            "param(color: 10px)",
        ] {
            assert_eq!(text(g, valid).as_deref(), Some(valid), "{valid}");
        }
        assert_eq!(
            text(g, "param(--a type(<color>): red)").as_deref(),
            Some("param(--a <color>: red)")
        );
        for bad in [
            "param(-theme: red)",
            "param(--theme red)",
            "param(--theme, red)",
            "param(color red)",
            "param(color <color>: red)",
            "param(--theme <notatype>: red)",
            "param(--theme <color> <length>: red)",
            "param(--theme: red !important)",
            "param(--theme: red; blue)",
            "param(--a: red) param(--b: blue)",
        ] {
            assert!(text(g, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn every_named_grammar_can_be_read_and_names_only_known_kinds() {
        fn walk(g: &G) {
            match g {
                G::Kind(k) => {
                    let _ = kind(k, &mut Cur::new(&[]));
                }
                G::Func(_, g) => walk(g),
                G::Rep { what, .. } => walk(what),
                G::Seq(a) | G::All(a) | G::Any(a) | G::One(a) => a.iter().for_each(walk),
                G::Prop(p) => assert!(super::super::props::grammar_of(p).is_some(), "{p}"),
                _ => {}
            }
        }
        for (_, g) in NAMED {
            walk(&grammar(g));
        }
        for p in super::super::props::all_grammars() {
            walk(&grammar(p));
        }
    }

    #[test]
    fn the_middle_of_a_turn_is_told_with_both_of_its_sides() {
        for (given, told) in [
            ("left", "left center"),
            ("bottom", "center bottom"),
            ("4%", "4% center"),
            ("center left 6px", "left center 6px"),
            ("1px 2px 3px", "1px 2px 3px"),
        ] {
            assert_eq!(text("<origin>", given).as_deref(), Some(told));
        }
    }
    #[test]
    fn parts_in_any_order_come_out_in_the_usual_one() {
        let g = "<length>{2} || <color> || inset";
        assert_eq!(
            text(g, "INSET red 1px 0").as_deref(),
            Some("1px 0px red inset")
        );
        assert_eq!(text(g, "red red"), None);
        assert_eq!(text("a? && b", "b").as_deref(), Some("b"));
        assert_eq!(text("a && b", "b"), None);
    }

    #[test]
    fn a_place_is_always_written_with_two_parts() {
        assert_eq!(text("<position>", "top").as_deref(), Some("center top"));
        assert_eq!(text("<position>", "top left").as_deref(), Some("left top"));
        assert_eq!(text("<position>", "3px").as_deref(), Some("3px center"));
        assert_eq!(text("<position>", "top 3px"), None);
        assert_eq!(
            text("<position>", "bottom 1px right 2%").as_deref(),
            Some("right 2% bottom 1px")
        );
        let sides = [
            ("center right", "right center"),
            ("right center", "right center"),
            ("center bottom", "center bottom"),
        ];
        for (said, written) in sides {
            assert_eq!(text("<position>", said).as_deref(), Some(written));
        }
    }

    #[test]
    fn a_background_may_leave_out_how_far_it_is_from_one_side() {
        for (said, across, down) in [
            ("right 3px center", "right 3px", "center"),
            ("center right 5px", "right 5px", "center"),
            ("center bottom 5px", "center", "bottom 5px"),
            ("top 5px left", "left", "top 5px"),
            ("left top 5px", "left", "top 5px"),
            ("3px 4px", "3px", "4px"),
        ] {
            let out = parse("<bg-position>", said).expect(said);
            assert_eq!(out.part("across"), Some(across), "{said}");
            assert_eq!(out.part("down"), Some(down), "{said}");
        }
        assert_eq!(text("<position>", "right 3px center"), None);
    }

    #[test]
    fn a_gradient_reads_its_direction_and_its_stops() {
        assert_eq!(
            text("<image>", "linear-gradient(to right,red,10%,#00f 50% 60%)").as_deref(),
            Some("linear-gradient(to right, red, 10%, rgb(0, 0, 255) 50% 60%)")
        );
        assert_eq!(text("<image>", "linear-gradient(red blue)"), None);
        assert!(text("<image>", "light-dark(none, linear-gradient(red, blue))").is_some());
        assert!(text("<image>", "light-dark(none, none)").is_some());
        assert_eq!(text("<image>", "light-dark(red, none)"), None);
        assert_eq!(text("<image>", "light-dark(none)"), None);
        // A pointer is no place for what has no size.
        assert!(text("<cursor-image>", "image-set(url(a) 1x)").is_some());
        assert!(text("<cursor-image>", "light-dark(url(a), url(b))").is_some());
        assert_eq!(text("<cursor-image>", "linear-gradient(red, blue)"), None);
        assert_eq!(
            text(
                "<cursor-image>",
                "light-dark(url(a), linear-gradient(red, blue))"
            ),
            None
        );
        assert!(text("<image>", "image-set(light-dark(url(a), url(b)) 1x)").is_some());
        // Around a circle the bare zero that most write is one as well.
        assert_eq!(
            text("<image>", "conic-gradient(red 0 50%, blue 0)").as_deref(),
            Some("conic-gradient(red 0deg 50%, blue 0deg)")
        );
    }

    #[test]
    fn what_a_text_does_not_say_stays_as_it_is_when_it_is_rewritten() {
        let env = Env {
            em: 10.0,
            rem: 16.0,
            lh: 12.0,
            rlh: 20.0,
            width: 600.0,
            height: 800.0,
            letters: Default::default(),
            root_letters: Default::default(),
            around: [600.0, 800.0],
            vertical: false,
        };
        assert_eq!(
            resolve_math("a(2em)  /  calc(1vw + 1px) 50%", &env),
            "a(20px)  /  7px 50%"
        );
    }
}

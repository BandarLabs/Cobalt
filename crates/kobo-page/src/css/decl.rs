//! Declarations: reading `name: value`, taking shorthands apart and putting
//! them together again, and the block that holds them.

use super::corners;
use super::fill::{self, is_later};
use super::grammar::{self, is_wide, plain, sound, Out, WIDE};
use super::props::{self, How, Prop};
use super::value::{self, Cur, Nest};
use kobo_dom::token::{preprocess, write_ident, Tok, Token, Tokenizer};
use std::rc::Rc;

#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Name {
    Long(u16),
    Custom(Rc<str>),
}
impl Name {
    /// The name of a longhand, or of a custom property.
    pub fn text(&self) -> Rc<str> {
        match self {
            Name::Long(p) => props::long(*p).name.into(),
            Name::Custom(n) => n.clone(),
        }
    }
    /// For one that [`Name::text`] has given.
    pub fn of(text: &str) -> Name {
        match text.starts_with("--") {
            true => Name::Custom(text.into()),
            false => Name::Long(props::id(text)),
        }
    }
}
#[derive(Clone, PartialEq, Debug)]
pub enum Val {
    /// The value in its usual spelling.
    Text(Rc<str>),
    /// One with something to put in later, as it was written.
    Var(Rc<str>),
    /// The same for a longhand whose shorthand was written so.
    Pending(u16, Rc<str>),
}
impl Val {
    /// The text a script gets to see.
    pub fn shown(&self) -> &str {
        match self {
            Val::Text(s) | Val::Var(s) => s,
            Val::Pending(..) => "",
        }
    }
    fn wide(&self) -> Option<&str> {
        match self {
            Val::Text(s) if WIDE.contains(&&**s) => Some(s),
            _ => None,
        }
    }
}
#[derive(Clone, PartialEq, Debug)]
pub struct Decl {
    pub name: Name,
    pub val: Val,
    pub important: bool,
}
/// Longhands with their values, as one declaration gives them.
pub type Set = Vec<(u16, Val)>;

/// Whether there are functions whose value is only known at the element.
fn later(src: &str, toks: &[Tok]) -> Result<bool, ()> {
    let mut any = false;
    let mut nest = value::Nest::default();
    for (i, t) in toks.iter().enumerate() {
        nest.see(&t.t);
        let Token::Function(f) = &t.t else { continue };
        if !is_later(f) {
            continue;
        }
        if nest.depth() > super::grammar::DEEPEST {
            return Err(());
        }
        any = true;
        let end = value::close_of(toks, i).min(toks.len());
        if !fill::is_good(src, f, &toks[i + 1..end]) {
            return Err(());
        }
    }
    Ok(any)
}
/// Whether tokens may be the value of a custom property.
pub fn keepable(toks: &[Tok]) -> bool {
    let mut open = Vec::new();
    for t in toks {
        match &t.t {
            Token::BadStr | Token::BadUrl => return false,
            Token::Close(c) if open.pop() != Some(*c) => return false,
            Token::Semicolon | Token::Delim('!') if open.is_empty() => return false,
            t => open.extend(t.closer()),
        }
    }
    true
}
/// Text without white space around it, closing what the end cut off.
fn trimmed(src: &str, toks: &[Tok]) -> String {
    let first = toks.iter().position(|t| t.t != Token::White);
    let last = toks.iter().rposition(|t| t.t != Token::White);
    let (Some(a), Some(b)) = (first, last) else {
        return String::new();
    };
    let mut out = src[toks[a].from..toks[b].to].to_string();
    let end = toks[b].to == src.len();
    if end {
        // A string or a comment may lack its end, too.
        out = close(&out, &toks[a..=b]);
    }
    out
}
fn close(text: &str, toks: &[Tok]) -> String {
    let mut out = text.to_string();
    let slashes = text.len() - text.trim_end_matches('\\').len();
    if slashes % 2 == 1 {
        // The end cut off what a backslash was about.
        out.pop();
        if !matches!(toks.last().map(|t| &t.t), Some(Token::Str(_))) {
            out.push('\u{fffd}');
        }
    }
    if let Some(t) = toks.last() {
        let src = &text[text.len() - (t.to - t.from)..];
        match &t.t {
            Token::Str(_) => {
                let quote = src.chars().next().unwrap_or('"');
                let ended = src.len() > 1 && src.ends_with(quote) && {
                    let body = &src[1..src.len() - 1];
                    let slashes = body.len() - body.trim_end_matches('\\').len();
                    slashes % 2 == 0
                };
                if !ended {
                    out.push(quote);
                }
            }
            Token::Url(_) if !src.ends_with(')') => out.push(')'),
            _ => {}
        }
    }
    let mut open = Vec::new();
    for t in toks {
        if matches!(t.t, Token::Close(_)) {
            open.pop();
        }
        open.extend(t.t.closer());
    }
    out.extend(open.into_iter().rev());
    out
}

/// Reads the value of a property, `None` when it does not take it.
pub fn parse(p: Prop, src: &str) -> Option<Set> {
    let all = kobo_dom::token::all(src);
    parse_tokens(p, src, &all)
}
fn each(p: Prop, val: impl Fn(u16) -> Val) -> Set {
    match p {
        Prop::Long(i) => vec![(i, val(i))],
        Prop::Short(s) => props::longs_of(s).iter().map(|i| (*i, val(*i))).collect(),
    }
}
pub fn parse_tokens(p: Prop, src: &str, all: &[Tok]) -> Option<Set> {
    let toks: Vec<Tok> = all
        .iter()
        .filter(|t| t.t != Token::White)
        .cloned()
        .collect();
    if toks.is_empty() || !sound(&toks) {
        return None;
    }
    if let [Tok {
        t: Token::Ident(s), ..
    }] = &toks[..]
    {
        if is_wide(s) {
            let s: Rc<str> = s.to_ascii_lowercase().into();
            return Some(each(p, |_| Val::Text(s.clone())));
        }
    }
    if later(src, &toks).ok()? {
        if !keepable(&toks) {
            return None;
        }
        let text: Rc<str> = trimmed(src, all).into();
        return Some(match p {
            Prop::Long(i) => vec![(i, Val::Var(text))],
            Prop::Short(s) => each(p, |_| Val::Pending(s, text.clone())),
        });
    }
    let hangs = |t: &Tok| match &t.t {
        Token::Function(f) if value::is_far(f) => !may_hang(p, f.len() > "anchor".len()),
        _ => false,
    };
    if toks.iter().any(hangs) {
        return None;
    }
    let set = match p {
        Prop::Long(i) => vec![(i, read_long(i, &toks)?)],
        Prop::Short(s) => {
            let given = expand(s, &toks)?;
            let long = |i: u16| {
                let found = given.iter().rev().find(|g| g.0 == i);
                found.map_or_else(|| props::long(i).initial.to_string(), |g| g.1.clone())
            };
            each(p, |i| Val::Text(long(i).into()))
        }
    };
    // Numbers of siblings are only known at the element, though all else is.
    let is_count = |t: &Tok| matches!(&t.t, Token::Function(f) if fill::is_count(f));
    if !toks.iter().any(is_count) {
        return Some(set);
    }
    let one = |v: Val| match v {
        Val::Text(t) if t.contains("sibling-") => Val::Var(t),
        v => v,
    };
    Some(set.into_iter().map(|(p, v)| (p, one(v))).collect())
}
/// Whether a property may hang on where another box is, or on how large that
/// is.
fn may_hang(p: Prop, is_size: bool) -> bool {
    let name = match p {
        Prop::Long(i) => props::long(i).name,
        Prop::Short(i) => props::short(i).name,
    };
    let is_side = matches!(name, "top" | "right" | "bottom" | "left") || name.starts_with("inset");
    let bare = name.trim_start_matches("min-").trim_start_matches("max-");
    let sizes = ["width", "height", "block-size", "inline-size"];
    is_side || is_size && (name.starts_with("margin") || sizes.contains(&bare))
}
fn read_long(i: u16, toks: &[Tok]) -> Option<Val> {
    let name = props::long(i).name;
    if matches!(name, "column-rule-color" | "row-rule-color")
        && toks
            .iter()
            .filter(|t| matches!(&t.t, Token::Ident(s) if s.eq_ignore_ascii_case("auto")))
            .nth(1)
            .is_some()
    {
        return None;
    }
    let text = whole(props::grammar_of(name)?, toks)?.text();
    Some(Val::Text(tidy(i, text).into()))
}
fn whole(g: &'static str, toks: &[Tok]) -> Option<Out> {
    let mut cur = Cur::new(toks);
    let out = grammar::read(&grammar::grammar(g), &mut cur)?;
    cur.done().then_some(out)
}
/// What goes without saying is not said.
fn tidy(i: u16, text: String) -> String {
    let name = props::long(i).name;
    if name == "appearance" && text.starts_with("base") {
        super::based::note();
    }
    match name {
        "background-repeat" | "mask-repeat" => {
            let one = |l: &str| match l.trim() {
                "repeat repeat" => "repeat".into(),
                "repeat no-repeat" => "repeat-x".into(),
                "no-repeat repeat" => "repeat-y".into(),
                l => same_twice(l),
            };
            commas(&text)
                .into_iter()
                .map(one)
                .collect::<Vec<String>>()
                .join(", ")
        }
        "background-size" | "mask-size" => {
            let one = |l: &str| match l.trim() {
                "auto auto" => "auto".to_string(),
                l if is_one_size(l) => format!("{l} auto"),
                l => l.to_string(),
            };
            commas(&text)
                .into_iter()
                .map(one)
                .collect::<Vec<_>>()
                .join(", ")
        }
        "border-spacing"
        | "scroll-snap-align"
        | "border-image-repeat"
        | "text-decoration-inset" => same_twice(&text),
        "border-image-outset" | "border-image-width" => sides(&words(&text)),
        "border-image-slice" => {
            let w = words(&text);
            match w.split_last() {
                Some((f, rest)) if f == "fill" => sides(rest) + " fill",
                _ => sides(&w),
            }
        }
        _ if name.ends_with("-radius") => same_twice(&text),
        "scale" => {
            // Three that say no more than one.
            let w: Vec<String> = words(&text)
                .iter()
                .map(|w| match value::single(w) {
                    Some((n, u)) if u == "%" => value::number(n / 100.0),
                    _ => w.clone(),
                })
                .collect();
            match &w[..] {
                [x, y, z] if z == "1" && x == y => x.clone(),
                [x, y, z] if z == "1" => format!("{x} {y}"),
                [x, y] if x == y => x.clone(),
                w => w.join(" "),
            }
        }
        "translate" => {
            let mut w = words(&text);
            while w.len() > 1 && w.last().is_some_and(|w| w == "0px") {
                w.pop();
            }
            w.join(" ")
        }
        "animation-timing-function" | "transition-timing-function" if text.contains("step") => {
            let one = |l: &str| match l {
                "step-start" => "steps(1, start)".into(),
                "step-end" => "steps(1)".into(),
                l if l.starts_with("steps(") => {
                    l.replace(", jump-end)", ")").replace(", end)", ")")
                }
                l => l.to_string(),
            };
            let all: Vec<String> = commas(&text).into_iter().map(one).collect();
            all.join(", ")
        }
        "animation-timeline" if text != "auto" => {
            TIMELINES.with(|t| t.set(true));
            let all: Vec<String> = commas(&text).into_iter().map(timeline).collect();
            all.join(", ")
        }
        "animation-range-start" | "animation-range-end" => range(name, &text),
        "view-timeline-inset" => {
            let all: Vec<String> = commas(&text).into_iter().map(same_twice).collect();
            all.join(", ")
        }
        "font-style" if text == "oblique 0deg" => "normal".into(),
        "font-feature-settings" => switches(&text),
        "font-size-adjust" => match text.strip_prefix("ex-height ") {
            Some(t) => t.into(),
            None => text,
        },
        // Up to four letters, and what fills them up is not said.
        "font-language-override" if text != "normal" => {
            format!("{}\"", text.trim_end_matches('"').trim_end())
        }
        "text-emphasis-style" => match text.strip_prefix("filled ") {
            Some(s) => s.into(),
            None => text,
        },
        // Whatever is not said comes after it in the usual order.
        "paint-order" => {
            let w = words(&text);
            let usual = ["fill", "stroke", "markers"].into_iter();
            let rest: Vec<&str> = usual
                .filter(|u| w.first().is_some_and(|f| f != u))
                .collect();
            match w.get(1) {
                Some(second) if rest.first().is_some_and(|r| r == second) => w[0].clone(),
                Some(second) => format!("{} {second}", w[0]),
                None => text,
            }
        }
        "color-scheme" => match text.strip_prefix("only ") {
            Some(t) => format!("{t} only"),
            None => text,
        },
        "text-emphasis-position" => text.trim_end_matches(" right").into(),
        // Lines that are to be alike have to wrap, whether or not that is said.
        "flex-wrap" if text == "wrap balance" => "balance".into(),
        "grid-auto-flow" => match &*text {
            "row dense" => "dense".into(),
            _ => text,
        },
        "rotate" if text != "none" => super::shorter::turn(&text),
        "filter" | "backdrop-filter" => super::shorter::filters(&text, false),
        _ if text.contains("-gradient(") || text.contains("image-set(") => {
            super::shorter::pictures(&text, false)
        }
        "position" if text == "-webkit-sticky" => "sticky".into(),
        // Written with commas, whichever way it was given.
        "clip" => match text.strip_prefix("rect(").and_then(|t| t.strip_suffix(')')) {
            Some(sides) => format!("rect({})", words(&sides.replace(", ", " ")).join(", ")),
            None => text,
        },
        "counter-increment" => counted(&text, "1"),
        "counter-reset" | "counter-set" => counted(&text, "0"),
        "content" if text.contains("symbols(symbolic ") => without_the_usual(&text),
        "list-style-type" => text.replacen("symbols(symbolic ", "symbols(", 1),
        "text-justify" if text == "distribute" => "inter-character".into(),
        "text-orientation" if text == "sideways-right" => "sideways".into(),
        "writing-mode" => match &*text {
            "lr" | "lr-tb" | "rl" | "rl-tb" => "horizontal-tb".into(),
            "tb" | "tb-rl" => "vertical-rl".into(),
            "tb-lr" => "vertical-lr".into(),
            _ => text,
        },
        // The lower edge goes without saying where it is that of the text, and
        // so does the upper one.
        "text-box-edge" => match text.split_once(' ') {
            Some((a @ ("text" | "cap" | "ex"), "text")) => a.into(),
            Some(("text", "alphabetic")) => "alphabetic".into(),
            Some((a, b)) if a == b => a.into(),
            _ => text,
        },
        "clip-path" | "offset-path" | "shape-outside" | "object-view-box" => shape(name, &text),
        "overflow-x" | "overflow-y" if text == "overlay" => "auto".into(),
        "content-visibility" | "contain-intrinsic-width" | "contain-intrinsic-height" => {
            if text.starts_with("auto") {
                LOOKED_AT.with(|t| t.set(true));
            }
            text
        }
        "grid-row-start" | "grid-row-end" | "grid-column-start" | "grid-column-end" => {
            grid_line(text)
        }
        "scroll-snap-type" => text.trim_end_matches(" proximity").into(),
        "scroll-marker-group" | "scroll-target-group" => {
            if text != "none" {
                super::steers::begin();
            }
            text
        }
        _ if text == "first baseline" => "baseline".into(),
        _ => text,
    }
}
/// The names of counters, each with a number.
fn counted(text: &str, usual: &str) -> String {
    let is_name = |w: &str| {
        !w.starts_with(|c: char| {
            c.is_ascii_digit()
                || "+-".contains(c) && w.len() > 1 && w.as_bytes()[1].is_ascii_digit()
        }) && !w.starts_with("calc(")
    };
    let all = words(text);
    if text == "none" {
        return text.into();
    }
    let mut out: Vec<&str> = Vec::with_capacity(all.len() * 2);
    for (i, w) in all.iter().enumerate() {
        out.push(w);
        let is_alone = all.get(i + 1).is_none_or(|n| is_name(n));
        if is_name(w) && is_alone && !w.starts_with("reversed(") {
            out.push(usual);
        }
    }
    out.join(" ")
}
/// `span 1 a` without the number, and no span over less than one track, which
/// only what is worked out can come to.
pub(super) fn grid_line(text: String) -> String {
    let Some(rest) = text.strip_prefix("span ") else {
        return text;
    };
    let (number, name) = rest.split_once(' ').unwrap_or((rest, ""));
    match number.parse::<f64>() {
        Ok(n) if n <= 1.0 && name.is_empty() => "span 1".into(),
        Ok(n) if n <= 1.0 => format!("span {name}"),
        _ => text,
    }
}
/// Whether a width is told and no height.
fn is_one_size(t: &str) -> bool {
    !matches!(t, "auto" | "cover" | "contain") && words(t).len() == 1
}
/// A step of a `shape()` without what goes without saying in it.
fn step(text: &str) -> String {
    let mut all = words(text.trim());
    if all.first().is_some_and(|w| w == "arc") {
        if let Some(i) = all.iter().position(|w| w == "rotate") {
            if value::single(&all[i + 1]).is_some_and(|a| a.0 == 0.0) {
                all.drain(i..=i + 1);
            }
        }
        all.retain(|w| w != "ccw" && w != "small");
    }
    // A point that leads a curve is told from where the curve ends or, of one
    // that is told from where it begins, from there.
    let usual = match all.get(1).map(|w| &**w) {
        Some("to") => "origin",
        _ => "start",
    };
    while let Some(i) = all.windows(2).position(|w| w[0] == "from" && w[1] == usual) {
        all.drain(i..=i + 1);
    }
    all.join(" ")
}
/// A shape without what goes without saying in it.
pub(super) fn shape(property: &str, text: &str) -> String {
    let mut all = words(text);
    for w in &mut all {
        let Some((name, args)) = w.split_once('(') else {
            continue;
        };
        let Some(args) = args.strip_suffix(')') else {
            continue;
        };
        let short = match name {
            "circle" | "ellipse" => {
                let usual = match name {
                    "circle" => "closest-side",
                    _ => "closest-side closest-side",
                };
                let rest = args.strip_prefix(usual).map(str::trim_start);
                match rest {
                    Some(rest) if rest.is_empty() || rest.starts_with("at ") => rest.to_string(),
                    _ => continue,
                }
            }
            "inset" | "xywh" | "rect" => {
                let all = words(args);
                let (from, round) = match all.iter().position(|w| w == "round") {
                    Some(i) => (&all[..i], Some(&all[i + 1..])),
                    None => (&all[..], None),
                };
                let mut out = match name {
                    "inset" => sides(from),
                    _ => from.join(" "),
                };
                if let Some(round) = round {
                    let mut parts = round.split(|w| w == "/").map(sides);
                    let across = parts.next().unwrap_or_default();
                    let down = parts.next().filter(|d| *d != across);
                    if across != "0px" || down.is_some() {
                        out = format!("{out} round {across}");
                    }
                    if let Some(down) = down {
                        out = format!("{out} / {down}");
                    }
                }
                out
            }
            "ray" => {
                let all = words(args);
                let is_said = |w: &&String| *w != "closest-side";
                all.iter()
                    .filter(is_said)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            "shape" => {
                let args = args.strip_prefix("nonzero ").unwrap_or(args);
                let steps = commas(args).into_iter().map(step);
                steps.collect::<Vec<_>>().join(", ")
            }
            // An address, which may hold anything.
            "url" => continue,
            _ => {
                let args = args.strip_prefix("nonzero").unwrap_or(args);
                let args = args.trim_start_matches([',', ' ']);
                args.strip_prefix("round 0px, ").unwrap_or(args).to_string()
            }
        };
        *w = format!("{name}({short})");
    }
    // The box that goes without saying.
    let usual = match property {
        "shape-outside" => "margin-box",
        _ => "border-box",
    };
    if all.len() > 1 && all.last().is_some_and(|w| w == usual) {
        all.pop();
    }
    all.join(" ")
}
thread_local! {
    /// Whether any animation was said to go by something else than the clock.
    static TIMELINES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether what a box is hangs on where it was, or how large, when the last
    /// frame was made.
    static LOOKED_AT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Reads ahead in the text of styles that nobody has asked for yet, since what
/// a box was like in the first frame counts already.
pub fn look_ahead(text: &str) -> bool {
    let is_one = |(i, _): (usize, &str)| {
        let rest = text.get(i..).unwrap_or_default();
        rest.starts_with("contain-intrinsic") || rest.starts_with("content-visibility")
    };
    let is_any = text.match_indices("cont").any(is_one);
    if is_any {
        LOOKED_AT.with(|t| t.set(true));
    }
    is_any
}
/// Whether frames may have to look where boxes are and how large.
pub fn has_looked_at() -> bool {
    LOOKED_AT.with(std::cell::Cell::get)
}
/// Whether frames may have to look for animations that go by scrolling.
pub fn has_timelines() -> bool {
    TIMELINES.with(std::cell::Cell::get)
}
/// Where an animation begins or ends. All the way back, or to the end, goes
/// without saying after the name of a part.
pub fn range(name: &str, text: &str) -> String {
    let far = match name {
        "animation-range-end" => " 100%",
        _ => " 0%",
    };
    let one = |t: &str| t.strip_suffix(far).unwrap_or(t).to_string();
    let all: Vec<String> = commas(text).into_iter().map(one).collect();
    all.join(", ")
}
/// A timeline without a name: what is scrolled comes before the way that counts,
/// and that before how far the edges are moved.
fn timeline(s: &str) -> String {
    let Some((name, args)) = s.strip_suffix(')').and_then(|s| s.split_once('(')) else {
        return s.into();
    };
    let of = |w: &str| match w {
        "root" | "self" | "nearest" => 0,
        "block" | "inline" | "x" | "y" => 1,
        _ => 2,
    };
    let (mut all, far): (Vec<_>, Vec<_>) = words(args).into_iter().partition(|w| of(w) < 2);
    all.sort_by_key(|w| of(w));
    all.retain(|w| w != "nearest" && w != "block");
    let far = same_twice(&far.join(" "));
    if !far.is_empty() && far != "auto" {
        all.push(far);
    }
    format!("{name}({})", all.join(" "))
}
fn same_twice(s: &str) -> String {
    match &words(s)[..] {
        [a, b] if a == b => a.clone(),
        _ => s.into(),
    }
}
/// The words of a value, each function with all it holds being one.
pub fn words(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let (mut depth, mut quote) = (0, None);
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (_, '\\') => {
                out.last_mut().unwrap_or(&mut String::new()).push(c);
                if let Some(c) = chars.next() {
                    out.last_mut().unwrap_or(&mut String::new()).push(c);
                }
                continue;
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, ' ') if depth == 0 => {
                out.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(l) = out.last_mut() {
            l.push(c);
        }
    }
    out.retain(|w| !w.is_empty());
    out
}
/// The parts of a list with commas.
pub fn commas(s: &str) -> Vec<&str> {
    let (mut depth, mut quote, mut from) = (0, None, 0);
    let mut out = Vec::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (_, '\\') => {
                chars.next();
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(s[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[from..].trim());
    out
}
/// Four sides with as few words as say it.
pub fn sides(all: &[String]) -> String {
    let get = |i: usize| match i {
        3 if all.len() < 4 => &all[usize::from(all.len() > 1)],
        2 if all.len() < 3 => &all[0],
        1 if all.len() < 2 => &all[0],
        i => &all[i],
    };
    let (t, r, b, l) = (get(0), get(1), get(2), get(3));
    if l != r {
        [t.as_str(), r, b, l].join(" ")
    } else if b != t {
        [t.as_str(), r, b].join(" ")
    } else if r != t {
        [t.as_str(), r].join(" ")
    } else {
        t.clone()
    }
}

// ---- Shorthands ----

type Given = Vec<(u16, String)>;

fn expand(s: u16, toks: &[Tok]) -> Option<Given> {
    let longs = props::longs_of(s);
    let given = |out: &Out| -> Given {
        out.parts
            .iter()
            .filter_map(|(n, v)| match props::find(n) {
                Some(Prop::Long(i)) => Some((i, tidy(i, v.clone()))),
                _ => None,
            })
            .collect()
    };
    match props::short(s).how {
        How::Sides | How::Pair => {
            let g = grammar::grammar(props::grammar_of(props::long(longs[0]).name)?);
            let mut cur = Cur::new(toks);
            let mut all = Vec::new();
            while !cur.done() && all.len() < longs.len() {
                all.push(tidy(longs[0], grammar::read(&g, &mut cur)?.text()));
            }
            if !cur.done() {
                return None;
            }
            let n = all.len();
            Some(
                longs
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        let from = match (i, n) {
                            (i, n) if i < n => i,
                            (3, 2..) => 1,
                            _ => 0,
                        };
                        (*l, all[from].clone())
                    })
                    .collect(),
            )
        }
        How::Place(g) => {
            let out = whole(g, toks)?;
            let mut all = given(&out);
            if all.len() == 1 {
                let v = all[0].1.clone();
                // One word that only says something across is not for both.
                let second =
                    if props::long(longs[1]).name == "justify-content" && v.contains("baseline") {
                        "start".into()
                    } else {
                        v
                    };
                all.push((longs[1], second));
            }
            Some(all)
        }
        How::By(_) if props::short(s).name == "columns" => columns(longs, toks),
        How::By(_) if props::short(s).name == "animation-range" => ranges(longs, toks),
        How::By(g) => {
            let out = whole(g, toks)?;
            let mut all = given(&out);
            match props::short(s).name {
                // That none is told is not said in so many words.
                "vertical-align" if all.iter().any(|a| a.1 == "auto") => return None,
                "marker" | "rule-break" => {
                    let v = all[0].1.clone();
                    all = longs.iter().map(|l| (*l, v.clone())).collect();
                }
                // `auto` for one may be meant for the other as well.
                "text-box" if all.len() == 1 && all[0].0 == longs[1] => {
                    all.push((longs[0], "trim-both".into()));
                }
                _ => {}
            }
            Some(all)
        }
        How::Border | How::BorderPair | How::Line => {
            let out = whole("<line-width> || <line-style> || <color>", toks)?;
            // Which of the three each word is follows from the words.
            let line = |i: usize| ["-width", "-style", "-color"][i];
            let texts: Vec<&String> = out.words.iter().collect();
            let mut all = Vec::new();
            for t in texts {
                let own = value::tokens(t);
                let i = ["<line-width>", "<line-style>", "<color>"]
                    .iter()
                    .position(|g| whole(g, &own).is_some())?;
                for l in longs {
                    let name = props::long(*l).name;
                    if name.ends_with(line(i)) && !name.starts_with("border-image") {
                        all.push((*l, t.clone()));
                    }
                }
            }
            Some(all)
        }
        How::Rules => rules(longs, toks),
        How::Insets => {
            let pair = |toks: &[Tok]| -> Option<[String; 2]> {
                let w = whole("[ <lp> | overlap-join ]{1,2}", toks)?.words;
                Some([w[0].clone(), w[w.len() - 1].clone()])
            };
            let slash = toks.iter().position(|t| t.t == Token::Delim('/'));
            let ends = pair(&toks[..slash.unwrap_or(toks.len())])?;
            let inner = match slash {
                Some(i) => pair(&toks[i + 1..])?,
                None => ends.clone(),
            };
            Some(
                longs
                    .iter()
                    .copied()
                    .zip(ends.into_iter().chain(inner))
                    .collect(),
            )
        }
        How::Both(one) => {
            let all: Vec<String> = match props::find(one)? {
                Prop::Long(l) => vec![read_long(l, toks)?.shown().to_string()],
                Prop::Short(s) => {
                    let given = expand(s, toks)?;
                    let of = |l: &u16| match given.iter().find(|g| g.0 == *l) {
                        Some(g) => g.1.clone(),
                        None => props::long(*l).initial.into(),
                    };
                    props::longs_of(s).iter().map(of).collect()
                }
            };
            Some(
                longs
                    .iter()
                    .copied()
                    .zip(all.iter().cycle().cloned())
                    .collect(),
            )
        }
        How::Radius => {
            let all = corners::radii(toks, longs.len())?;
            Some(longs.iter().copied().zip(all).collect())
        }
        How::Corners => {
            let all = corners::read(toks, longs.len() / 2)?;
            Some(longs.iter().copied().zip(all).collect())
        }
        How::BorderImage => {
            let out = whole(
                "<'border-image-source'> || [ <'border-image-slice'> [ [ / <'border-image-width'> [ / <'border-image-outset'> ]? ] | [ / / <'border-image-outset'> ] ]? ] || <'border-image-repeat'>",
                toks,
            )?;
            Some(given(&out))
        }
        How::Position => {
            let out = whole("<bg-position>#", toks)?;
            Some(vec![
                (longs[0], parts(&out, "across")),
                (longs[1], parts(&out, "down")),
            ])
        }
        How::Layers(g) => layers(s, g, toks),
        How::Font => font(longs, toks),
        How::FontVariant => {
            if let [t] = toks {
                if t.t.is_ident("normal") {
                    return Some(vec![]);
                }
                if t.t.is_ident("none") {
                    return Some(vec![(longs[0], "none".into())]);
                }
            }
            // The longhands do not share a word, so each takes its own.
            let mut cur = Cur::new(toks);
            let mut own: Vec<(u16, Vec<String>)> = Vec::new();
            while !cur.done() {
                let mut found = false;
                for &l in longs {
                    let g = grammar::grammar(props::grammar_of(props::long(l).name)?);
                    let from = cur.at;
                    let one = value::close_of(cur.toks, from);
                    let one = if cur.function().is_some() {
                        one + 1
                    } else {
                        from + 1
                    };
                    let mut c = Cur::new(&cur.toks[from..one.min(cur.toks.len())]);
                    let Some(o) = grammar::read(&g, &mut c).filter(|_| c.done()) else {
                        continue;
                    };
                    let t = o.text();
                    if t == "normal" || t == "none" {
                        return None;
                    }
                    match own.iter_mut().find(|o| o.0 == l) {
                        Some(o) => o.1.push(t),
                        None => own.push((l, vec![t])),
                    }
                    cur.at = one;
                    found = true;
                    break;
                }
                if !found {
                    return None;
                }
            }
            own.into_iter()
                .map(|(l, w)| {
                    let text = w.join(" ");
                    let toks = value::tokens(&text);
                    match read_long(l, &toks)? {
                        Val::Text(t) => Some((l, t.to_string())),
                        _ => None,
                    }
                })
                .collect()
        }
        How::FontSynthesis => {
            let none = |l: &u16| (*l, "none".to_string());
            if let [t] = toks {
                if t.t.is_ident("none") {
                    return Some(longs.iter().map(none).collect());
                }
            }
            let out = whole("weight || style || small-caps || position", toks)?;
            let off = ["weight", "style", "small-caps", "position"]
                .iter()
                .zip(longs)
                .filter(|(w, _)| !out.words.iter().any(|x| x == *w));
            Some(off.map(|(_, l)| none(l)).collect())
        }
        How::Flex => {
            if let [t] = toks {
                if t.t.is_ident("none") {
                    let v = ["0", "0", "auto"];
                    return Some(longs.iter().copied().zip(v.map(String::from)).collect());
                }
            }
            let out = whole("[ <'flex-grow'> <'flex-shrink'>? ] || <'flex-basis'>", toks)?;
            let get = |n: &str, or: &str| out.part(n).unwrap_or(or).to_string();
            Some(vec![
                (longs[0], get("flex-grow", "1")),
                (longs[1], get("flex-shrink", "1")),
                // A share of nothing known is as much as the contents need, which
                // `0px` would not be.
                (longs[2], get("flex-basis", "0%")),
            ])
        }
        How::GridLines => {
            let lines: Vec<String> = toks
                .split(|t| t.t == Token::Delim('/'))
                .map(|l| whole("<grid-line>", l).map(|o| grid_line(o.text())))
                .collect::<Option<_>>()?;
            if lines.len() > longs.len() {
                return None;
            }
            // A name that is left out is that of the opposite line.
            let like = |s: &String| {
                let t = value::tokens(s);
                let named = matches!(
                    &t[..],
                    [Tok {
                        t: Token::Ident(_),
                        ..
                    }]
                ) && s != "auto";
                if named {
                    s.clone()
                } else {
                    "auto".into()
                }
            };
            let mut all = lines;
            while all.len() < longs.len() {
                let from = match all.len() {
                    3 => 1,
                    2 => 0,
                    _ => 0,
                };
                let v = like(&all[from]);
                all.push(v);
            }
            Some(longs.iter().copied().zip(all).collect())
        }
        How::GridTemplate => grid_template(toks),
        How::GridLanes => grid_lanes(toks),
        How::Grid => {
            if let Some(t) = grid_template(toks) {
                return Some(t);
            }
            let slash = toks.iter().position(|t| t.t == Token::Delim('/'))?;
            let (rows, cols) = (&toks[..slash], &toks[slash + 1..]);
            let auto = |toks: &[Tok]| -> Option<(bool, Option<String>)> {
                let out = whole("[ auto-flow && dense? ] <'grid-auto-rows'>?", toks)?;
                Some((
                    out.words.iter().any(|w| w == "dense"),
                    out.part("grid-auto-rows").map(String::from),
                ))
            };
            let mut all = Vec::new();
            if let Some((dense, size)) = auto(rows) {
                all.push((id("grid-template-columns"), whole("<tracks>", cols)?.text()));
                all.extend(size.map(|s| (id("grid-auto-rows"), s)));
                all.push((
                    id("grid-auto-flow"),
                    if dense { "dense" } else { "row" }.into(),
                ));
            } else {
                let (dense, size) = auto(cols)?;
                all.push((id("grid-template-rows"), whole("<tracks>", rows)?.text()));
                all.extend(size.map(|s| (id("grid-auto-columns"), s)));
                all.push((
                    id("grid-auto-flow"),
                    if dense { "column dense" } else { "column" }.into(),
                ));
            }
            Some(all)
        }
        How::ListStyle => {
            let none = toks.iter().filter(|t| t.t.is_ident("none")).count();
            let rest: Vec<Tok> = toks
                .iter()
                .filter(|t| !t.t.is_ident("none"))
                .cloned()
                .collect();
            let mut all = if rest.is_empty() {
                Vec::new()
            } else {
                given(&whole(
                    "<'list-style-position'> || <'list-style-image'> || <'list-style-type'>",
                    &rest,
                )?)
            };
            let has = |all: &Given, l: u16| all.iter().any(|a| a.0 == l);
            let open = usize::from(!has(&all, longs[1])) + usize::from(!has(&all, longs[2]));
            if none > open {
                return None;
            }
            if none > 0 && !has(&all, longs[2]) {
                all.push((longs[2], "none".into()));
            }
            Some(all)
        }
        How::WhiteSpace => {
            let whole_word = match toks {
                [t] => WHITE_SPACE.iter().find(|w| t.t.is_ident(w.0)),
                _ => None,
            };
            if let Some((_, c, w)) = whole_word {
                return Some(vec![(longs[0], (*c).into()), (longs[1], (*w).into())]);
            }
            let g = "<'white-space-collapse'> || <'text-wrap-mode'> || <'white-space-trim'>";
            let out = whole(g, toks)?;
            Some(given(&out))
        }
        How::Clamp(is_old) => clamp(is_old, longs, toks),
        // Only the words that every property takes.
        How::All => None,
    }
}
/// How many lines are shown: so many, as many as there is room for, or both.
fn clamp(is_old: bool, longs: &[u16], toks: &[Tok]) -> Option<Given> {
    let three = |most: &str, mark: &str, how: &str| -> Given {
        let all = [most, mark, how].map(String::from);
        longs.iter().copied().zip(all).collect()
    };
    if matches!(toks, [t] if t.t.is_ident("none")) {
        return Some(three("auto", "no-ellipsis", "normal"));
    }
    if is_old {
        let said = whole("<integer1>", toks)?;
        return Some(three(said.words.first()?, "ellipsis", "-webkit-legacy"));
    }
    let g = "<integer1> || auto || [ no-ellipsis | ellipsis | <string> ] || -webkit-legacy";
    let said = whole(g, toks)?;
    let (mut count, mut fits, mut mark, mut how) = (None, false, None, "collapse");
    for w in &said.words {
        match w.as_str() {
            "auto" => fits = true,
            "-webkit-legacy" => how = "-webkit-legacy",
            w if w.ends_with("ellipsis") || w.starts_with(['"', '\'']) => mark = Some(w),
            w => count = Some(w),
        }
    }
    let most = match (count, fits) {
        (Some(n), true) => format!("{n} auto"),
        (Some(n), false) => n.to_string(),
        (None, true) => "auto".into(),
        (None, false) if mark.is_some() => "auto".into(),
        _ => return None,
    };
    Some(three(&most, mark.unwrap_or("ellipsis"), how))
}
/// The other way round. Empty where the property has no words for it.
fn clamp_text(is_old: bool, [most, mark, how]: [&str; 3]) -> String {
    if (most, mark, how) == ("auto", "no-ellipsis", "normal") {
        return "none".into();
    }
    if is_old {
        let is_plain = mark == "ellipsis" && how == "-webkit-legacy" && !most.contains("auto");
        return if is_plain { most.into() } else { String::new() };
    }
    let is_legacy = how == "-webkit-legacy";
    if !is_legacy && how != "collapse" {
        return String::new();
    }
    let mut out = Vec::new();
    if !(is_legacy && most == "auto" && mark != "ellipsis") {
        out.push(most);
    }
    if mark != "ellipsis" {
        out.push(mark);
    }
    if is_legacy {
        out.push(how);
    }
    out.join(" ")
}
/// How wide columns are and how many there are, in any order: `auto` may be
/// meant for either. How high they are comes after a slash.
fn columns(longs: &[u16], toks: &[Tok]) -> Option<Vec<(u16, String)>> {
    let slash = toks.iter().position(|t| t.t == Token::Delim('/'));
    let said = whole(
        "[ auto | <length+> | <integer1> ]{1,2}",
        &toks[..slash.unwrap_or(toks.len())],
    )?;
    let mut all = Vec::new();
    for w in said.words.iter().filter(|w| *w != "auto") {
        let is_count = whole("<integer1>", &value::tokens(w)).is_some();
        let long = longs[usize::from(is_count)];
        if all.iter().any(|(l, _)| *l == long) {
            return None;
        }
        all.push((long, w.clone()));
    }
    if all.is_empty() {
        all.push((longs[0], "auto".into()));
    }
    if let Some(i) = slash {
        let high = whole("auto | <length+>", &toks[i + 1..])?;
        all.push((longs[2], high.words.first()?.clone()));
    }
    Some(all)
}
const WHITE_SPACE: &[(&str, &str, &str)] = &[
    ("normal", "collapse", "wrap"),
    ("nowrap", "collapse", "nowrap"),
    ("pre", "preserve", "nowrap"),
    ("pre-wrap", "preserve", "wrap"),
    ("pre-line", "preserve-breaks", "wrap"),
];
use props::id;

/// All parts that have one name, as a list.
fn parts(out: &Out, name: &str) -> String {
    let all: Vec<&str> = out
        .parts
        .iter()
        .filter(|p| p.0 == name)
        .map(|p| p.1.as_str())
        .collect();
    all.join(", ")
}
/// The lines in gaps, each with its width, style and color.
fn rules(longs: &[u16], toks: &[Tok]) -> Option<Given> {
    const ONE: &str = "<line-width> || <line-style> || <color>";
    const MOST: usize = 10_000;
    let mut out = [String::new(), String::new(), String::new()];
    let mut has_auto = false;
    let mut cur = Cur::new(toks);
    let one = |cur: &mut Cur, out: &mut [String; 3], from: &str| -> Option<()> {
        let said = grammar::read(&grammar::grammar(ONE), cur)?.words;
        let mut said = said.into_iter().peekable();
        let kinds = ["<line-width>", "<line-style>", "<color>"];
        // The words come in the order of the grammar or in any other one.
        let mut all = ["medium", "none", "currentcolor"].map(String::from);
        for t in said.by_ref() {
            let own = value::tokens(&t);
            let i = kinds.iter().position(|g| whole(g, &own).is_some())?;
            all[i] = t;
        }
        for (out, t) in out.iter_mut().zip(all) {
            out.push_str(from);
            out.push_str(&t);
        }
        Some(())
    };
    for n in 0..MOST {
        let from = if n == 0 { "" } else { ", " };
        if cur.function().is_none_or(|f| f != "repeat") {
            one(&mut cur, &mut out, from)?;
        } else {
            let mut inner = cur.enter()?;
            let count = match inner.take_word("auto") {
                true if has_auto => return None,
                true => {
                    has_auto = true;
                    "auto".to_string()
                }
                false => grammar::read(&grammar::grammar("<integer1>"), &mut inner)?.text(),
            };
            for out in &mut out {
                out.push_str(from);
                out.push_str("repeat(");
                out.push_str(&count);
            }
            if inner.done() {
                return None;
            }
            while !inner.done() {
                inner.take(&Token::Comma).then_some(())?;
                one(&mut inner, &mut out, ", ")?;
            }
            for out in &mut out {
                out.push(')');
            }
        }
        if cur.done() {
            return Some(longs.iter().copied().zip(out).collect());
        }
        cur.take(&Token::Comma).then_some(())?;
    }
    None
}
/// What each of so many gaps gets of a list of lines. A part that is said again
/// for as many as there are takes what the others leave; without one the list
/// begins anew.
pub fn for_gaps(list: &str, gaps: usize) -> Vec<&str> {
    let (mut all, mut again): (Vec<&str>, Option<(usize, Vec<&str>)>) = (Vec::new(), None);
    for part in commas(list) {
        let inner = part
            .strip_prefix("repeat(")
            .and_then(|p| p.strip_suffix(')'));
        let Some((n, rest)) = inner.and_then(|p| p.split_once(',')) else {
            all.push(part);
            continue;
        };
        let rest = commas(rest);
        match n.trim().parse::<usize>() {
            // More than there are gaps are never seen.
            Ok(n) => {
                let most = gaps.saturating_sub(all.len()).max(1);
                all.extend(
                    rest.iter()
                        .cycle()
                        .take(n.saturating_mul(rest.len()).min(most)),
                );
            }
            Err(_) => again = Some((all.len(), rest)),
        }
    }
    let (at, fill) = again.unwrap_or((all.len(), all.clone()));
    let after = all.split_off(at.min(all.len()));
    let left = gaps.saturating_sub(all.len() + after.len());
    all.extend(fill.iter().cycle().take(left));
    all.extend(after);
    all.truncate(gaps);
    all
}
/// Several lists of lines as one, empty when they do not have the same parts.
fn put_rules(v: &[&str]) -> Option<String> {
    let lists: Vec<Vec<&str>> = v.iter().map(|x| commas(x)).collect();
    let count = lists.first()?.len();
    if lists.iter().any(|l| l.len() != count) {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..count {
        let inner = |l: &Vec<&'_ str>| -> Option<(String, String)> {
            let (n, rest) = l[i]
                .strip_prefix("repeat(")?
                .strip_suffix(')')?
                .split_once(',')?;
            Some((n.into(), rest.trim().into()))
        };
        let all: Vec<Option<(String, String)>> = lists.iter().map(inner).collect();
        let [a, b, c] = &all[..] else { return None };
        out.push(match (a, b, c) {
            (Some(a), Some(b), Some(c)) if a.0 == b.0 && b.0 == c.0 => {
                format!("repeat({}, {})", a.0, put_rules(&[&a.1, &b.1, &c.1])?)
            }
            (None, None, None) => line([lists[0][i], lists[1][i], lists[2][i]]),
            _ => return None,
        });
    }
    Some(out.join(", "))
}
/// Counters written with symbols, which are `symbolic` where nothing else is
/// said. What stands in a string is left alone.
fn without_the_usual(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut is_string, mut is_escaped) = (false, false);
    for (i, c) in text.char_indices() {
        out.push(c);
        match c {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '"' => is_string = !is_string,
            ' ' if !is_string && text[..i].ends_with("symbols(symbolic") => {
                out.truncate(out.len() - "symbolic ".len());
            }
            _ => {}
        }
    }
    out
}
/// Lists with one entry for every layer.
/// Whether the shorthand for animations sets this back without a way to say it.
fn is_reset_only(n: &str) -> bool {
    n.starts_with("animation-range") || n == "animation-timeline"
}
fn layers(s: u16, g: &'static str, toks: &[Tok]) -> Option<Given> {
    let longs = props::longs_of(s);
    let name = props::short(s).name;
    let mut slices = Vec::new();
    let mut from = 0;
    let mut depth = 0;
    for (i, t) in toks.iter().enumerate() {
        match &t.t {
            Token::Close(_) => depth -= 1,
            Token::Comma if depth == 0 => {
                slices.push(&toks[from..i]);
                from = i + 1;
            }
            t if t.closer().is_some() => depth += 1,
            _ => {}
        }
    }
    slices.push(&toks[from..]);
    let mut all: Vec<(u16, Vec<String>)> = longs.iter().map(|l| (*l, vec![])).collect();
    let count = slices.len();
    for (i, slice) in slices.into_iter().enumerate() {
        let out = whole(g, slice)?;
        let color = out.part("background-color");
        if color.is_some() && i + 1 < count {
            return None;
        }
        if name == "transition"
            && count > 1
            && out.part("transition-layer-property") == Some("none")
        {
            return None;
        }
        for (l, vals) in &mut all {
            let long = props::long(*l);
            let part = match long.name {
                "background-position-x" => out.part("across"),
                "background-position-y" => out.part("down"),
                "transition-property" => out.part("transition-layer-property"),
                // One box says both, two say one each.
                "background-clip" | "mask-clip" => {
                    out.part(long.name).or(out.part(if name == "mask" {
                        "mask-origin"
                    } else {
                        "background-origin"
                    }))
                }
                // What is painted on the border begins there, too.
                "background-origin" if out.part(long.name).is_none() => out
                    .part("background-clip")
                    .filter(|t| t.contains("border-area"))
                    .map(|_| "border-box"),
                n => out.part(n),
            };
            if long.name == "background-color" && i + 1 < count {
                continue;
            }
            vals.push(tidy(*l, part.unwrap_or(long.initial).into()));
        }
    }
    let text = |(l, v): (u16, Vec<String>)| match is_reset_only(props::long(l).name) {
        true => (l, props::long(l).initial.into()),
        false => (l, v.join(", ")),
    };
    Some(all.into_iter().map(text).collect())
}

/// Whether a word names a part of the way, and is none of the lengths.
fn range_name(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_alphabetic()) && !w.contains('(')
}
/// Where animations begin and end on their timelines. A part of the way that is
/// named for the beginning alone is meant for the end as well.
fn ranges(longs: &[u16], toks: &[Tok]) -> Option<Given> {
    let mut all = [Vec::new(), Vec::new()];
    let one = grammar::grammar("<range>");
    let mut cur = Cur::new(toks);
    loop {
        let start = grammar::read(&one, &mut cur)?.text();
        let end = grammar::read(&one, &mut cur).map(|o| o.text());
        let named = words(&start).into_iter().next().unwrap_or_default();
        let end = end.unwrap_or(if range_name(&named) {
            named
        } else {
            "normal".into()
        });
        all[0].push(tidy(longs[0], start));
        all[1].push(tidy(longs[1], end));
        if !cur.take(&Token::Comma) {
            break;
        }
    }
    let lists = longs.iter().zip(all).map(|(l, v)| (*l, v.join(", ")));
    cur.done().then(|| lists.collect())
}
fn font(longs: &[u16], toks: &[Tok]) -> Option<Given> {
    let system = [
        "caption",
        "icon",
        "menu",
        "message-box",
        "small-caption",
        "status-bar",
    ];
    if let [t] = toks {
        if system.iter().any(|s| t.t.is_ident(s)) {
            return Some(vec![
                (id("font-size"), "16px".into()),
                (id("font-family"), "system-ui".into()),
            ]);
        }
    }
    let mut cur = Cur::new(toks);
    let mut all: Given = Vec::new();
    let first = [
        ("font-style", "normal | italic | oblique <slant>?"),
        ("font-variant-caps", "normal | small-caps"),
        ("font-weight", "normal | bold | bolder | lighter | <weight>"),
        (
            "font-stretch",
            "normal | ultra-condensed | extra-condensed | condensed | semi-condensed | semi-expanded | expanded | extra-expanded | ultra-expanded",
        ),
    ];
    let mut normals = 0;
    'words: while all.len() + normals < 4 {
        if cur.take_word("normal") {
            normals += 1;
            continue;
        }
        for (name, g) in first {
            let mut c = cur;
            let Some(o) = grammar::read(&grammar::grammar(g), &mut c) else {
                continue;
            };
            // A number with a unit behind it is the size, not the weight.
            if all.iter().any(|a| a.0 == id(name)) {
                return None;
            }
            all.push((id(name), tidy(id(name), o.text())));
            cur = c;
            continue 'words;
        }
        break;
    }
    let size = grammar::grammar(props::grammar_of("font-size")?);
    all.push((id("font-size"), grammar::read(&size, &mut cur)?.text()));
    if cur.take(&Token::Delim('/')) {
        let g = grammar::grammar(props::grammar_of("line-height")?);
        all.push((id("line-height"), grammar::read(&g, &mut cur)?.text()));
    }
    let g = grammar::grammar(props::grammar_of("font-family")?);
    all.push((id("font-family"), grammar::read(&g, &mut cur)?.text()));
    debug_assert!(all.iter().all(|a| longs.contains(&a.0)));
    cur.done().then_some(all)
}

fn grid_template(toks: &[Tok]) -> Option<Given> {
    if let [t] = toks {
        if t.t.is_ident("none") {
            return Some(vec![]);
        }
    }
    if let Some(o) = whole("<'grid-template-rows'> / <'grid-template-columns'>", toks) {
        return Some(vec![
            (
                id("grid-template-rows"),
                o.part("grid-template-rows")?.into(),
            ),
            (
                id("grid-template-columns"),
                o.part("grid-template-columns")?.into(),
            ),
        ]);
    }
    // Rows drawn as strings, each with its height behind it.
    let slash = toks.iter().position(|t| t.t == Token::Delim('/'));
    let rows = &toks[..slash.unwrap_or(toks.len())];
    let mut cur = Cur::new(rows);
    let (mut areas, mut heights): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let names = grammar::grammar("<line-names>");
    let size = grammar::grammar("<track-size>");
    while !cur.done() {
        let mut c = cur;
        let before = grammar::read(&names, &mut c);
        if before.is_some() {
            cur = c;
        }
        // Names at the end of one row and the start of the next are one.
        let before = before.map(|o| o.text()).unwrap_or_default();
        match heights.last_mut() {
            _ if before.is_empty() => {}
            Some(h) if h.starts_with('[') => {
                *h = format!("{} {}", h.trim_end_matches(']'), &before[1..]);
            }
            _ => heights.push(before),
        }
        let Some(Token::Str(_)) = cur.peek() else {
            return None;
        };
        let one = &cur.toks[cur.at..=cur.at];
        areas.push(whole("<strings>", one)?.text());
        cur.at += 1;
        let mut c = cur;
        match grammar::read(&size, &mut c) {
            Some(o) => {
                cur = c;
                heights.push(o.text());
            }
            None => heights.push("auto".into()),
        }
        let mut c = cur;
        if let Some(o) = grammar::read(&names, &mut c) {
            cur = c;
            heights.extend(Some(o.text()).filter(|t| !t.is_empty()));
        }
    }
    let areas = areas.join(" ");
    whole("<strings>", &value::tokens(&areas))?;
    let columns = match slash {
        Some(i) => {
            let o = whole("<track-list>", &toks[i + 1..])?.text();
            (!o.contains("repeat(")).then_some(o)?
        }
        None => "none".into(),
    };
    Some(vec![
        (id("grid-template-areas"), areas),
        (id("grid-template-rows"), heights.join(" ")),
        (id("grid-template-columns"), columns),
    ])
}

/// `grid-lanes`: tracks and names for them, which are those of the rows or of
/// the columns by the way the lanes go. That is one string whichever way it is.
fn grid_lanes(toks: &[Tok]) -> Option<Given> {
    let o = whole(
        "<'grid-template-columns'> || <'grid-template-areas'> || <'grid-lanes-direction'>",
        toks,
    )?;
    let way = o.part("grid-lanes-direction").unwrap_or("column");
    let tracks = o.part("grid-template-columns").unwrap_or("none");
    let is_rows = way.starts_with("row");
    let areas = match o.part("grid-template-areas") {
        None => "none".into(),
        Some("none") => return None,
        Some(t) => {
            let all = words(t);
            let [one] = &all[..] else { return None };
            match is_rows {
                true => {
                    let cells = one.trim_matches('"').split(' ');
                    let rows: Vec<String> = cells.map(|c| format!("\"{c}\"")).collect();
                    whole("<strings>", &value::tokens(&rows.join(" ")))?.text()
                }
                false => one.clone(),
            }
        }
    };
    let (columns, rows) = match is_rows {
        true => ("none", tracks),
        false => (tracks, "none"),
    };
    Some(vec![
        (id("grid-template-columns"), columns.into()),
        (id("grid-template-rows"), rows.into()),
        (id("grid-template-areas"), areas),
        (id("grid-lanes-direction"), way.into()),
    ])
}

/// The value of a shorthand from those of its longhands, empty when it
/// cannot say them.
pub fn put_together(s: u16, vals: &[&Val]) -> String {
    if vals.is_empty() {
        return String::new();
    }
    if let Val::Pending(from, text) = vals[0] {
        let same = *from == s && vals.iter().all(|v| *v == vals[0]);
        return if same {
            text.to_string()
        } else {
            String::new()
        };
    }
    if let Some(w) = vals[0].wide() {
        return if vals.iter().all(|v| v.wide() == Some(w)) {
            w.into()
        } else {
            String::new()
        };
    }
    let mut v: Vec<&str> = Vec::with_capacity(vals.len());
    for x in vals {
        match x {
            Val::Text(t) if x.wide().is_none() => v.push(t),
            _ => return String::new(),
        }
    }
    let longs = props::longs_of(s);
    let start = |i: usize| props::long(longs[i]).initial;
    let owned = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    match props::short(s).how {
        How::Sides => sides(&owned(&v)),
        How::Pair | How::Place(_) => {
            if v[0] == v[1] {
                v[0].into()
            } else {
                v.join(" ")
            }
        }
        How::By(_) => match props::short(s).name {
            // It has always said both.
            "text-emphasis" if v[1] != start(1) => v.join(" "),
            "marker" if v.iter().any(|x| *x != v[0]) => String::new(),
            "marker" => v[0].into(),
            "container" => match v[1] {
                "normal" => v[0].into(),
                t => format!("{} / {t}", v[0]),
            },
            "offset" => {
                let turn = match v[3].strip_prefix("auto ").and_then(value::single) {
                    Some((0.0, _)) => start(3),
                    _ => v[3],
                };
                let v = [v[0], v[1], v[2], turn, v[4]];
                let moves = v[2] != start(2) || v[3] != start(3);
                // Without a path nothing could be said of what follows it.
                let is_said = |i: usize| match i {
                    1 => v[1] != start(1) || moves,
                    i => v[i] != start(i),
                };
                let mut out: Vec<&str> = (0..4).filter(|i| is_said(*i)).map(|i| v[i]).collect();
                if out.is_empty() {
                    out.push(match v[4] == start(4) {
                        true => v[0],
                        false => v[1],
                    });
                }
                let out = out.join(" ");
                if v[4] == start(4) {
                    out
                } else {
                    format!("{out} / {}", v[4])
                }
            }
            "position-try" if v[0] == start(0) => v[1].into(),
            "position-try" => v.join(" "),
            "animation-range" => {
                let (starts, ends) = (commas(v[0]), commas(v[1]));
                if starts.len() != ends.len() {
                    return String::new();
                }
                let one = |(a, b): (&&str, &&str)| {
                    let named = a.split(' ').next().unwrap_or(a);
                    let is_named = range_name(named) && named != "normal";
                    let goes_without = match is_named {
                        true => *b == named,
                        false => matches!(*b, "normal" | "100%"),
                    };
                    match goes_without {
                        true => a.to_string(),
                        false => format!("{a} {b}"),
                    }
                };
                let all: Vec<String> = starts.iter().zip(&ends).map(one).collect();
                all.join(", ")
            }
            "vertical-align" if (0..3).all(|i| v[i] == start(i)) => "baseline".into(),
            "text-box" => match (v[0], v[1]) {
                ("none", "auto") => "normal".into(),
                (trim, "auto") => trim.into(),
                ("trim-both", edge) => edge.into(),
                (trim, edge) => format!("{trim} {edge}"),
            },
            // This sets it back and has no way to say anything else.
            "columns" if v[3] != start(3) => String::new(),
            "columns" => {
                let said = v[..2].iter().filter(|x| **x != "auto");
                let mut out = said.copied().collect::<Vec<_>>().join(" ");
                if out.is_empty() {
                    out.push_str("auto");
                }
                match v[2] {
                    "auto" => out,
                    high => format!("{out} / {high}"),
                }
            }
            _ => {
                let said: Vec<&str> = (0..v.len())
                    .filter(|i| v[*i] != start(*i))
                    .map(|i| v[i])
                    .collect();
                if said.is_empty() {
                    v[0].into()
                } else {
                    said.join(" ")
                }
            }
        },
        How::Border => {
            let same = |r: std::ops::Range<usize>| v[r.clone()].iter().all(|x| *x == v[r.start]);
            if !same(0..4) || !same(4..8) || !same(8..12) || (12..17).any(|i| v[i] != start(i)) {
                return String::new();
            }
            line([v[0], v[4], v[8]])
        }
        How::BorderPair => {
            if v[0] != v[1] || v[2] != v[3] || v[4] != v[5] {
                return String::new();
            }
            line([v[0], v[2], v[4]])
        }
        How::Line => line([v[0], v[1], v[2]]),
        How::Rules => put_rules(&v).unwrap_or_default(),
        How::Insets => match v.iter().all(|x| *x == v[0]) {
            true => v[0].into(),
            false => format!("{} {} / {} {}", v[0], v[1], v[2], v[3]),
        },
        How::Both(one) => {
            let half = v.len() / 2;
            match props::find(one) {
                _ if v[..half] != v[half..] => String::new(),
                Some(Prop::Short(s)) => put_together(s, &vals[..half]),
                _ => v[0].into(),
            }
        }
        How::Radius => corners::put_radii(&v),
        How::Corners => corners::put(&v),
        How::BorderImage => {
            let mut out = Vec::new();
            if v[0] != start(0) {
                out.push(v[0].to_string());
            }
            let (w, o) = (v[2] != start(2), v[3] != start(3));
            if v[1] != start(1) || w || o {
                let mut t = v[1].to_string();
                if w || o {
                    t += " /";
                }
                if w {
                    t = format!("{t} {}", v[2]);
                }
                if o {
                    t += &format!(" / {}", v[3]);
                }
                out.push(t);
            }
            if v[4] != start(4) {
                out.push(v[4].into());
            }
            if out.is_empty() {
                "none".into()
            } else {
                out.join(" ")
            }
        }
        How::Position => {
            let (x, y) = (commas(v[0]), commas(v[1]));
            if x.len() != y.len() {
                return String::new();
            }
            let all: Vec<String> = x.iter().zip(&y).map(|(x, y)| place(x, y)).collect();
            all.join(", ")
        }
        How::Layers(_) => put_layers(s, longs, &v),
        How::Font => put_font(longs, &v),
        How::FontVariant => {
            let others: Vec<&str> = v[1..].iter().filter(|x| **x != "normal").copied().collect();
            match v[0] {
                "none" if others.is_empty() => "none".into(),
                "none" => String::new(),
                "normal" if others.is_empty() => "normal".into(),
                "normal" => others.join(" "),
                l => {
                    let mut all = vec![l];
                    all.extend(others);
                    all.join(" ")
                }
            }
        }
        How::FontSynthesis => {
            let on: Vec<&str> = ["weight", "style", "small-caps", "position"]
                .into_iter()
                .zip(&v)
                .filter(|(_, v)| **v == "auto")
                .map(|x| x.0)
                .collect();
            if v[1] == "oblique-only" {
                String::new()
            } else if on.is_empty() {
                "none".into()
            } else {
                on.join(" ")
            }
        }
        How::Flex => v.join(" "),
        How::GridLines => {
            let named = |s: &str| {
                s != "auto"
                    && matches!(
                        &value::tokens(s)[..],
                        [Tok {
                            t: Token::Ident(_),
                            ..
                        }]
                    )
            };
            let implied = |of: &str, x: &str| if named(of) { x == of } else { x == "auto" };
            let mut n = v.len();
            if n == 4 && implied(v[1], v[3]) {
                n = 3;
            }
            if n == 3 && implied(v[0], v[2]) {
                n = 2;
            }
            if n == 2 && implied(v[0], v[1]) {
                n = 1;
            }
            v[..n].join(" / ")
        }
        How::GridTemplate => put_grid_template(&v),
        How::GridLanes => put_grid_lanes(&v),
        How::Grid => {
            let auto = v[3] == start(3) && v[4] == start(4) && v[5] == start(5);
            if auto {
                return put_grid_template(&v[..3]);
            }
            if v[2] != "none" {
                return String::new();
            }
            let flow = |size: &str| {
                let mut out = String::from("auto-flow");
                if v[5].contains("dense") {
                    out += " dense";
                }
                if size != "auto" {
                    out += &format!(" {size}");
                }
                out
            };
            if v[5].starts_with("column") {
                if v[3] != "auto" || v[1] != "none" {
                    return String::new();
                }
                format!("{} / {}", v[0], flow(v[4]))
            } else {
                if v[4] != "auto" || v[0] != "none" {
                    return String::new();
                }
                format!("{} / {}", flow(v[3]), v[1])
            }
        }
        How::ListStyle => {
            let mut out: Vec<&str> = Vec::new();
            if v[0] != "outside" {
                out.push(v[0]);
            }
            if v[1] != "none" {
                out.push(v[1]);
            }
            if v[2] != "disc" {
                out.push(v[2]);
            }
            if out.is_empty() {
                "outside".into()
            } else {
                out.join(" ")
            }
        }
        How::WhiteSpace => {
            let word = WHITE_SPACE.iter().find(|w| w.1 == v[0] && w.2 == v[1]);
            match word.filter(|_| v[2] == "none") {
                Some(w) => w.0.into(),
                None => {
                    let said = (0..3).filter(|i| v[*i] != start(*i)).map(|i| v[i]);
                    said.collect::<Vec<_>>().join(" ")
                }
            }
        }
        How::Clamp(is_old) => clamp_text(is_old, [v[0], v[1], v[2]]),
        How::All => String::new(),
    }
}
fn line(v: [&str; 3]) -> String {
    let start = ["medium", "none", "currentcolor"];
    let said: Vec<&str> = (0..3)
        .filter(|i| v[*i] != start[*i])
        .map(|i| v[i])
        .collect();
    if said.is_empty() {
        "medium".into()
    } else {
        said.join(" ")
    }
}
/// A place from its two parts. If one says from which side, so must the
/// other.
fn place(x: &str, y: &str) -> String {
    let four = |s: &str, side: &str| {
        let words_alone = ["left", "right", "top", "bottom", "center"];
        match words(s).len() == 2 || words_alone.contains(&s) {
            true => s.to_string(),
            false => format!("{side} {s}"),
        }
    };
    if words(x).len() == 2 || words(y).len() == 2 {
        return format!("{} {}", four(x, "left"), four(y, "top"));
    }
    format!("{x} {y}")
}
fn put_layers(s: u16, longs: &[u16], v: &[&str]) -> String {
    let name = props::short(s).name;
    let lists: Vec<Vec<&str>> = v.iter().map(|x| commas(x)).collect();
    let count = lists[0].len();
    let at = |i: usize| props::long(longs[i]).name;
    let long = |n: &str| (0..longs.len()).find(|i| at(*i) == n);
    let mut out = Vec::new();
    for (i, l) in lists.iter().enumerate() {
        let alone = at(i) == "background-color" || is_reset_only(at(i));
        if !alone && l.len() != count {
            return String::new();
        }
        if is_reset_only(at(i)) && v[i] != props::long(longs[i]).initial {
            return String::new();
        }
    }
    for k in 0..count {
        let get = |n: &str| long(n).map_or("", |i| lists[i].get(k).unwrap_or(&lists[i][0]));
        let start = |n: &str| long(n).map_or("", |i| props::long(longs[i]).initial);
        // No length and none said come to the same.
        let is_none = |n: &str| n == "animation-duration" && get(n) == "0s";
        let said = |n: &str| get(n) != start(n) && !is_none(n);
        let mut w: Vec<String> = Vec::new();
        match name {
            "background" | "mask" => {
                let p = |s: &str| format!("{name}-{s}");
                if said(&p("image")) {
                    w.push(get(&p("image")).into());
                }
                let (pos, moved) = if name == "mask" {
                    (get("mask-position").to_string(), said("mask-position"))
                } else {
                    let (x, y) = ("background-position-x", "background-position-y");
                    (place(get(x), get(y)), said(x) || said(y))
                };
                if moved || said(&p("size")) {
                    w.push(pos);
                    if said(&p("size")) {
                        w.push(format!("/ {}", get(&p("size"))));
                    }
                }
                if said(&p("repeat")) {
                    w.push(get(&p("repeat")).into());
                }
                if name == "background" && said("background-attachment") {
                    w.push(get("background-attachment").into());
                }
                let (origin, clip) = (get(&p("origin")), get(&p("clip")));
                let is_free = clip == "no-clip" && !said(&p("origin"));
                if is_free || clip.contains("border-area") && origin == "border-box" {
                    // The first of them is no box, so it says nothing of the
                    // other, and what is painted on the border begins there.
                    w.push(clip.into());
                } else if said(&p("origin")) || said(&p("clip")) {
                    w.push(origin.into());
                    if clip != origin {
                        w.push(clip.into());
                    }
                }
                if name == "mask" {
                    for n in ["mask-composite", "mask-mode"] {
                        if said(n) {
                            w.push(get(n).into());
                        }
                    }
                } else if k + 1 == count {
                    let c = v[v.len() - 1];
                    if c != "transparent" {
                        w.push(c.into());
                    }
                }
                if w.is_empty() {
                    w.push("none".into());
                }
            }
            "scroll-timeline" | "view-timeline" => {
                for i in 0..longs.len() {
                    if i == 0 || said(at(i)) {
                        w.push(get(at(i)).into());
                    }
                }
            }
            _ => {
                let (length, delay) = (format!("{name}-duration"), format!("{name}-delay"));
                for (i, _) in longs.iter().enumerate() {
                    let n = at(i);
                    if is_reset_only(n) {
                        continue;
                    }
                    // Of two times the first is the length. And a name that
                    // is a word of another property is only read as one if
                    // that has been said.
                    let is_word = || {
                        name == "animation" && n != "animation-name" && {
                            let word = get("animation-name");
                            word != "none"
                                && grammar::parse(props::long(longs[i]).grammar, word).is_some()
                        }
                    };
                    if said(n) || (n == length && said(&delay)) || is_word() {
                        w.push(get(n).into());
                    }
                }
                if w.is_empty() {
                    w.push(match name {
                        "transition" => "all".into(),
                        _ => "none".to_string(),
                    });
                }
            }
        }
        out.push(w.join(" "));
    }
    out.join(", ")
}
fn put_font(longs: &[u16], v: &[&str]) -> String {
    let get = |n: &str| {
        let i = longs.iter().position(|l| *l == id(n));
        i.map_or("", |i| v[i])
    };
    let widths = [
        ("50%", "ultra-condensed"),
        ("62.5%", "extra-condensed"),
        ("75%", "condensed"),
        ("87.5%", "semi-condensed"),
        ("100%", "normal"),
        ("112.5%", "semi-expanded"),
        ("125%", "expanded"),
        ("150%", "extra-expanded"),
        ("200%", "ultra-expanded"),
    ];
    for l in longs {
        let l = props::long(*l);
        let said = get(l.name) != l.initial;
        let may = matches!(
            l.name,
            "font-style"
                | "font-variant-caps"
                | "font-weight"
                | "font-stretch"
                | "font-size"
                | "line-height"
                | "font-family"
        );
        if said && !may {
            return String::new();
        }
    }
    let mut out = Vec::new();
    for n in [
        "font-style",
        "font-variant-caps",
        "font-weight",
        "font-stretch",
    ] {
        let mut x = get(n);
        if x == "normal" || (n == "font-weight" && x == "400") {
            continue;
        }
        if n == "font-variant-caps" && x != "small-caps" {
            return String::new();
        }
        if n == "font-stretch" {
            x = x
                .strip_prefix("calc(")
                .and_then(|x| x.strip_suffix(')'))
                .unwrap_or(x);
            if let Some(w) = widths.iter().find(|w| w.0 == x) {
                x = w.1;
            }
            if x.contains('%') {
                return String::new();
            }
            if x == "normal" {
                continue;
            }
        }
        out.push(x.to_string());
    }
    out.push(get("font-size").into());
    if get("line-height") != "normal" {
        out.push(format!("/ {}", get("line-height")));
    }
    out.push(get("font-family").into());
    out.join(" ")
}
/// Columns, rows, areas and the way the lanes go. Tracks the other way are not
/// used in lanes, so there is nothing to say of them.
fn put_grid_lanes(v: &[&str]) -> String {
    let &[columns, rows, areas, way] = v else {
        return String::new();
    };
    let is_rows = way.starts_with("row");
    let mut out: Vec<String> = Vec::new();
    if areas != "none" {
        let all = words(areas);
        match (is_rows, &all[..]) {
            (false, [one]) => out.push(one.clone()),
            (true, all) if all.iter().all(|a| !a.contains(' ')) => {
                let cells: Vec<&str> = all.iter().map(|a| a.trim_matches('"')).collect();
                out.push(format!("\"{}\"", cells.join(" ")));
            }
            _ => return String::new(),
        }
    }
    let tracks = if is_rows { rows } else { columns };
    if tracks != "none" {
        out.push(tracks.into());
    }
    out.push(way.into());
    out.join(" ")
}
fn put_grid_template(v: &[&str]) -> String {
    if v[2] == "none" {
        return match (v[0], v[1]) {
            ("none", "none") => "none".into(),
            (r, c) => format!("{r} / {c}"),
        };
    }
    let mut out = Vec::new();
    let mut rows = words(v[0]).into_iter().peekable();
    for area in words(v[2]) {
        if rows.peek().is_some_and(|r| r.starts_with('[')) {
            out.extend(rows.next());
        }
        out.push(area);
        match rows.next() {
            Some(r) if r.starts_with("repeat(") || r == "none" => return String::new(),
            Some(r) if r != "auto" => out.push(r),
            Some(_) => {}
            None => return String::new(),
        }
    }
    match rows.next() {
        Some(r) if r.starts_with('[') && rows.peek().is_none() => out.push(r),
        Some(_) => return String::new(),
        None => {}
    }
    if v[1] != "none" {
        if v[1].contains("repeat(") {
            return String::new();
        }
        out.push(format!("/ {}", v[1]));
    }
    out.join(" ")
}

// ---- Blocks ----

/// What a block may hold.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Holds {
    #[default]
    Properties,
    /// Properties in a page from before the standards, where some lengths do
    /// without a unit and some colours without their `#`.
    OldProperties,
    /// Properties but those about animation, and nothing important.
    Keyframe,
    /// Of `@page`: the margins, and the size of the sheet.
    Page,
    /// Of `@position-try`: where a box is and how large.
    Place,
    /// Of `@function`: what it comes to, and what it keeps to itself.
    Function,
    /// The descriptors of another rule, by name and grammar.
    Descriptors(&'static [(&'static str, &'static str)]),
}
const PAGE: &[(&str, &str)] = &[
    ("size", "<length+>{1,2} | auto | [ [ a5 | a4 | a3 | b5 | b4 | jis-b5 | jis-b4 | letter | legal | ledger ] || [ portrait | landscape ] ]"),
    ("page-orientation", "upright | rotate-left | rotate-right"),
    ("marks", "none | [ crop || cross ]"),
    ("bleed", "auto | <length>"),
];
#[derive(Clone, Default, Debug)]
pub struct Block {
    pub list: Vec<Decl>,
    pub holds: Holds,
}

/// The name in `@function` for what it comes to.
pub const RESULT: &str = "result";
/// A custom property's value, `None` if it cannot be one.
pub fn custom(src: &str, toks: &[Tok]) -> Option<Val> {
    if !keepable(toks) {
        return None;
    }
    let text = trimmed(src, toks);
    let only: Vec<&Tok> = toks.iter().filter(|t| t.t != Token::White).collect();
    if let [Tok {
        t: Token::Ident(s), ..
    }] = &only[..]
    {
        if is_wide(s) {
            return Some(Val::Text(s.to_ascii_lowercase().into()));
        }
    }
    if later(src, toks).ok()? {
        return Some(Val::Var(text.into()));
    }
    Some(Val::Text(text.into()))
}
/// Whether a text is a value that a custom property may have.
pub fn is_custom_value(src: &str, toks: &[Tok]) -> bool {
    keepable(toks) && later(src, toks).is_ok()
}
/// Takes `!important` off the end.
pub fn importance<'t, 'a>(toks: &'t [Tok<'a>]) -> (&'t [Tok<'a>], bool) {
    let mut rest = toks
        .iter()
        .enumerate()
        .rev()
        .filter(|t| t.1.t != Token::White);
    if let (Some((_, a)), Some((i, b))) = (rest.next(), rest.next()) {
        if a.t.is_ident("important") && b.t == Token::Delim('!') {
            return (&toks[..i], true);
        }
    }
    (toks, false)
}

/// The properties whose lengths may do without a unit in an old page.
const BARE_LENGTHS: &[&str] = &[
    "background-position",
    "border-bottom-width",
    "border-left-width",
    "border-right-width",
    "border-spacing",
    "border-top-width",
    "border-width",
    "bottom",
    "clip",
    "font-size",
    "height",
    "left",
    "letter-spacing",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "right",
    "text-indent",
    "top",
    "vertical-align",
    "width",
    "word-spacing",
];
/// Those whose colours may do without the `#`.
const BARE_COLOURS: &[&str] = &[
    "background-color",
    "border-bottom-color",
    "border-color",
    "border-left-color",
    "border-right-color",
    "border-top-color",
    "color",
];
/// The value as today's pages would write it, `None` where it has nothing
/// that only an old page may say.
fn mended<'a>(name: &str, toks: &[Tok<'a>]) -> Option<Vec<Tok<'a>>> {
    let bare = |t: &Token<'a>| -> Option<Token<'a>> {
        let (digits, short) = match t {
            Token::Ident(s) => (s.to_string(), false),
            Token::Number(n) if n.int => (n.value.to_string(), true),
            Token::Dimension(n, unit) if n.int => (format!("{}{unit}", n.value), true),
            _ => return None,
        };
        let hex = digits.bytes().all(|b| b.is_ascii_hexdigit());
        let fits = matches!(digits.len(), 3 | 6);
        if !hex || digits.len() > 6 || !(fits || short) {
            return None;
        }
        // What was read as a number has lost its zeros.
        let all = if short {
            format!("{digits:0>6}")
        } else {
            digits
        };
        Some(Token::Hash(all.into(), false))
    };
    let colours = BARE_COLOURS.contains(&name);
    if !colours && !BARE_LENGTHS.contains(&name) {
        return None;
    }
    let mut depth = 0usize;
    let mut changed = false;
    let mut out = toks.to_vec();
    for k in &mut out {
        if matches!(k.t, Token::Close(_)) {
            depth = depth.saturating_sub(1);
        }
        // The one function that may hold such lengths is that of `clip`.
        let new = match &k.t {
            t if colours && depth == 0 => bare(t),
            Token::Number(n) if !colours && (depth == 0 || (name == "clip" && depth == 1)) => {
                Some(Token::Dimension(*n, "px".into()))
            }
            _ => None,
        };
        if k.t.closer().is_some() {
            depth += 1;
        }
        if let Some(t) = new {
            k.t = t;
            changed = true;
        }
    }
    changed.then_some(out)
}

impl Holds {
    /// The kind of block that properties are in, in a page of this age.
    pub fn of_page(old: bool) -> Holds {
        if old {
            Holds::OldProperties
        } else {
            Holds::Properties
        }
    }
    pub fn is_plain(self) -> bool {
        matches!(self, Holds::Properties | Holds::OldProperties)
    }
    /// Reads the value of a property as this block understands it.
    fn value(self, p: Prop, src: &str, toks: &[Tok]) -> Option<Set> {
        parse_tokens(p, src, toks).or_else(|| {
            if self != Holds::OldProperties {
                return None;
            }
            parse_tokens(p, src, &mended(props::name(p), toks)?)
        })
    }
    /// The grammar of a descriptor.
    fn descriptor(self, name: &str) -> Option<&'static str> {
        let list = match self {
            Holds::Page => PAGE,
            Holds::Descriptors(l) => l,
            _ => return None,
        };
        let d = list.iter().find(|d| d.0.eq_ignore_ascii_case(name))?;
        Some(d.1)
    }
    /// Whether a property may stand here.
    fn takes(self, name: &str) -> bool {
        match self {
            Holds::Properties | Holds::OldProperties => true,
            Holds::Keyframe => {
                let own = ["animation-timing-function", "animation-composition"];
                let is_held = ["animation", "container"]
                    .iter()
                    .any(|h| name.starts_with(h));
                !(is_held || name == "contain") || own.contains(&name)
            }
            Holds::Page => [
                "margin",
                "padding",
                "border",
                "width",
                "height",
                "min-",
                "max-",
                "background",
                "color",
                "font",
                "outline",
                "text",
                "line-height",
                "visibility",
                "counter",
                "direction",
                "quotes",
                "white-space",
                "word",
                "letter",
            ]
            .iter()
            .any(|p| name.starts_with(p)),
            Holds::Place => {
                let logical = props::find(name).is_some_and(|p| match p {
                    Prop::Long(i) => props::group(i).is_some_and(|g| {
                        matches!(
                            g.name,
                            "margin" | "inset" | "size" | "min-size" | "max-size"
                        )
                    }),
                    Prop::Short(_) => name.starts_with("margin") || name.starts_with("inset"),
                });
                logical
                    || matches!(
                        name,
                        "align-self"
                            | "justify-self"
                            | "place-self"
                            | "position-anchor"
                            | "position-area"
                    )
            }
            Holds::Function | Holds::Descriptors(_) => false,
        }
    }
}
/// Features of a font in the shortest way: one that is on needs no number.
fn switches(text: &str) -> String {
    let one = |l: &str| {
        let l = l.trim();
        let l = l.strip_suffix(" on").or(l.strip_suffix(" 1")).unwrap_or(l);
        match l.strip_suffix(" off") {
            Some(l) => format!("{l} 0"),
            None => l.to_string(),
        }
    };
    let all: Vec<String> = commas(text).into_iter().map(one).collect();
    all.join(", ")
}
/// Reads the value of a descriptor from its text and the tokens of it.
fn descriptor(g: &'static str, src: &str, toks: &[Tok]) -> Option<Val> {
    if g == "<urange>#" {
        return Some(Val::Text(grammar::ranges(src, toks)?.into()));
    }
    let toks: Vec<Tok> = toks
        .iter()
        .filter(|t| t.t != Token::White)
        .cloned()
        .collect();
    if toks.is_empty() && g == "<any>" {
        return Some(Val::Text("".into()));
    }
    if g == super::rules::SOURCE {
        // A place that makes no sense takes none of the others with it.
        let good = |one: &[Tok]| sound(one).then(|| whole(g, one)).flatten();
        let all: Vec<String> = super::fill::split(&toks, &Token::Comma)
            .into_iter()
            .filter_map(|one| good(one).map(|o| o.text()))
            .collect();
        return (!all.is_empty()).then(|| Val::Text(all.join(", ").into()));
    }
    // A rule that is about no element has no siblings.
    let is_count = |t: &Tok| {
        let Token::Function(f) = &t.t else {
            return false;
        };
        super::value::COUNTS
            .iter()
            .any(|c| f.eq_ignore_ascii_case(c))
    };
    if toks.is_empty() || !sound(&toks) || g != "<any>" && toks.iter().any(is_count) {
        return None;
    }
    let text = whole(g, &toks)?.text();
    // A sheet of paper stands upright if nothing is said.
    let text = match text.strip_suffix(" portrait") {
        Some(t) => t.into(),
        None if g.contains("<feature-tag>") => switches(&text),
        None if text == "oblique 0deg" => "normal".into(),
        None => text,
    };
    // Numbers that only make sense in their order.
    let numbers = |one: &str| -> Vec<f64> {
        let numbers = words(one).into_iter();
        numbers.filter_map(|w| w.parse().ok()).collect()
    };
    let parts = || commas(&text).into_iter().map(numbers);
    let is_sound = match g {
        super::rules::ADDED => {
            let all: Vec<f64> = parts().flatten().collect();
            all.windows(2).all(|w| w[0] > w[1])
        }
        super::rules::RANGES => parts().all(|p| p.len() < 2 || p[0] <= p[1]),
        _ => true,
    };
    is_sound.then(|| Val::Text(text.into()))
}

impl Block {
    pub fn list(&self) -> &[Decl] {
        &self.list
    }
    pub fn new(holds: Holds) -> Block {
        Block {
            list: Vec::new(),
            holds,
        }
    }
    /// The name a declaration goes by here, for one that is not a property.
    /// Whether a custom property of this name may be told here.
    fn names_well(&self, name: &str) -> bool {
        self.holds != Holds::Place
            && name.len() != 2
            && !name.contains(|c: char| c.is_ascii_whitespace())
    }
    fn own(&self, name: &str) -> Option<Name> {
        if name.starts_with("--") {
            return Some(Name::Custom(name.into()));
        }
        if self.is_result(name) {
            return Some(Name::Custom(RESULT.into()));
        }
        self.holds.descriptor(name)?;
        if name.eq_ignore_ascii_case("font-width") {
            return Some(Name::Custom("font-stretch".into()));
        }
        Some(Name::Custom(name.to_ascii_lowercase().into()))
    }
    /// Whether this is what a function comes to, which is any value at all.
    fn is_result(&self, name: &str) -> bool {
        self.holds == Holds::Function && name.eq_ignore_ascii_case(RESULT)
    }
    /// Adds what one declaration says, as a style sheet does it: what comes
    /// later wins over what came before, unless that is important.
    pub fn add(&mut self, name: Name, val: Val, important: bool) {
        if let Some(i) = self.list.iter().position(|d| d.name == name) {
            if self.list[i].important && !important {
                return;
            }
            self.list.remove(i);
        }
        self.list.push(Decl {
            name,
            val,
            important,
        });
    }
    /// Reads one declaration from its name and the tokens behind the colon.
    /// `false` if it says nothing.
    pub fn read(&mut self, name: &str, src: &str, toks: &[Tok]) -> bool {
        let (toks, important) = importance(toks);
        if important && self.holds == Holds::Function {
            return false;
        }
        let name = if self.is_result(name) { RESULT } else { name };
        if self.holds == Holds::Function && name == RESULT || name.starts_with("--") {
            if !self.names_well(name) {
                return false;
            }
            let Some(v) = custom(src, toks) else {
                return false;
            };
            self.add(Name::Custom(name.into()), v, important);
            return true;
        }
        if let Some(g) = self.holds.descriptor(name) {
            let Some(v) =
                descriptor(g, src, toks).filter(|_| !important || self.holds == Holds::Page)
            else {
                return false;
            };
            let name = self.own(name).expect("it has a grammar");
            self.add(name, v, important);
            return true;
        }
        if important && matches!(self.holds, Holds::Keyframe | Holds::Place) {
            return false;
        }
        let Some(p) = props::find(name).filter(|p| self.holds.takes(props::name(*p))) else {
            return false;
        };
        let mut said = toks.iter().filter(|t| !matches!(t.t, Token::White));
        let word = match (said.next().map(|t| &t.t), said.next()) {
            (Some(Token::Ident(w)), None) => &**w,
            _ => "",
        };
        let Some(now) = props::from_old(name, word) else {
            return false;
        };
        let said = (now != word).then(|| kobo_dom::token::all(now));
        let (src, toks) = said.as_ref().map_or((src, toks), |t| (now, &t[..]));
        let Some(set) = self.holds.value(p, src, toks) else {
            return false;
        };
        if set.len() > 40 {
            // `all` names every one of them; those from before go at once.
            let important_before: Vec<u16> = self
                .list
                .iter()
                .filter(|d| d.important && !important)
                .filter_map(|d| match d.name {
                    Name::Long(i) => Some(i),
                    Name::Custom(_) => None,
                })
                .collect();
            let gone = |d: &Decl| match d.name {
                Name::Long(i) => set.iter().any(|s| s.0 == i) && !important_before.contains(&i),
                Name::Custom(_) => false,
            };
            self.list.retain(|d| !gone(d));
            for (i, v) in set {
                if !important_before.contains(&i) {
                    self.list.push(Decl {
                        name: Name::Long(i),
                        val: v,
                        important,
                    });
                }
            }
            return true;
        }
        for (i, v) in set {
            self.add(Name::Long(i), v, important);
        }
        true
    }
    pub fn find(&self, name: &Name) -> Option<&Decl> {
        self.list.iter().find(|d| d.name == *name)
    }
    fn long(&self, i: u16) -> Option<&Decl> {
        self.list.iter().find(|d| d.name == Name::Long(i))
    }
    /// The value of a property by its name, a shorthand's put together.
    pub fn value(&self, name: &str) -> String {
        if let Some(n) = self.own(name) {
            let d = self.find(&n);
            return d.map_or(String::new(), |d| d.val.shown().into());
        }
        match props::find(name) {
            Some(Prop::Long(i)) => self.long(i).map_or(String::new(), |d| {
                let v = d.val.shown();
                props::to_old(name, v).unwrap_or(v).into()
            }),
            Some(Prop::Short(s)) => self.shorthand(s),
            None => String::new(),
        }
    }
    fn shorthand(&self, s: u16) -> String {
        let mut vals = Vec::new();
        let mut important = None;
        for l in props::longs_of(s) {
            let Some(d) = self.long(*l) else {
                return String::new();
            };
            if *important.get_or_insert(d.important) != d.important {
                return String::new();
            }
            vals.push(&d.val);
        }
        put_together(s, &vals)
    }
    pub fn important(&self, name: &str) -> bool {
        if let Some(n) = self.own(name) {
            return self.find(&n).is_some_and(|d| d.important);
        }
        match props::find(name) {
            Some(Prop::Long(i)) => self.long(i).is_some_and(|d| d.important),
            Some(Prop::Short(s)) => props::longs_of(s)
                .iter()
                .all(|l| self.long(*l).is_some_and(|d| d.important)),
            None => false,
        }
    }
    /// What `setProperty` does. `false` if nothing changed.
    pub fn set(&mut self, name: &str, value: &str, important: bool) -> bool {
        let value = preprocess(value);
        let Some(value) = props::from_old(name, &value) else {
            return false;
        };
        let toks = kobo_dom::token::all(value);
        if important && self.holds == Holds::Function {
            return false;
        }
        let name = if self.is_result(name) { RESULT } else { name };
        if self.holds == Holds::Function && name == RESULT || name.starts_with("--") {
            if !self.names_well(name) {
                return false;
            }
            let Some(v) = custom(value, &toks) else {
                return false;
            };
            return self.put(Name::Custom(name.into()), v, important);
        }
        if let (Some(g), Some(n)) = (self.holds.descriptor(name), self.own(name)) {
            return descriptor(g, value, &toks).is_some_and(|v| self.put(n, v, important));
        }
        if important && matches!(self.holds, Holds::Keyframe | Holds::Place) {
            return false;
        }
        let p = props::find(name).filter(|p| self.holds.takes(props::name(*p)));
        let Some(set) = p.and_then(|p| self.holds.value(p, value, &toks)) else {
            return false;
        };
        let mut changed = false;
        for (i, v) in set {
            changed |= self.put(Name::Long(i), v, important);
        }
        changed
    }
    /// Puts a value where the property already is, or at the end. It also
    /// goes to the end when something after it would win over it.
    fn put(&mut self, name: Name, val: Val, important: bool) -> bool {
        if let Some(i) = self.list.iter().position(|d| d.name == name) {
            let mut behind = false;
            if let Name::Long(l) = name {
                if let Some(g) = props::group(l) {
                    behind = self.list[i + 1..].iter().any(|d| match d.name {
                        Name::Long(o) => props::group(o).is_some_and(|h| {
                            h.name == g.name && h.side.logical() != g.side.logical()
                        }),
                        Name::Custom(_) => false,
                    });
                }
            }
            if !behind {
                let d = &mut self.list[i];
                let changed = d.val != val || d.important != important;
                d.val = val;
                d.important = important;
                return changed;
            }
            self.list.remove(i);
        }
        self.list.push(Decl {
            name,
            val,
            important,
        });
        true
    }
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.list.len();
        if let Some(n) = self.own(name) {
            self.list.retain(|d| d.name != n);
        } else {
            match props::find(name) {
                Some(Prop::Long(i)) => self.list.retain(|d| d.name != Name::Long(i)),
                Some(Prop::Short(s)) => {
                    let longs = props::longs_of(s);
                    self.list
                        .retain(|d| !matches!(d.name, Name::Long(i) if longs.contains(&i)));
                }
                None => {}
            }
        }
        self.list.len() != before
    }

    /// The whole block as text, with as few shorthands as say the most.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut done = vec![false; self.list.len()];
        let mut add = |name: &str, value: &str, important: bool| {
            if !out.is_empty() {
                out.push(' ');
            }
            write_ident(&mut out, name);
            out.push_str(": ");
            out.push_str(value);
            if important {
                out.push_str(" !important");
            }
            out.push(';');
        };
        // Where each longhand is, so that finding them is quick.
        let mut place = vec![usize::MAX; usize::from(props::count())];
        for (i, d) in self.list.iter().enumerate() {
            if let Name::Long(l) = d.name {
                place[l as usize] = i;
            }
        }
        for (i, d) in self.list.iter().enumerate() {
            if done[i] {
                continue;
            }
            let l = match &d.name {
                Name::Custom(n) => {
                    add(n, d.val.shown(), d.important);
                    continue;
                }
                Name::Long(l) => *l,
            };
            let mut written = false;
            for &s in props::shorts_of(l) {
                let longs = props::longs_of(s);
                let at: Vec<usize> = longs.iter().map(|l| place[*l as usize]).collect();
                if at.iter().any(|a| *a == usize::MAX || done[*a]) {
                    continue;
                }
                if at.iter().any(|a| self.list[*a].important != d.important) {
                    continue;
                }
                // A logical name in between would change what wins.
                let (first, last) = (
                    at.iter().min().copied().unwrap_or(0),
                    at.iter().max().copied().unwrap_or(0),
                );
                if last - first >= longs.len() && self.crossed(&at, first, last) {
                    continue;
                }
                let vals: Vec<&Val> = at.iter().map(|a| &self.list[*a].val).collect();
                let text = put_together(s, &vals);
                if text.is_empty() {
                    continue;
                }
                add(props::short(s).name, &text, d.important);
                for a in at {
                    done[a] = true;
                }
                written = true;
                break;
            }
            if !written {
                done[i] = true;
                add(props::long(l).name, d.val.shown(), d.important);
            }
        }
        out
    }
    /// Whether between these declarations stands one of the same box under
    /// the other kind of name.
    fn crossed(&self, at: &[usize], first: usize, last: usize) -> bool {
        let group = |i: usize| match self.list[i].name {
            Name::Long(l) => props::group(l),
            Name::Custom(_) => None,
        };
        (first..last).filter(|i| !at.contains(i)).any(|i| {
            group(i).is_some_and(|g| {
                at.iter().any(|a| {
                    group(*a)
                        .is_some_and(|h| g.name == h.name && g.side.logical() != h.side.logical())
                })
            })
        })
    }
}

/// The declarations of a text that holds nothing else, such as a `style`
/// attribute. Rules in it are gone past.
pub fn block_of(text: &str, holds: Holds) -> Block {
    let mut block = Block::new(holds);
    let mut pos = 0;
    loop {
        let mut t = Tokenizer::new(text);
        t.pos = pos;
        let Some(first) = t.next() else { return block };
        match &first.t {
            Token::White | Token::Semicolon => {
                pos = first.to;
                continue;
            }
            Token::At(_) => {
                let mut depth = 0;
                for k in t.by_ref() {
                    if k.t.closer().is_some() {
                        depth += 1;
                    } else if let Token::Close(c) = k.t {
                        depth -= 1;
                        if depth == 0 && c == '}' {
                            break;
                        }
                    } else if k.t == Token::Semicolon && depth == 0 {
                        break;
                    }
                }
                pos = t.pos;
                continue;
            }
            _ => {}
        }
        if let Some((name, toks, end)) = declaration(text, pos) {
            block.read(&name, text, &toks);
            pos = end;
        } else {
            pos = past_semicolon(text, pos);
        }
    }
}
/// Where to go on after something that cannot be read: behind the next
/// semicolon outside of brackets.
pub fn past_semicolon(src: &str, pos: usize) -> usize {
    let mut t = Tokenizer::new(src);
    t.pos = pos;
    let mut nest = Nest::default();
    for k in t.by_ref() {
        if k.t == Token::Semicolon && !nest.is_open() {
            break;
        }
        nest.see(&k.t);
    }
    t.pos
}
/// The declaration that begins here: its name, its value, and where it ends.
/// `None` for what is a rule or nothing.
pub fn declaration(src: &str, pos: usize) -> Option<(String, Vec<Tok<'_>>, usize)> {
    let mut t = Tokenizer::new(src);
    t.pos = pos;
    let Token::Ident(name) = t.next()?.t else {
        return None;
    };
    let mut k = t.next()?;
    if k.t == Token::White {
        k = t.next()?;
    }
    if k.t != Token::Colon {
        return None;
    }
    let mut toks = Vec::new();
    let mut nest = Nest::default();
    let (mut braces, mut others) = (0, false);
    for k in t.by_ref() {
        if !nest.is_open() {
            match k.t {
                Token::Semicolon => break,
                Token::Open('{') => braces += 1,
                Token::White => {}
                _ => others = true,
            }
        }
        nest.see(&k.t);
        kobo_dom::token::keep(&mut toks, k);
    }
    // A block is a value only when it is all of it. Otherwise this is likely
    // a rule within the rule.
    if braces > 0 && (braces > 1 || others) && !name.starts_with("--") {
        return None;
    }
    Some((name.into_owned(), toks, t.pos))
}

/// Text of tokens from a source, as it stands.
pub fn verbatim<'s>(src: &'s str, toks: &[Tok]) -> &'s str {
    match (toks.first(), toks.last()) {
        (Some(a), Some(b)) => src[a.from..b.to].trim(),
        _ => "",
    }
}
/// The same in its usual spelling.
pub fn usual(toks: &[Tok]) -> String {
    let toks: Vec<Tok> = toks
        .iter()
        .filter(|t| t.t != Token::White)
        .cloned()
        .collect();
    plain(&toks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(all: &[(&str, &str)]) -> Block {
        let mut b = Block::default();
        for (n, v) in all {
            let toks = kobo_dom::token::all(v);
            b.read(n, v, &toks);
        }
        b
    }
    #[test]
    fn a_range_of_letters_is_read_as_it_is_written() {
        let read = |v: &str| {
            let toks = kobo_dom::token::all(v);
            grammar::ranges(v, &toks).unwrap_or_default()
        };
        for (text, is) in [
            // These look like numbers with an exponent.
            ("U+1E00-1E9F, U+1ea0-1ef9", "U+1E00-1E9F, U+1EA0-1EF9"),
            ("u+1e3", "U+1E3"),
            ("u+1e-20", "U+1E-20"),
            (
                "U+2E80-2EFF,U+0102-0103 , U+20AB",
                "U+2E80-2EFF, U+102-103, U+20AB",
            ),
            ("u/**/+0/**/-0a", "U+0-A"),
            ("u+a??", "U+A00-AFF"),
            ("u+?", "U+0-F"),
            ("u+000000-0aaaaa", "U+0-AAAAA"),
        ] {
            assert_eq!(read(text), is);
        }
        for wrong in [
            "u+ abc",
            "u +abc",
            "u+efg",
            "u+a?a",
            "u+0?-0a",
            "u+0-0a?",
            "u+0+1",
            "u++1",
            "u-0-1",
            "u+0000000",
            "u+110000",
            "u+2-1",
            "u+?????? ",
            "()U+123",
            "",
            "U+1,",
            "U+1 U+2",
        ] {
            assert_eq!(read(wrong), "", "{wrong}");
        }
    }
    fn shown(n: &str, v: &str) -> String {
        block(&[(n, v)]).value(n)
    }

    #[test]
    fn a_shorthand_says_again_what_it_was_told() {
        for (n, v) in [
            ("margin", "1px 2px"),
            (
                "background",
                "url(\"a.png\") 10px 20px / 30px 40px no-repeat red",
            ),
            ("background", "url(\"a\"), rgb(1, 2, 3)"),
            ("font", "italic bold 12px / 1.5 Arial, sans-serif"),
            ("border-radius", "1px 2px / 3px"),
            ("mask", "no-clip"),
            ("mask", "content-box no-clip"),
            ("flex", "1 1 0%"),
            ("flex", "0 0 auto"),
            ("grid-area", "1 / 2 / span 3"),
            ("grid-area", "main"),
            ("grid-template", "[a] \"x y\" 10px [b] \"z z\" / 1fr 2fr"),
            ("grid", "auto-flow dense 10px / 1fr"),
            ("grid-lanes", "\"a b\" 10px 20px row fill-reverse"),
            ("grid-lanes", "repeat(auto-fill, 10px) column"),
            ("transition", "opacity 1s 2s, color 1s linear"),
            ("animation", "3s linear infinite spin"),
            ("list-style", "inside url(\"a\")"),
            ("text-decoration", "underline dotted red"),
            ("border-image", "url(\"a\") 1 / 2px / 3px round"),
            ("place-items", "center start"),
            ("white-space", "pre-wrap"),
            ("overflow", "hidden scroll"),
            ("inset", "1px 2px 3px 4px"),
            ("columns", "2"),
            ("outline", "2px solid red"),
            ("border-inline", "1px solid"),
            ("background-position", "right 10px bottom 20px"),
            ("clip", "rect(1px, auto, calc(1em + 2px), 0px)"),
        ] {
            assert_eq!(shown(n, v), v, "{n}");
        }
        assert_eq!(shown("clip", "rect(0 0 0 0)"), "rect(0px, 0px, 0px, 0px)");
    }

    #[test]
    fn where_a_box_stands_on_its_line_is_told_in_three_parts() {
        for (v, want) in [
            ("0", "baseline"),
            ("baseline 0", "baseline"),
            ("first baseline", "first"),
            ("super middle first", "first middle super"),
            ("1em last", "last 1em"),
            ("auto", ""),
            ("sub super", ""),
        ] {
            assert_eq!(shown("vertical-align", v), want, "{v}");
        }
        let b = block(&[("baseline-source", "last"), ("vertical-align", "middle")]);
        assert_eq!(b.text(), "vertical-align: middle;");
    }

    #[test]
    fn what_a_property_does_not_take_is_left_out() {
        for (n, v) in [
            ("margin", "1px red"),
            ("margin", "1px 2px 3px 4px 5px"),
            ("width", "-1px"),
            ("color", "12"),
            ("font", "bold Arial"),
            ("display", "blok"),
            ("background-position", "center 10px center"),
            ("background", "red, url(a)"),
            ("color", "var()"),
        ] {
            assert_eq!(shown(n, v), "", "{n}: {v}");
        }
    }

    #[test]
    fn a_block_is_written_with_the_shorthands_that_say_the_most() {
        let sides = [
            ("border-top", "1px solid red"),
            ("border-right", "1px solid red"),
            ("border-bottom", "1px solid red"),
            ("border-left", "1px solid red"),
        ];
        assert_eq!(
            block(&sides).text(),
            "border-width: 1px; border-style: solid; border-color: red;"
        );
        assert_eq!(
            block(&[("border", "1px solid red")]).text(),
            "border: 1px solid red;"
        );
        assert_eq!(
            block(&[("margin", "var(--a)"), ("margin-left", "1px")]).text(),
            "margin-top: ; margin-right: ; margin-bottom: ; margin-left: 1px;"
        );
        assert_eq!(
            block(&[("all", "inherit"), ("--a", " x ")]).text(),
            "all: inherit; --a: x;"
        );
    }

    #[test]
    fn a_value_set_again_stays_in_its_place_unless_something_later_would_win() {
        let mut b = block(&[("top", "1px"), ("left", "2px")]);
        b.set("top", "3px", false);
        assert_eq!(b.text(), "top: 3px; left: 2px;");
        let mut b = block(&[("margin-left", "1px"), ("margin-inline-start", "2px")]);
        b.set("margin-left", "3px", false);
        assert_eq!(b.text(), "margin-inline-start: 2px; margin-left: 3px;");
    }
}

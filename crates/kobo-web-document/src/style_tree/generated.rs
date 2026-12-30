//! Bounded CSS counters and textual generated content. Selector matching stays
//! on the original DOM. Generated runs never become selector candidates.
use super::{css, style_syntax, StyledNode};
use std::rc::Rc;

type Priority = (bool, (u16, u16, u16), u32);
#[derive(Clone)]
enum Action {
    Reset(Vec<(String, i32)>),
    Increment(Vec<(String, i32)>),
    Inherit,
    Suppress,
    Empty,
    Quotes(String, String),
    Quote(bool),
    Text(Vec<Piece>),
}
#[derive(Clone)]
enum Piece {
    Literal(String),
    Attribute(String, String),
    Number {
        name: String,
        separator: Option<String>,
        format: String,
    },
}
pub(super) struct Op {
    slot: usize,
    action: Action,
}

fn quoted(s: &str) -> Option<(String, &str)> {
    let quote = s.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let mut chars = s[1..].chars();
    let mut text = String::new();
    while let Some(ch) = chars.next() {
        if ch == quote {
            return Some((text, chars.as_str()));
        }
        if ch == '\\' {
            let next = chars.next()?;
            if !matches!(next, '\'' | '"' | '\\') {
                return None;
            }
            text.push(next);
        } else {
            text.push(ch);
        }
    }
    None
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars()
            .all(|c| !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}
fn content(mut s: &str) -> Option<Action> {
    let mut result = Vec::new();
    while !s.is_empty() {
        if result.len() == 16 {
            return None;
        }
        if let Some((text, tail)) = quoted(s) {
            result.push(Piece::Literal(text));
            s = tail.trim_start();
            continue;
        }
        let (function, args) = s.split_once('(')?;
        let (args, tail) = args.split_once(')')?;
        let mut parts = args.split(',').map(str::trim);
        let name = parts.next()?;
        if !identifier(name) {
            return None;
        }
        if function == "attr" {
            let fallback = if let Some(raw) = parts.next() {
                let (value, end) = quoted(raw)?;
                if !end.is_empty() || parts.next().is_some() {
                    return None;
                }
                value
            } else {
                String::new()
            };
            result.push(Piece::Attribute(name.to_owned(), fallback));
            s = tail.trim_start();
            continue;
        }
        let separator = match function {
            "counter" => None,
            "counters" => {
                let (sep, end) = quoted(parts.next()?)?;
                if !end.is_empty() {
                    return None;
                }
                Some(sep)
            }
            _ => return None,
        };
        let format = parts.next().unwrap_or("decimal");
        if !matches!(
            format,
            "decimal"
                | "upper-roman"
                | "lower-roman"
                | "lower-latin"
                | "upper-latin"
                | "lower-alpha"
                | "upper-alpha"
        ) || parts.next().is_some()
        {
            return None;
        }
        result.push(Piece::Number {
            name: name.to_owned(),
            separator,
            format: format.to_owned(),
        });
        s = tail.trim_start();
    }
    Some(Action::Text(result))
}
fn parse(name: &str, value: &str) -> Option<Op> {
    if value.len() > 2048 {
        return None;
    }
    let slot = match name {
        "counter-reset" => 0,
        "counter-increment" => 1,
        "content" => 2,
        "quotes" => 3,
        _ => return None,
    };
    let action = if slot == 3 {
        let (open, tail) = quoted(value)?;
        let (close, tail) = quoted(tail.trim_start())?;
        if !tail.trim().is_empty() {
            return None;
        }
        Action::Quotes(open, close)
    } else if slot == 2 {
        match value {
            "\"\"" | "''" => Action::Empty,
            "open-quote" => Action::Quote(true),
            "close-quote" => Action::Quote(false),
            "normal" | "none" | "unset" | "initial" => Action::Suppress,
            "" => return None,
            _ => content(value)?,
        }
    } else if value == "inherit" {
        Action::Inherit
    } else {
        let mut list = Vec::new();
        let mut words = value.split_ascii_whitespace().peekable();
        if !matches!(value, "none" | "initial" | "unset") {
            while let Some(key) = words.next() {
                if list.len() == 64 || !identifier(key) || key == "none" {
                    return None;
                }
                let n = if let Some(n) = words.peek().and_then(|s| s.parse::<i32>().ok()) {
                    words.next();
                    n
                } else {
                    i32::from(slot == 1)
                };
                list.push((key.to_owned(), n));
            }
        }
        if slot == 0 {
            Action::Reset(list)
        } else {
            Action::Increment(list)
        }
    };
    Some(Op { slot, action })
}

#[derive(Default, Clone)]
pub(super) struct Winners([Option<(Priority, Rc<Op>)>; 4]);
impl Winners {
    pub(super) fn label(value: &str) -> Self {
        let mut winners = Self::default();
        let text = Op {
            slot: 2,
            action: Action::Text(vec![Piece::Literal(value.to_owned())]),
        };
        winners.add(&Rc::new(text), (false, (0, 0, 0), 0));
        winners
    }
    pub(super) fn add(&mut self, op: &Rc<Op>, rank: Priority) {
        let slot = &mut self.0[op.slot];
        if slot.as_ref().is_none_or(|(old, _)| *old <= rank) {
            *slot = Some((rank, Rc::clone(op)));
        }
    }
    pub(super) fn bind(&mut self, nodes: &[crate::dom::Node], handle: usize) {
        let Some((_, op)) = &mut self.0[2] else {
            return;
        };
        let Action::Text(parts) = &op.action else {
            return;
        };
        if !parts.iter().any(|p| matches!(p, Piece::Attribute(..))) {
            return;
        }
        let mut bound = parts.clone();
        for part in &mut bound {
            if let Piece::Attribute(name, fallback) = part {
                let value = css::attribute(nodes, handle, name).unwrap_or(fallback);
                if value.len() > 2048 {
                    self.0[2] = None;
                    return;
                }
                *part = Piece::Literal(value.to_owned());
            }
        }
        *op = Rc::new(Op {
            slot: 2,
            action: Action::Text(bound),
        });
    }
    pub(super) fn generates(&self, fallback: crate::computed_style::Content) -> bool {
        self.0[2].as_ref().map_or(
            fallback == crate::computed_style::Content::Empty,
            |(_, op)| !matches!(op.action, Action::Suppress),
        )
    }
}
pub(super) fn extract(input: &str) -> (std::borrow::Cow<'_, str>, Vec<(Rc<Op>, bool)>) {
    use std::borrow::Cow;
    if (!input.contains("counter") && !input.contains("content") && !input.contains("quotes"))
        || !style_syntax::declarations_complete(input)
    {
        return (Cow::Borrowed(input), Vec::new());
    }
    let mut other = String::new();
    let mut ops = Vec::new();
    for (n, v) in style_syntax::declarations(input) {
        let (value, important) = v
            .strip_suffix("!important")
            .map_or((v, false), |v| (v.trim(), true));
        if let Some(op) = parse(n, value) {
            ops.push((Rc::new(op), important));
        } else {
            other.push_str(n);
            other.push(':');
            other.push_str(v);
            other.push(';');
        }
    }
    if ops.is_empty() {
        return (Cow::Borrowed(input), ops);
    }
    (Cow::Owned(other), ops)
}
pub(super) fn selector(input: &str) -> Option<css::Selector> {
    let input = input.trim();
    for (suffix, kind) in [
        ("details-content", css::Pseudo::DetailsContent),
        ("before", css::Pseudo::Before),
        ("after", css::Pseudo::After),
        ("first-letter", css::Pseudo::FirstLetter),
        ("first-line", css::Pseudo::FirstLine),
    ] {
        let Some((base, last)) = input.rsplit_once(':') else {
            break;
        };
        if !last.eq_ignore_ascii_case(suffix) {
            continue;
        }
        let base = base.strip_suffix(':').unwrap_or(base);
        let (base, kind) = if let Some(host) = base.strip_suffix("::details-content") {
            (
                host,
                match kind {
                    css::Pseudo::Before => css::Pseudo::DetailsBefore,
                    css::Pseudo::After => css::Pseudo::DetailsAfter,
                    css::Pseudo::FirstLetter => css::Pseudo::DetailsFirstLetter,
                    css::Pseudo::FirstLine => css::Pseudo::DetailsFirstLine,
                    _ => return None,
                },
            )
        } else {
            (base, kind)
        };
        let extended;
        let base = if base.is_empty() || base.ends_with(char::is_whitespace) {
            extended = format!("{base}*");
            &extended
        } else {
            base
        };
        let mut s = css::selector_ext(base)?;
        if s.pseudo != css::Pseudo::None || s.has_state() {
            return None;
        }
        s.pseudo = kind;
        s.specificity.2 = s.specificity.2.saturating_add(1);
        return Some(s);
    }
    css::selector_ext(input).or_else(|| super::page_css::escaped_class(input))
}

fn number(n: i32, format: &str) -> String {
    if n > 0
        && matches!(
            format,
            "lower-latin" | "upper-latin" | "lower-alpha" | "upper-alpha"
        )
    {
        let base = if format.starts_with("lower") {
            b'a'
        } else {
            b'A'
        };
        let mut n = n;
        let mut digits = String::new();
        while n > 0 {
            n -= 1;
            digits.push(char::from(base + u8::try_from(n % 26).unwrap_or(0)));
            n /= 26;
        }
        return digits.chars().rev().collect();
    }
    if format == "decimal" || !(1..4000).contains(&n) {
        return n.to_string();
    }
    let mut n = n;
    let mut s = String::new();
    for (value, glyph) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while n >= value {
            s.push_str(glyph);
            n -= value;
        }
    }
    if format == "lower-roman" {
        s.make_ascii_lowercase();
    }
    s
}
#[derive(Default)]
pub(super) struct Counters {
    levels: Vec<(Option<usize>, String, i32)>,
    parents: Vec<(usize, Winners)>,
    work: usize,
}
impl Counters {
    fn render_text(&self, parts: &[Piece]) -> Option<String> {
        let mut text = String::new();
        for part in parts {
            match part {
                Piece::Literal(s) => text.push_str(s),
                Piece::Attribute(..) => return None,
                Piece::Number {
                    name,
                    separator,
                    format,
                } => {
                    let mut values = self
                        .levels
                        .iter()
                        .filter(|(_, k, _)| k == name)
                        .map(|(_, _, n)| *n);
                    if let Some(sep) = separator {
                        text.push_str(&number(values.next().unwrap_or(0), format));
                        for n in values {
                            text.push_str(sep);
                            text.push_str(&number(n, format));
                            if text.len() > 2048 {
                                return None;
                            }
                        }
                    } else {
                        text.push_str(&number(values.next_back().unwrap_or(0), format));
                    }
                }
            }
            if text.len() > 2048 {
                return None;
            }
        }
        Some(text)
    }

    pub(super) fn apply(
        &mut self,
        mut effects: Winners,
        parent: Option<usize>,
        index: usize,
        nodes: &[StyledNode],
    ) -> Option<String> {
        if effects.0.iter().all(Option::is_none) || self.work >= 65536 {
            return None;
        }
        let mut ancestor = parent;
        let mut path = Vec::new();
        while let Some(p) = ancestor {
            if path.len() >= 128 || nodes[p].style.display == super::Display::None {
                return None;
            }
            path.push(p);
            ancestor = nodes[p].parent;
        }
        self.work += self.levels.len() + path.len() + 1;
        if self.work > 65536 {
            return None;
        }
        self.levels
            .retain(|(owner, _, _)| owner.is_none_or(|p| path.contains(&p)));
        self.parents.retain(|(p, _)| path.contains(p));
        for i in 0..2 {
            if effects.0[i]
                .as_ref()
                .is_some_and(|(_, op)| matches!(op.action, Action::Inherit))
            {
                effects.0[i] = self
                    .parents
                    .last()
                    .filter(|(p, _)| Some(*p) == parent)
                    .and_then(|(_, w)| w.0[i].clone());
            }
        }
        if effects.0[3].is_some() || effects.0[..2].iter().any(Option::is_some) {
            self.parents.push((index, effects.clone()));
        }
        for (_, op) in effects.0.into_iter().flatten() {
            match &op.action {
                Action::Reset(ops) | Action::Increment(ops) => {
                    for (name, value) in ops {
                        let reset = op.slot == 0;
                        self.work += self.levels.len() + 1;
                        if self.work > 65536 {
                            return None;
                        }
                        if let Some((_, _, n)) = self
                            .levels
                            .iter_mut()
                            .rev()
                            .find(|(p, k, _)| k == name && (!reset || *p == parent))
                        {
                            *n = if reset {
                                *value
                            } else {
                                n.saturating_add(*value)
                            };
                        } else if self.levels.len() < 128 {
                            self.levels.push((parent, name.clone(), *value));
                        }
                    }
                }
                Action::Quote(opening) => {
                    for (_, winners) in self.parents.iter().rev() {
                        if let Some((_, op)) = &winners.0[3] {
                            if let Action::Quotes(open, close) = &op.action {
                                return Some(if *opening {
                                    open.clone()
                                } else {
                                    close.clone()
                                });
                            }
                        }
                    }
                    return Some(if *opening { "“" } else { "”" }.into());
                }
                Action::Text(parts) => return self.render_text(parts),
                Action::Quotes(..) | Action::Inherit | Action::Suppress | Action::Empty => {}
            }
        }
        None
    }
}

pub(super) fn nonterminal_pseudo(input: &str) -> bool {
    if input.contains(['[', '(']) {
        return false;
    }
    input.split(':').skip(1).any(|part| {
        let word = part
            .split([' ', '\t', '\n', '\r', '>', '+', '~'])
            .next()
            .unwrap_or("");
        word.len() < part.trim_end().len()
            && ["before", "after", "first-letter", "first-line"]
                .iter()
                .any(|p| word.eq_ignore_ascii_case(p))
    })
}

//! Putting in what `var()` and `env()` stand for.

use super::value::{close_of, tokens};
use kobo_dom::token::{Tok, Token};
use std::rc::Rc;

/// Values that grow larger than this by being put into one another are
/// nothing.
const LARGEST: usize = 1 << 20;

pub enum Stop {
    /// There is nothing to put in.
    Nothing,
    /// Another custom property has to be worked out first.
    Needs(Rc<str>),
}
/// What is known of a custom property.
pub enum Look {
    Is(Rc<str>),
    Missing,
    Later(Rc<str>),
    /// It leads back to where it is asked for, so that the whole comes to
    /// nothing. The rest is looked at for more such ways only.
    Circle,
}

pub fn is_later(name: &str) -> bool {
    name.eq_ignore_ascii_case("var") || name.eq_ignore_ascii_case("env")
}
/// The two arguments of `var()`: a name, which may itself be put together,
/// and what to take instead. Braces around one are not part of it.
#[allow(clippy::type_complexity)]
pub fn arguments<'a, 's>(toks: &'a [Tok<'s>]) -> Option<(&'a [Tok<'s>], Option<&'a [Tok<'s>]>)> {
    let mut depth = 0usize;
    let mut comma = None;
    let mut braces = false;
    for (i, t) in toks.iter().enumerate() {
        match &t.t {
            Token::Comma if depth == 0 => {
                comma = Some(i);
                break;
            }
            Token::Close(_) => depth = depth.saturating_sub(1),
            t if t.closer().is_some() => {
                braces |= depth == 0 && *t == Token::Open('{');
                depth += 1;
            }
            _ => {}
        }
    }
    let name = trim(&toks[..comma.unwrap_or(toks.len())]);
    let name = match name.first()?.t {
        Token::Open('{') => bare(name)?,
        _ if braces => return None,
        _ => name,
    };
    if name.is_empty() {
        return None;
    }
    let rest = match comma {
        Some(c) => {
            let rest = trim(&toks[c + 1..]);
            Some(match rest.first() {
                Some(t) if t.t == Token::Open('{') => bare(rest)?,
                _ => rest,
            })
        }
        None => None,
    };
    Some((name, rest))
}
fn trim<'a, 's>(mut toks: &'a [Tok<'s>]) -> &'a [Tok<'s>] {
    while let [first, rest @ ..] = toks {
        if first.t != Token::White {
            break;
        }
        toks = rest;
    }
    while let [rest @ .., last] = toks {
        if last.t != Token::White {
            break;
        }
        toks = rest;
    }
    toks
}
/// What is within braces, if there is nothing beside them.
fn bare<'a, 's>(toks: &'a [Tok<'s>]) -> Option<&'a [Tok<'s>]> {
    let end = close_of(toks, 0);
    (end + 1 >= toks.len()).then(|| trim(&toks[1..end.min(toks.len())]))
}

/// A text with everything put in.
pub fn fill(text: &str, look: &mut dyn FnMut(&str) -> Look) -> Result<String, Stop> {
    let toks = kobo_dom::token::all(text);
    let mut out = Built::default();
    put(text, &toks, 0, look, &mut out)?;
    Ok(out.text)
}
/// The custom properties that a text may ask for, whatever others have to say.
/// `None` where one of them says which.
pub fn names(text: &str) -> Option<Vec<Rc<str>>> {
    let toks = kobo_dom::token::all(text);
    let mut out: Vec<Rc<str>> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        match &t.t {
            Token::Function(f) if is_later(f) => {
                let mut rest = toks[i + 1..].iter();
                let first = rest.find(|t| t.t != Token::White);
                if !first.is_some_and(|t| matches!(t.t, Token::Ident(_))) {
                    return None;
                }
            }
            Token::Ident(n) if n.starts_with("--") => {
                let n: &str = n;
                if out.iter().all(|o| **o != *n) {
                    out.push(n.into());
                }
            }
            _ => {}
        }
    }
    Some(out)
}
#[derive(Default)]
struct Built {
    text: String,
    /// Where the last token begins that stands at the end.
    last: usize,
    circle: bool,
}
impl Built {
    /// Adds tokens as they were written. Where two would become one, a
    /// comment keeps them apart.
    fn add(&mut self, text: &str, toks: &[Tok]) {
        let (Some(a), Some(b)) = (toks.first(), toks.last()) else {
            return;
        };
        let before = &self.text[self.last..];
        if tokens(before).last().is_some_and(|t| clash(&t.t, &a.t)) {
            self.text.push_str("/**/");
        }
        let start = self.text.len();
        self.text.push_str(&text[a.from..b.to]);
        self.last = start + b.from - a.from;
    }
}
fn put(
    text: &str,
    toks: &[Tok],
    depth: usize,
    look: &mut dyn FnMut(&str) -> Look,
    out: &mut Built,
) -> Result<(), Stop> {
    if depth > 64 || out.text.len() > LARGEST {
        return Err(Stop::Nothing);
    }
    let mut done = 0;
    let mut i = 0;
    while i < toks.len() {
        let name = match &toks[i].t {
            Token::Function(f) if is_later(f) => f,
            _ => {
                i += 1;
                continue;
            }
        };
        out.add(text, &toks[done..i]);
        let end = close_of(toks, i);
        let (what, rest) = arguments(&toks[i + 1..end]).ok_or(Stop::Nothing)?;
        done = (end + 1).min(toks.len());
        i = done;
        let whole;
        let what = match what {
            [Tok {
                t: Token::Ident(n), ..
            }] => Some(&**n),
            more => {
                let mut inner = Built::default();
                match put(text, more, depth + 1, look, &mut inner) {
                    Err(Stop::Nothing) => None,
                    Err(e) => return Err(e),
                    Ok(()) => {
                        whole = inner.text;
                        match tokens(&whole).as_slice() {
                            [Tok {
                                t: Token::Ident(_), ..
                            }] => Some(whole.trim()),
                            _ => None,
                        }
                    }
                }
            }
        };
        let own = match what {
            Some(n) if name.eq_ignore_ascii_case("var") => {
                if n.starts_with("--") && n.len() > 2 {
                    look(n)
                } else {
                    Look::Missing
                }
            }
            // No part of the screen is covered here.
            Some(n) if n.starts_with("safe-area-inset-") => Look::Is("0px".into()),
            _ => Look::Missing,
        };
        match (own, rest) {
            (Look::Is(v), _) => {
                let all = kobo_dom::token::all(&v);
                out.add(&v, trim(&all));
            }
            (Look::Later(n), _) => return Err(Stop::Needs(n)),
            (Look::Circle, _) => out.circle = true,
            (Look::Missing, _) if out.circle => {}
            (Look::Missing, Some(rest)) => put(text, rest, depth + 1, look, out)?,
            (Look::Missing, None) => return Err(Stop::Nothing),
        }
    }
    out.add(text, &toks[done..]);
    if out.text.len() > LARGEST {
        return Err(Stop::Nothing);
    }
    Ok(())
}
/// Whether two tokens would be read as something else side by side.
fn clash(a: &Token, b: &Token) -> bool {
    use Token::*;
    let word = matches!(b, Ident(_) | Function(_) | Url(_) | BadUrl);
    let amount = matches!(b, Number(_) | Percent(_) | Dimension(..));
    let minus = matches!(b, Delim('-'));
    match a {
        Ident(_) => word || amount || minus || matches!(b, Cdc | Open('(')),
        At(_) | Hash(..) | Dimension(..) => word || amount || minus || *b == Cdc,
        Delim('#') => word || amount || minus,
        Delim('-') => word || amount || minus || *b == Cdc,
        Number(_) => word || amount || matches!(b, Delim('%') | Cdc),
        Delim('@') => word || minus || *b == Cdc,
        Delim('.' | '+') => amount,
        Delim('/') => matches!(b, Delim('*')),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{fill, Look};

    fn filled(text: &str) -> Option<String> {
        let mut look = |n: &str| match n {
            "--a" => Look::Is("foo".into()),
            "--other" => Look::Is("--a".into()),
            "--none" => Look::Is("".into()),
            _ => Look::Missing,
        };
        fill(text, &mut look).ok()
    }

    #[test]
    fn a_comment_keeps_two_words_apart_that_stood_in_different_places() {
        assert_eq!(filled("var(--a)var(--a)").as_deref(), Some("foo/**/foo"));
        assert_eq!(filled("var(--a) , 1px").as_deref(), Some("foo , 1px"));
    }
    #[test]
    fn a_text_tells_which_properties_it_may_ask_for() {
        let names = |t: &str| super::names(t).map(|all| all.join(" "));
        assert_eq!(
            names("1s var( --a, var(--b)) VAR(--\\63 )").as_deref(),
            Some("--a --b --c")
        );
        assert_eq!(names("slide 1s").as_deref(), Some(""));
        assert_eq!(names("var(var(--a))"), None);
    }
    #[test]
    fn what_to_take_instead_counts_only_when_there_is_nothing() {
        assert_eq!(filled("var(--b, var(--a))").as_deref(), Some("foo"));
        assert_eq!(filled("var(--b,)").as_deref(), Some(""));
        assert_eq!(filled("var(--b, {x, y})").as_deref(), Some("x, y"));
        assert_eq!(filled("var(--b)"), None);
    }
    #[test]
    fn a_name_may_come_from_another_property() {
        assert_eq!(filled("var(var(--other))").as_deref(), Some("foo"));
        assert_eq!(filled("var({--a})").as_deref(), Some("foo"));
        assert_eq!(filled("var(var(--a), 3px)").as_deref(), Some("3px"));
    }
}

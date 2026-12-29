//! Custom properties that have been given a type, with `@property` or by a
//! script.

use super::grammar::{self, Out};
use super::value::{self, Cur};
use kobo_dom::token::Token;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct Registered {
    pub name: String,
    pub syntax: String,
    pub inherits: bool,
    pub initial: Option<String>,
    /// What addresses in that start from.
    pub base: Rc<str>,
}

const TYPES: &[(&str, &str)] = &[
    ("length", "<length>"),
    ("number", "<number>"),
    ("percentage", "<percent>"),
    ("length-percentage", "<lp>"),
    ("string", "<string>"),
    ("color", "<color>"),
    ("image", "<image>"),
    ("url", "<url>"),
    ("integer", "<integer>"),
    ("angle", "<angle>"),
    ("time", "<time>"),
    ("resolution", "<resolution>"),
    ("transform-function", "<transform>"),
    ("transform-list", "<transform>+"),
    ("custom-ident", "<ident>"),
];

enum One {
    Type(&'static str),
    Word(String),
}
struct Part {
    what: One,
    /// `+` or `#` behind it.
    many: Option<char>,
}
/// A syntax as `@property` writes it, `None` for one that says nothing.
fn syntax(s: &str) -> Option<Option<Vec<Part>>> {
    let s = s.trim();
    if s == "*" {
        return Some(None);
    }
    let mut out = Vec::new();
    for p in s.split('|') {
        let mut p = p.trim();
        let mut many = None;
        if let Some(c) = p.chars().last().filter(|c| "+#".contains(*c)) {
            many = Some(c);
            p = &p[..p.len() - 1];
        }
        let what = if let Some(t) = p.strip_prefix('<').and_then(|p| p.strip_suffix('>')) {
            let t = TYPES.iter().find(|x| x.0 == t)?;
            if t.0 == "transform-list" && many.is_some() {
                return None;
            }
            One::Type(t.1)
        } else {
            match &value::tokens(p)[..] {
                [t] => match &t.t {
                    Token::Ident(s) if !grammar::is_wide(s) && *s != "default" => {
                        One::Word(s.to_string())
                    }
                    _ => return None,
                },
                _ => return None,
            }
        };
        out.push(Part { what, many });
    }
    Some(Some(out))
}

/// What a value turned out to be, for what it comes to at an element.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Is {
    /// Words stay as they are, even those that name a color.
    Word,
    /// So do texts and addresses.
    Text,
    Picture,
    /// These have no part of a whole.
    Whole,
    Other,
}
/// Whether this is a syntax.
pub fn is_syntax(s: &str) -> bool {
    syntax(s).is_some()
}
/// A value in the spelling of a syntax, `None` if it does not fit.
pub fn read(s: &str, text: &str) -> Option<(String, Is)> {
    match syntax(s)? {
        None => Some((text.into(), Is::Text)),
        Some(parts) => read_by(&parts, text).map(|r| (r.0.join(r.2), r.1)),
    }
}
/// Whether a syntax and the value it starts with are good.
#[allow(clippy::result_unit_err)]
pub fn check(s: &str, initial: Option<&str>) -> Result<(), ()> {
    let Some(parts) = syntax(s).ok_or(())? else {
        return Ok(());
    };
    let initial = initial.ok_or(())?;
    let text = read_by(&parts, initial).ok_or(())?.0.join(" ");
    // What it starts with may hang on nothing.
    let toks = value::tokens(&text);
    let hangs = toks.iter().any(|t| match &t.t {
        Token::Dimension(_, u) => {
            let is_still = |u: &str| {
                let of_window = |u: &str| u.starts_with('v') || u[1..].starts_with('v');
                matches!(u, "px" | "cm" | "mm" | "q" | "in" | "pt" | "pc") || of_window(u)
            };
            value::unit(u).is_some_and(|(u, k)| k == value::Kind::Length && !is_still(u))
        }
        Token::Function(f) => super::fill::is_later(f) || super::fill::is_count(f),
        _ => false,
    });
    if hangs {
        return Err(());
    }
    Ok(())
}
/// Each value of a list, and what stands between them.
type Items = (Vec<String>, Is, &'static str);
fn read_by(parts: &[Part], text: &str) -> Option<Items> {
    let toks = value::tokens(text);
    // Where another box is hangs on the property that says it.
    if toks
        .iter()
        .any(|t| matches!(&t.t, Token::Function(f) if value::is_far(f)))
    {
        return None;
    }
    for p in parts {
        let mut cur = Cur::new(&toks);
        let mut all: Vec<Out> = Vec::new();
        loop {
            let o = match &p.what {
                One::Type(t) => grammar::read(&grammar::grammar(t), &mut cur),
                One::Word(w) => match cur.next() {
                    Some(Token::Ident(s)) if **s == **w => Some(Out {
                        words: vec![grammar::escaped(w)],
                        parts: vec![],
                    }),
                    _ => None,
                },
            };
            let Some(o) = o else { break };
            all.push(o);
            if cur.done() {
                let sep = if p.many == Some('#') { ", " } else { " " };
                let all: Vec<String> = all.iter().map(Out::text).collect();
                let is = match &p.what {
                    One::Word(_) | One::Type("<ident>") => Is::Word,
                    One::Type("<string>" | "<url>") => Is::Text,
                    One::Type("<image>") => Is::Picture,
                    One::Type("<integer>") => Is::Whole,
                    One::Type(_) => Is::Other,
                };
                return Some((all, is, sep));
            }
            match p.many {
                Some('#') if !cur.take(&Token::Comma) => break,
                None => break,
                _ => {}
            }
        }
    }
    None
}
impl Registered {
    /// The value in the spelling of its type, `None` if it does not fit.
    pub fn read(&self, text: &str) -> Option<(String, Is)> {
        read(&self.syntax, text)
    }
    /// The parts of a value, one unless it is a list.
    pub fn items(&self, text: &str) -> Option<(Vec<String>, Is)> {
        let (all, is, _) = read_by(&syntax(&self.syntax)??, text)?;
        Some((all, is))
    }
    pub fn is_open(&self) -> bool {
        self.syntax.trim() == "*"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_says_which_values_fit() {
        let r = |s: &str| Registered {
            name: "--a".into(),
            syntax: s.into(),
            inherits: true,
            initial: None,
            base: "".into(),
        };
        assert_eq!(r("<length>").read("1PX").unwrap().0, "1px");
        assert_eq!(r("<length>").read("red"), None);
        assert_eq!(
            r("<color>#").read("red,#fff").unwrap().0,
            "red, rgb(255, 255, 255)"
        );
        assert_eq!(r("big | <number>+").read("1 2").unwrap().0, "1 2");
        assert_eq!(r("red | <color>").read("red").unwrap().1, Is::Word);
        assert_eq!(check("<length>", Some("1em")), Err(()));
        assert_eq!(check("<length>", None), Err(()));
        assert_eq!(check("*", None), Ok(()));
        assert_eq!(check("<nothing>", Some("1px")), Err(()));
    }
}

//! Custom properties that have been given a type, with `@property` or by a
//! script.

use super::grammar::{self, Out};
use super::value::{self, Cur};
use kobo_dom::token::{Tok, Token};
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
    let parts = syntax(s).ok_or(())?;
    // Without a value to start with it has none until one is said.
    let Some(initial) = initial else {
        return Ok(());
    };
    let Some(parts) = parts else {
        let is_later = |t: &Tok| matches!(&t.t, Token::Function(f) if super::fill::is_later(f));
        return match value::tokens(initial).iter().any(is_later) {
            true => Err(()),
            false => Ok(()),
        };
    };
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
/// What a rule says that has all of it in one line: a type, a colon and the
/// value it starts with. Any of these may be missing.
pub fn in_short(text: &str) -> Option<(String, Option<String>)> {
    let mut depth = 0usize;
    let mut colon = None;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '!' if depth == 0 => return None,
            ':' if depth == 0 && colon.is_none() => colon = Some(i),
            _ => {}
        }
    }
    let (kind, initial) = match colon {
        Some(i) => (&text[..i], Some(text[i + 1..].trim().to_string())),
        None => (text, None),
    };
    let kind = kind.trim();
    let inner = kind.get(..5).filter(|w| w.eq_ignore_ascii_case("type("));
    let syntax = match inner {
        Some(_) => kind[5..].strip_suffix(')')?.trim(),
        None if kind.is_empty() => "*",
        // Several kinds need the word around them, and so do plain words.
        None if kind.starts_with('<') && !kind.contains('|') => kind,
        None => return None,
    };
    is_syntax(syntax).then(|| (syntax.to_string(), initial))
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
        // Without one it has no value until one is said.
        assert_eq!(check("<length>", None), Ok(()));
        assert_eq!(check("*", Some("var(--b)")), Err(()));
        assert_eq!(check("*", None), Ok(()));
        assert_eq!(check("<nothing>", Some("1px")), Err(()));
    }
    #[test]
    fn a_rule_may_say_its_type_and_its_first_value_in_one_line() {
        let is = |t: &str| in_short(t).map(|(s, i)| format!("{s}/{}", i.unwrap_or("-".into())));
        assert_eq!(is("<length> : 10px").unwrap(), "<length>/10px");
        assert_eq!(
            is("type( <length> | auto ): auto").unwrap(),
            "<length> | auto/auto"
        );
        assert_eq!(is(": one, two").unwrap(), "*/one, two");
        assert_eq!(is("").unwrap(), "*/-");
        for bad in [
            "a | b",
            "<nothing>: 1",
            ": red !important",
            "\"<length>\": 1px",
        ] {
            assert_eq!(is(bad), None, "{bad}");
        }
    }
}

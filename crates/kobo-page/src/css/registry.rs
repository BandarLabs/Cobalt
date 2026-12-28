//! Custom properties that have been given a type, with `@property` or by a
//! script.

use super::grammar::{self, Out};
use super::value::{self, Cur};
use kobo_dom::token::Token;

#[derive(Clone, Debug, PartialEq)]
pub struct Registered {
    pub name: String,
    pub syntax: String,
    pub inherits: bool,
    pub initial: Option<String>,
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

/// Whether a syntax and the value it starts with are good.
#[allow(clippy::result_unit_err)]
pub fn check(s: &str, initial: Option<&str>) -> Result<(), ()> {
    let Some(parts) = syntax(s).ok_or(())? else {
        return Ok(());
    };
    let initial = initial.ok_or(())?;
    let text = read_by(&parts, initial).ok_or(())?;
    // What it starts with may hang on nothing.
    let toks = value::tokens(&text);
    let hangs = toks.iter().any(|t| match &t.t {
        Token::Dimension(_, u) => {
            let still = ["px", "cm", "mm", "q", "in", "pt", "pc"];
            value::unit(u).is_some_and(|(u, k)| k == value::Kind::Length && !still.contains(&u))
        }
        Token::Function(f) => f.eq_ignore_ascii_case("var"),
        _ => false,
    });
    if hangs {
        return Err(());
    }
    Ok(())
}
fn read_by(parts: &[Part], text: &str) -> Option<String> {
    let toks = value::tokens(text);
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
                return Some(all.join(sep));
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
    pub fn read(&self, text: &str) -> Option<String> {
        match syntax(&self.syntax)? {
            None => Some(text.into()),
            Some(parts) => read_by(&parts, text),
        }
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
        };
        assert_eq!(r("<length>").read("1PX").as_deref(), Some("1px"));
        assert_eq!(r("<length>").read("red"), None);
        assert_eq!(
            r("<color>#").read("red,#fff").as_deref(),
            Some("red, rgb(255, 255, 255)")
        );
        assert_eq!(r("big | <number>+").read("1 2").as_deref(), Some("1 2"));
        assert_eq!(r("big | <number>+").read("big").as_deref(), Some("big"));
        assert_eq!(check("<length>", Some("1em")), Err(()));
        assert_eq!(check("<length>", None), Err(()));
        assert_eq!(check("*", None), Ok(()));
        assert_eq!(check("<nothing>", Some("1px")), Err(()));
    }
}

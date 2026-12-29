//! What an address in a style sheet says of how its file is to be asked for:
//! `url("a.png" cross-origin(anonymous) integrity("sha256-..."))`.

use super::value::Cur;
use kobo_dom::token::{write_string, Token};

/// Each of them at most once, in the order in which they are written down.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Asking {
    /// `anonymous` or `use-credentials`.
    pub across: Option<String>,
    pub integrity: Option<String>,
    /// How much of the address of the page is told.
    pub policy: Option<&'static str>,
}
impl Asking {
    /// Reads all that is left behind the address. `None` where something else
    /// stands there.
    pub fn read(cur: &mut Cur) -> Option<Asking> {
        let mut out = Asking::default();
        while !cur.done() {
            let name = cur.function()?;
            let mut inner = cur.enter()?;
            let is_new = match (&*name, inner.next()?) {
                ("cross-origin", Token::Ident(s)) => {
                    let s = s.to_ascii_lowercase();
                    let is_known = matches!(&*s, "anonymous" | "use-credentials");
                    is_known && out.across.replace(s).is_none()
                }
                ("integrity", Token::Str(s)) => out.integrity.replace(s.to_string()).is_none(),
                ("referrer-policy", Token::Ident(s)) => {
                    let known = crate::reflect::REFERRER.say(Some(&(&**s).into()))?;
                    let is_one = !known.is_empty() && known.eq_ignore_ascii_case(s);
                    is_one && out.policy.replace(known).is_none()
                }
                _ => return None,
            };
            if !is_new || !inner.done() {
                return None;
            }
        }
        Some(out)
    }
    /// The same in its usual spelling, with a space before each.
    pub fn text(&self) -> String {
        let mut out = String::new();
        if let Some(s) = &self.across {
            out += &format!(" cross-origin({s})");
        }
        if let Some(s) = &self.integrity {
            out += " integrity(";
            write_string(&mut out, s);
            out.push(')');
        }
        if let Some(s) = &self.policy {
            out += &format!(" referrer-policy({s})");
        }
        out
    }
}

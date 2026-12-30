//! How the files of a module are asked for. What a script element says of its
//! own file also goes for all that the script imports, now or later, so it is
//! handed on from one module to the next.

use crate::net::Request;
use crate::page::Page;
use kobo_dom::{local_name, NodeId, Text};

/// Which servers are to know who asks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Known {
    #[default]
    Own,
    All,
    None,
}
impl Known {
    /// What `crossorigin` says, if it is there.
    pub fn of(across: Option<&str>) -> Known {
        match across {
            Some(how) if how.trim().eq_ignore_ascii_case("use-credentials") => Known::All,
            _ => Known::Own,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct How {
    pub known: Known,
    /// What servers are told of the script that wants the file. Empty when that
    /// goes by the page.
    pub policy: &'static str,
}
impl How {
    /// What a script element says of its file.
    pub fn of_element(p: &Page, n: NodeId) -> How {
        let across = p.dom.attr(n, &local_name!("crossorigin")).map(Text::to_str);
        How {
            known: Known::of(across.as_deref()),
            policy: crate::fetch::policy::of_element(p, n),
        }
    }
    /// For what a module imports, whose server may have the last word on what
    /// others hear of it.
    pub fn after(self, headers: &[(String, String)]) -> How {
        How {
            policy: crate::fetch::policy::of_answer(headers).unwrap_or(self.policy),
            ..self
        }
    }
    /// The engine keeps no more than a number with a script, and 0 for one of
    /// which nothing is said.
    pub fn number(self) -> u32 {
        let names = crate::fetch::policy::NAMES;
        let policy = names.iter().position(|n| *n == self.policy).unwrap_or(0);
        policy as u32 * 3 + self.known as u32
    }
    pub fn numbered(number: u32) -> How {
        let policy = crate::fetch::policy::NAMES.get(number as usize / 3);
        How {
            known: match number % 3 {
                1 => Known::All,
                2 => Known::None,
                _ => Known::Own,
            },
            policy: policy.copied().unwrap_or(""),
        }
    }
    /// `from` is the address of the script that wants it, or empty when it is
    /// the page itself.
    pub(super) fn say_in(self, request: &mut Request, from: &str) {
        request.across("");
        request.credentials = self.known != Known::None;
        request.includes = self.known == Known::All;
        request.policy = self.policy;
        request.told = from.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_of_a_script_comes_back_from_its_number() {
        assert_eq!(How::default().number(), 0);
        for &policy in crate::fetch::policy::NAMES {
            for known in [Known::Own, Known::All, Known::None] {
                let how = How { known, policy };
                assert_eq!(How::numbered(how.number()), how);
            }
        }
    }
    #[test]
    fn a_server_has_the_last_word_on_what_the_imports_of_its_module_tell() {
        let how = How {
            known: Known::All,
            policy: "origin",
        };
        assert_eq!(how.after(&[]), how);
        let says = [("Referrer-Policy".to_string(), "no-referrer".to_string())];
        assert_eq!(how.after(&says).policy, "no-referrer");
        assert_eq!(how.after(&says).known, Known::All);
    }
}

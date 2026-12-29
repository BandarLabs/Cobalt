//! `No-Vary-Search`: which parts of a query make no difference to a page, so
//! that an answer to one address will do for another.

use super::fields::{dictionary, Item, Member};
use crate::url::{parse_form, percent_decode, Url};

#[derive(Clone, Debug, PartialEq)]
enum Matter {
    All,
    /// All but these.
    Except(Vec<String>),
    /// These and no others.
    Only(Vec<String>),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Varies {
    matter: Matter,
    /// It makes a difference which comes first.
    is_ordered: bool,
}
impl Default for Varies {
    fn default() -> Varies {
        Varies {
            matter: Matter::All,
            is_ordered: true,
        }
    }
}
impl Varies {
    /// What is written wrongly says nothing, and then every part counts.
    pub fn read(text: &str) -> Varies {
        dictionary(text).and_then(Varies::of).unwrap_or_default()
    }
    pub fn of_headers(headers: &[(String, String)]) -> Varies {
        let own = headers.iter();
        let own = own.filter(|h| h.0.eq_ignore_ascii_case("no-vary-search"));
        let all: Vec<&str> = own.map(|h| &*h.1).collect();
        Varies::read(&all.join(", "))
    }
    fn of(all: Vec<(String, Member)>) -> Option<Varies> {
        let mut out = Varies::default();
        let get = |name: &str| all.iter().find(|m| m.0 == name).map(|m| &m.1);
        match get("key-order") {
            None => {}
            Some(Member::One(Item::Bool(is_free))) => out.is_ordered = !is_free,
            Some(_) => return None,
        }
        let is_none = match get("params") {
            None | Some(Member::One(Item::Bool(false))) => false,
            Some(Member::One(Item::Bool(true))) => {
                out.matter = Matter::Only(Vec::new());
                true
            }
            Some(Member::Several(names)) => {
                out.matter = Matter::Except(keys(names)?);
                false
            }
            Some(_) => return None,
        };
        match get("except") {
            None => {}
            Some(Member::Several(names)) if is_none => out.matter = Matter::Only(keys(names)?),
            // Exceptions are to a rule for all.
            Some(_) => return None,
        }
        Some(out)
    }
    /// Whether what is at one address is at the other too.
    pub fn are_same(&self, a: &Url, b: &Url) -> bool {
        let place = |u: &Url| {
            let mut u = u.clone();
            (u.query, u.fragment) = (None, None);
            u.href()
        };
        if place(a) != place(b) {
            return false;
        }
        if *self == Varies::default() {
            return a.query == b.query;
        }
        self.kept(a) == self.kept(b)
    }
    fn kept(&self, u: &Url) -> Vec<(String, String)> {
        let mut all = parse_form(u.query.as_deref().unwrap_or("").as_bytes());
        all.retain(|(name, _)| match &self.matter {
            Matter::All => true,
            Matter::Except(names) => !names.contains(name),
            Matter::Only(names) => names.contains(name),
        });
        if !self.is_ordered {
            // Two with one name still come one after the other.
            all.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
        }
        all
    }
}
/// Names as they are in a query, where a space can be a plus.
fn keys(all: &[Item]) -> Option<Vec<String>> {
    let read = |i: &Item| match i {
        Item::Text(t) => {
            let bytes = percent_decode(t.replace('+', " ").as_bytes());
            Some(String::from_utf8_lossy(&bytes).into_owned())
        }
        _ => None,
    };
    all.iter().map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn are_same(header: &str, a: &str, b: &str) -> bool {
        let read = |q: &str| Url::parse(&format!("https://a.example/x{q}"), None);
        let (Some(a), Some(b)) = (read(a), read(b)) else {
            return false;
        };
        Varies::read(header).are_same(&a, &b)
    }

    #[test]
    fn without_a_header_every_part_of_a_query_counts() {
        assert!(are_same("", "?a=1", "?a=1"));
        assert!(!are_same("", "?a=1", "?a=2"));
        assert!(!are_same("", "?a=1&b=2", "?b=2&a=1"));
        assert!(!are_same("", "", "?"));
    }
    #[test]
    fn a_page_can_say_which_parts_make_no_difference() {
        assert!(are_same("params=(\"a\")", "?a=1&b=2", "?b=2&a=3"));
        assert!(!are_same("params=(\"a\")", "?b=1", "?b=2"));
        assert!(are_same("params", "?a=1", "?b=2&c"));
        assert!(are_same("params, except=(\"b\")", "?a=1&b=2", "?b=2"));
        assert!(!are_same("params, except=(\"b\")", "?b=1", "?b=2"));
        assert!(are_same(
            "params=(\"a+b\" \"%C3%A9\")",
            "?a%20b=1",
            "?%C3%A9=2"
        ));
    }
    #[test]
    fn the_order_can_be_of_no_matter() {
        assert!(are_same("key-order", "?a=1&b=2&a=3", "?b=2&a=1&a=3"));
        assert!(!are_same("key-order", "?a=1&a=3", "?a=3&a=1"));
        assert!(!are_same("key-order=?0", "?a=1&b=2", "?b=2&a=1"));
    }
    #[test]
    fn a_header_that_makes_no_sense_says_nothing() {
        for wrong in [
            "params=1",
            "params=(a)",
            "except=(\"a\")",
            "params=(\"a\"), except=(\"b\")",
            "params, except",
            "key-order=(\"a\")",
            "params=(\"a\"),",
        ] {
            assert_eq!(Varies::read(wrong), Varies::default(), "{wrong}");
        }
    }
}

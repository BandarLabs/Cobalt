//! Headers that are written as structured fields: words, texts, numbers and
//! lists of them, all with parameters.
//!
//! Every newer header of a site's rules is written so. One wrong sign makes the
//! whole header say nothing, which is what the standard asks for: half of a rule
//! could mean something else than all of it.

/// A value without its parameters.
#[derive(Clone, Debug, PartialEq)]
pub enum Bare {
    Number(f64),
    Text(String),
    Word(String),
    /// Bytes in base64, as they are written.
    Bytes(String),
    Truth(bool),
}
impl Bare {
    pub fn text(&self) -> Option<&str> {
        match self {
            Bare::Text(t) => Some(t),
            _ => None,
        }
    }
    pub fn word(&self) -> Option<&str> {
        match self {
            Bare::Word(t) => Some(t),
            _ => None,
        }
    }
}
pub type Params = Vec<(String, Bare)>;
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub bare: Bare,
    pub params: Params,
}
/// What a list or a dictionary holds: one value, or several in brackets.
#[derive(Clone, Debug, PartialEq)]
pub enum Member {
    One(Item),
    Many(Vec<Item>, Params),
}
impl Member {
    pub fn params(&self) -> &Params {
        match self {
            Member::One(i) => &i.params,
            Member::Many(_, params) => params,
        }
    }
    /// All its values, one after the other.
    pub fn items(&self) -> &[Item] {
        match self {
            Member::One(i) => std::slice::from_ref(i),
            Member::Many(all, _) => all,
        }
    }
}
/// The value of a parameter.
pub fn param<'p>(params: &'p Params, name: &str) -> Option<&'p Bare> {
    params.iter().find(|p| p.0 == name).map(|p| &p.1)
}

/// All headers of a name as one, as they count when there are several.
pub fn joined(headers: &[(String, String)], name: &str) -> Option<String> {
    let mut all = headers
        .iter()
        .filter(|h| h.0.eq_ignore_ascii_case(name))
        .map(|h| h.1.as_str());
    let mut out = all.next()?.to_string();
    for more in all {
        out.push_str(", ");
        out.push_str(more);
    }
    Some(out)
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}
impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }
    fn next(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.at += 1;
        Some(b)
    }
    fn takes(&mut self, b: u8) -> bool {
        let is = self.peek() == Some(b);
        self.at += usize::from(is);
        is
    }
    fn skip(&mut self, blanks: &[u8]) {
        while self.peek().is_some_and(|b| blanks.contains(&b)) {
            self.at += 1;
        }
    }
    /// As many signs as fit, as text. They are all plain ASCII.
    fn run(&mut self, fits: impl Fn(u8) -> bool) -> String {
        let from = self.at;
        while self.peek().is_some_and(&fits) {
            self.at += 1;
        }
        let run = self.text.get(from..self.at).unwrap_or_default();
        run.iter().map(|&b| char::from(b)).collect()
    }
    fn name(&mut self) -> Option<String> {
        let first = self.peek()?;
        (first.is_ascii_lowercase() || first == b'*').then(|| {
            self.run(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'.' | b'*')
            })
        })
    }
    fn bare(&mut self) -> Option<Bare> {
        match self.peek()? {
            b'"' => self.text().map(Bare::Text),
            b':' => {
                self.at += 1;
                let bytes =
                    self.run(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
                self.takes(b':').then_some(Bare::Bytes(bytes))
            }
            b'?' => {
                self.at += 1;
                match self.next()? {
                    b'1' => Some(Bare::Truth(true)),
                    b'0' => Some(Bare::Truth(false)),
                    _ => None,
                }
            }
            b'@' => {
                self.at += 1;
                self.number()
            }
            b'-' | b'0'..=b'9' => self.number(),
            b if b.is_ascii_alphabetic() || b == b'*' => {
                let is_part =
                    |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~:/".contains(&b);
                Some(Bare::Word(self.run(is_part)))
            }
            _ => None,
        }
    }
    fn text(&mut self) -> Option<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            match self.next()? {
                b'"' => return Some(out),
                b'\\' => {
                    let b = self.next().filter(|b| matches!(b, b'"' | b'\\'))?;
                    out.push(char::from(b));
                }
                b @ 0x20..=0x7e => out.push(char::from(b)),
                _ => return None,
            }
        }
    }
    fn number(&mut self) -> Option<Bare> {
        let is_below = self.takes(b'-');
        let whole = self.run(|b| b.is_ascii_digit());
        if whole.is_empty() || whole.len() > 15 {
            return None;
        }
        let mut all = whole;
        if self.takes(b'.') {
            let part = self.run(|b| b.is_ascii_digit());
            if part.is_empty() || part.len() > 3 || all.len() > 12 {
                return None;
            }
            all = format!("{all}.{part}");
        }
        let n: f64 = all.parse().ok()?;
        Some(Bare::Number(if is_below { -n } else { n }))
    }
    fn params(&mut self) -> Option<Params> {
        let mut all = Params::new();
        while self.takes(b';') {
            self.skip(b" ");
            let name = self.name()?;
            let value = match self.takes(b'=') {
                true => self.bare()?,
                false => Bare::Truth(true),
            };
            put(&mut all, name, value);
        }
        Some(all)
    }
    fn item(&mut self) -> Option<Item> {
        let bare = self.bare()?;
        let params = self.params()?;
        Some(Item { bare, params })
    }
    fn member(&mut self) -> Option<Member> {
        if !self.takes(b'(') {
            return self.item().map(Member::One);
        }
        let mut all = Vec::new();
        loop {
            self.skip(b" ");
            if self.takes(b')') {
                return Some(Member::Many(all, self.params()?));
            }
            all.push(self.item()?);
            if !matches!(self.peek(), Some(b' ' | b')')) {
                return None;
            }
        }
    }
    /// What stands between two members: `Some(false)` at the end of all.
    fn goes_on(&mut self) -> Option<bool> {
        self.skip(b" \t");
        if self.peek().is_none() {
            return Some(false);
        }
        if !self.takes(b',') {
            return None;
        }
        self.skip(b" \t");
        self.peek().map(|_| true)
    }
}
/// Of two with one name the last counts.
fn put<T>(all: &mut Vec<(String, T)>, name: String, value: T) {
    match all.iter_mut().find(|x| x.0 == name) {
        Some(x) => x.1 = value,
        None => all.push((name, value)),
    }
}
fn reader(text: &str) -> Reader<'_> {
    Reader {
        text: text.trim_matches(' ').as_bytes(),
        at: 0,
    }
}

/// A header that is one value.
pub fn item(text: &str) -> Option<Item> {
    let mut r = reader(text);
    let item = r.item()?;
    r.peek().is_none().then_some(item)
}
pub fn list(text: &str) -> Option<Vec<Member>> {
    let mut r = reader(text);
    let mut all = Vec::new();
    if r.peek().is_none() {
        return Some(all);
    }
    loop {
        all.push(r.member()?);
        if !r.goes_on()? {
            return Some(all);
        }
    }
}
pub fn dictionary(text: &str) -> Option<Vec<(String, Member)>> {
    let mut r = reader(text);
    let mut all = Vec::new();
    if r.peek().is_none() {
        return Some(all);
    }
    loop {
        let name = r.name()?;
        let member = match r.takes(b'=') {
            true => r.member()?,
            false => Member::One(Item {
                bare: Bare::Truth(true),
                params: r.params()?,
            }),
        };
        put(&mut all, name, member);
        if !r.goes_on()? {
            return Some(all);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dictionary_gives_each_name_its_last_value() {
        let all = dictionary("a=\"x\\\"y\", b=(self \"https://a.test\");c=1, a=?0, d").unwrap();
        assert_eq!(all.len(), 3);
        let of = |name: &str| all.iter().find(|x| x.0 == name).map(|x| &x.1).unwrap();
        assert_eq!(of("a").items()[0].bare, Bare::Truth(false));
        assert_eq!(of("d").items()[0].bare, Bare::Truth(true));
        let b = of("b");
        assert_eq!(b.items()[0].bare.word(), Some("self"));
        assert_eq!(b.items()[1].bare.text(), Some("https://a.test"));
        assert_eq!(param(b.params(), "c"), Some(&Bare::Number(1.0)));
    }

    #[test]
    fn a_list_has_its_members_in_order() {
        let all = list(r#" "a", word;x=1 ,("b" "c\"");q , ?0"#).expect("a list");
        let of = |i: usize| -> Vec<&Bare> { all[i].items().iter().map(|x| &x.bare).collect() };
        let text = |s: &str| Bare::Text(s.into());
        assert_eq!(all.len(), 4);
        assert_eq!(of(0), [&text("a")]);
        assert_eq!(of(1), [&Bare::Word("word".into())]);
        assert_eq!(of(2), [&text("b"), &text("c\"")]);
        assert!(matches!(all[2], Member::Many(..)));
        assert_eq!(of(3), [&Bare::Truth(false)]);
        assert_eq!(list(""), Some(Vec::new()));
    }

    #[test]
    fn one_wrong_sign_makes_the_whole_say_nothing() {
        for text in [
            "a=",
            "a=1,",
            "A=1",
            "a=\"x",
            "a=(1 2",
            "a=1 b=2",
            "a=(1\"x\")",
        ] {
            assert_eq!(dictionary(text), None, "{text}");
        }
        assert_eq!(dictionary(""), Some(Vec::new()));
        assert_eq!(item("a b"), None);
        assert_eq!(item(" a;b=\"c\" ").unwrap().bare.word(), Some("a"));
        for text in ["\"a\" \"b\"", "(\"a\"", "-", "\"\u{e9}\"", "?2"] {
            assert_eq!(list(text), None, "{text}");
        }
        assert_eq!(list("a, (b c), 1.5").unwrap().len(), 3);
        assert_eq!(list("a, "), None);
    }
}

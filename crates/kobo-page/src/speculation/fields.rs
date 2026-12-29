//! Reads headers that are written as lists and dictionaries, for which there is
//! one grammar: words, texts in quotes, numbers and yes or no, each with
//! parameters that nobody here asks for.

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Bool(bool),
    Text(String),
    /// A number, a word or bytes.
    Other,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Member {
    One(Item),
    Several(Vec<Item>),
}

/// The members of a list. `None` when any of it is written wrongly, as nobody
/// can tell then what the rest was to mean.
pub fn list(text: &str) -> Option<Vec<Member>> {
    let mut r = Reader::new(text);
    let mut all = Vec::new();
    r.skip_spaces();
    while !r.is_over() {
        all.push(r.member()?);
        if !r.has_more()? {
            break;
        }
    }
    Some(all)
}
/// The members of a dictionary by their names. Of two with one name the last
/// counts.
pub fn dictionary(text: &str) -> Option<Vec<(String, Member)>> {
    let mut r = Reader::new(text);
    let mut all: Vec<(String, Member)> = Vec::new();
    r.skip_spaces();
    while !r.is_over() {
        let name = r.key()?;
        let value = match r.take(b'=') {
            true => r.member()?,
            false => {
                r.parameters()?;
                Member::One(Item::Bool(true))
            }
        };
        all.retain(|m| m.0 != name);
        all.push((name, value));
        if !r.has_more()? {
            break;
        }
    }
    Some(all)
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Reader<'a> {
        Reader {
            text: text.trim_end_matches(' ').as_bytes(),
            at: 0,
        }
    }
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }
    fn next(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.at += 1;
        Some(b)
    }
    fn take(&mut self, b: u8) -> bool {
        let is_it = self.peek() == Some(b);
        self.at += usize::from(is_it);
        is_it
    }
    fn is_over(&self) -> bool {
        self.at >= self.text.len()
    }
    fn skip_spaces(&mut self) {
        while self.take(b' ') {}
    }
    /// Goes on to the next member. One that is announced has to come.
    fn has_more(&mut self) -> Option<bool> {
        let skip = |r: &mut Self| while r.take(b' ') || r.take(b'\t') {};
        skip(self);
        if self.is_over() {
            return Some(false);
        }
        if !self.take(b',') {
            return None;
        }
        skip(self);
        (!self.is_over()).then_some(true)
    }
    fn key(&mut self) -> Option<String> {
        let from = self.at;
        let first = self.next()?;
        if !first.is_ascii_lowercase() && first != b'*' {
            return None;
        }
        let goes_on = |b: u8| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.' | b'*')
        };
        while self.peek().is_some_and(goes_on) {
            self.at += 1;
        }
        self.since(from)
    }
    fn since(&self, from: usize) -> Option<String> {
        let bytes = self.text.get(from..self.at)?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
    fn member(&mut self) -> Option<Member> {
        if !self.take(b'(') {
            return self.item().map(Member::One);
        }
        let mut all = Vec::new();
        loop {
            self.skip_spaces();
            if self.take(b')') {
                self.parameters()?;
                return Some(Member::Several(all));
            }
            all.push(self.item()?);
            if !matches!(self.peek()?, b' ' | b')') {
                return None;
            }
        }
    }
    fn item(&mut self) -> Option<Item> {
        let item = self.bare()?;
        self.parameters()?;
        Some(item)
    }
    fn parameters(&mut self) -> Option<()> {
        while self.take(b';') {
            self.skip_spaces();
            self.key()?;
            if self.take(b'=') {
                self.bare()?;
            }
        }
        Some(())
    }
    fn bare(&mut self) -> Option<Item> {
        match self.next()? {
            b'"' => self.quoted().map(Item::Text),
            b'?' => match self.next()? {
                b'0' => Some(Item::Bool(false)),
                b'1' => Some(Item::Bool(true)),
                _ => None,
            },
            b':' => {
                while self.next()? != b':' {}
                Some(Item::Other)
            }
            b'-' if !self.peek().is_some_and(|b| b.is_ascii_digit()) => None,
            b if b == b'-' || b.is_ascii_digit() => {
                let is_part = |b: u8| b.is_ascii_digit() || b == b'.';
                while self.peek().is_some_and(is_part) {
                    self.at += 1;
                }
                let is_whole = self.text.get(self.at - 1) != Some(&b'.');
                is_whole.then_some(Item::Other)
            }
            b if b == b'*' || b.is_ascii_alphabetic() => {
                let is_part =
                    |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~:/".contains(&b);
                while self.peek().is_some_and(is_part) {
                    self.at += 1;
                }
                Some(Item::Other)
            }
            _ => None,
        }
    }
    fn quoted(&mut self) -> Option<String> {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Item {
        Item::Text(s.into())
    }

    #[test]
    fn a_list_has_its_members_in_order() {
        let all = list(r#" "a", word;x=1 ,("b" "c\"");q , ?0"#).expect("a list");
        let several = Member::Several(vec![text("b"), text("c\"")]);
        let no = Member::One(Item::Bool(false));
        let first = [Member::One(text("a")), Member::One(Item::Other)];
        assert_eq!(all, [first.to_vec(), vec![several, no]].concat());
        assert_eq!(list(""), Some(Vec::new()));
    }
    #[test]
    fn what_is_written_wrongly_is_no_list() {
        for wrong in [
            "\"a",
            "\"a\",",
            "\"a\" \"b\"",
            "(\"a\"",
            "-",
            "\"\u{e9}\"",
            "?2",
        ] {
            assert_eq!(list(wrong), None, "{wrong}");
        }
    }
    #[test]
    fn a_name_without_a_value_means_yes() {
        let all = dictionary("a, b=?0, a=\"x\", c;p").expect("a dictionary");
        let names: Vec<&str> = all.iter().map(|m| &*m.0).collect();
        assert_eq!(names, ["b", "a", "c"]);
        assert_eq!(all[1].1, Member::One(text("x")));
        assert_eq!(all[2].1, Member::One(Item::Bool(true)));
        assert_eq!(dictionary("A=1"), None);
    }
}

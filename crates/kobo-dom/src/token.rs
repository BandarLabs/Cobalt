//! CSS text cut into tokens, and the way back for names and strings.
//!
//! Selectors and style sheets share this. A token borrows from the text unless
//! an escape made it differ.

use std::borrow::Cow;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Num {
    pub value: f64,
    /// Written without a fraction or an exponent.
    pub int: bool,
    /// Written with a sign.
    pub signed: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Token<'a> {
    Ident(Cow<'a, str>),
    /// A name with the parenthesis after it.
    Function(Cow<'a, str>),
    At(Cow<'a, str>),
    /// The flag says that it could be an identifier.
    Hash(Cow<'a, str>, bool),
    Str(Cow<'a, str>),
    BadStr,
    Url(Cow<'a, str>),
    BadUrl,
    Delim(char),
    Number(Num),
    Percent(Num),
    Dimension(Num, Cow<'a, str>),
    White,
    Cdo,
    Cdc,
    Colon,
    Semicolon,
    Comma,
    /// One of `(`, `[` and `{`.
    Open(char),
    Close(char),
}
impl Token<'_> {
    /// The bracket that ends what this begins.
    pub fn closer(&self) -> Option<char> {
        match self {
            Token::Function(_) | Token::Open('(') => Some(')'),
            Token::Open('[') => Some(']'),
            Token::Open('{') => Some('}'),
            _ => None,
        }
    }
    pub fn is_ident(&self, name: &str) -> bool {
        matches!(self, Token::Ident(s) if s.eq_ignore_ascii_case(name))
    }
}

/// A token and where in the text it stands.
#[derive(Clone, PartialEq, Debug)]
pub struct Tok<'a> {
    pub t: Token<'a>,
    pub from: usize,
    pub to: usize,
}

/// What the standard does to a text before anything else: one kind of line
/// break, and no zeros.
pub fn preprocess(s: &str) -> Cow<'_, str> {
    if !s.bytes().any(|b| matches!(b, b'\r' | 0x0C | 0)) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            '\x0C' => out.push('\n'),
            '\0' => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

fn is_white(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n')
}
fn starts_name(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}
fn in_name(b: u8) -> bool {
    starts_name(b) || b.is_ascii_digit() || b == b'-'
}

/// No selector, value or condition that means something has as many tokens. A
/// text of megabytes, on the other hand, may stand where one was to be, and its
/// tokens would take fifty times as much memory as it does.
pub const MOST: usize = 100_000;
/// Puts a token behind others. If there are too many it is the end of a bracket
/// that never began instead, with which they mean nothing.
pub fn keep<'a>(list: &mut Vec<Tok<'a>>, k: Tok<'a>) {
    if list.len() < MOST {
        return list.push(k);
    }
    if let Some(last) = list.last_mut() {
        last.t = Token::Close('}');
    }
}
/// The tokens of a text, unless there are far too many, see [`keep`].
pub fn all(src: &str) -> Vec<Tok<'_>> {
    let mut list = Vec::new();
    // One more than there may be is enough to know.
    for k in Tokenizer::new(src).take(MOST + 1) {
        keep(&mut list, k);
    }
    list
}
/// Reads tokens off a text that went through [`preprocess`]. Comments are left
/// out.
#[derive(Clone)]
pub struct Tokenizer<'a> {
    src: &'a str,
    pub pos: usize,
}
impl<'a> Tokenizer<'a> {
    pub fn new(src: &'a str) -> Tokenizer<'a> {
        Tokenizer { src, pos: 0 }
    }
    #[inline]
    fn byte(&self, ahead: usize) -> u8 {
        // Zeros are gone from the text, so one can stand for its end.
        self.src
            .as_bytes()
            .get(self.pos + ahead)
            .copied()
            .unwrap_or(0)
    }
    fn at_escape(&self, ahead: usize) -> bool {
        self.byte(ahead) == b'\\' && !matches!(self.byte(ahead + 1), b'\n')
    }
    fn starts_ident(&self, ahead: usize) -> bool {
        match self.byte(ahead) {
            b'-' => {
                let next = self.byte(ahead + 1);
                next == b'-' || starts_name(next) || self.at_escape(ahead + 1)
            }
            b'\\' => self.at_escape(ahead),
            b => starts_name(b),
        }
    }
    fn starts_number(&self) -> bool {
        let sign = usize::from(matches!(self.byte(0), b'+' | b'-'));
        self.byte(sign).is_ascii_digit()
            || (self.byte(sign) == b'.' && self.byte(sign + 1).is_ascii_digit())
    }
    /// The character an escape stands for; the backslash is behind.
    fn escape(&mut self) -> char {
        let mut n = 0u32;
        let mut digits = 0;
        while digits < 6 && self.byte(0).is_ascii_hexdigit() {
            n = n * 16 + (self.byte(0) as char).to_digit(16).unwrap_or(0);
            self.pos += 1;
            digits += 1;
        }
        if digits > 0 {
            if is_white(self.byte(0)) {
                self.pos += 1;
            }
            return char::from_u32(n)
                .filter(|&c| c != '\0')
                .unwrap_or('\u{FFFD}');
        }
        match self.src[self.pos..].chars().next() {
            Some(c) => {
                self.pos += c.len_utf8();
                c
            }
            None => '\u{FFFD}',
        }
    }
    fn name(&mut self) -> Cow<'a, str> {
        let from = self.pos;
        while in_name(self.byte(0)) {
            self.pos += 1;
        }
        if !self.at_escape(0) {
            return Cow::Borrowed(&self.src[from..self.pos]);
        }
        let mut out = self.src[from..self.pos].to_string();
        loop {
            let from = self.pos;
            while in_name(self.byte(0)) {
                self.pos += 1;
            }
            out.push_str(&self.src[from..self.pos]);
            if !self.at_escape(0) {
                return Cow::Owned(out);
            }
            self.pos += 1;
            out.push(self.escape());
        }
    }
    fn number(&mut self) -> Num {
        let from = self.pos;
        let signed = matches!(self.byte(0), b'+' | b'-');
        self.pos += usize::from(signed);
        while self.byte(0).is_ascii_digit() {
            self.pos += 1;
        }
        let mut int = true;
        if self.byte(0) == b'.' && self.byte(1).is_ascii_digit() {
            int = false;
            self.pos += 1;
            while self.byte(0).is_ascii_digit() {
                self.pos += 1;
            }
        }
        if matches!(self.byte(0), b'e' | b'E') {
            let sign = usize::from(matches!(self.byte(1), b'+' | b'-'));
            if self.byte(1 + sign).is_ascii_digit() {
                int = false;
                self.pos += 1 + sign;
                while self.byte(0).is_ascii_digit() {
                    self.pos += 1;
                }
            }
        }
        let value: f64 = self.src[from..self.pos].parse().unwrap_or(0.0);
        Num {
            // What is too large for a number is still a number in CSS.
            value: value.clamp(-f64::MAX, f64::MAX),
            int,
            signed,
        }
    }
    fn string(&mut self, quote: u8) -> Token<'a> {
        let from = self.pos;
        let mut out: Option<String> = None;
        let mut since = from;
        loop {
            let b = self.byte(0);
            if self.pos >= self.src.len() || b == quote {
                let rest = &self.src[since..self.pos];
                if b == quote {
                    self.pos += 1;
                }
                return Token::Str(match out {
                    None => Cow::Borrowed(rest),
                    Some(s) => Cow::Owned(s + rest),
                });
            }
            match b {
                b'\n' => return Token::BadStr,
                b'\\' => {
                    let mut s = out.take().unwrap_or_default();
                    s.push_str(&self.src[since..self.pos]);
                    self.pos += 1;
                    if self.byte(0) == b'\n' {
                        self.pos += 1;
                    } else if self.pos < self.src.len() {
                        s.push(self.escape());
                    }
                    since = self.pos;
                    out = Some(s);
                }
                _ => self.pos += 1,
            }
        }
    }
    fn url(&mut self) -> Token<'a> {
        while is_white(self.byte(0)) {
            self.pos += 1;
        }
        let mut out = String::new();
        let mut since = self.pos;
        loop {
            if self.pos >= self.src.len() {
                out.push_str(&self.src[since..self.pos]);
                return Token::Url(out.into());
            }
            match self.byte(0) {
                b')' => {
                    out.push_str(&self.src[since..self.pos]);
                    self.pos += 1;
                    return Token::Url(out.into());
                }
                b if is_white(b) => {
                    out.push_str(&self.src[since..self.pos]);
                    while is_white(self.byte(0)) {
                        self.pos += 1;
                    }
                    if self.pos >= self.src.len() || self.byte(0) == b')' {
                        self.pos = (self.pos + 1).min(self.src.len());
                        return Token::Url(out.into());
                    }
                    return self.bad_url();
                }
                b'\\' if self.at_escape(0) => {
                    out.push_str(&self.src[since..self.pos]);
                    self.pos += 1;
                    out.push(self.escape());
                    since = self.pos;
                }
                b'"' | b'\'' | b'(' | b'\\' | 1..=8 | 0x0B | 0x0E..=0x1F | 0x7F => {
                    return self.bad_url()
                }
                _ => self.pos += 1,
            }
        }
    }
    fn bad_url(&mut self) -> Token<'a> {
        while self.pos < self.src.len() {
            match self.byte(0) {
                b')' => {
                    self.pos += 1;
                    break;
                }
                b'\\' if self.at_escape(0) => {
                    self.pos += 1;
                    self.escape();
                }
                _ => self.pos += 1,
            }
        }
        Token::BadUrl
    }
    fn ident_like(&mut self) -> Token<'a> {
        let name = self.name();
        if self.byte(0) != b'(' {
            return Token::Ident(name);
        }
        self.pos += 1;
        if name.eq_ignore_ascii_case("url") {
            let mut ahead = 0;
            while is_white(self.byte(ahead)) {
                ahead += 1;
            }
            if !matches!(self.byte(ahead), b'"' | b'\'') {
                return self.url();
            }
        }
        Token::Function(name)
    }
    fn token(&mut self) -> Token<'a> {
        let b = self.byte(0);
        match b {
            b' ' | b'\t' | b'\n' => {
                while is_white(self.byte(0)) {
                    self.pos += 1;
                }
                return Token::White;
            }
            b'"' | b'\'' => {
                self.pos += 1;
                return self.string(b);
            }
            b'0'..=b'9' | b'+' | b'-' | b'.' if self.starts_number() => {
                let n = self.number();
                if self.starts_ident(0) {
                    return Token::Dimension(n, self.name());
                }
                if self.byte(0) == b'%' {
                    self.pos += 1;
                    return Token::Percent(n);
                }
                return Token::Number(n);
            }
            b'-' if self.byte(1) == b'-' && self.byte(2) == b'>' => {
                self.pos += 3;
                return Token::Cdc;
            }
            b'<' if self.src[self.pos..].starts_with("<!--") => {
                self.pos += 4;
                return Token::Cdo;
            }
            b'#' if in_name(self.byte(1)) || self.at_escape(1) => {
                self.pos += 1;
                let id = self.starts_ident(0);
                return Token::Hash(self.name(), id);
            }
            b'@' if self.starts_ident(1) => {
                self.pos += 1;
                return Token::At(self.name());
            }
            _ if self.starts_ident(0) => return self.ident_like(),
            _ => {}
        }
        let c = self.src[self.pos..].chars().next().unwrap_or('\u{FFFD}');
        self.pos += c.len_utf8();
        match c {
            ':' => Token::Colon,
            ';' => Token::Semicolon,
            ',' => Token::Comma,
            '(' | '[' | '{' => Token::Open(c),
            ')' | ']' | '}' => Token::Close(c),
            c => Token::Delim(c),
        }
    }
    fn skip_comments(&mut self) {
        while self.byte(0) == b'/' && self.byte(1) == b'*' {
            self.pos = match self.src[self.pos + 2..].find("*/") {
                Some(i) => self.pos + 2 + i + 2,
                None => self.src.len(),
            };
        }
    }
}
impl<'a> Iterator for Tokenizer<'a> {
    type Item = Tok<'a>;
    fn next(&mut self) -> Option<Tok<'a>> {
        self.skip_comments();
        if self.pos >= self.src.len() {
            return None;
        }
        let from = self.pos;
        let t = self.token();
        Some(Tok {
            t,
            from,
            to: self.pos,
        })
    }
}

/// Writes a name so that it reads back as the same name.
pub fn write_ident(out: &mut String, s: &str) {
    let mut first = true;
    let mut before = ' ';
    for (i, c) in s.chars().enumerate() {
        match c {
            '\0' => out.push('\u{FFFD}'),
            '\x01'..='\x1F' | '\x7F' => {
                let _ = write!(out, "\\{:x} ", c as u32);
            }
            '0'..='9' if first || (i == 1 && before == '-') => {
                let _ = write!(out, "\\{:x} ", c as u32);
            }
            '-' if first && s.len() == 1 => out.push_str("\\-"),
            c if c >= '\u{80}' || c.is_ascii_alphanumeric() || c == '-' || c == '_' => out.push(c),
            c => {
                out.push('\\');
                out.push(c);
            }
        }
        first = false;
        before = c;
    }
}
/// What follows the `#` of a hash that is not an identifier.
pub fn write_name(out: &mut String, s: &str) {
    for c in s.chars() {
        if c >= '\u{80}' || c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
        } else {
            write_ident(out, c.encode_utf8(&mut [0; 4]));
        }
    }
}
pub fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\0' => out.push('\u{FFFD}'),
            '\x01'..='\x1F' | '\x7F' => {
                let _ = write!(out, "\\{:x} ", c as u32);
            }
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
pub fn ident(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    write_ident(&mut out, s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(s: &str) -> Vec<Token<'_>> {
        Tokenizer::new(s).map(|t| t.t).collect()
    }

    #[test]
    fn a_number_takes_its_sign_exponent_and_unit_along() {
        let n = |value, int, signed| Num { value, int, signed };
        assert_eq!(
            all("+1.5e2px -3 5e 7%"),
            [
                Token::Dimension(n(150.0, false, true), "px".into()),
                Token::White,
                Token::Number(n(-3.0, true, true)),
                Token::White,
                Token::Dimension(n(5.0, true, false), "e".into()),
                Token::White,
                Token::Percent(n(7.0, true, false)),
            ]
        );
    }

    #[test]
    fn escapes_in_a_name_are_read_and_written_back() {
        assert_eq!(all(r"\31 a\{b"), [Token::Ident("1a{b".into())]);
        assert_eq!(ident("1a{b"), r"\31 a\{b");
        assert_eq!(ident("-5"), r"-\35 ");
    }

    #[test]
    fn an_unquoted_address_ends_at_its_parenthesis_and_a_quoted_one_is_a_function() {
        assert_eq!(all("url( a/b.png )"), [Token::Url("a/b.png".into())]);
        assert_eq!(all("url(a b) c")[0], Token::BadUrl);
        assert_eq!(all("url( 'x')")[0], Token::Function("url".into()));
    }

    #[test]
    fn comments_and_half_strings_do_not_stop_the_reader() {
        assert_eq!(
            all("a/**/b/*"),
            [Token::Ident("a".into()), Token::Ident("b".into())]
        );
        assert_eq!(all("'x\ny")[0], Token::BadStr);
    }
}

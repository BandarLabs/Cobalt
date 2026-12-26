//! Telling the tags of a web page from its words.
//!
//! Only as much of HTML as a page has to be read for: where a tag ends when
//! an attribute holds a `>`, which elements hold no markup of their own, and
//! what an attribute says. Pages here were written by other programs and are
//! never trusted to be well formed.

use kobo_html::decode_entities;

/// The next thing in a page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Token<'a> {
    Text(&'a str),
    /// Everything between the angle brackets of a start tag.
    Open(&'a str),
    /// The same for an end tag, without its slash.
    Close(&'a str),
}

/// Reads a page from the front.
#[derive(Clone, Debug)]
pub struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Tokens<'a> {
    #[must_use]
    pub const fn new(page: &'a str) -> Self {
        Self { rest: page }
    }

    /// What has not been read yet.
    #[must_use]
    pub const fn rest(&self) -> &'a str {
        self.rest
    }

    /// Passes over everything up to the end tag of `name`, whatever it
    /// holds. For scripts and styles, whose contents are not markup.
    pub fn skip_raw(&mut self, name: &str) {
        self.rest = kobo_html::skip_element(self.rest, name);
    }

    /// Passes over the element just opened and everything inside it.
    pub fn skip_element(&mut self, name: &str) {
        if is_void(name) {
            return;
        }
        if is_raw(name) {
            self.skip_raw(name);
            return;
        }
        let mut deep = 1usize;
        while let Some(token) = self.next() {
            match token {
                Token::Open(inside) if is_named(inside, name) && !inside.ends_with('/') => {
                    deep += 1;
                }
                Token::Open(inside) => {
                    let other = tag_name(inside);
                    if is_raw(&other) {
                        self.skip_raw(&other);
                    }
                }
                Token::Close(inside) if is_named(inside, name) => {
                    deep -= 1;
                    if deep == 0 {
                        return;
                    }
                }
                Token::Close(_) | Token::Text(_) => {}
            }
        }
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            if self.rest.is_empty() {
                return None;
            }
            if !self.rest.starts_with('<') {
                let end = self.rest.find('<').unwrap_or(self.rest.len());
                let (text, rest) = self.rest.split_at(end);
                self.rest = rest;
                return Some(Token::Text(text));
            }
            let after = &self.rest[1..];
            if let Some(comment) = after.strip_prefix("!--") {
                self.rest = comment
                    .find("-->")
                    .map_or("", |end| &comment[end + "-->".len()..]);
                continue;
            }
            if after.starts_with(['!', '?']) {
                self.rest = after.find('>').map_or("", |end| &after[end + 1..]);
                continue;
            }
            let closing = after.starts_with('/');
            let body = after.strip_prefix('/').unwrap_or(after);
            if !body.starts_with(|first: char| first.is_ascii_alphabetic()) {
                // A less-than sign somebody forgot to escape.
                let (text, rest) = self.rest.split_at(1);
                self.rest = rest;
                return Some(Token::Text(text));
            }
            let end = tag_end(body);
            let inside = &body[..end];
            self.rest = body.get(end + 1..).unwrap_or("");
            return Some(if closing {
                Token::Close(inside)
            } else {
                Token::Open(inside)
            });
        }
    }
}

/// Where a tag ends. A `>` inside a quoted attribute does not end it, unless
/// the quote is never closed, when the first `>` is the only sensible answer.
fn tag_end(body: &str) -> usize {
    let mut quote = None;
    let mut valued = false;
    for (at, byte) in body.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), _) if open == byte => quote = None,
            (None, b'>') => return at,
            (None, b'"' | b'\'') if valued => quote = Some(byte),
            _ => {}
        }
        if quote.is_none() && !byte.is_ascii_whitespace() {
            valued = byte == b'=';
        }
    }
    body.find('>').unwrap_or(body.len())
}

/// The name of a tag, in small letters.
#[must_use]
pub fn tag_name(inside: &str) -> String {
    raw_name(inside).to_ascii_lowercase()
}

fn raw_name(inside: &str) -> &str {
    let end = inside
        .find(|character: char| character.is_whitespace() || character == '/')
        .unwrap_or(inside.len());
    &inside[..end]
}

fn is_named(inside: &str, name: &str) -> bool {
    raw_name(inside).eq_ignore_ascii_case(name)
}

/// Elements that never have an end tag.
#[must_use]
pub fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Elements whose contents are not markup.
#[must_use]
pub fn is_raw(name: &str) -> bool {
    matches!(name, "script" | "style" | "textarea" | "title" | "xmp")
}

/// The attributes of one tag.
#[derive(Clone, Debug, Default)]
pub struct Attributes(Vec<(String, String)>);

impl Attributes {
    #[must_use]
    pub fn read(inside: &str) -> Self {
        let mut out = Vec::new();
        let mut rest = inside[raw_name(inside).len()..].trim_start();
        while !rest.is_empty() {
            rest = rest.trim_start_matches(|character: char| {
                character.is_whitespace() || character == '/' || character == '='
            });
            let end = rest
                .find(|character: char| {
                    character.is_whitespace() || character == '=' || character == '/'
                })
                .unwrap_or(rest.len());
            if end == 0 {
                break;
            }
            let name = rest[..end].to_ascii_lowercase();
            rest = rest[end..].trim_start();
            let mut value = "";
            if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                let quote = after
                    .chars()
                    .next()
                    .filter(|first| matches!(first, '"' | '\''));
                if let Some(quote) = quote {
                    let body = &after[1..];
                    let close = body.find(quote).unwrap_or(body.len());
                    value = &body[..close];
                    rest = body.get(close + 1..).unwrap_or("");
                } else {
                    let close = after.find(char::is_whitespace).unwrap_or(after.len());
                    value = &after[..close];
                    rest = &after[close..];
                }
            }
            out.push((name, decode_entities(value)));
        }
        Self(out)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    /// Whether any of the element's classes is one of `wanted`.
    #[must_use]
    pub fn has_class(&self, wanted: &[&str]) -> bool {
        self.get("class").is_some_and(|classes| {
            classes
                .split_whitespace()
                .any(|class| wanted.contains(&class))
        })
    }

    /// A whole number of pixels, columns or rows.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<u32> {
        let value = self.get(name)?.trim();
        let digits = value
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(value.len());
        value[..digits].parse().ok()
    }

    /// Whether the page itself keeps this element out of sight.
    #[must_use]
    pub fn hidden(&self) -> bool {
        self.get("hidden").is_some()
            || self.get("style").is_some_and(|style| {
                style
                    .split(';')
                    .filter_map(|rule| rule.split_once(':'))
                    .any(|(name, value)| {
                        name.trim().eq_ignore_ascii_case("display")
                            && value.trim().to_ascii_lowercase().starts_with("none")
                    })
            })
    }
}

/// Writes words so that they read back as the same words.
pub fn escape_into(out: &mut String, character: char) {
    match character {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        _ => out.push(character),
    }
}

/// Writes an attribute's value.
pub fn escape_value(out: &mut String, value: &str) {
    for character in value.chars() {
        if character == '"' {
            out.push_str("&quot;");
        } else {
            escape_into(out, character);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_ends_after_its_quoted_attributes() {
        let tokens: Vec<_> =
            Tokens::new("a<b title=\"x > y\">c</b>1 < 2<!-- no --><br/>").collect();
        assert_eq!(
            tokens,
            vec![
                Token::Text("a"),
                Token::Open("b title=\"x > y\""),
                Token::Text("c"),
                Token::Close("b"),
                Token::Text("1 "),
                Token::Text("<"),
                Token::Text(" 2"),
                Token::Open("br/"),
            ]
        );
    }

    #[test]
    fn a_quote_that_never_closes_does_not_swallow_the_page() {
        let mut tokens = Tokens::new("<a href=\"x>word</a>");
        assert_eq!(tokens.next(), Some(Token::Open("a href=\"x")));
        assert_eq!(tokens.next(), Some(Token::Text("word")));
    }

    #[test]
    fn attributes_are_read_whole_and_by_their_own_name() {
        let attributes = Attributes::read(
            "img data-src='b' src=\"a&amp;b.png\" width=40px hidden class=\"x y\"",
        );
        assert_eq!(attributes.get("src"), Some("a&b.png"));
        assert_eq!(attributes.number("width"), Some(40));
        assert!(attributes.hidden());
        assert!(attributes.has_class(&["y"]));
        assert!(!attributes.has_class(&["xy"]));
        assert!(Attributes::read("p style='color:red; display: none'").hidden());
    }

    #[test]
    fn skipping_an_element_passes_over_the_same_element_inside_it() {
        let mut tokens = Tokens::new("<div><div>a</div><script></div></script>b</div>c");
        assert_eq!(tokens.next(), Some(Token::Open("div")));
        tokens.skip_element("div");
        assert_eq!(tokens.next(), Some(Token::Text("c")));
    }

    #[test]
    fn a_page_that_stops_inside_a_tag_ends_quietly() {
        for page in ["<", "<a", "<a href=", "<!--", "</", "<!doctype", "&"] {
            assert!(Tokens::new(page).count() <= 2, "{page}");
        }
    }
}

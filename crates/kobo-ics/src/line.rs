//! The lines of a calendar file, and the text inside them.

use std::borrow::Cow;

/// More notes than anybody reads on a page of a diary. Meeting invitations
/// carry several screens of joining instructions in every event.
const MAX_NOTES: usize = 4_000;
const MAX_LABEL: usize = 400;

/// The text of a calendar as it came off the network or the shelf.
///
/// A long line is folded by breaking it every 75 bytes, and some programs
/// count bytes without looking at letters, so a letter can lie across the
/// break. The breaks are taken out before the bytes are read as text, or that
/// letter would be lost.
#[must_use]
pub fn text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut whole = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        let ending = if rest.starts_with(b"\r\n") {
            2
        } else {
            usize::from(rest[0] == b'\n')
        };
        if ending > 0 && matches!(rest.get(ending), Some(b' ' | b'\t')) {
            at += ending + 1;
        } else {
            whole.push(rest[0]);
            at += 1;
        }
    }
    String::from_utf8(whole)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// The lines of a calendar, with folded ones put back together.
pub(crate) struct Lines<'a> {
    rest: &'a str,
}

impl<'a> Lines<'a> {
    pub(crate) const fn new(text: &'a str) -> Self {
        Self { rest: text }
    }

    fn physical(&mut self) -> &'a str {
        let (line, rest) = self.rest.split_once('\n').unwrap_or((self.rest, ""));
        self.rest = rest;
        line.strip_suffix('\r').unwrap_or(line)
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = Cow<'a, str>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        let mut line = Cow::Borrowed(self.physical());
        while self.rest.starts_with([' ', '\t']) {
            // A space and a tab are one byte each.
            let more = &self.physical()[1..];
            line.to_mut().push_str(more);
        }
        Some(line)
    }
}

/// One line taken apart: `NAME;PARAMETER=VALUE:the rest`.
pub(crate) struct Property<'a> {
    pub(crate) name: &'a str,
    parameters: &'a str,
    pub(crate) value: &'a str,
}

/// Where the first `wanted` outside quotation marks is. A quoted parameter may
/// hold the very characters that would otherwise end it.
fn unquoted(text: &str, wanted: char) -> Option<usize> {
    let mut quoted = false;
    text.char_indices()
        .find(|&(_, letter)| {
            if letter == '"' {
                quoted = !quoted;
            }
            !quoted && letter == wanted
        })
        .map(|(at, _)| at)
}

impl<'a> Property<'a> {
    pub(crate) fn read(line: &'a str) -> Option<Self> {
        let colon = unquoted(line, ':')?;
        let (head, value) = (&line[..colon], &line[colon + 1..]);
        let (name, parameters) = head.split_once(';').unwrap_or((head, ""));
        Some(Self {
            name: name.trim(),
            parameters,
            value,
        })
    }

    pub(crate) fn parameter(&self, wanted: &str) -> Option<&'a str> {
        let mut rest = self.parameters;
        while !rest.is_empty() {
            let end = unquoted(rest, ';').unwrap_or(rest.len());
            let (name, value) = rest[..end].split_once('=').unwrap_or((&rest[..end], ""));
            if name.trim().eq_ignore_ascii_case(wanted) {
                return Some(value.trim().trim_matches('"'));
            }
            rest = rest.get(end + 1..).unwrap_or("");
        }
        None
    }
}

/// Undoes the escapes a calendar writes commas and line ends with.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut letters = value.chars();
    while let Some(letter) = letters.next() {
        if letter != '\\' {
            out.push(letter);
            continue;
        }
        match letters.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(escaped @ (',' | ';' | ':' | '\\' | '"')) => out.push(escaped),
            // Not an escape a calendar has. A path from a computer is the
            // usual reason, and it should come out as it went in.
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn shorten(mut text: String, most: usize) -> String {
    if let Some((at, _)) = text.char_indices().nth(most) {
        text.truncate(at);
    }
    text
}

/// A title, a place or a name: one line, whatever was typed into it.
pub(crate) fn label(value: &str) -> String {
    let plain = unescape(value);
    let mut out = String::with_capacity(plain.len());
    for word in plain
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    shorten(out, MAX_LABEL)
}

/// Notes: several lines of plain text. Web calendars keep the markup of the
/// box they were typed into, and none of it means anything on paper.
pub(crate) fn notes(value: &str) -> String {
    let plain = without_markup(&unescape(value));
    let mut out = String::with_capacity(plain.len());
    let mut blank = 0;
    for line in plain.lines() {
        let line: String = line
            .chars()
            .filter(|letter| !letter.is_control() || *letter == '\t')
            .collect();
        let line = line.trim();
        if line.is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            // One empty line parts two paragraphs. More is only space.
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    shorten(out, MAX_NOTES)
}

/// The tag beginning at the front of `text`, as its name and its length.
///
/// An invitation writes its link as `<https://...>`, which starts the way a
/// tag does, so a name has to end the way a tag's name does.
fn tag(text: &str) -> Option<(&str, usize)> {
    let inside = text.strip_prefix('<')?;
    let inside = inside.strip_prefix('/').unwrap_or(inside);
    let length = inside.bytes().take_while(u8::is_ascii_alphanumeric).count();
    if !inside.starts_with(|letter: char| letter.is_ascii_alphabetic())
        || !inside[length..].starts_with(|letter: char| {
            letter == '>' || letter == '/' || letter.is_ascii_whitespace()
        })
    {
        return None;
    }
    let end = text.find('>')?;
    Some((&inside[..length], end + 1))
}

fn without_markup(text: &str) -> String {
    const LINE_ENDING: [&str; 9] = ["br", "p", "div", "li", "tr", "ul", "ol", "h1", "h2"];
    if !text.contains(['<', '&']) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['<', '&']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some((name, length)) = tag(rest) {
            if LINE_ENDING
                .iter()
                .any(|ending| ending.eq_ignore_ascii_case(name))
            {
                out.push('\n');
            }
            rest = &rest[length..];
        } else if let Some((letter, length)) = entity(rest) {
            out.push(letter);
            rest = &rest[length..];
        } else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

fn entity(text: &str) -> Option<(char, usize)> {
    const NAMED: [(&str, char); 6] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
        ("&nbsp;", ' '),
    ];
    if let Some((name, letter)) = NAMED.iter().find(|(name, _)| text.starts_with(name)) {
        return Some((*letter, name.len()));
    }
    let digits = text.strip_prefix("&#")?;
    let end = digits.find(';').filter(|end| (1..=7).contains(end))?;
    let number = match digits[..end].strip_prefix(['x', 'X']) {
        Some(hexadecimal) => u32::from_str_radix(hexadecimal, 16).ok()?,
        None => digits[..end].parse().ok()?,
    };
    Some((char::from_u32(number)?, end + 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        Lines::new(text).map(Cow::into_owned).collect()
    }

    #[test]
    fn a_folded_line_is_put_back_together() {
        assert_eq!(
            lines("SUMMARY:Dinner wi\r\n th Anna\r\n\t and Ben\r\nEND:VEVENT\r\n"),
            ["SUMMARY:Dinner with Anna and Ben", "END:VEVENT"]
        );
        // Files saved on another computer have lost the first half of each
        // line end.
        assert_eq!(lines("A:1\n 2\nB:3"), ["A:12", "B:3"]);
        assert_eq!(lines(""), Vec::<String>::new());
        assert_eq!(lines("A:1\n "), ["A:1"]);
    }

    #[test]
    fn a_letter_split_by_a_fold_is_not_lost() {
        let whole = "SUMMARY:Caf\u{e9} \u{2014} lunch".as_bytes();
        let split = whole
            .iter()
            .position(|byte| *byte == 0xc3)
            .expect("the first byte of the accented letter")
            + 1;
        let mut folded = whole[..split].to_vec();
        folded.extend_from_slice(b"\r\n ");
        folded.extend_from_slice(&whole[split..]);
        assert_eq!(text(&folded).as_bytes(), whole);
        assert_eq!(text(b"\xef\xbb\xbfBEGIN"), "BEGIN");
        assert_eq!(text(b"a\xffb\n"), "a\u{fffd}b\n");
    }

    #[test]
    fn a_quoted_parameter_may_hold_the_marks_that_end_one() {
        let line = "DTSTART;X-NOTE=\"a:b;c\";TZID=\"Europe/Paris\":20260101T090000";
        let property = Property::read(line).expect("a property");
        assert_eq!(property.name, "DTSTART");
        assert_eq!(property.parameter("tzid"), Some("Europe/Paris"));
        assert_eq!(property.parameter("X-NOTE"), Some("a:b;c"));
        assert_eq!(property.parameter("VALUE"), None);
        assert_eq!(property.value, "20260101T090000");
        assert!(Property::read("no colon here").is_none());
    }

    #[test]
    fn a_title_is_one_line_with_its_commas_back() {
        assert_eq!(
            label("Fish\\, chips\\; peas\\nat  the\\tcaf\u{e9}"),
            "Fish, chips; peas at the\\tcaf\u{e9}"
        );
        assert_eq!(label("C:\\\\work"), "C:\\work");
        assert_eq!(label(&"a".repeat(5_000)).len(), MAX_LABEL);
    }

    #[test]
    fn notes_lose_their_markup_and_keep_their_lines() {
        assert_eq!(
            notes("<p>Bring <b>two</b> forms.</p><br><br>Ask for <a href=\"https://a.example/?k=1\">Sam</a> &amp; Jo"),
            "Bring two forms.\n\nAsk for Sam & Jo"
        );
        assert_eq!(
            notes("Join: <https://meet.example/abc>\\nif 3 < 4 & 5 > 2"),
            "Join: <https://meet.example/abc>\nif 3 < 4 & 5 > 2"
        );
        assert_eq!(notes("It&#39;s &#x41;&bogus;"), "It's A&bogus;");
        assert_eq!(notes("one\\n\\n\\n\\ntwo"), "one\n\ntwo");
        assert_eq!(notes(&"\u{e9}".repeat(9_000)).chars().count(), MAX_NOTES);
    }

    #[test]
    fn markup_that_never_ends_is_left_as_it_is() {
        assert_eq!(notes("a <b"), "a <b");
        assert_eq!(notes("a &#12"), "a &#12");
        assert_eq!(notes("&"), "&");
        assert_eq!(notes("&#1114112;"), "&#1114112;");
    }
}

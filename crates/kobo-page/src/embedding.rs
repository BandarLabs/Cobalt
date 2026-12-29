//! What a page takes in from other sites when its server asks for care with
//! `Cross-Origin-Embedder-Policy`: only what the other site lends, or what it
//! gives to anybody because it is not told who asks.

use crate::net::Head;

/// Whose files and pages a document takes in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Embeds {
    #[default]
    Anything,
    /// What another site says that it lends.
    Lent,
    /// The same, and what it gives to somebody that it does not know.
    Nameless,
}
impl Embeds {
    pub fn read(url: &str, headers: &[(String, String)]) -> Embeds {
        match said(headers, "cross-origin-embedder-policy").as_deref() {
            _ if !crate::window::comes_safely(url) => Embeds::Anything,
            Some("require-corp") => Embeds::Lent,
            Some("credentialless") => Embeds::Nameless,
            _ => Embeds::Anything,
        }
    }
}
/// Whether a page may be shown in a frame of one that takes care. It has to
/// take care itself, or it would be a way around, and it has to be lent if it
/// is of another site.
pub fn may_be_in(around: Embeds, from: &str, next: Embeds, head: &Head, url: &str) -> bool {
    if around == Embeds::Anything {
        return true;
    }
    let came = crate::url::Url::parse(url, None);
    let came = came.filter(|u| matches!(&*u.scheme, "http" | "https"));
    let is_lent = came.is_none_or(|u| head.lends_to(from, &u, true));
    next != Embeds::Anything && is_lent
}
/// The word that a header consists of, but for its parameters. Two such headers
/// are no answer at all.
pub fn said(headers: &[(String, String)], name: &str) -> Option<String> {
    let mut all = headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name));
    let first = all.next().filter(|_| all.next().is_none())?;
    word(&first.1).map(String::from)
}
/// The one word that a structured header consists of, but for its parameters.
fn word(text: &str) -> Option<&str> {
    let (word, params) = match text.split_once(';') {
        Some((word, params)) => (word, Some(params)),
        None => (text, None),
    };
    // Spaces are left out around the whole, but not before what follows a word.
    let word = match params {
        Some(_) => word.trim_start_matches(' '),
        None => word.trim_matches(' '),
    };
    let is_name = |t: &str| {
        let mut all = t.bytes();
        all.next()
            .is_some_and(|b| b.is_ascii_lowercase() || b == b'*')
            && all.all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'.' | b'*')
            })
    };
    // A sign that ends a string within one is too rare to be looked for.
    let is_param = |p: &str| {
        let (name, value) = p.split_once('=').unwrap_or((p, "?1"));
        is_name(name.trim_start_matches(' ')) && !value.is_empty() && !value.contains([' ', ','])
    };
    let is_good = params.is_none_or(|p| p.trim_end_matches(' ').split(';').all(is_param));
    (is_good && !word.is_empty() && !word.contains([' ', ',', '"'])).then_some(word)
}

#[cfg(test)]
mod tests {
    use super::word;

    #[test]
    fn only_one_word_with_whole_parameters_says_something() {
        for text in [
            "same-origin",
            " same-origin ",
            "same-origin; a=b;c",
            "same-origin;report-to=\"x\"",
        ] {
            assert_eq!(word(text), Some("same-origin"), "{text}");
        }
        for text in [
            "",
            "\"same-origin\"",
            "same-origin, same-origin",
            "same-origin;",
            "same-origin ;a=b",
            "a b",
            "same-origin;=x",
        ] {
            assert_eq!(word(text), None, "{text}");
        }
    }
}

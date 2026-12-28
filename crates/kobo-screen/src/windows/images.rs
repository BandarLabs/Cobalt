//! Where the pictures in a page are from.
//!
//! Browsers here say that there is a picture, and what it is called for
//! somebody who cannot see it, and not where it came from. The page's own code
//! has both, so one is found by the other.

use crate::address::resolved;
use crate::piece::{joined, Piece, Role};

/// A picture as the page's code has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub label: String,
    pub address: String,
}

/// The widest picture that is asked for, where a page has it in several sizes.
const WIDEST: u32 = 1600;

/// The pictures in a page's code, in the order they are in it.
#[must_use]
pub fn sources(code: &str, page: &str) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let mut rest = code;
    while let Some(at) = found(rest, "<img") {
        rest = &rest[at + 4..];
        if !rest.starts_with(|letter: char| letter.is_whitespace() || letter == '/') {
            continue;
        }
        let (own, after) = attributes(rest);
        rest = after;
        let get = |name: &str| {
            let mut own = own.iter();
            own.find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let sets = ["srcset", "data-srcset"].into_iter().filter_map(get);
        let ones = ["data-src", "data-original", "src"]
            .into_iter()
            .filter_map(get);
        let address = sets
            .filter_map(largest)
            .chain(ones)
            .find(|address| !address.is_empty() && !address.starts_with("data:"))
            .unwrap_or_default();
        out.push(Source {
            label: plain(get("alt").unwrap_or_default()),
            address: resolved(address, page),
        });
    }
    out
}

/// Where some words are, whatever their capitals.
fn found(text: &str, words: &str) -> Option<usize> {
    let (text, words) = (text.as_bytes(), words.as_bytes());
    text.windows(words.len())
        .position(|part| part.eq_ignore_ascii_case(words))
}

/// What is written in a tag, and what is after it.
fn attributes(code: &str) -> (Vec<(String, String)>, &str) {
    let mut out = Vec::new();
    let mut rest = code;
    loop {
        rest = rest.trim_start_matches(|letter: char| letter.is_whitespace() || letter == '/');
        if rest.is_empty() {
            return (out, rest);
        }
        if let Some(after) = rest.strip_prefix('>') {
            return (out, after);
        }
        let end = rest
            .find(|letter: char| letter.is_whitespace() || matches!(letter, '=' | '>'))
            .unwrap_or(rest.len());
        let name = rest[..end].to_lowercase();
        // One with no name would never be passed.
        rest = &rest[end.max(1).min(rest.len())..];
        let after = rest.trim_start();
        let Some(after) = (end > 0).then(|| after.strip_prefix('=')).flatten() else {
            out.push((name, String::new()));
            continue;
        };
        let after = after.trim_start();
        let (value, left) = match after.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let inside = &after[1..];
                let end = inside.find(quote).unwrap_or(inside.len());
                (&inside[..end], inside.get(end + 1..).unwrap_or_default())
            }
            _ => after.split_at(
                after
                    .find(|letter: char| letter.is_whitespace() || letter == '>')
                    .unwrap_or(after.len()),
            ),
        };
        out.push((name, unescaped(value)));
        rest = left;
    }
}

/// The marks that addresses and names are written with in code.
fn unescaped(words: &str) -> String {
    if !words.contains('&') {
        return words.to_owned();
    }
    [
        ("&quot;", "\""),
        ("&#34;", "\""),
        ("&#39;", "'"),
        ("&#x27;", "'"),
        ("&apos;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&nbsp;", " "),
        ("&#038;", "&"),
        ("&#38;", "&"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(words.to_owned(), |words, (mark, letter)| {
        words.replace(mark, letter)
    })
}

/// The best of the sizes a picture is to be had in.
fn largest(set: &str) -> Option<&str> {
    let parts = set.split(", ").flat_map(|part| part.split(",\n"));
    let sized = parts.filter_map(|part| {
        let mut words = part.split_whitespace();
        let address = words.next()?.trim_end_matches(',');
        let size = words.next().unwrap_or("1x");
        let width = match size.strip_suffix('w') {
            Some(width) => width.parse().ok()?,
            // Twice as sharp as one that is as wide as a column.
            None => match size.strip_suffix('x')?.parse::<f32>().ok()? {
                sharp if sharp >= 2.0 => 1200,
                _ => 600,
            },
        };
        Some((width, address))
    });
    sized
        .filter(|(width, _): &(u32, &str)| *width <= WIDEST)
        .max_by_key(|(width, _)| *width)
        .map(|(_, address)| address)
}

fn plain(words: &str) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    joined(words)
}

/// Says of every picture in a page where it is from, for those that can be
/// told from each other.
pub fn place(page: &mut Piece, sources: &[Source]) {
    let mut pictures = Vec::new();
    gather(page, &mut pictures);
    let mut from = 0;
    let mut nameless: Vec<&mut Piece> = Vec::new();
    for picture in pictures {
        let label = plain(&picture.label);
        if label.is_empty() {
            nameless.push(picture);
            continue;
        }
        let is_it = |source: &Source| source.label == label && !source.address.is_empty();
        let next = sources[from..].iter().position(is_it).map(|at| at + from);
        let Some(at) = next.or_else(|| sources[..from].iter().position(is_it)) else {
            continue;
        };
        picture.address.clone_from(&sources[at].address);
        if at >= from {
            fill(&mut nameless, &sources[from..at]);
            from = at + 1;
        }
        nameless.clear();
    }
    fill(&mut nameless, &sources[from..]);
}

/// Pictures with no name between two that have one are told by how many there
/// are. With any more or fewer in the code nobody can say which is which.
fn fill(pictures: &mut [&mut Piece], sources: &[Source]) {
    let own: Vec<&Source> = sources
        .iter()
        .filter(|source| source.label.is_empty() && !source.address.is_empty())
        .collect();
    if own.len() == pictures.len() {
        for (picture, source) in pictures.iter_mut().zip(own) {
            picture.address.clone_from(&source.address);
        }
    }
}

fn gather<'a>(piece: &'a mut Piece, out: &mut Vec<&'a mut Piece>) {
    if piece.role == Role::Image {
        out.push(piece);
        return;
    }
    for child in &mut piece.children {
        gather(child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://example.org/birds/herons";

    #[test]
    fn the_pictures_in_a_page_are_found_in_its_code() {
        let code = r#"<IMG alt='A heron &amp; a fish' src="data:image/gif;base64,AA"
            data-src="/a.jpg?w=1&amp;h=2"><imgx src=no><img src=b.png><img alt="Reeds"
            srcset="s.jpg 320w, m.jpg 1280w, l.jpg 4000w" src="s.jpg"/><p title="<img">"#;
        let source = |label: &str, address: &str| Source {
            label: label.to_owned(),
            address: address.to_owned(),
        };
        assert_eq!(
            sources(code, PAGE)[..3],
            [
                source("A heron & a fish", "https://example.org/a.jpg?w=1&h=2"),
                source("", "https://example.org/birds/b.png"),
                source("Reeds", "https://example.org/birds/m.jpg"),
            ]
        );
    }

    #[test]
    fn a_picture_is_known_by_its_name_and_then_by_its_neighbours() {
        let picture = |label: &str| Piece {
            label: label.to_owned(),
            ..Piece::new(Role::Image)
        };
        let mut page = Piece {
            children: vec![
                picture(""),
                picture("Reeds"),
                picture("Not in the code"),
                picture(""),
            ],
            ..Piece::default()
        };
        let source = |label: &str, address: &str| Source {
            label: label.to_owned(),
            address: address.to_owned(),
        };
        place(
            &mut page,
            &[
                source("", "1"),
                source("Reeds", "2"),
                source("", "3"),
                source("", "4"),
            ],
        );
        let addresses: Vec<&str> = page
            .children
            .iter()
            .map(|picture| picture.address.as_str())
            .collect();
        // Two with no name in the code are not told apart by one on the screen.
        assert_eq!(addresses, ["1", "2", "", ""]);
    }

    #[test]
    fn code_that_ends_in_the_middle_of_a_picture_is_read_to_its_end() {
        for code in [
            "<img",
            "<img ",
            "<img src",
            "<img src=",
            "<img src=\"a",
            "<img =\u{e9}>",
        ] {
            let _ = sources(code, PAGE);
        }
    }
}

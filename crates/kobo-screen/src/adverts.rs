//! Finds the advertisements in a page, and the banners in which a site asks
//! for a donation or speaks of cookies.
//!
//! They are marked, for the sake of the programs that sell them and of people
//! who cannot see them, and so can be told from the pictures and the words
//! that belong to the page.

use crate::piece::{count, Piece, Role};

/// The page without them.
#[must_use]
pub fn removed(mut page: Piece) -> Piece {
    clear(&mut page);
    page
}

fn clear(page: &mut Piece) {
    page.children.retain(|child| !is_one(child));
    page.children.iter_mut().for_each(clear);
}

pub(crate) fn is_one(piece: &Piece) -> bool {
    // A site can call the box round everything by such a name.
    is_marked(piece) && letters(piece, 1500) < 1500
}

const LABELS: [&str; 5] = [
    "ad",
    "ads",
    "advertisement",
    "advertisement content",
    "3rd party ad content",
];
const CLASSES: [&str; 5] = ["ad", "ads", "advert", "advertisement", "adsbygoogle"];
const SERVERS: [&str; 8] = [
    "doubleclick.net",
    "googlesyndication.com",
    "amazon-adsystem.com",
    "adnxs.com",
    "flashtalking.com",
    "2mdn.net",
    "taboola.com",
    "outbrain.com",
];

fn is_marked(piece: &Piece) -> bool {
    if piece.id.contains("google_ads") || is_banner(piece) {
        return true;
    }
    // A single "Ad" is what a small link beside one says.
    if !piece.label.is_empty()
        && piece.label.len() < 40
        && LABELS.contains(&piece.label.to_lowercase().trim())
    {
        return true;
    }
    if matches!(piece.role, Role::Page | Role::Image) {
        if let Some(host) = host(&piece.address) {
            let is_sellers = SERVERS.iter().any(|server| {
                host.strip_suffix(server)
                    .is_some_and(|before| before.is_empty() || before.ends_with('.'))
            });
            if is_sellers {
                return true;
            }
        }
    }
    names_an_ad(&piece.class)
        && piece.class.to_lowercase().split(' ').any(|name| {
            CLASSES.contains(&name) || name.starts_with("ad-slot") || name.ends_with("-ad-wrapper")
        })
}

/// The site an address is on.
pub(crate) fn host(address: &str) -> Option<&str> {
    let after = address.split_once("://")?.1;
    let place = after.split(['/', '?', '#']).next()?;
    let host = place.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then_some(host)
}

/// Whether a box is a banner a site lays over its pages. One is named for
/// what it is and for what it asks, and it takes both: a page about a
/// donation has parts named for that too.
fn is_banner(piece: &Piece) -> bool {
    if piece.role != Role::Group {
        return false;
    }
    piece.id == "centralNotice"
        || holds(piece, "banner")
            && ["fundrais", "donat", "cookie", "cc-window"]
                .iter()
                .any(|word| holds(piece, word))
}

fn holds(piece: &Piece, word: &str) -> bool {
    has(&piece.class, word) || has(&piece.id, word)
}

/// Whether a name has a word in it, in either case. Every piece of a page is
/// asked, and most have no names at all.
fn has(name: &str, word: &str) -> bool {
    name.len() >= word.len()
        && name
            .as_bytes()
            .windows(word.len())
            .any(|part| part.eq_ignore_ascii_case(word.as_bytes()))
}

/// Whether any word in a piece's names begins with those two letters, which
/// few do. The rest are not worth taking apart.
fn names_an_ad(names: &str) -> bool {
    let mut before = (b' ', b' ');
    names.bytes().any(|byte| {
        let is_start = matches!(before.0, b' ' | b'-');
        let found =
            is_start && before.1.eq_ignore_ascii_case(&b'a') && byte.eq_ignore_ascii_case(&b'd');
        before = (before.1, byte);
        found
    })
}

fn letters(piece: &Piece, most: usize) -> usize {
    let mut found = count(&piece.value);
    for child in &piece.children {
        if found >= most {
            break;
        }
        found += letters(child, most - found);
    }
    found
}

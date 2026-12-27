//! Tells reading from working by what is on the page.
//!
//! An article is paragraphs with a few links in them. A mailbox, a front page
//! or a dashboard has as many words and they are labels, or a sentence under
//! each of thirty headlines. So what is weighed is the longest stretch of
//! sentences and what stands before it, and never the amount of text.

use crate::glance::Glance;
use crate::writer::Written;

/// Whether something on the screen is there to be read.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Reading {
    Yes,
    #[default]
    No,
    /// It could be either. Its owner says which, by a click on its words.
    Unsure,
}

/// `shows` is what is in view of it, and `is_front` whether it is the page a
/// site opens with.
#[must_use]
pub fn read(page: &Written, shows: Option<&Glance>, is_front: bool) -> Reading {
    // A film filling most of what shows is being watched, whatever is written
    // under it.
    if page.film > 0.45 || page.letters == 0 {
        return Reading::No;
    }
    if page.stretch >= 1200 && page.lead < 2000 {
        // A journal's front page has its sentences in view. Most others have a
        // slogan there and the sentences somewhere below it.
        let Some(shows) = shows.filter(|_| is_front) else {
            return Reading::Yes;
        };
        let reads = shows.prose >= 0.05 && shows.pictures < 0.45 && shows.controls < 15;
        return if reads { Reading::Yes } else { Reading::Unsure };
    }
    // However short it is, sentences are most of what can be seen of it.
    let fills = shows.is_some_and(|shows| {
        page.stretch >= 400 && shows.prose >= 0.18 && shows.pictures < 0.3 && shows.controls < 25
    });
    // A short article, with one paragraph after another where it is open. A
    // list of things for sale has a sentence here and there.
    let is_short_article = !is_front
        && page.stretch >= 600
        && page.lead < 2000
        && shows.is_some_and(|shows| shows.paragraphs >= 3 && shows.controls < 15);
    // A poem or a song, which has no sentence in it as long as one.
    let is_verse =
        !is_front && page.lead < 2000 && page.verses >= 8 && page.versed * 4 >= page.letters;
    // A short note with nothing else on the page.
    let is_note = page.stretch >= 200 && page.stretch * 5 >= page.letters * 3 && page.controls < 12;
    // A longer one, with the names of the site's other parts around it.
    let is_long_note = !is_front
        && page.stretch >= 600
        && page.stretch * 2 >= page.letters
        && page.lead < 2000
        && page.controls < 12;
    if fills || is_short_article || is_verse || is_note || is_long_note {
        Reading::Yes
    } else if page.stretch < 150 {
        Reading::No
    } else {
        Reading::Unsure
    }
}

/// Whether an address is a whole site's and no page's in particular.
#[must_use]
pub fn is_front(address: &str) -> bool {
    let Some((_, rest)) = address.split_once("://") else {
        return false;
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    match rest.split_once('/') {
        Some((host, path)) => !host.is_empty() && path.is_empty(),
        None => !rest.is_empty(),
    }
}

/// A document in a program made for documents is worth showing however little
/// is in it: somebody opened it, and it is all there is.
#[must_use]
pub fn document(letters: usize) -> Reading {
    if letters >= 40 {
        Reading::Yes
    } else {
        Reading::No
    }
}

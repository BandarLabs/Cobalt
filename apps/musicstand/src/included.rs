//! The scores that come with the application, for a stand nobody has sent
//! anything to yet.
//!
//! Their pages are pictures rather than PDFs, so they open on every reader and
//! take nothing from its shelf.

use crate::shelf::{page_name, Score};

struct Included {
    /// Begins the way every score's name does, and with a word no computer
    /// puts there.
    id: &'static str,
    title: &'static str,
    by: &'static str,
    pages: &'static [&'static [u8]],
}

const INCLUDED: [Included; 2] = [
    Included {
        id: "score-included-prelude",
        title: "Prelude, Cello Suite No. 1",
        by: "J. S. Bach \u{b7} cello",
        pages: &[
            include_bytes!("../scores/cello-prelude-1.png"),
            include_bytes!("../scores/cello-prelude-2.png"),
        ],
    },
    Included {
        id: "score-included-minuet",
        title: "Minuet in G",
        by: "Christian Petzold \u{b7} piano",
        pages: &[include_bytes!("../scores/minuet-in-g.png")],
    },
];

pub fn scores() -> Vec<Score> {
    INCLUDED
        .iter()
        .map(|score| Score {
            id: score.id.to_owned(),
            title: score.title.to_owned(),
            pages: u32::try_from(score.pages.len()).unwrap_or(0),
            pdf: false,
        })
        .collect()
}

/// Who wrote an included score, and what plays it.
pub fn by(id: &str) -> Option<&'static str> {
    INCLUDED
        .iter()
        .find(|score| score.id == id)
        .map(|score| score.by)
}

/// The page that goes by `name`, when it is one of these.
pub fn page(name: &str) -> Option<&'static [u8]> {
    INCLUDED.iter().find_map(|score| {
        (0..)
            .zip(score.pages)
            .find(|(index, _)| page_name(score.id, *index) == name)
            .map(|(_, page)| *page)
    })
}

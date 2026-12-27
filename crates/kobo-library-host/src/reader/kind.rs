//! What a library and a manual are called on the screens they share.

use crate::pack::Kind;
use kobo_sdk::Glyph;

impl Kind {
    pub(crate) const fn one(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Manual => "manual",
        }
    }

    /// The same at the beginning of a line.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Manual => "Manual",
        }
    }

    /// What it is made of.
    pub(crate) const fn parts(self) -> &'static str {
        match self {
            Self::Library => "Articles",
            Self::Manual => "Pages",
        }
    }

    /// What the search field says before anything is typed in it.
    pub(crate) const fn prompt(self) -> &'static str {
        match self {
            Self::Library => "Find an article",
            Self::Manual => "Find a page or a heading",
        }
    }

    pub(crate) const fn glyph(self) -> Glyph {
        match self {
            Self::Library => Glyph::Book,
            Self::Manual => Glyph::Terminal,
        }
    }

    /// The name the places in a pack are kept under.
    ///
    /// A library and a manual may share a title, and the pages read in one are
    /// not to turn up in the other.
    pub(crate) fn kept_as(self, title: &str) -> String {
        match self {
            Self::Library => title.to_owned(),
            Self::Manual => format!("Manual: {title}"),
        }
    }
}

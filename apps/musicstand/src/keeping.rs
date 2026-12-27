//! How the two records of this application stand with the store: the songs,
//! and the setlists with the place in every piece.

/// How one record stands with the store.
#[derive(Clone, Copy, Debug, Default)]
pub struct Kept {
    pub answered: bool,
    /// The store would not hand it over. Nothing is written while this
    /// lasts, because an empty record would replace the owner's own.
    pub unread: bool,
    /// The last save failed, so what is on screen is not what is kept.
    pub unsaved: bool,
    /// How many saves are on their way.
    pub saving: usize,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Keeping {
    pub state: Kept,
    pub songs: Kept,
}

impl Keeping {
    #[must_use]
    pub const fn unread(&self) -> bool {
        self.state.unread || self.songs.unread
    }

    #[must_use]
    pub const fn unsaved(&self) -> bool {
        self.state.unsaved || self.songs.unsaved
    }

    /// What is wrong, as a sentence for the owner.
    #[must_use]
    pub const fn trouble(&self) -> Option<&'static str> {
        if self.unread() {
            Some("Your music list could not be read. Close Music Stand and open it again.")
        } else if self.unsaved() {
            Some("The last change could not be saved. Free some space on the reader and make it again.")
        } else {
            None
        }
    }
}

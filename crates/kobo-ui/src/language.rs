//! The language chooser is part of the platform, including when offline.
//! Keep the identifiers and native names in the same order across clients.

/// Language preferences belong to the reader, independent of any book.
pub const KEY: &str = "interface-language";
pub const VARIABLE: &str = "COBALT_LANGUAGE";
pub const FIRST_RUN: &str = "choose";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Language(usize);

const INTERFACE: &str = include_str!("../../../locales/interface.tsv");

impl Language {
    #[must_use]
    pub fn find(tag: &str) -> Option<Self> {
        Self::all().find(|language| language.tag() == tag)
    }

    pub fn all() -> impl Iterator<Item = Self> {
        INTERFACE.lines().enumerate().map(|(i, _)| Self(i))
    }

    fn words(self) -> impl Iterator<Item = &'static str> {
        INTERFACE
            .lines()
            .nth(self.0)
            .expect("supported language")
            .split('\t')
    }

    /// # Panics
    /// Only if the embedded table has no language tag.
    #[must_use]
    pub fn tag(self) -> &'static str {
        self.words().next().expect("language tag")
    }

    /// # Panics
    /// Only if a native name is missing from the embedded table.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.words().nth(1).expect("native language name")
    }

    #[must_use]
    pub fn label(self, english: &str) -> Option<&'static str> {
        Self::default()
            .words()
            .zip(self.words())
            .skip(2)
            .find_map(|(key, word)| (key == english).then_some(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_choices_round_trip_and_labels_are_complete() {
        assert_eq!(Language::all().count(), 16);
        assert_eq!(Language::default().tag(), "en");
        for language in Language::all() {
            assert_eq!(Language::find(language.tag()), Some(language));
            assert_eq!(
                language.words().count(),
                Language::default().words().count()
            );
            assert!(language.words().all(|text| !text.trim().is_empty()));
            assert_ne!(language.label("Language"), None);
        }
        assert!(Language::find("DE").is_none());
        assert!(Language::find("en\n").is_none());
    }
}

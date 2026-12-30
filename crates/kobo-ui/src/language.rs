//! The language chooser is part of the platform, including when offline.
//! Keep the identifiers and native names in the same order across clients.

pub mod carried;

/// Language preferences belong to the reader, independent of any book.
pub const KEY: &str = "interface-language";
pub const VARIABLE: &str = "COBALT_LANGUAGE";
pub const FIRST_RUN: &str = "choose";
/// A language picker must be navigable before a language is known.
pub const NEXT_PAGE: &str = "language-next";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Language(usize);

const INTERFACE: &str = include_str!("../../../locales/interface.tsv");

// Like typography, this is scoped to one layout pass. Simulator sessions
// can render different languages concurrently without a process-wide locale.
thread_local! {
    static ACTIVE: std::cell::Cell<Language> = const { std::cell::Cell::new(Language::ENGLISH) };
}

pub(super) fn during_layout<T>(language: Language, render: impl FnOnce() -> T) -> T {
    struct Reset(Language);
    impl Drop for Reset {
        fn drop(&mut self) {
            ACTIVE.set(self.0);
        }
    }
    let _reset = Reset(ACTIVE.replace(language));
    render()
}

pub(super) fn caption(key: &'static str) -> &'static str {
    ACTIVE.get().label(key).expect("embedded system caption")
}

pub(super) fn byte_units() -> ([&'static str; 5], char) {
    let units = ["B", "KB", "MB", "GB", "TB"];
    match ACTIVE.get().tag() {
        "en" => (units, '.'),
        "fr" => (["o", "Ko", "Mo", "Go", "To"], ','),
        "fi" => (["t", "kt", "Mt", "Gt", "Tt"], ','),
        _ => (units, ','),
    }
}

pub(super) fn point_label(label: &str) -> String {
    if ACTIVE.get() != Language::ENGLISH {
        let mut fields = label.split_whitespace();
        if let (Some("Point"), Some(number), Some(color), Some(count)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        {
            let side = match color {
                "white" => caption("white"),
                "black" => caption("black"),
                _ => return label.to_owned(),
            };
            return format!("{} {number} · {side} × {count}", caption("Point"));
        }
    }
    label.to_owned()
}

pub(super) fn position(current: impl std::fmt::Display, total: impl std::fmt::Display) -> String {
    if ACTIVE.get() == Language::ENGLISH {
        format!("{current} of {total}")
    } else {
        format!("{current} / {total}")
    }
}

impl Language {
    pub const ENGLISH: Self = Self(0);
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
    fn activity_sizes_follow_the_layout_language() {
        for (tag, expected) in [
            ("fr", "1,2 Ko"),
            ("fi", "1,2 kt"),
            ("es", "1,2 KB"),
            ("en", "1.2 KB"),
        ] {
            assert_eq!(
                during_layout(Language::find(tag).unwrap(), || crate::byte_size(1229)),
                expected
            );
        }
    }

    #[test]
    fn language_choices_round_trip_and_labels_are_complete() {
        assert_eq!(Language::all().count(), 17);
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

    #[test]
    fn every_client_uses_the_same_columns_and_picker_words() {
        let swift = include_str!("../../../desktop/macos/Sources/Cobalt/LocalizedWords.swift");
        let (names, table) = swift.split_once("static let table = #\"\"\"\n").unwrap();
        let table = table.split_once("\n\"\"\"#").unwrap().0;
        let mut remaining = names;
        for language in Language::all() {
            let pair = format!("(\"{}\", \"{}\")", language.tag(), language.name());
            remaining = remaining.split_once(&pair).expect("Mac language order").1;
        }
        for catalog in [
            include_str!("../../../locales/reader.tsv"),
            include_str!("../../../locales/web.tsv"),
            table,
        ] {
            let mut keys = std::collections::HashSet::new();
            for line in catalog.lines() {
                let key = line.split_once('\t').unwrap().0;
                assert!(keys.insert(key), "duplicate {key}");
                if key.contains("{0}") {
                    for marker in ["{0}", "{1}", "{2}", "{3}", "{4}", "{5}"] {
                        let expected = key.matches(marker).count();
                        for word in line.split('\t').skip(1) {
                            assert_eq!(word.matches(marker).count(), expected, "{key} => {word}");
                        }
                    }
                }
                assert_eq!(line.split('\t').count(), Language::all().count(), "{key}");
                assert!(
                    line.split('\t').all(|text| !text.trim().is_empty()),
                    "{key}"
                );
            }
            for key in [
                "Choose a language",
                "Continue",
                "Settings",
                "Language",
                "Save",
                "Cancel",
                "Try again",
            ] {
                assert!(keys.contains(key), "{key}");
                let row = catalog
                    .lines()
                    .find(|row| row.split_once('\t').unwrap().0 == key)
                    .unwrap();
                for (language, word) in Language::all().zip(row.split('\t')) {
                    assert_eq!(
                        language.label(key),
                        Some(word),
                        "{key} in {}",
                        language.tag()
                    );
                }
            }
        }
    }
}

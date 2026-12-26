//! What a paper's licence lets this application do.
//!
//! Setting a paper as pages changes it, so a licence that forbids changes
//! (ND) cannot be used, and one that forbids commerce (NC) is left alone
//! because the application cannot know how it is being used. What remains is
//! CC BY, CC BY-SA, CC0 and the public domain, which is most of what the
//! archive calls open. The name of the licence is always shown, and it is
//! read from the paper itself whenever the paper says.

use crate::tree::Element;
use std::fmt::Write as _;

/// A licence, by the name people know it by.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Licence {
    pub name: String,
    /// Where its text is, when the paper says.
    pub link: String,
}

impl Licence {
    /// Whether a paper under it may be set as pages.
    pub fn allows(&self) -> bool {
        matches!(
            self.name.split(' ').take(2).collect::<Vec<_>>()[..],
            ["CC0", ..] | ["Public", "domain"] | ["CC", "BY" | "BY-SA"]
        )
    }

    /// The name the archive's search gives a licence, such as "cc by-nc".
    pub fn from_search(name: &str) -> Self {
        let name = name.trim().to_uppercase();
        let name = if name == "CC0" || name.starts_with("CC BY") {
            name
        } else {
            String::new()
        };
        Self {
            name,
            link: String::new(),
        }
    }

    /// What a paper's own licence statement says, or nothing when it says
    /// nothing that is known.
    pub fn from_paper(permissions: &Element<'_>) -> Option<Self> {
        let mut said = String::new();
        for element in std::iter::once(permissions).chain(permissions.all()) {
            for link in [element.attribute("href"), element.words()] {
                if let Some(licence) = Self::from_address(&link) {
                    return Some(licence);
                }
            }
            if element.name == "license" || element.name == "license-p" {
                said.push_str(&element.words().to_lowercase());
                said.push(' ');
            }
        }
        // Many older papers name the licence in words alone. One that forbids
        // something is looked for first.
        let names = [
            (
                "CC BY-NC-ND",
                ["cc by-nc-nd", "cc-by-nc-nd", "noncommercial-noderiv"],
            ),
            (
                "CC BY-NC-SA",
                ["cc by-nc-sa", "cc-by-nc-sa", "noncommercial-share"],
            ),
            ("CC BY-NC", ["by-nc", "noncommercial", "non-commercial"]),
            ("CC BY-ND", ["cc by-nd", "cc-by-nd", "noderiv"]),
            (
                "CC BY-SA",
                ["cc by-sa", "cc-by-sa", "attribution-sharealike"],
            ),
            (
                "CC0",
                [
                    "cc0",
                    "creative commons zero",
                    "creative commons public domain",
                ],
            ),
            (
                "Public domain",
                [
                    "public domain",
                    "free of all copyright",
                    "without copyright",
                ],
            ),
            ("CC BY", ["cc by", "cc-by", "creative commons attribution"]),
        ];
        names
            .iter()
            .find(|(_, spellings)| spellings.iter().any(|spelling| said.contains(spelling)))
            .map(|(name, _)| Self {
                name: (*name).to_owned(),
                link: String::new(),
            })
    }

    /// Reads `https://creativecommons.org/licenses/by/4.0/`.
    fn from_address(text: &str) -> Option<Self> {
        let at = text.find("creativecommons.org/")?;
        let mut parts = text[at + "creativecommons.org/".len()..].split('/');
        let (group, kind) = (parts.next()?, parts.next()?);
        // Whatever sentence comes after the address is not part of it.
        let version: String = parts
            .next()
            .unwrap_or_default()
            .chars()
            .take_while(|character| character.is_ascii_digit() || *character == '.')
            .collect();
        let version = version.trim_end_matches('.');
        let name = match (group, kind) {
            ("publicdomain", "zero") => "CC0".to_owned(),
            ("publicdomain", _) => "Public domain".to_owned(),
            ("licenses", "by" | "by-sa" | "by-nc" | "by-nd" | "by-nc-sa" | "by-nc-nd") => {
                format!("CC {} {version}", kind.to_uppercase())
                    .trim_end()
                    .to_owned()
            }
            _ => return None,
        };
        let mut link = format!("https://creativecommons.org/{group}/{kind}/");
        if !version.is_empty() {
            let _ = write!(link, "{version}/");
        }
        Some(Self { name, link })
    }
}

/// Whether a figure belongs to somebody else. Papers may use a picture they
/// were given leave to print, and that leave does not reach this far.
pub fn figure_is_borrowed(figure: &Element<'_>) -> bool {
    if let Some(permissions) = figure.child("permissions") {
        if !Licence::from_paper(permissions).is_some_and(|licence| licence.allows()) {
            return true;
        }
    }
    let caption = figure
        .child("caption")
        .map(|caption| caption.words().to_lowercase())
        .unwrap_or_default();
    ["with permission", "by permission", "all rights reserved"]
        .iter()
        .any(|words| caption.contains(words))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Source;

    fn of(markup: &str) -> Option<Licence> {
        Licence::from_paper(&Source::new(markup).tree())
    }

    #[test]
    fn a_licence_is_read_from_its_address_with_its_version() {
        let licence = of("<license><ali:license_ref>https://creativecommons.org/licenses/by/4.0/</ali:license_ref></license>").unwrap();
        assert_eq!(licence.name, "CC BY 4.0");
        assert_eq!(licence.link, "https://creativecommons.org/licenses/by/4.0/");
        assert!(licence.allows());
        let zero =
            of("<license xlink:href=\"http://creativecommons.org/publicdomain/zero/1.0/\"/>");
        assert_eq!(zero.unwrap().name, "CC0");
    }

    #[test]
    fn a_licence_against_changes_or_commerce_is_known_for_what_it_is() {
        for (markup, name) in [
            (
                "<license xlink:href=\"https://creativecommons.org/licenses/by-nc-nd/4.0/\"/>",
                "CC BY-NC-ND 4.0",
            ),
            (
                "<license><license-p>Under the CC BY-NC license.</license-p></license>",
                "CC BY-NC",
            ),
            (
                "<license xlink:href=\"https://creativecommons.org/licenses/by-nd/4.0/\"/>",
                "CC BY-ND 4.0",
            ),
        ] {
            let licence = of(markup).unwrap();
            assert_eq!(licence.name, name);
            assert!(!licence.allows(), "{name}");
        }
    }

    #[test]
    fn a_licence_given_only_in_words_is_read_from_them() {
        let words =
            "<license><license-p>This article is licensed under CC-BY 4.0</license-p></license>";
        assert_eq!(of(words).unwrap().name, "CC BY");
        let old = "<license><license-p>Publication of EHP lies in the public domain and is therefore without copyright.</license-p></license>";
        assert_eq!(of(old).unwrap().name, "Public domain");
        assert_eq!(
            of("<license><license-p>All rights kept.</license-p></license>"),
            None
        );
    }

    #[test]
    fn the_names_the_search_gives_are_read_the_same_way() {
        assert!(Licence::from_search("cc by").allows());
        assert!(Licence::from_search("cc by-sa").allows());
        assert!(Licence::from_search("cc0").allows());
        assert!(!Licence::from_search("cc by-nc").allows());
        assert!(!Licence::from_search("cc by-nc-nd").allows());
        assert!(!Licence::from_search("").allows());
        assert!(!Licence::from_search("elsevier-specific").allows());
    }

    #[test]
    fn a_figure_printed_by_permission_is_not_taken() {
        let borrowed = [
            "<fig><caption><p>Map. Reprinted with permission from Smith.</p></caption></fig>",
            "<fig><permissions><copyright-statement>(c) 2004 A Press</copyright-statement></permissions></fig>",
        ];
        for markup in borrowed {
            let source = Source::new(markup);
            assert!(figure_is_borrowed(source.tree().child("fig").unwrap()));
        }
        let open = Source::new("<fig><permissions><license xlink:href=\"https://creativecommons.org/licenses/by/4.0/\"/></permissions></fig>");
        assert!(!figure_is_borrowed(open.tree().child("fig").unwrap()));
    }
}

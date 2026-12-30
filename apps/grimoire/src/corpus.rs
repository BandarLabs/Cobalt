//! Generated, checked-in SRD corpus reader. See `tools/build_corpus.py`.

use std::borrow::Cow;

/// One reference, borrowed from the corpus compiled into the app.
///
/// The words are already in memory with the program, and copying a megabyte
/// and a half of them into strings of their own cost the reader that much
/// again, and the start of the app the time to do it, for entries nobody had
/// opened. A field is copied only when it holds an escape to take out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub edition: u16,
    pub kind: &'static str,
    pub name: Cow<'static, str>,
    pub subtitle: Cow<'static, str>,
    pub body: Cow<'static, str>,
    pub tags: Cow<'static, str>,
}

const RAW: &str = include_str!("../data/corpus.tsv");

fn unescape(value: &str) -> Cow<'_, str> {
    if !value.contains('\\') {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len());
    let mut escaped = false;
    for character in value.chars() {
        if escaped {
            match character {
                'n' => out.push('\n'),
                '\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else {
            out.push(character);
        }
    }
    if escaped {
        out.push('\\');
    }
    Cow::Owned(out)
}

#[must_use]
pub fn load() -> Vec<Entry> {
    RAW.lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(Entry {
                edition: fields.next()?.parse().ok()?,
                kind: fields.next()?,
                name: unescape(fields.next()?),
                subtitle: unescape(fields.next()?),
                body: unescape(fields.next()?),
                tags: unescape(fields.next().unwrap_or_default()),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{load, unescape, RAW};
    use std::borrow::Cow;

    #[test]
    fn an_escape_is_taken_out_and_words_without_one_are_not_copied() {
        for (written, read) in [
            ("One\\nTwo", "One\nTwo"),
            ("A back\\\\slash", "A back\\slash"),
            ("Kept \\t as written", "Kept \\t as written"),
            ("Ends in \\", "Ends in \\"),
        ] {
            assert_eq!(unescape(written), read);
            assert!(matches!(unescape(written), Cow::Owned(_)));
        }
        assert!(matches!(unescape("Plain words"), Cow::Borrowed(_)));
    }

    #[test]
    fn every_entry_says_what_its_line_of_the_corpus_says() {
        let corpus = load();
        let lines: Vec<&str> = RAW.lines().skip(1).collect();
        assert_eq!(corpus.len(), lines.len());
        for (entry, line) in corpus.iter().zip(lines) {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(entry.edition.to_string(), fields[0]);
            assert_eq!(entry.kind, fields[1]);
            let words = [&entry.name, &entry.subtitle, &entry.body, &entry.tags];
            for (index, value) in words.into_iter().enumerate() {
                let written = fields.get(index + 2).copied().unwrap_or_default();
                assert_eq!(*value, unescape(written), "{line}");
                assert!(matches!(value, Cow::Borrowed(_)), "{line}");
            }
        }
    }

    #[test]
    fn generated_corpus_is_sorted_complete_and_bounded() {
        let corpus = load();
        assert_eq!(corpus.len(), 1_349);
        assert!(include_str!("../data/corpus.tsv").len() <= 6 * 1024 * 1024);
        assert!(corpus.windows(2).all(|pair| {
            (&pair[0].kind, pair[0].edition, pair[0].name.to_lowercase())
                <= (&pair[1].kind, pair[1].edition, pair[1].name.to_lowercase())
        }));
        for kind in ["spell", "monster", "condition", "rule", "item"] {
            assert!(corpus.iter().any(|entry| entry.kind == kind), "{kind}");
        }
    }

    /// Bodies are the reader's markup, written once. Escaping them twice put a
    /// visible backslash-n between every paragraph, and shipping the snapshots'
    /// Markdown as written put "## Traps" and rows of pipes on the panel.
    #[test]
    fn bodies_are_readable_markup_rather_than_escapes_or_markdown() {
        let corpus = load();
        assert!(
            !corpus.iter().any(|entry| entry.body.contains("\\n")),
            "an entry body still carries an escape sequence"
        );
        assert!(
            !corpus
                .iter()
                .any(|entry| entry.body.contains("**") || entry.body.contains("## ")),
            "an entry body still carries Markdown"
        );
        let rule = corpus
            .iter()
            .find(|entry| entry.kind == "rule" && entry.body.len() > 4000)
            .expect("a long rule section");
        assert!(rule.body.contains("<h"), "a long rule lost its headings");
        // A table arrives as one paragraph per row, labelled by its headings:
        // columns cannot hold their text at the larger interface sizes.
        assert!(
            !corpus.iter().any(|entry| entry.body.contains("<table>")),
            "a body still carries a table the panel cannot draw at every size"
        );
        assert!(
            corpus.iter().any(|entry| entry.kind == "rule"
                && entry.body.contains("<p><strong>Setback</strong> Save DC: ")),
            "the trap table lost its rows"
        );
        assert!(
            corpus.iter().all(|entry| entry.kind != "monster"
                || entry.body.contains("<p><strong>Armor Class</strong> ")),
            "a stat block lost its armor class"
        );
    }

    /// The source records describe armour as nested fields with lookup
    /// addresses, and a stat block once printed them as they were: "AC type:
    /// armor, value: 15, armor: index: leather-armor, ... url: /api/...".
    #[test]
    fn stat_blocks_are_written_for_a_reader_rather_than_as_the_source_fields() {
        let corpus = load();
        for entry in corpus.iter().filter(|entry| entry.kind == "monster") {
            for raw in ["/api/", "type: ", "value: ", "index: ", "walk: "] {
                assert!(!entry.body.contains(raw), "{}: {raw}", entry.name);
            }
            assert!(!entry.subtitle.contains("0."), "{}", entry.subtitle);
        }
        let goblin = corpus
            .iter()
            .find(|entry| entry.edition == 2014 && entry.name == "Goblin")
            .expect("the goblin");
        assert_eq!(goblin.subtitle, "Small humanoid · CR 1/4");
        for line in [
            "<strong>Armor Class</strong> 15 (leather armor, shield)",
            "<strong>Hit Points</strong> 7 (2d6)",
            "<strong>Speed</strong> 30 ft.",
            "<strong>Challenge</strong> 1/4 (50 XP)",
        ] {
            assert!(goblin.body.contains(line), "{line}");
        }
    }

    #[test]
    fn a_spell_says_its_casting_time_range_components_and_duration_before_its_text() {
        let corpus = load();
        let fireball = corpus
            .iter()
            .find(|entry| entry.edition == 2014 && entry.name == "Fireball")
            .expect("fireball");
        assert_eq!(fireball.subtitle, "Level 3 · Evocation · Sorcerer, Wizard");
        assert!(fireball.body.starts_with(
            "<p><strong>Casting time</strong> 1 action</p>\
             <p><strong>Range</strong> 150 feet</p>\
             <p><strong>Components</strong> V, S, M (a tiny ball of bat guano and sulfur)</p>\
             <p><strong>Duration</strong> Instantaneous</p>"
        ));
        assert!(corpus
            .iter()
            .filter(|entry| entry.kind == "spell")
            .all(|entry| ["Casting time", "Range", "Components", "Duration"]
                .iter()
                .all(|label| entry.body.contains(&format!("<strong>{label}</strong>")))));
    }

    #[test]
    fn prefix_search_handles_names_case_insensitively() {
        let corpus = load();
        assert!(corpus
            .iter()
            .any(|entry| entry.kind == "spell" && entry.name.to_lowercase().starts_with("fire")));
        assert!(
            corpus
                .iter()
                .any(|entry| entry.kind == "monster"
                    && entry.name.to_lowercase().starts_with("adult"))
        );
    }
}

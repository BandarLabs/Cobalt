//! Match app-owned captions and formatted messages before measuring the screen.
//! Captured values are opaque. They can include filenames, user names or numbers.
use kobo_ui::language::Language;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type Word = &'static str;

#[derive(Clone, Copy)]
struct Entry {
    text: Word,
    scope: Word,
}

struct Pattern {
    parts: Vec<Word>,
    text: Word,
}

impl Pattern {
    fn new(source: Word, text: Word) -> Option<Self> {
        let mut parts = Vec::new();
        let mut rest = source;
        for slot in ["{0}", "{1}", "{2}", "{3}", "{4}", "{5}"] {
            let Some((literal, after)) = rest.split_once(slot) else {
                break;
            };
            if !parts.is_empty() && literal.is_empty() {
                return None;
            }
            parts.push(literal);
            rest = after;
        }
        if parts.is_empty() {
            return None;
        }
        parts.push(rest);
        Some(Self { parts, text })
    }

    fn apply(&self, input: &str) -> Option<String> {
        // Anchor both ends and scan in one direction. No regex or repeated
        // substitutions, even when the captured text itself contains "{0}".
        let mut rest = input
            .strip_prefix(self.parts[0])?
            .strip_suffix(*self.parts.last()?)?;
        let mut fields = [""; 6];
        let n = self.parts.len() - 1;
        for (index, sep) in self.parts[1..n].iter().enumerate() {
            (fields[index], rest) = rest.split_once(*sep)?;
        }
        fields[n - 1] = rest;
        if fields[..n].iter().any(|s| s.is_empty()) {
            return None;
        }
        let mut rendered = String::with_capacity(input.len());
        let mut text = self.text;
        while let Some((before, tail)) = text.split_once('{') {
            let (index, after) = tail.split_once('}')?;
            let field = fields.get(..n)?.get(index.parse::<usize>().ok()?)?;
            rendered.push_str(before);
            rendered.push_str(field);
            text = after;
        }
        rendered.push_str(text);
        Some(rendered)
    }
}

pub(super) struct Catalog {
    exact: HashMap<Word, Entry>,
    patterns: HashMap<Word, Vec<Pattern>>,
}

const READER: &str = include_str!("../../../../locales/reader.tsv");
const CONTEXT: &str = include_str!("../../../../locales/reader-context.tsv");

impl Catalog {
    pub(super) fn for_language(language: Language) -> Arc<Self> {
        // A reader has limited RAM. Retain just the current language between frames.
        static CURRENT: Mutex<Option<(Language, Arc<Catalog>)>> = Mutex::new(None);
        let mut current = CURRENT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((active, catalog)) = &*current {
            if *active == language {
                return Arc::clone(catalog);
            }
        }
        let index = Language::all()
            .position(|l| l == language)
            .expect("supported language");
        let catalog = Arc::new(Self::load(index));
        *current = Some((language, Arc::clone(&catalog)));
        catalog
    }

    fn load(column: usize) -> Self {
        let sources: HashMap<_, _> = CONTEXT
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .collect();
        let mut exact = HashMap::new();
        let mut patterns: HashMap<_, Vec<Pattern>> = HashMap::new();
        for line in READER.lines() {
            let mut row = line.split('\t');
            let Some(key) = row.next() else {
                continue;
            };
            let text = line.split('\t').nth(column).expect("complete catalog");
            let scope = sources.get(key).copied().unwrap_or_default();
            if key.contains("{0}") {
                for source in scope.split(',').filter(|s| !s.is_empty()) {
                    if let Some(pattern) = Pattern::new(key, text) {
                        patterns.entry(source).or_default().push(pattern);
                    }
                }
            } else {
                exact.insert(key, Entry { text, scope });
            }
        }
        for list in patterns.values_mut() {
            list.sort_by_cached_key(|p| {
                std::cmp::Reverse(p.parts.iter().map(|s| s.len()).sum::<usize>())
            });
        }
        Self { exact, patterns }
    }

    pub(super) fn literal(&self, key: &str) -> Option<Word> {
        self.exact.get(key).map(|entry| entry.text)
    }

    fn lookup(&self, input: &str, app: &str, control: bool) -> Option<String> {
        if let Some(entry) = self.exact.get(input) {
            if control || entry.scope.split(',').any(|s| s == app) {
                return Some(entry.text.to_owned());
            }
        }
        if app == "sudoku" || app == "nonograms" || app == "inkling" {
            if let Some((name, number)) = input.rsplit_once(' ') {
                if number.parse::<u16>().is_ok() {
                    if let Some(translated) = self.literal(name) {
                        return Some(format!("{translated} {number}"));
                    }
                }
            }
        }
        self.patterns
            .get(app)
            .into_iter()
            .flatten()
            .chain(
                self.patterns
                    .get("@shell")
                    .into_iter()
                    .flatten()
                    .filter(|_| control),
            )
            .find_map(|p| p.apply(input))
    }

    pub(super) fn replace(&self, word: &mut String, app: &str, control: bool) {
        if word.is_empty()
            || word.len() > 2048
            || word.starts_with("https://")
            || word.starts_with("http://")
            || word.starts_with("kobo ")
            || word.starts_with('/')
        {
            return;
        }
        let normal = word.contains('\u{a0}').then(|| word.replace('\u{a0}', " "));
        let source = normal.as_deref().unwrap_or(word);
        // Games compose independent counters with a middle dot. Translate
        // the parts before a wider pattern can consume them as opaque data.
        let counters = source.contains(" · ")
            && matches!(
                app,
                "logicpack" | "crossword" | "sudoku" | "pubquiz" | "nonograms" | "inkling"
            );
        if !counters {
            if let Some(text) = self.lookup(source, app, control) {
                *word = text;
                return;
            }
        }
        if source.contains(" · ") {
            let parts = source
                .split(" · ")
                .map(|part| {
                    self.lookup(part, app, control)
                        .unwrap_or_else(|| part.to_owned())
                })
                .collect::<Vec<_>>();
            *word = parts.join(" · ");
        } else if let Some(key) = source.strip_suffix('…') {
            if let Some(label) = self.lookup(key, app, control) {
                *word = format!("{label}…");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_are_opaque_and_may_change_order() {
        let message = Pattern::new("Send {0} to {1}", "{1} erhält {0}").unwrap();
        assert_eq!(
            message.apply("Send book {1} to Ana").unwrap(),
            "Ana erhält book {1}"
        );
        assert!(message.apply("Do not Send book to Ana").is_none());
        assert!(message.apply("Send  to Ana").is_none());
    }
}

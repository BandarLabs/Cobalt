//! The words the owner held a finger on to look up, kept to go back to.
//!
//! The reader looks a held word up and shows what the dictionaries say; this
//! keeps the word and the book it was met in, newest first, and shows the
//! list again from Home or the library, each word a way to its definition.

use crate::{screens::fit, App, Row, View};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DeviceRequest, DeviceResult, DictionaryEntry, Glyph,
    Screen, ScreenBuilder,
};

/// Where the words are kept: a line each, the word and its book, tab apart.
pub const KEY: &str = "looked-up-v1";
/// The most kept. The oldest go first.
const MOST: usize = 500;
/// How much of a definition is offered to the panel, longest first: the
/// first that fits whole is drawn, cut at a word.
const LENGTHS: [usize; 6] = [900, 640, 440, 300, 200, 120];

/// A word opened from the list, and what the dictionaries said of it.
#[derive(Clone, Debug)]
pub struct Definition {
    word: String,
    /// `None` until they have answered.
    entries: Option<Vec<DictionaryEntry>>,
    /// Which of several definitions is on screen.
    at: usize,
}

/// The words as kept, newest first.
#[must_use]
pub fn decode(bytes: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| {
            let (word, book) = line.split_once('\t').unwrap_or((line, ""));
            (!word.is_empty()).then(|| (word.to_owned(), book.to_owned()))
        })
        .take(MOST)
        .collect()
}

fn encode(words: &[(String, String)]) -> Vec<u8> {
    let mut text = String::new();
    for (word, book) in words {
        text.push_str(word);
        text.push('\t');
        text.push_str(book);
        text.push('\n');
    }
    text.into_bytes()
}

/// `text` cut to at most `most` characters at a word, marked when cut.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let head: String = text.chars().take(most).collect();
    let head = head
        .rsplit_once(' ')
        .map_or(head.as_str(), |(head, _)| head);
    format!("{}\u{2026}", head.trim_end_matches([',', ';', ':', '.']))
}

impl App {
    /// A word the reader looked up joins the front of the list.
    pub(crate) fn note_looked_up(&mut self, context: &mut Context, word: &str) {
        let book = self.offline.open_title().to_owned();
        self.looked_up
            .retain(|(kept, _)| !kept.eq_ignore_ascii_case(word));
        self.looked_up.insert(0, (word.to_owned(), book));
        self.looked_up.truncate(MOST);
        context.store().save(KEY, encode(&self.looked_up));
    }

    /// The runtime's answer to a word asked about from the list. `false`
    /// when it was not one.
    pub(crate) fn definition_arrived(
        &mut self,
        request: &DeviceRequest,
        result: &DeviceResult,
    ) -> bool {
        let DeviceRequest::LookupWord { word, .. } = request else {
            return false;
        };
        let Some(open) = self.definition.as_mut().filter(|open| open.word == *word) else {
            return false;
        };
        open.entries = Some(match result {
            DeviceResult::Dictionary { entries, .. } => entries.clone(),
            _ => Vec::new(),
        });
        true
    }

    /// A tap on the list of words, or on one word's definition.
    pub(crate) fn words_action(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("dictionaries") {
            self.open_dictionaries(context);
            return;
        }
        if let Some(open) = &mut self.definition {
            if action == ActionId::BACK || action == action_id("word-close") {
                self.definition = None;
            } else if action == action_id("word-remove") {
                let word = open.word.clone();
                self.looked_up.retain(|(kept, _)| *kept != word);
                context.store().save(KEY, encode(&self.looked_up));
                self.definition = None;
            } else if action == action_id("previous") {
                open.at = open.at.saturating_sub(1);
            } else if action == action_id("next") {
                let count = open.entries.as_ref().map_or(0, Vec::len);
                open.at = (open.at + 1).min(count.saturating_sub(1));
            }
            return;
        }
        if action == ActionId::BACK {
            self.view = None;
            self.page = 0;
        } else if action == action_id("previous") {
            self.page = self.page.saturating_sub(1);
        } else if action == action_id("next") {
            self.page = (self.page + 1).min(self.pages.saturating_sub(1));
        } else if let Some((word, _)) = self
            .looked_up
            .iter()
            .enumerate()
            .find(|(at, _)| action == action_id(&format!("word-{at}")))
            .map(|(_, kept)| kept.clone())
        {
            // A word the runtime will not take a question about has no
            // answer coming, and a screen left looking would look for ever.
            let asked = context.device().lookup_word(word.clone(), None::<String>);
            self.definition = Some(Definition {
                word,
                entries: (!asked).then(Vec::new),
                at: 0,
            });
        }
    }

    /// The list of words, or one word's definition when one is open.
    pub(crate) fn words_screen(&self, context: &Context) -> (Screen, usize) {
        if let Some(open) = &self.definition {
            return (Self::definition_screen(context, open), 1);
        }
        let prefix = || {
            self.light_glyph(
                self.banner(
                    ScreenBuilder::new("grimmory-words")
                        .top_bar("Looked-up words")
                        .top_bar_action("dictionaries", "Dictionaries")
                        .owns_back(true),
                ),
            )
        };
        if self.looked_up.is_empty() {
            return (
                prefix()
                    .splash(
                        Some(Glyph::Search),
                        "No words yet",
                        "Hold a finger on a word while reading to look it up. It is kept here.",
                    )
                    .build(),
                1,
            );
        }
        let rows: Vec<Row> = self
            .looked_up
            .iter()
            .enumerate()
            .map(|(at, (word, book))| Row {
                action: format!("word-{at}"),
                title: word.clone(),
                summary: book.clone(),
                glyph: Glyph::Search,
                menu: String::new(),
                cover: None,
            })
            .collect();
        let (screen, pages) = self.list(context, prefix, &rows, false);
        (screen.build(), pages)
    }

    fn definition_screen(context: &Context, open: &Definition) -> Screen {
        let head = || {
            ScreenBuilder::new("grimmory-word")
                .top_bar(open.word.clone())
                .owns_back(true)
        };
        let foot = |screen: ScreenBuilder| {
            screen.action_bar([
                ("word-close", "Back to the list"),
                ("word-remove", "Remove"),
            ])
        };
        let Some(entries) = &open.entries else {
            return foot(head().activity("Looking it up\u{2026}", None)).build();
        };
        let Some(entry) = entries.get(open.at.min(entries.len().saturating_sub(1))) else {
            return foot(
                head()
                    .banner(
                        BannerLevel::Info,
                        "No dictionary on this Kobo has this word.",
                    )
                    .banner_action("dictionaries", "Get dictionaries"),
            )
            .build();
        };
        let count = entries.len();
        fit(
            context,
            u8::try_from(LENGTHS.len() - 1).unwrap_or(0),
            |level| {
                let mut screen = head()
                    .heading(entry.headword.clone())
                    .secondary(entry.dictionary.clone())
                    .text(cut(&entry.definition, LENGTHS[usize::from(level)]));
                screen = foot(screen);
                if count > 1 {
                    screen = screen.page_turns("previous", "next").page_position(
                        u16::try_from(open.at + 1).unwrap_or(u16::MAX),
                        u16::try_from(count).unwrap_or(u16::MAX),
                    );
                }
                screen.build()
            },
        )
    }

    /// Opens the list of words.
    pub(crate) fn open_words(&mut self) {
        self.view = Some(View::Words);
        self.definition = None;
        self.page = 0;
        self.notice = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_kept_as_lines_and_a_definition_is_cut_at_a_word() {
        let words = vec![
            ("weir".to_owned(), "The River".to_owned()),
            ("reed".to_owned(), String::new()),
        ];
        assert_eq!(decode(&encode(&words)), words);
        assert_eq!(cut("a low stone wall", 9), "a low\u{2026}");
        assert_eq!(cut("short", 9), "short");
    }
}

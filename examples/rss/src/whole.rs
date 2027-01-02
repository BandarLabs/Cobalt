//! Remembering what the page behind a teaser turned out to hold.
//!
//! Most feeds carry a sentence or two of each story and a link to the rest.
//! Feeds used to show exactly that, so most subscriptions an owner added read
//! as one paragraph and an address they could not follow on a reader with no
//! browser. The page behind such an item is now fetched and cut to its
//! article. Which items those are, and whether a page gave its article, is
//! decided in [`kobo_feed::whole`].
//!
//! What was found is written down in [`Notes`]. A page that gave no article
//! is remembered, so it is not asked for again on every opening and every
//! refresh. The words of a page that did are kept beside it, so a search of
//! saved articles finds them: the article itself lives in the shared keeper's
//! file with its pictures, and reading four hundred of those back to answer
//! one search is not something a reader with one core should be asked to do.

use super::cache;
pub use kobo_feed::whole::*;
use kobo_sdk::{Context, StoreResult};
use std::collections::BTreeMap;

/// How many notes may wait in memory before they are written down.
///
/// The file is rewritten whole, and during a refresh a note arrives with
/// every page. Writing each one would be forty rewrites of a file that can
/// run to megabytes; writing none until the end would lose them all to a
/// reader that went to sleep part way.
const WRITE_EVERY: usize = 8;

/// The most the notes may weigh on the shelf.
///
/// The words of one article are held under the ceiling a feed's own body is
/// read under, and the keeper holds four hundred articles at most, which comes
/// to a little over three megabytes when every one of them is long.
const NOTES_BYTES: usize = 4 * 1024 * 1024;

/// The name the notes are kept under. Not an address, and so never the name
/// of a feed's own saved copy.
const NOTES: &str = "rss-whole-articles-v1";

const MAGIC: &str = "whole-articles-v1\n";
/// What the page behind one teaser turned out to hold.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Found {
    /// No more than the feed gave. The teaser is all this reader can have.
    Nothing,
    /// The article. These are its words, for searching.
    Words(String),
}

/// What is known about the pages behind teasers, kept across restarts.
///
/// One verified file for all of it rather than a store value per article: an
/// application has two hundred and fifty-six store keys and Feeds already
/// spends one on every feed and one on every picture it has shown.
pub struct Notes {
    saved: cache::Cache,
    found: BTreeMap<String, Found>,
    /// Notes made since the file was last written.
    unwritten: usize,
}

impl Default for Notes {
    fn default() -> Self {
        Self {
            saved: cache::Cache::new(NOTES).at_most(NOTES_BYTES),
            found: BTreeMap::new(),
            unwritten: 0,
        }
    }
}

impl Notes {
    /// Asks for the notes. Call once, at start.
    pub fn start(&self, context: &mut Context) {
        self.saved.start(context);
    }

    /// The store key the notes' pointer lives under.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.saved.key
    }

    /// Whether a shelf answer is about the notes' file.
    #[must_use]
    pub fn owns_file(&self, name: &str) -> bool {
        self.saved.owns_file(name)
    }

    /// Takes a store answer for the notes' pointer.
    pub fn stored(&mut self, context: &mut Context, result: &StoreResult) {
        let event = self.saved.stored(context, result);
        self.heard(context, event);
    }

    /// Takes a shelf answer for the notes' file.
    pub fn shelf(&mut self, context: &mut Context, result: &StoreResult) {
        let event = self.saved.shelf(context, result);
        self.heard(context, event);
    }

    fn heard(&mut self, context: &mut Context, event: Option<cache::Event>) {
        match event {
            Some(cache::Event::Loaded) => {
                // Anything noted before the file arrived is newer than the
                // file, so it is laid over what was read rather than under.
                let noted = std::mem::take(&mut self.found);
                self.found = self
                    .saved
                    .bytes
                    .as_deref()
                    .and_then(decode)
                    .unwrap_or_default();
                self.found.extend(noted);
                self.write(context);
            }
            // A write that was asked for while another was under way.
            Some(cache::Event::Saved) => self.write(context),
            // Notes that cannot be written cost a request made twice and a
            // search that misses a fetched article. Neither is worth a
            // banner over somebody's reading, so they stay in memory and the
            // next note tries the file again.
            Some(cache::Event::Failed) | None => {}
        }
    }

    /// Whether the page behind this article is known to hold no more than
    /// the feed gave.
    #[must_use]
    pub fn found_nothing(&self, id: &str) -> bool {
        self.found.get(id) == Some(&Found::Nothing)
    }

    /// The words of a fetched article, for searching.
    #[must_use]
    pub fn words_of(&self, id: &str) -> Option<&str> {
        match self.found.get(id) {
            Some(Found::Words(text)) => Some(text),
            _ => None,
        }
    }

    /// Writes down that the page behind this article gave no more than the
    /// feed did.
    pub fn found_no_article(&mut self, context: &mut Context, id: &str) {
        self.note(context, id, Found::Nothing);
    }

    /// Writes down the words of an article fetched from its page.
    pub fn found_article(&mut self, context: &mut Context, id: &str, text: String) {
        self.note(context, id, Found::Words(text));
    }

    fn note(&mut self, context: &mut Context, id: &str, found: Found) {
        if id.is_empty() || self.found.get(id) == Some(&found) {
            return;
        }
        self.found.insert(id.to_owned(), found);
        self.unwritten += 1;
        if self.unwritten >= WRITE_EVERY {
            self.write(context);
        }
    }

    /// Forgets every article `keep` answers no for.
    ///
    /// For the end of a refresh, so the notes about articles no feed carries
    /// any more do not pile up for ever.
    pub fn retain(&mut self, context: &mut Context, keep: impl Fn(&str) -> bool) {
        let before = self.found.len();
        self.found.retain(|id, _| keep(id));
        if self.found.len() != before {
            self.unwritten += 1;
            self.write(context);
        }
    }

    /// Writes the notes down, if any have been made since they last were.
    ///
    /// Called when the work that makes notes has gone quiet, and by the notes
    /// themselves every few. While the file is busy the notes stay counted,
    /// and its acknowledgement brings the write round again.
    pub fn write(&mut self, context: &mut Context) {
        if self.unwritten == 0 || self.saved.busy() {
            return;
        }
        if self.saved.retryable() {
            self.saved.retry(context);
            return;
        }
        if self.saved.save(context, encode(&self.found)) {
            self.unwritten = 0;
        }
    }
}

/// The notes as bytes: one article to a line, its identity, whether its page
/// held the article, and the words when it did.
///
/// Text rather than a binary format for the reason the subscription list is:
/// a file somebody can read in a hex dump is one somebody can mend by hand.
fn encode(found: &BTreeMap<String, Found>) -> Vec<u8> {
    let mut out = String::from(MAGIC);
    for (id, found) in found {
        let line = match found {
            Found::Nothing => format!("{id}\t-\n"),
            Found::Words(text) => {
                format!("{id}\t+\t{}\n", text.replace(['\t', '\n', '\r'], " "))
            }
        };
        // Words past the budget are left out and the article stays kept: it
        // still opens, and only a search stops short of it.
        if out.len() + line.len() > NOTES_BYTES {
            continue;
        }
        out.push_str(&line);
    }
    out.into_bytes()
}

fn decode(bytes: &[u8]) -> Option<BTreeMap<String, Found>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut found = BTreeMap::new();
    for line in text.strip_prefix(MAGIC)?.lines() {
        let mut fields = line.splitn(3, '\t');
        let id = fields.next().filter(|id| !id.is_empty())?;
        let note = match (fields.next()?, fields.next()) {
            ("-", None) => Found::Nothing,
            ("+", Some(text)) => Found::Words(text.to_owned()),
            _ => return None,
        };
        found.insert(id.to_owned(), note);
    }
    Some(found)
}
#[cfg(test)]
mod tests {
    use super::{decode, encode, Found, Notes};
    use kobo_sdk::{Command, Context, StoreRequest, StoreResult};
    use std::collections::BTreeMap;

    #[test]
    fn notes_read_back_as_they_were_written_and_a_damaged_file_is_no_notes() {
        let found = BTreeMap::from([
            ("a1".to_owned(), Found::Nothing),
            (
                "b2".to_owned(),
                Found::Words("Two lines\nof words\tand a tab.".to_owned()),
            ),
        ]);
        let read = decode(&encode(&found)).expect("the notes decode");
        assert_eq!(read.get("a1"), Some(&Found::Nothing));
        assert_eq!(
            read.get("b2"),
            Some(&Found::Words("Two lines of words and a tab.".to_owned()))
        );
        assert_eq!(decode(b"something else"), None);
        assert_eq!(decode(b"whole-articles-v1\nid\t?\n"), None);
    }

    fn loaded(context: &mut Context) -> Notes {
        let mut notes = Notes::default();
        notes.start(context);
        let key = notes.key().to_owned();
        notes.stored(context, &StoreResult::Loaded { key, value: None });
        notes
    }

    fn writes(context: &Context) -> usize {
        context
            .commands()
            .iter()
            .filter(|command| matches!(command, Command::Store(StoreRequest::ShelfWrite { .. })))
            .count()
    }

    #[test]
    fn notes_are_written_every_few_rather_than_one_file_for_each() {
        let mut context = Context::default();
        let mut notes = loaded(&mut context);
        for index in 0..super::WRITE_EVERY - 1 {
            notes.found_no_article(&mut context, &format!("id-{index}"));
        }
        assert_eq!(writes(&context), 0, "a note was written on its own");
        notes.found_article(&mut context, "last", "Some words.".to_owned());
        assert_eq!(writes(&context), 1);
        assert!(notes.found_nothing("id-0"));
        assert_eq!(notes.words_of("last"), Some("Some words."));
        assert_eq!(notes.words_of("id-0"), None);
    }

    #[test]
    fn a_note_made_before_the_file_arrived_survives_its_arrival() {
        let mut context = Context::default();
        let mut notes = Notes::default();
        notes.start(&mut context);
        notes.found_no_article(&mut context, "early");
        let key = notes.key().to_owned();
        notes.stored(&mut context, &StoreResult::Loaded { key, value: None });
        assert!(notes.found_nothing("early"));
        assert_eq!(writes(&context), 1, "the early note was never written");
    }

    #[test]
    fn letting_go_of_articles_no_feed_carries_rewrites_the_notes_once() {
        let mut context = Context::default();
        let mut notes = loaded(&mut context);
        notes.found_no_article(&mut context, "old");
        notes.found_no_article(&mut context, "new");
        notes.retain(&mut context, |id| id == "new");
        assert!(!notes.found_nothing("old"));
        assert!(notes.found_nothing("new"));
        assert_eq!(writes(&context), 1);
        notes.retain(&mut context, |id| id == "new");
        assert_eq!(
            writes(&context),
            1,
            "nothing changed and it was written again"
        );
    }
}

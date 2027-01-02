//! A word held under a finger: what a dictionary says of it, and what the
//! reader keeps of it.
//!
//! # Why this lives in the reader and not in an application
//!
//! The first application to answer a held word wrote the whole of it for
//! itself: the screen a definition is read on, the highlight, the field a
//! note is typed into, and the bookkeeping that carries one word through all
//! three. The built-in library never got any of it, so the one reader every
//! owner has could not say what a word meant. A hold is something the page
//! does, the same on every page of every application that shows one, and the
//! page is drawn here.
//!
//! # Why the reader asks nothing of the device itself
//!
//! Looking a word up is a request to the runtime, and a request needs a
//! `Context` the reader is never handed: it is a view over a document, and it
//! is told things rather than fetching them. So [`Reader::hold`] answers with
//! the word to ask about, whatever owns the context asks, and the answer comes
//! back through [`Reader::define`]. The reader in between is drawing a screen
//! that says it is looking, which is true for exactly as long as it is drawn.

use kobo_sdk::keyboard::Typing;
use kobo_sdk::{DictionaryEntry, Screen, ScreenBuilder, TextHit};
use kobo_ui::{DisplayMetrics, Face};

use crate::{
    action, AnnotationId, Chrome, Locator, Outcome, Reader, TextPosition, TextRange,
    MAX_ANNOTATIONS,
};

/// How much of a definition is offered to the panel, in characters, longest
/// first.
///
/// A dictionary entry may run to four kilobytes and the screen it is read on
/// also has to hold the word, where it came from and the way back. The layout
/// drops whatever does not fit without saying so, which for a definition means
/// a sense that stops mid-clause. Each of these is tried in turn and the first
/// that shows whole is kept, so what is cut is cut at a word and marked.
const DEFINITION_LENGTHS: [usize; 6] = [900, 640, 440, 300, 200, 120];

/// The letters a hold landed on, as a range of the book.
fn held_range(hit: TextHit) -> Option<TextRange> {
    let block = Locator::try_from(hit.context).ok()?;
    Some(TextRange {
        start: TextPosition {
            block,
            offset: hit.start,
        },
        end: TextPosition {
            block,
            offset: hit.end,
        },
    })
}

fn swept_range(sweep: kobo_ui::TextSweep) -> Option<TextRange> {
    let position = |at: kobo_ui::TextSelection| {
        Some(TextPosition {
            block: Locator::try_from(at.context).ok()?,
            offset: at.offset,
        })
    };
    Some(TextRange {
        start: position(sweep.start)?,
        end: position(sweep.end)?,
    })
}

/// The browser's search page for `words`, encoded as a form would send them.
fn web_search(words: &str) -> String {
    use std::fmt::Write as _;
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut end = words.len().min(MAX_WEB_QUERY_BYTES);
    while !words.is_char_boundary(end) {
        end -= 1;
    }
    let mut url = String::from("https://html.duckduckgo.com/html/?q=");
    for byte in words[..end].bytes() {
        match byte {
            b' ' => url.push('+'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                url.push(char::from(byte));
            }
            _ => {
                let _ = write!(url, "%{byte:02X}");
            }
        }
    }
    url
}

/// The most of a passage sent to a web search. A search engine reads the
/// first few words of a long query and ignores the rest, and the address a
/// whole paragraph makes is longer than the browser will take.
const MAX_WEB_QUERY_BYTES: usize = 200;

/// The word a finger was held on, for as long as its screen is up.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    range: TextRange,
    word: String,
    /// The specific word held, even inside a longer saved passage.
    lookup: Option<String>,
    inline: bool,
    /// What the dictionaries said. `None` until they have answered, which is
    /// a different thing from their having nothing to say.
    entries: Option<Vec<DictionaryEntry>>,
    /// Which of several definitions is on screen.
    showing: usize,
    /// Removing a noted highlight needs a second tap.
    confirming: bool,
    /// The highlight a note is being typed for.
    noting: Option<AnnotationId>,
}

impl Reader {
    /// Takes a word held on the page, and answers with the word to look up.
    ///
    /// `None` when the hold did not land on words of this book, which leaves
    /// the caller free to treat it as the plain hold it also is.
    pub fn hold(&mut self, hit: TextHit, panel: &DisplayMetrics) -> Option<String> {
        let range = held_range(hit)?;
        let word = self.text_in(range)?.trim().to_owned();
        if word.is_empty() {
            return None;
        }
        self.word = Some(Held {
            range,
            word: word.clone(),
            lookup: Some(word.clone()),
            inline: false,
            entries: None,
            showing: 0,
            confirming: false,
            noting: None,
        });
        self.set_chrome(Chrome::Word, panel);
        Some(word)
    }

    /// Takes what the dictionaries said about `word`.
    ///
    /// Answers whether the screen changed. A reply for a word the reader has
    /// since let go of is dropped: the screen it was for is no longer up, and
    /// drawing it over the page somebody went back to would take that page
    /// away again.
    pub fn define(&mut self, word: &str, entries: Vec<DictionaryEntry>) -> bool {
        let Some(held) = self
            .word
            .as_mut()
            .filter(|held| held.lookup.as_deref() == Some(word))
        else {
            return false;
        };
        if self.chrome != Chrome::Word {
            return false;
        }
        held.entries = Some(entries);
        held.showing = 0;
        true
    }

    /// The highlight already sitting on exactly the held word, if there is
    /// one.
    ///
    /// A hold names the same word by the same offsets every time, so equality
    /// is enough to find it, and finding it is what lets the second hold on a
    /// highlighted word offer to take the highlight off rather than lay
    /// another over it.
    fn kept(&self, range: TextRange) -> Option<AnnotationId> {
        self.memory
            .annotations
            .values()
            .find(|annotation| annotation.range == range)
            .map(|annotation| annotation.id)
    }

    /// A hold where sweeps are offered that found no words under it: on a
    /// heading, a picture or the margin. It closes whatever was open and
    /// opens nothing, because the only screen it could open is the list of
    /// paragraphs a reader holding the page did not ask for.
    pub(crate) fn held_on_nothing(&mut self, panel: &DisplayMetrics) -> Outcome {
        self.set_chrome(Chrome::Hidden, panel);
        Outcome::Repaint
    }

    /// Applies one of the word screen's own actions.
    pub(crate) fn word_action(&mut self, name: &str, panel: &DisplayMetrics) -> Outcome {
        let Some(held) = self.word.clone() else {
            return Outcome::Elsewhere;
        };
        match name {
            action::WORD_FULL => {
                if let Some(held) = self.word.as_mut() {
                    held.inline = false;
                }
                Outcome::Repaint
            }
            action::WORD_MENU => {
                if let Some(held) = self.word.as_mut() {
                    held.confirming = false;
                }
                self.set_chrome(Chrome::Selected, panel);
                Outcome::Repaint
            }
            action::WORD_BACK | action::WORD_NEXT => {
                let last = held
                    .entries
                    .as_ref()
                    .map_or(0, |entries| entries.len().saturating_sub(1));
                let showing = if name == action::WORD_NEXT {
                    held.showing.saturating_add(1).min(last)
                } else {
                    held.showing.saturating_sub(1)
                };
                if let Some(held) = self.word.as_mut() {
                    held.showing = showing;
                }
                Outcome::Repaint
            }
            action::WORD_CLEAR => {
                if let Some(id) = self.kept(held.range) {
                    if self.offers_sweeps
                        && !held.confirming
                        && self.memory.annotations[&id].note.is_some()
                    {
                        if let Some(held) = self.word.as_mut() {
                            held.confirming = true;
                        }
                        self.set_chrome(Chrome::Selected, panel);
                        return Outcome::Repaint;
                    }
                    let _ = self.remove_annotation(id, panel);
                }
                self.set_chrome(Chrome::Hidden, panel);
                Outcome::Save
            }
            action::WORD_HIGHLIGHT => {
                if self.keep(held.range, panel).is_none() {
                    return self.refuse_highlight(panel);
                }
                self.set_chrome(Chrome::Hidden, panel);
                Outcome::Save
            }
            // The words themselves, tapped while the menu hangs off them.
            action::SELECTED => Outcome::Repaint,
            action::SELECTED_FIND => {
                let query = held.word.split_whitespace().collect::<Vec<_>>().join(" ");
                self.begin_search(&query, panel);
                Outcome::Repaint
            }
            action::WORD_NOTE => {
                let Some(id) = self.keep(held.range, panel) else {
                    return self.refuse_highlight(panel);
                };
                // Dismissing the keyboard keeps the highlight and any previous note.
                let written = self
                    .memory
                    .annotations
                    .get(&id)
                    .and_then(|annotation| annotation.note.clone())
                    .unwrap_or_default();
                self.note.open_with(written);
                if let Some(held) = self.word.as_mut() {
                    held.noting = Some(id);
                }
                self.set_chrome(Chrome::Note, panel);
                Outcome::Save
            }
            _ => Outcome::Elsewhere,
        }
    }

    /// Keeps the run of words a finger was drawn across as a highlight, and
    /// hangs the menu of what else to do with it off it.
    ///
    /// Kept on the lift, as a reader expects: drawing a finger across words
    /// is how highlighting is done, and the menu is where it is undone, noted
    /// or searched for. A run that is exactly a highlight already kept is not
    /// laid over itself. A run that names no text here, which a page that
    /// changed under the finger can send, is dropped and the page drawn clean.
    pub fn sweep(&mut self, sweep: kobo_ui::TextSweep, panel: &DisplayMetrics) -> Outcome {
        let Some(range) = swept_range(sweep) else {
            return Outcome::Repaint;
        };
        if self
            .text_in(range)
            .is_none_or(|text| text.trim().is_empty())
        {
            self.set_chrome(Chrome::Hidden, panel);
            return Outcome::Repaint;
        }
        if self.kept(range).is_some() {
            return self.select(range, panel);
        }
        match self.annotate(range, None, panel) {
            Ok(_) => {
                self.select(range, panel);
                Outcome::Save
            }
            Err(crate::AnnotationFault::TooMany) => self.refuse_highlight(panel),
            Err(_) => {
                self.set_chrome(Chrome::Hidden, panel);
                Outcome::Repaint
            }
        }
    }

    // A saved passage can span pages after a type size change. Moving a
    // visible end must never silently discard the part on a different page.
    pub(crate) fn adjustable(&self) -> bool {
        let Some(held) = self
            .word
            .as_ref()
            .filter(|held| self.chrome == Chrome::Selected && !held.confirming)
        else {
            return false;
        };
        let visible = |at: TextPosition| {
            self.page().iter().any(|piece| {
                piece.block == at.block
                    && piece.source_offset.is_some_and(|start| {
                        at.offset >= start && crate::index_of(at.offset - start) <= piece.text.len()
                    })
            })
        };
        visible(held.range.start) && visible(held.range.end)
    }

    /// Moving a handle edits the same annotation. Keep both its identity
    /// (and colour) and any note, including when reduced to one word.
    pub fn adjust_selection(
        &mut self,
        sweep: kobo_ui::TextSweep,
        panel: &DisplayMetrics,
    ) -> Outcome {
        let Some(previous) = self
            .word
            .as_ref()
            .filter(|_| self.adjustable())
            .map(|held| held.range)
        else {
            return Outcome::Repaint;
        };
        let Some(range) = swept_range(sweep) else {
            return Outcome::Repaint;
        };
        if previous == range
            || self
                .text_in(range)
                .is_none_or(|text| text.trim().is_empty())
        {
            return Outcome::Repaint;
        }
        let Some(id) = self.kept(previous) else {
            return self.sweep(sweep, panel);
        };
        // Do not merge two notes or make one unreachable under an identical mark.
        if self.kept(range).is_some() {
            return Outcome::Repaint;
        }
        if let Some(annotation) = self.memory.annotations.get_mut(&id) {
            annotation.range = range;
        }
        self.select(range, panel);
        Outcome::Save
    }

    /// Picks out the one word a finger was held on, as [`Reader::sweep`]
    /// picks out a run. `Elsewhere` when the hold was not on words of the
    /// book, which leaves it to be the plain hold it also is.
    pub fn select_word(&mut self, hit: TextHit, panel: &DisplayMetrics) -> Outcome {
        // A word inside a highlight is a way to that highlight: the menu is
        // for the whole of it, so it can be taken off or noted.
        let Some(word) = held_range(hit) else {
            return Outcome::Elsewhere;
        };
        let Some(text) = self.text_in(word).filter(|text| !text.trim().is_empty()) else {
            return Outcome::Elsewhere;
        };
        let range = self
            .memory
            .annotations
            .values()
            .rev()
            .find(|kept| kept.range.start <= word.start && word.end <= kept.range.end)
            .map_or(word, |kept| kept.range);
        let outcome = self.select(range, panel);
        if let Some(held) = &mut self.word {
            held.lookup = Some(text);
        }
        outcome
    }

    fn select(&mut self, range: TextRange, panel: &DisplayMetrics) -> Outcome {
        let Some(word) = self.text_in(range).map(|text| text.trim().to_owned()) else {
            self.set_chrome(Chrome::Hidden, panel);
            return Outcome::Repaint;
        };
        if word.is_empty() {
            self.set_chrome(Chrome::Hidden, panel);
            return Outcome::Repaint;
        }
        self.set_chrome(Chrome::Hidden, panel);
        self.word = Some(Held {
            range,
            lookup: (!word.contains(char::is_whitespace)).then(|| word.clone()),
            inline: false,
            word,
            entries: None,
            showing: 0,
            confirming: false,
            noting: None,
        });
        self.set_chrome(Chrome::Selected, panel);
        Outcome::Repaint
    }

    /// Ask about the word under the finger without losing the passage.
    pub fn lookup_selection(&mut self, panel: &DisplayMetrics) -> Option<String> {
        if self.chrome != Chrome::Selected {
            return None;
        }
        let held = self.word.as_mut()?;
        let word = held.lookup.clone()?;
        held.inline = true;
        self.set_chrome(Chrome::Word, panel);
        Some(word)
    }

    pub(crate) fn inline_definition(&self) -> bool {
        self.chrome == Chrome::Word && self.word.as_ref().is_some_and(|held| held.inline)
    }

    pub(crate) fn definition_menu(&self, panel: ScreenBuilder) -> ScreenBuilder {
        let Some(held) = &self.word else {
            return panel;
        };
        let word = held.lookup.as_deref().unwrap_or(&held.word);
        let panel = match &held.entries {
            None => panel
                .heading(crate::opening(word, 30))
                .secondary("Looking up…"),
            Some(entries) => match entries.get(held.showing) {
                None => panel
                    .heading(crate::opening(word, 30))
                    .text("No definition found.")
                    .button(action::WORD_FULL, "Add a dictionary"),
                Some(entry) => {
                    let panel = panel
                        .heading(kobo_ui::drawable_in(
                            &crate::opening(&entry.headword, 30),
                            Face::Text,
                        ))
                        .secondary(kobo_ui::drawable_in(
                            &crate::opening(&entry.dictionary, 40),
                            Face::Text,
                        ))
                        .text(kobo_ui::drawable_in(
                            &crate::opening(&entry.definition, 160),
                            Face::Text,
                        ));
                    if entries.len() > 1 || entry.definition.chars().count() > 160 {
                        panel.button(action::WORD_FULL, "Full entry")
                    } else {
                        panel
                    }
                }
            },
        };
        panel.button(action::WORD_MENU, "Back to selection")
    }

    /// What can be done with the words picked out.
    pub(crate) fn selection_menu(&self, panel: ScreenBuilder) -> ScreenBuilder {
        let Some(held) = &self.word else {
            return panel;
        };
        if held.confirming {
            return panel
                .button(action::WORD_MENU, "Keep note")
                .button(action::WORD_CLEAR, "Delete note and highlight");
        }
        let panel = if self.kept(held.range).is_some() {
            panel.button(action::WORD_CLEAR, "Remove highlight")
        } else {
            panel.button(action::WORD_HIGHLIGHT, "Highlight")
        };
        let noted = self
            .kept(held.range)
            .and_then(|id| self.memory.annotations.get(&id))
            .is_some_and(|a| a.note.is_some());
        let panel = panel.button(
            action::WORD_NOTE,
            if noted { "Edit note" } else { "Add note" },
        );
        let panel = if held.lookup.is_none() {
            panel
        } else {
            panel.button(action::SELECTED_LOOKUP, "Look up")
        };
        panel
            .button(action::SELECTED_FIND, "Search in book")
            .button(web_search(&held.word), "Search the web")
    }

    /// `spans` and `links` of the piece with the words picked out washed and
    /// made the anchor the menu hangs from.
    ///
    /// The wash is the plain grey, whatever panel this is: colour is what a
    /// kept highlight has, and these are not kept yet. A link of the book's
    /// own that the words cross is left off while they are picked out, so a
    /// tap on them is the menu's and not a jump somewhere else.
    pub(crate) fn showing_selection(
        &self,
        piece: &crate::Piece,
        offset: u32,
        spans: Vec<kobo_ui::RichTextSpan>,
        links: Vec<(String, usize, usize)>,
    ) -> (Vec<kobo_ui::RichTextSpan>, Vec<(String, usize, usize)>) {
        let Some(held) = self
            .word
            .as_ref()
            .filter(|_| self.chrome == Chrome::Selected || self.inline_definition())
        else {
            return (spans, links);
        };
        let range = held.range;
        // A highlight already shows in its own colour; only words not yet
        // kept need the plain wash to be seen as picked out.
        let kept = self.kept(range).is_some();
        if piece.block < range.start.block || piece.block > range.end.block {
            return (spans, links);
        }
        let begins = usize::try_from(offset).unwrap_or(usize::MAX);
        let ends = begins.saturating_add(piece.text.len());
        let from = if piece.block == range.start.block {
            usize::try_from(range.start.offset).unwrap_or(usize::MAX)
        } else {
            0
        };
        let to = if piece.block == range.end.block {
            usize::try_from(range.end.offset).unwrap_or(0)
        } else {
            usize::MAX
        };
        let (from, to) = (from.max(begins), to.min(ends));
        if from >= to {
            return (spans, links);
        }
        let (start, end) = (from - begins, to - begins);
        let spans = if kept {
            spans
        } else {
            kobo_ui::washed_spans(
                &spans,
                &piece.text,
                &[kobo_ui::Wash {
                    start,
                    end,
                    tint: None,
                }],
            )
        };
        let mut links: Vec<_> = links
            .into_iter()
            .filter(|(_, a, b)| *b <= start || end <= *a)
            .collect();
        links.insert(0, (action::SELECTED.to_owned(), start, end));
        (spans, links)
    }

    /// The highlight on `range`, made now if the word had none.
    fn keep(&mut self, range: TextRange, panel: &DisplayMetrics) -> Option<AnnotationId> {
        self.kept(range)
            .or_else(|| self.annotate(range, None, panel).ok())
    }

    /// Says the word could not be highlighted, back on the page.
    ///
    /// The only refusal a held word can meet is the ceiling on how many a
    /// book keeps, because the word came from the page and so is certainly
    /// there to mark.
    fn refuse_highlight(&mut self, panel: &DisplayMetrics) -> Outcome {
        self.set_chrome(Chrome::Hidden, panel);
        // Not "this book": the same reader shows articles and papers.
        self.report(format!(
            "There are already {MAX_ANNOTATIONS} highlights here, which is as many as can be kept."
        ));
        Outcome::Repaint
    }

    /// Offers `action` to the note field while it is open.
    ///
    /// `None` when the field is closed or the action is not the field's, so
    /// everything else the reader answers is still reached.
    pub(crate) fn note_typed(
        &mut self,
        action: kobo_ui::ActionId,
        panel: &DisplayMetrics,
    ) -> Option<Outcome> {
        if self.chrome != Chrome::Note {
            return None;
        }
        let typed = self.note.handle(action)?;
        if typed == Typing::Changed {
            return Some(Outcome::Repaint);
        }
        // Anything but a submitted note leaves what was written before as it
        // was: a blank or abandoned field keeps the highlight and takes
        // nothing away.
        if let Typing::Submitted(note) = typed {
            if let Some(id) = self.word.as_ref().and_then(|held| held.noting) {
                let _ = self.edit_annotation_note(id, Some(&note));
            }
        }
        self.set_chrome(Chrome::Hidden, panel);
        Some(Outcome::Save)
    }

    /// The field a note is typed into.
    pub(crate) fn note_screen(&self, title: &str) -> Screen {
        let passage = self.word.as_ref().map_or_else(String::new, |held| {
            let words = held.word.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("“{}”", crate::opening(&words, 88))
        });
        ScreenBuilder::new("reader-note")
            .top_bar(kobo_ui::drawable_in(title, Face::Text))
            .text_entry_with_hint(&self.note, "Your note", &passage, "Save note")
            .build()
    }

    /// What the dictionaries said about the held word, and the ways to keep
    /// it.
    pub(crate) fn word_screen(&self, title: &str) -> Screen {
        let Some(held) = &self.word else {
            return self.book_screen(title);
        };
        let mut drawn = self.word_page(title, held, DEFINITION_LENGTHS[0]);
        for most in DEFINITION_LENGTHS.into_iter().skip(1) {
            if crate::shows_whole(&drawn, &self.panel) {
                break;
            }
            drawn = self.word_page(title, held, most);
        }
        drawn
    }

    /// How to add a dictionary that could have this book's words.
    ///
    /// The command that fetches an English one needs no file, which is what
    /// most owners do not have. It is of no use for a book in another
    /// language, and a book that names none is most often an English one.
    fn adding_a_dictionary(&self) -> (&'static str, &'static str) {
        let english = self.document.language.as_deref().is_none_or(|language| {
            language.split(['-', '_']).next().is_some_and(|tag| {
                tag.eq_ignore_ascii_case("en") || tag.eq_ignore_ascii_case("eng")
            })
        });
        if english {
            (
                "To add an English dictionary, run this on your computer.",
                "kobo dict install webster-1913",
            )
        } else {
            (
                "To add one, run this on your computer with a dictionary file.",
                "kobo dict install FILE",
            )
        }
    }

    fn word_page(&self, title: &str, held: &Held, most: usize) -> Screen {
        let screen =
            ScreenBuilder::new("reader-word").top_bar(kobo_ui::drawable_in(title, Face::Text));
        let screen = match &held.entries {
            None => screen
                .heading(kobo_ui::drawable_in(
                    held.lookup.as_deref().unwrap_or(&held.word),
                    Face::Text,
                ))
                .activity("Looking up", None),
            Some(entries) => match entries.get(held.showing.min(entries.len().saturating_sub(1))) {
                // Whether no dictionary is installed or none of them has the
                // word, the runtime's answer is the same empty list, so this
                // says the one thing that is true of both and then how to
                // change it. The command is set as a command: inside the
                // sentence it would be wrapped at its hyphens and nobody
                // could type it back.
                None => {
                    let (how, command) = self.adding_a_dictionary();
                    screen
                        .heading(kobo_ui::drawable_in(
                            held.lookup.as_deref().unwrap_or(&held.word),
                            Face::Text,
                        ))
                        .text("No dictionary on this reader has this word.")
                        .secondary(how)
                        .command(command)
                }
                Some(entry) => {
                    let screen = screen
                        .heading(kobo_ui::drawable_in(&entry.headword, Face::Text))
                        .secondary(kobo_ui::drawable_in(&entry.dictionary, Face::Text))
                        .text(kobo_ui::drawable_in(
                            &crate::opening(&entry.definition, most),
                            Face::Text,
                        ));
                    if entries.len() > 1 {
                        screen
                            .page_turns(action::WORD_BACK, action::WORD_NEXT)
                            .page_position(
                                u16::try_from(held.showing + 1).unwrap_or(u16::MAX),
                                u16::try_from(entries.len()).unwrap_or(u16::MAX),
                            )
                    } else {
                        screen
                    }
                }
            },
        };
        if !self.offers_marks {
            return screen.button(action::BOOK, "Back to the page").build();
        }
        // The verbs sit in the band at the foot, which the layout reserves
        // before it places a line of the definition, so a long entry loses
        // its last words rather than the way to keep the one it defines.
        let noted = self
            .kept(held.range)
            .and_then(|id| self.memory.annotations.get(&id))
            .is_some_and(|annotation| annotation.note.is_some());
        let note = if noted { "Edit note" } else { "Add note" };
        let mark = if self.kept(held.range).is_some() {
            (action::WORD_CLEAR, "Remove highlight")
        } else {
            (action::WORD_HIGHLIGHT, "Highlight")
        };
        screen
            .action_bar([
                (action::BOOK, "Back to the book"),
                mark,
                (action::WORD_NOTE, note),
            ])
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Memory;
    use kobo_doc::{Block, Document};
    use kobo_ui::{Node, QuoteRole, TextScale};

    /// Drawn with a hyphen that does not break, so the command is never
    /// wrapped inside the word.
    const COMMAND: &str = "kobo dict install webster\u{2011}1913";

    fn panel() -> DisplayMetrics {
        DisplayMetrics::default()
    }

    fn book() -> Reader {
        book_on(&panel())
    }

    fn book_on(panel: &DisplayMetrics) -> Reader {
        let document = Document {
            blocks: vec![
                Block::Paragraph("The heron stood in the shallows.".into()),
                Block::Paragraph("Nothing else moved on the river.".into()),
            ],
            ..Document::default()
        };
        Reader::open(document, Memory::default(), panel)
    }

    /// "heron", as the layout reports a hold on it.
    fn heron() -> TextHit {
        TextHit {
            context: 0,
            start: 4,
            end: 9,
        }
    }

    fn entry(headword: &str, definition: &str) -> DictionaryEntry {
        DictionaryEntry {
            dictionary: "Pocket English".into(),
            language: "en".into(),
            headword: headword.into(),
            definition: definition.into(),
        }
    }

    fn words(screen: &Screen) -> Vec<String> {
        screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Heading { text, .. }
                | Node::Text { text, .. }
                | Node::Secondary { text, .. }
                | Node::Quote { text, .. } => Some(text.clone()),
                Node::Activity { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn bar(screen: &Screen) -> Vec<String> {
        screen.nav_bar.as_ref().map_or_else(Vec::new, |bar| {
            bar.destinations
                .iter()
                .map(|item| item.label.clone())
                .collect()
        })
    }

    #[test]
    fn a_held_word_is_the_word_asked_about_and_the_screen_says_it_is_looking() {
        let mut reader = book();
        assert_eq!(reader.hold(heron(), &panel()).as_deref(), Some("heron"));
        assert_eq!(reader.chrome(), Chrome::Word);
        let screen = reader.screen("A Book");
        assert_eq!(words(&screen), ["heron", "Looking up"]);
        assert_eq!(bar(&screen), ["Back to the book", "Highlight", "Add note"]);
    }

    #[test]
    fn a_hold_that_names_no_words_of_the_book_is_left_alone() {
        let mut reader = book();
        let off_the_end = TextHit {
            context: 0,
            start: 4,
            end: 900,
        };
        assert_eq!(reader.hold(off_the_end, &panel()), None);
        let no_such_block = TextHit {
            context: 40,
            start: 0,
            end: 3,
        };
        assert_eq!(reader.hold(no_such_block, &panel()), None);
        assert_eq!(reader.chrome(), Chrome::Hidden);
    }

    #[test]
    fn a_word_no_dictionary_has_says_so_and_sets_the_way_to_add_one_as_a_command() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        assert!(reader.define("heron", Vec::new()));
        let screen = reader.screen("A Book");
        assert_eq!(
            words(&screen),
            [
                "heron",
                "No dictionary on this reader has this word.",
                "To add an English dictionary, run this on your computer.",
                COMMAND,
            ]
        );
        assert!(
            screen.nodes.iter().any(|node| matches!(
                node,
                Node::Quote { role: QuoteRole::Command, text, .. } if text == COMMAND
            )),
            "the command is set as a command, not inside a sentence"
        );
        assert!(crate::shows_whole(&screen, &panel()));
    }

    #[test]
    fn a_book_in_another_language_is_not_offered_the_english_dictionary() {
        let command = |language: Option<&str>| {
            let document = Document {
                blocks: vec![Block::Paragraph("The heron stood in the shallows.".into())],
                language: language.map(str::to_owned),
                ..Document::default()
            };
            let mut reader = Reader::open(document, Memory::default(), &panel());
            reader.hold(heron(), &panel());
            reader.define("heron", Vec::new());
            words(&reader.screen("A Book")).pop().expect("a command")
        };
        for english in [None, Some("en"), Some("en-GB"), Some("EN_us"), Some("eng")] {
            assert_eq!(command(english), COMMAND);
        }
        for other in ["fr", "pt-BR", "enm", "ru"] {
            assert_eq!(command(Some(other)), "kobo dict install FILE");
        }
    }

    #[test]
    fn a_definition_is_shown_under_its_headword_with_the_dictionary_it_came_from() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        reader.define(
            "heron",
            vec![
                entry("heron", "A long-legged wading bird."),
                entry("heron", "A surname."),
            ],
        );
        let screen = reader.screen("A Book");
        assert_eq!(
            words(&screen),
            ["heron", "Pocket English", "A long-legged wading bird."]
        );
        assert_eq!(
            screen.page_turns.and_then(|turns| turns.position),
            Some((1, 2)),
            "two definitions are paged between rather than stacked"
        );
        assert_eq!(reader.act(action::WORD_NEXT, &panel()), Outcome::Repaint);
        assert_eq!(words(&reader.screen("A Book"))[2], "A surname.");
        reader.act(action::WORD_NEXT, &panel());
        assert_eq!(
            words(&reader.screen("A Book"))[2],
            "A surname.",
            "the last definition is where turning on stops"
        );
        reader.act(action::WORD_BACK, &panel());
        assert_eq!(
            words(&reader.screen("A Book"))[2],
            "A long-legged wading bird."
        );
    }

    #[test]
    fn an_answer_for_a_word_already_let_go_of_does_not_come_back_over_the_page() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        assert!(
            !reader.define("river", vec![entry("river", "A stream.")]),
            "an answer about another word is not this screen's"
        );
        reader.act(action::BOOK, &panel());
        assert!(!reader.define("heron", vec![entry("heron", "A bird.")]));
        assert_eq!(reader.chrome(), Chrome::Hidden);
    }

    #[test]
    fn the_longest_definition_is_cut_to_what_the_panel_shows_at_every_text_size() {
        let long = "A long-legged wading bird of the shallows. ".repeat(95);
        for scale in TextScale::STEPS {
            let mut metrics = panel();
            metrics.text_scale = scale;
            let mut reader = book_on(&metrics);
            reader.hold(heron(), &metrics);
            reader.define("heron", vec![entry("heron", &long), entry("heron", &long)]);
            let screen = reader.screen("A Book");
            assert!(
                crate::shows_whole(&screen, &metrics),
                "the definition ran off the panel at {}%",
                scale.percent()
            );
            let shown = &words(&screen)[2];
            assert!(shown.ends_with('\u{2026}'), "what was cut is marked as cut");
            assert_eq!(bar(&screen).len(), 3, "the ways to keep the word stay");
        }
    }

    #[test]
    fn highlighting_a_held_word_marks_those_letters_and_goes_back_to_the_page() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        assert_eq!(reader.act(action::WORD_HIGHLIGHT, &panel()), Outcome::Save);
        assert_eq!(reader.chrome(), Chrome::Hidden);
        let kept = reader.annotations();
        assert_eq!(kept.len(), 1);
        assert_eq!(reader.text_in(kept[0].range).as_deref(), Some("heron"));
        assert_eq!(kept[0].note, None);
    }

    #[test]
    fn holding_a_highlighted_word_offers_to_take_the_highlight_off_rather_than_add_another() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        reader.act(action::WORD_HIGHLIGHT, &panel());
        reader.hold(heron(), &panel());
        assert_eq!(
            bar(&reader.screen("A Book")),
            ["Back to the book", "Remove highlight", "Add note"]
        );
        assert_eq!(reader.act(action::WORD_CLEAR, &panel()), Outcome::Save);
        assert!(reader.annotations().is_empty());
        assert_eq!(reader.chrome(), Chrome::Hidden);
    }

    #[test]
    fn asking_for_a_note_highlights_the_word_first_and_opens_the_field() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        assert_eq!(reader.act(action::WORD_NOTE, &panel()), Outcome::Save);
        assert_eq!(reader.chrome(), Chrome::Note);
        assert_eq!(reader.annotations().len(), 1);
        assert_eq!(words(&reader.screen("A Book"))[0], "Your note");
        // Back from the field keeps the highlight and closes the field.
        assert_eq!(
            reader.act_on(kobo_ui::ActionId::BACK, &panel()),
            Outcome::Repaint
        );
        assert_eq!(reader.chrome(), Chrome::Hidden);
        assert_eq!(reader.annotations().len(), 1);
    }

    #[test]
    fn back_from_a_definition_returns_to_the_page_and_every_control_on_it_answers() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        for name in [
            action::WORD_HIGHLIGHT,
            action::WORD_NOTE,
            action::WORD_BACK,
            action::WORD_NEXT,
            action::WORD_CLEAR,
        ] {
            let mut reader = reader.clone();
            assert_ne!(
                reader.act_on(kobo_sdk::action_id(name), &panel()),
                Outcome::Elsewhere,
                "{name} reached the screen and nothing answered it"
            );
        }
        assert_eq!(
            reader.act_on(kobo_ui::ActionId::BACK, &panel()),
            Outcome::Repaint
        );
        assert_eq!(reader.chrome(), Chrome::Hidden);
        assert_eq!(
            reader.act_on(kobo_sdk::action_id(action::WORD_HIGHLIGHT), &panel()),
            Outcome::Elsewhere,
            "the word was let go of with its screen"
        );
    }

    #[test]
    fn a_saved_note_sits_under_the_word_it_belongs_to() {
        let mut reader = book();
        reader.hold(heron(), &panel());
        reader.act(action::WORD_NOTE, &panel());
        let id = reader.annotations()[0].id;
        reader
            .edit_annotation_note(id, Some("seen at dusk"))
            .unwrap();
        reader.act(action::HIGHLIGHTS, &panel());
        let screen = reader.screen("A Book");
        assert!(screen.nodes.iter().any(|node| matches!(node,
            Node::Section { title, .. } if title == "Highlights and notes"
        )));
        assert!(screen.nodes.iter().any(|node| matches!(node,
            Node::Rows { rows, .. } if rows.iter().any(|row| row.title == "heron" && row.summary == "seen at dusk")
        )));
    }

    fn swept(from: (u64, u32), to: (u64, u32)) -> kobo_ui::TextSweep {
        kobo_ui::TextSweep {
            start: kobo_ui::TextSelection {
                context: from.0,
                offset: from.1,
            },
            end: kobo_ui::TextSelection {
                context: to.0,
                offset: to.1,
            },
        }
    }

    /// The colours the page draws its highlights in, run by run.
    fn tints_on_page(reader: &Reader) -> Vec<Option<kobo_ui::Accent>> {
        reader
            .screen("A Book")
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::RichText { spans, .. } => Some(spans.clone()),
                _ => None,
            })
            .flatten()
            .filter(|span| span.presentation.highlighted)
            .map(|span| span.presentation.tint)
            .collect()
    }

    #[test]
    fn a_run_swept_across_two_paragraphs_is_kept_as_one_highlight_of_exactly_those_words() {
        let mut reader = book();
        let outcome = reader.sweep(swept((0, 4), (1, 12)), &panel());
        assert_eq!(outcome, Outcome::Save);
        let kept = reader.annotations();
        assert_eq!(kept.len(), 1);
        assert_eq!(
            reader.text_in(kept[0].range).as_deref(),
            Some("heron stood in the shallows.\nNothing else")
        );
    }

    #[test]
    fn sweeping_a_run_already_highlighted_lays_no_second_highlight_over_it() {
        let mut reader = book();
        reader.sweep(swept((0, 4), (0, 20)), &panel());
        assert_eq!(
            reader.sweep(swept((0, 4), (0, 20)), &panel()),
            Outcome::Repaint
        );
        assert_eq!(reader.annotations().len(), 1);
    }

    #[test]
    fn a_sweep_that_names_no_text_here_keeps_nothing_and_draws_the_page_clean() {
        let mut reader = book();
        assert_eq!(
            reader.sweep(swept((7, 0), (7, 4)), &panel()),
            Outcome::Repaint
        );
        assert!(reader.annotations().is_empty());
    }

    #[test]
    fn highlights_made_one_after_another_come_out_in_different_colours() {
        let mut reader = book();
        reader.sweep(swept((0, 4), (0, 9)), &panel());
        reader.sweep(swept((0, 23), (0, 31)), &panel());
        reader.sweep(swept((1, 0), (1, 7)), &panel());
        assert_eq!(
            tints_on_page(&reader),
            [
                Some(kobo_ui::Accent::Amber),
                Some(kobo_ui::Accent::Blue),
                Some(kobo_ui::Accent::Green)
            ]
        );
    }

    #[test]
    fn the_colour_of_a_highlight_is_not_written_into_the_reading_record() {
        // An earlier Books refuses a record it cannot write back byte for
        // byte, so a line it does not know would cost a reader every place
        // and mark after going back a version.
        let mut reader = book();
        reader.sweep(swept((0, 4), (0, 9)), &panel());
        let written = String::from_utf8(reader.memory().encode()).expect("text");
        assert_eq!(
            written
                .lines()
                .filter(|line| line.starts_with("ann "))
                .count(),
            1
        );
        assert!(written.lines().all(|line| {
            ["at ", "scale ", "ann ", "next-ann "]
                .iter()
                .any(|known| line.starts_with(known))
        }));
        assert_eq!(
            Memory::decode(written.as_bytes()).encode(),
            written.into_bytes()
        );
    }

    #[test]
    fn a_page_asks_for_sweeps_only_once_offered_and_names_the_next_highlights_colour() {
        let mut reader = book();
        assert!(!reader.screen("A Book").sweep);
        reader.offer_sweeps(true);
        let screen = reader.screen("A Book");
        assert!(screen.sweep);
        assert_eq!(screen.sweep_tint, Some(kobo_ui::Accent::Amber));
        reader.sweep(swept((0, 4), (0, 9)), &panel());
        assert_eq!(
            reader.screen("A Book").sweep_tint,
            Some(kobo_ui::Accent::Blue)
        );
    }

    /// The labels of the menu hanging off the words picked out, top to bottom.
    fn menu(reader: &Reader) -> Vec<String> {
        let screen = reader.screen("A Book");
        let Some(overlay) = screen.overlay else {
            return Vec::new();
        };
        overlay
            .nodes
            .iter()
            .filter_map(|node| match node {
                Node::Button { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn offering_sweeps() -> Reader {
        let mut reader = book();
        reader.offer_sweeps(true);
        reader
    }

    #[test]
    fn a_lifted_sweep_is_kept_and_the_menu_over_it_offers_to_take_it_off_again() {
        let mut reader = offering_sweeps();
        assert_eq!(
            reader.sweep(swept((0, 4), (0, 20)), &panel()),
            Outcome::Save
        );
        assert_eq!(reader.annotations().len(), 1);
        assert_eq!(reader.chrome, Chrome::Selected);
        assert_eq!(
            menu(&reader),
            [
                "Remove highlight",
                "Add note",
                "Search in book",
                "Search the web"
            ]
        );
        assert!(reader.lookup_selection(&panel()).is_none());
        assert_eq!(reader.act(action::WORD_CLEAR, &panel()), Outcome::Save);
        assert!(reader.annotations().is_empty());
        assert_eq!(reader.chrome, Chrome::Hidden);
    }

    #[test]
    fn a_word_held_without_drawing_on_is_picked_out_under_the_menu_and_kept_only_when_asked() {
        let mut reader = offering_sweeps();
        assert_eq!(reader.select_word(heron(), &panel()), Outcome::Repaint);
        assert!(reader.annotations().is_empty());
        assert_eq!(
            menu(&reader),
            [
                "Highlight",
                "Add note",
                "Look up",
                "Search in book",
                "Search the web"
            ]
        );
        assert_eq!(reader.act(action::WORD_HIGHLIGHT, &panel()), Outcome::Save);
        assert_eq!(reader.annotations().len(), 1);
    }

    #[test]
    fn a_word_held_inside_a_highlight_picks_out_the_whole_highlight() {
        let mut reader = offering_sweeps();
        reader.sweep(swept((0, 0), (0, 18)), &panel());
        reader.act_on(kobo_ui::ActionId::BACK, &panel());
        assert_eq!(reader.select_word(heron(), &panel()), Outcome::Repaint);
        assert_eq!(menu(&reader)[0], "Remove highlight");
        assert_eq!(
            reader.word.as_ref().map(|held| held.word.as_str()),
            Some("The heron stood in")
        );
    }

    #[test]
    fn looking_up_one_word_inside_a_noted_passage_leaves_the_note_with_the_passage() {
        let mut reader = offering_sweeps();
        reader.sweep(swept((0, 0), (0, 18)), &panel());
        let id = reader.annotations()[0].id;
        reader
            .edit_annotation_note(id, Some("A nesting bird"))
            .unwrap();
        reader.act_on(kobo_ui::ActionId::BACK, &panel());
        reader.select_word(heron(), &panel());
        assert!(menu(&reader).contains(&"Edit note".to_owned()));
        assert_eq!(reader.lookup_selection(&panel()).as_deref(), Some("heron"));
        assert!(reader.define("heron", vec![entry("heron", "A wading bird.")]));
        assert!(reader.screen("Book").overlay.is_some());
        reader.act(action::WORD_MENU, &panel());
        assert!(!reader.define("heron", Vec::new()));
        assert_eq!(reader.act(action::WORD_CLEAR, &panel()), Outcome::Repaint);
        assert_eq!(menu(&reader), ["Keep note", "Delete note and highlight"]);
        reader.act(action::WORD_MENU, &panel());
        assert_eq!(
            reader.annotations()[0].note.as_deref(),
            Some("A nesting bird")
        );
        reader.act(action::WORD_CLEAR, &panel());
        assert_eq!(reader.act(action::WORD_CLEAR, &panel()), Outcome::Save);
        assert!(reader.annotations().is_empty());
    }

    #[test]
    fn resizing_onto_another_highlight_or_an_invalid_range_leaves_both_marks_alone() {
        let mut reader = offering_sweeps();
        let other = swept((0, 4), (0, 9));
        reader.sweep(other, &panel());
        reader.sweep(swept((0, 4), (1, 7)), &panel());
        let before = reader.memory().encode();
        for invalid in [other, swept((0, 4), (9, 0)), swept((1, 6), (0, 1))] {
            assert_eq!(reader.adjust_selection(invalid, &panel()), Outcome::Repaint);
            assert_eq!(reader.memory().encode(), before);
        }
    }

    #[test]
    fn a_hold_that_found_no_words_opens_no_screen_where_sweeps_are_offered() {
        let mut reader = offering_sweeps();
        assert_eq!(reader.act(action::HOLD, &panel()), Outcome::Repaint);
        assert_eq!(reader.chrome, Chrome::Hidden);
        assert!(reader.screen("A Book").overlay.is_none());
    }

    #[test]
    fn searching_the_book_for_picked_out_words_looks_for_them_on_one_line() {
        let mut reader = offering_sweeps();
        reader.sweep(swept((0, 23), (1, 7)), &panel());
        assert_eq!(
            reader.act(action::SELECTED_FIND, &panel()),
            Outcome::Repaint
        );
        assert_eq!(reader.chrome, Chrome::Found);
        assert!(reader.is_searching());
        let said = format!("{:?}", reader.screen("A Book"));
        assert!(said.contains("shallows. Nothing"), "{said}");
    }

    #[test]
    fn the_web_search_for_picked_out_words_is_the_browsers_search_page_with_them_encoded() {
        assert_eq!(
            web_search("caf\u{e9} & the\nheron"),
            "https://html.duckduckgo.com/html/?q=caf%C3%A9+%26+the+heron"
        );
        let long = "word ".repeat(100);
        assert!(web_search(&long).len() < 260);
    }

    #[test]
    fn the_words_picked_out_are_the_anchor_the_menu_hangs_from() {
        let mut reader = offering_sweeps();
        reader.select_word(heron(), &panel());
        let screen = reader.screen("A Book");
        let layout = screen.layout_for(&panel());
        assert!(layout
            .rect_of_action(kobo_sdk::action_id(action::SELECTED))
            .is_some());
    }
}

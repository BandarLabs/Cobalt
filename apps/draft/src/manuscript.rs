//! The words of one draft, and the only ways they change.
//!
//! A draft is written forwards. Characters are added at the end and taken
//! from the end, which is how a page is drafted on a typewriter and how the
//! keys drawn on the panel have always worked: moving a caret back into a
//! sentence means a repaint for every step of it, on a panel that takes a
//! tenth of a second a repaint. Going back to rework a paragraph is what the
//! copy on a computer is for.
//!
//! The text is kept as paragraphs rather than as one string with line breaks
//! in it, because a paragraph is the unit everything else here works in: the
//! page is set a paragraph at a time, the paragraph being written is the one
//! drawn in full ink, and a draft is saved in runs of whole paragraphs.

/// The most bytes one paragraph holds before the next word starts another.
///
/// Nobody writes a paragraph this long on purpose; it is some six thousand
/// words. The bound exists because a paragraph is saved whole, and a value
/// in the store has a size it cannot pass.
pub const MAX_PARAGRAPH_BYTES: usize = 40 * 1024;

/// The most bytes of a draft kept under one key in the store.
///
/// A draft is saved in pieces so that typing a word rewrites a few thousand
/// words at most, however long the draft has grown. A piece is closed at the
/// end of the paragraph that takes it past this size, and only the last piece
/// is ever rewritten.
pub const PIECE_BYTES: usize = 24 * 1024;

/// The words of a draft.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Manuscript {
    /// Never empty. The last paragraph is the one being written, and is the
    /// only one that may be empty.
    paragraphs: Vec<String>,
    /// The paragraph each saved piece starts at. The first is always zero.
    pieces: Vec<usize>,
    /// Count a word on its first character so drawing the footer never
    /// needs to scan the paragraph being written.
    word_count: usize,
}

impl Default for Manuscript {
    fn default() -> Self {
        Self {
            paragraphs: vec![String::new()],
            pieces: vec![0],
            word_count: 0,
        }
    }
}

/// What a key did to the draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edit {
    /// Nothing changed, so nothing needs drawing or saving.
    Nothing,
    /// The paragraph being written changed.
    Typed,
    /// A paragraph was finished or reopened, so the one in full ink is a
    /// different one.
    Paragraph,
}

impl Manuscript {
    /// Puts a draft back together from its saved pieces, in order.
    ///
    /// Each piece is whole paragraphs, each ended by a line break. A draft
    /// with no pieces is an empty page.
    #[must_use]
    pub fn from_pieces(pieces: &[String]) -> Self {
        let mut draft = Self {
            paragraphs: Vec::new(),
            pieces: Vec::new(),
            word_count: 0,
        };
        for piece in pieces {
            draft.pieces.push(draft.paragraphs.len());
            draft.paragraphs.extend(
                piece
                    .strip_suffix('\n')
                    .unwrap_or(piece)
                    .split('\n')
                    .map(str::to_owned),
            );
        }
        if draft.paragraphs.is_empty() {
            return Self::default();
        }
        draft.word_count = draft
            .paragraphs
            .iter()
            .map(|paragraph| words_in(paragraph))
            .sum();
        draft
    }

    /// How many pieces the draft is saved as.
    #[must_use]
    pub fn pieces(&self) -> usize {
        self.pieces.len()
    }

    /// The text of one saved piece: its paragraphs, each ended by a line
    /// break.
    ///
    /// Ended rather than separated, so that no piece is ever nothing at all.
    /// A piece that has just been opened holds one empty paragraph, and
    /// written as separated paragraphs that is no bytes, which the store
    /// cannot tell from a piece that was never written. The paragraph break
    /// that opened it would then be lost with the next flat battery.
    #[must_use]
    pub fn piece(&self, index: usize) -> Option<String> {
        let start = *self.pieces.get(index)?;
        let end = self
            .pieces
            .get(index + 1)
            .copied()
            .unwrap_or(self.paragraphs.len());
        let mut text = self.paragraphs[start..end].join("\n");
        text.push('\n');
        Some(text)
    }

    /// Every paragraph, the one being written last.
    #[must_use]
    pub fn paragraphs(&self) -> &[String] {
        &self.paragraphs
    }

    /// Whether nothing has been written.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        self.paragraphs
            .iter()
            .all(|paragraph| paragraph.trim().is_empty())
    }

    /// How many words the draft holds.
    #[must_use]
    pub fn words(&self) -> usize {
        self.word_count
    }

    /// What the draft is called: the start of its first line.
    ///
    /// A draft is never named. Its first words are what its writer will
    /// recognise it by, and a naming step before a blank page is a question
    /// asked before there is anything to answer it with.
    #[must_use]
    pub fn title(&self) -> String {
        title_of(self.paragraphs.first().map_or("", String::as_str))
    }

    /// The whole draft as it is copied to a computer: paragraphs with a
    /// blank line between them, which every editor and every word processor
    /// reads as paragraphs.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = self
            .paragraphs
            .iter()
            .map(|paragraph| paragraph.trim_end())
            .filter(|paragraph| !paragraph.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if !text.is_empty() {
            text.push('\n');
        }
        text
    }

    /// Adds one character to the paragraph being written.
    pub fn type_character(&mut self, character: char) -> Edit {
        if character.is_control() {
            return Edit::Nothing;
        }
        // A paragraph cannot open with a space: it would be an indent the
        // writer did not ask for, drawn as nothing and saved as something.
        if character.is_whitespace() && self.last().is_empty() {
            return Edit::Nothing;
        }
        let over = self.last().len() + character.len_utf8() > MAX_PARAGRAPH_BYTES;
        if over {
            // Broken at the word boundary nearest the limit, so the word
            // being typed moves down whole.
            let word = match self.last().rfind(char::is_whitespace) {
                Some(space) if !character.is_whitespace() => {
                    let word = self.last()[space..].trim_start().to_owned();
                    self.last_mut().truncate(space);
                    word
                }
                _ => String::new(),
            };
            self.finish_paragraph();
            self.last_mut().push_str(&word);
            if character.is_whitespace() {
                return Edit::Paragraph;
            }
        }
        if !character.is_whitespace() && self.at_word_start() {
            self.word_count += 1;
        }
        self.last_mut().push(character);
        if over {
            Edit::Paragraph
        } else {
            Edit::Typed
        }
    }

    /// Ends the paragraph being written and starts the next.
    ///
    /// Enter on an empty paragraph does nothing. Paragraphs are set apart by
    /// the page, so a second Enter has no blank line to add, and letting it
    /// add an empty paragraph would save a hole in the draft.
    pub fn new_paragraph(&mut self) -> Edit {
        if self.last().trim().is_empty() {
            return Edit::Nothing;
        }
        self.finish_paragraph();
        Edit::Paragraph
    }

    /// Takes back the last character, or the paragraph break before an empty
    /// paragraph.
    pub fn erase(&mut self) -> Edit {
        if let Some(character) = self.last_mut().pop() {
            if !character.is_whitespace() && self.at_word_start() {
                self.word_count -= 1;
            }
            return Edit::Typed;
        }
        self.reopen_previous()
    }

    /// Takes back the last word, with the spaces after it.
    pub fn erase_word(&mut self) -> Edit {
        if self.last().is_empty() {
            return self.reopen_previous();
        }
        let kept = self.last().trim_end();
        let removed_word = !kept.is_empty();
        let kept = kept.rfind(char::is_whitespace).map_or(0, |space| {
            space + kept[space..].chars().next().map_or(1, char::len_utf8)
        });
        self.last_mut().truncate(kept);
        self.word_count -= usize::from(removed_word);
        Edit::Typed
    }

    fn at_word_start(&self) -> bool {
        self.last().is_empty() || self.last().ends_with(char::is_whitespace)
    }

    fn last(&self) -> &str {
        self.paragraphs.last().map_or("", String::as_str)
    }

    fn last_mut(&mut self) -> &mut String {
        if self.paragraphs.is_empty() {
            self.paragraphs.push(String::new());
        }
        let last = self.paragraphs.len() - 1;
        &mut self.paragraphs[last]
    }

    fn finish_paragraph(&mut self) {
        let finished = self.last().trim_end().len();
        self.last_mut().truncate(finished);
        self.paragraphs.push(String::new());
        // The piece is closed here, at the end of a paragraph, once it has
        // grown past its size. The new paragraph opens the next piece.
        let start = self.pieces.last().copied().unwrap_or(0);
        let last = self.paragraphs.len() - 1;
        let size = self.paragraphs[start..last]
            .iter()
            .map(|paragraph| paragraph.len() + 1)
            .sum::<usize>();
        if size >= PIECE_BYTES {
            self.pieces.push(last);
        }
    }

    /// Removes the empty paragraph being written and goes back to the end of
    /// the one before it.
    fn reopen_previous(&mut self) -> Edit {
        if self.paragraphs.len() < 2 {
            return Edit::Nothing;
        }
        self.paragraphs.pop();
        // A piece that began with the paragraph just removed has nothing
        // left in it.
        if self.pieces.len() > 1 && self.pieces.last() == Some(&self.paragraphs.len()) {
            self.pieces.pop();
        }
        Edit::Paragraph
    }
}

/// How many words `text` holds, counted the way a writer counts them: runs
/// of anything between spaces.
#[must_use]
pub fn words_in(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The longest title, in characters.
const TITLE_CHARACTERS: usize = 60;

/// The name a draft goes by, from its first line.
#[must_use]
pub fn title_of(first_line: &str) -> String {
    let line = first_line.trim();
    if line.is_empty() {
        return "Untitled".to_owned();
    }
    if line.chars().count() <= TITLE_CHARACTERS {
        return line.to_owned();
    }
    // Cut at a word, so a title never ends in half of one.
    let cut = line
        .char_indices()
        .nth(TITLE_CHARACTERS)
        .map_or(line.len(), |(index, _)| index);
    let whole = line[..cut]
        .rfind(char::is_whitespace)
        .filter(|space| *space > cut / 2)
        .unwrap_or(cut);
    format!("{}…", line[..whole].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Manuscript {
        let mut draft = Manuscript::default();
        type_into(&mut draft, text);
        draft
    }

    fn type_into(draft: &mut Manuscript, text: &str) {
        for character in text.chars() {
            if character == '\n' {
                draft.new_paragraph();
            } else {
                draft.type_character(character);
            }
        }
    }

    #[test]
    fn a_new_draft_is_one_empty_paragraph_with_no_words_and_no_name() {
        let draft = Manuscript::default();
        assert_eq!(draft.paragraphs(), [String::new()]);
        assert!(draft.is_blank());
        assert_eq!(draft.words(), 0);
        assert_eq!(draft.title(), "Untitled");
        assert_eq!(draft.text(), "");
        assert_eq!(draft.pieces(), 1);
    }

    #[test]
    fn typing_and_enter_build_paragraphs_and_the_count_keeps_up() {
        let draft = typed("The harbour was awake.\nNobody looked up");
        assert_eq!(
            draft.paragraphs(),
            ["The harbour was awake.", "Nobody looked up"]
        );
        assert_eq!(draft.words(), 7);
        assert_eq!(draft.title(), "The harbour was awake.");
        assert_eq!(draft.text(), "The harbour was awake.\n\nNobody looked up\n");
    }

    #[test]
    fn enter_on_an_empty_paragraph_and_a_leading_space_add_nothing() {
        let mut draft = typed("One.");
        assert_eq!(draft.new_paragraph(), Edit::Paragraph);
        assert_eq!(draft.new_paragraph(), Edit::Nothing);
        assert_eq!(draft.type_character(' '), Edit::Nothing);
        assert_eq!(draft.type_character('\u{7}'), Edit::Nothing);
        assert_eq!(draft.paragraphs(), ["One.", ""]);
    }

    #[test]
    fn a_finished_paragraph_keeps_no_spaces_at_its_end() {
        let draft = typed("One.   \nTwo");
        assert_eq!(draft.paragraphs(), ["One.", "Two"]);
    }

    #[test]
    fn erasing_goes_back_through_the_paragraph_break_into_the_one_before() {
        let mut draft = typed("One.\nTw");
        assert_eq!(draft.erase(), Edit::Typed);
        assert_eq!(draft.erase(), Edit::Typed);
        assert_eq!(draft.words(), 1);
        assert_eq!(draft.erase(), Edit::Paragraph);
        assert_eq!(draft.paragraphs(), ["One."]);
        assert_eq!(draft.words(), 1);
        assert_eq!(draft.erase(), Edit::Typed);
        assert_eq!(draft.paragraphs(), ["One"]);
        for _ in 0..3 {
            draft.erase();
        }
        assert_eq!(draft.erase(), Edit::Nothing);
        assert_eq!(draft, Manuscript::default());
    }

    #[test]
    fn erasing_a_word_takes_the_word_and_the_spaces_after_it() {
        let mut draft = typed("grey and then pearl  ");
        assert_eq!(draft.erase_word(), Edit::Typed);
        assert_eq!(draft.paragraphs(), ["grey and then "]);
        draft.erase_word();
        draft.erase_word();
        assert_eq!(draft.paragraphs(), ["grey "]);
        draft.erase_word();
        assert_eq!(draft.paragraphs(), [""]);
        assert_eq!(draft.erase_word(), Edit::Nothing);

        let mut accented = typed("café señor");
        accented.erase_word();
        assert_eq!(accented.paragraphs(), ["café "]);
        assert_eq!(accented.words(), 1);
        type_into(&mut accented, "élève\u{2003}été  ");
        assert_eq!(accented.words(), 3);
        accented.erase_word();
        assert_eq!(accented.words(), 2);
        assert_eq!(accented.words(), words_in(accented.last()));

        let mut second = typed("One.\n");
        assert_eq!(second.erase_word(), Edit::Paragraph);
        assert_eq!(second.paragraphs(), ["One."]);
    }

    #[test]
    fn a_long_first_line_is_named_by_its_opening_words() {
        let draft = typed(
            "The harbour was already awake when she came down the hill, the first boats nosing out",
        );
        let title = draft.title();
        assert_eq!(
            title,
            "The harbour was already awake when she came down the hill,…"
        );
        assert!(title.chars().count() <= TITLE_CHARACTERS + 1);
        assert_eq!(title_of("   "), "Untitled");
        assert_eq!(
            title_of(&"x".repeat(80)).chars().count(),
            TITLE_CHARACTERS + 1
        );
    }

    #[test]
    fn a_draft_is_saved_in_pieces_that_close_at_the_end_of_a_paragraph() {
        let mut draft = Manuscript::default();
        let sentence = "The light came up over the water, grey and then pearl. ";
        let paragraph = sentence.repeat(40);
        let paragraphs = PIECE_BYTES / paragraph.len() + 2;
        for _ in 0..paragraphs {
            type_into(&mut draft, &paragraph);
            draft.new_paragraph();
        }
        type_into(&mut draft, "The end");
        assert_eq!(draft.pieces(), 2);
        let first = draft.piece(0).expect("the closed piece");
        let second = draft.piece(1).expect("the piece being written");
        assert!(first.len() >= PIECE_BYTES);
        assert!(first.len() < PIECE_BYTES + paragraph.len() + 1);
        assert!(second.ends_with("The end\n"));
        assert_eq!(draft.piece(2), None);

        // The pieces put back together are the draft, word for word.
        let restored = Manuscript::from_pieces(&[first, second]);
        assert_eq!(restored, draft);
        assert_eq!(restored.words(), draft.words());
    }

    #[test]
    fn erasing_back_past_the_start_of_a_piece_closes_that_piece() {
        let mut draft = Manuscript::default();
        let paragraph = "word ".repeat(PIECE_BYTES / 5 + 1);
        type_into(&mut draft, &paragraph);
        draft.new_paragraph();
        assert_eq!(draft.pieces(), 2);
        assert_eq!(draft.piece(1).as_deref(), Some("\n"));
        assert_eq!(draft.erase(), Edit::Paragraph);
        assert_eq!(draft.pieces(), 1);
        assert_eq!(draft.paragraphs().len(), 1);
    }

    #[test]
    fn a_paragraph_past_its_limit_carries_the_word_being_typed_into_the_next() {
        let mut draft = Manuscript::default();
        type_into(&mut draft, &"word ".repeat(MAX_PARAGRAPH_BYTES / 5 - 1));
        type_into(&mut draft, "lastword");
        assert_eq!(draft.paragraphs().len(), 2);
        assert!(draft.paragraphs()[0].len() <= MAX_PARAGRAPH_BYTES);
        assert!(draft.paragraphs()[0].ends_with("word"));
        assert_eq!(draft.paragraphs()[1], "lastword");
        assert_eq!(draft.words(), MAX_PARAGRAPH_BYTES / 5);
    }

    #[test]
    fn a_draft_saved_with_an_open_empty_paragraph_comes_back_with_it() {
        let draft = typed("One.\n");
        let restored = Manuscript::from_pieces(&[draft.piece(0).expect("one piece")]);
        assert_eq!(restored, draft);
        assert_eq!(restored.paragraphs(), ["One.", ""]);
        assert_eq!(Manuscript::from_pieces(&[]), Manuscript::default());
    }
}

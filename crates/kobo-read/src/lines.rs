//! How the lines of a book's prose end: as the book set them, flush at both
//! edges, or flush at the start only.
//!
//! A book's stylesheet says whether its paragraphs are justified, and most
//! say so, but a reader who finds justified text in a narrow column harder
//! going, or who prefers it in a book that left it ragged, is the one
//! holding the device. The choice is the reader's for every book at once,
//! the way the light is, rather than something to be made again in each.
//!
//! Prose is also set with its lines chosen together rather than filled one
//! at a time, and in supported languages, justified lines break long words with
//! a hyphen where that keeps the spacing even.

use crate::{action, Outcome, Reader};
use kobo_sdk::ScreenBuilder;
use kobo_ui::{DisplayMetrics, Hyphenation, ParagraphAlignment, ParagraphPresentation, Wrapping};

/// How the lines of prose end. See the module documentation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LineEnds {
    /// Justified where the book asks for it, ragged where it does not.
    #[default]
    AsPublished,
    /// Every paragraph of prose flush at both edges.
    Justified,
    /// Every paragraph of prose flush at the start edge only.
    Ragged,
}

impl LineEnds {
    /// The number this is kept as.
    #[must_use]
    pub const fn wire_value(self) -> u32 {
        match self {
            Self::AsPublished => 0,
            Self::Justified => 1,
            Self::Ragged => 2,
        }
    }

    /// The choice a kept number names, and the book's own for anything else.
    #[must_use]
    pub const fn from_wire(value: u32) -> Self {
        match value {
            1 => Self::Justified,
            2 => Self::Ragged,
            _ => Self::AsPublished,
        }
    }

    const ALL: [(Self, &'static str, &'static str); 3] = [
        (Self::AsPublished, action::LINES_PUBLISHED, "As published"),
        (Self::Justified, action::LINES_JUSTIFIED, "Justify"),
        (Self::Ragged, action::LINES_RAGGED, "Left"),
    ];
}

/// The patterns that fit a book's language tag, if there are any.
///
/// Patterns for one language break another's words in the wrong places, so a
/// book that names no language, or one there are no patterns for, is not
/// hyphenated at all. English written in the Commonwealth follows British
/// usage, which breaks words by how they were formed rather than how they
/// are said.
#[must_use]
pub fn hyphenation_for(language: Option<&str>) -> Option<Hyphenation> {
    let tag = language?.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = tag.split('-');
    if parts.next()? != "en" {
        return Hyphenation::of_language(&tag);
    }
    Some(match parts.next() {
        Some("gb" | "uk" | "au" | "nz" | "ie" | "za" | "in") => Hyphenation::BritishEnglish,
        _ => Hyphenation::UsEnglish,
    })
}

impl Reader {
    /// The reader's choice of line ends, for whatever keeps it between books.
    #[must_use]
    pub const fn line_ends(&self) -> LineEnds {
        self.line_ends
    }

    /// Sets the line ends every book is drawn with. Nothing is paginated
    /// again: a page holds as many lines whichever way they end.
    pub const fn set_line_ends(&mut self, ends: LineEnds) {
        self.line_ends = ends;
    }

    /// Answers one of the choices in the type panel.
    pub(crate) fn line_action(&mut self, name: &str, _panel: &DisplayMetrics) -> Outcome {
        let Some(&(ends, _, _)) = LineEnds::ALL.iter().find(|(_, own, _)| *own == name) else {
            return Outcome::Elsewhere;
        };
        if ends == self.line_ends {
            return Outcome::Repaint;
        }
        self.line_ends = ends;
        Outcome::Save
    }

    /// The three choices, the one in force marked, for the type panel.
    pub(crate) fn line_choices(&self, panel: ScreenBuilder) -> ScreenBuilder {
        panel.chips(
            LineEnds::ALL
                .iter()
                .map(|&(ends, name, label)| (name, label, ends == self.line_ends)),
        )
    }

    /// How a paragraph of prose is set, given how it was published.
    ///
    /// Only paragraphs set to either edge are touched. A centred or
    /// end-aligned paragraph is an epigraph, a signature or a dedication, and
    /// a listing in the fixed-advance face is aligned by its own spaces;
    /// justifying any of them would undo what the book meant by them.
    pub(crate) fn typeset(&self, published: ParagraphPresentation) -> ParagraphPresentation {
        if published.monospaced
            || !matches!(
                published.alignment,
                ParagraphAlignment::Start | ParagraphAlignment::Justify
            )
        {
            return published;
        }
        let alignment = match self.line_ends {
            LineEnds::AsPublished => published.alignment,
            LineEnds::Justified => ParagraphAlignment::Justify,
            LineEnds::Ragged => ParagraphAlignment::Start,
        };
        let wrapping = match (alignment, self.hyphenation) {
            (ParagraphAlignment::Justify, Some(language)) => Wrapping::Hyphenated(language),
            _ => Wrapping::WholeParagraph,
        };
        ParagraphPresentation {
            alignment,
            wrapping,
            ..published
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Memory;
    use kobo_doc::{Block, Document};
    use kobo_ui::CLARA_BW_METRICS;

    fn book(language: Option<&str>) -> Reader {
        let document = Document {
            language: language.map(str::to_owned),
            blocks: vec![Block::Paragraph("The heron stood in the shallows.".into())],
            ..Document::default()
        };
        Reader::open(document, Memory::default(), &CLARA_BW_METRICS)
    }

    fn set(alignment: ParagraphAlignment) -> ParagraphPresentation {
        ParagraphPresentation {
            alignment,
            ..ParagraphPresentation::default()
        }
    }

    #[test]
    fn books_are_hyphenated_by_the_spelling_their_tag_names() {
        assert_eq!(hyphenation_for(Some("en")), Some(Hyphenation::UsEnglish));
        assert_eq!(hyphenation_for(Some("en-US")), Some(Hyphenation::UsEnglish));
        assert_eq!(
            hyphenation_for(Some(" en_GB ")),
            Some(Hyphenation::BritishEnglish)
        );
        assert_eq!(
            hyphenation_for(Some("en-AU")),
            Some(Hyphenation::BritishEnglish)
        );
        assert_eq!(hyphenation_for(Some("fr")), Some(Hyphenation::French));
        assert_eq!(hyphenation_for(Some("eng")), None);
        assert_eq!(hyphenation_for(None), None);
    }

    #[test]
    fn as_published_keeps_the_books_alignment_and_hyphenates_only_its_justified_paragraphs() {
        let reader = book(Some("en-GB"));
        let justified = reader.typeset(set(ParagraphAlignment::Justify));
        assert_eq!(justified.alignment, ParagraphAlignment::Justify);
        assert_eq!(
            justified.wrapping,
            Wrapping::Hyphenated(Hyphenation::BritishEnglish)
        );
        let ragged = reader.typeset(set(ParagraphAlignment::Start));
        assert_eq!(ragged.alignment, ParagraphAlignment::Start);
        assert_eq!(ragged.wrapping, Wrapping::WholeParagraph);
    }

    #[test]
    fn choosing_justify_or_left_sets_every_paragraph_of_prose_that_way_and_nothing_else() {
        let mut reader = book(Some("en"));
        assert_eq!(
            reader.line_action(action::LINES_JUSTIFIED, &CLARA_BW_METRICS),
            Outcome::Save
        );
        let start = reader.typeset(set(ParagraphAlignment::Start));
        assert_eq!(start.alignment, ParagraphAlignment::Justify);
        assert_eq!(start.wrapping, Wrapping::Hyphenated(Hyphenation::UsEnglish));
        let centred = set(ParagraphAlignment::Center);
        assert_eq!(reader.typeset(centred), centred);

        reader.line_action(action::LINES_RAGGED, &CLARA_BW_METRICS);
        let justified = reader.typeset(set(ParagraphAlignment::Justify));
        assert_eq!(justified.alignment, ParagraphAlignment::Start);
        assert_eq!(justified.wrapping, Wrapping::WholeParagraph);
        assert_eq!(reader.line_ends(), LineEnds::Ragged);
    }

    #[test]
    fn a_book_in_a_language_without_patterns_is_justified_without_hyphens() {
        let mut reader = book(Some("de"));
        reader.set_line_ends(LineEnds::Justified);
        assert_eq!(
            reader.typeset(set(ParagraphAlignment::Start)).wrapping,
            Wrapping::WholeParagraph
        );
    }

    #[test]
    fn choosing_the_line_ends_already_in_force_changes_nothing_to_keep() {
        let mut reader = book(None);
        assert_eq!(
            reader.line_action(action::LINES_PUBLISHED, &CLARA_BW_METRICS),
            Outcome::Repaint
        );
    }

    #[test]
    fn a_kept_choice_reads_back_as_itself_and_anything_else_as_the_books_own() {
        for ends in [LineEnds::AsPublished, LineEnds::Justified, LineEnds::Ragged] {
            assert_eq!(LineEnds::from_wire(ends.wire_value()), ends);
        }
        assert_eq!(LineEnds::from_wire(9), LineEnds::AsPublished);
    }
}

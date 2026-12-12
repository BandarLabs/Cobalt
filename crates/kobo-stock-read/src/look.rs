//! The stock reader's type settings beside the size: the face, the space
//! between lines, the page's margins and how its lines are aligned.
//!
//! The reader's for every book, so an application keeps them as the number
//! [`Look::bits`] gives and hands them to each book opened.

use kobo_sdk::ScreenBuilder;
use kobo_ui::{Glyph, PageTurns, ParagraphAlignment, ParagraphPresentation};

/// One per face, suffixed with its place in [`Font::ALL`].
pub const FONT: &str = "reader-look-font-";
/// Lines closer together, by a step.
pub const CLOSER: &str = "reader-look-closer";
/// Lines further apart, by a step.
pub const APART: &str = "reader-look-apart";
/// Narrower margins, by a step.
pub const NARROWER: &str = "reader-look-narrower";
/// Wider margins, by a step.
pub const WIDER: &str = "reader-look-wider";
/// One per alignment, suffixed with its place in [`Align::ALL`].
pub const ALIGN: &str = "reader-look-align-";

/// The space between lines at each step, as a share of the book's own.
pub const SPACING: [u16; 5] = [100, 115, 130, 150, 175];

/// The face the book is set in.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Font {
    /// Literata, the reader's own serif.
    #[default]
    Serif,
    /// Atkinson Hyperlegible, the interface's sans.
    Sans,
    /// The face the book carries, when it carries one.
    Book,
}

impl Font {
    pub const ALL: [Self; 3] = [Self::Serif, Self::Sans, Self::Book];

    const fn label(self) -> &'static str {
        match self {
            Self::Serif => "Literata",
            Self::Sans => "Sans",
            Self::Book => "Publisher",
        }
    }
}

/// How a paragraph of prose is aligned.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Align {
    /// As the book's stylesheet sets it.
    #[default]
    Book,
    /// Flush to the left, ragged on the right.
    Left,
    /// Spread to both edges.
    Justify,
}

impl Align {
    pub const ALL: [Self; 3] = [Self::Book, Self::Left, Self::Justify];

    const fn label(self) -> &'static str {
        match self {
            Self::Book => "Publisher",
            Self::Left => "Left",
            Self::Justify => "Justified",
        }
    }
}

/// The type settings, kept as one number.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Look {
    pub font: Font,
    /// A step of [`SPACING`].
    pub spacing: u8,
    /// A step of [`kobo_ui::DisplayMetrics::page_inset`].
    pub margins: u8,
    pub align: Align,
}

impl Look {
    /// As one number: the face in bits 0 and 1, the spacing bits 2 to 4,
    /// the margins bits 5 and 6, and the alignment bits 7 and 8.
    #[must_use]
    pub fn bits(self) -> u16 {
        let place = |found: Option<usize>| u16::try_from(found.unwrap_or(0)).unwrap_or(0);
        place(Font::ALL.iter().position(|one| *one == self.font))
            | (u16::from(self.spacing.min(most_spacing())) << 2)
            | (u16::from(self.margins.min(PageTurns::MOST_INSET)) << 5)
            | (place(Align::ALL.iter().position(|one| *one == self.align)) << 7)
    }

    #[must_use]
    pub fn from_bits(bits: u16) -> Self {
        let small = |shift: u16, mask: u16| u8::try_from((bits >> shift) & mask).unwrap_or(0);
        Self {
            font: Font::ALL
                .get(usize::from(small(0, 3)))
                .copied()
                .unwrap_or_default(),
            spacing: small(2, 7).min(most_spacing()),
            margins: small(5, 3).min(PageTurns::MOST_INSET),
            align: Align::ALL
                .get(usize::from(small(7, 3)))
                .copied()
                .unwrap_or_default(),
        }
    }

    /// The line spacing the book asked for, `percent` of the face's own,
    /// opened up by the reader's step.
    #[must_use]
    pub fn line_percent(self, percent: u16) -> u16 {
        let step = SPACING[usize::from(self.spacing.min(most_spacing()))];
        u16::try_from(u32::from(percent) * u32::from(step) / 100)
            .unwrap_or(u16::MAX)
            .min(250)
    }

    /// A paragraph of prose aligned the way the reader asked. Only one the
    /// book set flush or justified changes: a centred line is a centred
    /// line whatever the reader prefers.
    #[must_use]
    pub fn aligned(self, mut presentation: ParagraphPresentation) -> ParagraphPresentation {
        if matches!(
            presentation.alignment,
            ParagraphAlignment::Start | ParagraphAlignment::Justify
        ) {
            match self.align {
                Align::Book => {}
                Align::Left => presentation.alignment = ParagraphAlignment::Start,
                Align::Justify => presentation.alignment = ParagraphAlignment::Justify,
            }
        }
        presentation
    }
}

fn most_spacing() -> u8 {
    u8::try_from(SPACING.len() - 1).unwrap_or(0)
}

/// Every action name the panel can send, for an application resolving one.
#[must_use]
pub fn names() -> Vec<String> {
    let mut names: Vec<String> = [CLOSER, APART, NARROWER, WIDER]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    names.extend((0..Font::ALL.len()).map(|index| format!("{FONT}{index}")));
    names.extend((0..Align::ALL.len()).map(|index| format!("{ALIGN}{index}")));
    names
}

/// The settings after the action `name`, or `None` when it is not one of
/// the panel's.
#[must_use]
pub fn apply(look: Look, name: &str) -> Option<Look> {
    let mut look = look;
    match name {
        CLOSER => look.spacing = look.spacing.saturating_sub(1),
        APART => look.spacing = (look.spacing + 1).min(most_spacing()),
        NARROWER => look.margins = look.margins.saturating_sub(1),
        WIDER => look.margins = (look.margins + 1).min(PageTurns::MOST_INSET),
        _ => {
            if let Some(index) = name.strip_prefix(FONT) {
                look.font = *Font::ALL.get(index.parse::<usize>().ok()?)?;
            } else {
                let index = name.strip_prefix(ALIGN)?.parse::<usize>().ok()?;
                look.align = *Align::ALL.get(index)?;
            }
        }
    }
    Some(look)
}

/// The panel's rows under the size: the face, offering the book's own only
/// when `book_font`, the spacing, the margins and the alignment.
#[must_use]
pub fn rows(panel: ScreenBuilder, look: Look, book_font: bool) -> ScreenBuilder {
    let fonts: Vec<(String, &str)> = Font::ALL
        .iter()
        .enumerate()
        .filter(|(_, font)| book_font || **font != Font::Book)
        .map(|(index, font)| (format!("{FONT}{index}"), font.label()))
        .collect();
    let font = fonts
        .iter()
        .position(|(name, _)| {
            *name
                == format!(
                    "{FONT}{}",
                    Font::ALL
                        .iter()
                        .position(|one| *one == look.font)
                        .unwrap_or(0)
                )
        })
        .unwrap_or(0);
    let spacing = SPACING[usize::from(look.spacing.min(most_spacing()))];
    panel
        .segmented(font, fonts)
        .stepper(
            format!("Line spacing {}.{:02}", spacing / 100, spacing % 100),
            CLOSER,
            Glyph::Minus,
            APART,
            Glyph::Plus,
        )
        .stepper_ends(look.spacing > 0, look.spacing < most_spacing())
        .stepper(
            [
                "Margins: none",
                "Margins: small",
                "Margins: medium",
                "Margins: large",
            ][usize::from(look.margins.min(PageTurns::MOST_INSET))],
            NARROWER,
            Glyph::Minus,
            WIDER,
            Glyph::Plus,
        )
        .stepper_ends(look.margins > 0, look.margins < PageTurns::MOST_INSET)
        .segmented(
            Align::ALL
                .iter()
                .position(|one| *one == look.align)
                .unwrap_or(0),
            Align::ALL
                .iter()
                .enumerate()
                .map(|(index, align)| (format!("{ALIGN}{index}"), align.label())),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_survives_its_number_and_each_action_changes_one() {
        let mut look = Look::default();
        for name in [
            APART,
            APART,
            WIDER,
            &format!("{FONT}1"),
            &format!("{ALIGN}2"),
        ] {
            look = apply(look, name).expect("one of the panel's");
        }
        assert_eq!(
            look,
            Look {
                font: Font::Sans,
                spacing: 2,
                margins: 1,
                align: Align::Justify,
            }
        );
        assert_eq!(Look::from_bits(look.bits()), look);
        assert_eq!(apply(look, CLOSER).map(|l| l.spacing), Some(1));
        assert_eq!(apply(look, "reader-forward"), None);
        assert_eq!(apply(look, &format!("{FONT}9")), None);
        for name in names() {
            assert!(apply(look, &name).is_some(), "{name} is not answered");
        }
        let most = Look {
            spacing: 4,
            margins: PageTurns::MOST_INSET,
            ..Look::default()
        };
        assert_eq!(apply(most, APART), Some(most));
        assert_eq!(apply(most, WIDER), Some(most));
        assert_eq!(most.line_percent(100), 175);
        assert_eq!(
            most.line_percent(200),
            250,
            "never past what the wire takes"
        );
    }

    #[test]
    fn only_flush_and_justified_prose_takes_the_readers_alignment() {
        let justify = Look {
            align: Align::Justify,
            ..Look::default()
        };
        let flush = ParagraphPresentation::PLAIN;
        let centred = ParagraphPresentation {
            alignment: ParagraphAlignment::Center,
            ..flush
        };
        assert_eq!(
            justify.aligned(flush).alignment,
            ParagraphAlignment::Justify
        );
        assert_eq!(
            justify.aligned(centred).alignment,
            ParagraphAlignment::Center
        );
        assert_eq!(
            Look::default().aligned(flush).alignment,
            ParagraphAlignment::Start
        );
    }
}

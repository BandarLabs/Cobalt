//! A song on the stand: laying it out, drawing its pages, and the steppers
//! that change its key, its capo and its size.

use crate::library::{Entry, SongLeft};
use crate::screens::{MENU, NEXT, PREVIOUS};
use crate::setting::{self, Kind, Page, Piece, Room, Row, Typeface, LEADING};
use crate::song::Song;
use crate::MusicStand;
use kobo_sdk::{
    BannerLevel, Chrome, Context, DisplayMetrics, Glyph, InlineFormula, ParagraphPresentation,
    PictureHandle, RichTextSpan, ScreenBuilder, ShelfDownload, TextPresentation, TextScale,
};
use kobo_ui::{Face, FontSize};

/// A white picture one pixel in size.
///
/// The layout engine draws a picture inside a paragraph at a width given in
/// pixels, which is the only exact space there is: spaces and margins come in
/// ems. Every gap in a song is this picture at the width the gap needs.
pub const SPACER: PictureHandle = PictureHandle(2);

pub const KEY_DOWN: &str = "key-down";
pub const KEY_UP: &str = "key-up";
pub const CAPO_DOWN: &str = "capo-down";
pub const CAPO_UP: &str = "capo-up";
pub const SMALLER: &str = "size-smaller";
pub const LARGER: &str = "size-larger";
pub const ONE_PAGE: &str = "one-page";

/// The open song.
#[derive(Debug, Default)]
pub struct Sheet {
    pub id: u32,
    pub load: Option<ShelfDownload>,
    pub song: Option<Song>,
    /// Why the words are not here, when they could not be read.
    pub failed: Option<&'static str>,
    pub pages: Vec<Page>,
    pub page: usize,
    /// The largest size at which the song is one page, worked out when the
    /// panel opens because it means setting the song several times over.
    pub fits_at: Option<TextScale>,
}

/// What a song is drawn with.
struct Look<'a> {
    entry: &'a Entry,
    song: &'a Song,
    left: SongLeft,
    metrics: DisplayMetrics,
}

impl Look<'_> {
    fn scale(&self) -> TextScale {
        self.left.size.unwrap_or(self.metrics.text_scale)
    }

    fn capo(&self) -> i32 {
        self.left.capo.unwrap_or(self.song.capo)
    }

    /// The page before anything is on it.
    fn blank(&self) -> ScreenBuilder {
        ScreenBuilder::new("song")
            .reading(true)
            .text_scale(self.scale())
            .top_bar(kobo_sdk::drawable(&self.entry.title))
            .page_turns(PREVIOUS, NEXT)
            .reading_menu(MENU)
    }

    /// How much of the page a screen has used, laid out as it will be drawn:
    /// at the margins of a page with a menu, and with no bar at the top.
    fn used(&self, screen: ScreenBuilder) -> i32 {
        screen
            .build()
            .with_auto_hidden_top_bar(true)
            .layout_with(&self.metrics, &Chrome::default())
            .content_used()
    }

    /// What to set the instrument to before starting.
    fn facts(&self) -> String {
        let mut facts = Vec::new();
        if let Some(key) = self.song.sounding_key(self.left.transpose) {
            facts.push(format!("Key {}", key.name()));
        } else if self.left.transpose != 0 {
            facts.push(moved_by(self.left.transpose));
        }
        if self.capo() > 0 {
            facts.push(format!("Capo {}", self.capo()));
        }
        if !self.song.time.is_empty() {
            facts.push(self.song.time.clone());
        }
        if !self.song.tempo.is_empty() {
            facts.push(format!("Tempo {}", self.song.tempo));
        }
        kobo_sdk::drawable(&facts.join(" \u{b7} ")).into_owned()
    }

    fn headed(&self) -> ScreenBuilder {
        let mut screen = self
            .blank()
            .heading_at_level(2, kobo_sdk::drawable(&self.entry.title));
        if !self.song.subtitle.is_empty() {
            screen = screen.text(kobo_ui::drawable_in(&self.song.subtitle, Face::Reading));
        }
        if !self.entry.artist.is_empty() {
            screen = screen.secondary(kobo_sdk::drawable(&self.entry.artist));
        }
        let facts = self.facts();
        if !facts.is_empty() {
            screen = screen.secondary(facts);
        }
        screen
    }

    fn room(&self) -> Room {
        let header = self.used(self.headed());
        self.with_type(|| {
            let area = self.metrics.book_page_area(false);
            let natural = FontSize::Body.line_height_in(Face::Reading).max(1);
            // Ten letters measured together, so that a fraction of a pixel in
            // the width of one does not become a lost column.
            let ten = kobo_ui::measure_text_in("0000000000", FontSize::Body, Face::Mono)
                .0
                .max(10);
            Room {
                // Two pixels in hand, so that a rounding in the typeface can
                // never be the reason a line breaks a second time.
                width: area.width - 2,
                height: area.height,
                header: header + area.gap,
                foot: self.metrics.page_position_band(),
                gap: area.gap,
                line: (natural * i32::from(LEADING) / 100).max(1),
                natural,
                columns: usize::try_from((area.width - 2) * 10 / ten).unwrap_or(1),
            }
        })
    }

    /// Runs `body` with text measured at the sizes this screen is drawn at.
    fn with_type<T>(&self, body: impl FnOnce() -> T) -> T {
        kobo_ui::with_text_scale(self.metrics.text_scale, || {
            kobo_ui::with_reading_scale(self.scale(), body)
        })
    }

    /// Whether a line of small type goes under what is on a page. The line may
    /// break in two at the larger sizes, and a line of body type is taller
    /// than the one it is set in.
    fn has_room_under(&self, screen: &ScreenBuilder, numbered: bool) -> bool {
        let room = self.room();
        let foot = if numbered { room.foot } else { 0 };
        let line =
            kobo_ui::with_text_scale(self.metrics.text_scale, || FontSize::Body.line_height());
        self.used(screen.clone()) + 2 * line + 2 * room.gap <= room.height - foot
    }

    /// The page of the song that is open, with nothing said under it.
    fn page(&self, sheet: &Sheet) -> ScreenBuilder {
        let mut screen = if sheet.page == 0 {
            self.headed()
        } else {
            self.blank()
        };
        if let Some(page) = sheet.pages.get(sheet.page) {
            for (row, before) in &page.rows {
                screen = draw_row(screen, row, *before);
            }
        }
        screen
    }

    fn pages(&self) -> Vec<Page> {
        let shift = self.song.shapes(self.left.transpose, self.capo());
        let room = self.room();
        self.with_type(|| setting::pages(self.song, shift, &room, &Typeface))
    }
}

/// `Up 2 semitones`, for a song whose file names no key.
fn moved_by(semitones: i32) -> String {
    let direction = if semitones < 0 { "Down" } else { "Up" };
    let count = semitones.abs();
    let plural = if count == 1 { "" } else { "s" };
    format!("{direction} {count} semitone{plural}")
}

/// Writes a line of pieces, with a spacer wherever one does not start at the
/// pixel the one before it ended at.
fn write_line(
    pieces: &[Piece],
    text: &mut String,
    spans: &mut Vec<RichTextSpan>,
    gaps: &mut Vec<InlineFormula>,
) {
    let mut pen = 0;
    for piece in pieces {
        if let Ok(gap @ 1..) = u32::try_from(piece.x - pen) {
            let start = text.len();
            text.push(' ');
            gaps.push(InlineFormula {
                start,
                end: text.len(),
                handle: SPACER,
                source: (gap, 1),
            });
        }
        let start = text.len();
        text.push_str(&piece.text);
        if piece.chord {
            // Bold is drawn over the same widths as the regular weight, so it
            // tells chords from words without moving anything.
            spans.push(RichTextSpan {
                start,
                end: text.len(),
                presentation: TextPresentation {
                    strong: true,
                    ..TextPresentation::default()
                },
            });
        }
        pen = piece.x + piece.width;
    }
}

fn draw_row(screen: ScreenBuilder, row: &Row, before: u16) -> ScreenBuilder {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut gaps = Vec::new();
    write_line(&row.chords, &mut text, &mut spans, &mut gaps);
    if !row.chords.is_empty() && !row.words.is_empty() {
        text.push('\n');
    }
    write_line(&row.words, &mut text, &mut spans, &mut gaps);
    if matches!(row.kind, Kind::Label | Kind::Remark) {
        spans.push(RichTextSpan {
            start: 0,
            end: text.len(),
            presentation: TextPresentation {
                emphasis: true,
                ..TextPresentation::default()
            },
        });
    }
    let presentation = ParagraphPresentation {
        line_height_percent: LEADING,
        margin_before_em: before,
        monospaced: row.kind == Kind::Fixed,
        ..ParagraphPresentation::PLAIN
    };
    let screen = screen.rich_text(text, spans, presentation);
    if gaps.is_empty() {
        screen
    } else {
        screen.with_formulae(gaps)
    }
}

impl MusicStand {
    fn look(&self, metrics: DisplayMetrics) -> Option<Look<'_>> {
        let sheet = self.sheet.as_ref()?;
        Some(Look {
            entry: self.library.song(sheet.id)?,
            song: sheet.song.as_ref()?,
            left: self.place.song(sheet.id),
            metrics,
        })
    }

    /// Lays the open song out again, and finds the page the owner was on.
    pub fn set_pages(&mut self, context: &Context) {
        let Some((pages, line)) = self
            .look(context.metrics())
            .map(|look| (look.pages(), look.left.line))
        else {
            return;
        };
        if let Some(sheet) = &mut self.sheet {
            sheet.page = setting::page_of(&pages, line);
            sheet.pages = pages;
        }
    }

    /// The largest size at which the open song is one page, if there is one.
    pub fn one_page_size(&self, context: &Context) -> Option<TextScale> {
        let mut look = self.look(context.metrics())?;
        TextScale::STEPS.into_iter().rev().find(|size| {
            look.left.size = Some(*size);
            look.pages().len() == 1
        })
    }

    pub fn sheet_screen(&self, context: &Context, sheet: &Sheet) -> ScreenBuilder {
        let title = self
            .library
            .song(sheet.id)
            .map_or("Music Stand", |entry| entry.title.as_str());
        let title = kobo_sdk::drawable(title).into_owned();
        if let Some(why) = sheet.failed {
            return ScreenBuilder::new("song")
                .top_bar(title)
                .page_turns(PREVIOUS, NEXT)
                .reading_menu(MENU)
                .banner(BannerLevel::Error, why);
        }
        let Some(look) = self.look(context.metrics()) else {
            return ScreenBuilder::new("song")
                .top_bar(title)
                .activity("Opening the song", None);
        };
        let mut screen = look.page(sheet);
        let count = sheet.pages.len();
        if sheet.page + 1 >= count {
            // What a turn from here leads to, where there is room to say it:
            // the next piece, or that this was the last one.
            let next = self
                .beside(true)
                .and_then(|(piece, _)| self.library.title(&piece));
            let line = match (next, &self.said) {
                (Some(title), _) => {
                    let title: String = title.chars().take(40).collect();
                    Some(format!("Next: {title}"))
                }
                (None, Some((_, end))) => Some(end.clone()),
                (None, None) => None,
            };
            if let Some(line) = line.filter(|_| look.has_room_under(&screen, count > 1)) {
                screen = screen.secondary(kobo_sdk::drawable(&line));
            }
        }
        if count > 1 {
            screen = screen.page_position(
                u16::try_from(sheet.page + 1).unwrap_or(u16::MAX),
                u16::try_from(count).unwrap_or(u16::MAX),
            );
        }
        screen
    }

    /// Whether the end of the music can be said on the page that is showing.
    /// Where it cannot, a turn past the end draws nothing: a flash with the
    /// same page under it looks like a turn that lost the place.
    pub fn can_say_the_end(&self, context: &Context) -> bool {
        let (Some(look), Some(sheet)) = (self.look(context.metrics()), &self.sheet) else {
            return false;
        };
        look.has_room_under(&look.page(sheet), sheet.pages.len() > 1)
    }

    /// The controls of the open song: its key, its capo and its size.
    pub fn sheet_controls(&self, mut over: ScreenBuilder, context: &Context) -> ScreenBuilder {
        let (Some(look), Some(sheet)) = (self.look(context.metrics()), &self.sheet) else {
            return over;
        };
        let transpose = look.left.transpose;
        let capo = look.capo();
        if look.song.has_chords() {
            let sounds = look
                .song
                .sounding_key(transpose)
                .map(|key| format!("Key {}", key.name()));
            let label = match (sounds, transpose) {
                (Some(key), _) => key,
                (None, 0) => "Key as written".to_owned(),
                (None, _) => moved_by(transpose),
            };
            over = over
                .stepper(label, KEY_DOWN, Glyph::Minus, KEY_UP, Glyph::Plus)
                .stepper_ends(transpose > -11, transpose < 11);
            let label = if capo == 0 {
                "No capo".to_owned()
            } else {
                format!("Capo at fret {capo}")
            };
            over = over
                .stepper(label, CAPO_DOWN, Glyph::Minus, CAPO_UP, Glyph::Plus)
                .stepper_ends(capo > 0, capo < 11);
        }
        let size = look.scale();
        over = over
            .stepper(
                format!("Text size {}%", size.percent()),
                SMALLER,
                Glyph::Minus,
                LARGER,
                Glyph::Plus,
            )
            .stepper_ends(size.smaller().is_some(), size.larger().is_some());
        let unread = look.song.unread_chords();
        if !unread.is_empty() {
            let mut names = unread[..unread.len().min(4)].join(", ");
            if unread.len() > 4 {
                names.push_str(" and others");
            }
            let names = kobo_sdk::drawable(&names).into_owned();
            over = over.secondary(format!("Not read as chords, so not moved: {names}."));
        }
        if sheet.pages.len() > 1 && sheet.fits_at.is_some() {
            over = over.button(ONE_PAGE, "Fit on one page");
        }
        over
    }
}

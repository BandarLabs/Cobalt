//! Sets a page of a play.
//!
//! A play is never broken into pages all at once. Hamlet is some two hundred
//! pages at a comfortable size, and measuring them before the first is shown
//! would leave the owner in front of an empty panel, then again at every
//! change of size or part. A page is filled from the place it starts at, and
//! the page before is found by filling backwards from there, so each turn
//! costs one page of measuring and no more.

use crate::script::{tail, Kind, Piece, Script};
use kobo_sdk::{ParagraphPresentation, RichTextSpan, ScreenBuilder, TextPresentation};
use kobo_ui::{Chrome, DisplayMetrics, Face, FontSize, ProseArea};

/// The most of another speaker's words that is shown as a cue.
const CUE: usize = 140;

/// The fewest lines of a speech worth leaving at the foot of a page or
/// carrying to the head of the next.
const KEEP: usize = 2;

/// The page's own type, upright and unmarked.
fn plain() -> TextPresentation {
    TextPresentation::default()
}

/// What a page shows of the play.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum View {
    /// Every word, with the chosen part's speeches marked.
    #[default]
    Whole,
    /// The chosen part's speeches, each under the words it answers. Actors
    /// were once handed nothing but this.
    Mine,
}

/// Words as they are set: the marks for italic turned into runs, and the
/// speaker's name in front.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Words {
    pub text: String,
    pub spans: Vec<RichTextSpan>,
    pub shape: ParagraphPresentation,
    /// Where stretches of `text` came from in the play.
    origins: Vec<(usize, u32)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Item {
    Heading { level: u8, text: String },
    Words(Words),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    pub items: Vec<Item>,
    /// Where the next page starts. None on the last.
    pub next: Option<u32>,
}

impl Page {
    /// Puts the page on a screen.
    pub fn draw(&self, mut screen: ScreenBuilder) -> ScreenBuilder {
        for item in &self.items {
            screen = match item {
                Item::Heading { level, text } => screen.heading_at_level(*level, text),
                Item::Words(words) => {
                    screen.rich_text(words.text.as_str(), words.spans.clone(), words.shape)
                }
            };
        }
        screen
    }
}

impl Words {
    /// Appends a stretch of the play, setting `_words_` and `[directions]` in
    /// italic. The brackets stay, because they are what the edition prints
    /// round a direction, and the underscores do not.
    fn append(&mut self, source: &str, from: u32, look: TextPresentation) {
        // An underscore with no partner is one the writer typed.
        let marked = source.matches('_').count() % 2 == 0;
        let (mut leaning, mut bracketed) = (false, false);
        let mut run = self.text.len();
        let mut run_look = look;
        self.origin(from);
        for (offset, character) in source.char_indices() {
            if character == '_' && marked {
                leaning = !leaning;
                self.origin(from + u32::try_from(offset + 1).unwrap_or(0));
                continue;
            }
            if character == '[' {
                bracketed = true;
            }
            let now = TextPresentation {
                emphasis: look.emphasis || leaning || bracketed,
                ..look
            };
            if now != run_look {
                self.close(run, run_look);
                run = self.text.len();
                run_look = now;
            }
            self.text.push(character);
            if character == ']' {
                bracketed = false;
            }
        }
        self.close(run, run_look);
    }

    fn close(&mut self, start: usize, presentation: TextPresentation) {
        if start < self.text.len() && presentation != plain() {
            self.spans.push(RichTextSpan {
                start,
                end: self.text.len(),
                presentation,
            });
        }
    }

    fn origin(&mut self, source: u32) {
        self.origins.push((self.text.len(), source));
    }

    /// The place in the play that a byte of the set text came from.
    fn source(&self, offset: usize) -> u32 {
        let place = self.origins.partition_point(|(set, _)| *set <= offset);
        let Some(&(set, source)) = place.checked_sub(1).and_then(|at| self.origins.get(at)) else {
            return 0;
        };
        let along = source + u32::try_from(offset - set).unwrap_or(0);
        // A name in front of the words stands for the place they start at.
        self.origins
            .get(place)
            .map_or(along, |&(_, next)| along.min(next))
    }

    /// The set byte that a place in the play became.
    fn set_at(&self, source: u32) -> usize {
        let place = self.origins.partition_point(|(_, from)| *from <= source);
        let Some(&(set, from)) = place.checked_sub(1).and_then(|at| self.origins.get(at)) else {
            return 0;
        };
        let along = set + (source - from) as usize;
        let end = self
            .origins
            .get(place)
            .map_or(self.text.len(), |(next, _)| *next);
        along.min(end)
    }

    /// The stretch between two bytes of the set text.
    fn part(&self, from: usize, to: usize) -> Self {
        let text = self.text.get(from..to).unwrap_or_default().to_owned();
        let spans = self
            .spans
            .iter()
            .filter(|span| span.end > from && span.start < to)
            .map(|span| RichTextSpan {
                start: span.start.max(from) - from,
                end: span.end.min(to) - from,
                presentation: span.presentation,
            })
            .collect();
        let mut origins = vec![(0, self.source(from))];
        origins.extend(
            self.origins
                .iter()
                .filter(|(set, _)| *set > from && *set < to)
                .map(|(set, source)| (set - from, *source)),
        );
        Self {
            text,
            spans,
            shape: if from == 0 {
                self.shape
            } else {
                ParagraphPresentation {
                    margin_before_em: 0,
                    ..self.shape
                }
            },
            origins,
        }
    }
}

/// Whether a piece belongs on the page in this view.
fn shows(script: &Script, part: Option<u16>, view: View, index: usize) -> bool {
    let pieces = &script.pieces;
    let piece = &pieces[index];
    if view == View::Whole || piece.kind == Kind::End || script.is_said_by(piece, part) {
        return true;
    }
    let after = &pieces[index + 1..];
    match piece.kind {
        // A heading, when the part speaks before the next one like it.
        Kind::Act => after
            .iter()
            .take_while(|next| next.kind != Kind::Act)
            .any(|next| script.is_said_by(next, part)),
        Kind::Scene => after
            .iter()
            .take_while(|next| !matches!(next.kind, Kind::Act | Kind::Scene))
            .any(|next| script.is_said_by(next, part)),
        // The words right before the part speaks, and the directions between.
        // A direction after its last words is nearly always its exit.
        Kind::Direction
            if pieces[..index]
                .iter()
                .rfind(|before| before.kind != Kind::Direction)
                .is_some_and(|before| script.is_said_by(before, part)) =>
        {
            true
        }
        _ => after
            .iter()
            .find(|next| next.kind != Kind::Direction)
            .is_some_and(|next| script.is_said_by(next, part)),
    }
}

fn is_cue(script: &Script, part: Option<u16>, view: View, piece: &Piece) -> bool {
    view == View::Mine && piece.kind == Kind::Speech && !script.is_said_by(piece, part)
}

/// A speech or a direction, as it is set in this view.
fn words(script: &Script, part: Option<u16>, view: View, piece: &Piece) -> Words {
    let mut set = Words {
        shape: ParagraphPresentation {
            margin_before_em: 12,
            ..ParagraphPresentation::PLAIN
        },
        ..Words::default()
    };
    let source = script.words(piece);
    if piece.kind != Kind::Speech {
        let lean = TextPresentation {
            emphasis: true,
            ..plain()
        };
        if piece.kind == Kind::End {
            set.origin(piece.start);
            set.text.push_str("End of the play");
            set.close(0, lean);
        } else {
            set.append(source, piece.start, lean);
        }
        return set;
    }
    let cue = is_cue(script, part, view, piece);
    let mine = view == View::Whole && script.is_said_by(piece, part);
    let look = TextPresentation {
        highlighted: mine,
        ..plain()
    };
    let (shown, from) = if cue {
        let end = tail(source, CUE);
        (end, source.trim_end().len() - end.len())
    } else {
        (source, 0)
    };
    set.origin(piece.start);
    if let Some(voice) = script.voice_of(piece).filter(|_| piece.opens || cue) {
        let name = voice.name.to_uppercase();
        set.text.push_str(&name);
        set.close(
            0,
            TextPresentation {
                strong: true,
                ..plain()
            },
        );
        // Verse keeps its left edge, so the name goes above it. Prose starts
        // on the name's own line, as a printed play sets it.
        let verse = shown.contains('\n');
        set.text.push_str(if verse { "\n" } else { "  " });
    }
    if from > 0 {
        set.text.push('…');
    }
    if cue {
        set.shape.start_indent_em = 150;
    }
    set.append(shown, piece.start + u32::try_from(from).unwrap_or(0), look);
    set
}

/// The first block of a page has no space above it, and no block ends in
/// a line break of its own.
fn placed(mut words: Words, first: bool) -> Item {
    if first {
        words.shape.margin_before_em = 0;
    }
    let kept = words.text.trim_end().len();
    if kept < words.text.len() {
        words = words.part(0, kept);
        if first {
            words.shape.margin_before_em = 0;
        }
    }
    Item::Words(words)
}

/// Sets pages for one part, one view and one panel.
pub struct Pager<'a> {
    script: &'a Script,
    part: Option<u16>,
    view: View,
    metrics: DisplayMetrics,
    area: ProseArea,
    line: i32,
}

impl<'a> Pager<'a> {
    /// Runs `body` with the type at the size the page is set in, which is
    /// what every measure in here depends on.
    pub fn with<T>(
        script: &'a Script,
        part: Option<u16>,
        view: View,
        metrics: DisplayMetrics,
        body: impl FnOnce(&Self) -> T,
    ) -> T {
        kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::with_reading_scale(metrics.text_scale, || {
                body(&Self {
                    script,
                    part,
                    view: if part.is_some() { view } else { View::Whole },
                    metrics,
                    area: metrics.book_page_area(true),
                    line: FontSize::Body.line_height_in(Face::Reading).max(1),
                })
            })
        })
    }

    /// The first place at or after `from` that this view shows.
    fn shown_from(&self, from: u32) -> Option<usize> {
        let first = self.script.piece_at(from);
        (first..self.script.pieces.len())
            .find(|index| shows(self.script, self.part, self.view, *index))
    }

    fn item(&self, piece: &Piece) -> Item {
        match piece.kind {
            Kind::Act => Item::Heading {
                level: 1,
                text: self.script.words(piece).to_owned(),
            },
            Kind::Scene => Item::Heading {
                level: 2,
                text: self.script.words(piece).to_owned(),
            },
            _ => Item::Words(words(self.script, self.part, self.view, piece)),
        }
    }

    fn heading_height(&self, level: u8, text: &str) -> i32 {
        ScreenBuilder::new("plays-measure")
            .top_bar("Plays")
            .reading(true)
            // A page with a menu in its middle has wider margins than one
            // without, and a heading is set to them.
            .page_turns("previous", "next")
            .reading_menu("menu")
            .heading_at_level(level, text)
            .build()
            .layout_with(&self.metrics, &Chrome::measuring(true))
            .content_used()
    }

    /// The first and last byte of each line these words are set on.
    fn lines(&self, words: &Words) -> Vec<(usize, usize)> {
        let em = kobo_ui::measure_text_in("M", FontSize::Body, Face::Reading).0;
        let indent = em * i32::from(words.shape.start_indent_em) / 100;
        let mut lines = Vec::new();
        let mut cursor = 0;
        for line in kobo_ui::wrap_rich_text(
            &words.text,
            &words.spans,
            (self.area.width - indent).max(1),
            FontSize::Body,
            Face::Reading,
            &[],
            self.line,
        ) {
            let Some(found) = words.text[cursor..].find(&line) else {
                break;
            };
            let start = cursor + found;
            cursor = start + line.len();
            lines.push((start, cursor));
        }
        lines
    }

    fn before(&self, words: &Words) -> i32 {
        self.line * i32::from(words.shape.margin_before_em) / 100
    }

    fn tall(&self, lines: usize) -> i32 {
        (i32::try_from(lines).unwrap_or(i32::MAX / 4096) * self.line).max(kobo_ui::MIN_TEXT_HEIGHT)
    }

    /// The page that starts at `from`, stopping short of `until` when the
    /// page after it is already known.
    pub fn page(&self, from: u32, until: Option<u32>) -> Page {
        let until = until.unwrap_or(u32::MAX);
        let pieces = &self.script.pieces;
        let mut page = Page::default();
        // Where each item starts, so one can be handed on to the next page.
        let mut starts: Vec<u32> = Vec::new();
        let mut used = 0;
        let first = self.script.piece_at(from);
        for (index, piece) in pieces.iter().enumerate().skip(first) {
            if piece.start >= until {
                page.next = Some(until);
                break;
            }
            if !shows(self.script, self.part, self.view, index) {
                continue;
            }
            let gap = if page.items.is_empty() {
                0
            } else {
                self.area.gap
            };
            let room = self.area.height - used - gap;
            match self.item(piece) {
                Item::Heading { level, text } => {
                    let height = self.heading_height(level, &text);
                    if height > room && !page.items.is_empty() {
                        page.next = Some(piece.start);
                        break;
                    }
                    used += gap + height;
                    starts.push(piece.start);
                    page.items.push(Item::Heading { level, text });
                }
                Item::Words(all) => {
                    let whole = all.text.len();
                    let begin = if index == first && from > piece.start {
                        all.set_at(from)
                    } else {
                        0
                    };
                    let stop = if until < piece.end {
                        all.set_at(until)
                    } else {
                        whole
                    };
                    let set = all.part(begin, stop.max(begin));
                    let lines = self.lines(&set);
                    let before = if page.items.is_empty() {
                        0
                    } else {
                        self.before(&set)
                    };
                    let height = before + self.tall(lines.len());
                    if height <= room {
                        used += gap + height;
                        starts.push(piece.start.max(from));
                        page.items.push(placed(set, page.items.is_empty()));
                        if until < piece.end {
                            page.next = Some(until);
                            break;
                        }
                        continue;
                    }
                    let fits = usize::try_from((room - before).max(0) / self.line).unwrap_or(0);
                    let fits = if page.items.is_empty() {
                        fits.max(KEEP)
                    } else {
                        fits.min(lines.len().saturating_sub(KEEP))
                    };
                    if !page.items.is_empty() && fits < KEEP {
                        page.next = Some(piece.start.max(from));
                        break;
                    }
                    let Some(&(cut, _)) = lines.get(fits) else {
                        // The words fit after all, once the least height a
                        // block takes is left out of it.
                        used += gap + height;
                        starts.push(piece.start.max(from));
                        page.items.push(placed(set, page.items.is_empty()));
                        continue;
                    };
                    page.next = Some(set.source(cut));
                    let front = set.part(0, cut);
                    starts.push(piece.start.max(from));
                    page.items.push(placed(front, page.items.is_empty()));
                    break;
                }
            }
        }
        // A heading promises what is under it, so it never ends a page.
        while page.next.is_some()
            && page.items.len() > 1
            && matches!(page.items.last(), Some(Item::Heading { .. }))
        {
            page.items.pop();
            page.next = starts.pop();
        }
        page
    }

    /// Where the page before the one that starts at `from` starts.
    pub fn before_page(&self, from: u32) -> u32 {
        let pieces = &self.script.pieces;
        let last = self.script.piece_at(from.saturating_sub(1));
        let mut used = 0;
        let mut start = from;
        for index in (0..=last).rev() {
            if !shows(self.script, self.part, self.view, index) {
                continue;
            }
            let piece = &pieces[index];
            let gap = if used == 0 { 0 } else { self.area.gap };
            let room = self.area.height - used - gap;
            match self.item(piece) {
                Item::Heading { level, text } => {
                    let height = self.heading_height(level, &text);
                    if height > room && used > 0 {
                        break;
                    }
                    used += gap + height;
                    start = piece.start;
                }
                Item::Words(all) => {
                    let stop = if from < piece.end {
                        all.set_at(from)
                    } else {
                        all.text.len()
                    };
                    let set = all.part(0, stop);
                    let lines = self.lines(&set);
                    if lines.is_empty() {
                        continue;
                    }
                    let height = self.before(&set) + self.tall(lines.len());
                    if height <= room {
                        used += gap + height;
                        start = piece.start;
                        continue;
                    }
                    let fits = usize::try_from(room.max(0) / self.line).unwrap_or(0);
                    let fits = if used == 0 {
                        fits.clamp(1, lines.len())
                    } else {
                        fits.min(lines.len().saturating_sub(KEEP))
                    };
                    if fits >= KEEP || used == 0 {
                        start = set.source(lines[lines.len() - fits].0);
                    }
                    break;
                }
            }
        }
        // The start itself has to be a place this view shows, or the page
        // would open on it and the saved place would not match.
        if start >= from {
            0
        } else {
            start
        }
    }

    /// The nearest place the view shows, for a place saved in another view.
    pub fn settle(&self, from: u32) -> u32 {
        let piece = self.script.piece_at(from);
        if shows(self.script, self.part, self.view, piece) {
            return from.max(self.script.pieces[piece].start);
        }
        self.shown_from(from)
            .map_or(0, |index| self.script.pieces[index].start)
    }
}

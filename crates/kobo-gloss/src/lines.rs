//! Breaks paragraphs into lines and lines into pages.

use crate::face::{as_f32, round};
use crate::{Faces, Kind, Paragraph};
use kobo_ui::DisplayMetrics;

/// How the text runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Way {
    /// Words with spaces between them, ragged at the right.
    Spaced,
    /// Japanese in lines across the page, each letter in a square.
    Across,
    /// Japanese in columns down the page, the first at the right.
    Down,
}

/// The size of the text and of the page it is set on, in pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Setting {
    pub way: Way,
    /// Whether readings are printed above the kanji.
    pub ruby: bool,
    pub size: i32,
    pub pitch: i32,
    pub width: i32,
    pub height: i32,
    /// The room the runtime leaves between two pictures.
    pub gap: i32,
    /// The tallest a picture may be and still be reversed on a dark page.
    pub tallest: i32,
}

impl Setting {
    /// The setting for a page `height` pixels tall, with the text at `percent`
    /// of its usual size on top of the size chosen for the whole reader.
    #[must_use]
    pub fn new(metrics: &DisplayMetrics, way: Way, ruby: bool, percent: i32, height: i32) -> Self {
        let gap = metrics.space(kobo_ui::Space::Tight);
        let usual = if way == Way::Spaced { 39 } else { 36 };
        let size = (metrics.scaled_type_tenth_mm(usual) * percent / 100).max(16);
        // Room for the reading, the letters, and enough white under them that
        // the gap between two pictures falls where nothing is printed.
        let pitch = match (way, ruby) {
            (Way::Spaced, _) => (size * 155 / 100).max(size * 124 / 100 + gap),
            (_, true) => (size * 188 / 100).max(size * 162 / 100 + gap),
            (_, false) => (size * 160 / 100).max(size * 112 / 100 + gap),
        };
        Self {
            way,
            ruby: ruby && way != Way::Spaced,
            size,
            pitch,
            width: metrics.content_width(),
            height,
            gap,
            tallest: metrics.height / 3,
        }
    }

    /// The length of a line. Japanese is set in whole squares, with half a
    /// square left at the end for a full stop that hangs past it.
    #[must_use]
    pub fn measure(&self) -> i32 {
        let room = if self.way == Way::Down {
            self.height
        } else {
            self.width
        };
        if self.way == Way::Spaced {
            room
        } else {
            ((room - self.size / 2) / self.size).max(1) * self.size
        }
    }

    /// Lines on a page.
    #[must_use]
    pub fn rows(&self) -> usize {
        let room = if self.way == Way::Down {
            self.width
        } else {
            self.height
        };
        usize::try_from((room + self.gap) / self.pitch)
            .unwrap_or(1)
            .max(1)
    }

    /// The reading's size.
    pub(crate) const fn small(&self) -> i32 {
        self.size / 2
    }
}

/// A run that is never parted by the end of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    pub start: usize,
    pub end: usize,
    pub width: f32,
    /// A space, which is dropped where a line ends.
    pub space: bool,
}

/// One line: a stretch of a paragraph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Line {
    pub paragraph: usize,
    pub start: usize,
    pub end: usize,
    /// Where the line starts, from the edge of the page.
    pub indent: i32,
    /// White to spread between the pieces so that the line ends at the edge.
    pub spare: i32,
}

/// A text set in lines and pages.
#[derive(Clone, Debug, Default)]
pub struct Book {
    lines: Vec<Line>,
    /// The first line of each page.
    pages: Vec<usize>,
}

impl Book {
    #[must_use]
    pub fn set(paragraphs: &[Paragraph], setting: &Setting, faces: &mut Faces) -> Self {
        let mut lines = Vec::new();
        for (at, paragraph) in paragraphs.iter().enumerate() {
            break_paragraph(at, paragraph, setting, faces, &mut lines);
        }
        let pages = paged(paragraphs, &lines, setting.rows());
        Self { lines, pages }
    }

    #[must_use]
    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    /// The lines of one page.
    #[must_use]
    pub fn page(&self, page: usize) -> &[Line] {
        let Some(from) = self.pages.get(page) else {
            return &[];
        };
        let to = self
            .pages
            .get(page + 1)
            .copied()
            .unwrap_or(self.lines.len());
        &self.lines[*from..to]
    }

    /// Where a page begins: a paragraph and a place in it. This is what an
    /// application saves, since page numbers change with the size of the type.
    #[must_use]
    pub fn place(&self, page: usize) -> (usize, usize) {
        self.page(page)
            .first()
            .map_or((0, 0), |line| (line.paragraph, line.start))
    }

    /// The page that holds a place.
    #[must_use]
    pub fn page_of(&self, place: (usize, usize)) -> usize {
        self.pages
            .partition_point(|first| {
                let line = &self.lines[*first];
                (line.paragraph, line.start) <= place
            })
            .saturating_sub(1)
    }
}

/// Cuts lines into pages. A page never opens on a blank line, and a heading
/// is never left at the foot of one.
fn paged(paragraphs: &[Paragraph], lines: &[Line], rows: usize) -> Vec<usize> {
    let kind = |line: usize| paragraphs[lines[line].paragraph].kind;
    let mut pages = Vec::new();
    let mut from = 0;
    while from < lines.len() {
        if kind(from) == Kind::Blank {
            from += 1;
            continue;
        }
        pages.push(from);
        let mut to = (from + rows).min(lines.len());
        if to < lines.len() {
            let mut back = to;
            while back > from + 1 && matches!(kind(back - 1), Kind::Heading | Kind::Blank) {
                back -= 1;
            }
            if (back..to).any(|line| kind(line) == Kind::Heading) {
                to = back;
            }
        }
        from = to;
    }
    if pages.is_empty() && !lines.is_empty() {
        pages.push(0);
    }
    // The blank lines passed over between two pages stay with the page before
    // them, where they are white at the foot.
    pages
}

fn is_latin(character: char) -> bool {
    character <= '\u{24f}'
}

fn is_kana(character: char) -> bool {
    matches!(character, '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fa}')
}

/// Marks that may not open a line.
fn stays_back(character: char) -> bool {
    "、。，．・：；？！‥…ー―」』）〕］｝〉》】ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ々〻゛゜～〜"
        .contains(character)
}

/// Marks that may not close a line.
fn goes_on(character: char) -> bool {
    "「『（〔［｛〈《【".contains(character)
}

fn closes(character: char) -> bool {
    "、。，．」』）〕］｝〉》】".contains(character)
}

/// Marks that may hang past the end of a line.
fn hangs(character: char) -> bool {
    matches!(character, '、' | '。' | '，' | '．')
}

pub(crate) fn pieces(paragraph: &Paragraph, setting: &Setting, faces: &mut Faces) -> Vec<Piece> {
    if setting.way == Way::Spaced {
        spaced_pieces(paragraph, setting, faces)
    } else {
        square_pieces(paragraph, setting, faces)
    }
}

/// Words with their punctuation, and the spaces between them. A word breaks
/// after a hyphen of its own and after a dash.
fn spaced_pieces(paragraph: &Paragraph, setting: &Setting, faces: &mut Faces) -> Vec<Piece> {
    let text = paragraph.text.as_str();
    let mut out: Vec<Piece> = Vec::new();
    let mut open = false;
    for (at, character) in text.char_indices() {
        let end = at + character.len_utf8();
        let width = faces.advance(character, setting.size);
        let space = character.is_whitespace() && character != '\u{a0}' && character != '\u{202f}';
        match out.last_mut() {
            // A run longer than a line, such as an address, is cut where the
            // line is full.
            Some(piece)
                if open
                    && piece.space == space
                    && (space || piece.width + width <= as_f32(setting.measure())) =>
            {
                piece.end = end;
                piece.width += width;
            }
            _ => out.push(Piece {
                start: at,
                end,
                width,
                space,
            }),
        }
        open = space || !matches!(character, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}');
    }
    out
}

/// One letter to a square. A reading keeps the letters under it together, and
/// widens them where it is longer than they are.
fn square_pieces(paragraph: &Paragraph, setting: &Setting, faces: &mut Faces) -> Vec<Piece> {
    let text = paragraph.text.as_str();
    let square = as_f32(setting.size);
    let mut out: Vec<Piece> = Vec::new();
    let mut at = 0;
    let mut latin = false;
    while let Some(character) = text[at..].chars().next() {
        if let Some(ruby) = paragraph.ruby_at(at).filter(|ruby| ruby.end > at) {
            let base: f32 = text[at..ruby.end]
                .chars()
                .map(|character| faces.advance(character, setting.size))
                .sum();
            let over = if setting.ruby {
                // A reading a little longer than its kanji may stand over the
                // kana on either side, which have none of their own. That
                // keeps the letters of the line on their squares.
                let before = text[..at].chars().next_back().is_some_and(is_kana);
                let after = text[ruby.end..].chars().next().is_some_and(is_kana)
                    && paragraph.ruby_at(ruby.end).is_none();
                let free = i32::from(before) + i32::from(after);
                faces.width(&ruby.reading, setting.small()) - as_f32(setting.small() * free / 2)
            } else {
                0.0
            };
            out.push(Piece {
                start: at,
                end: ruby.end,
                width: base.max(over),
                space: false,
            });
            at = ruby.end;
            latin = false;
            continue;
        }
        let end = at + character.len_utf8();
        if is_latin(character) {
            let space = matches!(character, ' ' | '\u{a0}');
            let width = faces.advance(character, setting.size);
            match out.last_mut() {
                Some(piece) if latin && !piece.space && !space => {
                    piece.end = end;
                    piece.width += width;
                }
                _ => out.push(Piece {
                    start: at,
                    end,
                    width,
                    space,
                }),
            }
            latin = true;
        } else {
            // Two marks standing together share a square: each has half of its
            // own empty, and the two halves meet in the middle.
            let tight = closes(character)
                && text[end..]
                    .chars()
                    .next()
                    .is_some_and(|next| closes(next) || goes_on(next));
            out.push(Piece {
                start: at,
                end,
                width: if tight { square / 2.0 } else { square },
                space: false,
            });
            latin = false;
        }
        at = end;
    }
    out
}

fn break_paragraph(
    at: usize,
    paragraph: &Paragraph,
    setting: &Setting,
    faces: &mut Faces,
    lines: &mut Vec<Line>,
) {
    if paragraph.kind == Kind::Blank || paragraph.text.is_empty() {
        lines.push(Line {
            paragraph: at,
            start: 0,
            end: 0,
            indent: 0,
            spare: 0,
        });
        return;
    }
    let pieces = pieces(paragraph, setting, faces);
    let measure = setting.measure();
    // Never so far in that a narrow page has no line left.
    let block = (paragraph.indent * setting.size).min(measure / 3);
    let opening = if setting.way == Way::Spaced && paragraph.kind == Kind::Body && at > 0 {
        setting.size * 12 / 10
    } else {
        0
    };
    let mut from = 0;
    while from < pieces.len() {
        let indent = block + if from == 0 { opening } else { 0 };
        let to = line_end(
            paragraph,
            &pieces,
            from,
            as_f32(measure - indent),
            setting.way,
        );
        let mut last = to;
        while last > from + 1 && pieces[last - 1].space {
            last -= 1;
        }
        let used: f32 = pieces[from..last].iter().map(|piece| piece.width).sum();
        let room = as_f32(measure - indent) - used;
        let (indent, spare) = if paragraph.kind == Kind::Sign {
            (indent + round((room / 2.0).max(0.0)), 0)
        } else if setting.way == Way::Spaced || to == pieces.len() || room > as_f32(measure / 5) {
            (indent, 0)
        } else {
            // Below nought where a full stop hangs past the end: the letters
            // before it still end at the edge.
            (indent, round(room.max(0.0)))
        };
        lines.push(Line {
            paragraph: at,
            start: pieces[from].start,
            end: pieces[last - 1].end,
            indent,
            spare,
        });
        from = to;
    }
}

/// The piece the next line starts with.
fn line_end(paragraph: &Paragraph, pieces: &[Piece], from: usize, room: f32, way: Way) -> usize {
    let mut used = 0.0;
    let mut to = from;
    while to < pieces.len() {
        // Half a pixel, for the rounding in a sum of forty widths.
        if used + pieces[to].width > room + 0.5 && !pieces[to].space {
            break;
        }
        used += pieces[to].width;
        to += 1;
    }
    let to = to.max(from + 1);
    if to == pieces.len() || way == Way::Spaced {
        return to;
    }
    let first = |piece: usize| paragraph.text[pieces[piece].start..].chars().next();
    let last = |piece: usize| paragraph.text[..pieces[piece].end].chars().next_back();
    if first(to).is_some_and(hangs) {
        let next = to + 1;
        if next == pieces.len() || !first(next).is_some_and(stays_back) {
            return next;
        }
    }
    // A mark that may not open a line takes the letter before it along. Six
    // is more than any run of such marks in print; past it the rule gives way
    // rather than leaving half a line empty.
    let mut back = to;
    while back > from + 1 && to - back < 6 {
        if first(back).is_some_and(stays_back) || last(back - 1).is_some_and(goes_on) {
            back -= 1;
        } else {
            return back;
        }
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces() -> Faces {
        Faces::new(&[kobo_text::HAN_FONT, kobo_text::SERIF_FONT]).expect("bundled faces")
    }

    fn setting(way: Way) -> Setting {
        Setting {
            way,
            ruby: true,
            size: 40,
            pitch: 80,
            width: 420,
            height: 800,
            gap: 12,
            tallest: 400,
        }
    }

    fn texts(paragraphs: &[Paragraph], book: &Book) -> Vec<String> {
        (0..book.pages())
            .flat_map(|page| book.page(page))
            .map(|line| paragraphs[line.paragraph].text[line.start..line.end].to_owned())
            .collect()
    }

    fn japanese(text: &str) -> Vec<Paragraph> {
        vec![Paragraph {
            text: text.to_owned(),
            ..Paragraph::default()
        }]
    }

    #[test]
    fn no_line_opens_with_a_mark_that_belongs_to_the_word_before() {
        let mut faces = faces();
        let setting = setting(Way::Across);
        assert_eq!(setting.measure(), 400);
        // Ten squares to a line. The eleventh letter is a small one, which
        // may not open a line, so it takes the letter before it along.
        let paragraphs = japanese("あいうえおかきくけきゃくです");
        let book = Book::set(&paragraphs, &setting, &mut faces);
        assert_eq!(
            texts(&paragraphs, &book),
            ["あいうえおかきくけ", "きゃくです"]
        );
        assert_eq!(book.page(0)[0].spare, 40);
        assert_eq!(book.page(0)[1].spare, 0);
    }

    #[test]
    fn a_full_stop_hangs_past_the_line_and_an_opening_mark_does_not_close_one() {
        let mut faces = faces();
        let setting = setting(Way::Across);
        let paragraphs = japanese("あいうえおかきくけこ。さしすせそたちつて「と」");
        let book = Book::set(&paragraphs, &setting, &mut faces);
        assert_eq!(
            texts(&paragraphs, &book),
            ["あいうえおかきくけこ。", "さしすせそたちつて", "「と」"]
        );
    }

    #[test]
    fn a_reading_much_longer_than_its_kanji_widens_them() {
        let mut faces = faces();
        let setting = setting(Way::Across);
        let paragraph = Paragraph::read("0あいうえおかきく [承|うけたまわ]/1 る").expect("a line");
        let pieces = pieces(&paragraph, &setting, &mut faces);
        // Five kana of twenty pixels, less ten on either side over the kana
        // next to the kanji.
        assert!((pieces[8].width - 80.0).abs() < 1.0);
        let plain = Setting {
            ruby: false,
            ..setting
        };
        let pieces = super::pieces(&paragraph, &plain, &mut faces);
        assert!((pieces[8].width - 40.0).abs() < 1.0);
    }

    #[test]
    fn every_letter_of_a_text_is_on_a_page_once() {
        let mut faces = faces();
        for way in [Way::Across, Way::Down] {
            let setting = setting(way);
            let text = "「なるほど」、と狐は云いました。ところがどうも、困ったことは、ＡＢC 12……。"
                .repeat(9);
            let mut paragraphs = japanese(&text);
            paragraphs.insert(
                0,
                Paragraph {
                    kind: Kind::Blank,
                    ..Paragraph::default()
                },
            );
            let book = Book::set(&paragraphs, &setting, &mut faces);
            let kept: String = texts(&paragraphs, &book).concat();
            assert_eq!(kept.replace(' ', ""), text.replace(' ', ""));
            for page in 0..book.pages() {
                assert!(book.page(page).len() <= setting.rows());
                assert_eq!(book.page_of(book.place(page)), page);
            }
        }
    }

    #[test]
    fn a_heading_goes_to_the_page_of_the_text_under_it() {
        let mut faces = faces();
        let setting = Setting {
            height: 80 * 4 - 12,
            ..setting(Way::Across)
        };
        assert_eq!(setting.rows(), 4);
        let mut paragraphs = japanese("あ");
        paragraphs.extend(japanese("い"));
        paragraphs.push(Paragraph {
            kind: Kind::Blank,
            ..Paragraph::default()
        });
        paragraphs.push(Paragraph {
            text: "第二夜".to_owned(),
            kind: Kind::Heading,
            ..Paragraph::default()
        });
        paragraphs.extend(japanese("う"));
        let book = Book::set(&paragraphs, &setting, &mut faces);
        assert_eq!(book.pages(), 2);
        assert_eq!(book.place(1).0, 3);
    }

    #[test]
    fn a_spaced_text_breaks_at_spaces_and_after_hyphens() {
        let mut faces = faces();
        let setting = setting(Way::Spaced);
        let text = "Une vieille grand-m\u{e8}re demeurait seule dans la for\u{ea}t avec son chat";
        let paragraphs = [Paragraph::plain(text.to_owned(), Kind::Body)];
        let book = Book::set(&paragraphs, &setting, &mut faces);
        let lines = texts(&paragraphs, &book);
        assert!(lines.len() > 2);
        for line in &lines {
            assert!(faces.width(line, 40) <= 420.5, "{line}");
            assert!(!line.starts_with(' ') && !line.ends_with(' '), "{line}");
        }
        assert_eq!(lines.join(" ").replace("- ", "-"), text);
    }

    #[test]
    fn the_page_is_measured_from_the_panel() {
        for metrics in [
            kobo_ui::CLARA_BW_METRICS,
            DisplayMetrics {
                width: 758,
                height: 1024,
                pixels_per_inch: 212,
                ..kobo_ui::CLARA_BW_METRICS
            },
        ] {
            for percent in [80, 100, 160] {
                for way in [Way::Across, Way::Down, Way::Spaced] {
                    let setting =
                        Setting::new(&metrics, way, true, percent, metrics.height * 80 / 100);
                    assert!(setting.rows() >= 5, "{setting:?}");
                    assert!(setting.measure() >= 8 * setting.size, "{setting:?}");
                    assert!(setting.measure() <= setting.width.max(setting.height));
                    assert!(setting.pitch - setting.gap <= setting.tallest);
                }
            }
        }
    }
}

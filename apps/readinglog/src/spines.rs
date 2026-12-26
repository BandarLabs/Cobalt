//! A year of books drawn as they would stand on a shelf.
//!
//! Each spine carries its own title, turned a quarter to read from the top
//! down, and is as wide as the book is long. Books by one author share a
//! tone, so a run of them stands together to the eye. Nothing here is
//! invented: a book with no page count is drawn at an ordinary width, and no
//! height is given a meaning it does not have.

use crate::log::Book;
use kobo_ui::{clamp_lines, draw_text, measure_text, tone, wrap_text};
use kobo_ui::{DisplayMetrics, FontSize, Rect, Surface};

/// Spine widths in tenths of a millimetre: the thinnest that still takes a
/// line of type, what a hundred pages add, and the thickest.
const THINNEST: i32 = 70;
const PER_HUNDRED_PAGES: i32 = 8;
const THICKEST: i32 = 150;
/// How wide a book with no page count stands.
const ORDINARY_PAGES: i32 = 250;
/// The height a shelf of books wants, in tenths of a millimetre.
const SHELF: i32 = 400;
const BOARD: i32 = 9;
/// Space inside a spine at its head and foot, and at each side of the type.
const HEAD: i32 = 22;
const SIDE: i32 = 7;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Spine {
    /// Which of the books this is, counted across the whole year.
    pub book: usize,
    pub place: Rect,
}

/// How wide a spine stands, in tenths of a millimetre.
fn thickness(pages: Option<u16>, text_percent: i32) -> i32 {
    let pages = pages.map_or(ORDINARY_PAGES, i32::from);
    let wide = (THINNEST + pages * PER_HUNDRED_PAGES / 100).min(THICKEST);
    // Larger type needs a wider spine to sit in.
    wide * text_percent / 100
}

/// Stands the books of a year on pages of shelves, left to right.
///
/// Each page is `width` by `height` pixels.
pub fn arrange(
    pages_of: &[Option<u16>],
    width: i32,
    height: i32,
    metrics: &DisplayMetrics,
) -> Vec<Vec<Spine>> {
    let shelves = (height / metrics.tenth_mm(SHELF)).clamp(1, 4);
    let shelf = height / shelves;
    let board = metrics.tenth_mm(BOARD);
    // Smaller type does not make a finger smaller, so spines only ever widen.
    let percent = metrics.text_scale.percent().max(100);
    let mut out = vec![Vec::new()];
    let (mut x, mut row) = (0, 0);
    for (book, pages) in pages_of.iter().enumerate() {
        // Every spine is tapped to open its book, however thin the book is.
        let wide = metrics
            .tenth_mm(thickness(*pages, percent))
            .max(metrics.touch_target_minimum())
            .min(width);
        if x + wide > width && x > 0 {
            x = 0;
            row += 1;
            if row == shelves {
                row = 0;
                out.push(Vec::new());
            }
        }
        // Books clear the board above them by a little, as they do in a
        // bookcase.
        let top = row * shelf + board;
        if let Some(page) = out.last_mut() {
            page.push(Spine {
                book,
                place: Rect {
                    x,
                    y: top,
                    width: wide,
                    height: shelf - 2 * board,
                },
            });
        }
        x += wide;
    }
    out
}

/// One tone for each author, the same every time.
fn paper_of(author: &str) -> u8 {
    let sum = crate::log::folded(author).bytes().fold(7_u32, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(u32::from(byte))
    });
    match sum % 3 {
        0 => tone::PAPER,
        1 => tone::SURFACE,
        _ => tone::INK,
    }
}

/// The largest setting of the title that fits a spine, at most two lines.
fn title_lines(title: &str, length: i32, across: i32) -> (FontSize, Vec<String>) {
    for size in [FontSize::Body, FontSize::Note, FontSize::Caption] {
        let most = usize::try_from(across / size.line_height())
            .unwrap_or(0)
            .min(2);
        if most == 0 {
            continue;
        }
        let lines = wrap_text(title, length, size);
        let whole = lines
            .iter()
            .all(|line| measure_text(line, size).0 <= length);
        if lines.len() <= most && whole {
            return (size, lines);
        }
    }
    let size = FontSize::Caption;
    let most = usize::try_from(across / size.line_height())
        .unwrap_or(0)
        .clamp(1, 2);
    let short = clamp_lines(title, length, size, most);
    (size, wrap_text(&short, length, size))
}

fn turn_onto(surface: &mut Surface, flat: &Surface, place: Rect) {
    let (Ok(left), Ok(top)) = (usize::try_from(place.x), usize::try_from(place.y)) else {
        return;
    };
    // A quarter turn clockwise: the start of the title goes to the head of
    // the spine and its first line to the right-hand side.
    for y in 0..flat.width {
        for x in 0..flat.height {
            let from = (flat.height - 1 - x) * flat.width + y;
            let to = (top + y) * surface.width + left + x;
            if left + x < surface.width {
                if let (Some(pixel), Some(slot)) =
                    (flat.pixels.get(from), surface.pixels.get_mut(to))
                {
                    *slot = *pixel;
                }
            }
        }
    }
}

fn draw_spine(book: &Book, place: Rect, metrics: &DisplayMetrics) -> Option<Surface> {
    // Drawn lying down, so the type is set the ordinary way.
    let (length, across) = (place.height, place.width);
    let mut flat = Surface::new(usize::try_from(length).ok()?, usize::try_from(across).ok()?);
    let whole = Rect {
        x: 0,
        y: 0,
        width: length,
        height: across,
    };
    let paper = paper_of(&book.author);
    let (ink, line) = if paper == tone::INK {
        (tone::PAPER, tone::PAPER)
    } else {
        (tone::INK, tone::INK)
    };
    let edge = metrics.rule_thickness().max(2);
    flat.fill_rect(whole, tone::INK);
    flat.fill_rect(
        Rect {
            x: edge,
            y: edge,
            width: length - 2 * edge,
            // Two spines share one line between them.
            height: across - edge,
        },
        paper,
    );
    let head = metrics.tenth_mm(HEAD);
    for x in [head * 6 / 10, length - head * 6 / 10] {
        flat.fill_rect(
            Rect {
                x,
                y: edge,
                width: edge,
                height: across - edge,
            },
            line,
        );
    }
    let room = across - 2 * metrics.tenth_mm(SIDE);
    let free = length - 2 * head;
    let title = kobo_sdk::drawable(&book.title);
    let (size, lines) = title_lines(&title, free, room);
    let step = size.line_height();
    let block = step * i32::try_from(lines.len()).ok()?;
    let mut y = (across - block) / 2;
    let mut longest = 0;
    for text in &lines {
        draw_text(&mut flat, text, head, y, size, ink, whole);
        longest = longest.max(measure_text(text, size).0);
        y += step;
    }
    // The author stands at the foot when the whole name fits beside the
    // title, and is left off rather than cut short.
    let author = kobo_sdk::drawable(&book.author);
    let wide = measure_text(&author, FontSize::Caption).0;
    if !author.is_empty() && longest + wide + head <= free {
        draw_text(
            &mut flat,
            &author,
            length - head - wide,
            (across - FontSize::Caption.line_height()) / 2,
            FontSize::Caption,
            ink,
            whole,
        );
    }
    Some(flat)
}

/// Draws one page of shelves as a picture `width` by `height` pixels.
pub fn draw(
    books: &[&Book],
    page: &[Spine],
    width: i32,
    height: i32,
    metrics: &DisplayMetrics,
) -> Option<Surface> {
    kobo_ui::with_text_scale(metrics.text_scale, || {
        let mut surface = Surface::new(usize::try_from(width).ok()?, usize::try_from(height).ok()?);
        let board = metrics.tenth_mm(BOARD);
        let mut boards: Vec<i32> = page
            .iter()
            .map(|spine| spine.place.y + spine.place.height)
            .collect();
        boards.dedup();
        for spine in page {
            if let Some(flat) = books
                .get(spine.book)
                .and_then(|book| draw_spine(book, spine.place, metrics))
            {
                turn_onto(&mut surface, &flat, spine.place);
            }
            // A spine is closed on its left by the one beside it, and the
            // first on a shelf has none.
            if spine.place.x == 0 {
                surface.fill_rect(
                    Rect {
                        width: metrics.rule_thickness().max(2),
                        ..spine.place
                    },
                    tone::INK,
                );
            }
        }
        for y in boards {
            surface.fill_rect(
                Rect {
                    x: 0,
                    y,
                    width,
                    height: board,
                },
                tone::INK,
            );
        }
        Some(surface)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{TextScale, CLARA_BW_METRICS};

    #[test]
    fn every_book_stands_once_inside_the_picture_and_never_on_another() {
        for text_scale in TextScale::STEPS {
            for (width, height) in [(1072, 1448), (758, 1024)] {
                let metrics = DisplayMetrics {
                    text_scale,
                    ..DisplayMetrics::for_panel(
                        width,
                        height,
                        if width == 758 { 212 } else { 300 },
                        text_scale,
                    )
                };
                let pages: Vec<Option<u16>> = (0..75)
                    .map(|index| (index % 5 != 0).then_some(index * 20))
                    .collect();
                let (wide, high) = (metrics.content_width(), metrics.tenth_mm(850));
                let shelves = arrange(&pages, wide, high, &metrics);
                let seen: Vec<usize> = shelves.iter().flatten().map(|spine| spine.book).collect();
                assert_eq!(seen, (0..75).collect::<Vec<_>>());
                for page in &shelves {
                    for (index, spine) in page.iter().enumerate() {
                        let place = spine.place;
                        assert!(place.x >= 0 && place.x + place.width <= wide);
                        assert!(place.y >= 0 && place.y + place.height <= high);
                        assert!(place.width >= metrics.touch_target_minimum());
                        if let Some(next) = page.get(index + 1) {
                            assert!(
                                next.place.y > place.y || next.place.x >= place.x + place.width
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_longer_book_stands_wider_and_one_with_no_count_stands_ordinary() {
        assert!(thickness(Some(1200), 100) > thickness(Some(300), 100));
        assert_eq!(thickness(None, 100), thickness(Some(250), 100));
        assert_eq!(thickness(Some(9000), 100), THICKEST);
    }

    #[test]
    fn a_title_is_turned_to_read_from_the_head_of_the_spine_down() {
        let mut flat = Surface::new(3, 2);
        flat.pixels = vec![1, 2, 3, 4, 5, 6];
        let mut surface = Surface::new(4, 4);
        turn_onto(
            &mut surface,
            &flat,
            Rect {
                x: 1,
                y: 1,
                width: 2,
                height: 3,
            },
        );
        let row = |y: usize| surface.pixels[y * 4 + 1..y * 4 + 3].to_vec();
        assert_eq!(
            (row(1), row(2), row(3)),
            (vec![4, 1], vec![5, 2], vec![6, 3])
        );
    }

    #[test]
    fn a_page_of_spines_is_drawn_with_ink_on_every_spine() {
        let metrics = CLARA_BW_METRICS;
        let books = [
            Book::new("The Left Hand of Darkness", "Ursula K. Le Guin"),
            Book::new(&"A title that goes on and on ".repeat(8), "Nobody"),
            Book::new("漢字", ""),
        ];
        let books: Vec<&Book> = books.iter().collect();
        let (width, height) = (metrics.content_width(), metrics.tenth_mm(800));
        let pages = arrange(&[Some(300), None, Some(90)], width, height, &metrics);
        let drawn = draw(&books, &pages[0], width, height, &metrics).expect("a picture");
        assert_eq!(drawn.pixels.len(), drawn.width * drawn.height);
        for spine in &pages[0] {
            let (x, y) = (
                usize::try_from(spine.place.x + spine.place.width / 2).unwrap(),
                usize::try_from(spine.place.y).unwrap(),
            );
            assert_eq!(drawn.pixels[y * drawn.width + x], tone::INK, "the top edge");
        }
    }
}

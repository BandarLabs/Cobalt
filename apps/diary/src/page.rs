//! Setting the years of one day down a page.

use kobo_sdk::{ParagraphPresentation, ScreenBuilder};

/// One year on a page, or as much of it as fits there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Piece {
    pub year: u16,
    /// What stands at the end of the year's line: the day of the week.
    pub beside: String,
    pub text: String,
}

/// Shares the years out over as many pages as they need, in order.
///
/// `fits` says whether some pieces can be drawn on one page. A year is kept
/// whole when it can be: it moves to the next page before it is broken over
/// two, and only an entry too long for a page of its own is ever cut, at a
/// space.
pub fn divide(years: &[Piece], fits: impl Fn(&[Piece]) -> bool) -> Vec<Vec<Piece>> {
    let mut pages = Vec::new();
    let mut page: Vec<Piece> = Vec::new();
    for year in years {
        page.push(year.clone());
        if fits(&page) {
            continue;
        }
        page.pop();
        if !page.is_empty() {
            pages.push(std::mem::take(&mut page));
        }
        let mut rest = year.clone();
        while !fits(std::slice::from_ref(&rest)) {
            let Some((head, tail)) = cut(&rest, &fits) else {
                break;
            };
            pages.push(vec![head]);
            rest = tail;
        }
        page.push(rest);
    }
    if !page.is_empty() || pages.is_empty() {
        pages.push(page);
    }
    pages
}

/// Breaks `piece` after the last word that fits a page of its own.
///
/// `None` when it is one word, which there is nowhere to break.
fn cut(piece: &Piece, fits: &impl Fn(&[Piece]) -> bool) -> Option<(Piece, Piece)> {
    let breaks = piece
        .text
        .char_indices()
        .filter(|(at, character)| *at > 0 && character.is_whitespace())
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let head = |at: usize| Piece {
        text: piece.text[..at].trim_end().to_owned(),
        ..piece.clone()
    };
    let fitting = breaks.partition_point(|at| fits(&[head(*at)]));
    // At least one word goes on every page, or this would never end.
    let at = *breaks.get(fitting.saturating_sub(1))?;
    let tail = Piece {
        beside: "continued".to_owned(),
        text: piece.text[at..].trim_start().to_owned(),
        ..piece.clone()
    };
    (!tail.text.is_empty()).then(|| (head(at), tail))
}

/// Draws a page of years.
///
/// `spread` leaves the same room under each, as the ruled fifths of a printed
/// five year diary do, so the years stand in the same places from one empty
/// day to the next.
pub fn draw(mut screen: ScreenBuilder, page: &[Piece], spread: bool) -> ScreenBuilder {
    for piece in page {
        screen = screen.section_with_value(piece.year.to_string(), piece.beside.clone());
        for line in piece.text.lines() {
            screen = screen.rich_text(line, Vec::new(), ParagraphPresentation::PLAIN);
        }
        if spread {
            screen = screen.fill();
        }
    }
    screen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(year: u16, text: &str) -> Piece {
        Piece {
            year,
            beside: "Friday".to_owned(),
            text: text.to_owned(),
        }
    }

    /// A page that holds so many characters, counting ten for a year's line.
    fn holds(limit: usize) -> impl Fn(&[Piece]) -> bool {
        move |page| {
            page.iter()
                .map(|piece| 10 + piece.text.chars().count())
                .sum::<usize>()
                <= limit
        }
    }

    #[test]
    fn five_short_years_share_one_page() {
        let years = (2026..2031)
            .map(|year| piece(year, "Rain."))
            .collect::<Vec<_>>();
        assert_eq!(divide(&years, holds(100)), vec![years]);
    }

    #[test]
    fn a_year_moves_to_the_next_page_whole_before_it_is_broken() {
        let years = [piece(2026, &"a ".repeat(30)), piece(2027, &"b ".repeat(30))];
        let pages = divide(&years, holds(100));
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0], years[..1]);
        assert_eq!(pages[1], years[1..]);
    }

    #[test]
    fn an_entry_longer_than_a_page_is_cut_at_a_space_and_loses_no_word() {
        let words = (0..90).map(|word| format!("w{word}")).collect::<Vec<_>>();
        let pages = divide(
            &[piece(2026, &words.join(" ")), piece(2027, "after")],
            holds(80),
        );
        assert!(pages.len() > 3);
        let mut back = Vec::new();
        for (index, page) in pages.iter().enumerate() {
            assert!(holds(80)(page), "page {index} is overfull");
            for piece in page.iter().filter(|piece| piece.year == 2026) {
                back.extend(piece.text.split_whitespace().map(str::to_owned));
                assert_eq!(piece.beside == "continued", index > 0);
            }
        }
        assert_eq!(back, words);
        assert_eq!(
            pages
                .last()
                .and_then(|page| page.last())
                .map(|last| last.year),
            Some(2027)
        );
    }

    #[test]
    fn a_word_too_long_for_any_page_does_not_go_round_for_ever() {
        let pages = divide(&[piece(2026, &"x".repeat(500))], holds(100));
        assert_eq!(pages.len(), 1);
        let pages = divide(
            &[piece(2026, &format!("{} end", "x".repeat(500)))],
            holds(100),
        );
        assert_eq!(pages.len(), 2);
    }

    #[test]
    fn a_day_with_no_years_is_still_a_page() {
        assert_eq!(divide(&[], holds(100)), vec![Vec::new()]);
    }
}

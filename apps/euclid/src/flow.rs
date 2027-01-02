//! Cutting words into pages.
//!
//! Nothing here knows how large a line is. The caller builds the real screen
//! for a page it proposes and answers whether that screen fits, so a page
//! measured here is the page that is drawn, at every text size.

use crate::text::Set;

/// Part of one of the texts being paged, by its place in the list and the
/// bytes it runs from and to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Piece {
    pub item: usize,
    pub start: usize,
    pub end: usize,
}

/// Fewer letters than this carried onto a page of their own look like a
/// mistake, so the page before gives up another line to join them.
const STRANDED: usize = 60;

/// Fills pages with whole texts, and cuts one only when it is too long for a
/// page by itself.
pub fn pages(texts: &[Set], fits: &dyn Fn(&[Piece]) -> bool) -> Vec<Vec<Piece>> {
    let mut pages = Vec::new();
    let mut open: Vec<Piece> = Vec::new();
    for (item, text) in texts.iter().enumerate() {
        let whole = Piece {
            item,
            start: 0,
            end: text.text.len(),
        };
        open.push(whole);
        if fits(&open) {
            continue;
        }
        open.pop();
        if !open.is_empty() {
            pages.push(std::mem::take(&mut open));
        }
        let mut rest = whole;
        while !fits(&[rest]) {
            let Some(cut) = cut(text, rest, fits) else {
                break;
            };
            pages.push(vec![Piece { end: cut, ..rest }]);
            rest.start = cut;
        }
        open.push(rest);
    }
    if !open.is_empty() {
        pages.push(open);
    }
    pages
}

/// The best place to turn the page inside `rest`: the last place that fits,
/// or the end of a sentence before it when that still leaves most of a page.
fn cut(text: &Set, rest: Piece, fits: &dyn Fn(&[Piece]) -> bool) -> Option<usize> {
    let places = text
        .breaks()
        .into_iter()
        .filter(|&at| at > rest.start && at < rest.end)
        .collect::<Vec<_>>();
    let fitting = places.partition_point(|&at| fits(&[Piece { end: at, ..rest }]));
    // Lines are broken afresh for every ending, so a longer part can take one
    // line fewer than a shorter one. Each place is therefore tried by itself.
    let fits = |at: usize| fits(&[Piece { end: at, ..rest }]);
    let kept = |at: usize| rest.end - at >= STRANDED;
    let mut near = places[..fitting].iter().copied();
    // Something has to go on the page even if it does not fit, or the reader
    // could never get past it.
    let last = near
        .clone()
        .rfind(|&at| kept(at) && fits(at))
        .or_else(|| near.rfind(|&at| fits(at)))
        .or(places.first().copied())?;
    let enough = rest.start + (last - rest.start) * 3 / 5;
    let sentence = places.iter().copied().rfind(|&at| {
        at <= last
            && at > enough
            && text.text[..at].trim_end().ends_with(['.', ';', ':'])
            && fits(at)
    });
    Some(sentence.unwrap_or(last))
}

/// Fills pages with rows, given how many there are and whether a run of them
/// fits.
pub fn rows(
    count: usize,
    fits: &dyn Fn(std::ops::Range<usize>) -> bool,
) -> Vec<std::ops::Range<usize>> {
    let mut pages = Vec::new();
    let mut from = 0;
    let mut usual = 4;
    while from < count {
        let mut to = (from + usual).min(count);
        while to > from + 1 && !fits(from..to) {
            to -= 1;
        }
        while to < count {
            let more = to + 1;
            if !fits(from..more) {
                break;
            }
            to = more;
        }
        usual = to - from;
        pages.push(from..to);
        from = to;
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(pieces: &[Piece]) -> usize {
        pieces.iter().map(|piece| piece.end - piece.start).sum()
    }

    #[test]
    fn every_letter_is_on_one_page_and_in_order() {
        let texts = [
            Set::new("One short text."),
            Set::new("Another that goes on for a while, and says more than a page can hold; then it stops, and starts again. And here it ends, with a few more words for good measure."),
            Set::new("The last."),
        ];
        for room in [20, 35, 60, 90, 500] {
            let pages = pages(&texts, &|page| long(page) <= room);
            let mut read = vec![String::new(); texts.len()];
            for page in &pages {
                assert!(!page.is_empty());
                assert!(long(page) <= room, "{room}: {page:?}");
                for piece in page {
                    read[piece.item].push_str(&texts[piece.item].text[piece.start..piece.end]);
                }
            }
            for (read, text) in read.iter().zip(&texts) {
                assert_eq!(*read, text.text);
            }
        }
    }

    #[test]
    fn a_page_is_turned_at_the_end_of_a_sentence_when_one_is_near() {
        let texts = [Set::new(
            "These words are the first sentence, which is rather long. Then a second one that also runs on past the end of the page it began on.",
        )];
        let pages = pages(&texts, &|page| long(page) <= 70);
        assert_eq!(
            texts[0].text[..pages[0][0].end].trim_end(),
            "These words are the first sentence, which is rather long."
        );
    }

    #[test]
    fn a_text_that_can_never_fit_still_ends() {
        let texts = [Set::new("words that will not go on any page at all")];
        let pages = pages(&texts, &|_| false);
        assert!(pages.len() > 1);
        assert_eq!(pages.last().unwrap()[0].end, texts[0].text.len());
    }

    #[test]
    fn rows_fill_each_page_and_none_is_lost() {
        let pages = rows(23, &|run| run.len() <= 7);
        assert_eq!(pages, [0..7, 7..14, 14..21, 21..23]);
        assert_eq!(rows(2, &|_| false), [0..1, 1..2]);
        assert!(rows(0, &|_| true).is_empty());
    }
}

//! What goes on each page of the drawn library, on every reader there is.
use super::*;
use kobo_sdk::{DisplayMetrics, CLARA_BW_METRICS};

/// The room a place has on each size of reader, under the clock and over the
/// bar.
pub fn rooms() -> Vec<Room> {
    [
        (1072, 1448, 300),
        (758, 1024, 212),
        (1264, 1680, 300),
        (1404, 1872, 300),
        (1440, 1920, 300),
        (1404, 1872, 227),
    ]
    .into_iter()
    .map(|(width, height, dots)| {
        let metrics = DisplayMetrics::for_panel(width, height, dots, CLARA_BW_METRICS.text_scale);
        let under = metrics.status_band_height() + metrics.tenth_mm(120);
        Room::on(&metrics, u32::try_from(height - under).expect("a height"))
    })
    .collect()
}

/// Libraries of no books, one, three and many, with what is left to download
/// after them, and whether any of the books is the owner's own.
const LIBRARIES: [(usize, usize, bool); 8] = [
    (0, 9, false),
    (1, 8, false),
    (1, 9, true),
    (3, 9, true),
    (4, 0, true),
    (5, 0, true),
    (40, 9, true),
    (40, 0, true),
];

#[test]
fn every_book_is_on_one_page_and_nothing_on_a_page_covers_anything_else() {
    for room in rooms() {
        for (books, offered, own) in LIBRARIES {
            let stock = Stock {
                books,
                own,
                placed: books > 0,
                turns: false,
            };
            let order: Vec<usize> = (0..books + offered).collect();
            let pages = stock.pages(room, &order);
            let stock = stock.over(pages.len());
            assert_eq!(pages.concat(), order, "{room:?} {books}");
            // What turns the page is under all of it.
            let down = if pages.len() > 1 {
                Drawing::turned(room).y
            } else {
                room.down()
            };
            for (nth, page) in pages.iter().enumerate() {
                let guided = stock.guided(room, &pages, nth);
                let plan = stock.plan(room, page, nth == 0, guided);
                assert_eq!(plan.lead.is_some(), nth == 0);
                assert_eq!(plan.rows.len() + usize::from(nth == 0), page.len());
                let wide = |y, height| Part::new(EDGE, y, room.across - 2 * EDGE, height);
                let all: Vec<Part> = plan
                    .lead
                    .into_iter()
                    .chain(plan.rows)
                    .chain(plan.head.map(|y| wide(y, HEAD)))
                    .chain(plan.guide.map(|y| wide(y, GUIDE)))
                    .collect();
                for (nth, one) in all.iter().enumerate() {
                    assert!(
                        one.x >= EDGE
                            && one.x + one.width <= room.across - EDGE
                            && one.y >= TOP
                            && one.y + one.height <= down,
                        "{one:?} is off {room:?}, {down} down, with {books} books"
                    );
                    for other in &all[..nth] {
                        let apart = one.x + one.width <= other.x
                            || other.x + other.width <= one.x
                            || one.y + one.height <= other.y
                            || other.y + other.height <= one.y;
                        assert!(apart, "{one:?} is on {other:?} with {books} books");
                    }
                }
            }
        }
    }
}

#[test]
fn a_reader_with_nothing_of_its_owners_says_how_to_add_a_book_on_the_first_page() {
    for room in rooms() {
        for books in [0, 1] {
            let stock = Stock {
                books,
                own: false,
                placed: books > 0,
                turns: false,
            };
            let order: Vec<usize> = (0..9).collect();
            let pages = stock.pages(room, &order);
            let stock = stock.over(pages.len());
            assert!(pages[0].len() > 2, "{room:?}: {pages:?}");
            assert!(stock.guided(room, &pages, 0));
            assert!((1..pages.len()).all(|nth| !stock.guided(room, &pages, nth)));
        }
    }
}

#[test]
fn a_library_longer_than_a_page_says_how_to_add_a_book_after_the_last_one() {
    for room in rooms() {
        for count in 12..60 {
            let stock = Stock {
                books: count,
                own: true,
                placed: count > 0,
                turns: false,
            };
            let order: Vec<usize> = (0..count).collect();
            let pages = stock.pages(room, &order);
            let stock = stock.over(pages.len());
            let last = pages.len() - 1;
            assert!(
                pages.len() == 1 || stock.guided(room, &pages, last),
                "{room:?} {count}"
            );
        }
    }
}

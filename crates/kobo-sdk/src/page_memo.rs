//! Where the pages of a list fell, kept from one drawing of it to the next.
//!
//! An application paginates a list every time it draws one, because the
//! measuring depends on the panel, the text size and whatever stands over the
//! list, and asking again is the only way to be sure of all three. Asking
//! means wrapping every title and every summary the list holds, so turning
//! one page of a few hundred rows wrapped all of them, on a reader with one
//! slow core, to arrive at the folds it had arrived at a moment before.
//!
//! So the last few answers are kept here, each beside everything it was
//! measured from, and given again when all of that is the same. Nothing is
//! hashed: what is compared is the words themselves, so a list that differs
//! by one letter is measured afresh.

use kobo_ui::{DisplayMetrics, Face, FontSize, ProseArea, RowEdge, TextScale, Typography};
use std::cell::RefCell;

/// How many lists are remembered. A screen measures its list once or twice to
/// draw it and once more to turn its page, and a second list is often a tap
/// away.
const KEPT: usize = 4;

/// The most bytes of one list's words that are kept. A longer list is
/// measured every time, as it always was: the reader has little memory, and
/// this is held for as long as the application runs.
const LARGEST: usize = 256 * 1024;

/// The most bytes kept for all of them together.
const LARGEST_TOGETHER: usize = 512 * 1024;

/// Which paginator an answer came from, with whatever it was told besides the
/// rows. The same words come out differently beside a mark, a cover or a
/// rank.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Shape {
    Plain,
    Menu,
    Edges,
    Trailing,
    Ranked { highest: u16 },
    Covers,
    Sections,
}

/// What a measurement depends on that no paginator is handed: the type in
/// force on this thread, and the faces it is measured in.
///
/// The faces are told apart by what they say about a few characters. One is
/// Han, whose face an application can turn on after it has started, so a list
/// measured before that is not taken for one measured after it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Type {
    typography: Typography,
    text_scale: TextScale,
    reading_scale: TextScale,
    installed: bool,
    lacks: Option<char>,
    body: (i32, (i32, i32)),
    caption: (i32, (i32, i32)),
}

/// Characters the faces in use differ over.
const TELLING: &str = "Ag\u{6f22}";

impl Type {
    fn in_force() -> Self {
        let says = |size: FontSize| (size.line_height(), kobo_ui::measure_text(TELLING, size));
        Self {
            typography: kobo_ui::typography(),
            text_scale: kobo_ui::text_scale(),
            reading_scale: kobo_ui::reading_scale(),
            installed: kobo_ui::has_typesetter(),
            lacks: kobo_ui::undrawable_in(TELLING, Face::Text),
            body: says(FontSize::Body),
            caption: says(FontSize::Caption),
        }
    }
}

/// Everything one answer was measured from.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Asked {
    shape: Shape,
    metrics: DisplayMetrics,
    area: ProseArea,
    of: Type,
    words: Vec<u8>,
}

/// The rows of a list written one after another, so that two lists come out
/// the same only when they are the same. Each piece goes behind its length,
/// which keeps "ab" and "c" from reading as "a" and "bc".
struct Words {
    bytes: Vec<u8>,
    too_long: bool,
}

impl Words {
    fn text(&mut self, text: &str) {
        if self.too_long || self.bytes.len() + text.len() > LARGEST {
            self.too_long = true;
            return;
        }
        self.bytes.extend_from_slice(&text.len().to_le_bytes());
        self.bytes.extend_from_slice(text.as_bytes());
    }

    fn flag(&mut self, flag: bool) {
        self.bytes.push(u8::from(flag));
    }

    fn maybe(&mut self, text: Option<&str>) {
        self.flag(text.is_some());
        self.text(text.unwrap_or_default());
    }
}

struct Answer {
    asked: Asked,
    pages: Vec<Vec<usize>>,
}

thread_local! {
    /// The latest answer last.
    static ANSWERS: RefCell<Vec<Answer>> = const { RefCell::new(Vec::new()) };
}

/// The pages `measure` gives, or gave the last time everything it depends on
/// was as it is now.
fn remembered(
    shape: Shape,
    metrics: &DisplayMetrics,
    area: ProseArea,
    write: impl FnOnce(&mut Words),
    measure: impl FnOnce() -> Vec<Vec<usize>>,
) -> Vec<Vec<usize>> {
    let mut words = Words {
        bytes: Vec::new(),
        too_long: false,
    };
    write(&mut words);
    if words.too_long {
        return measure();
    }
    let asked = Asked {
        shape,
        metrics: *metrics,
        area,
        of: Type::in_force(),
        words: words.bytes,
    };
    let known = ANSWERS.with(|answers| {
        let mut answers = answers.borrow_mut();
        let at = answers.iter().position(|answer| answer.asked == asked)?;
        let answer = answers.remove(at);
        let pages = answer.pages.clone();
        answers.push(answer);
        Some(pages)
    });
    if let Some(pages) = known {
        return pages;
    }
    // Measured with nothing borrowed, so that a paginator which one day calls
    // another finds the answers free.
    let pages = measure();
    ANSWERS.with(|answers| {
        let mut answers = answers.borrow_mut();
        answers.push(Answer {
            asked,
            pages: pages.clone(),
        });
        while answers.len() > KEPT || held(&answers) > LARGEST_TOGETHER {
            answers.remove(0);
        }
    });
    pages
}

fn held(answers: &[Answer]) -> usize {
    answers.iter().map(|answer| answer.asked.words.len()).sum()
}

pub(crate) fn rows(
    rows: &[(&str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    remembered(
        Shape::Plain,
        metrics,
        area,
        |words| write_pairs(words, rows),
        || kobo_ui::paginate_rows(rows, metrics, area),
    )
}

pub(crate) fn rows_with_menu(
    rows: &[(&str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    remembered(
        Shape::Menu,
        metrics,
        area,
        |words| write_pairs(words, rows),
        || kobo_ui::paginate_rows_with_menu(rows, metrics, area),
    )
}

pub(crate) fn rows_with_edges(
    rows: &[(&str, &str, RowEdge<'_>)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    remembered(
        Shape::Edges,
        metrics,
        area,
        |words| {
            for (title, summary, edge) in rows {
                // Taken apart by name, so that a new kind of edge does not
                // compile until it is written down here.
                let RowEdge {
                    trailing,
                    menu,
                    button,
                    badge,
                } = *edge;
                words.text(title);
                words.text(summary);
                words.text(trailing);
                words.flag(menu);
                words.maybe(button);
                words.flag(badge);
            }
        },
        || kobo_ui::paginate_rows_with_edges(rows, metrics, area),
    )
}

pub(crate) fn rows_with_trailing(
    rows: &[(&str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    remembered(
        Shape::Trailing,
        metrics,
        area,
        |words| write_triples(words, rows),
        || kobo_ui::paginate_rows_with_trailing(rows, metrics, area),
    )
}

pub(crate) fn ranked_rows_with_trailing(
    rows: &[(&str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
    highest: u16,
) -> Vec<Vec<usize>> {
    remembered(
        Shape::Ranked { highest },
        metrics,
        area,
        |words| write_triples(words, rows),
        || kobo_ui::paginate_ranked_rows_with_trailing(rows, metrics, area, highest),
    )
}

pub(crate) fn cover_rows(
    rows: &[(&str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    remembered(
        Shape::Covers,
        metrics,
        area,
        |words| write_triples(words, rows),
        || kobo_ui::paginate_cover_rows(rows, metrics, area),
    )
}

pub(crate) fn rows_in_sections_with_trailing(
    rows: &[(Option<&str>, &str, &str, &str)],
    metrics: &DisplayMetrics,
    area: ProseArea,
) -> Vec<Vec<usize>> {
    remembered(
        Shape::Sections,
        metrics,
        area,
        |words| {
            for (section, title, summary, trailing) in rows {
                words.maybe(*section);
                words.text(title);
                words.text(summary);
                words.text(trailing);
            }
        },
        || kobo_ui::paginate_rows_in_sections_with_trailing(rows, metrics, area),
    )
}

fn write_pairs(words: &mut Words, rows: &[(&str, &str)]) {
    for (title, summary) in rows {
        words.text(title);
        words.text(summary);
    }
}

fn write_triples(words: &mut Words, rows: &[(&str, &str, &str)]) {
    for (title, summary, trailing) in rows {
        words.text(title);
        words.text(summary);
        words.text(trailing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppRunner, BannerLevel, BannerShape, Context, KoboApp, Position, ScreenBuilder};
    use kobo_ui::{with_reading_scale, with_text_scale, with_typography, CLARA_BW_METRICS};

    const TITLES: [&str; 6] = [
        "Feeds",
        "The Wren, the Robin and the Long Winter: notes from a garden kept for thirty years",
        "Hacker News",
        "A title long enough to go onto a second line beside anything at all at its edge",
        "\u{6f22}\u{5b57} and Latin in one title",
        "",
    ];
    const SUMMARIES: [&str; 5] = [
        "",
        "Three words here",
        "A summary that runs on past the end of the first line of the row, and says a little \
         more about the thing it is under than anybody needs to know",
        "12 notes",
        "Yesterday, and the day before that, and every day of the week as far back as it goes",
    ];

    fn forget() {
        ANSWERS.with(|answers| answers.borrow_mut().clear());
    }

    fn kept() -> usize {
        ANSWERS.with(|answers| answers.borrow().len())
    }

    fn area(metrics: &DisplayMetrics) -> ProseArea {
        metrics.prose_area(true, true)
    }

    /// A small generator of its own, so the lists are the same on every run.
    struct Dice(u64);
    impl Dice {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % limit as u64).expect("a small number")
        }
    }

    fn some_rows(dice: &mut Dice) -> Vec<(&'static str, &'static str)> {
        let count = dice.below(60);
        (0..count)
            .map(|_| {
                (
                    TITLES[dice.below(TITLES.len())],
                    SUMMARIES[dice.below(SUMMARIES.len())],
                )
            })
            .collect()
    }

    /// Every paginator is asked for a few hundred lists, each of them twice
    /// over with others between, and gives what the measuring gives.
    #[test]
    fn a_remembered_answer_is_the_one_measuring_would_give() {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        let mut lists = Vec::new();
        for _ in 0..12 {
            lists.push(some_rows(&mut dice));
        }
        for _ in 0..600 {
            let pairs = &lists[dice.below(lists.len())];
            let metrics = DisplayMetrics {
                text_scale: TextScale::STEPS[dice.below(3) * 4],
                ..CLARA_BW_METRICS
            };
            let mut room = area(&metrics);
            room.height -= [0, 90, 700][dice.below(3)];
            let value = ["", "7", "1,204 pages"][dice.below(3)];
            let triples: Vec<_> = pairs.iter().map(|(a, b)| (*a, *b, value)).collect();
            let edge = match dice.below(4) {
                0 => RowEdge::new(),
                1 => RowEdge::new().with_menu(),
                2 => RowEdge::new().with_button("Open").with_trailing(value),
                _ => RowEdge::new().with_badge(),
            };
            let edges: Vec<_> = pairs.iter().map(|(a, b)| (*a, *b, edge)).collect();
            let every = 1 + dice.below(5);
            let sections: Vec<_> = pairs
                .iter()
                .enumerate()
                .map(|(index, (a, b))| ((index % every == 0).then_some("Part"), *a, *b, value))
                .collect();
            let highest = [9, 99, 9_999][dice.below(3)];
            with_text_scale(metrics.text_scale, || {
                assert_eq!(
                    rows(pairs, &metrics, room),
                    kobo_ui::paginate_rows(pairs, &metrics, room)
                );
                assert_eq!(
                    rows_with_menu(pairs, &metrics, room),
                    kobo_ui::paginate_rows_with_menu(pairs, &metrics, room)
                );
                assert_eq!(
                    rows_with_edges(&edges, &metrics, room),
                    kobo_ui::paginate_rows_with_edges(&edges, &metrics, room)
                );
                assert_eq!(
                    rows_with_trailing(&triples, &metrics, room),
                    kobo_ui::paginate_rows_with_trailing(&triples, &metrics, room)
                );
                assert_eq!(
                    ranked_rows_with_trailing(&triples, &metrics, room, highest),
                    kobo_ui::paginate_ranked_rows_with_trailing(&triples, &metrics, room, highest)
                );
                assert_eq!(
                    cover_rows(&triples, &metrics, room),
                    kobo_ui::paginate_cover_rows(&triples, &metrics, room)
                );
                assert_eq!(
                    rows_in_sections_with_trailing(&sections, &metrics, room),
                    kobo_ui::paginate_rows_in_sections_with_trailing(&sections, &metrics, room)
                );
            });
            assert!(kept() <= KEPT);
        }
    }

    /// The pages `measure` gives when nothing has been kept.
    fn afresh(measure: impl FnOnce() -> Vec<Vec<usize>>) -> Vec<Vec<usize>> {
        forget();
        measure()
    }

    type Ask<'a> = Box<dyn Fn() -> Vec<Vec<usize>> + 'a>;

    /// For each thing an answer depends on: a list whose pages really do move
    /// when that one thing changes, asked for straight after the other.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one table of everything an answer depends on, best read in one place"
    )]
    fn changing_any_one_thing_a_list_is_measured_from_changes_the_answer_given() {
        const LONG: &str =
            "A title long enough to go onto a second line beside anything at all at its edge";
        const PADDED: &str = "Words that fill a line until there is hardly any left";
        let metrics = CLARA_BW_METRICS;
        let room = area(&metrics);
        let short = vec![("Short", "", ""); 40];
        let nearly = vec![(PADDED, "", ""); 40];
        let with = |index: usize, row: (&'static str, &'static str, &'static str)| {
            let mut rows = nearly.clone();
            for slot in rows.iter_mut().skip(index).step_by(2) {
                *slot = row;
            }
            rows
        };
        let trailing = |rows: Vec<(&'static str, &'static str, &'static str)>| -> Ask {
            Box::new(move || rows_with_trailing(&rows, &metrics, room))
        };
        let edged = |edge: RowEdge<'static>| -> Ask {
            Box::new(move || {
                let rows = vec![(PADDED, "", edge); 40];
                rows_with_edges(&rows, &metrics, room)
            })
        };
        let sectioned = |section: Option<&'static str>| -> Ask {
            Box::new(move || {
                rows_in_sections_with_trailing(&vec![(section, "Row", "", ""); 40], &metrics, room)
            })
        };
        let sized = |metrics: DisplayMetrics, room: ProseArea| -> Ask {
            Box::new(move || {
                with_text_scale(metrics.text_scale, || {
                    rows_with_trailing(&[(LONG, LONG, ""); 40], &metrics, room)
                })
            })
        };
        let larger = DisplayMetrics {
            text_scale: TextScale::Largest,
            ..metrics
        };
        let denser = DisplayMetrics {
            pixels_per_inch: metrics.pixels_per_inch * 2,
            ..metrics
        };
        let pairs: Vec<(&str, Ask, Ask)> = vec![
            (
                "a title",
                trailing(short.clone()),
                trailing(with(0, (LONG, "", ""))),
            ),
            (
                "a summary",
                trailing(short.clone()),
                trailing(vec![("Short", LONG, ""); 40]),
            ),
            (
                "a trailing value",
                trailing(nearly.clone()),
                trailing(vec![(PADDED, "", "1,204 pages"); 40]),
            ),
            (
                "one row more",
                trailing(short.clone()),
                trailing(vec![("Short", "", ""); 41]),
            ),
            (
                "a menu",
                edged(RowEdge::new()),
                edged(RowEdge::new().with_menu()),
            ),
            (
                "a button",
                edged(RowEdge::new()),
                edged(RowEdge::new().with_button("Open it now")),
            ),
            (
                "a badge",
                edged(RowEdge::new()),
                edged(RowEdge::new().with_badge()),
            ),
            (
                "the value at an edge",
                edged(RowEdge::new()),
                edged(RowEdge::new().with_trailing("1,204 pages")),
            ),
            ("a section", sectioned(None), sectioned(Some("Part"))),
            ("the text size", sized(metrics, room), sized(larger, room)),
            ("the density", sized(metrics, room), sized(denser, room)),
            (
                "the height left",
                sized(metrics, room),
                sized(
                    metrics,
                    ProseArea {
                        height: room.height / 2,
                        ..room
                    },
                ),
            ),
            (
                "the width left",
                sized(metrics, room),
                sized(
                    metrics,
                    ProseArea {
                        width: room.width / 2,
                        ..room
                    },
                ),
            ),
            (
                "the gap between rows",
                sized(metrics, room),
                sized(
                    metrics,
                    ProseArea {
                        gap: room.gap * 4,
                        ..room
                    },
                ),
            ),
        ];
        for (what, before, after) in &pairs {
            let first = afresh(before);
            let second = afresh(after);
            assert_ne!(first, second, "{what} does not move these pages");
            forget();
            for _ in 0..2 {
                assert_eq!(before(), first, "{what}");
                assert_eq!(after(), second, "{what}");
            }
            assert_eq!(kept(), 2, "{what}");
        }
    }

    /// The same words in another kind of list, where they have another width.
    #[test]
    fn each_kind_of_list_keeps_its_own_answer() {
        let metrics = CLARA_BW_METRICS;
        let room = area(&metrics);
        let words = "Words that fill a line until there is hardly any of it left";
        let pairs = vec![(words, words); 40];
        let triples = vec![(words, words, ""); 40];
        let ask = || {
            [
                rows(&pairs, &metrics, room),
                rows_with_menu(&pairs, &metrics, room),
                cover_rows(&triples, &metrics, room),
                ranked_rows_with_trailing(&triples, &metrics, room, 9),
            ]
        };
        forget();
        let first = ask();
        assert_eq!(kept(), 4);
        assert_eq!(ask(), first);
        assert_eq!(kept(), 4);
        forget();
        let _ = ranked_rows_with_trailing(&triples, &metrics, room, 9);
        let _ = ranked_rows_with_trailing(&triples, &metrics, room, 9_999);
        let _ = rows_with_trailing(&triples, &metrics, room);
        assert_eq!(kept(), 3);
    }

    /// Text size, book size, the edition of the type and the panel are asked
    /// about whether or not this list would come out differently for them.
    #[test]
    fn a_list_is_measured_again_when_the_type_in_force_is_another() {
        let metrics = CLARA_BW_METRICS;
        let room = area(&metrics);
        let list = [("One", "Two")];
        let ask = || {
            let _ = rows(&list, &metrics, room);
        };
        forget();
        ask();
        ask();
        assert_eq!(kept(), 1);
        with_text_scale(TextScale::Largest, ask);
        assert_eq!(kept(), 2);
        with_reading_scale(TextScale::Largest, ask);
        assert_eq!(kept(), 3);
        with_typography(Typography::Paperback, ask);
        assert_eq!(kept(), 4);
        let now = Type::in_force();
        assert_eq!(now, Type::in_force());
        assert_ne!(now, with_typography(Typography::Folio, Type::in_force));
    }

    #[test]
    fn rows_that_run_together_the_same_are_still_two_lists() {
        let written = |rows: &[(&str, &str)]| {
            let mut words = Words {
                bytes: Vec::new(),
                too_long: false,
            };
            write_pairs(&mut words, rows);
            words.bytes
        };
        let lists: [&[(&str, &str)]; 6] = [
            &[],
            &[("", "")],
            &[("ab", "c")],
            &[("a", "bc")],
            &[("abc", "")],
            &[("a", "b"), ("c", "")],
        ];
        for (index, one) in lists.iter().enumerate() {
            for (other_index, other) in lists.iter().enumerate() {
                assert_eq!(written(one) == written(other), index == other_index);
            }
        }
    }

    #[test]
    fn only_a_few_lists_are_kept_and_the_longest_ones_not_at_all() {
        let metrics = CLARA_BW_METRICS;
        let room = area(&metrics);
        forget();
        for index in 0..KEPT * 3 {
            let title = format!("List {index}");
            let _ = rows(&[(&title, "")], &metrics, room);
            assert!(kept() <= KEPT);
        }
        assert_eq!(kept(), KEPT);

        // One list too long to keep is measured and leaves the others alone.
        let long = "word ".repeat(LARGEST / 5 + 1);
        let measured = rows(&[(&long, "")], &metrics, room);
        assert_eq!(measured, vec![vec![0]]);
        assert_eq!(kept(), KEPT);

        // Lists that are each short enough push the oldest out between them.
        forget();
        for index in 0..KEPT {
            let title = format!("{index}{}", "word ".repeat(LARGEST / 5 - 100));
            let _ = rows(&[(&title, "")], &metrics, room);
            assert!(ANSWERS.with(|answers| held(&answers.borrow())) <= LARGEST_TOGETHER);
        }
        assert_eq!(kept(), 2);
    }

    struct Shows;
    impl KoboApp for Shows {
        fn on_start(&mut self, _context: &mut Context) {}
        fn on_action(&mut self, _context: &mut Context, _action: crate::ActionId) {}
    }

    /// What stands over a list reaches the answer through the room it leaves,
    /// so the public paginators are asked under one thing and then another.
    #[test]
    fn a_list_is_paged_for_what_stands_over_it_each_time() {
        let context = AppRunner::with_metrics(Shows, CLARA_BW_METRICS).context();
        // Rows of several heights, so that a little less room moves a fold.
        let list: Vec<_> = (0..120)
            .map(|n| (TITLES[n % 5], SUMMARIES[n % 4]))
            .collect();
        let heading = ScreenBuilder::new("s").top_bar("T").heading("Head").build();
        let bare = ScreenBuilder::new("s").top_bar("T").build();
        let banner = Some(BannerShape::new(
            BannerLevel::Error,
            "Subscriptions were not saved. The reader may be out of space, or the card may have \
             been taken out while they were being written.",
        ));
        let ask = |which: usize| match which {
            0 => context.paginate_rows(&list, false),
            1 => context.paginate_rows(&list, true),
            2 => context.paginate_rows_below_banner(&list, true, banner),
            3 => context.paginate_rows_under(&list, true, Position::AtTheFoot, &heading),
            4 => context.paginate_rows_under(&list, true, Position::AtTheFoot, &bare),
            _ => context.paginate_rows_under(&list, true, Position::Elsewhere, &bare),
        };
        let alone: Vec<_> = (0..6).map(|which| afresh(|| ask(which))).collect();
        assert_ne!(alone[0], alone[1]);
        assert_ne!(alone[1], alone[2]);
        assert_ne!(alone[3], alone[4]);
        forget();
        for _ in 0..3 {
            for (which, expected) in alone.iter().enumerate() {
                assert_eq!(&ask(which), expected);
                assert_eq!(&ask(which), expected);
            }
        }
    }
}

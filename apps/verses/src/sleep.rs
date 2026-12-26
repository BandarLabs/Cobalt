//! The month of poems left for the reader to show while it sleeps.
//!
//! The runtime sets one whole poem a day from this record when the owner has
//! picked that sleep screen, with Verses closed and Wi-Fi off. Nothing here
//! changes a screen of the app: Today keeps its own poem and its own order.
use super::sleep_order::ORDER;
use super::{Poem, CORPUS};
use kobo_sdk::sleep_page::{SleepEntry, SleepPage, MOST_ENTRIES};
use kobo_sdk::{Context, SleepScene};

/// The poem for `day`, counted on the reader's calendar. The day alone
/// decides it, so opening the app on any later date changes nothing already
/// promised for the days in between.
fn poem_on(day: i64) -> Option<Poem> {
    let count = i64::try_from(ORDER.len()).ok()?;
    let id = ORDER[usize::try_from(day.rem_euclid(count)).ok()?];
    CORPUS.iter().find(|poem| poem.id == id).copied()
}

fn entry(poem: Poem) -> SleepEntry {
    let stanzas: Vec<Vec<String>> = poem
        .stanzas
        .iter()
        .map(|lines| lines.iter().copied().map(curl).collect())
        .collect();
    SleepEntry::poem(
        &curl(poem.title),
        poem.author,
        &format!("{}, {}", curl(poem.source), poem.year),
        stanzas.iter().map(|lines| lines.iter().map(String::as_str)),
    )
}

/// A month of poems from `today` on.
fn page(today: i64) -> SleepPage {
    let mut page = SleepPage::new(SleepScene::Poem);
    for day in (today..).take(MOST_ENTRIES) {
        if let Some(poem) = poem_on(day) {
            page.add(day, entry(poem));
        }
    }
    page
}

/// Leaves the month from `today` on unless `stored` already holds it, which
/// it does every time after the first that the app is opened in a day.
pub(super) fn leave(context: &mut Context, stored: Option<&[u8]>, today: i64) {
    let page = page(today);
    if page.encode().as_deref() != stored {
        page.leave(context);
    }
}

/// Words that lose their beginning in verse. A mark before one of these is
/// the letter it stands for and not an opening quotation mark.
const CLIPPED: [&str; 14] = [
    "tis", "twas", "twere", "twill", "twould", "twixt", "tween", "neath", "gainst", "mid",
    "mongst", "fore", "em", "bout",
];

/// The shelf is typed with straight marks; a printed page has curled ones.
fn curl(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + 8);
    let mut before = ' ';
    for (at, mark) in line.char_indices() {
        let set = if mark == '\'' {
            let word: String = line[at + 1..]
                .chars()
                .take_while(|c| c.is_alphabetic())
                .flat_map(char::to_lowercase)
                .collect();
            // A lone letter is a clipped word too: "'T is", "there 's".
            let opens = (before.is_whitespace() || matches!(before, '“' | '(' | '—' | '-'))
                && word.chars().count() > 1
                && !CLIPPED.contains(&word.as_str());
            if opens {
                '‘'
            } else {
                '’'
            }
        } else {
            mark
        };
        out.push(set);
        before = mark;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{Command, DeskData, SleepMoment, StoreRequest};
    use kobo_ui::Surface;
    use std::collections::BTreeSet;

    fn moment(day: i64) -> SleepMoment {
        SleepMoment {
            unix: day * 86_400 + 3600,
            offset_minutes: 0,
        }
    }

    #[test]
    fn every_poem_in_the_order_is_on_the_shelf_once() {
        let mut seen = BTreeSet::new();
        for id in ORDER {
            assert!(seen.insert(id), "{id} is in the order twice");
            assert!(CORPUS.iter().any(|poem| poem.id == id), "{id} is not here");
        }
    }

    #[test]
    fn no_poet_comes_back_within_a_week_even_where_the_order_starts_again() {
        let count = i64::try_from(ORDER.len()).unwrap();
        for day in 20_000..20_000 + count {
            let poet = poem_on(day).unwrap().author;
            for later in 1..7 {
                assert_ne!(poem_on(day + later).unwrap().author, poet, "day {day}");
            }
        }
    }

    #[test]
    fn the_longest_and_the_widest_poems_are_set_whole() {
        let mut poems: Vec<Poem> = (0..i64::try_from(ORDER.len()).unwrap())
            .filter_map(poem_on)
            .collect();
        let widest = |poem: &Poem| poem.lines().map(|line| line.chars().count()).max();
        poems.sort_by_key(|poem| std::cmp::Reverse(poem.line_count()));
        let mut checked: Vec<Poem> = poems[..16].to_vec();
        poems.sort_by_key(|poem| std::cmp::Reverse(widest(poem)));
        checked.extend(&poems[..8]);

        let at = moment(20_812);
        let mut calendar = Surface::new(1072, 1448);
        SleepScene::MoonsPaper.draw(&mut calendar, false, at, None);
        for poem in checked {
            let mut page = SleepPage::new(SleepScene::Poem);
            page.add(20_812, entry(poem));
            let record = String::from_utf8(page.encode().unwrap()).unwrap();
            let mut data = DeskData::default();
            assert!(data.take_page(SleepScene::Poem, &record, at), "{}", poem.id);
            let mut panel = Surface::new(1072, 1448);
            SleepScene::Poem.draw_with(&mut panel, false, at, None, &data);
            assert!(panel.pixels != calendar.pixels, "{} is not set", poem.id);
        }
    }

    #[test]
    fn a_month_is_left_once_a_day_and_is_read_by_the_runtime_to_its_end() {
        let mut context = Context::default();
        leave(&mut context, None, 20_812);
        let left = context
            .take_commands()
            .into_iter()
            .find_map(|command| match command {
                Command::Store(StoreRequest::Save { key, value }) if key == SleepPage::KEY => {
                    Some(value)
                }
                _ => None,
            })
            .expect("a record was left");
        let record = String::from_utf8(left.clone()).unwrap();
        for day in 20_812..20_843 {
            assert!(DeskData::default().take_page(SleepScene::Poem, &record, moment(day)));
        }
        assert_eq!(record.matches("\nday\t").count(), MOST_ENTRIES);

        leave(&mut context, Some(&left), 20_812);
        assert!(context.take_commands().is_empty(), "written twice in a day");
        leave(&mut context, Some(&left), 20_813);
        assert!(!context.take_commands().is_empty());
    }

    #[test]
    fn a_straight_mark_is_curled_the_way_a_printer_would() {
        for (typed, set) in [
            ("'Tell me, thou bonny bird,", "‘Tell me, thou bonny bird,"),
            ("When shall I marry me?'", "When shall I marry me?’"),
            (
                "And oh, 'tis true, 'tis true.",
                "And oh, ’tis true, ’tis true.",
            ),
            ("'T is the seal, despair,", "’T is the seal, despair,"),
            ("Then there 's a pair of us,", "Then there ’s a pair of us,"),
            ("'Fore damask roses.", "’Fore damask roses."),
            ("Of a' the airts", "Of a’ the airts"),
            (
                "Till 'Cherry-ripe' themselves",
                "Till ‘Cherry-ripe’ themselves",
            ),
        ] {
            assert_eq!(curl(typed), set);
        }
    }
}

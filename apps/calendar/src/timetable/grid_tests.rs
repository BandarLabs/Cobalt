use super::*;
use crate::timetable::csv;
use crate::timetable::table::Turn;
use kobo_ics::Moment;
use kobo_ui::{with_text_scale, TextScale, CLARA_BW_METRICS};

const MAYA: &str = include_str!("../../fixtures/maya.csv");
const ROSTER: &str = include_str!("../../fixtures/roster.csv");

fn day(day: u8) -> Day {
    Day::new(2026, 12, day).expect("a real day")
}

fn table(text: &str) -> Table {
    let mut table = Table {
        entries: csv::read(text).expect("a timetable").entries,
        rota: Some(day(14)),
        ..Table::default()
    };
    table.sort();
    table
}

fn drawn(table: &Table, start: Day, metrics: DisplayMetrics) -> (Drawing, Room) {
    let room = Room {
        width: metrics.readable_width(),
        height: metrics.height * 7 / 10,
        gap: metrics.tenth_mm(10),
    };
    let now = Moment {
        day: day(16),
        minute: 9 * 60,
    };
    let present = table.present(now, 0);
    let days = table.columns(start);
    let week = Week {
        table,
        days: &days,
        today: now.day,
        present: &present,
        first: 0,
        twelve: false,
    };
    (draw(&week, room, metrics), room)
}

#[test]
fn the_whole_week_fits_its_page_at_every_text_size() {
    let _ = kobo_text::install(CLARA_BW_METRICS);
    for scale in TextScale::STEPS {
        for (width, height) in [(1072, 1448), (1264, 1680)] {
            let metrics = DisplayMetrics {
                width,
                height,
                text_scale: scale,
                ..CLARA_BW_METRICS
            };
            for (text, start) in [(MAYA, 14), (ROSTER, 14), (ROSTER, 21)] {
                let (drawing, room) =
                    with_text_scale(scale, || drawn(&table(text), day(start), metrics));
                let strips = &drawing.strips;
                let gaps = room.gap * i32::try_from(strips.len() - 1).unwrap();
                let height: i32 = strips.iter().map(Strip::height).sum();
                assert!(height + gaps <= room.height, "{scale:?}");
                assert!(strips.len() > 1, "{scale:?}");
                assert_eq!(drawing.crowded, None);
                for strip in strips {
                    assert!(strip.height() <= metrics.height / 3);
                    assert_mostly_paper(strip);
                    assert!(strip.links.len() >= 5);
                }
                let head = &strips[0];
                let least = u32::try_from(metrics.touch_target_minimum()).unwrap();
                assert!(head
                    .links
                    .iter()
                    .all(|link| link.width >= least && link.height >= least));
            }
        }
    }
}

/// With less paper than this the reader takes a strip for a photograph and
/// leaves it white on a dark screen.
fn assert_mostly_paper(strip: &Strip) {
    let pixels = &strip.surface.pixels;
    let paper = pixels.iter().filter(|grey| **grey >= 224).count();
    assert!(paper * 100 >= pixels.len() * 85);
}

#[test]
fn things_at_the_same_time_stand_side_by_side() {
    let entry = |start: u16, end: u16| Entry::new(0, (start, end), "Shift", "", Turn::Every);
    let entries = [
        entry(540, 660),
        entry(600, 720),
        entry(660, 780),
        entry(780, 840),
    ];
    let listed: Vec<(usize, &Entry)> = entries.iter().enumerate().collect();
    let (placed, crowded) = side_by_side(&listed);
    let lanes: Vec<(usize, usize)> = placed.iter().map(|one| (one.lane, one.lanes)).collect();
    assert_eq!(lanes, [(0, 2), (1, 2), (0, 2), (0, 1)]);
    assert!(!crowded);
}

#[test]
fn a_fourth_thing_at_the_same_time_is_reported_and_not_dropped_in_silence() {
    let entry = Entry::new(0, (540, 600), "Shift", "", Turn::Every);
    let entries: Vec<(usize, &Entry)> = (0..4).map(|index| (index, &entry)).collect();
    let (placed, crowded) = side_by_side(&entries);
    assert_eq!(placed.len(), 3);
    assert!(crowded);
}

#[test]
fn one_lesson_alone_is_not_drawn_as_tall_as_the_page() {
    let metrics = CLARA_BW_METRICS;
    assert_eq!(enough(&[(540, 600)], 40, metrics), metrics.tenth_mm(250));
    // A school day is still worth more than any page has.
    assert!(enough(&[(530, 900)], 40, metrics) > metrics.height);
    // Short things need room for their words whatever the clock says.
    assert_eq!(enough(&[(540, 545), (545, 550)], 40, metrics), 240);
}

use super::*;
use kobo_ics::{Calendar, Clock};
use kobo_sdk::clock::{learn_time_format, TimeFormat};
use kobo_ui::{with_text_scale, TextScale, CLARA_BW_METRICS};

const FAMILY: &str = include_str!("../fixtures/family.ics");

fn date(month: u8, day: u8) -> Day {
    Day::new(2026, month, day).expect("a real day")
}

/// Runs a check at every text size on a six inch and a seven inch panel, with
/// times written both ways.
///
/// The coarser six inch panels are the same size in millimetres, and every
/// measure here is a physical one. They cannot be added, because type is
/// opened at one density for the whole test process.
fn on_every_panel(check: impl Fn(DisplayMetrics)) {
    for format in [TimeFormat::Hours12, TimeFormat::Hours24] {
        learn_time_format(format);
        for scale in TextScale::STEPS {
            for (width, height) in [(1072, 1448), (1264, 1680)] {
                let metrics = DisplayMetrics {
                    width,
                    height,
                    text_scale: scale,
                    ..CLARA_BW_METRICS
                };
                with_text_scale(scale, || check(metrics));
            }
        }
    }
}

fn install() {
    let _ = kobo_text::install(CLARA_BW_METRICS);
}

fn family(from: Day, to: Day) -> Agenda {
    let calendar = Calendar::read(FAMILY).expect("the calendar in the fixtures");
    Agenda::gather([(1, &calendar)], (from, to), &Clock::fixed(0))
}

fn look(metrics: DisplayMetrics) -> Look<'static> {
    Look {
        metrics,
        now: Moment {
            day: date(12, 16),
            minute: 15 * 60 + 40,
        },
        calendar: &|_| None,
        lessons: &|_| Vec::new(),
        only_lessons: false,
    }
}

fn room(metrics: DisplayMetrics) -> Room {
    Room {
        width: metrics.readable_width(),
        height: metrics.height * 7 / 10,
        gap: metrics.tenth_mm(10),
    }
}

fn height(strips: &[Strip], gap: i32) -> i32 {
    strips.iter().map(|strip| strip.height() + gap).sum::<i32>() - gap
}

/// With less paper than this the reader takes a strip for a photograph and
/// leaves it white on a dark screen.
fn is_mostly_paper(strip: &Strip) -> bool {
    let pixels = &strip.surface.pixels;
    let paper = pixels.iter().filter(|grey| **grey >= 224).count();
    paper * 100 >= pixels.len() * 85
}

fn assert_tappable(strips: &[Strip], metrics: DisplayMetrics) {
    for strip in strips {
        let size = (
            u32::try_from(strip.width()).unwrap(),
            u32::try_from(strip.height()).unwrap(),
        );
        for link in &strip.links {
            assert!(link.fits(size));
            let least = u32::try_from(metrics.touch_target_minimum()).unwrap();
            assert!(link.width >= least && link.height >= least, "{metrics:?}");
        }
    }
}

#[test]
fn a_week_fills_its_page_exactly_and_every_day_can_be_tapped() {
    install();
    on_every_panel(|metrics| {
        let agenda = family(date(12, 14), date(12, 20));
        let room = room(metrics);
        let strips = week(&agenda, date(12, 14), room, &look(metrics));
        assert_eq!(strips.len(), 7);
        assert_eq!(height(&strips, room.gap), room.height);
        assert!(strips.iter().all(|strip| strip.links.len() == 1));
        assert!(strips.iter().all(is_mostly_paper));
        assert_tappable(&strips, metrics);
    });
}

#[test]
fn a_month_fills_its_page_exactly_and_has_a_tap_for_each_day() {
    install();
    on_every_panel(|metrics| {
        let agenda = family(date(11, 30), date(12, 31).add(10));
        let room = room(metrics);
        let strips = month(&agenda, date(12, 1), 0, room, &look(metrics));
        assert_eq!(strips.len(), 6);
        assert_eq!(height(&strips, room.gap), room.height);
        assert!(strips[1..].iter().all(|strip| strip.links.len() == 7));
        assert!(strips.iter().all(is_mostly_paper));
        assert_tappable(&strips, metrics);
    });
}

#[test]
fn a_month_begins_with_the_week_its_first_day_is_in() {
    // February 2027 begins on a Monday and has exactly four weeks.
    let february = Day::new(2027, 2, 11).expect("a real day");
    assert_eq!(month_grid(february, 0), (february.month_start(), 4));
    assert_eq!(month_grid(february, 6).1, 5);
    let (from, weeks) = month_grid(date(8, 1), 0);
    assert_eq!((from, weeks), (date(7, 27), 6));
}

#[test]
fn a_long_day_goes_over_pages_and_none_is_too_tall() {
    install();
    on_every_panel(|metrics| {
        let mut text = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n");
        for hour in 0..24 {
            text += &format!(
                "BEGIN:VEVENT\r\nUID:{hour}\r\nDTSTART:20261216T{hour:02}0000\r\nDTEND:20261216T{hour:02}4500\r\nSUMMARY:A meeting with a title long enough to need a second line on a small page\r\nLOCATION:Room {hour}\r\nEND:VEVENT\r\n"
            );
        }
        text += "END:VCALENDAR\r\n";
        let calendar = Calendar::read(&text).expect("a calendar");
        let day_of = date(12, 16);
        let agenda = Agenda::gather(
            [(1, &calendar)],
            (day_of, day_of.add(AHEAD)),
            &Clock::fixed(0),
        );
        let room = room(metrics);
        let numbered = Room {
            height: room.height - metrics.touch_target_minimum(),
            ..room
        };
        let pages = day(&agenda, day_of, room, numbered, &look(metrics));
        assert!(pages.len() > 1);
        assert_eq!(pages.iter().map(Vec::len).sum::<usize>(), 24);
        for page in &pages {
            assert!(height(page, room.gap) <= numbered.height);
            assert_tappable(page, metrics);
        }
    });
}

#[test]
fn a_quiet_day_goes_on_to_the_days_after_it() {
    install();
    let metrics = CLARA_BW_METRICS;
    let today = date(12, 16);
    let agenda = family(today, today.add(AHEAD));
    let room = room(metrics);
    let pages = day(&agenda, today, room, room, &look(metrics));
    assert_eq!(pages.len(), 1);
    assert!(height(&pages[0], room.gap) <= room.height);
    let actions: Vec<ActionId> = pages[0]
        .iter()
        .flat_map(|strip| strip.links.iter().map(|link| link.action))
        .collect();
    assert_eq!(actions[0], event_action(0));
    assert!(actions.contains(&day_action(today.add(1))));
}

#[test]
fn a_day_with_nothing_on_says_so_instead_of_staying_blank() {
    install();
    let metrics = CLARA_BW_METRICS;
    let nothing = Agenda::gather([], (date(3, 1), date(3, 15)), &Clock::fixed(0));
    let pages = day(
        &nothing,
        date(3, 1),
        room(metrics),
        room(metrics),
        &look(metrics),
    );
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].len(), 1);
    assert!(pages[0][0].surface.pixels.iter().any(|grey| *grey < 64));
}

fn school(day: Day) -> Vec<Lessons> {
    let lines = (0..14).map(|at| Lesson {
        start: 480 + 30 * at,
        end: 510 + 30 * at,
        what: "Religious studies and philosophy, Large meeting room 9".to_owned(),
        is_now: day == date(12, 16) && at == 3,
    });
    if day.weekday() < 5 {
        vec![Lessons {
            id: 1,
            name: "Maya, week A".to_owned(),
            lines: lines.collect(),
        }]
    } else {
        Vec::new()
    }
}

#[test]
fn a_timetable_stands_under_the_events_and_goes_over_pages_with_them() {
    install();
    on_every_panel(|metrics| {
        let today = date(12, 16);
        let agenda = family(today, today.add(AHEAD));
        let room = room(metrics);
        let numbered = Room {
            height: room.height - metrics.touch_target_minimum(),
            ..room
        };
        let look = Look {
            lessons: &school,
            ..look(metrics)
        };
        let pages = day(&agenda, today, room, numbered, &look);
        let strips: Vec<&Strip> = pages.iter().flatten().collect();
        let actions: Vec<ActionId> = strips
            .iter()
            .flat_map(|strip| strip.links.iter().map(|link| link.action))
            .collect();
        let events = agenda.on(today).len();
        assert!(actions[..events]
            .iter()
            .zip(0..)
            .all(|(action, at)| *action == event_action(at)));
        assert_eq!(actions[events], lessons_action(1));
        for page in &pages {
            assert!(height(page, room.gap) <= room.height);
            assert_tappable(page, metrics);
        }
        // A strip too tall or too full would stay white on a dark screen.
        assert!(strips
            .iter()
            .all(|strip| strip.height() <= metrics.height / 3));
        assert!(strips.iter().all(|strip| is_mostly_paper(strip)));
    });
}

#[test]
fn a_day_ahead_gives_a_timetable_one_line_beside_events_and_all_of_it_alone() {
    install();
    let metrics = CLARA_BW_METRICS;
    let room = room(metrics);
    let sunday = date(12, 20);
    let strips = |agenda: &Agenda, only_lessons| {
        let look = Look {
            lessons: &school,
            only_lessons,
            ..look(metrics)
        };
        day(agenda, sunday, room, room, &look).swap_remove(0)
    };
    // The heights of what the page has for the day after its own.
    let monday = |strips: &[Strip]| -> Vec<i32> {
        let action = Some(day_action(sunday.add(1)));
        strips
            .iter()
            .filter(|strip| strip.links.first().map(|link| link.action) == action)
            .map(Strip::height)
            .collect()
    };
    let with_events = strips(&family(sunday, sunday.add(AHEAD)), false);
    // The heading, the holidays, the walk and one line for the timetable.
    assert_eq!(monday(&with_events).len(), 4);
    let nothing = Agenda::gather([], (sunday, sunday.add(AHEAD)), &Clock::fixed(0));
    let alone = monday(&strips(&nothing, true));
    assert!(alone.iter().sum::<i32>() > metrics.height / 3);
    // Beside calendars a day is listed for its events and not for lessons.
    assert!(monday(&strips(&nothing, false)).is_empty());
}

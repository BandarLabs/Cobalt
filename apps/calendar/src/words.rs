//! Dates and times as the calendar writes them.

use kobo_ics::{Day, Event, Moment};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

pub fn month(day: Day) -> &'static str {
    MONTHS[usize::from(day.month.clamp(1, 12) - 1)]
}

pub fn weekday(day: Day) -> &'static str {
    day_name(day.weekday())
}

/// The name of a day of the week, 0 for Monday.
pub fn day_name(weekday: u8) -> &'static str {
    DAYS[usize::from(weekday.min(6))]
}

/// The first three letters, for a column too narrow for the name.
pub fn short(name: &str) -> &str {
    name.get(..3).unwrap_or(name)
}

/// "Friday 25 December", with the year when it is not `today`'s.
pub fn date(day: Day, today: Day) -> String {
    let year = if day.year == today.year {
        String::new()
    } else {
        format!(" {}", day.year)
    };
    format!("{} {} {}{year}", weekday(day), day.day, month(day))
}

/// The same date in fewer and fewer words, for a title with little room.
pub fn dates(day: Day, today: Day) -> Vec<String> {
    let year = if day.year == today.year {
        String::new()
    } else {
        format!(" {}", day.year)
    };
    let name = short(weekday(day));
    let brief = short(month(day));
    vec![
        date(day, today),
        format!("{name} {} {}{year}", day.day, month(day)),
        format!("{name} {} {brief}{year}", day.day),
        format!("{} {brief}{year}", day.day),
    ]
}

/// The days of a week in fewer and fewer words.
pub fn weeks(first: Day) -> Vec<String> {
    let last = first.add(6);
    let end = format!("{} {}", last.day, short(month(last)));
    let brief = if first.month == last.month {
        format!("{} to {end}", first.day)
    } else {
        format!("{} {} to {end}", first.day, short(month(first)))
    };
    vec![week(first), format!("{brief} {}", last.year), brief]
}

/// "14 to 20 December 2026", in as few words as the week allows.
pub fn week(first: Day) -> String {
    let last = first.add(6);
    let end = format!("{} {} {}", last.day, month(last), last.year);
    if first.year != last.year {
        format!(
            "{} {} {} to {} {} {}",
            first.day,
            short(month(first)),
            first.year,
            last.day,
            short(month(last)),
            last.year
        )
    } else if first.month != last.month {
        format!("{} {} to {end}", first.day, month(first))
    } else {
        format!("{} to {end}", first.day)
    }
}

pub fn month_and_year(day: Day) -> String {
    format!("{} {}", month(day), day.year)
}

/// A month in fewer and fewer words.
pub fn months(day: Day) -> Vec<String> {
    let brief = format!("{} {}", short(month(day)), day.year);
    vec![month_and_year(day), brief]
}

pub fn time(at: Moment, twelve: bool) -> String {
    clock(at.minute, twelve)
}

/// A time of day on a 24-hour or a 12-hour clock.
///
/// In a timetable the count of minutes goes on past midnight, so that a night
/// shift has an end after its start. It is written as the clock shows it.
pub fn clock(minute: u16, twelve: bool) -> String {
    let (hour, minute) = (minute / 60 % 24, minute % 60);
    if twelve {
        let half = if hour < 12 { "am" } else { "pm" };
        let hour = match hour % 12 {
            0 => 12,
            hour => hour,
        };
        format!("{hour}:{minute:02} {half}")
    } else {
        format!("{hour:02}:{minute:02}")
    }
}

/// What stands beside an event on the page for one of its days: when it
/// begins, and under that when it ends.
pub fn beside(event: &Event, day: Day, twelve: bool) -> (String, String) {
    let begins = event.start.day == day;
    let ends = event.last_day() == day;
    if event.all_day || (!begins && !ends) {
        return ("All day".to_owned(), String::new());
    }
    if !begins {
        return ("Until".to_owned(), time(event.end, twelve));
    }
    let end = if event.end > event.start && ends {
        time(event.end, twelve)
    } else {
        String::new()
    };
    (time(event.start, twelve), end)
}

/// When an event is, in full, for the event's own page.
pub fn when(event: &Event, today: Day, twelve: bool) -> String {
    let first = date(event.start.day, today);
    let last = event.last_day();
    if event.all_day {
        return if last == event.start.day {
            format!("{first}, all day")
        } else {
            format!("{first} to {}", date(last, today))
        };
    }
    let start = time(event.start, twelve);
    let end = time(event.end, twelve);
    if event.end <= event.start {
        format!("{first}, {start}")
    } else if last == event.start.day {
        format!("{first}, {start} to {end}")
    } else {
        format!("{first}, {start} to {}, {end}", date(event.end.day, today))
    }
}

/// When a copy was made: "today at 07:40", "on 3 December at 09:10".
pub fn copied(at: Moment, today: Day, twelve: bool) -> String {
    let time = time(at, twelve);
    match at.day.days_until(today) {
        0 => format!("today at {time}"),
        1 => format!("yesterday at {time}"),
        _ if at.day.year == today.year => {
            format!("on {} {} at {time}", at.day.day, month(at.day))
        }
        _ => format!("on {} {} {}", at.day.day, month(at.day), at.day.year),
    }
}

/// Words from a calendar, as the reader's type can show them.
///
/// People put small pictures in the titles of their events. The type has none
/// of them, and a row of empty boxes in front of a birthday says less than
/// nothing, so they are left out. A letter the type lacks keeps its box,
/// because there the owner should see that something is missing.
pub fn drawable(text: &str) -> String {
    let shown = kobo_sdk::drawable(text);
    if matches!(shown, std::borrow::Cow::Borrowed(_)) {
        return text.to_owned();
    }
    let kept: String = text
        .chars()
        .zip(shown.chars())
        .filter(|(written, shown)| written == shown || written.is_alphanumeric())
        .map(|(_, shown)| shown)
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    if kept.is_empty() {
        shown.into_owned()
    } else {
        kept
    }
}

pub fn count(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u8, day: u8) -> Day {
        Day::new(year, month, day).expect("a real day")
    }

    fn at(on: Day, hour: u16, minute: u16) -> Moment {
        Moment {
            day: on,
            minute: hour * 60 + minute,
        }
    }

    fn event(start: Moment, end: Moment, all_day: bool) -> Event {
        Event {
            uid: String::new(),
            title: "Dentist".to_owned(),
            location: String::new(),
            notes: String::new(),
            start,
            end,
            all_day,
        }
    }

    #[test]
    fn a_date_names_its_year_only_when_it_is_another_one() {
        let today = day(2026, 12, 25);
        assert_eq!(date(today, today), "Friday 25 December");
        assert_eq!(date(day(2027, 1, 4), today), "Monday 4 January 2027");
    }

    #[test]
    fn a_week_is_named_in_as_few_words_as_it_allows() {
        assert_eq!(week(day(2026, 12, 14)), "14 to 20 December 2026");
        assert_eq!(week(day(2026, 11, 30)), "30 November to 6 December 2026");
        assert_eq!(week(day(2026, 12, 28)), "28 Dec 2026 to 3 Jan 2027");
    }

    #[test]
    fn both_clocks_write_midnight_and_noon_the_usual_way() {
        let on = day(2026, 1, 1);
        assert_eq!(time(at(on, 0, 5), false), "00:05");
        assert_eq!(time(at(on, 0, 5), true), "12:05 am");
        assert_eq!(time(at(on, 12, 0), true), "12:00 pm");
        assert_eq!(time(at(on, 23, 59), true), "11:59 pm");
        assert_eq!(clock(24 * 60, false), "00:00");
        assert_eq!(clock(30 * 60, false), "06:00");
    }

    #[test]
    fn a_picture_in_a_name_is_left_out_and_the_words_stay() {
        // Without a typeface there is nothing to say which letters it lacks.
        let _ = kobo_text::install(kobo_ui::CLARA_BW_METRICS);
        assert_eq!(drawable("Maths"), "Maths");
        assert_eq!(drawable("\u{1f3a8} Art"), "Art");
    }

    #[test]
    fn an_event_over_midnight_says_what_is_true_of_each_day() {
        let first = day(2026, 12, 31);
        let party = event(at(first, 21, 0), at(first.add(1), 2, 0), false);
        assert_eq!(
            beside(&party, first, false),
            ("21:00".to_owned(), String::new())
        );
        assert_eq!(
            beside(&party, first.add(1), false),
            ("Until".to_owned(), "02:00".to_owned())
        );
        assert_eq!(
            when(&party, first, false),
            "Thursday 31 December, 21:00 to Friday 1 January 2027, 02:00"
        );
    }

    #[test]
    fn an_event_ending_at_midnight_ends_on_its_own_day() {
        let first = day(2026, 6, 1);
        let film = event(at(first, 22, 0), at(first.add(1), 0, 0), false);
        assert_eq!(
            beside(&film, first, false),
            ("22:00".to_owned(), "00:00".to_owned())
        );
        assert_eq!(when(&film, first, false), "Monday 1 June, 22:00 to 00:00");
    }

    #[test]
    fn a_whole_day_in_the_middle_of_a_long_event_is_all_day() {
        let first = day(2026, 6, 1);
        let trip = event(at(first, 9, 0), at(first.add(3), 17, 0), false);
        assert_eq!(beside(&trip, first.add(1), false).0, "All day");
        let holiday = event(at(first, 0, 0), at(first.add(4), 23, 59), true);
        assert_eq!(
            when(&holiday, first, false),
            "Monday 1 June to Friday 5 June"
        );
    }

    #[test]
    fn a_copy_is_dated_from_today() {
        let today = day(2026, 12, 25);
        assert_eq!(copied(at(today, 7, 40), today, false), "today at 07:40");
        assert_eq!(
            copied(at(today.add(-1), 18, 2), today, true),
            "yesterday at 6:02 pm"
        );
        assert_eq!(
            copied(at(day(2026, 12, 3), 9, 10), today, false),
            "on 3 December at 09:10"
        );
        assert_eq!(
            copied(at(day(2025, 12, 3), 9, 10), today, false),
            "on 3 December 2025"
        );
    }
}

//! The rules, checked against what other people have published.
//!
//! `fixtures/` holds the Prayer Book's own tables of Easter Day and of the
//! movable feasts, and what an independent church calendar on the web gave
//! for several thousand dates. The README says where each came from.

use crate::cal::{advent, easter, feasts, observe, Day, Slot};
use crate::cite::{psalms, Citation, Psalm};
use crate::keep::{Kept, Place, Settings};
use crate::lectionary::{appointed, key, row, Office, Sharing};
use crate::names::{eve, standing, title};
use crate::office::compose;
use crate::texts;
use kobo_doc::{Block, Document};
use kobo_read::Memory;
use std::collections::BTreeSet;

fn on(year: i32, month: u8, day: u8) -> Day {
    Day::new(year, month, day).expect("a real date")
}

/// "2026-12-25" and "12-25" with a year already in hand.
fn dated(text: &str) -> Day {
    let mut parts = text.split('-');
    let mut next = || parts.next().expect("a part of a date");
    let year = next().parse().expect("a year");
    let month = next().parse().expect("a month");
    on(year, month, next().parse().expect("a day"))
}

fn rows(text: &'static str) -> impl Iterator<Item = &'static str> {
    text.lines().filter(|line| !line.starts_with('#'))
}

/// A citation or a list of psalms with everything but its figures, letters
/// and joins taken out, so that two houses' spacing and brackets agree.
fn bare(text: &str) -> String {
    text.replace(['\u{2013}', '-'], "_")
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '|'))
        .collect()
}

fn plain_text(document: &Document) -> String {
    document
        .blocks
        .iter()
        .filter_map(Block::text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_date_survives_being_counted_and_named_again() {
    let mut day = on(1980, 1, 1);
    let mut weekday = day.weekday();
    assert_eq!(day.weekday_name(), "Tuesday");
    while day < on(2199, 12, 31) {
        let (year, month, date) = day.date();
        assert_eq!(Day::new(year, month, date), Some(day));
        assert_eq!(day.weekday(), weekday);
        day = day.plus(1);
        weekday = (weekday + 1) % 7;
    }
    assert_eq!(Day::new(2100, 2, 29), None);
    assert_eq!(Day::new(2026, 13, 1), None);
    assert!(Day::new(2028, 2, 29).is_some());
    assert_eq!(on(2199, 12, 31).moved(1), on(2199, 12, 31));
}

#[test]
fn easter_falls_where_the_books_own_table_puts_it() {
    let mut years = 0;
    for line in rows(include_str!("../fixtures/book_easter.txt")) {
        let numbers: Vec<i32> = line
            .split(' ')
            .map(|number| number.parse().expect("a number"))
            .collect();
        let (year, month, day) = easter(numbers[0]).date();
        assert_eq!(
            vec![year, i32::from(month), i32::from(day)],
            numbers,
            "Easter Day in {year}"
        );
        years += 1;
    }
    assert_eq!(years, 110);
}

#[test]
fn the_movable_feasts_fall_where_the_books_own_table_puts_them() {
    let mut years = 0;
    for line in rows(include_str!("../fixtures/book_movable.txt")) {
        let fields: Vec<&str> = line.split(' ').collect();
        let year: i32 = fields[0].parse().expect("a year");
        let day = |field: &str| dated(&format!("{year}-{field}"));
        let sundays: u8 = fields[1].parse().expect("a count of Sundays");
        let ash = day(fields[2]);
        assert_eq!(observe(ash).morning, Slot::LastEpiphany(3), "{year}");
        // The last of them has a name of its own, and the one before it is
        // numbered.
        assert_eq!(
            observe(ash.plus(-10)).morning,
            Slot::Epiphany(sundays - 1, 0),
            "{year}"
        );
        assert_eq!(
            observe(day(fields[3])).morning,
            Slot::ASCENSION_DAY,
            "{year}"
        );
        let pentecost = day(fields[4]);
        assert_eq!(observe(pentecost).morning, Slot::Pentecost, "{year}");
        let proper: u8 = fields[5].parse().expect("a Proper");
        assert_eq!(
            observe(pentecost.plus(14)).morning,
            Slot::Proper(proper, 0),
            "{year}"
        );
        assert_eq!(advent(year), day(fields[6]), "{year}");
        assert_eq!(
            observe(day(fields[6]).plus(-7)).morning,
            Slot::Proper(29, 0),
            "{year}"
        );
        years += 1;
    }
    assert_eq!(years, 31);
}

#[test]
fn every_week_agrees_with_a_published_church_calendar() {
    let mut weeks = 0;
    for line in rows(include_str!("../fixtures/checked_weeks.txt")) {
        let fields: Vec<&str> = line.split(' ').collect();
        let seen = observe(dated(fields[0]));
        assert_eq!(seen.day.weekday(), 0, "{line}");
        assert_eq!(seen.cycle.to_string(), fields[1], "{line}");
        // The calendar names a week by its Sunday, so a Sunday with a name
        // of its own is asked about through the Monday after it.
        let monday = observe(seen.day.plus(1)).morning.key();
        let sunday = seen.morning.key();
        let week = |key: &str| key.split('.').next().unwrap_or_default().to_owned();
        assert!(
            week(&sunday) == fields[2] || week(&monday) == fields[2],
            "{line}: {sunday} and {monday}"
        );
        weeks += 1;
    }
    assert!(weeks > 500, "{weeks}");
}

#[test]
fn every_feast_is_kept_on_the_day_a_published_church_calendar_keeps_it() {
    let mut checked = 0;
    for line in rows(include_str!("../fixtures/checked_feasts.txt")) {
        let (date, name) = line.split_once(' ').expect("a date and a feast");
        let kept = observe(dated(date)).feast.map(|feast| feast.key);
        assert_eq!(kept, Some(name), "{date}");
        checked += 1;
    }
    assert!(checked > 300, "{checked}");
}

#[test]
fn the_psalms_and_readings_agree_with_those_published_for_each_date() {
    let mut days = 0;
    for line in rows(include_str!("../fixtures/checked_days.txt")) {
        let fields: Vec<&str> = line.split('\t').collect();
        let seen = observe(dated(fields[0]));
        // These pages print the season's own line and note a feast apart.
        let morning = row(seen.cycle, &seen.morning.key()).expect("a line in the table");
        let evening = row(seen.cycle, &seen.evening.key()).expect("a line in the table");
        assert_eq!(bare(morning.morning), bare(fields[1]), "{line}");
        assert_eq!(bare(evening.evening), bare(fields[2]), "{line}");
        let readings: Vec<String> = morning
            .readings
            .split(';')
            .filter(|piece| !matches!(*piece, "am" | "pm"))
            .map(bare)
            .collect();
        let published: Vec<String> = fields[3].split(';').map(bare).collect();
        assert_eq!(readings, published, "{line}");
        days += 1;
    }
    assert!(days > 600, "{days}");
}

#[test]
fn each_office_of_two_christmases_agrees_with_what_was_published() {
    let mut days = 0;
    for line in rows(include_str!("../fixtures/checked_christmas.txt")) {
        let fields: Vec<&str> = line.split('\t').collect();
        let seen = observe(dated(fields[0]));
        for (office, given) in Office::BOTH.into_iter().zip(fields[1..].chunks(2)) {
            let found = appointed(&seen, office, Sharing::All, true);
            let said: Vec<String> = found.psalms.iter().map(Psalm::in_full).collect();
            assert_eq!(
                bare(&said.join("|")),
                bare(&given[0].replace(',', "|")),
                "{line}"
            );
            let read: Vec<String> = found
                .readings
                .iter()
                .map(|reading| bare(&reading.citation.in_full()))
                .collect();
            let published: Vec<String> = given[1].split(';').map(bare).collect();
            assert_eq!(read, published, "{line}");
        }
        days += 1;
    }
    assert_eq!(days, 26);
}

#[test]
fn days_people_look_up_are_called_what_the_book_calls_them() {
    for (date, name) in [
        ("2025-11-30", "First Sunday of Advent"),
        ("2025-12-01", "Saint Andrew the Apostle"),
        ("2025-12-02", "Tuesday, week of 1 Advent"),
        ("2026-12-21", "Saint Thomas the Apostle"),
        ("2026-12-24", "Christmas Eve"),
        (
            "2026-12-25",
            "The Nativity of Our Lord Jesus Christ: Christmas Day",
        ),
        ("2026-12-27", "First Sunday after Christmas Day"),
        ("2026-12-28", "Saint John, Apostle and Evangelist"),
        ("2026-12-29", "The Holy Innocents"),
        ("2026-12-30", "Wednesday after Christmas Day"),
        ("2026-01-01", "The Holy Name of Our Lord Jesus Christ"),
        ("2026-01-04", "Second Sunday after Christmas Day"),
        ("2026-01-06", "The Epiphany of Our Lord Jesus Christ"),
        ("2026-01-09", "Friday after the Epiphany"),
        (
            "2026-01-11",
            "First Sunday after the Epiphany: The Baptism of Our Lord Jesus Christ",
        ),
        ("2026-02-15", "Last Sunday after the Epiphany"),
        ("2026-02-18", "Ash Wednesday"),
        ("2026-02-20", "Friday after Ash Wednesday"),
        ("2026-02-22", "First Sunday in Lent"),
        ("2026-03-29", "The Sunday of the Passion: Palm Sunday"),
        ("2026-04-02", "Maundy Thursday"),
        ("2026-04-03", "Good Friday"),
        ("2026-04-05", "The Sunday of the Resurrection: Easter Day"),
        ("2026-04-08", "Wednesday in Easter Week"),
        ("2026-04-12", "Second Sunday of Easter"),
        ("2026-05-14", "Ascension Day"),
        (
            "2026-05-17",
            "Seventh Sunday of Easter: The Sunday after Ascension Day",
        ),
        ("2026-05-24", "The Day of Pentecost: Whitsunday"),
        ("2026-05-31", "First Sunday after Pentecost: Trinity Sunday"),
        ("2026-06-01", "The Visitation of the Blessed Virgin Mary"),
        ("2026-06-07", "Second Sunday after Pentecost"),
        ("2026-11-01", "All Saints\u{2019} Day"),
        ("2026-11-22", "Last Sunday after Pentecost"),
        ("2026-11-24", "Tuesday, week of Proper 29"),
        ("2026-11-26", "Thanksgiving Day"),
    ] {
        assert_eq!(title(&observe(dated(date))), name, "{date}");
    }
    assert_eq!(
        standing(&observe(on(2026, 6, 7))),
        "After Pentecost, Proper 5, Year Two"
    );
    assert_eq!(standing(&observe(on(2026, 11, 29))), "Advent, Year One");
}

#[test]
fn feasts_in_holy_week_and_easter_week_wait_for_the_week_after() {
    // Easter fell on March 23 in 2008, which moved two feasts, and on April
    // 24 in 2011, which moved two more.
    for (date, feast) in [
        ("2008-03-31", "joseph"),
        ("2008-04-01", "annun"),
        ("2011-05-02", "mark"),
        ("2011-05-03", "philip"),
        // The Annunciation on Palm Sunday itself.
        ("2018-04-09", "annun"),
    ] {
        let found = observe(dated(date)).feast.map(|feast| feast.key);
        assert_eq!(found, Some(feast), "{date}");
    }
    for year in 1980..=2199 {
        let kept = feasts(year);
        let easter = easter(year);
        assert_eq!(kept.len(), 31, "{year}");
        let days: BTreeSet<i32> = kept.iter().map(|(day, _)| day.number()).collect();
        assert_eq!(days.len(), 31, "two feasts on one day in {year}");
        assert!(
            kept.iter()
                .all(|(day, _)| *day < easter.plus(-7) || *day > easter.plus(7)),
            "{year}"
        );
    }
}

#[test]
fn an_evening_belongs_to_the_day_after_only_where_the_table_says_so() {
    let named = |date: &str| eve(&observe(dated(date)));
    assert_eq!(named("2026-12-31").as_deref(), Some("Eve of the Holy Name"));
    assert_eq!(named("2026-01-05").as_deref(), Some("Eve of the Epiphany"));
    assert_eq!(
        named("2026-01-10").as_deref(),
        Some("Eve of the Baptism of Our Lord")
    );
    assert_eq!(named("2026-05-13").as_deref(), Some("Eve of the Ascension"));
    assert_eq!(named("2026-05-23").as_deref(), Some("Eve of Pentecost"));
    assert_eq!(
        named("2026-05-30").as_deref(),
        Some("Eve of Trinity Sunday")
    );
    assert_eq!(
        named("2026-10-31").as_deref(),
        Some("Eve of All Saints\u{2019} Day")
    );
    assert_eq!(named("2026-09-13"), None, "a Sunday keeps its own evening");
    assert_eq!(
        named("2019-05-30"),
        None,
        "Ascension Day keeps its own evening before the Visitation"
    );
    assert_eq!(named("2026-10-30"), None);
}

/// Every place and feast the calendar can come to, found by walking years
/// enough to meet every day of the week and nearly every date of Easter.
fn every_line() -> BTreeSet<(u8, String)> {
    let mut lines = BTreeSet::new();
    let mut day = on(2000, 1, 1);
    while day < on(2030, 1, 1) {
        let seen = observe(day);
        for office in Office::BOTH {
            lines.insert((seen.cycle, key(&seen, office)));
        }
        day = day.plus(1);
    }
    lines
}

/// The numbers of the verses a psalm gives.
fn numbers(psalm: &Psalm) -> Vec<u16> {
    psalm.verses().iter().map(|(number, _)| *number).collect()
}

/// The numbers it ought to give, read back from how it is printed.
fn wanted(psalm: &Psalm) -> Vec<u16> {
    let printed = psalm.in_full();
    let Some((_, ranges)) = printed.split_once(':') else {
        let last = numbers(psalm).len();
        return (1..=u16::try_from(last).expect("a psalm of few verses")).collect();
    };
    ranges
        .split(", ")
        .flat_map(|range| {
            let (from, to) = range.split_once('\u{2013}').unwrap_or((range, range));
            let number = |text: &str| text.parse::<u16>().expect("a verse");
            number(from)..=number(to)
        })
        .collect()
}

#[test]
fn every_day_has_psalms_and_readings_and_all_their_words_are_here() {
    let mut citations = BTreeSet::new();
    for (cycle, key) in every_line() {
        let row = row(cycle, &key).unwrap_or_else(|| panic!("no line for {key} in {cycle}"));
        for column in [row.morning, row.evening] {
            for optional in [false, true] {
                for psalm in psalms(column, optional) {
                    assert_eq!(numbers(&psalm), wanted(&psalm), "{key}: {column}");
                    // A long psalm is titled by its parts, and the table never
                    // begins one of its portions part way through a part.
                    let first = psalm.verses()[0].0;
                    assert!(
                        !psalm.latin().is_empty()
                            || psalm.parts().first().map(|part| part.0) == Some(first),
                        "{key}: {column}"
                    );
                }
            }
        }
        citations.extend(row.readings.split(';'));
    }
    for piece in citations {
        if matches!(piece, "am" | "pm") {
            continue;
        }
        for optional in [false, true] {
            let citation = Citation::read(piece, optional)
                .unwrap_or_else(|| panic!("{piece} was not understood"));
            for (run, verses) in citation.runs.iter().zip(citation.verses()) {
                let first = verses.first().unwrap_or_else(|| panic!("{piece} is empty"));
                assert_eq!(first.number, run.from.1, "{piece}");
                assert!(verses.iter().all(|verse| !verse.words.is_empty()));
            }
        }
    }
}

#[test]
fn a_citation_is_read_the_way_the_book_prints_it() {
    let full = |text, optional| Citation::read(text, optional).map(|found| found.in_full());
    for (text, short, long) in [
        (
            "Isa 42:(1-9)10-17",
            "Isaiah 42:10\u{2013}17",
            "Isaiah 42:1\u{2013}17",
        ),
        (
            "Matt (1:1-17),3:1-6",
            "Matthew 3:1\u{2013}6",
            "Matthew 1:1\u{2013}17; 3:1\u{2013}6",
        ),
        (
            "Col (3:18-4:1)2-18",
            "Colossians 4:2\u{2013}18",
            "Colossians 3:18\u{2013}4:18",
        ),
        (
            "Phil 3:4b-11",
            "Philippians 3:4\u{2013}11",
            "Philippians 3:4\u{2013}11",
        ),
        ("2 John 1-13", "2 John 1\u{2013}13", "2 John 1\u{2013}13"),
        (
            "Zech 12:9-11,13:1,7-9",
            "Zechariah 12:9\u{2013}11; 13:1, 7\u{2013}9",
            "Zechariah 12:9\u{2013}11; 13:1, 7\u{2013}9",
        ),
    ] {
        assert_eq!(full(text, false).as_deref(), Some(short), "{text}");
        assert_eq!(full(text, true).as_deref(), Some(long), "{text}");
    }
    for damaged in [
        "",
        "Isa",
        "Isa ",
        "Isa 1:",
        "Isa 9:7-2",
        "Nowhere 1:1",
        "Isa x:y",
    ] {
        assert_eq!(Citation::read(damaged, true), None, "{damaged}");
    }
}

#[test]
fn a_bracketed_psalm_is_said_only_when_the_optional_ones_are_wanted() {
    let list = |column, optional| {
        psalms(column, optional)
            .iter()
            .map(Psalm::in_full)
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(list("56,57,[58]", false), "56 57");
    assert_eq!(list("56,57,[58]", true), "56 57 58");
    assert_eq!(list("[59,60]|33", false), "33");
    assert_eq!(list("[59,60]|33", true), "59 60");
    assert_eq!(list("113,114|118", false), "113 114");
    assert_eq!(list("20,21:1-7(8-14)", false), "20 21:1\u{2013}7");
    assert_eq!(list("20,21:1-7(8-14)", true), "20 21:1\u{2013}14");
    assert_eq!(list("", true), "");
}

#[test]
fn the_psalter_is_whole() {
    let mut verses = 0;
    for number in 1..=150 {
        let psalm = Psalm::whole(number);
        let found = psalm.verses();
        for (index, (verse, words)) in found.iter().enumerate() {
            assert_eq!(usize::from(*verse), index + 1, "Psalm {number}");
            assert!(!words.is_empty(), "Psalm {number}:{verse}");
        }
        verses += found.len();
        // Every psalm has a title, on the whole of it or on its first part.
        let parts = psalm.parts();
        assert_eq!(
            psalm.latin().is_empty(),
            !parts.is_empty(),
            "Psalm {number}"
        );
        assert!(parts.is_empty() || parts[0].0 == 1, "Psalm {number}");
        assert!(parts
            .iter()
            .all(|(_, name, latin)| !name.is_empty() && !latin.is_empty()));
    }
    assert_eq!(Psalm::whole(119).parts().len(), 22);
    assert_eq!(
        Psalm::whole(18).parts()[1],
        (21, "Part II", "Et retribuet mihi")
    );
    // The Prayer Book's Psalter divides the hundred and fifty this way.
    assert_eq!(verses, 2507);
}

#[test]
fn the_readings_are_shared_as_the_book_suggests() {
    use Office::{Evening, Morning};
    use Sharing::{All, Four, Three};
    let books = |date: &str, office, sharing| {
        appointed(&observe(dated(date)), office, sharing, false)
            .readings
            .iter()
            .map(|reading| reading.citation.book)
            .collect::<Vec<_>>()
    };
    // A Tuesday in Year One, when the Gospel is read in the evening.
    let one = "2026-12-01";
    assert_eq!(books(one, Morning, Three), ["Isaiah", "1 Thessalonians"],);
    assert_eq!(books(one, Evening, Three), ["Luke"]);
    assert_eq!(books(one, Evening, Four), ["Amos", "Luke"]);
    assert_eq!(books(one, Evening, All).len(), 3);
    // The same Tuesday a year before, when it is read in the morning.
    let two = "2025-12-02";
    assert_eq!(books(two, Morning, Three), ["Amos", "Matthew"]);
    assert_eq!(books(two, Evening, Three), ["2 Peter"]);
    assert_eq!(books(two, Evening, Four), ["Isaiah", "2 Peter"]);
    // Good Friday, whose Gospels the table divides itself.
    assert_eq!(
        books("2026-04-03", Morning, Three),
        ["Lamentations", "John"]
    );
    assert_eq!(books("2026-04-03", Evening, Three), ["1 Peter", "John"]);
    // Before an eve the whole day is read in the morning.
    assert_eq!(books("2026-12-24", Morning, Three).len(), 3);
    assert_eq!(
        books("2026-12-24", Evening, Three),
        ["Isaiah", "Philippians"]
    );
    // A feast has two of its own at each office, however the rest is shared.
    assert_eq!(books("2026-11-01", Morning, All).len(), 2);
}

#[test]
fn saturdays_after_christmas_have_the_psalms_the_notes_give_them() {
    let evening = |date: &str| {
        appointed(
            &observe(dated(date)),
            Office::Evening,
            Sharing::Three,
            false,
        )
        .psalms
        .iter()
        .map(Psalm::in_full)
        .collect::<Vec<_>>()
    };
    assert_eq!(evening("2018-12-29"), ["23", "27"]);
    assert_eq!(evening("2026-01-03"), ["136"]);
    assert_eq!(evening("2025-01-04"), ["136"]);
    assert_eq!(evening("2025-12-30"), ["23", "27"]);
}

#[test]
fn the_canticles_are_those_the_table_suggests() {
    use crate::lectionary::Part::{Gospel, New, Old};
    use Office::{Evening, Morning};
    for (date, office, part, alone, number) in [
        ("2026-11-29", Morning, Old, false, 11),
        ("2026-11-29", Morning, New, false, 16),
        ("2026-02-22", Morning, Old, false, 14),
        ("2026-04-19", Morning, Old, false, 8),
        ("2026-04-19", Morning, New, false, 21),
        ("2026-06-14", Morning, Old, false, 16),
        ("2026-06-14", Morning, New, false, 21),
        ("2026-06-15", Morning, Old, false, 9),
        ("2026-06-16", Morning, New, false, 18),
        ("2026-03-04", Morning, Old, false, 14),
        ("2026-06-18", Morning, New, false, 20),
        ("2026-12-03", Morning, New, false, 19),
        ("2026-06-20", Morning, Old, false, 12),
        ("2026-06-14", Evening, Gospel, true, 15),
        ("2026-06-14", Evening, New, false, 17),
        ("2026-06-15", Evening, Old, false, 8),
        ("2026-03-02", Evening, Old, false, 14),
        ("2026-06-16", Evening, New, true, 15),
        ("2026-06-29", Evening, Old, false, 15),
        ("2026-06-29", Morning, New, false, 21),
    ] {
        assert_eq!(
            texts::canticle_after(&observe(dated(date)), office, part, alone),
            number,
            "{date} {office:?} {part:?}"
        );
    }
}

#[test]
fn the_collect_is_the_one_the_book_appoints() {
    use Office::{Evening, Morning};
    let opens = |date: &str, office, words: &str| {
        let collect = texts::collect_of_the_day(&observe(dated(date)), office).expect("a collect");
        assert!(collect.starts_with(words), "{date}: {collect}");
        assert!(collect.ends_with("Amen."), "{date}: {collect}");
        assert!(!collect.contains('['), "{date}: {collect}");
    };
    opens(
        "2026-12-01",
        Morning,
        "Almighty God, give us grace to cast away",
    );
    opens(
        "2026-12-05",
        Evening,
        "Merciful God, who sent your messengers",
    );
    opens("2026-12-24", Morning, "Purify our conscience");
    opens(
        "2026-12-24",
        Evening,
        "O God, you have caused this holy night",
    );
    opens(
        "2026-12-25",
        Morning,
        "Almighty God, you have given your only-begotten",
    );
    opens(
        "2026-12-30",
        Morning,
        "Almighty God, you have poured upon us",
    );
    opens(
        "2025-12-24",
        Evening,
        "O God, you have caused this holy night",
    );
    opens(
        "2026-01-02",
        Morning,
        "Almighty God, you have poured upon us",
    );
    opens(
        "2023-01-03",
        Morning,
        "Eternal Father, you gave to your incarnate Son",
    );
    opens("2026-01-05", Morning, "O God, who wonderfully created");
    opens("2026-01-05", Evening, "O God, by the leading of a star");
    opens(
        "2026-02-19",
        Morning,
        "Almighty and everlasting God, you hate nothing",
    );
    opens("2026-04-04", Evening, "O God, Creator of heaven and earth");
    opens(
        "2026-05-15",
        Morning,
        "Almighty God, whose blessed Son our Savior",
    );
    opens(
        "2026-05-25",
        Morning,
        "Grant, O Lord, that the course of this world",
    );
    opens("2026-06-24", Morning, "Almighty God, by whose providence");
    let words =
        |date: &str| texts::collect_of_the_day(&observe(dated(date)), Morning).expect("a collect");
    assert!(words("2026-12-25").contains("to be born this day of"));
    assert!(words("2024-12-31").contains("the new light of your incarnate Word"));
    assert!(words("2022-12-30").contains("to be born of a pure virgin"));
}

#[test]
fn every_text_the_office_can_ask_for_is_here() {
    let mut day = on(2004, 1, 1);
    let mut used = BTreeSet::new();
    while day < on(2012, 1, 1) {
        let seen = observe(day);
        assert!(!texts::antiphon(&seen).is_empty(), "{day:?}");
        assert!(!texts::antiphon(&seen).contains('['), "{day:?}");
        for office in Office::BOTH {
            let (words, source) = texts::opening(&seen, office).expect("a sentence");
            assert!(!words.is_empty(), "{day:?}");
            assert!(
                !source.is_empty() || words.starts_with("Alleluia"),
                "{words}"
            );
            assert!(texts::conclusion(&seen, office).is_some(), "{day:?}");
            assert!(texts::mission(&seen, office).ends_with("Amen."), "{day:?}");
            let weekday = texts::weekday_collect(&seen, office);
            assert!(weekday.title.starts_with("A Collect"), "{}", weekday.title);
            assert!(weekday.lines.ends_with("Amen."), "{}", weekday.lines);
            used.insert(texts::collect_of_the_day(&seen, office).expect("a collect"));
        }
        day = day.plus(1);
    }
    // Christmas Day's collect is said in two forms. Propers one and two are
    // only reached when Easter is early, as it was in 2008.
    let bundled: BTreeSet<&str> = texts::all_collects().collect();
    assert_eq!(used.len(), bundled.len() + 1);
    for number in 8..=21 {
        let canticle = texts::canticle(number);
        assert!(!canticle.title.is_empty(), "canticle {number}");
        assert!(canticle.lines.lines().count() > 6, "canticle {number}");
    }
    for name in [
        "confession.bidding.morning",
        "confession.bidding.evening",
        "confession",
        "absolution.priest",
        "absolution.lay",
        "gloria",
        "venite",
        "pascha",
        "phos",
        "creed",
        "lordsprayer.traditional",
        "lordsprayer.contemporary",
        "suffrages.a",
        "suffrages.b.morning",
        "suffrages.b.evening",
        "thanksgiving",
        "chrysostom",
    ] {
        assert!(!texts::fixed(name).is_empty(), "{name}");
    }
}

fn all_settings() -> [Settings; 3] {
    [
        Settings::default(),
        Settings {
            sharing: Sharing::Four,
            optional: true,
            numbers: false,
            confession: false,
            contemporary: true,
            second_suffrages: true,
            ..Settings::default()
        },
        Settings {
            sharing: Sharing::All,
            priest: true,
            ..Settings::default()
        },
    ]
}

#[test]
fn an_office_is_set_in_the_order_of_the_book() {
    let sections = |document: &Document| {
        document
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Heading { level: 2, text } => Some(text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let seen = observe(on(2026, 12, 15));
    let document = compose(&seen, Office::Morning, Settings::default());
    assert_eq!(
        sections(&document),
        [
            "Confession of Sin",
            "The Invitatory and Psalter",
            "The Psalm Appointed",
            "The Lessons",
            "The Apostles\u{2019} Creed",
            "The Prayers",
        ]
    );
    let text = plain_text(&document);
    let mut from = 0;
    for next in [
        "Tuesday, week of 3 Advent",
        "Most merciful God",
        "Lord, open our lips.",
        "Our King and Savior now draws near",
        "Come, let us sing to the Lord",
        "Psalm 45",
        "A Reading from Isaiah.",
        "A Song of Praise",
        "A Reading from ",
        "A Song to the Lamb",
        "I believe in God",
        "Our Father, who art in heaven",
        "Show us your mercy, O Lord",
        "Stir up your power, O Lord",
        "O God, the author of peace",
        "Almighty God, Father of all mercies",
        "you have given us grace at this time",
        "Let us bless the Lord.",
    ] {
        let at = text[from..]
            .find(next)
            .unwrap_or_else(|| panic!("{next} is missing or out of order"));
        from += at;
    }
}

#[test]
fn alleluia_is_left_out_in_lent_and_doubled_at_easter() {
    let said = |date: &str, office| {
        plain_text(&compose(&observe(dated(date)), office, Settings::default()))
    };
    let lent = said("2026-03-04", Office::Morning);
    assert!(!lent.contains("Alleluia"), "Alleluia was said in Lent");
    // The feast of the Annunciation, kept in Lent.
    assert!(!said("2026-03-25", Office::Evening).contains("Alleluia"));
    let easter = said("2026-04-05", Office::Morning);
    assert!(easter.contains("Christ our Passover has been sacrificed for us"));
    assert!(easter.contains("Let us bless the Lord. Alleluia, alleluia."));
    assert!(said("2026-06-10", Office::Evening).contains("for ever. Amen. Alleluia."));
}

#[test]
fn psalm_ninety_five_opens_the_mornings_the_table_gives_it_to() {
    // Ash Wednesday, a Friday in Lent, Good Friday and Holy Saturday.
    for date in ["2026-02-18", "2026-02-27", "2026-04-03", "2026-04-04"] {
        let seen = observe(dated(date));
        let given = appointed(&seen, Office::Morning, Sharing::Three, false);
        assert!(given.whole_venite, "{date}");
        assert!(!given.psalms.contains(&Psalm::whole(95)), "{date}");
        let text = plain_text(&compose(&seen, Office::Morning, Settings::default()));
        assert!(text.contains("Harden not your hearts"), "{date}");
    }
}

#[test]
fn no_mark_of_the_bundled_files_reaches_the_page() {
    let mut day = on(2025, 11, 30);
    while day < on(2027, 11, 28) {
        let seen = observe(day);
        for settings in all_settings() {
            for office in Office::BOTH {
                let document = compose(&seen, office, settings);
                assert!(document.blocks.len() > 30, "{day:?} {office:?}");
                for block in &document.blocks {
                    let text = block.text().unwrap_or_default();
                    assert!(!text.trim().is_empty(), "{day:?}: an empty block");
                    assert!(
                        !text.contains(['|', '\u{b6}', '\t', '#', '@', '[', '>', '=']),
                        "{day:?}: {text}"
                    );
                }
                for (at, rich) in &document.rich {
                    let joined: String = rich.spans.iter().map(|span| span.text.as_str()).collect();
                    assert_eq!(document.blocks[*at].text(), Some(joined.as_str()));
                }
                assert!(document
                    .contents
                    .iter()
                    .all(|entry| entry.block < document.blocks.len()));
            }
        }
        // Every eleventh day meets every weekday and season without setting
        // four thousand offices.
        day = day.plus(11);
    }
}

#[test]
fn what_is_kept_comes_back_as_it_was() {
    let kept = Kept {
        settings: all_settings()[1],
        clock: Some(on(2026, 12, 25)),
        day: Some(on(2026, 12, 26)),
        read: Some(on(2026, 12, 25)),
        place: Place::Office(Office::Evening),
        offices: [
            Some(Memory {
                at: 12,
                within: 3,
                ..Memory::default()
            }),
            None,
        ],
    };
    assert_eq!(Kept::decode(&kept.encode()), kept);
}

#[test]
fn a_damaged_or_unfamiliar_record_costs_only_what_cannot_be_read() {
    assert_eq!(Kept::decode(b""), Kept::default());
    assert_eq!(
        Kept::decode(&[0xff, 0xfe, 0x00, 0x20, 0x41]),
        Kept::default()
    );
    let kept = Kept::decode(
        b"office 9\nreadings seven\noptional 1\nconfession maybe\nday tomorrow\n\
          clock 99999999999\nplace garden\nincense 1\nmorning at 4\n",
    );
    assert!(kept.settings.optional);
    assert!(kept.settings.confession);
    assert_eq!(kept.settings.sharing, Sharing::Three);
    assert_eq!((kept.day, kept.clock), (None, None));
    assert_eq!(kept.place, Place::Today);
    assert_eq!(kept.offices[0].as_ref().map(|memory| memory.at), Some(4));
    // A record from before a setting existed keeps that setting's usual
    // value.
    let older = Kept::decode(b"office 1\nreadings all\n");
    assert_eq!(older.settings.sharing, Sharing::All);
    assert!(older.settings.numbers);
}

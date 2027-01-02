use super::*;

fn a_year_of_reading() -> Stats {
    let first = calendar::new_year(2026);
    let levels = (0..365).map(|day| if day < 300 { day % 5 } else { 0 });
    Stats {
        books: 1204,
        opened: 31,
        finished: 12,
        bookmarks: 9,
        highlights: 48,
        notes: 7,
        pages: 4310,
        articles_read: 86,
        unread: 14,
        words: 214_903,
        sites: vec![("harbour-gazette.example".to_owned(), 40)],
        year: Some(Year {
            year: 2026,
            levels: levels.map(|level| u8::try_from(level).unwrap()).collect(),
        }),
        streak: Some((first + 299, 6)),
        today: first + 300,
        offset_minutes: 330,
    }
}

fn with_type() {
    kobo_text::install(kobo_ui::CLARA_BW_METRICS).expect("the faces built in");
}

#[test]
fn the_record_gives_back_every_number_the_picture_shows() {
    let stats = a_year_of_reading();
    let read = Stats::decode(&stats.encode()).expect("a whole record");
    let kept = Stats {
        sites: Vec::new(),
        today: 0,
        ..stats
    };
    assert_eq!(read, kept);
}

#[test]
fn the_record_is_small_and_names_no_site() {
    let record = a_year_of_reading().encode();
    assert!(record.len() < 1024, "{} bytes", record.len());
    assert!(!String::from_utf8(record).unwrap().contains("harbour"));
}

#[test]
fn a_reader_that_cannot_say_the_day_still_has_a_record_and_a_picture() {
    with_type();
    let stats = Stats {
        year: None,
        streak: None,
        ..a_year_of_reading()
    };
    let read = Stats::decode(&stats.encode()).expect("a whole record");
    assert_eq!(read.year, None);
    let png = read.png().expect("a picture");
    assert_eq!(png, stats.png().expect("a picture"));
    assert_eq!(kobo_image::size(&png).unwrap(), (WIDTH, HEIGHT));
}

#[test]
fn a_picture_drawn_from_the_record_is_the_reader_s_byte_for_byte() {
    with_type();
    let stats = a_year_of_reading();
    let noon = stats.today * 86_400 + 12 * 3600 - 330 * 60;
    let fetched = Stats::decode(&stats.encode()).unwrap().at(noon);
    assert_eq!(fetched.today, stats.today);
    let png = fetched.png().expect("a picture");
    assert!(png == stats.png().expect("a picture"), "the two differ");
    assert_eq!(kobo_image::size(&png).unwrap(), (WIDTH, HEIGHT));
}

#[test]
fn a_streak_is_counted_until_the_reader_s_own_midnight_after_a_day_is_missed() {
    let stats = a_year_of_reading();
    let (last, _) = stats.streak.unwrap();
    // The end of the day after, in a place five and a half hours ahead.
    let midnight = (last + 2) * 86_400 - 330 * 60;
    assert_eq!(stats.clone().at(midnight - 1).in_a_row(), 6);
    assert_eq!(stats.at(midnight).in_a_row(), 0);
}

#[test]
fn a_record_from_a_later_version_is_told_apart_from_a_damaged_one() {
    let record = String::from_utf8(a_year_of_reading().encode()).unwrap();
    let later = record.replacen("stats 1\n", "stats 2\n", 1);
    assert_eq!(Stats::decode(later.as_bytes()), Err(Unread::Newer));
    // What a later version adds without changing the rest is passed over.
    let added = format!("{record}minutes 4 12\n");
    assert!(Stats::decode(added.as_bytes()).is_ok());
}

#[test]
fn half_a_record_is_refused_wherever_it_was_cut() {
    let record = a_year_of_reading().encode();
    for end in 0..record.len() {
        assert_eq!(Stats::decode(&record[..end]), Err(Unread::Damaged), "{end}");
    }
    let record = String::from_utf8(record).unwrap();
    for (from, to) in [
        ("books 1204", "books many"),
        ("pages 4310", "pages 4310 1"),
        ("year 2026", "year 2024"),
        ("clock 330", "clock 9000"),
        ("cobalt-reading-stats", "days"),
    ] {
        let wrong = record.replacen(from, to, 1);
        assert_eq!(
            Stats::decode(wrong.as_bytes()),
            Err(Unread::Damaged),
            "{to}"
        );
    }
}

#[test]
fn thousands_are_set_apart() {
    assert_eq!(grouped(7), "7");
    assert_eq!(grouped(1234), "1,234");
    assert_eq!(grouped(1_234_567), "1,234,567");
}

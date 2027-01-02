use super::*;
use kobo_reading_stats::{calendar, Year};

fn stats() -> Stats {
    let first = calendar::new_year(2026);
    Stats {
        books: 212,
        opened: 31,
        finished: 12,
        bookmarks: 9,
        highlights: 48,
        notes: 7,
        pages: 4310,
        articles_read: 86,
        unread: 14,
        words: 214_903,
        sites: Vec::new(),
        year: Some(Year {
            year: 2026,
            levels: (0..365).map(|day| u8::try_from(day % 5).unwrap()).collect(),
        }),
        streak: Some((first + 200, 6)),
        today: first + 200,
        offset_minutes: 330,
    }
}

/// Noon on the day the numbers are of, where the reader is.
fn noon() -> u64 {
    u64::try_from(stats().today * 86_400 + 12 * 3600 - 330 * 60).unwrap()
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("cobalt-stats-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn numbers_from_the_reader_are_kept_and_used_when_it_is_next_away() {
    let folder = Folder::new("kept");
    let copy = folder.0.join("reading-stats").join("N365");
    let record = stats().encode();
    let fresh = receive(Some(&copy), noon(), || Ok(Some(record.clone()))).unwrap();
    assert!(!fresh.kept);

    let later = noon() + 9 * 86_400;
    let away = || Err(targets::not_answering(Some("Clara"), false));
    let earlier = receive(Some(&copy), later, away).unwrap();
    assert_eq!((earlier.kept, earlier.at), (true, noon()));
    assert_eq!(earlier.stats, fresh.stats);
    assert_eq!(day(&earlier), "2026-07-20");
    // It is the picture that was true that day, streak and all.
    assert_eq!(on_its_day(&earlier).in_a_row(), 6);
    assert!(draw(&earlier).unwrap() == draw(&fresh).unwrap());
}

#[test]
fn a_reader_that_is_away_with_nothing_kept_from_it_is_a_reader_to_wake() {
    let folder = Folder::new("nothing-kept");
    let away = || Err(targets::not_answering(Some("Clara"), false));
    let error = receive(Some(&folder.0.join("N365")), noon(), away).unwrap_err();
    assert_eq!(console::category_of(&error), console::EXIT_TARGET);
    assert!(error.contains("Clara"), "{error}");
}

#[test]
fn a_reader_with_no_record_is_told_to_open_books_even_with_older_numbers_here() {
    let folder = Folder::new("no-record");
    let copy = folder.0.join("N365");
    keep(&copy, noon(), &stats().encode()).unwrap();
    let error = receive(Some(&copy), noon(), || Ok(None)).unwrap_err();
    assert!(error.contains("Open Books on it once"), "{error}");
    assert!(kept(&copy).unwrap().is_some(), "the older numbers are kept");
}

#[test]
fn a_record_from_a_newer_cobalt_says_to_update_and_does_not_replace_what_is_kept() {
    let folder = Folder::new("newer");
    let copy = folder.0.join("N365");
    keep(&copy, noon(), &stats().encode()).unwrap();
    let newer = String::from_utf8(stats().encode())
        .unwrap()
        .replacen("stats 1", "stats 9", 1);
    let error = receive(Some(&copy), noon() + 60, || Ok(Some(newer.into_bytes()))).unwrap_err();
    assert!(error.contains("kobo update"), "{error}");
    assert_eq!(kept(&copy).unwrap().unwrap().at, noon());
}

#[test]
fn a_damaged_record_is_refused_and_a_damaged_copy_is_as_good_as_none() {
    let folder = Folder::new("damaged");
    let copy = folder.0.join("N365");
    let error = receive(Some(&copy), noon(), || Ok(Some(b"books".to_vec()))).unwrap_err();
    assert!(error.contains("could not be read"), "{error}");
    assert!(!copy.exists());
    fs::write(&copy, "received yesterday\n").unwrap();
    assert_eq!(kept(&copy).unwrap(), None);
}

#[test]
fn the_picture_drawn_here_is_the_one_books_exports_for_the_same_numbers() {
    let folder = Folder::new("picture");
    fs::write(folder.0.join(KEY), stats().encode()).unwrap();
    let record = simulated(&folder.0).unwrap();
    let drawn = draw(&Received {
        stats: decoded(record.as_deref()).unwrap(),
        at: noon(),
        kept: false,
    })
    .unwrap();
    // `Stats::png` over the counts themselves is what Export PNG calls.
    assert!(drawn == stats().png().unwrap(), "the two differ");
    assert_eq!(kobo_image::size(&drawn).unwrap(), (WIDTH, HEIGHT));
}

#[test]
fn a_simulator_that_never_ran_books_has_no_stats_yet() {
    let folder = Folder::new("simulator");
    let error = decoded(simulated(&folder.0).unwrap().as_deref()).unwrap_err();
    assert!(error.contains("Open Books on it once"), "{error}");
}

#[test]
fn an_existing_file_is_never_replaced() {
    let folder = Folder::new("existing");
    let out = folder.0.join("reading.png");
    fs::write(&out, "mine").unwrap();
    assert!(free(&out).is_err());
    assert!(write_new(&out, b"new").is_err());
    assert_eq!(fs::read(&out).unwrap(), b"mine");
    let error = command(&words(&format!("--sim --out {}", out.display()))).unwrap_err();
    assert!(error.contains("already there"), "{error}");
}

#[test]
fn the_reader_s_answer_says_apart_no_record_and_no_answer() {
    assert_eq!(answer(b"none\n"), Ok(None));
    assert_eq!(
        answer(b"record\nbooks 1\n"),
        Ok(Some(b"books 1\n".to_vec()))
    );
    assert_eq!(answer(b""), Err(()));
    assert_eq!(answer(b"-sh: not found\n"), Err(()));
}

/// Run against a folder in place of the card, because a slip in a script that
/// only ever runs on a reader is found by its owner.
#[cfg(unix)]
#[test]
fn the_script_the_reader_runs_answers_with_the_record_and_follows_no_link() {
    let folder = Folder::new("script");
    let books = folder.0.join(".adds/cobalt/state/books");
    let run = || {
        let script = script().replace("/mnt/onboard", &folder.0.display().to_string());
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        (output.status.success(), answer(&output.stdout))
    };
    assert_eq!(run(), (true, Ok(None)), "a reader without Books' folder");
    fs::create_dir_all(&books).unwrap();
    assert_eq!(run(), (true, Ok(None)));
    let record = stats().encode();
    fs::write(books.join(KEY), &record).unwrap();
    assert_eq!(run(), (true, Ok(Some(record))));
    fs::rename(books.join(KEY), folder.0.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(folder.0.join("elsewhere"), books.join(KEY)).unwrap();
    assert!(!run().0);
}

#[test]
fn a_line_that_does_not_say_where_the_picture_goes_is_refused() {
    for line in [
        "--sim",
        "--sim --out",
        "--sim --kept --json",
        "--sim --json extra",
        "--device bad;host --json",
        "--sim --reader Clara --json",
    ] {
        let error = parse(&words(line)).err().expect(line);
        assert_eq!(console::category_of(&error), console::EXIT_USAGE, "{line}");
    }
    let asked = parse(&words("--reader Clara --out a.png --kept")).unwrap();
    assert_eq!(asked.target, Target::Nickname("Clara".to_owned()));
    assert!(asked.kept && !asked.json);
}

#[test]
fn the_numbers_as_json_name_the_day_they_are_from_and_no_book() {
    let value = json(
        &Received {
            stats: stats(),
            at: noon(),
            kept: true,
        },
        None,
    );
    assert_eq!(value["received"], noon());
    assert_eq!(value["kept"], true);
    assert_eq!(value["days_read"], 292);
    assert_eq!(value["days_in_a_row"], 6);
    assert_eq!(value["file"], serde_json::Value::Null);
}

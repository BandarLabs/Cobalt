//! Timetables from a spreadsheet, saved as comma separated values.
//!
//! Two shapes are read. A list has a line for each entry under a line that
//! names the columns. A grid is the timetable as it hangs on a wall, with the
//! days along the top and the times down the side, which is how schools give
//! it out and how most people have it already.

use super::table::{title, Entry, Turn};
use super::times;
use super::typed;

/// What was found in a file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Found {
    pub entries: Vec<Entry>,
    /// The lines left out, as sentences.
    pub problems: Vec<String>,
}

impl Found {
    pub fn skip(&mut self, line: usize, why: &str) {
        self.problems
            .push(format!("Line {line} is left out. It {why}."));
    }
}

/// The text of a file however a spreadsheet saved it.
pub fn text(bytes: &[u8]) -> String {
    if let Some(wide) = bytes.strip_prefix(b"\xff\xfe") {
        let units: Vec<u16> = wide
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        // Older spreadsheets write one byte for a letter.
        Err(_) => bytes.iter().map(|byte| char::from(*byte)).collect(),
    }
}

pub fn read(text: &str) -> Result<Found, &'static str> {
    let rows = rows(text);
    let Some((_, head)) = rows.first() else {
        return Err("The file is empty.");
    };
    if let Some(days) = grid_days(head) {
        return Ok(grid(&rows[1..], &days));
    }
    let columns = Columns::named(head);
    let found = if columns.is_usable() {
        list(&rows[1..], &columns)
    } else if head
        .first()
        .is_some_and(|cell| times::read_days(cell).is_some())
    {
        // Without names the columns are taken in the order the page gives.
        list(&rows, &Columns::in_order())
    } else {
        return Err("The first line has to name the columns: day, start, end, title, place, week.");
    };
    Ok(found)
}

// ---- A list ----

/// Where each thing stands in a line.
#[derive(Debug, Default)]
struct Columns {
    day: Option<usize>,
    start: Option<usize>,
    end: Option<usize>,
    both: Option<usize>,
    title: Option<usize>,
    place: Option<usize>,
    with: Option<usize>,
    week: Option<usize>,
}

impl Columns {
    fn named(head: &[String]) -> Self {
        let mut columns = Self::default();
        for (at, name) in head.iter().enumerate() {
            let column = match name.trim().to_lowercase().as_str() {
                "day" | "days" | "weekday" => &mut columns.day,
                "start" | "starts" | "from" | "begin" | "begins" | "start time" => {
                    &mut columns.start
                }
                "end" | "ends" | "to" | "until" | "finish" | "end time" => &mut columns.end,
                "time" | "times" | "when" | "hours" => &mut columns.both,
                "title" | "subject" | "lesson" | "class" | "course" | "what" | "name"
                | "activity" | "shift" | "event" => &mut columns.title,
                "place" | "room" | "where" | "location" => &mut columns.place,
                "teacher" | "with" | "staff" => &mut columns.with,
                "week" | "weeks" => &mut columns.week,
                _ => continue,
            };
            if column.is_none() {
                *column = Some(at);
            }
        }
        columns
    }

    const fn in_order() -> Self {
        Self {
            day: Some(0),
            start: Some(1),
            end: Some(2),
            both: None,
            title: Some(3),
            place: Some(4),
            with: None,
            week: Some(5),
        }
    }

    const fn is_usable(&self) -> bool {
        self.day.is_some()
            && self.title.is_some()
            && (self.both.is_some() || (self.start.is_some() && self.end.is_some()))
    }
}

fn list(rows: &[(usize, Vec<String>)], columns: &Columns) -> Found {
    let mut found = Found::default();
    for (line, row) in rows {
        let cell = |column: Option<usize>| {
            column
                .and_then(|at| row.get(at))
                .map_or("", |cell| cell.trim())
        };
        let Some(days) = times::read_days(cell(columns.day)) else {
            found.skip(*line, "does not say which day");
            continue;
        };
        let range = match columns.both {
            Some(_) => times::read_range(cell(columns.both)),
            None => times::read_time(cell(columns.start))
                .zip(times::read_time(cell(columns.end)))
                .and_then(|(start, end)| times::settle(start, end)),
        };
        let Some(range) = range else {
            found.skip(*line, "has no start and end that go together");
            continue;
        };
        let what = cell(columns.title);
        if title(what).is_empty() {
            found.skip(*line, "does not say what it is");
            continue;
        }
        let Some(turn) = turn(cell(columns.week)) else {
            found.skip(*line, "has a week that is not A or B");
            continue;
        };
        let place = joined(cell(columns.place), cell(columns.with));
        for day in days {
            found
                .entries
                .push(Entry::new(day, range, what, &place, turn));
        }
    }
    found
}

fn joined(place: &str, with: &str) -> String {
    [place, with]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn turn(text: &str) -> Option<Turn> {
    let text = text.to_lowercase();
    match text.strip_prefix("week").unwrap_or(&text).trim() {
        "" | "-" | "all" | "both" | "every" | "every week" | "a+b" | "ab" | "a/b" => {
            Some(Turn::Every)
        }
        "a" | "1" | "odd" => Some(Turn::A),
        "b" | "2" | "even" => Some(Turn::B),
        _ => None,
    }
}

// ---- A grid ----

/// The columns headed with a day, if the first line is a line of days.
fn grid_days(head: &[String]) -> Option<Vec<(usize, u8)>> {
    let days: Vec<(usize, u8)> = head
        .iter()
        .enumerate()
        .filter_map(|(at, cell)| {
            // A bare number over a column can be anything, so only a name
            // counts here.
            if cell.trim().parse::<u32>().is_ok() {
                return None;
            }
            Some((at, times::read_day(cell)?))
        })
        .collect();
    (days.len() >= 2).then_some(days)
}

fn grid(rows: &[(usize, Vec<String>)], days: &[(usize, u8)]) -> Found {
    let mut found = Found::default();
    let first = days.iter().map(|(at, _)| *at).min().unwrap_or(0);
    let starts: Vec<Option<times::Written>> =
        rows.iter().map(|(_, row)| only_start(row, first)).collect();
    for (index, (line, row)) in rows.iter().enumerate() {
        let filled: Vec<(u8, &str)> = days
            .iter()
            .filter_map(|(at, day)| Some((*day, row.get(*at)?.trim())))
            .filter(|(_, cell)| !cell.is_empty() && *cell != "-")
            .collect();
        if filled.is_empty() {
            continue;
        }
        let side = &row[..first.min(row.len())];
        let range = side
            .iter()
            .find_map(|cell| Some(times::find_range(cell)?.0))
            .or_else(|| {
                let two: Vec<times::Written> = side.iter().filter_map(|cell| clock(cell)).collect();
                (two.len() == 2).then(|| times::settle(two[0], two[1]))?
            })
            // A line with one time lasts until the next line's.
            .or_else(|| times::settle(starts[index]?, (*starts.get(index + 1)?)?));
        let Some(range) = range else {
            found.skip(*line, "has no start and end beside it");
            continue;
        };
        for (day, cell) in filled {
            let (what, place) = in_cell(cell);
            found
                .entries
                .push(Entry::new(day, range, &what, &place, Turn::Every));
        }
    }
    found
}

/// A time in a cell beside a grid. A period is often numbered there, and a
/// bare "3" is the third lesson and not three o'clock.
fn clock(cell: &str) -> Option<times::Written> {
    let digits = cell.bytes().filter(u8::is_ascii_digit).count();
    let says_so = digits > 2 || cell.trim_end_matches('.').ends_with(['m', 'M']);
    times::read_time(cell).filter(|_| says_so)
}

/// The only time in the cells beside a row of a grid.
fn only_start(row: &[String], first: usize) -> Option<times::Written> {
    let mut times = row[..first.min(row.len())]
        .iter()
        .filter_map(|cell| clock(cell));
    let start = times.next()?;
    times.next().is_none().then_some(start)
}

/// A cell of a grid: the title on its first line and the rest under it, or all
/// on one line with a comma before the place.
fn in_cell(cell: &str) -> (String, String) {
    let mut lines = cell.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    let rest = lines.collect::<Vec<_>>().join(", ");
    if rest.is_empty() {
        let (title, place) = typed::split(first);
        (title.to_owned(), place.to_owned())
    } else {
        (first.to_owned(), rest)
    }
}

// ---- The file ----

/// The rows with anything in them, each with the number of its first line.
fn rows(text: &str) -> Vec<(usize, Vec<String>)> {
    let comma = separator(text);
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let (mut line, mut begins, mut quoted) = (1, 1, false);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter == '\n' {
            line += 1;
        }
        if quoted {
            if letter != '"' {
                cell.push(letter);
            } else if letters.next_if_eq(&'"').is_some() {
                cell.push('"');
            } else {
                quoted = false;
            }
        } else if letter == '"' && cell.trim().is_empty() {
            cell.clear();
            quoted = true;
        } else if letter == comma {
            row.push(std::mem::take(&mut cell));
        } else if letter == '\n' {
            row.push(std::mem::take(&mut cell));
            keep(&mut rows, begins, std::mem::take(&mut row));
            begins = line;
        } else if letter != '\r' {
            cell.push(letter);
        }
    }
    row.push(cell);
    keep(&mut rows, begins, row);
    rows
}

fn keep(rows: &mut Vec<(usize, Vec<String>)>, line: usize, row: Vec<String>) {
    if row.iter().any(|cell| !cell.trim().is_empty()) {
        rows.push((line, row));
    }
}

/// The mark between cells, which depends on the country the spreadsheet was
/// set up for: the one there is most of on the first line.
fn separator(text: &str) -> char {
    let first = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    [',', ';', '\t']
        .into_iter()
        .rev()
        .max_by_key(|mark| first.matches(*mark).count())
        .unwrap_or(',')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(day: u8, start: u16, end: u16, title: &str, place: &str, turn: Turn) -> Entry {
        Entry::new(day, (start, end), title, place, turn)
    }

    #[test]
    fn a_list_is_read_by_the_names_of_its_columns() {
        let found = read(
            "Subject,Day,Start,End,Room,Teacher,Week\n\
             Maths,Mon,08:50,09:40,12,Mrs Lee,\n\
             Art,Tuesday,1:20,2:10,,,B\n",
        )
        .expect("a list");
        assert_eq!(
            found.entries,
            [
                entry(0, 530, 580, "Maths", "12, Mrs Lee", Turn::Every),
                entry(1, 800, 850, "Art", "", Turn::B),
            ]
        );
        assert!(found.problems.is_empty());
    }

    #[test]
    fn a_list_without_names_is_read_in_the_order_the_app_gives() {
        let found = read("Mon-Fri;09:00;17:00;Office;Leeds\n").expect("a list");
        assert_eq!(found.entries.len(), 5);
        assert_eq!(found.entries[4].place, "Leeds");
    }

    #[test]
    fn a_line_that_cannot_be_used_is_named_and_the_rest_are_kept() {
        let found = read(
            "day,time,title,week\nMon,08:50-09:40,Maths,\nMonth,09:40-10:30,Art,\n\n\
             Tue,10:40-09:30,Art,\nWed,09:40-10:30,,\nThu,09:40-10:30,Art,C\n",
        )
        .expect("a list");
        assert_eq!(found.entries.len(), 1);
        assert_eq!(
            found.problems,
            [
                "Line 3 is left out. It does not say which day.",
                "Line 5 is left out. It has no start and end that go together.",
                "Line 6 is left out. It does not say what it is.",
                "Line 7 is left out. It has a week that is not A or B.",
            ]
        );
    }

    #[test]
    fn a_grid_with_the_days_along_the_top_is_read() {
        let found = read(
            ",Monday,Tuesday\n08:50 - 09:40,\"Maths\nRoom 12\nMrs Lee\",\"Art, Studio\"\n\
             \"1 (10:00-10:50)\",,French\nLunch,,\n3,PE,\n",
        )
        .expect("a grid");
        assert_eq!(
            found.entries,
            [
                entry(0, 530, 580, "Maths", "Room 12, Mrs Lee", Turn::Every),
                entry(1, 530, 580, "Art", "Studio", Turn::Every),
                entry(1, 600, 650, "French", "", Turn::Every),
            ]
        );
        // The first cell of line 2 is spread over three lines.
        assert_eq!(
            found.problems,
            ["Line 7 is left out. It has no start and end beside it."]
        );
    }

    #[test]
    fn a_grid_with_only_starts_runs_each_row_on_to_the_next() {
        let found =
            read("Time\tMon\tTue\n9:00\tMaths\tArt\n10:00\tFrench\t\n11:00\t\t\n").expect("a grid");
        assert_eq!(found.entries.len(), 3);
        assert_eq!((found.entries[2].start, found.entries[2].end), (600, 660));
    }

    #[test]
    fn a_numbered_period_is_not_taken_for_an_hour() {
        let found = read(",,Mon,Tue\n1,9:00,Maths,Art\n2,10:00,French,PE\n3,11:00,,\n");
        let entries = found.expect("a grid").entries;
        assert_eq!((entries[0].start, entries[0].end), (540, 600));
        let bare = read(",Mon,Tue\n1,Maths,Art\n2,French,PE\n").expect("a grid");
        assert!(bare.entries.is_empty());
        assert_eq!(bare.problems.len(), 2);
    }

    #[test]
    fn a_file_that_is_no_timetable_says_what_is_needed() {
        assert!(read("").is_err());
        assert!(read("Dear parents,\nthe timetable is attached.\n").is_err());
        assert!(read("name,age\nAda,9\n").is_err());
    }

    #[test]
    fn letters_survive_every_way_a_spreadsheet_saves_them() {
        assert_eq!(text(b"\xef\xbb\xbfCaf\xc3\xa9"), "Caf\u{e9}");
        assert_eq!(text(b"Caf\xe9"), "Caf\u{e9}");
        assert_eq!(text(b"\xff\xfeC\0\xe9\0"), "C\u{e9}");
    }

    #[test]
    fn a_file_cut_short_anywhere_is_read_without_harm() {
        let whole = "day,time,title\nMon,08:50-09:40,\"Maths, \"\"further\"\"\"\n";
        for end in 0..whole.len() {
            let _ = read(&whole[..end]);
        }
        assert_eq!(
            read(whole).expect("a list").entries[0].title,
            "Maths, \"further\""
        );
    }
}

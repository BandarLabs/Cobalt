//! What is written down between one opening and the next.
//!
//! One small file in lines of plain text: the novel being read, and for every
//! novel started its length, its days, where the next part begins and what
//! has been read. A novel that is not among those the app came with has a
//! line of its own with its title and author, since nothing else here knows
//! them. A line this version cannot read is passed over, so a file
//! from a later version, or one with a damaged line, still gives back
//! everything else in it.

use crate::course::{Course, Past};
use crate::days::Days;
use crate::novels::{self, Novel, LENGTHS};

/// The key it is kept under.
pub const KEY: &str = "courses-v1";

/// Where a record that could not be read is put by.
pub const UNREAD_KEY: &str = "courses-v1.unread";

const HEADER: &str = "instalments 1";

/// Every novel started, and which of them is being read now.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Saved {
    pub current: Option<u32>,
    /// Where the part that is open starts, so a reader switched off in the
    /// middle of an old part comes back to it.
    pub open: Option<u32>,
    pub courses: Vec<Course>,
    /// Novels found by a search or sent by the owner, which are kept on the
    /// reader and are not in the lists the app came with.
    pub books: Vec<Novel>,
}

impl Saved {
    pub fn course(&self, id: u32) -> Option<&Course> {
        self.courses.iter().find(|course| course.id == id)
    }

    pub fn course_mut(&mut self, id: u32) -> Option<&mut Course> {
        self.courses.iter_mut().find(|course| course.id == id)
    }

    pub fn book(&self, id: u32) -> Option<&Novel> {
        self.books.iter().find(|book| book.id == id)
    }

    /// Keeps what is known about a novel the app did not come with.
    pub fn keep_book(&mut self, book: Novel) {
        self.books.retain(|known| known.id != book.id);
        self.books.push(book);
    }

    /// Forgets a novel altogether.
    pub fn remove(&mut self, id: u32) {
        self.books.retain(|book| book.id != id);
        self.courses.retain(|course| course.id != id);
        if self.current == Some(id) {
            self.current = None;
            self.open = None;
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        let day = |day: Option<i64>| day.map_or_else(|| "-".to_owned(), |day| day.to_string());
        let mut out = format!("{HEADER}\n");
        if let Some(id) = self.current {
            let _ = writeln!(out, "current {id}");
        }
        if let Some(from) = self.open {
            let _ = writeln!(out, "open {from}");
        }
        for book in &self.books {
            out.push_str(&written(book));
        }
        for course in &self.courses {
            let _ = writeln!(
                out,
                "novel {} {} {} {} {} {}",
                course.id,
                course.minutes,
                course.days.bits(),
                course.from,
                day(course.last),
                if course.finished {
                    "finished"
                } else {
                    "reading"
                },
            );
            for past in &course.past {
                let _ = writeln!(
                    out,
                    "{} {} {} {}",
                    if past.left_out { "out" } else { "read" },
                    past.from,
                    past.to,
                    day(past.day),
                );
            }
        }
        out.into_bytes()
    }

    /// Reads the file back, or nothing if it is some other file.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(bytes);
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let mut saved = Self::default();
        // Whether the parts that follow belong to the last novel read. They
        // do not when its own line was the damaged one.
        let mut belongs = false;
        for line in lines {
            if let Some(book) = line.strip_prefix("book\t") {
                if let Some(book) = novel_line(book) {
                    saved.keep_book(book);
                }
                continue;
            }
            let mut fields = line.split(' ');
            match fields.next() {
                Some("current") => {
                    saved.current = fields.next().and_then(|id| id.parse().ok());
                }
                Some("open") => {
                    saved.open = fields.next().and_then(|from| from.parse().ok());
                }
                Some("novel") => {
                    let course = novel(&mut fields).filter(|course: &Course| {
                        saved.course(course.id).is_none()
                            && (novels::find(course.id).is_some()
                                || saved.book(course.id).is_some())
                    });
                    belongs = course.is_some();
                    saved.courses.extend(course);
                }
                Some(kind @ ("read" | "out")) if belongs => {
                    if let (Some(past), Some(course)) =
                        (past(&mut fields, kind == "out"), saved.courses.last_mut())
                    {
                        course.past.push(past);
                    }
                }
                _ => {}
            }
        }
        saved.current = saved.current.filter(|id| saved.course(*id).is_some());
        Some(saved)
    }
}

/// The line of a novel the app did not come with.
fn written(book: &Novel) -> String {
    let files: Vec<String> = book.files.iter().map(u32::to_string).collect();
    let fields = [
        book.id.to_string(),
        files.join("+"),
        book.words.to_string(),
        book.thousands.to_string(),
        book.language.clone(),
        book.title.clone(),
        book.author.clone(),
        book.translator.clone(),
        book.opening.clone(),
    ];
    let clear = fields.map(|field| field.replace(['\t', '\n', '\r'], " "));
    format!("book\t{}\n", clear.join("\t"))
}

fn novel_line(line: &str) -> Option<Novel> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [id, files, words, thousands, language, title, author, translator, opening] = fields[..]
    else {
        return None;
    };
    if title.is_empty() {
        return None;
    }
    Some(Novel {
        id: id.parse().ok()?,
        files: files
            .split('+')
            .filter_map(|file| file.parse().ok())
            .collect(),
        words: words.parse().ok()?,
        counted: true,
        thousands: thousands.parse().ok()?,
        language: language.to_owned(),
        title: title.to_owned(),
        author: author.to_owned(),
        translator: translator.to_owned(),
        opening: opening.to_owned(),
        ..Novel::default()
    })
}

fn novel<'a>(fields: &mut impl Iterator<Item = &'a str>) -> Option<Course> {
    let id = fields.next()?.parse().ok()?;
    let minutes = fields.next()?.parse().ok()?;
    let days = fields.next()?.parse().ok().and_then(Days::from_bits)?;
    Some(Course {
        id,
        minutes: if LENGTHS.contains(&minutes) {
            minutes
        } else {
            LENGTHS[1]
        },
        days,
        from: fields.next()?.parse().ok()?,
        last: day(fields.next()?)?,
        finished: fields.next()? == "finished",
        past: Vec::new(),
    })
}

fn past<'a>(fields: &mut impl Iterator<Item = &'a str>, left_out: bool) -> Option<Past> {
    let (from, to) = (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
    let day = day(fields.next()?)?;
    (from < to).then_some(Past {
        from,
        to,
        day,
        left_out,
    })
}

/// A day, no day, or a field that is neither.
#[allow(
    clippy::option_option,
    reason = "a missing day and a damaged field are different answers"
)]
fn day(field: &str) -> Option<Option<i64>> {
    if field == "-" {
        Some(None)
    } else {
        field.parse().ok().map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::Saved;
    use crate::course::{Course, Past};
    use crate::days::Days;
    use crate::novels::Novel;

    fn saved() -> Saved {
        let mut hound = Course::new(2852, 20, Days::EVERY);
        hound.from = 900;
        hound.last = Some(20_812);
        hound.past = vec![
            Past {
                from: 0,
                to: 400,
                day: Some(20_811),
                left_out: false,
            },
            Past {
                from: 400,
                to: 900,
                day: None,
                left_out: true,
            },
        ];
        let mut cranford = Course::new(394, 10, Days::from_bits(3).unwrap());
        cranford.finished = true;
        Saved {
            current: Some(2852),
            open: Some(400),
            courses: vec![hound, cranford],
            books: Vec::new(),
        }
    }

    #[test]
    fn what_is_saved_comes_back_as_it_was() {
        assert_eq!(Saved::decode(&saved().encode()), Some(saved()));
        let empty = Saved::default();
        assert_eq!(Saved::decode(&empty.encode()), Some(empty));
    }

    #[test]
    fn a_file_written_by_the_first_version_still_opens() {
        let file = b"instalments 1\ncurrent 2852\nopen 400\n\
                     novel 2852 20 127 900 20812 reading\nread 0 400 20811\nout 400 900 -\nnovel 394 10 3 0 - finished\n";
        assert_eq!(Saved::decode(file), Some(saved()));
    }

    #[test]
    fn a_novel_the_app_did_not_come_with_keeps_its_title_and_author() {
        let mut saved = saved();
        saved.keep_book(Novel {
            id: 71_564,
            files: vec![71_564, 71_565],
            title: "Luke\u{2019}s Wife".to_owned(),
            author: "Somebody".to_owned(),
            words: 64_000,
            counted: true,
            opening: "A line\tof verse".to_owned(),
            ..Novel::default()
        });
        saved.courses.push(Course::new(71_564, 20, Days::EVERY));
        let read = Saved::decode(&saved.encode()).unwrap();
        assert_eq!(read.courses, saved.courses);
        let book = read.book(71_564).unwrap();
        assert_eq!(book.files, [71_564, 71_565]);
        assert_eq!(book.opening, "A line of verse");
        // Without its line nobody could say what the course is of.
        let bare =
            b"instalments 1\ncurrent 71564\nbook\t71564\tdamaged\nnovel 71564 20 127 0 - reading\n";
        let read = Saved::decode(bare).unwrap();
        assert!(read.courses.is_empty() && read.current.is_none());
    }

    #[test]
    fn a_damaged_line_costs_only_itself() {
        let file = b"instalments 1\ncurrent 2852\nnovel 2852 20 127 900 20812 reading\n\
                     read 0 four 20811\nout 400 900 -\nlater 5\n\
                     novel 36 20 0 0 - reading\nread 0 500 -\nnovel 394 10 3 0 - finished\n";
        let read = Saved::decode(file).unwrap();
        assert_eq!(read.courses.len(), 2);
        assert_eq!(read.course(2852).unwrap().past.len(), 1);
        // The part under the damaged novel is nobody else's.
        assert!(read.course(394).unwrap().past.is_empty());
    }

    #[test]
    fn a_file_that_is_something_else_is_refused() {
        assert_eq!(Saved::decode(b""), None);
        assert_eq!(Saved::decode(b"{\"current\": 1}"), None);
        assert_eq!(Saved::decode(&[0xff, 0xfe, 0x00]), None);
    }

    #[test]
    fn a_length_this_version_does_not_offer_becomes_twenty_minutes() {
        let read = Saved::decode(b"instalments 1\nnovel 36 45 127 0 - reading\n").unwrap();
        assert_eq!(read.courses[0].minutes, 20);
    }

    #[test]
    fn a_novel_that_is_removed_is_no_longer_the_one_being_read() {
        let mut saved = saved();
        saved.remove(2852);
        assert_eq!(saved.current, None);
        assert_eq!(saved.courses.len(), 1);
    }
}

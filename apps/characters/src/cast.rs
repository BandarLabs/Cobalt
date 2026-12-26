//! Who is who in a book, and what may be said of them by a given chapter.
//!
//! A person's names and descriptions are private to this module. The only way
//! to read them is through [`Person::known`], which needs to be told how far
//! the owner has read, so no screen can show a later fact by forgetting to
//! check.
//!
//! A cast list is plain text, the same for the lists in the app, the ones an
//! owner sends and the ones kept on the reader:
//!
//! ```text
//! title: War and Peace
//! author: Leo Tolstoy
//! part: Book 1 = 28
//!
//! 1 Anna Pavlovna Scherer
//! 1 = Annette
//! 1 : A maid of honour who gives receptions in Petersburg.
//! ```
//!
//! The number is the chapter a line becomes known in, counted from the first
//! chapter of the book whatever the parts call it. A line with no mark after
//! the number begins a person, `=` is another name, `:` is what is known of
//! them from that chapter on, and `!` is a note of the owner's own.
//!
//! The lists the app makes by reading a novel have two marks more: `"` is a
//! sentence of the novel's own, and `+` says how often the person is named in
//! each chapter, from the first.

use std::fmt;

/// The longest cast list taken.
pub const MAX_FILE: usize = 256 * 1024;
pub const MAX_PEOPLE: usize = 400;
/// The last chapter a list with no parts may name.
pub const MAX_CHAPTER: u16 = 999;
pub const MAX_NAME: usize = 120;
pub const MAX_ABOUT: usize = 400;
pub const MAX_NOTE: usize = 1000;
const MAX_NAMES: usize = 24;
const MAX_ABOUTS: usize = 60;
const MAX_PARTS: usize = 200;
const MAX_QUOTES: usize = 4;

/// A division of the book that counts its chapters from one again. A book
/// that is one run of chapters has a single part with no label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    pub label: String,
    pub chapters: u16,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Cast {
    pub title: String,
    pub author: String,
    /// The edition the names are spelled as in, for a translated book.
    pub edition: String,
    pub parts: Vec<Part>,
    /// The book has no chapters to count by, and is counted in tenths of its
    /// length. Everything here called a chapter is a tenth then.
    pub tenths: bool,
    pub people: Vec<Person>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Person {
    /// The first is the fullest, and the one shown once it has been read.
    names: Vec<(u16, String)>,
    about: Vec<(u16, String)>,
    /// Sentences of the novel's own.
    quotes: Vec<(u16, String)>,
    /// How often they are named in each chapter, from the first.
    seen: Vec<u16>,
    note: String,
}

/// What a reader at some chapter knows of a person.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Known<'a> {
    pub name: &'a str,
    pub others: Vec<&'a str>,
    pub about: Option<&'a str>,
    /// What the novel itself says, with the chapter it says it in.
    pub quotes: Vec<(u16, &'a str)>,
    /// How often they have been named in each chapter read, or nothing where
    /// a list does not say.
    pub seen: &'a [u16],
    /// The chapter the person is first named in.
    pub met: u16,
}

impl Known<'_> {
    /// The most that can be said of them in a line: who they are, or else
    /// the novel's own words.
    pub fn told(&self) -> Option<&str> {
        self.about
            .or_else(|| self.quotes.last().map(|(_, quote)| *quote))
    }
}

impl Person {
    pub fn new(chapter: u16, name: &str, about: &str) -> Self {
        let about = clean(about, MAX_ABOUT);
        Self {
            names: vec![(chapter, clean(name, MAX_NAME))],
            about: if about.is_empty() {
                Vec::new()
            } else {
                vec![(chapter, about)]
            },
            quotes: Vec::new(),
            seen: Vec::new(),
            note: String::new(),
        }
    }

    /// The person as somebody who has finished chapter `read` knows them, or
    /// nothing at all if they have not met.
    pub fn known(&self, read: u16) -> Option<Known<'_>> {
        let mut names = self.names.iter().filter(|(chapter, _)| *chapter <= read);
        let name = names.next()?.1.as_str();
        Some(Known {
            name,
            others: names.map(|(_, name)| name.as_str()).collect(),
            about: self
                .about
                .iter()
                .rev()
                .find(|(chapter, _)| *chapter <= read)
                .map(|(_, about)| about.as_str()),
            quotes: self
                .quotes
                .iter()
                .filter(|(chapter, _)| *chapter <= read)
                .map(|(chapter, quote)| (*chapter, quote.as_str()))
                .collect(),
            seen: &self.seen[..self.seen.len().min(usize::from(read))],
            met: self
                .names
                .iter()
                .map(|(chapter, _)| *chapter)
                .min()
                .unwrap_or(0),
        })
    }

    /// What this person is filed under, whatever has been read. For matching
    /// one list against another and never for a screen.
    pub fn key(&self) -> &str {
        self.names.first().map_or("", |(_, name)| name)
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    pub fn set_note(&mut self, note: &str) {
        self.note = clean(note, MAX_NOTE);
    }

    /// Changes the name shown to somebody who has read this far.
    pub fn rename(&mut self, read: u16, name: &str) {
        let name = clean(name, MAX_NAME);
        if name.is_empty() {
            return;
        }
        if let Some(shown) = self.names.iter_mut().find(|(chapter, _)| *chapter <= read) {
            shown.1 = name;
        }
    }

    /// Adds another name. Returns whether there was room for it.
    pub fn also_called(&mut self, read: u16, name: &str) -> bool {
        let name = clean(name, MAX_NAME);
        if name.is_empty() || self.names.iter().any(|(_, known)| *known == name) {
            return true;
        }
        if self.names.len() == MAX_NAMES {
            return false;
        }
        self.names.push((read, name));
        true
    }

    /// Says who the person is, from this chapter on. What was said at an
    /// earlier chapter stays with that chapter.
    pub fn describe(&mut self, read: u16, about: &str) {
        let about = clean(about, MAX_ABOUT);
        if about.is_empty() {
            return;
        }
        if let Some(known) = self.about.iter_mut().find(|(chapter, _)| *chapter == read) {
            known.1 = about;
            return;
        }
        if self.about.len() == MAX_ABOUTS {
            self.about.remove(0);
        }
        self.about.push((read, about));
        self.about.sort_by_key(|(chapter, _)| *chapter);
    }
}

/// `text` on one line, without control characters, and no longer than `most`.
/// A mark at the front would be read back as part of the list's own writing.
pub fn clean(text: &str, most: usize) -> String {
    let line = text
        .split(|character: char| character.is_whitespace() || character.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut line = line.trim_start_matches(['=', ':', '!', '#', '+', ' ']);
    while let Some(rest) = line.strip_prefix("\" ") {
        line = rest.trim_start_matches(['=', ':', '!', '#', '+', ' ']);
    }
    line.chars()
        .take(most)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// `text` as it is compared: small letters, and the accents off the ones an
/// owner would not stop to type.
pub fn folded(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|character| match character {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            '\u{2019}' => '\'',
            other => other,
        })
        .collect()
}

impl Cast {
    /// The last chapter of the book, or the last a list may name when it does
    /// not say how the book is divided.
    pub fn last_chapter(&self) -> u16 {
        if self.parts.is_empty() {
            return MAX_CHAPTER;
        }
        self.parts
            .iter()
            .fold(0_u16, |total, part| total.saturating_add(part.chapters))
    }

    /// The part a chapter of the book is in, and its number there.
    pub fn within(&self, chapter: u16) -> Option<(usize, u16)> {
        let mut left = chapter.checked_sub(1)?;
        for (index, part) in self.parts.iter().enumerate() {
            if left < part.chapters {
                return Some((index, left + 1));
            }
            left -= part.chapters;
        }
        None
    }

    /// The number of the chapter before a part's first.
    pub fn before(&self, part: usize) -> u16 {
        self.parts
            .iter()
            .take(part)
            .fold(0_u16, |total, part| total.saturating_add(part.chapters))
    }

    /// Where a chapter is, as the book itself numbers it. Chapters are never
    /// called by their titles, which give things away.
    pub fn place(&self, chapter: u16) -> String {
        if chapter == 0 {
            return "Not started".to_owned();
        }
        if self.tenths {
            return percent(chapter);
        }
        match self.within(chapter) {
            Some((part, _)) if self.stands_alone(part) => self.parts[part].label.clone(),
            Some((part, number)) if !self.parts[part].label.is_empty() => {
                format!("{}, chapter {number}", self.parts[part].label)
            }
            Some((_, number)) => format!("Chapter {number}"),
            None => format!("Chapter {chapter}"),
        }
    }

    /// The same without the part, for a control with little room.
    pub fn short_place(&self, chapter: u16) -> String {
        if self.tenths {
            return percent(chapter);
        }
        match self.within(chapter) {
            Some((part, _)) if self.stands_alone(part) => self.parts[part].label.clone(),
            Some((_, number)) => format!("Chapter {number}"),
            None => format!("Chapter {chapter}"),
        }
    }

    /// Where something in a chapter is, after a verb: "in chapter 5", or "by
    /// 30%" in a book counted in tenths.
    pub fn where_in(&self, chapter: u16) -> String {
        let place = self.place(chapter);
        if self.tenths {
            return format!("by {place}");
        }
        // A part keeps its capital, being named in the book.
        place.strip_prefix("Chapter ").map_or_else(
            || format!("in {place}"),
            |number| format!("in chapter {number}"),
        )
    }

    /// How long the book is, or how it is counted when it has no chapters.
    pub fn length(&self) -> String {
        match self.last_chapter() {
            _ if self.tenths => "Counted in tenths".to_owned(),
            1 => "1 chapter".to_owned(),
            last => format!("{last} chapters"),
        }
    }

    /// A part that is a single chapter with a name, such as a finale.
    pub fn stands_alone(&self, part: usize) -> bool {
        self.parts
            .get(part)
            .is_some_and(|part| part.chapters == 1 && !part.label.is_empty())
    }

    /// Adds what reading the novel found out to a list somebody wrote: the
    /// novel's own words for each person, and how often each is named.
    pub fn add_told(&mut self, told: Self) {
        for person in told.people {
            let written = self
                .people
                .iter_mut()
                .find(|written| written.key() == person.key());
            if let Some(written) = written {
                written.quotes = person.quotes;
                written.seen = person.seen;
            }
        }
    }

    /// Takes the place of an older list of the same book, keeping the people
    /// and notes the owner added to it.
    pub fn take_over(&mut self, old: Self) {
        for person in old.people {
            let key = folded(person.key());
            let same = self.people.iter().position(|new| folded(new.key()) == key);
            if let Some(index) = same {
                if self.people[index].note.is_empty() {
                    self.people[index].note = person.note;
                }
            } else if self.people.len() < MAX_PEOPLE {
                self.people.push(person);
            }
        }
    }
}

/// How much of a book is read at the end of a tenth of it.
fn percent(tenth: u16) -> String {
    format!("{}%", tenth.saturating_mul(10))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wrong {
    NotText,
    NoTitle,
    NoPeople,
    TooManyPeople,
    Part,
    BeforeAnyone,
    Empty,
    TooLong,
    TooMuch,
    /// A chapter past the end of the parts listed, and how many there are.
    PastTheEnd(u16),
}

/// What is wrong with a list, and the line it is wrong on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fault {
    pub line: usize,
    pub wrong: Wrong,
}

impl fmt::Display for Fault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let line = self.line;
        match self.wrong {
            Wrong::NotText => {
                formatter.write_str("It is not plain text. Save it as a text file in UTF-8.")
            }
            Wrong::NoTitle => formatter
                .write_str("It does not name the book. Begin it with a line such as title: Emma."),
            Wrong::NoPeople => formatter.write_str("It has no people in it."),
            Wrong::TooManyPeople => {
                write!(formatter, "It has more than {MAX_PEOPLE} people in it.")
            }
            Wrong::Part => write!(
                formatter,
                "Line {line} should give a part and its chapters, such as part: Book 1 = 28."
            ),
            Wrong::BeforeAnyone => {
                write!(formatter, "Line {line} comes before the first person.")
            }
            Wrong::Empty => write!(formatter, "Line {line} has a chapter and nothing after it."),
            Wrong::TooLong => write!(formatter, "Line {line} is too long."),
            Wrong::TooMuch => write!(
                formatter,
                "The person on line {line} has too many names or descriptions."
            ),
            Wrong::PastTheEnd(last) => write!(
                formatter,
                "Line {line} names a chapter after the last. By this list the book has {last}."
            ),
        }
    }
}

/// Reads a list sent from the computer.
///
/// # Errors
///
/// Says what is wrong and where, for the owner to put right.
pub fn parse(bytes: &[u8]) -> Result<Cast, Fault> {
    let whole = |wrong| Fault { line: 0, wrong };
    let text = std::str::from_utf8(bytes).map_err(|_| whole(Wrong::NotText))?;
    let cast = read(text)?;
    if cast.title.is_empty() {
        return Err(whole(Wrong::NoTitle));
    }
    if cast.people.is_empty() {
        return Err(whole(Wrong::NoPeople));
    }
    Ok(cast)
}

/// The value of a line at the head of the list, such as `title: Emma`.
fn header<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let (found, value) = line.split_once(':')?;
    found
        .trim()
        .eq_ignore_ascii_case(name)
        .then(|| value.trim())
}

fn part(value: &str) -> Option<Part> {
    let (label, chapters) = value.rsplit_once('=')?;
    let chapters = chapters.trim().parse::<u16>().ok()?;
    (1..=MAX_CHAPTER).contains(&chapters).then(|| Part {
        label: clean(label, 60),
        chapters,
    })
}

/// Splits the chapter off the front of a line. A line without one is known
/// from wherever the person is.
fn chapter_of(line: &str) -> (Option<u16>, &str) {
    let digits = line
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(line.len());
    match line[..digits].parse::<u16>() {
        Ok(chapter) => (Some(chapter), line[digits..].trim_start()),
        Err(_) => (None, line),
    }
}

/// Reads a list whose title and people may still be to come, as the ones an
/// owner starts on the reader are.
///
/// # Errors
///
/// Says what is wrong and on which line.
pub fn read(text: &str) -> Result<Cast, Fault> {
    let mut cast = Cast::default();
    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        let fault = |wrong| Fault {
            line: index + 1,
            wrong,
        };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if cast.people.is_empty() {
            if let Some(value) = header(line, "title") {
                cast.title = clean(value, MAX_NAME);
                continue;
            }
            if let Some(value) = header(line, "author") {
                cast.author = clean(value, MAX_NAME);
                continue;
            }
            if let Some(value) = header(line, "edition") {
                cast.edition = clean(value, MAX_NAME);
                continue;
            }
            if header(line, "tenths").is_some() {
                cast.tenths = true;
                cast.parts = vec![Part {
                    label: String::new(),
                    chapters: 10,
                }];
                continue;
            }
            if let Some(value) = header(line, "part").filter(|_| !cast.tenths) {
                if cast.parts.len() == MAX_PARTS {
                    return Err(fault(Wrong::Part));
                }
                cast.parts
                    .push(part(value).ok_or_else(|| fault(Wrong::Part))?);
                if cast.last_chapter() > MAX_CHAPTER {
                    return Err(fault(Wrong::Part));
                }
                continue;
            }
        }
        read_line(&mut cast, line).map_err(fault)?;
    }
    Ok(cast)
}

fn read_line(cast: &mut Cast, line: &str) -> Result<(), Wrong> {
    let last = cast.last_chapter();
    let (chapter, rest) = chapter_of(line);
    if chapter.is_some_and(|chapter| chapter > last) {
        return Err(Wrong::PastTheEnd(last));
    }
    if let Some(counts) = rest.strip_prefix('+') {
        let person = cast.people.last_mut().ok_or(Wrong::BeforeAnyone)?;
        person.seen = counts
            .split_whitespace()
            .take(usize::from(last))
            .map(|count| count.parse().unwrap_or(0))
            .collect();
        return Ok(());
    }
    let (mark, most) = match rest.chars().next() {
        // A name can begin with a speech mark. The mark of a quotation has a
        // space after it.
        Some(mark @ '"') if rest[1..].starts_with(' ') => (Some(mark), MAX_ABOUT),
        Some(mark @ '=') => (Some(mark), MAX_NAME),
        Some(mark @ ':') => (Some(mark), MAX_ABOUT),
        Some(mark @ '!') => (Some(mark), MAX_NOTE),
        _ => (None, MAX_NAME),
    };
    // Cut to one more than the limit, so a line that is over it can be told
    // from one that just fits.
    let words = clean(rest.strip_prefix("\" ").unwrap_or(rest), most + 1);
    if words.is_empty() {
        return Err(Wrong::Empty);
    }
    if words.chars().count() > most {
        return Err(Wrong::TooLong);
    }
    let Some(mark) = mark else {
        if cast.people.len() == MAX_PEOPLE {
            return Err(Wrong::TooManyPeople);
        }
        cast.people
            .push(Person::new(chapter.unwrap_or(0), &words, ""));
        return Ok(());
    };
    let person = cast.people.last_mut().ok_or(Wrong::BeforeAnyone)?;
    let chapter = chapter.unwrap_or(person.names[0].0);
    match mark {
        '=' if person.names.len() == MAX_NAMES => return Err(Wrong::TooMuch),
        '=' => person.names.push((chapter, words)),
        ':' if person.about.len() == MAX_ABOUTS => return Err(Wrong::TooMuch),
        ':' => {
            person.about.push((chapter, words));
            person.about.sort_by_key(|(chapter, _)| *chapter);
        }
        '"' if person.quotes.len() == MAX_QUOTES => return Err(Wrong::TooMuch),
        '"' => {
            person.quotes.push((chapter, words));
            person.quotes.sort_by_key(|(chapter, _)| *chapter);
        }
        _ => person.note = words,
    }
    Ok(())
}

/// Writes a list the way it is read, for the reader's own store and for a
/// copy on the computer.
pub fn write(cast: &Cast) -> String {
    let mut out = String::new();
    let mut line = |words: String| {
        out.push_str(words.trim_end());
        out.push('\n');
    };
    for (name, value) in [
        ("title", &cast.title),
        ("author", &cast.author),
        ("edition", &cast.edition),
    ] {
        if !value.is_empty() {
            line(format!("{name}: {value}"));
        }
    }
    if cast.tenths {
        line("tenths: yes".to_owned());
    }
    for part in cast.parts.iter().filter(|_| !cast.tenths) {
        line(format!("part: {} = {}", part.label, part.chapters));
    }
    for person in &cast.people {
        line(String::new());
        for (index, (chapter, name)) in person.names.iter().enumerate() {
            let mark = if index == 0 { "" } else { "= " };
            line(format!("{chapter} {mark}{name}"));
        }
        for (chapter, about) in &person.about {
            line(format!("{chapter} : {about}"));
        }
        for (chapter, quote) in &person.quotes {
            line(format!("{chapter} \" {quote}"));
        }
        if !person.seen.is_empty() {
            let seen: Vec<String> = person.seen.iter().map(u16::to_string).collect();
            line(format!("0 + {}", seen.join(" ")));
        }
        if !person.note.is_empty() {
            line(format!("0 ! {}", person.note));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMMA: &str = "title: Emma\nauthor: Jane Austen\npart: Volume 1 = 18\npart: Volume 2 = 18\npart: Finale = 1\n\n1 Emma Woodhouse\n1 = Emma\n1 : Handsome, clever and rich.\n\n3 Miss Smith\n4 = Harriet\n3 : A girl of seventeen.\n20 : Emma's friend.\n0 ! Ask who her father is\n";

    #[test]
    fn a_book_without_chapters_is_counted_by_how_much_is_read() {
        let text = "title: Mrs. Dalloway\ntenths: yes\n\n1 Clarissa\n\n3 Septimus\n";
        let cast = read(text).expect("a list");
        assert_eq!(cast.last_chapter(), 10);
        assert_eq!(cast.place(0), "Not started");
        assert_eq!(cast.place(3), "30%");
        assert_eq!(cast.where_in(3), "by 30%");
        assert_eq!(emma().where_in(3), "in Volume 1, chapter 3");
        assert_eq!(write(&cast), text);
        assert!(read("title: A\ntenths: yes\n11 Late").is_err());
    }

    fn emma() -> Cast {
        parse(EMMA.as_bytes()).expect("a list")
    }

    #[test]
    fn a_person_is_not_there_before_the_chapter_that_names_them() {
        let cast = emma();
        let harriet = &cast.people[1];
        assert_eq!(harriet.known(2), None);
        let first = harriet.known(3).expect("met");
        assert_eq!(first.name, "Miss Smith");
        assert!(first.others.is_empty());
        assert_eq!(first.about, Some("A girl of seventeen."));
        assert_eq!(harriet.known(4).expect("met").others, ["Harriet"]);
        assert_eq!(
            harriet.known(20).expect("met").about,
            Some("Emma's friend.")
        );
    }

    #[test]
    fn a_fuller_name_replaces_the_first_one_only_once_it_has_been_read() {
        let cast = read("5 Prince Andrew Bolkonski\n2 = Andrew\n").expect("a list");
        let known = cast.people[0].known(3).expect("met");
        assert_eq!((known.name, known.met), ("Andrew", 2));
        let known = cast.people[0].known(5).expect("met");
        assert_eq!(known.name, "Prince Andrew Bolkonski");
        assert_eq!(known.others, ["Andrew"]);
    }

    #[test]
    fn a_list_is_written_the_way_it_is_read() {
        assert_eq!(write(&emma()), EMMA);
        assert_eq!(read(&write(&emma())), Ok(emma()));
    }

    #[test]
    fn chapters_are_named_as_the_book_numbers_them() {
        let cast = emma();
        assert_eq!(cast.last_chapter(), 37);
        for (chapter, words) in [
            (0, "Not started"),
            (18, "Volume 1, chapter 18"),
            (19, "Volume 2, chapter 1"),
            (37, "Finale"),
        ] {
            assert_eq!(cast.place(chapter), words);
        }
        assert_eq!(cast.short_place(19), "Chapter 1");
        assert_eq!(cast.within(38), None);
        assert_eq!(cast.before(1), 18);
        assert_eq!(Cast::default().place(12), "Chapter 12");
    }

    #[test]
    fn a_list_with_no_chapters_in_it_is_known_from_the_start() {
        let cast = parse(b"\xef\xbb\xbfTITLE: Ours\r\n\r\nAnna\r\n: The aunt\r\n= Nan\r\nBen\r\n")
            .expect("a list");
        assert_eq!(cast.title, "Ours");
        let anna = cast.people[0].known(0).expect("there from the start");
        assert_eq!((anna.name, anna.about), ("Anna", Some("The aunt")));
        assert_eq!(anna.others, ["Nan"]);
        assert_eq!(cast.people.len(), 2);
    }

    #[test]
    fn a_damaged_list_is_refused_with_the_line_to_mend() {
        let long = format!("title: A\n1 {}", "x".repeat(MAX_NAME + 1));
        let crowd = format!("title: A\n{}", "Ann\n".repeat(MAX_PEOPLE + 1));
        for (text, line, wrong) in [
            ("", 0, Wrong::NoTitle),
            ("1 Anna\n", 0, Wrong::NoTitle),
            ("title: A\n", 0, Wrong::NoPeople),
            ("title: A\npart: One\n1 Anna", 2, Wrong::Part),
            ("title: A\npart: One = 0\n1 Anna", 2, Wrong::Part),
            ("title: A\n1 = Anna", 2, Wrong::BeforeAnyone),
            ("title: A\n1 Anna\n2 :", 3, Wrong::Empty),
            ("title: A\npart: = 3\n\n4 Anna", 4, Wrong::PastTheEnd(3)),
            (&long, 2, Wrong::TooLong),
            (&crowd, MAX_PEOPLE + 2, Wrong::TooManyPeople),
        ] {
            assert_eq!(parse(text.as_bytes()), Err(Fault { line, wrong }));
        }
        assert_eq!(
            parse(&[b't', 0xff, 0xfe]).expect_err("not text").wrong,
            Wrong::NotText
        );
    }

    #[test]
    fn what_an_owner_types_cannot_be_read_back_as_something_else() {
        let mut cast = Cast::default();
        let mut person = Person::new(3, "= 12\nMonkeys", " : a\tfilm ");
        assert!(person.also_called(4, "12"));
        person.set_note("! see\nchapter 9");
        cast.people.push(person);
        let back = read(&write(&cast)).expect("a list");
        assert_eq!(back, cast);
        assert_eq!(back.people[0].key(), "12 Monkeys");
        assert_eq!(back.people[0].note(), "see chapter 9");
    }

    #[test]
    fn a_new_description_starts_where_the_owner_is_and_leaves_the_old_one_behind() {
        let mut person = Person::new(2, "Rosa", "A maid.");
        person.describe(9, "The heiress.");
        person.describe(9, "An heiress.");
        assert_eq!(person.known(8).expect("met").about, Some("A maid."));
        assert_eq!(person.known(9).expect("met").about, Some("An heiress."));
        person.rename(9, "Rosa Hale");
        assert_eq!(person.known(2).expect("met").name, "Rosa Hale");
    }

    #[test]
    fn a_new_copy_of_a_list_keeps_what_the_owner_added_to_the_old_one() {
        let mut old = emma();
        old.people[0].set_note("Mine");
        old.people.push(Person::new(5, "Mr. Elton", ""));
        let mut new = parse(b"title: Emma\n1 Emma Woodhouse\n").expect("a list");
        new.take_over(old);
        assert_eq!(new.people.len(), 3);
        assert_eq!(new.people[0].note(), "Mine");
    }

    #[test]
    fn what_the_novel_says_and_how_often_wait_for_their_chapters() {
        let text = "title: Emma\npart:  = 9\n\n2 Mr. Elton\n2 \" \u{201c}Mr. Elton is a very pretty young man.\u{201d}\n6 \" He sighed.\n0 + 0 4 0 1 0 12\n";
        let cast = parse(text.as_bytes()).expect("a list");
        let elton = &cast.people[0];
        let known = elton.known(4).expect("met");
        assert_eq!(known.seen, [0, 4, 0, 1]);
        assert_eq!(known.quotes.len(), 1);
        assert_eq!(known.told(), Some(known.quotes[0].1));
        assert_eq!(elton.known(9).expect("met").told(), Some("He sighed."));
        assert_eq!(write(&cast), text);
        let doc = read("1 \"Doc\" Smith\n").expect("a list");
        assert_eq!(doc.people[0].key(), "\"Doc\" Smith");
    }

    #[test]
    fn names_are_compared_without_their_accents() {
        assert_eq!(folded("Mercédès D\u{2019}Épinay"), "mercedes d'epinay");
    }
}

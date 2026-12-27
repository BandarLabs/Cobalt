//! The pages the app prints: the front page, the lists of novels, the people
//! met so far, and one person.
//!
//! What is said about somebody comes from [`Known`], which holds only what
//! has been read.

use crate::books::{Book, Who};
use crate::cast::Known;
use crate::flow::{Card, Flow, Strip};
use crate::library::{filed_title, letter, Author, Novel};
use crate::sheet::{broken, title_lines, Entry, Measures, Printed, Setting, Sheet, Type};
use kobo_sdk::{drawable, DisplayMetrics};

/// How many people new in a chapter are each given the width of the page.
const FEW_NEW: usize = 4;
/// How many others somebody is most often with are named.
const COMPANIONS: usize = 6;

/// What stands over every page but the first: where this is, something to tap
/// at the far end, and the letters a list is filed under.
struct Running<'a> {
    left: &'a str,
    right: &'a str,
    action: &'a str,
    letters: &'a [char],
}

impl Running<'_> {
    /// Returns where what follows may start.
    fn draw(&self, sheet: &mut Sheet, face: &mut Type, measures: &Measures) -> i32 {
        let facts = (self.left, self.right);
        let y = if self.action.is_empty() {
            sheet.fact_line(face, facts, measures.mm(6), measures)
        } else {
            sheet.choice_line(face, facts, measures.mm(6), measures)
        };
        if !self.action.is_empty() {
            let half = sheet.width / 2;
            sheet.place(self.action, half, 0, half, y);
        }
        letter_strip(sheet, face, self.letters, y, measures) + measures.mm(24)
    }
}

/// The page to draw: by its number, or the one a piece of the run is on.
#[derive(Clone, Copy)]
enum Spot {
    Page(usize),
    Piece(usize),
}

/// A page as it is to be shown, and which of how many it is.
pub struct Leaf {
    pub printed: Printed,
    pub page: usize,
    pub pages: usize,
}

/// The paper and the type.
pub struct Press<'a> {
    face: &'a mut Type,
    measures: Measures,
    size: (i32, i32),
}

pub fn book_action(id: &str) -> String {
    format!("book-{id}")
}

pub fn person_action(who: Who) -> String {
    let whose = if who.own { "own" } else { "cast" };
    format!("person-{whose}-{}", who.index)
}

pub fn letter_action(letter: char) -> String {
    format!("letter-{}", letter.to_ascii_lowercase())
}

pub fn people(count: usize) -> String {
    if count == 1 {
        "1 person".to_owned()
    } else {
        format!("{count} people")
    }
}

fn shown(text: &str) -> String {
    drawable(text).into_owned()
}

/// A book the owner is in, as the front page gives it.
pub struct Reading {
    pub action: String,
    pub title: String,
    pub author: String,
    /// Where they are and how many people they have met.
    pub place: String,
}

/// What the front page is made of.
pub struct Front<'a> {
    pub reading: Vec<Reading>,
    /// How many there are, which can be more than are given here.
    pub all: usize,
    pub novels: &'a [Novel],
    pub authors: usize,
}

/// The people of a chapter, each group in the order it is shown.
pub struct Chapter<'a> {
    pub new: Vec<&'a (Who, Known<'a>)>,
    pub here: Vec<&'a (Who, Known<'a>)>,
    pub before: Vec<&'a (Who, Known<'a>)>,
}

impl<'a> Press<'a> {
    pub fn new(face: &'a mut Type, metrics: &DisplayMetrics, size: (i32, i32)) -> Self {
        Self {
            face,
            measures: Measures::of(metrics),
            size,
        }
    }

    /// Sets a run of pieces on as many pages as they take and draws one.
    /// `head` stands over the first page and `running` over the others, and
    /// `foot` is an index along the foot of the first.
    fn leaf(
        self,
        head: impl Fn(&mut Sheet, &mut Type, &Measures) -> i32,
        running: &Running<'_>,
        foot: &[Entry],
        spot: Spot,
        build: impl FnOnce(&mut Flow<'_>),
    ) -> Leaf {
        let Self {
            face,
            measures,
            size,
        } = self;
        // Both heads are drawn once off the page, to see how tall they are.
        let mut trial = Sheet::new((size.0, 1));
        let first = head(&mut trial, face, &measures);
        let later = running.draw(&mut trial, face, &measures);
        let bottom = size.1 - measures.mm(12);
        let turning = measures.foot_row + measures.mm(10);
        let rows = i32::try_from(foot.len().div_ceil(2)).unwrap_or(0);
        let index = if rows > 0 {
            rows * measures.foot_row + measures.heavy + measures.mm(20)
        } else {
            0
        };
        let mut flow = Flow::new(face, &measures).no_taller_than(bottom - turning - later);
        build(&mut flow);
        let mut pages = flow.pages(bottom - index - first, bottom - later);
        if pages.len() > 1 {
            pages = flow.pages(bottom - turning - index - first, bottom - turning - later);
        }
        let count = pages.len();
        let page = match spot {
            Spot::Page(page) => page.min(count - 1),
            Spot::Piece(piece) => pages
                .iter()
                .position(|page| page.contains(&piece))
                .unwrap_or(0),
        };
        let mut sheet = Sheet::new(size);
        let y = if page == 0 { first } else { later };
        flow.draw(&mut sheet, pages[page].clone(), y);
        if page == 0 {
            head(&mut sheet, face, &measures);
        } else {
            running.draw(&mut sheet, face, &measures);
        }
        let top = sheet.pager(face, (page, count), &measures);
        if page == 0 && !foot.is_empty() {
            sheet.index(face, foot, top - measures.mm(8), &measures);
        }
        Leaf {
            printed: sheet.finish(),
            page,
            pages: count,
        }
    }

    /// The front page: the book the owner is in, and the novels everybody
    /// has heard of.
    pub fn front(self, front: &Front<'_>, page: usize) -> Leaf {
        let novels = format!("{} novels", thousands(front.novels.len()));
        let foot = [
            Entry::new("search", "Find a novel", ""),
            Entry::new("authors", "Authors", front.authors.to_string()),
            Entry::new("titles", "Titles A to Z", ""),
            Entry::new("add-book", "Add a novel", ""),
        ];
        self.leaf(
            |sheet, face, measures| {
                let facts = (novels.as_str(), "Shown as far as you have read");
                sheet.nameplate(face, "Characters", facts, measures) + measures.mm(30)
            },
            &Running {
                left: "Famous novels",
                right: "",
                action: "",
                letters: &[],
            },
            &foot,
            Spot::Page(page),
            |flow| {
                if let Some(first) = front.reading.first() {
                    flow.heading("You are reading");
                    flow.lead(first);
                    let others: Vec<Card> = front.reading[1..]
                        .iter()
                        .map(|book| Card {
                            action: book.action.clone(),
                            name: shown(&book.title),
                            said: shown(&book.place),
                        })
                        .collect();
                    if !others.is_empty() {
                        flow.gap(14);
                        flow.cards(others, (2, 1));
                    }
                    if front.all > front.reading.len() {
                        let all = format!("All {} of your books", front.all);
                        flow.index(vec![Entry::new("mine", all, "")]);
                    }
                    flow.gap(26);
                }
                flow.heading("Famous novels");
                flow.cards(novel_cards(front.novels.iter()), (2, 1));
            },
        )
    }

    /// Novels under a line of facts, with letters to jump by when the list is
    /// long enough to have them. `page` is nothing when the page wanted is the
    /// one a letter begins on.
    pub fn novels(
        self,
        facts: (&str, &str),
        novels: &[&Novel],
        kind: Shelf,
        wanted: Wanted,
    ) -> Leaf {
        let filed: Vec<Option<char>> = if kind == Shelf::Titles {
            novels
                .iter()
                .map(|novel| letter(&filed_title(&novel.title)))
                .collect()
        } else {
            Vec::new()
        };
        let cards = match kind {
            Shelf::OneAuthor => cards_of_one(novels.iter().copied()),
            _ => novel_cards(novels.iter().copied()),
        };
        self.lettered(facts, &filed, wanted, |flow| {
            flow.cards(cards, (2, 1));
        })
    }

    /// People found by a name, as cards.
    pub fn found(self, found: &[(Who, Known<'_>)], page: usize) -> Leaf {
        let facts = people(found.len());
        self.leaf(
            |sheet, face, measures| {
                sheet.fact_line(face, (&facts, ""), measures.mm(6), measures) + measures.mm(24)
            },
            &Running {
                left: &facts,
                right: "",
                action: "",
                letters: &[],
            },
            &[],
            Spot::Page(page),
            |flow| flow.cards(found.iter().map(|person| card(person)).collect(), (2, 3)),
        )
    }

    pub fn authors(self, facts: (&str, &str), authors: &[Author], wanted: Wanted) -> Leaf {
        let filed: Vec<Option<char>> = authors.iter().map(|author| letter(&author.filed)).collect();
        let entries: Vec<Entry> = authors
            .iter()
            .enumerate()
            .map(|(number, author)| {
                Entry::new(
                    format!("author-{number}"),
                    shown(&author.filed),
                    author.novels.to_string(),
                )
            })
            .collect();
        self.lettered(facts, &filed, wanted, |flow| {
            flow.index(entries);
        })
    }

    /// A list in order of the alphabet. `filed` is the letter of each thing in
    /// it, and `set` puts some of them down.
    fn lettered(
        self,
        facts: (&str, &str),
        filed: &[Option<char>],
        wanted: Wanted,
        set: impl FnOnce(&mut Flow<'_>),
    ) -> Leaf {
        let mut letters: Vec<char> = filed.iter().flatten().copied().collect();
        letters.dedup();
        let spot = match wanted {
            Wanted::Page(page) => Spot::Page(page),
            // Everything in the list is two to a row of the page.
            Wanted::Letter(letter) => {
                let at = filed.iter().position(|filed| *filed == Some(letter));
                Spot::Piece(at.unwrap_or(0) / 2)
            }
        };
        let running = Running {
            left: facts.0,
            right: facts.1,
            action: "",
            letters: &letters,
        };
        self.leaf(
            |sheet, face, measures| running.draw(sheet, face, measures),
            &running,
            &[],
            spot,
            set,
        )
    }

    /// A novel nobody has been met in yet: its title page.
    pub fn title_page(self, book: &Book, source: &str) -> Leaf {
        let to_choose = to_choose(book.cast());
        let cast = book.cast();
        let title = shown(&cast.title);
        let author = shown(&cast.author);
        let mut facts = vec![cast.length()];
        if cast.parts.len() > 1 {
            facts.push(format!("in {} parts", cast.parts.len()));
        }
        let words = if cast.tenths {
            "This novel has no chapters to count by. Say how much of it you have read, \
                 in tenths, and the people you have met by then are listed here, the \
                 newest first. Nobody is shown before you have read that far, and \
                 nothing here says who is still to come."
        } else {
            "Say how far you have read, and the people you have met by then are \
                 listed here, the ones new in each chapter first. Nobody is shown before \
                 their chapter, and nothing here says who is still to come."
        };
        let height = self.size.1;
        // The title gives way to what is said under it, so that both are on
        // the one page where they can be.
        let under = {
            let measures = &self.measures;
            let mut tall = |words: &str, setting: Setting| {
                let set = broken(self.face, words, measures.line, setting).len();
                i32::try_from(set).unwrap_or(0) * setting.leading
            };
            tall(words, measures.body) + tall(source, measures.small)
        };
        self.leaf(
            |sheet, face, measures| {
                let between =
                    measures.mm(150) + measures.foot_row + measures.kicker.leading * 13 / 10;
                let left = height - under - between;
                let room = (left - height / 24).clamp(height / 9, height / 3);
                let (set, setting) = title_lines(face, &title, measures.line, room, measures);
                let tall = i32::try_from(set.len()).unwrap_or(0) * setting.leading;
                let mut y = (left - tall).clamp(height / 24, height / 7);
                for line in &set {
                    y = sheet.centred(face, &line.text, y, setting);
                }
                y += measures.mm(24);
                if !author.is_empty() {
                    let mut kicker = measures.kicker;
                    kicker.size = kicker.size * 13 / 10;
                    kicker.leading = kicker.leading * 13 / 10;
                    y = sheet.centred(face, &author, y, kicker);
                }
                y += measures.mm(40);
                sheet.rule(measures.margin, y, measures.line, measures.heavy);
                let facts = facts.join(" ");
                let y = sheet.choice_line(face, (&facts, to_choose), y + measures.heavy, measures);
                let half = sheet.width / 2;
                let top = y - measures.foot_row;
                sheet.place("where", half, top, half, measures.foot_row);
                y + measures.mm(36)
            },
            &Running {
                left: &title,
                right: to_choose,
                action: "where",
                letters: &[],
            },
            &[],
            Spot::Page(0),
            |flow| {
                flow.text(words, flow.body());
                if !source.is_empty() {
                    flow.gap(20);
                    flow.text(source, flow.small());
                }
            },
        )
    }

    /// The people met by the end of a chapter, the ones new in it first.
    #[allow(clippy::too_many_lines)]
    pub fn cast(self, book: &Book, read: u16, chapter: &Chapter<'_>, page: usize) -> Leaf {
        let to_choose = to_choose(book.cast());
        let tenths = book.cast().tenths;
        let place = shown(&book.cast().place(read));
        let all = chapter.new.len() + chapter.here.len() + chapter.before.len();
        let facts = if chapter.new.is_empty() {
            format!("Nobody new · {} so far", people(all))
        } else {
            format!("{} new · {} so far", chapter.new.len(), people(all))
        };
        self.leaf(
            |sheet, face, measures| {
                let (set, mut setting) = title_lines(face, &place, measures.line, 0, measures);
                let mut lines = set;
                for tenths in [84, 72, 62, 54, 46] {
                    let larger = measures.heading(tenths);
                    if face.width(&place, larger) <= measures.line {
                        setting = larger;
                        lines = vec![crate::sheet::Line {
                            text: place.clone(),
                            indent: 0,
                            ends: true,
                        }];
                        break;
                    }
                }
                let mut y = measures.mm(10);
                for line in &lines {
                    y = sheet.centred(face, &line.text, y, setting);
                }
                y += measures.mm(16);
                sheet.rule(measures.margin, y, measures.line, measures.heavy);
                let top = y;
                let y = sheet.choice_line(face, (&facts, to_choose), y + measures.heavy, measures);
                let half = sheet.width / 2;
                sheet.place(
                    "where",
                    half,
                    top - measures.mm(20),
                    half,
                    y - top + measures.mm(30),
                );
                y + measures.mm(28)
            },
            &Running {
                left: &place,
                right: to_choose,
                action: "where",
                letters: &[],
            },
            &[],
            Spot::Page(page),
            |flow| {
                if !chapter.new.is_empty() {
                    flow.heading(if tenths {
                        "New in this tenth"
                    } else {
                        "New in this chapter"
                    });
                    if chapter.new.len() <= FEW_NEW {
                        for (who, known) in &chapter.new {
                            flow.newcomer(&person_action(*who), known);
                        }
                    } else {
                        flow.cards(chapter.new.iter().copied().map(card).collect(), (2, 4));
                    }
                    flow.gap(20);
                }
                if !chapter.here.is_empty() {
                    flow.heading(match (chapter.new.is_empty(), tenths) {
                        (true, false) => "In this chapter",
                        (false, false) => "Also in this chapter",
                        (true, true) => "In this tenth",
                        (false, true) => "Also in this tenth",
                    });
                    flow.cards(chapter.here.iter().copied().map(card).collect(), (2, 2));
                    flow.gap(20);
                }
                if chapter.before.is_empty() {
                    return;
                }
                let words = if chapter.here.is_empty() && chapter.new.is_empty() {
                    "Met so far"
                } else {
                    "Met before"
                };
                // With nobody to put above them there is room to say who the
                // rest are.
                if chapter.here.is_empty() && chapter.before.len() < 40 {
                    flow.heading(words);
                    flow.cards(chapter.before.iter().copied().map(card).collect(), (2, 2));
                    return;
                }
                // A number is the whole of a chapter's name only in a book
                // that is not divided.
                let numbered = book.cast().parts.len() == 1;
                flow.heading_with(
                    words,
                    match (numbered, tenths) {
                        (_, true) => "First named by",
                        (true, false) => "First named in chapter",
                        (false, false) => "",
                    },
                );
                let entries = chapter.before.iter().map(|(who, known)| {
                    let written = !book.note(*who).is_empty();
                    let met = if tenths {
                        book.cast().place(known.met)
                    } else {
                        known.met.to_string()
                    };
                    let note = match (written, numbered) {
                        (true, true) => format!("note \u{b7} {met}"),
                        (true, false) => "note".to_owned(),
                        (false, true) => met,
                        (false, false) => String::new(),
                    };
                    Entry::new(person_action(*who), shown(known.name), note)
                });
                flow.index(entries.collect());
            },
        )
    }

    /// Everything known of one person.
    #[allow(clippy::too_many_lines)]
    pub fn person(self, book: &Book, read: u16, who: Who, known: &Known<'_>, page: usize) -> Leaf {
        let cast = book.cast();
        let name = shown(known.name);
        let others = shown(&known.others.join(", "));
        let met = if known.met == 0 {
            "Known from the start".to_owned()
        } else {
            format!("First named {}", shown(&cast.where_in(known.met)))
        };
        let times: usize = known.seen.iter().map(|count| usize::from(*count)).sum();
        let times = match times {
            0 => String::new(),
            1 => "Named once so far".to_owned(),
            times => format!("Named {} times so far", thousands(times)),
        };
        let everybody = book.known(read);
        self.leaf(
            |sheet, face, measures| {
                let room = measures.mm(330);
                let (set, setting) = title_lines(face, &name, measures.line, room, measures);
                let mut y = measures.mm(12);
                for line in &set {
                    y = sheet.centred(face, &line.text, y, setting);
                }
                if !others.is_empty() {
                    y += measures.mm(10);
                    let also = format!("also {others}");
                    for line in crate::sheet::lines(face, &also, measures.line, measures.kicker) {
                        y = sheet.centred(face, &line.text, y, measures.kicker);
                    }
                }
                y += measures.mm(20);
                sheet.rule(measures.margin, y, measures.line, measures.heavy);
                let y = sheet.fact_line(face, (&met, &times), y + measures.heavy, measures);
                y + measures.mm(32)
            },
            &Running {
                left: &name,
                right: "",
                action: "",
                letters: &[],
            },
            &[],
            Spot::Page(page),
            |flow| {
                if let Some(about) = known.about {
                    flow.opening(&shown(about), flow.large());
                    flow.gap(30);
                }
                let note = book.note(who);
                if !note.is_empty() {
                    flow.heading("Your note");
                    flow.text(&shown(note), flow.body());
                    flow.gap(30);
                }
                for (number, (chapter, quote)) in known.quotes.iter().enumerate() {
                    let place = shown(&cast.place(*chapter));
                    flow.heading(&if number == 0 {
                        let at = shown(&cast.where_in(*chapter));
                        let at = at.strip_prefix("in ").unwrap_or(&at);
                        format!("In the book's own words, {at}")
                    } else {
                        place
                    });
                    if number == 0 && known.about.is_none() {
                        flow.opening(&shown(quote), flow.large());
                    } else {
                        flow.text(&shown(quote), flow.body());
                    }
                    flow.gap(30);
                }
                if known.seen.iter().any(|count| *count > 0) && read > 1 {
                    flow.heading(if cast.tenths {
                        "How often they are named in each tenth"
                    } else {
                        "How often they are named in each chapter"
                    });
                    flow.strip(strip(book, read, known.seen));
                    flow.gap(30);
                }
                let names = |people: Vec<&(Who, Known<'_>)>| -> Vec<Entry> {
                    people
                        .into_iter()
                        .map(|(who, known)| Entry::new(person_action(*who), shown(known.name), ""))
                        .collect()
                };
                let family = of_the_name(who, known, &everybody);
                if !family.is_empty() {
                    flow.heading("Others of the name");
                    flow.index(names(family));
                    flow.gap(30);
                }
                let company = companions(who, known, &everybody);
                if !company.is_empty() {
                    flow.heading(if cast.tenths {
                        "Most often in the same tenths"
                    } else {
                        "Most often in the same chapters"
                    });
                    flow.index(names(company));
                    flow.gap(30);
                }
            },
        )
    }
}

/// The page of a list to show: by its number, or the one a letter begins on.
#[derive(Clone, Copy, Debug)]
pub enum Wanted {
    Page(usize),
    Letter(char),
}

impl Flow<'_> {
    pub fn body(&self) -> Setting {
        self.measures().body
    }

    pub fn large(&self) -> Setting {
        self.measures().large
    }

    pub fn small(&self) -> Setting {
        self.measures().small
    }

    /// The book being read, as the first thing on the front page.
    fn lead(&mut self, book: &Reading) {
        let measures = *self.measures();
        let title = shown(&book.title);
        let room = measures.mm(230);
        let (set, setting) = title_lines(self.face(), &title, measures.line, room, &measures);
        self.lines(set, setting, false, Some(&book.action));
        self.hold();
        self.gap(8);
        self.hold();
        if !book.author.is_empty() {
            self.some_text(&shown(&book.author), measures.kicker, 1, &book.action);
            self.hold();
        }
        self.some_text(&shown(&book.place), measures.body, 1, &book.action);
        self.gap(20);
    }

    /// Somebody who is new in a chapter, across the page.
    fn newcomer(&mut self, action: &str, known: &Known<'_>) {
        let measures = *self.measures();
        self.some_text(&shown(known.name), measures.heading(46), 2, action);
        if let Some(told) = known.told() {
            self.hold();
            self.some_text(&shown(told), measures.body, 4, action);
        }
        self.gap(26);
    }
}

fn card((who, known): &(Who, Known<'_>)) -> Card {
    Card {
        action: person_action(*who),
        name: shown(known.name),
        said: shown(known.told().unwrap_or_default()),
    }
}

/// Which novels a list of them holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Shelf {
    /// All of them, by title, with letters to jump by.
    Titles,
    OneAuthor,
    Found,
}

/// The novels of one author, who need not be named again under each.
fn cards_of_one<'n>(novels: impl Iterator<Item = &'n Novel>) -> Vec<Card> {
    novels
        .map(|novel| Card {
            action: book_action(&novel.id),
            name: shown(&novel.title),
            said: match novel.chapters {
                0 => "Counted in tenths".to_owned(),
                1 => "1 chapter".to_owned(),
                chapters => format!("{chapters} chapters"),
            },
        })
        .collect()
}

fn novel_cards<'n>(novels: impl Iterator<Item = &'n Novel>) -> Vec<Card> {
    novels
        .map(|novel| Card {
            action: book_action(&novel.id),
            name: shown(&novel.title),
            said: shown(&novel.author),
        })
        .collect()
}

/// The letters a list has something under, in two rows. Returns where what
/// follows may start.
fn letter_strip(
    sheet: &mut Sheet,
    face: &mut Type,
    letters: &[char],
    y: i32,
    measures: &Measures,
) -> i32 {
    const ACROSS: i32 = 13;
    if letters.len() < 6 {
        return y;
    }
    let row = measures
        .mm(66)
        .max(measures.entry.leading + measures.mm(16));
    let setting = Setting {
        leading: row,
        ..measures.entry
    };
    let top = y + measures.mm(8);
    for letter in letters {
        let number = i32::try_from(u32::from(*letter)).unwrap_or(65) - 65;
        let (down, across) = (number / ACROSS, number % ACROSS);
        let left = measures.margin + across * measures.line / ACROSS;
        let width = measures.line / ACROSS;
        let word = letter.to_string();
        let x = left + (width - face.width(&word, setting)) / 2;
        sheet.write(face, &word, x, top + down * row, setting);
        sheet.place(letter_action(*letter), left, top + down * row, width, row);
    }
    let foot = top + 2 * row + measures.mm(8);
    sheet.rule(measures.margin, foot, measures.line, measures.light);
    foot + measures.light
}

/// How often somebody is named in each chapter read, with the first and the
/// last of the chapters named under it.
fn strip(book: &Book, read: u16, seen: &[u16]) -> Strip {
    let cast = book.cast();
    let mut counts = seen.to_vec();
    counts.resize(usize::from(read), 0);
    let mut before = 0;
    let mut parts = Vec::new();
    for part in &cast.parts {
        if before > 0 && before < read {
            parts.push(usize::from(before));
        }
        before = before.saturating_add(part.chapters);
    }
    Strip {
        counts,
        parts,
        first: shown(&cast.place(1)),
        last: shown(&cast.place(read)),
    }
}

/// The last word of a name, which is a family's when it has more than one.
fn family(name: &str) -> Option<String> {
    let mut words = name.split_whitespace();
    let first = words.next()?;
    let last = words.last()?;
    (last != first && last.chars().count() > 2).then(|| crate::cast::folded(last))
}

/// The people already met who share a family name with somebody.
fn of_the_name<'k>(
    who: Who,
    known: &Known<'_>,
    everybody: &'k [(Who, Known<'k>)],
) -> Vec<&'k (Who, Known<'k>)> {
    let names = |known: &Known<'_>| -> Vec<String> {
        std::iter::once(known.name)
            .chain(known.others.iter().copied())
            .filter_map(family)
            .collect()
    };
    let own = names(known);
    everybody
        .iter()
        .filter(|(other, known)| {
            *other != who && names(known).iter().any(|name| own.contains(name))
        })
        .take(12)
        .collect()
}

/// The people most often named in the same chapters as somebody, as far as
/// has been read.
fn companions<'k>(
    who: Who,
    known: &Known<'_>,
    everybody: &'k [(Who, Known<'k>)],
) -> Vec<&'k (Who, Known<'k>)> {
    let mut shared: Vec<(u32, &(Who, Known<'_>))> = everybody
        .iter()
        .filter(|(other, _)| *other != who)
        .map(|other| {
            let both = known
                .seen
                .iter()
                .zip(other.1.seen)
                .map(|(one, two)| u32::from(*one.min(two)))
                .sum();
            (both, other)
        })
        .filter(|(both, _)| *both >= 3)
        .collect();
    shared.sort_by_key(|(both, _)| std::cmp::Reverse(*both));
    shared.truncate(COMPANIONS);
    shared.into_iter().map(|(_, person)| person).collect()
}

/// What leads to choosing how far has been read.
const fn to_choose(cast: &crate::cast::Cast) -> &'static str {
    if cast.tenths {
        "How much you have read"
    } else {
        "Go to a chapter"
    }
}

/// A number with a comma in it where one is due.
fn thousands(number: usize) -> String {
    if number < 1000 {
        number.to_string()
    } else {
        format!("{},{:03}", number / 1000, number % 1000)
    }
}

//! What the screens of the stories and of their dictionary say, and which
//! screen is shown. Those of the kanji are in `kanji/screens.rs`.

use crate::dictionary;
use crate::kanji::draw::Cell;
use crate::kanji::{data, draw, is_kanji};
use crate::open::Open;
use crate::saved::{Tab, SIZES};
use crate::say::{sentence, thousands};
use crate::stories::Card;
use crate::{Layer, Reader, Shown, Type, ENTRY_PICTURES, LIST_PICTURES, NOTE_PICTURES};
use kobo_gloss::show::{self, Block, Drawn, Room};
use kobo_gloss::{Book, Kind, Mark, Paragraph, Setting, Sheet, Way};
use kobo_sdk::prelude::*;
use kobo_sdk::{DisplayMetrics, Glyph, PictureLink};

const APP: &str = "japanesereader";

/// How many kanji of a word stand side by side in its entry.
const KANJI_ACROSS: usize = 4;

/// How far down a row of the list each of its lines stands, and how tall it
/// is, in tenths of a millimetre at the usual size of type.
struct Row {
    title: i32,
    english: i32,
    facts: i32,
    height: i32,
}

impl Row {
    fn new(metrics: &DisplayMetrics) -> Self {
        let at = |tenths: i32| metrics.scaled_type_tenth_mm(tenths);
        Self {
            title: at(54),
            english: at(40),
            facts: at(32),
            // The title with its reading, two lines, and white above and
            // below them.
            height: at(86) + at(52) + at(48) + at(22),
        }
    }
}

/// The title of a story with its readings, as wide as it needs to be.
fn title(paragraph: &Paragraph, size: i32, width: i32, faces: &mut Type) -> Sheet {
    let setting = Setting {
        way: Way::Across,
        ruby: true,
        size,
        pitch: size * 160 / 100,
        width,
        height: size * 160 / 100,
        gap: 0,
        tallest: size * 2,
    };
    let paragraphs = [paragraph.clone()];
    let book = Book::set(&paragraphs, &setting, &mut faces.japanese);
    setting
        .draw(
            &paragraphs,
            book.page(0),
            setting.strips()[0],
            &mut faces.japanese,
            &|_, _| Mark::Plain,
        )
        .sheet
}

fn progress(read: Option<u32>) -> String {
    match read {
        None => String::new(),
        Some(100) => "Read".to_owned(),
        Some(read) => format!("{read}% read"),
    }
}

/// One story of the list: its title, its name in English, and who wrote it.
fn row(
    card: &Card,
    read: Option<u32>,
    height: i32,
    metrics: &DisplayMetrics,
    faces: &mut Type,
) -> Sheet {
    let row = Row::new(metrics);
    let width = metrics.content_width();
    let mut sheet = Sheet::new(width, height);
    // Half of what the row has over goes above its first line.
    let top = (height - row.height).max(0) / 2;
    // Half a letter is kept free at the end of a line, and one more here.
    let letters = i32::try_from(card.title.text.chars().count()).unwrap_or(1);
    let name = title(
        &card.title,
        row.title.min(width / (letters + 2)),
        width,
        faces,
    );
    // A sheet of squares leaves half a letter of white at either side, which
    // would set the title in from the lines under it.
    let inset = first_ink(&name);
    sheet.paste(&name, -inset, top);
    let english = top + name.height + row.english * 110 / 100;
    let read = progress(read);
    #[allow(clippy::cast_precision_loss)]
    let wide = width as f32;
    let right = wide - faces.roman.width(&read, row.facts);
    #[allow(clippy::cast_precision_loss)]
    let space = row.facts as f32;
    let size = faces
        .roman
        .fitting(card.english, row.english, right - space);
    faces
        .roman
        .text(&mut sheet, card.english, 0.0, english, size);
    faces
        .roman
        .text(&mut sheet, &read, right, english, row.facts);
    let under = english + row.facts * 150 / 100;
    let words = format!(
        "{}, {}. {} characters",
        card.author,
        card.printed,
        thousands(usize::try_from(card.length).unwrap_or(0))
    );
    let size = faces.italic.fitting(&words, row.facts, wide);
    faces.italic.text(&mut sheet, &words, 0.0, under, size);
    sheet.fill(0, height - 1, width, 1, 200);
    sheet
}

/// The first column with anything printed on it.
fn first_ink(sheet: &Sheet) -> i32 {
    let width = usize::try_from(sheet.width).unwrap_or(1);
    (0..width)
        .find(|column| {
            sheet
                .grey
                .iter()
                .skip(*column)
                .step_by(width)
                .any(|grey| *grey < 128)
        })
        .and_then(|column| i32::try_from(column).ok())
        .unwrap_or(0)
}

impl Reader {
    pub(crate) fn screen(&mut self, context: &mut Context) -> Screen {
        if !self.loaded() {
            // Drawn for the moment it takes to find out what was open, so that
            // the list does not come and go in front of it.
            return ScreenBuilder::new(APP).top_bar("Japanese stories").build();
        }
        if self.study.saved.studying {
            return self.studying(context);
        }
        let Some(over) = self.trail.last() else {
            return match self.saved.tab {
                Tab::Stories => self.list(context),
                Tab::Learn => self.learn(context),
                Tab::Kanji => self.all(context),
                Tab::Parts => self.parts(context),
            };
        };
        let mut page = over.page;
        let screen = match &over.layer {
            Layer::Story(open) => return self.story(open, context),
            Layer::Entry(shown) => {
                let shown = shown.clone();
                self.entry(context, &shown, &mut page)
            }
            Layer::Origin => self.origin(context, &mut page),
            Layer::Kanji(at) => {
                let at = *at;
                self.kanji_page(context, at, &mut page)
            }
            Layer::Part(form) => {
                let form = *form;
                self.part_page(context, form, &mut page)
            }
            Layer::Sources => sources(context, &mut page),
        };
        // Brought back to the last page by the screen where it was past it.
        if let Some(over) = self.trail.last_mut() {
            over.page = page;
        }
        screen
    }

    /// One of the four first screens, with the way to the others.
    pub(crate) fn tab(&self, title: &str) -> ScreenBuilder {
        ScreenBuilder::new(APP).top_bar(title).nav_bar(
            self.saved.tab.at(),
            Tab::ALL.map(|(_, name, label)| (format!("tab-{name}"), label)),
        )
    }

    /// A tab that also says where things are from, and what went wrong.
    pub(crate) fn tab_with_sources(&self, title: &str) -> ScreenBuilder {
        let screen = self.tab(title).top_bar_action("sources", "Sources");
        match &self.notice {
            Some((level, words)) => screen.banner(*level, words.as_str()),
            None => screen,
        }
    }

    /// How many stories a page of the list holds, and how tall each is.
    fn list_shape(&self, metrics: &DisplayMetrics) -> (usize, i32) {
        let room = Room::under(self.tab_with_sources("Japanese stories"), metrics);
        let least = Row::new(metrics).height;
        let count = ((room.height + room.gap) / (least + room.gap)).max(1);
        let height = (room.height + room.gap) / count - room.gap;
        // A page of three stories is not stretched over the whole panel.
        (
            usize::try_from(count).unwrap_or(1),
            height.min(least * 5 / 4).min(metrics.height / 3),
        )
    }

    pub(crate) fn list_page_of(&self, context: &Context, index: usize) -> usize {
        index / self.list_shape(&context.metrics()).0
    }

    fn list(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let (count, height) = self.list_shape(&metrics);
        let pages = self.cards.len().div_ceil(count).max(1);
        let page = &mut self.pages[Tab::Stories.at()];
        *page = (*page).min(pages - 1);
        let page = *page;
        let mut screen = self.tab_with_sources("Japanese stories");
        let from = page * count;
        let Some(faces) = &mut self.faces else {
            return screen.build();
        };
        for (at, card) in self.cards.iter().enumerate().skip(from).take(count) {
            let read = self
                .saved
                .place(crate::STORIES[at].id)
                .map(|place| place.read);
            let sheet = row(card, read, height, &metrics, faces);
            let number = LIST_PICTURES + u32::try_from(at - from).unwrap_or(0);
            if let Some(picture) = show::put(context, number, sheet) {
                let links = show::whole(picture, &format!("story-{at}"));
                screen = show::picture(screen, picture, links, &metrics);
            }
        }
        show::numbered(screen, page, pages).build()
    }

    fn story(&self, open: &Open, context: &Context) -> Screen {
        let metrics = context.metrics();
        let number = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
        let mut screen = frame(open.card.english)
            .page_turns("previous", "next")
            .page_position(number(open.page + 1), number(open.book.pages()));
        for (slot, picture) in open.pictures.iter().enumerate() {
            if let Some(picture) = picture {
                screen = show::picture(screen, *picture, open.leaf.links(slot), &metrics);
            }
        }
        if self.menu {
            screen = screen.popover("menu", |panel| self.panel(panel, open.visit));
        }
        screen.build()
    }

    fn panel(&self, panel: ScreenBuilder, visit: bool) -> ScreenBuilder {
        let at = SIZES
            .iter()
            .position(|size| *size == self.saved.size)
            .unwrap_or(0);
        let panel = panel
            .segmented(
                usize::from(self.saved.down),
                [("across", "Across the page"), ("down", "Down the page")],
            )
            .toggle(
                "readings",
                "Readings",
                "The small kana printed by the kanji",
                self.saved.ruby,
            )
            .stepper(
                format!("Text size  {}%", self.saved.size),
                "smaller",
                Glyph::Minus,
                "larger",
                Glyph::Plus,
            )
            .stepper_ends(
                self.saved.resized(false).is_some(),
                self.saved.resized(true).is_some(),
            )
            .stepper_track(u8::try_from(at * 100 / (SIZES.len() - 1)).unwrap_or(100));
        let panel = if visit {
            // A story opened from a kanji keeps the place it had until the
            // person says that this is where they are now.
            panel.outlined_button("read-on", "Read on from here")
        } else {
            panel
        };
        panel.outlined_button("origin", "Where this story is from")
    }

    fn entry(&mut self, context: &mut Context, shown: &Shown, page: &mut usize) -> Screen {
        let metrics = context.metrics();
        let base = ScreenBuilder::new("entry")
            .top_bar("Dictionary")
            .owns_back(true);
        let (Some(entry), Some(faces)) = (self.dictionary.entry(shown.entry), &mut self.faces)
        else {
            return base.build();
        };
        // The kanji of the word, each once: its own, or those of a word that
        // is usually written in kana.
        let mut kanji: Vec<(char, Option<usize>)> = Vec::new();
        for letter in entry.head.chars().chain(entry.kanji.chars()) {
            if is_kanji(letter) && !kanji.iter().any(|(known, _)| *known == letter) {
                kanji.push((letter, self.study.book.place(letter)));
            }
        }
        let action = |place: usize| action_id(&format!("kanji-{place}"));
        let mut drawn = Drawn::new(ENTRY_PICTURES);
        let book = &self.study.book;
        let (head, links) = headword(entry.head, &entry.beside(), &metrics, faces, |letter| {
            book.place(letter).map(action)
        });
        let mut blocks = vec![Block::Picture {
            picture: drawn.add(head),
            links,
        }];
        let mut kind = "";
        for (at, sense) in entry.senses.iter().enumerate() {
            if sense.kind != kind {
                kind = sense.kind;
                blocks.push(Block::Section(sentence(kind)));
            }
            blocks.push(Block::Text(if entry.senses.len() > 1 {
                format!("{}. {}", at + 1, sense.meaning)
            } else {
                sense.meaning.to_owned()
            }));
        }
        if !kanji.is_empty() {
            blocks.push(Block::Section("Kanji".to_owned()));
        }
        for row in kanji.chunks(KANJI_ACROSS) {
            let cells: Vec<Cell<'_>> = row
                .iter()
                .map(|(letter, place)| Cell {
                    letter: *letter,
                    label: place.map_or("not taught here", |place| book.kanji[place].name()),
                    action: place.map(action),
                })
                .collect();
            let (sheet, links) = draw::parts(&cells, 4, &metrics, faces);
            blocks.push(Block::Picture {
                picture: drawn.add(sheet),
                links,
            });
        }
        let mut parts = Vec::new();
        for (at, number) in shown.parts.iter().enumerate() {
            let Some(part) = self.dictionary.entry(*number) else {
                continue;
            };
            let line = kobo_gloss::entry_line(
                part.head,
                &part.beside(),
                part.gist(),
                &metrics,
                metrics.content_width(),
                &mut faces.card(),
            );
            let picture = drawn.add(line);
            parts.push(Block::Picture {
                picture,
                links: show::whole(picture, &format!("piece-{at}")),
            });
        }
        if !parts.is_empty() {
            blocks.push(Block::Section("Made of".to_owned()));
            blocks.append(&mut parts);
        }
        let screen = show::flowed(&base, &blocks, page, &metrics).build();
        drawn.send(context, screen)
    }

    /// The note the library prints at the end of the story, as it stands
    /// there, under a line or two in English.
    fn origin(&mut self, context: &mut Context, page: &mut usize) -> Screen {
        let metrics = context.metrics();
        let base = ScreenBuilder::new("origin")
            .top_bar("Where this story is from")
            .owns_back(true);
        let under = self.trail.iter().rev().find_map(|over| match &over.layer {
            Layer::Story(open) => Some(open),
            _ => None,
        });
        let (Some(open), Some(faces)) = (under, &mut self.faces) else {
            return base.build();
        };
        let card = &open.card;
        let mut blocks = vec![Block::Text(format!(
            "{} by {} ({}), first printed in {}. The text is Aozora Bunko’s, and this is its \
             own note on the book it was typed from and the people who typed and checked it.",
            card.english,
            card.author,
            card.years.replace('-', "–"),
            card.printed
        ))];
        let note: Vec<Paragraph> = card
            .sources
            .iter()
            .map(|line| Paragraph {
                text: (*line).to_owned(),
                kind: Kind::Body,
                ..Paragraph::default()
            })
            .collect();
        let mut setting = Setting::new(&metrics, Way::Across, false, 80, metrics.height);
        let mut drawn = Drawn::new(NOTE_PICTURES);
        for paragraph in &note {
            let one = std::slice::from_ref(paragraph);
            setting.height = i32::MAX / 4;
            let book = Book::set(one, &setting, &mut faces.japanese);
            let rows = book.page(0).len().max(1);
            setting.height = i32::try_from(rows).unwrap_or(1) * setting.pitch - setting.gap;
            let shape = kobo_gloss::StripShape {
                first: 0,
                rows,
                height: setting.height,
            };
            let strip = setting.draw(one, book.page(0), shape, &mut faces.japanese, &|_, _| {
                Mark::Plain
            });
            blocks.push(Block::Picture {
                picture: drawn.add(strip.sheet),
                links: Vec::new(),
            });
        }
        let screen = show::flowed(&base, &blocks, page, &metrics).build();
        drawn.send(context, screen)
    }
}

/// Everything the app carries and where it is from.
fn sources(context: &Context, page: &mut usize) -> Screen {
    let base = ScreenBuilder::new("sources")
        .top_bar("Sources")
        .owns_back(true);
    let text = |text: &str| Block::Text(text.to_owned());
    let section = |name: &str| Block::Section(name.to_owned());
    let blocks = [
        section("Stories"),
        text(
            "Ten stories from Aozora Bunko, a library of Japanese books whose copyright has \
             ended, typed and checked by volunteers. The library’s note on each story is under \
             Options while the story is open.",
        ),
        section("Dictionary"),
        Block::Text(format!(
            "The words are from JMdict of {}, and the meanings and readings of the kanji from \
             KANJIDIC of {}.",
            dictionary::date(),
            data::dates().0
        )),
        text(
            "Both are the property of the Electronic Dictionary Research and Development Group \
             and are used under the Group’s licence, Creative Commons Attribution-ShareAlike 4.0.",
        ),
        text("www.edrdg.org/wiki/index.php/JMdict-EDICT_Dictionary_Project"),
        text("www.edrdg.org/wiki/index.php/KANJIDIC_Project"),
        text(
            "An entry has at most six meanings. Where the story settles which one is meant, it \
             comes first. Words under a kanji are shortened to their first meanings, and some \
             parts are named after the radical or described instead.",
        ),
        section("Strokes and parts"),
        text(
            "KanjiVG, copyright 2009 to 2013 Ulrich Apel, under Creative Commons \
             Attribution-ShareAlike 3.0. The curves are the same and written in another form.",
        ),
        text("kanjivg.tagaini.net"),
        section("Words in the stories"),
        text(
            "A program divided the stories into words and matched them to the dictionary. The \
             first three stories were then read through and corrected. In samples of the others \
             about one word in a hundred still had the wrong entry.",
        ),
        section("Which kanji"),
        text(
            "The thousand used most in Japanese newspapers, by the count in KANJIDIC. Each comes \
             after the kanji it is made of, and otherwise the commoner first. About half of the \
             different kanji in the stories are among them.",
        ),
        section("Reviews"),
        text(
            "A kanji you knew is asked again after 1, 3, 7, 16, 35, 75, 150, 300 and 365 days. \
             One you forgot goes half way back and is asked the next day.",
        ),
        section("Letters"),
        text(
            "Cut from Noto Serif JP, copyright 2012 Google Inc. and 2017 to 2024 Adobe, under the \
             SIL Open Font License 1.1.",
        ),
    ];
    show::flowed(&base, &blocks, page, &context.metrics()).build()
}

/// What stands around every page of a story. The bar stays: hidden, it would
/// be called back by a tap on the first line, whose words could then not be
/// looked up.
pub fn frame(title: &str) -> ScreenBuilder {
    ScreenBuilder::new("story")
        .top_bar(title)
        .top_bar_glyph("menu", "Options", Glyph::MoreVertical)
        .owns_back(true)
        .reading(true)
}

/// The word of an entry with what stands beside it, or under it where the two
/// are too long for one line. `leads` says which letters of the word can be
/// tapped and what that does.
fn headword(
    head: &str,
    beside: &str,
    metrics: &DisplayMetrics,
    faces: &mut Type,
    leads: impl Fn(char) -> Option<ActionId>,
) -> (Sheet, Vec<PictureLink>) {
    let size = metrics.scaled_type_tenth_mm(84);
    let small = metrics.scaled_type_tenth_mm(50);
    let width = metrics.content_width();
    #[allow(clippy::cast_precision_loss)]
    let (room, space) = (width as f32, small as f32 * 0.7);
    // A long headword is set smaller rather than cut.
    let mut size = size;
    while size > small && faces.japanese.width(head, size) > room {
        size -= 4;
    }
    let after = faces.japanese.width(head, size) + space;
    let one_line = after + faces.japanese.width(beside, small) <= room;
    let first = size;
    let height = first + size * 24 / 100 + if one_line { 0 } else { small * 140 / 100 };
    let mut sheet = Sheet::new(width, height);
    let tall = first + size * 24 / 100;
    let mut links = Vec::new();
    let mut pen = 0.0;
    for letter in head.chars() {
        let mut alone = [0; 4];
        let alone: &str = letter.encode_utf8(&mut alone);
        let after = faces.japanese.text(&mut sheet, alone, pen, first, size);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (x, across) = (pen as u32, (after - pen) as u32);
        links.extend(leads(letter).map(|action| PictureLink {
            action,
            x,
            y: 0,
            width: across,
            height: u32::try_from(tall).unwrap_or(0),
        }));
        pen = after;
    }
    let (x, y) = if one_line {
        (after, first)
    } else {
        (0.0, first + small * 140 / 100)
    };
    faces.japanese.text(&mut sheet, beside, x, y, small);
    (sheet, links)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_story_never_opened_has_nothing_said_about_it() {
        assert_eq!(progress(None), "");
        assert_eq!(progress(Some(40)), "40% read");
        assert_eq!(progress(Some(100)), "Read");
    }
}

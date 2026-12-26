//! What each screen says.

use crate::language::{self, LANGUAGES};
use crate::reading::{self, Meaning};
use crate::saved::SIZES;
use crate::texts::SAMPLES;
use crate::words::{Counts, Knowing};
use crate::{Ask, Known, Route, Type, LIST_PICTURES, PAGE_PICTURES};
use kobo_gloss::show::{self, Block, Drawn, Room};
use kobo_gloss::Sheet;
use kobo_sdk::exports::Export;
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, DisplayMetrics, Glyph, PictureLink, Position};

const APP: &str = "knownwords";

fn number(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

fn thousands(value: usize) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    format!("{},{:03}", value / 1_000, value % 1_000)
}

fn both(counts: Counts) -> String {
    format!(
        "{} learning, {} known",
        thousands(counts.learning),
        thousands(counts.known)
    )
}

/// The label of the button under a page that still has new words.
fn rest(count: usize) -> String {
    if count == 1 {
        "Mark 1 new word known".to_owned()
    } else {
        format!("Mark {} new words known", thousands(count))
    }
}

/// A row of a list: its action, its title, what stands under it, and a mark.
type Row = (String, String, String, Glyph);

/// How many words of a list stand beside each other.
fn columns(metrics: &DisplayMetrics) -> i32 {
    (metrics.content_width() / metrics.scaled_type_tenth_mm(290)).max(1)
}

fn row_height(metrics: &DisplayMetrics) -> i32 {
    metrics
        .touch_target_minimum()
        .max(metrics.scaled_type_tenth_mm(74))
}

/// Words in columns, read across, each with a place to tap.
fn table(
    words: &[(usize, &str)],
    metrics: &DisplayMetrics,
    faces: &mut Type,
) -> (Sheet, Vec<PictureLink>) {
    let columns = columns(metrics);
    let cell = metrics.content_width() / columns;
    let height = row_height(metrics);
    let size = metrics.scaled_type_tenth_mm(40);
    let count = i32::try_from(words.len()).unwrap_or(1).max(1);
    // As much between two rows as the runtime puts between two pictures, so
    // that the rows of a page are evenly spaced.
    let step = height + metrics.space(kobo_ui::Space::Tight);
    let rows = (count + columns - 1) / columns;
    let mut sheet = Sheet::new(metrics.content_width(), step * (rows - 1) + height);
    let mut links = Vec::new();
    for (at, (place, word)) in (0_i32..).zip(words) {
        let (x, y) = (at % columns * cell, at / columns * step);
        #[allow(clippy::cast_precision_loss)]
        let (from, room) = (x as f32, cell as f32 * 0.94);
        let fitted = faces.text.fitting(word, size, room);
        let baseline = y + height / 2 + size * 34 / 100;
        faces.text.text(&mut sheet, word, from, baseline, fitted);
        links.push(PictureLink {
            action: action_id(&format!("listed-{place}")),
            x: x.unsigned_abs(),
            y: y.unsigned_abs(),
            width: cell.unsigned_abs(),
            height: height.unsigned_abs(),
        });
    }
    (sheet, links)
}

/// A long definition in pieces that each fit on a screen, cut at the ends of
/// its lines and, in a long line, between two words.
fn pieces(meaning: &str) -> Vec<String> {
    const MOST: usize = 320;
    let mut out = Vec::new();
    for line in meaning.lines() {
        let mut piece = String::new();
        for word in line.split_whitespace() {
            if !piece.is_empty() && piece.len() + word.len() > MOST {
                out.push(std::mem::take(&mut piece));
            }
            if !piece.is_empty() {
                piece.push(' ');
            }
            piece.push_str(word);
        }
        if !piece.is_empty() {
            out.push(piece);
        }
    }
    out
}

impl Known {
    pub(crate) fn screen(&mut self, context: &mut Context) -> Screen {
        if !self.loaded {
            return ScreenBuilder::new(APP).top_bar("Known Words").build();
        }
        match self.route {
            Route::Library => self.library(context),
            Route::Add => self.add(),
            Route::Opening => self.opening(),
            Route::Reading => self.reading(context),
            Route::Parts => self.parts(context),
            Route::Language => self.choose_language(context),
            Route::Meaning => self.meaning(context),
            Route::Languages => self.languages(context),
            Route::List => self.words(context),
            Route::Copy => self
                .copy
                .as_ref()
                .map_or_else(|| ScreenBuilder::new(APP).build(), Export::screen),
        }
    }

    /// Puts one page of a list on a screen that already has everything above
    /// the list, and keeps the page number inside the list.
    fn rows(
        &mut self,
        context: &Context,
        screen: ScreenBuilder,
        rows: &[Row],
        foot: bool,
    ) -> ScreenBuilder {
        let labels: Vec<(&str, &str)> = rows
            .iter()
            .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
            .collect();
        let pages = context.paginate_rows_under(
            &labels,
            foot,
            Position::AtTheFoot,
            &screen.clone().build(),
        );
        self.list_page = self.list_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(self.list_page).cloned().unwrap_or_default();
        let screen = screen.rows(shown.iter().map(|row| rows[*row].clone()));
        show::numbered(screen, self.list_page, pages.len())
    }

    fn library(&mut self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new(APP).top_bar("Known Words");
        if !self.saved.languages.is_empty() {
            screen = screen.top_bar_action("words", "Words");
        }
        if let Some((level, words)) = &self.notice {
            screen = screen.banner(*level, words.as_str());
        } else if self.desk.is_busy() {
            screen = screen.banner(BannerLevel::Info, "Adding a text from your computer.");
        }
        let own = self.saved.shelf.iter().map(|own| {
            (
                own.id.as_str(),
                own.title.as_str(),
                own.language.as_str(),
                own.author.as_str(),
            )
        });
        let samples = SAMPLES
            .iter()
            .map(|sample| (sample.id, sample.title, sample.language, sample.author));
        let rows: Vec<Row> = own
            .chain(samples)
            .enumerate()
            .map(|(at, (id, title, tag, author))| {
                let mut facts = vec![language::name(tag).to_owned()];
                if !author.is_empty() {
                    facts.push(author.to_owned());
                }
                match self.saved.place(id).map(|place| place.read) {
                    Some(100) => facts.push("read".to_owned()),
                    Some(read) => facts.push(format!("{read}% read")),
                    None => {}
                }
                (
                    format!("text-{at}"),
                    context.clamped_row(title, 2, true),
                    facts.join(" · "),
                    Glyph::Book,
                )
            })
            .collect();
        self.rows(context, screen, &rows, true)
            .bottom_action("add", "Add a text")
            .build()
    }

    fn add(&self) -> Screen {
        let mut screen = ScreenBuilder::new("add")
            .top_bar("Add a text")
            .owns_back(true);
        if let Some((level, words)) = &self.notice {
            screen = screen.banner(*level, words.as_str());
        }
        screen
            .text("On your computer, run this with the name of your file.")
            .command("kobo send FILE --to knownwords")
            .text(
                "EPUB, plain text, Markdown or HTML, in Latin or Cyrillic letters. The text is on \
                 the list the next time you open Known Words.",
            )
            .build()
    }

    fn opening(&self) -> Screen {
        let title = self
            .fetching
            .as_ref()
            .map_or_else(String::new, |(id, _)| self.title_of(id));
        ScreenBuilder::new("opening")
            .top_bar("Known Words")
            .owns_back(true)
            .activity(format!("Opening {title}"), None)
            .build()
    }

    fn reading(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        if let (Some(open), Some(faces)) = (&mut self.open, &mut self.faces) {
            for (slot, sheet) in open.refresh(&self.shelf.words, faces) {
                let handle = PAGE_PICTURES + u32::try_from(slot).unwrap_or(0);
                let picture = show::put(context, handle, sheet);
                if let Some(held) = open.pictures.get_mut(slot) {
                    *held = picture;
                }
            }
        }
        let Some(open) = &self.open else {
            return reading::frame("").build();
        };
        let mut screen = reading::frame(&open.title)
            .page_turns("previous", "next")
            .page_position(number(open.page + 1), number(open.book.pages()));
        for (slot, picture) in open.pictures.iter().enumerate() {
            if let Some(picture) = picture {
                screen = show::picture(screen, *picture, open.leaf.links(slot), &metrics);
            }
        }
        let counts = self.counts();
        // One button always, so that the page above it never moves.
        screen = if counts.new > 0 {
            screen.bottom_action("rest", rest(counts.new))
        } else if !open.undo.is_empty() {
            screen.action_bar([("undo", "Undo"), ("next", "Next page")])
        } else if open.is_last() {
            screen.bottom_action("library", "All texts")
        } else {
            screen.bottom_action("next", "Next page")
        };
        if let Some(ask) = &self.ask {
            screen = self.asked(screen, ask);
        } else if self.menu {
            screen = screen.popover("menu", |panel| self.panel(panel, counts));
        }
        screen.build()
    }

    fn asked(&self, screen: ScreenBuilder, ask: &Ask) -> ScreenBuilder {
        let language = language::within(&self.shelf.language);
        match ask {
            Ask::Marks => screen.dialog("New words have dots under them", "begin", |panel| {
                panel
                    .text(
                        "Tap a word you do not know. It goes on the list of words you are learning, \
                         and if the reader has a dictionary you see what the word means.",
                    )
                    .text(
                        "When you have read the page, the button under it marks the other new \
                         words as known.",
                    )
                    .buttons([("begin", "Read")])
            }),
            Ask::Full => screen.dialog("The list is full", "close", |panel| {
                panel
                    .text(format!(
                        "The words in {language} take all the room one list may have. Take some \
                         off it to add others."
                    ))
                    .buttons([("close", "Close")])
            }),
            Ask::Lost => screen.dialog("Your words could not be read", "close", |panel| {
                panel
                    .text(format!(
                        "The words in {language} are not marked, and what you mark now is not \
                         saved. Close Known Words and open it again."
                    ))
                    .buttons([("close", "Close")])
            }),
            Ask::Remove => {
                let title = self
                    .open
                    .as_ref()
                    .map_or("this text", |open| open.title.as_str());
                screen.confirm_loss(
                    format!("Remove {title}?"),
                    "The text is taken off the reader. The words you marked in it stay, and so \
                     does the file on your computer.",
                    ("remove-now", "Remove"),
                    ("keep", "Keep"),
                )
            }
            Ask::Word(key) => {
                let form = self.shelf.words.form(key).to_owned();
                let known = self.shelf.words.get(key) == Some(Knowing::Known);
                let (state, other) = if known {
                    ("You know this word.", "Learn it again")
                } else {
                    ("You are learning this word.", "I know it")
                };
                screen.modal(form, |panel| {
                    panel
                        .text(state)
                        .buttons([("drop", "Take off the list"), ("move", other)])
                })
            }
        }
    }

    fn panel(&self, panel: ScreenBuilder, counts: Counts) -> ScreenBuilder {
        let at = SIZES
            .iter()
            .position(|size| *size == self.saved.size)
            .unwrap_or(0);
        let mut panel = panel
            .text(format!(
                "This page: {} new, {} learning, {} known.",
                counts.new, counts.learning, counts.known
            ))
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
        let Some(open) = &self.open else {
            return panel;
        };
        let mut choices = vec![("words", "Word lists")];
        if open.parts.len() > 1 {
            choices.push(("parts", "Contents"));
        }
        if self.is_own(&open.id) {
            choices.push(("language", "Language"));
            choices.push(("remove", "Remove"));
        }
        if let Some(sample) = SAMPLES.iter().find(|sample| sample.id == open.id) {
            panel = panel.text(format!("{}. The text is Wikisource’s.", sample.from));
        }
        for pair in choices.chunks(2) {
            panel = panel.buttons(pair.iter().copied());
        }
        panel
    }

    fn parts(&mut self, context: &Context) -> Screen {
        let screen = ScreenBuilder::new("parts")
            .top_bar("Contents")
            .owns_back(true);
        let Some(open) = &self.open else {
            return screen.build();
        };
        let rows: Vec<Row> = open
            .parts
            .iter()
            .enumerate()
            .map(|(at, part)| {
                let facts = if at == open.part {
                    format!("Part {}, open now", at + 1)
                } else {
                    format!("Part {}", at + 1)
                };
                (
                    format!("part-{at}"),
                    context.clamped_row(&part.title, 2, false),
                    facts,
                    Glyph::Book,
                )
            })
            .collect();
        self.rows(context, screen, &rows, false).build()
    }

    fn choose_language(&mut self, context: &Context) -> Screen {
        let screen = ScreenBuilder::new("language")
            .top_bar("Language of the text")
            .owns_back(true);
        let now = self.open.as_ref().map_or("", |open| open.language.as_str());
        let rows: Vec<Row> = LANGUAGES
            .iter()
            .map(|language| {
                (
                    format!("in-{}", language.tag),
                    language.name.to_owned(),
                    if language.tag == now { "Chosen" } else { "" }.to_owned(),
                    Glyph::Chat,
                )
            })
            .collect();
        self.rows(context, screen, &rows, false).build()
    }

    /// All that the dictionaries have, in the runtime's own type, which has
    /// the letters of a pronunciation.
    fn meaning(&mut self, context: &Context) -> Screen {
        let screen = ScreenBuilder::new("meaning").owns_back(true);
        let Some(chosen) = self.open.as_ref().and_then(|open| open.chosen.as_ref()) else {
            return screen.top_bar("Dictionary").build();
        };
        let screen = screen.top_bar(chosen.asked.as_str());
        let Meaning::Found(entries) = &chosen.meaning else {
            let reason = if chosen.meaning == Meaning::Without {
                "There is no dictionary on this reader."
            } else {
                "The dictionaries on this reader do not have this word."
            };
            // The one dictionary the command fetches by itself is English.
            let english = self.open.as_ref().is_some_and(|open| open.language == "en");
            let (how, command) = if english && chosen.meaning == Meaning::Without {
                (
                    "On your computer, this puts an English dictionary on the reader.",
                    "kobo dict install webster-1913",
                )
            } else {
                (
                    "On your computer, this puts a dictionary on the reader.",
                    "kobo dict install FILE",
                )
            };
            return screen.text(reason).text(how).command(command).build();
        };
        let mut blocks = Vec::new();
        let mut from = "";
        for (dictionary, meaning) in entries {
            if dictionary != from {
                from = dictionary;
                blocks.push(Block::Section(dictionary.clone()));
            }
            blocks.extend(pieces(meaning).into_iter().map(Block::Text));
        }
        show::flowed(&screen, &blocks, &mut self.list_page, &context.metrics()).build()
    }

    fn languages(&mut self, context: &Context) -> Screen {
        let screen = ScreenBuilder::new("languages")
            .top_bar("Words")
            .owns_back(true);
        let rows: Vec<Row> = self
            .saved
            .languages
            .iter()
            .map(|(tag, counts)| {
                (
                    format!("words-{tag}"),
                    language::name(tag).to_owned(),
                    both(*counts),
                    Glyph::LetterCheck,
                )
            })
            .collect();
        self.rows(context, screen, &rows, false).build()
    }

    fn words(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let name = language::within(&self.shelf.language);
        let counts = self.shelf.words.counts();
        let mut head = ScreenBuilder::new("words")
            .top_bar(format!("Words in {name}"))
            .owns_back(true);
        if counts.learning + counts.known > 0 {
            head = head.top_bar_action("copy", "Save a copy");
        }
        let Some((knowing, words)) = &self.listing else {
            return head.build();
        };
        head = head.segmented(
            usize::from(*knowing == Knowing::Known),
            [
                (
                    "learning",
                    format!("Learning ({})", thousands(counts.learning)),
                ),
                ("known", format!("Known ({})", thousands(counts.known))),
            ],
        );
        if words.is_empty() {
            return head
                .text(match knowing {
                    Knowing::Learning => "You are learning no words here now.",
                    Knowing::Known => "You have marked no words here as known.",
                })
                .build();
        }
        let room = Room::under(head.clone(), &metrics);
        let row = row_height(&metrics);
        // Pictures short enough to be reversed on a dark page.
        let each = (metrics.height / 3 / row).max(1);
        let tall = |rows: i32| rows * row + (rows - 1) * room.gap;
        let mut rows = 1;
        while tall(rows + 1) <= room.height {
            rows += 1;
        }
        let whole = |value: i32| usize::try_from(value).unwrap_or(1).max(1);
        let across = whole(columns(&metrics));
        let (each, count) = (whole(each) * across, whole(rows) * across);
        let pages = words.len().div_ceil(count);
        self.list_page = self.list_page.min(pages - 1);
        let page: Vec<(usize, &str)> = words
            .iter()
            .enumerate()
            .skip(self.list_page * count)
            .take(count)
            .map(|(at, key)| (at, self.shelf.words.form(key)))
            .collect();
        let mut screen = head;
        let mut drawn = Drawn::new(LIST_PICTURES);
        if let Some(faces) = &mut self.faces {
            for words in page.chunks(each) {
                let (sheet, links) = table(words, &metrics, faces);
                screen = show::picture(screen, drawn.add(sheet), links, &metrics);
            }
        }
        let mut screen = show::numbered(screen, self.list_page, pages);
        if let Some(ask) = &self.ask {
            screen = self.asked(screen, ask);
        }
        drawn.send(context, screen.build())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_says_how_many_words_it_marks() {
        assert_eq!(rest(1), "Mark 1 new word known");
        assert_eq!(rest(48), "Mark 48 new words known");
        assert_eq!(
            both(Counts {
                new: 0,
                learning: 12,
                known: 1_040
            }),
            "12 learning, 1,040 known"
        );
    }

    #[test]
    fn a_long_definition_is_cut_between_words_and_loses_none() {
        let meaning = format!("noun\n{}", "a large house ".repeat(60));
        let cut = pieces(&meaning);
        assert_eq!(cut[0], "noun");
        assert!(cut.len() > 2 && cut.iter().all(|piece| piece.len() <= 330));
        assert_eq!(
            cut.join(" "),
            meaning.split_whitespace().collect::<Vec<_>>().join(" ")
        );
    }
}

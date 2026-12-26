//! The screens of Two Languages.

use crate::page::{self, Layout, Words};
use crate::{Memory, Parallel, Route};
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, DisplayMetrics, Glyph, Position};
use kobo_ui::TextScale;

/// How much of a translation to show over the page, the longest first. The
/// shorter ones are for a small panel at a large size of type.
const SHOWN: [usize; 6] = [usize::MAX, 600, 400, 250, 140, 70];

fn number(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// One line of a list: the action, the title, what is under it, and a mark.
type Line = (String, String, String, Glyph);

impl Parallel {
    pub(crate) fn screen(&mut self, context: &Context) -> Screen {
        if self.memory == Memory::Awaited {
            return ScreenBuilder::new("parallel")
                .top_bar("Two Languages")
                .build();
        }
        match self.route {
            Route::Library => self.library(context),
            Route::Add => self.add(),
            Route::Opening => self.opening(),
            Route::Book => self.book(context),
            Route::Chapters => self.chapters(context),
        }
    }

    /// Puts one page of a list on a screen that already has everything above
    /// the list, and keeps the page number inside the list.
    fn listed_rows(
        &mut self,
        context: &Context,
        screen: ScreenBuilder,
        rows: &[Line],
        foot: bool,
    ) -> ScreenBuilder {
        let pages = paged(context, &screen, rows, foot);
        self.list_page = self.list_page.min(pages.len().saturating_sub(1));
        let shown = pages.get(self.list_page).cloned().unwrap_or_default();
        let screen = screen.rows(shown.iter().map(|row| rows[*row].clone()));
        if pages.len() < 2 {
            return screen;
        }
        screen
            .page_turns("list-previous", "list-next")
            .page_position(number(self.list_page + 1), number(pages.len()))
    }

    fn library(&mut self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new("parallel").top_bar("Two Languages");
        if let Some((level, words)) = &self.notice {
            screen = screen.banner(*level, words.as_str());
        } else if self.desk.is_busy() {
            screen = screen.banner(BannerLevel::Info, "Adding a book from your computer.");
        }
        let rows: Vec<Line> = self
            .listed()
            .into_iter()
            .enumerate()
            .map(|(index, listed)| {
                let mut facts = Vec::new();
                if let Some(reading) = self.saved.reading(&listed.id) {
                    facts.push(format!("{}% read", reading.percent()));
                }
                if !listed.about.is_empty() {
                    facts.push(listed.about);
                }
                (
                    format!("book-{index}"),
                    context.clamped_row(&listed.title, 2, true),
                    context.clamped_row(&facts.join(" · "), 2, true),
                    Glyph::Book,
                )
            })
            .collect();
        self.listed_rows(context, screen, &rows, true)
            .bottom_action("add", "Add a book")
            .build()
    }

    fn add(&self) -> Screen {
        let mut screen = ScreenBuilder::new("parallel-add")
            .top_bar("Add a book")
            .owns_back(true);
        if let Some((level, words)) = &self.notice {
            screen = screen.banner(*level, words.as_str());
        }
        screen
            .text(
                "On your computer, name the same book in both languages, as two EPUB files that \
                 are not locked. The computer lines them up.",
            )
            .command("kobo send FIRST.epub SECOND.epub --to parallel")
            .text(
                "Or send one text file ending in .tsv. Each line has a sentence, a tab, and the \
                 same sentence in the other language. A blank line starts a paragraph.",
            )
            .command("kobo send FILE --to parallel")
            .build()
    }

    fn opening(&self) -> Screen {
        let title = self
            .fetching
            .as_ref()
            .map_or_else(String::new, |(id, _)| self.title_of(id));
        ScreenBuilder::new("parallel-opening")
            .top_bar("Two Languages")
            .owns_back(true)
            .activity(format!("Opening {title}"), None)
            .build()
    }

    /// Where the page is, for the top of it.
    fn running_head(&self) -> String {
        let (Some(open), Some(reading)) = (&self.open, self.reading()) else {
            return String::new();
        };
        let percent = reading.percent();
        let count = open.book.chapters.len();
        if count < 2 {
            return format!("{} · {percent}%", self.title_of(&open.id));
        }
        let chapter = open.book.chapter_at(reading.place.pair) + 1;
        format!("Chapter {chapter} of {count} · {percent}%")
    }

    /// The panel as this screen is drawn on it.
    pub(crate) fn drawn_on(&self, context: &Context) -> DisplayMetrics {
        context
            .metrics_at(self.saved.scale)
            .oriented(self.orientation())
    }

    fn book(&self, context: &Context) -> Screen {
        let mut screen = ScreenBuilder::new("parallel-book")
            .top_bar(self.running_head())
            .top_bar_glyph("menu", "Options", Glyph::MoreVertical)
            .owns_back(true)
            .reading(true)
            .text_scale(self.saved.scale)
            .page_turns("previous", "next")
            .reading_menu("menu");
        if self.page.layout == Layout::Alone {
            let other = self.language(1);
            screen = screen.bottom_action(
                "swap",
                if other.is_empty() {
                    "Change language".to_owned()
                } else {
                    format!("Read in {other}")
                },
            );
        }
        let screen = self.page.draw(screen);
        if self.asking {
            let title = self
                .open
                .as_ref()
                .map_or_else(String::new, |open| self.title_of(&open.id));
            return screen
                .dialog(format!("Remove {title}?"), "keep", |panel| {
                    panel
                        .text(
                            "It is taken off the reader with your place in it. The files on \
                             your computer stay.",
                        )
                        .buttons([("keep", "Keep"), ("remove-now", "Remove")])
                })
                .build();
        }
        if let Some(pair) = self.held {
            return self.translation(context, &screen, pair);
        }
        if self.menu {
            return screen.popover("menu", |panel| self.menu(panel)).build();
        }
        screen.build()
    }

    /// The sentence that was held, in the other language, over the page.
    fn translation(&self, context: &Context, screen: &ScreenBuilder, pair: usize) -> Screen {
        let metrics = self.drawn_on(context);
        let words = Words::of(&self.opposite(pair));
        let title = Some(self.language(1))
            .filter(|language| !language.is_empty())
            .unwrap_or_else(|| "In the other language".to_owned());
        let over = |most: usize| {
            let words = words.clipped(most);
            screen
                .clone()
                .dialog(title.as_str(), "close", |panel| {
                    panel.rich_text(words.text, words.spans, words.shape)
                })
                .build()
        };
        SHOWN
            .into_iter()
            .map(over)
            .find(|screen| page::fits(screen, &metrics))
            .unwrap_or_else(|| over(SHOWN[SHOWN.len() - 1]))
    }

    fn menu(&self, panel: ScreenBuilder) -> ScreenBuilder {
        let scale = self.saved.scale;
        let steps = TextScale::STEPS.len() - 1;
        let layout = Layout::ALL
            .iter()
            .position(|layout| *layout == self.saved.layout)
            .unwrap_or(0);
        let mut row = Vec::new();
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.book.chapters.len() > 1)
        {
            row.push(("chapters", "Chapters", Glyph::Book));
        }
        row.push(("swap", "Swap languages", Glyph::Refresh));
        if self.open.as_ref().is_some_and(|open| self.is_own(&open.id)) {
            row.push(("remove", "Remove", Glyph::Trash));
        }
        panel
            .segmented(
                layout,
                Layout::ALL.map(|layout| (layout.name(), layout.label())),
            )
            .stepper(
                format!("Text size  {}%", scale.percent()),
                "smaller",
                Glyph::Minus,
                "larger",
                Glyph::Plus,
            )
            .stepper_ends(scale.smaller().is_some(), scale.larger().is_some())
            .stepper_track(u8::try_from(scale.step() * 100 / steps).unwrap_or(100))
            .controls(u8::try_from(row.len()).unwrap_or(3), row)
    }

    fn chapter_rows(&self, context: &Context) -> Vec<Line> {
        let (Some(open), Some(reading)) = (&self.open, self.reading()) else {
            return Vec::new();
        };
        let here = open.book.chapter_at(reading.place.pair);
        open.book
            .chapters
            .iter()
            .enumerate()
            .map(|(index, chapter)| {
                let place = if index == here {
                    "You are here".to_owned()
                } else {
                    let from = chapter.pairs.start * 100 / open.book.count().max(1);
                    format!("Starts at {from}%")
                };
                (
                    format!("chapter-{index}"),
                    context.clamped_row(&open.book.chapter_title(index), 2, false),
                    place,
                    Glyph::Book,
                )
            })
            .collect()
    }

    fn chapters_top() -> ScreenBuilder {
        ScreenBuilder::new("parallel-chapters")
            .top_bar("Chapters")
            .owns_back(true)
    }

    /// The page of the list of chapters that holds the one being read.
    pub(crate) fn chapter_page(&self, context: &Context) -> usize {
        let Some((open, reading)) = self.open.as_ref().zip(self.reading()) else {
            return 0;
        };
        let here = open.book.chapter_at(reading.place.pair);
        paged(
            context,
            &Self::chapters_top(),
            &self.chapter_rows(context),
            false,
        )
        .iter()
        .position(|page| page.contains(&here))
        .unwrap_or(0)
    }

    fn chapters(&mut self, context: &Context) -> Screen {
        let rows = self.chapter_rows(context);
        self.listed_rows(context, Self::chapters_top(), &rows, false)
            .build()
    }
}

/// Which lines go on which page of a list under `above`.
fn paged(context: &Context, above: &ScreenBuilder, rows: &[Line], foot: bool) -> Vec<Vec<usize>> {
    let labels: Vec<(&str, &str)> = rows
        .iter()
        .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
        .collect();
    context.paginate_rows_under(&labels, foot, Position::AtTheFoot, &above.clone().build())
}

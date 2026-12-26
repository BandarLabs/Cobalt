//! The screens. The clock is a page of a book with one passage on it; the
//! rest are lists.

use super::{
    BookClock, Of, Told, View, ANOTHER, APP, BACK_PAGE, BOOKS, FIGURES, HOURS, MENU, NEXT_PAGE,
    SAVE_AGAIN, SETTINGS, TRY_AGAIN, TWELVE, TWENTY_FOUR,
};
use kobo_sdk::{
    drawable, BannerLevel, Chrome, Context, DenyReason, DisplayMetrics, Glyph, LayoutIssueKind,
    ParagraphPresentation, Position, RichTextSpan, RowLead, Screen, ScreenBuilder,
    TextPresentation, TextScale,
};

/// Whether all of `screen` is drawn.
fn all_drawn(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    !screen
        .diagnostics(metrics, &Chrome::measuring(true))
        .issues
        .iter()
        .any(|issue| {
            matches!(
                issue.kind,
                LayoutIssueKind::ContentOverflow { .. }
                    | LayoutIssueKind::Clipped
                    | LayoutIssueKind::InteractiveOffscreen
                    | LayoutIssueKind::TextOverflow
            )
        })
}

fn run(start: usize, end: usize, presentation: TextPresentation) -> RichTextSpan {
    RichTextSpan {
        start,
        end,
        presentation,
    }
}

/// A count as it is written on every screen: 1,476.
fn thousands(count: usize) -> String {
    if count < 1_000 {
        return count.to_string();
    }
    format!("{},{:03}", count / 1_000, count % 1_000)
}

/// `text` cut at the end of a word, for one line of a list.
fn opening(text: &str, limit: usize) -> String {
    let Some((cut, _)) = text.char_indices().nth(limit) else {
        return text.to_owned();
    };
    let whole = text[..cut].rfind(' ').filter(|at| *at > 0).unwrap_or(cut);
    format!("{}…", text[..whole].trim_end_matches([',', ';', '—']))
}

impl BookClock {
    pub(super) fn show(&mut self, context: &mut Context) {
        let screen = match self.view {
            View::Clock => self.clock_screen(&context.metrics()),
            View::Menu => self.menu_screen(),
            View::Settings => self.settings_screen(),
            View::Hours => self.hours_screen(),
            View::Books => self.books_screen(),
            View::Shelf(letter) => self.shelf_screen(context, letter),
            View::Lines(of) => self.lines_screen(context, of),
            View::Line(of, at) => self.line_screen(&context.metrics(), of, at),
        };
        context.set_screen(screen);
    }

    /// One passage in the middle of a page, in the largest type it fits in.
    ///
    /// Read from across a room, so the size is the page's own and not the
    /// reader's setting. The time in figures stands over it when `figures`
    /// has any.
    fn passage(
        &self,
        metrics: &DisplayMetrics,
        line: usize,
        figures: Option<&str>,
        controls: impl Fn(ScreenBuilder) -> ScreenBuilder,
    ) -> Screen {
        let line = &self.lines.all()[line];
        let book = self.lines.book_of(line);
        let (words, time) = line.words();
        let strong = TextPresentation {
            strong: true,
            ..TextPresentation::default()
        };
        let drawn = |scale: TextScale| {
            let mut screen = ScreenBuilder::new(APP).top_bar("Book Clock").fill();
            if let Some(figures) = figures {
                screen = screen.heading(figures);
            }
            controls(
                screen
                    .rich_text(
                        words.clone(),
                        vec![run(time.start, time.end, strong)],
                        ParagraphPresentation::PLAIN,
                    )
                    .secondary(format!("{}, {}", book.author, book.title))
                    .fill(),
            )
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
            .with_text_scale(Some(scale))
        };
        // Halving the steps takes four layouts at most, where walking down
        // them would take nine of the reader's slow ones every minute.
        let fitting = TextScale::STEPS.partition_point(|scale| all_drawn(&drawn(*scale), metrics));
        drawn(TextScale::STEPS[fitting.saturating_sub(1)])
    }

    fn clock_screen(&self, metrics: &DisplayMetrics) -> Screen {
        let Some((minute, told)) = self
            .minute
            .and_then(|minute| Some((minute, self.told(minute)?)))
        else {
            return ScreenBuilder::new(APP)
                .top_bar("Book Clock")
                .splash(
                    None,
                    "The reader gave no time",
                    "Check the date and time in the Kobo settings, then try again.",
                )
                .primary_button(TRY_AGAIN, "Try again")
                .build();
        };
        // A line for an earlier minute would tell the wrong time by itself.
        let figures = (self.figures || told.minute != minute).then(|| self.figures_for(minute));
        self.passage(metrics, told.line, figures.as_deref(), |screen| {
            screen.page_turns(ANOTHER, ANOTHER).reading_menu(MENU)
        })
    }

    pub(super) fn line_screen(&self, metrics: &DisplayMetrics, of: Of, at: usize) -> Screen {
        let listed = self.listed(of);
        let line = listed[at.min(listed.len() - 1)];
        let minute = self.listed_minute(of, line);
        self.passage(metrics, line, Some(&self.figures_for(minute)), |screen| {
            screen.page_turns(BACK_PAGE, NEXT_PAGE).reading_menu(MENU)
        })
        .with_own_back(true)
    }

    /// Why the clock may stop, when the reader would not stay awake for it.
    fn awake_note(&self) -> Option<&'static str> {
        Some(match self.awake_refused? {
            DenyReason::WithheldForBattery => {
                "The battery is low, so the reader goes to sleep as usual and the clock stops with it. Charge the reader to keep it on."
            }
            _ => {
                "The reader is not being kept awake for Book Clock, so it goes to sleep as usual and the clock stops until you wake it."
            }
        })
    }

    fn menu_screen(&self) -> Screen {
        let told = self.minute.and_then(|minute| self.told(minute));
        let mut rows = Vec::new();
        if let Some(Told { of, .. }) = told.filter(|told| told.of > 1) {
            rows.push((
                ANOTHER,
                "Another line for this minute",
                format!("There are {of}"),
                Glyph::Refresh,
            ));
        }
        rows.push((
            HOURS,
            "Lines by the hour",
            format!("{} lines", thousands(self.lines.all().len())),
            Glyph::Clock,
        ));
        rows.push((
            BOOKS,
            "The books",
            format!("{} books", thousands(self.lines.books().len())),
            Glyph::Book,
        ));
        rows.push((
            SETTINGS,
            "Settings",
            if self.twenty_four {
                "24-hour clock".to_owned()
            } else {
                "12-hour clock".to_owned()
            },
            Glyph::Settings,
        ));
        let mut screen = ScreenBuilder::new(APP).top_bar(self.minute.map_or_else(
            || "Book Clock".to_owned(),
            |minute| self.figures_for(minute),
        ));
        if let Some(note) = self.awake_note() {
            screen = screen.banner(BannerLevel::Attention, note);
        }
        screen.owns_back(true).rows(rows).build()
    }

    fn settings_screen(&self) -> Screen {
        let mut screen = ScreenBuilder::new(APP).top_bar("Settings").owns_back(true);
        if self.unsaved {
            screen = screen
                .banner(
                    BannerLevel::Error,
                    "The settings could not be saved. They last until Book Clock is closed.",
                )
                .banner_action(SAVE_AGAIN, "Retry saving");
        }
        screen
            .section("Time in figures")
            .segmented(
                usize::from(self.twenty_four),
                [(TWELVE, "7:30 pm"), (TWENTY_FOUR, "19:30")],
            )
            .toggle(
                FIGURES,
                "Always show the figures",
                if self.figures {
                    "Over every line"
                } else {
                    "Only when no line names the minute"
                },
                self.figures,
            )
            .build()
    }

    fn hour_name(&self, hour: u16) -> String {
        if self.twenty_four {
            format!("{hour:02}:00")
        } else {
            let half = if hour < 12 { "am" } else { "pm" };
            format!("{} {half}", (hour + 11) % 12 + 1)
        }
    }

    fn hours_screen(&self) -> Screen {
        ScreenBuilder::new(APP)
            .top_bar("Lines by the hour")
            .owns_back(true)
            .grid(
                4,
                false,
                (0..24_u16).map(|hour| (format!("hour-{hour}"), self.hour_name(hour))),
            )
            .build()
    }

    /// A page of a list, and the page it turned out to be.
    fn list(
        context: &Context,
        head: &ScreenBuilder,
        rows: &[(String, String, String, u16)],
        page: usize,
    ) -> (Screen, usize) {
        let measured = rows
            .iter()
            .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
            .collect::<Vec<_>>();
        let highest = rows.iter().map(|row| row.3).max().unwrap_or(0);
        let pages = context.paginate_ranked_rows_under(
            &measured,
            false,
            highest,
            Position::AtTheFoot,
            &head.clone().build(),
        );
        let count = pages.len().max(1);
        let page = page.min(count - 1);
        let mut screen = head.clone();
        if let Some(shown) = pages.get(page).filter(|shown| !shown.is_empty()) {
            screen = screen.rows(shown.iter().map(|index| {
                let (name, title, summary, number) = &rows[*index];
                (
                    name.clone(),
                    title.clone(),
                    summary.clone(),
                    RowLead::Number(*number),
                )
            }));
        }
        if count > 1 {
            screen = screen.page_turns(BACK_PAGE, NEXT_PAGE).page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(count).unwrap_or(u16::MAX),
            );
        }
        (screen.build(), page)
    }

    /// The letters to find a book under. There are too many books for one
    /// list to be paged through, and measuring all of them is slow.
    fn books_screen(&self) -> Screen {
        ScreenBuilder::new(APP)
            .top_bar("The books")
            .owns_back(true)
            .secondary(format!(
                "{} books, by the author’s surname. All are at gutenberg.org.",
                thousands(self.lines.books().len())
            ))
            .grid(
                5,
                false,
                self.lines.letters().into_iter().map(|letter| {
                    (
                        format!("letter-{}", letter.to_ascii_lowercase()),
                        letter.to_string(),
                    )
                }),
            )
            .build()
    }

    fn shelf_screen(&mut self, context: &Context, letter: char) -> Screen {
        let mut counts = vec![0_u16; self.lines.books().len()];
        for line in self.lines.all() {
            counts[line.book] += 1;
        }
        let head = ScreenBuilder::new(APP)
            .top_bar(format!("Authors under {letter}"))
            .owns_back(true);
        let rows = self
            .lines
            .shelf(letter)
            .into_iter()
            .enumerate()
            .map(|(at, index)| {
                let book = self.lines.books()[index];
                (
                    format!("book-{at}"),
                    context.clamped_row(&drawable(book.title), 2, false),
                    // Nearly every book gave one line, so only more is said.
                    match counts.get(index).copied().unwrap_or(0) {
                        0 | 1 => drawable(book.author).into_owned(),
                        lines => format!("{}, {lines} lines", drawable(book.author)),
                    },
                    u16::try_from(at + 1).unwrap_or(u16::MAX),
                )
            })
            .collect::<Vec<_>>();
        let (screen, page) = Self::list(context, &head, &rows, self.page);
        self.page = page;
        screen
    }

    fn lines_screen(&mut self, context: &Context, of: Of) -> Screen {
        let head = ScreenBuilder::new(APP).owns_back(true);
        let head = match of {
            Of::Hour(hour) => head.top_bar(self.hour_name(hour)),
            Of::Book(book) => {
                let book = self.lines.books()[book];
                head.top_bar(drawable(book.title).into_owned())
                    .secondary(format!(
                        "{}. Project Gutenberg {}.",
                        drawable(book.author),
                        book.number
                    ))
            }
        };
        let rows = self
            .listed(of)
            .into_iter()
            .enumerate()
            .map(|(at, index)| {
                let line = &self.lines.all()[index];
                let minute = self.listed_minute(of, index);
                let words = drawable(&opening(&line.words().0, 110)).into_owned();
                let beside = match of {
                    Of::Hour(_) => format!(
                        "{}, {}",
                        self.figures_for(minute),
                        drawable(self.lines.book_of(line).title)
                    ),
                    Of::Book(_) => self.figures_for(minute),
                };
                (
                    format!("line-{at}"),
                    context.clamped_row(&words, 2, false),
                    context.clamped_row(&beside, 1, false),
                    u16::try_from(at + 1).unwrap_or(u16::MAX),
                )
            })
            .collect::<Vec<_>>();
        let (screen, page) = Self::list(context, &head, &rows, self.page);
        self.page = page;
        screen
    }
}

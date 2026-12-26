//! The screens, drawn from what the diary knows.

use super::{
    dates, month_name, next_month, opening, previous_month, Choosing, Diary, Found, Leaf, Piece,
    View, APP, CARET, COPY, DATES, DAY_AFTER, DAY_BEFORE, DELETE, DELETE_NO, DELETE_YES, DONE,
    EARLIER_YEARS, FIND, KEYS, LATER_YEARS, MAX_TYPED, MONTH_AFTER, MONTH_BEFORE, MORE, OTHER_YEAR,
    SAVE_AGAIN, TODAY, TOUCHED, TRY_AGAIN, TURN_BACK, TURN_ON, WRITE, YEARS, YEARS_BACK, YEARS_ON,
};
use crate::page;
use kobo_sdk::{
    drawable, BannerLevel, CellTone, Chrome, Context, DisplayMetrics, LayoutIssueKind,
    ParagraphPresentation, Position, RichTextSpan, RowLead, Screen, ScreenBuilder,
    TextPresentation,
};

/// Whether all of `screen` is drawn. Only what runs off the page counts: a
/// letter no face has is drawn as a box, and moving it to another page would
/// not help it.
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

fn dimmed(text: &str) -> Vec<RichTextSpan> {
    vec![RichTextSpan {
        start: 0,
        end: text.len(),
        presentation: TextPresentation {
            muted: true,
            ..TextPresentation::default()
        },
    }]
}

impl Diary {
    pub(super) fn show(&mut self, context: &mut Context) {
        let screen = match self.view {
            View::Starting => ScreenBuilder::new(APP).top_bar("Diary").build(),
            View::Closed => ScreenBuilder::new(APP)
                .top_bar("Diary")
                .splash(
                    None,
                    "Your diary could not be opened",
                    "Nothing in it has been changed. Try again, or restart the reader.",
                )
                .primary_button(TRY_AGAIN, "Try again")
                .build(),
            View::Day => {
                // The page before stays up until this one can be drawn whole,
                // rather than showing five empty years for a moment first.
                let months = self.months(self.leaf.month);
                if !self.ready(context, &months) {
                    return;
                }
                self.day_screen(context)
            }
            View::Writing => self.writing_screen(context),
            View::Years(choosing) => self.years_screen(choosing),
            View::Dates(month) => {
                let months = self.months(month);
                if !self.ready(context, &months) {
                    return;
                }
                self.dates_screen(month)
            }
            View::Asking => ScreenBuilder::new(APP)
                .top_bar("Find a word")
                .owns_back(true)
                .text_entry(&self.finder, "Word to find in your diary", "Find")
                .build(),
            View::Reading => ScreenBuilder::new(APP)
                .top_bar("Diary")
                .owns_back(true)
                .activity("Reading your diary", None)
                .build(),
            View::Found => self.found_screen(context),
            View::Copy => match &self.copy {
                Some(copy) => copy.screen(),
                None => return,
            },
        };
        context.set_screen(screen);
    }

    /// The years of the day on the page, and whether they all fit one page
    /// with the empty ones among them.
    fn pieces(&self) -> Vec<Piece> {
        let today = self.today();
        self.years(self.leaf)
            .into_iter()
            .map(|year| {
                let weekday = self.leaf.weekday(year);
                Piece {
                    year,
                    beside: if today == Some((year, self.leaf)) {
                        format!("Today, {weekday}")
                    } else {
                        weekday.to_owned()
                    },
                    text: self
                        .book
                        .entry(year, self.leaf)
                        .unwrap_or_default()
                        .to_owned(),
                }
            })
            .collect()
    }

    fn menu_items(&self) -> Vec<(&'static str, String)> {
        let years = self.years(self.leaf);
        let (first, start, newest) = self.span();
        let mut items = Vec::new();
        if years.iter().any(|year| self.open_to(*year, self.leaf)) {
            items.push((OTHER_YEAR, "Write in another year".to_owned()));
        }
        if years
            .iter()
            .any(|year| self.book.entry(*year, self.leaf).is_some())
        {
            items.push((DELETE, "Delete an entry".to_owned()));
        }
        if !self.book.is_empty() {
            items.push((FIND, "Find a word".to_owned()));
            items.push((COPY, "Copy to computer".to_owned()));
        }
        if start > first {
            items.push((EARLIER_YEARS, format!("Years before {start}")));
        }
        if start < newest {
            items.push((LATER_YEARS, format!("Years after {}", start + YEARS - 1)));
        }
        items
    }

    /// Everything on a day's page but the years.
    fn day_head(&self, menu: bool) -> ScreenBuilder {
        let mut screen = ScreenBuilder::new(APP)
            .reading(true)
            .top_bar(self.leaf.name())
            .top_bar_action(DATES, "Dates")
            .top_bar_overflow(MORE, menu, self.menu_items());
        let months = self.months(self.leaf.month);
        if self.saver.failed() {
            screen = screen
                .banner(
                    BannerLevel::Error,
                    "Your last words could not be saved. They are kept while the diary is open.",
                )
                .banner_action(SAVE_AGAIN, "Retry saving");
        } else if let Some(notice) = &self.notice {
            screen = screen.banner(BannerLevel::Info, notice.clone());
        } else if self.today().is_none() {
            let says = self.clock_date().map_or_else(
                || "The reader has no date.".to_owned(),
                |(year, leaf)| format!("The reader’s date is {} {year}.", leaf.name()),
            );
            screen = screen.banner(
                BannerLevel::Attention,
                format!("{says} Set the date in the Kobo settings, then come back to write."),
            );
        } else if let Some(damaged) = self.unreadable(&months) {
            screen = screen.banner(BannerLevel::Attention, damaged);
        }
        let middle = if !self.on_today() {
            (TODAY, "Today")
        } else if self
            .today()
            .is_some_and(|(year, leaf)| self.book.entry(year, leaf).is_some())
        {
            (WRITE, "Change")
        } else {
            (WRITE, "Write")
        };
        screen.action_bar([
            (DAY_BEFORE, self.leaf.before().short_name()),
            (middle.0, middle.1.to_owned()),
            (DAY_AFTER, self.leaf.after().short_name()),
        ])
    }

    /// The pages this day takes, and whether its years are spread over one.
    pub(super) fn day_pages(&self, context: &Context) -> (Vec<Vec<Piece>>, bool) {
        let metrics = context.metrics();
        // Measured with the page turns and the line that counts pages, which
        // a day on one page does not have, so one that fits here fits.
        let fits = |page: &[Piece]| {
            let screen = page::draw(self.day_head(false), page, false)
                .page_turns(TURN_BACK, TURN_ON)
                .reading_menu(TOUCHED)
                .page_position(1, 2)
                .build();
            all_drawn(&screen, &metrics)
        };
        let mut pieces = self.pieces();
        if fits(&pieces) {
            return (vec![pieces], true);
        }
        // Once the entries need the room, a year with nothing in it gives up
        // its line.
        pieces.retain(|piece| !piece.text.is_empty());
        (page::divide(&pieces, fits), false)
    }

    /// A page of a diary with nothing in it, which says what will be here and
    /// how one kept on a computer is brought in.
    fn first_page(&self, years: &[Piece], metrics: &DisplayMetrics) -> ScreenBuilder {
        let explained = |menu: bool, years: &[Piece]| {
            let words =
                "What you write today is kept here, and the same day next year goes under it.";
            page::draw(self.day_head(menu), years, true)
                .rich_text(words, dimmed(words), ParagraphPresentation::PLAIN)
                .secondary("To bring in a diary from your computer:")
                .command("kobo send FILE --to diary")
                .fill()
        };
        // In large type there is room for this year or for all five and no
        // explanation, and the explanation is what a first page is for. A
        // small panel in its largest type has no room for even this year.
        let now = self.today().map(|(year, _)| year);
        let this_year = years
            .iter()
            .filter(|piece| Some(piece.year) == now)
            .cloned()
            .collect::<Vec<_>>();
        for shown in [years, &this_year] {
            if all_drawn(&explained(false, shown).build(), metrics) {
                return explained(self.menu, shown);
            }
        }
        explained(self.menu, &[])
    }

    fn day_screen(&mut self, context: &Context) -> Screen {
        let (pages, spread) = self.day_pages(context);
        self.page = self.page.min(pages.len() - 1);
        let mut screen = if self.book.is_empty() && self.today().is_some() {
            self.first_page(&pages[0], &context.metrics())
        } else {
            page::draw(self.day_head(self.menu), &pages[self.page], spread)
        };
        screen = screen.page_turns(TURN_BACK, TURN_ON).reading_menu(TOUCHED);
        if pages.len() > 1 {
            screen = screen.page_position(
                u16::try_from(self.page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages.len()).unwrap_or(u16::MAX),
            );
        }
        if let Some(year) = self.deleting {
            let words = self.book.entry(year, self.leaf).unwrap_or_default();
            screen = screen.confirm_loss(
                "Delete this entry?",
                format!("{}: {}", self.leaf.in_full(year), opening(words, 60)),
                (DELETE_YES, "Delete"),
                (DELETE_NO, "Keep"),
            );
        }
        screen
            .build()
            .with_own_back(self.menu || self.deleting.is_some() || self.found.is_some())
    }

    fn writing_screen(&self, context: &Context) -> Screen {
        let Some(writing) = &self.writing else {
            return ScreenBuilder::new(APP).top_bar("Diary").build();
        };
        let date = writing.leaf.in_full(writing.year);
        let left = MAX_TYPED.saturating_sub(writing.text.chars().count());
        let head = || {
            let mut screen = ScreenBuilder::new(APP).top_bar(date.clone());
            // The drawn keys have a key that says this already.
            if !writing.keys {
                screen = screen.top_bar_action(DONE, "Done");
            }
            screen = if left < 100 {
                screen.section_with_value(date.clone(), format!("{left} left"))
            } else {
                screen.section(date.clone())
            };
            if self.saver.failed() {
                screen = screen
                    .banner(BannerLevel::Error, "Your last words could not be saved.")
                    .banner_action(SAVE_AGAIN, "Retry saving");
            }
            screen
        };
        let foot = |screen: ScreenBuilder| {
            if writing.keys {
                screen.keyboard(&self.keyboard, "Done")
            } else {
                screen
                    .fill()
                    .secondary("Press Enter when you have finished. Tap the page for the keys.")
            }
        };
        let mut written = writing.text.clone();
        written.push(CARET);
        let paragraphs = written
            .split('\n')
            .map(|paragraph| (0, paragraph))
            .collect::<Vec<_>>();
        // A line more than is drawn, for the space that stands between the
        // date, the words and the keys.
        let round = foot(head().secondary("Room")).build();
        let pages = context.paginate_page(&paragraphs, Some(&round), None);
        let mut screen = head();
        for (_, text) in pages.into_iter().last().unwrap_or_default() {
            screen = screen.rich_text(text, Vec::new(), ParagraphPresentation::PLAIN);
        }
        screen = foot(screen);
        if !writing.keys {
            screen = screen.page_turns(KEYS, KEYS).reading_menu(KEYS);
        }
        screen
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
            .with_own_back(true)
    }

    /// The years that can be chosen, newest first.
    pub(super) fn choices(&self, choosing: Choosing) -> Vec<u16> {
        self.years(self.leaf)
            .into_iter()
            .rev()
            .filter(|year| match choosing {
                Choosing::Write => self.open_to(*year, self.leaf),
                Choosing::Delete => self.book.entry(*year, self.leaf).is_some(),
            })
            .collect()
    }

    fn years_screen(&self, choosing: Choosing) -> Screen {
        ScreenBuilder::new(APP)
            .top_bar(self.leaf.name())
            .owns_back(true)
            .option_list(
                match choosing {
                    Choosing::Write => "Write in",
                    Choosing::Delete => "Delete the entry for",
                },
                self.years_page,
                YEARS_BACK,
                YEARS_ON,
                self.choices(choosing).into_iter().map(|year| {
                    let words = self.book.entry(year, self.leaf).unwrap_or_default();
                    (
                        format!("year-{year}"),
                        year.to_string(),
                        if words.is_empty() {
                            "Nothing written".to_owned()
                        } else {
                            drawable(&opening(words, 60)).into_owned()
                        },
                    )
                }),
            )
            .build()
    }

    fn dates_screen(&self, month: u8) -> Screen {
        let written = |day: u8| {
            Leaf::new(month, day).is_some_and(|leaf| {
                self.years(leaf)
                    .into_iter()
                    .any(|year| self.book.entry(year, leaf).is_some())
            })
        };
        let days = 1..=dates::longest(month);
        let any = days.clone().any(written);
        ScreenBuilder::new(APP)
            .top_bar(month_name(month))
            .owns_back(true)
            .secondary(if any {
                "Shaded dates have something written."
            } else {
                "Nothing is written in this month."
            })
            .board_with_tones(
                7,
                days.map(|day| {
                    (
                        format!("date-{day}"),
                        day.to_string(),
                        if written(day) {
                            CellTone::Shaded
                        } else {
                            CellTone::Plain
                        },
                    )
                }),
            )
            .action_bar([
                (MONTH_BEFORE, &month_name(previous_month(month))[..3]),
                (TODAY, "Today"),
                (MONTH_AFTER, &month_name(next_month(month))[..3]),
            ])
            .page_turns(MONTH_BEFORE, MONTH_AFTER)
            .build()
    }

    fn found_head(&self, found: &Found) -> ScreenBuilder {
        let screen = ScreenBuilder::new(APP)
            .top_bar(format!("“{}”", drawable(&opening(&found.word, 24))))
            .owns_back(true);
        let months = self.book.all().collect::<Vec<_>>();
        let screen = match self.unreadable(&months) {
            Some(damaged) => screen.banner(BannerLevel::Attention, damaged),
            None => screen,
        };
        screen.secondary(match found.hits.len() {
            0 => "Not in any entry.".to_owned(),
            1 => "In 1 entry.".to_owned(),
            count => format!("In {count} entries."),
        })
    }

    fn found_screen(&mut self, context: &Context) -> Screen {
        let Some(found) = &self.found else {
            return ScreenBuilder::new(APP).top_bar("Diary").build();
        };
        let rows = found
            .hits
            .iter()
            .map(|(year, leaf, words)| {
                (
                    context.clamped_row(&drawable(words), 2, false),
                    leaf.in_full(*year),
                    u16::from(leaf.day),
                )
            })
            .collect::<Vec<_>>();
        let measured = rows
            .iter()
            .map(|(words, date, _)| (words.as_str(), date.as_str()))
            .collect::<Vec<_>>();
        let head = self.found_head(found);
        // Measured as numbered rows, since the days take a wider column than a
        // mark does in the largest type.
        let pages = context.paginate_ranked_rows_under(
            &measured,
            false,
            31,
            Position::AtTheFoot,
            &head.clone().build(),
        );
        let count = pages.len().max(1);
        let page = found.page.min(count - 1);
        let mut screen = head;
        if let Some(shown) = pages.get(page).filter(|shown| !shown.is_empty()) {
            screen = screen.rows(shown.iter().map(|index| {
                let (words, date, day) = &rows[*index];
                (
                    format!("hit-{index}"),
                    words.clone(),
                    date.clone(),
                    RowLead::Number(*day),
                )
            }));
        }
        if count > 1 {
            screen = screen.page_turns(TURN_BACK, TURN_ON).page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(count).unwrap_or(u16::MAX),
            );
        }
        if let Some(found) = &mut self.found {
            found.page = page;
        }
        screen.build()
    }
}

//! Every screen of the app that is not a page of an article.

use crate::days::{month_name, order, spoken, without_year};
use crate::fetch::Trouble;
use crate::{today, App, View};
use kobo_sdk::clock::Date;
use kobo_sdk::{
    BannerLevel, Chrome, Context, DisplayMetrics, Glyph, Position, Screen, ScreenBuilder,
};

const NAME: &str = "Featured Article";

/// How much of the opening the first page tries for, in letters, most first.
/// The page is a beginning, and the article itself starts one tap away.
const OPENINGS: [usize; 5] = [520, 360, 240, 130, 0];

/// The least height worth giving the picture, in tenths of a millimetre.
const LEAST_PICTURE: i32 = 280;

/// How much shorter the picture is made when a page turns out too full, in
/// tenths of a millimetre.
const PICTURE_STEP: i32 = 40;

impl App {
    /// Draws whatever the app is showing.
    pub fn show(&mut self, context: &mut Context) {
        let mut page = self.page;
        let screen = match self.view {
            View::Shelf => ScreenBuilder::new("shelf")
                .top_bar(NAME)
                .activity("Opening the article", None)
                .build(),
            View::Fetching => self.fetching_screen(),
            View::Title => self.title_screen(&context.metrics()),
            View::Reading => self.reading_screen(),
            View::End => self.end_screen(&context.metrics()),
            View::Kept => self.kept_screen(context, &mut page),
            View::Day => self.day_screen(),
        };
        self.page = page;
        context.set_screen(screen.with_own_back(!self.is_root()));
    }

    fn topped(&self, id: &str, title: &str) -> ScreenBuilder {
        let screen = ScreenBuilder::new(id).top_bar(title);
        match &self.note {
            Some(note) => screen.banner(note.level, &note.words),
            None => screen,
        }
    }

    fn fetching_screen(&self) -> Screen {
        let mut screen =
            self.topped("fetching", NAME)
                .top_bar_glyph("kept", "Earlier articles", Glyph::Clock);
        let date = self.wanted.or_else(today);
        let day = date.map_or_else(|| "today".to_owned(), without_year);
        screen = match &self.trouble {
            Some(Trouble::Unreached(problem)) => screen.problem_state(problem, "again"),
            Some(Trouble::NotWikipedia) => screen
                .splash(
                    Some(Glyph::Wifi),
                    "Wikipedia could not be read",
                    "What came back was not from Wikipedia. This Wi-Fi network may want you to sign in first.",
                )
                .primary_button("again", "Try again"),
            Some(Trouble::NoneThatDay) => screen
                .splash(
                    Some(Glyph::Book),
                    "No article for this day",
                    format!("Wikipedia lists no featured article for {day}."),
                )
                .primary_button("day", "Choose another day"),
            None => {
                let doing = self
                    .fetch
                    .as_ref()
                    .map_or_else(|| "Keeping it on the reader".to_owned(), crate::Fetch::doing);
                if self.fetch.is_none() && self.filing.is_none() {
                    screen.primary_button("again", "Fetch today\u{2019}s article")
                } else {
                    screen
                        .activity(format!("Fetching the article for {day}"), None)
                        .secondary(doing)
                }
            }
        };
        let kept = self
            .open
            .as_ref()
            .map(|open| open.article.title.clone())
            .or_else(|| self.kept.first().map(|listed| listed.title.clone()));
        if let Some(title) = kept {
            screen = screen.bottom_action("read-kept", format!("Read {}", shortened(&title, 40)));
        }
        screen.build()
    }

    /// Today's article, when it is on the reader and another one is open.
    fn waiting(&self) -> Option<&str> {
        let today = today()?;
        let open = self.open.as_ref()?.article.date;
        self.kept
            .iter()
            .find(|listed| listed.date == today && open != today)
            .map(|listed| listed.title.as_str())
    }

    /// The first page. The picture takes the room the words leave, so the page
    /// is full on every panel and at every size of text.
    fn title_screen(&self, metrics: &DisplayMetrics) -> Screen {
        let Some(open) = &self.open else {
            return self.fetching_screen();
        };
        let article = &open.article;
        let waiting = self.waiting();
        let credit = article
            .lead
            .as_ref()
            .filter(|_| self.lead.is_some())
            .map(|lead| format!("Picture: {}", lead.credit));
        let with = |size: Size, opening: usize, picture: Option<u16>| {
            let mut screen = self
                .topped("title", &without_year(article.date))
                .top_bar_glyph("kept", "Earlier articles", Glyph::Clock);
            if let Some(title) = waiting {
                screen = screen
                    .banner(
                        BannerLevel::Info,
                        format!("Today\u{2019}s article is {}.", shortened(title, 60)),
                    )
                    .banner_action("today", "Read it");
            }
            if let (Some(lead), Some(height)) = (self.lead, picture) {
                screen = screen.unframed_picture(lead, height);
            }
            screen = titled(screen, size, &article.title);
            if !article.description.is_empty() {
                screen = screen.secondary(&article.description);
            }
            if opening > 0 && !article.opening.is_empty() {
                screen = screen.text(shortened(&article.opening, opening));
            }
            if let Some(credit) = credit.as_ref().filter(|_| picture.is_some()) {
                screen = screen.secondary(credit);
            }
            screen
                .bottom_action(
                    "read",
                    format!(
                        "{}, {} {}",
                        if self.is_begun() {
                            "Go on reading"
                        } else {
                            "Read"
                        },
                        article.minutes(),
                        if article.minutes() == 1 {
                            "minute"
                        } else {
                            "minutes"
                        }
                    ),
                )
                .build()
        };
        let area = metrics.prose_area(true, true);
        let left = |size: Size, opening: usize| {
            // Measured with a picture of almost no height, so that its credit
            // and the space round it are counted.
            let placed = with(size, opening, Some(1));
            area.height
                - placed
                    .layout_with(metrics, &Chrome::measuring(true))
                    .content_used()
                - area.gap * 2
        };
        let tenths = |pixels: i32| pixels * 254 / metrics.pixels_per_inch.max(1);
        // The room is an estimate, so every page is laid out for real before it
        // is chosen.
        // A long title in large text is set smaller before the picture is
        // given up, and the opening goes before either.
        if self.lead.is_some() {
            for size in SIZES {
                for opening in OPENINGS {
                    let mut room = tenths(left(size, opening));
                    while room >= LEAST_PICTURE {
                        let screen = with(size, opening, u16::try_from(room / 10).ok());
                        if fits(&screen, metrics) {
                            return screen;
                        }
                        room -= PICTURE_STEP;
                    }
                }
            }
        }
        for size in SIZES {
            for opening in OPENINGS {
                let screen = with(size, opening, None);
                if fits(&screen, metrics) {
                    return screen;
                }
            }
        }
        with(Size::Words, 0, None)
    }

    fn reading_screen(&self) -> Screen {
        let title = self
            .open
            .as_ref()
            .map_or(NAME, |open| open.article.title.as_str());
        self.book.screen(title).unwrap_or_else(|| {
            ScreenBuilder::new("reading")
                .top_bar(title)
                .activity("Opening the article", None)
                .build()
        })
    }

    fn end_screen(&self, metrics: &DisplayMetrics) -> Screen {
        let Some(open) = &self.open else {
            return self.fetching_screen();
        };
        let article = &open.article;
        let tables = (article.tables > 0).then(|| ("Tables left out", article.tables.to_string()));
        let source = vec![
            ("Featured on", article.day()),
            ("From", "Wikipedia".to_owned()),
            ("Licence", "CC BY-SA 4.0".to_owned()),
        ];
        // The day is in the bar at the top as well, so it is the first to go.
        let brief = vec![("From", "Wikipedia, CC BY-SA 4.0".to_owned())];
        let title = format!("The end of \u{201c}{}\u{201d}", article.title);
        let with = |size: Size, facts: &[(&str, String)]| {
            let screen = self.topped("end", &without_year(article.date));
            let mut screen = titled(screen, size, &title);
            screen = screen.facts(facts.iter().cloned().chain(tables.clone()));
            screen = if today() == Some(article.date) {
                screen.text("The next article is fetched when you open this app tomorrow.")
            } else {
                screen.primary_button("today", "Read today\u{2019}s article")
            };
            screen
                .page_turns("end-previous", "end-next")
                .action_bar([("title", "First page"), ("kept", "Earlier articles")])
                .build()
        };
        for facts in [&source, &brief] {
            for size in SIZES {
                let screen = with(size, facts);
                if fits(&screen, metrics) {
                    return screen;
                }
            }
        }
        with(Size::Words, &brief)
    }

    fn kept_screen(&self, context: &Context, page: &mut usize) -> Screen {
        let mut rows = Vec::new();
        let today = today();
        if let Some(today) = today {
            if !self.kept.iter().any(|listed| listed.date == today) {
                rows.push((
                    "today".to_owned(),
                    "Today\u{2019}s article".to_owned(),
                    without_year(today),
                    Glyph::Download,
                ));
            }
        }
        rows.push((
            "day".to_owned(),
            "Choose a day".to_owned(),
            "Any day since 1 January 2016".to_owned(),
            Glyph::Search,
        ));
        for (at, listed) in self.kept.iter().enumerate() {
            rows.push((
                format!("kept-{at}"),
                context.clamped_row(&listed.title, 2, false),
                format!("{}, {} min", spoken(listed.date), listed.minutes),
                Glyph::Book,
            ));
        }
        let measured: Vec<(&str, &str)> = rows
            .iter()
            .map(|(_, title, summary, _)| (title.as_str(), summary.as_str()))
            .collect();
        let above = || self.topped("kept", "Earlier articles");
        let pages =
            context.paginate_rows_under(&measured, false, Position::AtTheFoot, &above().build());
        *page = (*page).min(pages.len().saturating_sub(1));
        let shown = pages.get(*page).map_or(&[][..], Vec::as_slice);
        let mut screen = above().rows(shown.iter().map(|at| {
            let (action, title, summary, glyph) = &rows[*at];
            (action.as_str(), title.as_str(), summary.as_str(), *glyph)
        }));
        if pages.len() > 1 {
            let number = |at: usize| u16::try_from(at).unwrap_or(u16::MAX);
            screen = screen
                .page_turns("previous", "next")
                .page_position(number(*page + 1), number(pages.len()));
        }
        screen.build()
    }

    /// A month of days. The ones already on the reader are marked, since they
    /// open without Wi-Fi.
    fn day_screen(&self) -> Screen {
        let screen = self.topped("day", "Choose a day");
        let (Some(today), Some(month)) = (today(), self.month) else {
            return screen
                .error_state("The reader does not know the date. Set it in Settings, then open this app again.")
                .build();
        };
        let earlier = |by: i32| month.moved(by, today) != month;
        let days = 1..=month.last_day(today);
        let kept = |day: u8| {
            let date = Date {
                year: month.year,
                month: month.month,
                day,
            };
            self.kept
                .iter()
                .any(|listed| order(listed.date) == order(date))
        };
        let any = days.clone().any(kept);
        let screen = screen
            .stepper(
                month.year.to_string(),
                "year-less",
                Glyph::Previous,
                "year-more",
                Glyph::Next,
            )
            .stepper_ends(earlier(-12), earlier(12))
            .stepper(
                month_name(month.month),
                "month-less",
                Glyph::Previous,
                "month-more",
                Glyph::Next,
            )
            .stepper_ends(earlier(-1), earlier(1))
            .grid_with_selection(
                7,
                false,
                days.map(|day| (format!("day-{day}"), day.to_string(), kept(day))),
            );
        if any {
            screen.secondary("Marked days are on the reader.").build()
        } else {
            screen.build()
        }
    }
}

/// How large the title of an article is set.
#[derive(Clone, Copy)]
enum Size {
    Heading(u8),
    /// As large as the text, for a title no heading has room for.
    Words,
}

/// The sizes a title is tried in, largest first.
const SIZES: [Size; 4] = [
    Size::Heading(1),
    Size::Heading(2),
    Size::Heading(3),
    Size::Words,
];

fn titled(screen: ScreenBuilder, size: Size, title: &str) -> ScreenBuilder {
    match size {
        Size::Heading(level) => screen.heading_at_level(level, title),
        Size::Words => screen.text(title),
    }
}

/// Whether everything on a screen can be seen and tapped.
fn fits(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    !screen
        .diagnostics(metrics, &Chrome::measuring(true))
        .has_errors()
}

/// The start of some words, cut between two of them, with a mark to say so. A
/// cut that can fall at the end of a sentence does.
fn shortened(words: &str, most: usize) -> String {
    if words.chars().count() <= most {
        return words.to_owned();
    }
    let end = words
        .char_indices()
        .nth(most)
        .map_or(words.len(), |(at, _)| at);
    let head = &words[..end];
    if let Some(stop) = head.rfind(". ") {
        if stop * 2 > head.len() {
            return head[..=stop].to_owned();
        }
    }
    let cut = head.rfind(char::is_whitespace).unwrap_or(head.len());
    format!(
        "{}\u{2026}",
        head[..cut].trim_end_matches([' ', ',', ';', ':', '(', '\u{2013}'])
    )
}

#[cfg(test)]
mod tests {
    use super::shortened;

    #[test]
    fn a_long_opening_ends_at_a_sentence_or_between_two_words() {
        assert_eq!(shortened("Short.", 20), "Short.");
        assert_eq!(
            shortened("One sentence here. Another that is long.", 24),
            "One sentence here."
        );
        assert_eq!(
            shortened("A title with, several words", 14),
            "A title with\u{2026}"
        );
        assert_eq!(
            shortened("\u{e9}\u{e9}\u{e9}\u{e9}", 2),
            "\u{e9}\u{e9}\u{2026}"
        );
    }
}

//! Every screen of the app that is not a page of the paper itself.

use crate::paper::{counted, dateline, day_and_month, size, spell, IN_BRIEF};
use crate::press::Trouble;
use crate::sources::{host, LENGTHS, STARTERS, YOURS};
use crate::{front, place_action, Paperboy, View};
use kobo_sdk::{
    BannerLevel, Chrome, Context, Glyph, PictureLink, Position, RowLead, RowState, Screen,
    ScreenBuilder,
};

/// The one command an owner needs, exactly as it is typed.
const SEND: &str = "kobo send FILE --to morningpaper";

/// One row of a list that may run to several pages.
struct Item {
    /// The heading this row is the first under.
    section: Option<String>,
    action: String,
    title: String,
    summary: String,
    mark: Mark,
}

#[derive(Clone, Copy)]
enum Mark {
    Ticked(bool),
    Leads(RowLead),
}

impl Item {
    fn new(action: impl Into<String>, title: &str, summary: impl Into<String>, mark: Mark) -> Self {
        Self {
            section: None,
            action: action.into(),
            title: title.to_owned(),
            summary: summary.into(),
            mark,
        }
    }

    fn under(mut self, section: Option<&str>) -> Self {
        self.section = section.map(str::to_owned);
        self
    }
}

/// Draws one page of a list under whatever `above` puts on the screen, and
/// brings `page` back inside the list if it has run off the end.
fn list(
    context: &Context,
    above: impl Fn() -> ScreenBuilder,
    items: &[Item],
    bar: bool,
    page: &mut usize,
) -> ScreenBuilder {
    let titles: Vec<String> = items
        .iter()
        .map(|item| context.clamped_row(&item.title, 2, bar))
        .collect();
    let rows: Vec<(Option<&str>, &str, &str)> = items
        .iter()
        .zip(&titles)
        .map(|(item, title)| {
            (
                item.section.as_deref(),
                title.as_str(),
                item.summary.as_str(),
            )
        })
        .collect();
    let pages =
        context.paginate_rows_in_sections_under(&rows, bar, Position::AtTheFoot, &above().build());
    *page = (*page).min(pages.len().saturating_sub(1));
    let mut screen = above();
    let shown = pages.get(*page).map_or(&[][..], Vec::as_slice);
    let mut from = 0;
    while from < shown.len() {
        // Rows that share a heading are drawn as one list.
        let mut to = from + 1;
        while to < shown.len() && items[shown[to]].section.is_none() {
            to += 1;
        }
        if let Some(section) = &items[shown[from]].section {
            screen = screen.section(section);
        }
        screen = screen.checked_rows(shown[from..to].iter().map(|at| {
            let item = &items[*at];
            let (lead, state) = match item.mark {
                Mark::Ticked(true) => (RowLead::Icon(Glyph::Rss), RowState::Checked),
                Mark::Ticked(false) => (RowLead::Icon(Glyph::Rss), RowState::Unchecked),
                Mark::Leads(lead) => (lead, RowState::Open),
            };
            (
                item.action.as_str(),
                titles[*at].as_str(),
                item.summary.as_str(),
                lead,
                state,
            )
        }));
        from = to;
    }
    if pages.len() > 1 {
        let number = |at: usize| u16::try_from(at).unwrap_or(u16::MAX);
        screen = screen
            .page_turns("previous", "next")
            .page_position(number(*page + 1), number(pages.len()));
    }
    screen
}

/// Two parts of a screen on one page, or on a page each where the text is too
/// large for that. `page` is brought back to a page there is.
fn one_or_two(
    context: &Context,
    page: &mut usize,
    above: impl Fn() -> ScreenBuilder,
    first: impl Fn(ScreenBuilder) -> ScreenBuilder,
    second: impl Fn(ScreenBuilder) -> ScreenBuilder,
) -> Screen {
    let whole = second(first(above())).build();
    if !whole
        .diagnostics(&context.metrics(), &Chrome::measuring(true))
        .has_errors()
    {
        *page = 0;
        return whole;
    }
    *page = (*page).min(1);
    let (screen, number) = if *page == 0 {
        (first(above()), 1)
    } else {
        (second(above()), 2)
    };
    screen
        .page_turns("previous", "next")
        .page_position(number, 2)
        .build()
}

impl Paperboy {
    /// Draws whatever the app is showing.
    pub fn show(&mut self, context: &mut Context) {
        let mut page = self.page;
        let screen = match self.view {
            View::Opening => ScreenBuilder::new("opening")
                .top_bar(front::NAME)
                .activity("Opening the paper", None)
                .build(),
            View::Choose => self.choose_screen(context, &mut page),
            View::Making => self.making_screen(),
            View::Front => self.front_screen(),
            View::Contents => self.contents_screen(context, &mut page),
            View::Reading => self.reading_screen(),
            View::Last => self.last_screen(),
            View::Earlier => self.earlier_screen(context, &mut page),
            View::Settings => self.settings_screen(context, &mut page),
            View::Feeds => self.feeds_screen(context, &mut page),
            View::Own => self.own_screen(context, &mut page),
        };
        self.page = page;
        context.set_screen(screen.with_own_back(!self.is_root()));
    }

    /// The top of a screen, with anything there is to say across it.
    fn topped(&self, id: &str, title: &str) -> ScreenBuilder {
        let screen = ScreenBuilder::new(id).top_bar(title);
        match &self.note {
            Some(note) => screen.banner(note.level, &note.words),
            None => screen,
        }
    }

    /// Whether a paper newer than the open one is on the shelf.
    fn newer(&self) -> Option<String> {
        let newest = self.papers.first()?.date;
        let open = self.open.as_ref()?.paper.date;
        (crate::ordinal(newest) > crate::ordinal(open)).then(|| day_and_month(newest))
    }

    fn feed_items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        let mut section = "";
        for starter in &STARTERS {
            let new = starter.section != section;
            section = starter.section;
            items.push(
                Item::new(
                    format!("feed-{}", starter.key),
                    starter.name,
                    starter.about,
                    Mark::Ticked(self.choices.has(starter.key)),
                )
                .under(new.then_some(section)),
            );
        }
        for (at, own) in self.choices.own.iter().enumerate() {
            items.push(
                Item::new(
                    format!("own-{at}"),
                    &own.name,
                    host(&own.url),
                    Mark::Ticked(own.on),
                )
                .under((at == 0).then_some(YOURS)),
            );
        }
        items.push(
            Item::new(
                "own",
                "Add feeds from your computer",
                "From an OPML file",
                Mark::Leads(Glyph::Download.into()),
            )
            .under(self.choices.own.is_empty().then_some(YOURS)),
        );
        items
    }

    fn choose_screen(&self, context: &Context, page: &mut usize) -> Screen {
        let first = *page == 0;
        list(
            context,
            || {
                let screen = self.topped("choose", front::NAME);
                if first {
                    screen.text(format!(
                        "Choose what goes in. Once a day these feeds are made into one paper of about {}.",
                        spell(self.choices.minutes)
                    ))
                } else {
                    screen
                }
            },
            &self.feed_items(),
            true,
            page,
        )
        .bottom_action("make", "Make the paper")
        .build()
    }

    fn feeds_screen(&self, context: &Context, page: &mut usize) -> Screen {
        list(
            context,
            || self.topped("feeds", "Feeds"),
            &self.feed_items(),
            false,
            page,
        )
        .build()
    }

    fn own_screen(&self, context: &Context, page: &mut usize) -> Screen {
        one_or_two(
            context,
            page,
            || self.topped("own", "Add feeds"),
            |screen| {
                screen
                    .text("Most feed readers can export their feeds as an OPML file. On a computer with the kobo command set up, type this with the name of that file in place of FILE:")
                    .command(SEND)
            },
            |screen| self.own_feeds(screen),
        )
    }

    /// What becomes of the feeds that are sent, and the ones there are.
    fn own_feeds(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let mut screen = screen.text(format!(
            "The feeds are added the next time this app is opened. It keeps up to {}, with addresses that begin with https.",
            crate::sources::MOST_OWN
        ));
        let own = self.choices.own.len();
        let off = self.choices.own.iter().filter(|own| !own.on).count();
        if own > 0 {
            screen = screen.facts([("Your feeds", format!("{} of {own} ticked", own - off))]);
        }
        if off > 0 {
            screen = screen.buttons([(
                "forget-own",
                format!(
                    "Remove {}",
                    counted(
                        u32::try_from(off).unwrap_or(u32::MAX),
                        "unticked feed",
                        "unticked feeds"
                    )
                ),
            )]);
        }
        screen
    }

    /// The paper there is to read while another is made, by its date.
    fn kept(&self) -> Option<String> {
        self.open
            .as_ref()
            .map(|open| open.paper.date)
            .or_else(|| self.papers.first().map(|paper| paper.date))
            .map(day_and_month)
    }

    fn making_screen(&self) -> Screen {
        let mut screen = self.topped("making", front::NAME).top_bar_glyph(
            "settings",
            "Settings",
            Glyph::Settings,
        );
        if let Some(press) = &self.press {
            let (read, of) = press.progress();
            let label = format!("Making the paper for {}", day_and_month(press.date()));
            screen = if press.is_setting() {
                screen
                    .activity(label, None)
                    .secondary("Choosing the stories")
            } else {
                screen
                    .activity(label, u8::try_from(read * 100 / of.max(1)).ok())
                    .secondary(format!("{read} of {of} feeds read"))
            };
        } else if let Some(filing) = &self.filing {
            screen = screen
                .activity(
                    format!(
                        "Making the paper for {}",
                        day_and_month(filing.made.paper.date)
                    ),
                    None,
                )
                .secondary("Keeping it on the reader");
        } else {
            screen = match &self.trouble {
                Some(Trouble::Unreached(problem)) => screen.problem_state(problem, "make"),
                Some(Trouble::NotFeeds) => screen
                    .splash(
                        Some(Glyph::Wifi),
                        "The feeds could not be read",
                        "What came back were not feeds. This Wi-Fi network may want you to sign in first.",
                    )
                    .primary_button("make", "Try again"),
                Some(Trouble::NothingNew) => screen.splash(
                    Some(Glyph::News),
                    "Nothing new today",
                    "Your feeds have published nothing since the last paper. They are asked again when you next open this app.",
                ),
                None if self.choices.count() == 0 => screen
                    .splash(
                        Some(Glyph::Rss),
                        "No feeds chosen",
                        "Choose at least one feed to make a paper from.",
                    )
                    .primary_button("feeds", "Choose feeds"),
                None => screen.primary_button("make", "Make the paper"),
            };
        }
        if let Some(date) = self.kept() {
            screen = screen.bottom_action("read-kept", format!("Read the paper for {date}"));
        }
        screen.build()
    }

    pub(crate) fn front_screen(&self) -> Screen {
        let Some(front) = &self.front else {
            return ScreenBuilder::new("front")
                .top_bar(front::NAME)
                .activity("Setting the front page", None)
                .build();
        };
        ScreenBuilder::new("front")
            .full_bleed_picture(front.picture, 500)
            .picture_links(
                front
                    .places
                    .iter()
                    .map(|place| PictureLink {
                        action: kobo_sdk::action_id(&place_action(place.target)),
                        x: place.x,
                        y: place.y,
                        width: place.width,
                        height: place.height,
                    })
                    .collect(),
            )
            .top_bar(front::NAME)
            .top_bar_glyph("earlier", "Earlier papers", Glyph::Clock)
            .top_bar_glyph("settings", "Settings", Glyph::Settings)
            .page_turns("front-previous", "front-next")
            .reading_menu("contents")
            .build()
            .with_reading(true)
            .with_auto_hidden_top_bar(true)
    }

    fn contents_screen(&self, context: &Context, page: &mut usize) -> Screen {
        let Some(open) = &self.open else {
            return self
                .topped("contents", front::NAME)
                .top_bar_glyph("settings", "Settings", Glyph::Settings)
                .empty_state("There is no paper on the reader.")
                .build();
        };
        let paper = &open.paper;
        let mut items = Vec::new();
        let sections = paper.sections();
        for (at, story) in paper.stories.iter().enumerate() {
            let opens = sections
                .iter()
                .find(|(_, first, _)| *first == at)
                .map(|(name, _, _)| *name);
            items.push(
                Item::new(
                    format!("story-{at}"),
                    &story.title,
                    format!("{}, {}", story.source, spell(story.minutes())),
                    Mark::Leads(RowLead::Number(u16::try_from(at + 1).unwrap_or(u16::MAX))),
                )
                .under(opens),
            );
        }
        if !paper.shorts.is_empty() {
            let count = u32::try_from(paper.shorts.len()).unwrap_or(u32::MAX);
            items.push(
                Item::new(
                    format!("story-{}", paper.stories.len()),
                    IN_BRIEF,
                    counted(count, "short item", "short items"),
                    Mark::Leads(Glyph::Note.into()),
                )
                .under(paper.stories.is_empty().then_some(IN_BRIEF)),
            );
        }
        let newer = self.newer();
        list(
            context,
            || {
                let screen = self
                    .topped("contents", &day_and_month(paper.date))
                    .top_bar_glyph("earlier", "Earlier papers", Glyph::Clock)
                    .top_bar_glyph("settings", "Settings", Glyph::Settings);
                match &newer {
                    Some(date) => screen
                        .banner(BannerLevel::Info, format!("The paper for {date} is ready."))
                        .banner_action("newest", "Read it"),
                    None => screen,
                }
            },
            &items,
            false,
            page,
        )
        .build()
    }

    fn reading_screen(&self) -> Screen {
        let title = self
            .open
            .as_ref()
            .map_or_else(String::new, |open| day_and_month(open.paper.date));
        self.book.screen(&title).unwrap_or_else(|| {
            ScreenBuilder::new("reading")
                .top_bar(title)
                .activity("Opening the paper", None)
                .build()
        })
    }

    /// The page after the last one: what was in the paper, and when there
    /// will be another. It offers nothing else to read from today.
    fn last_screen(&self) -> Screen {
        let Some(open) = &self.open else {
            return self.reading_screen();
        };
        let paper = &open.paper;
        let mut facts = vec![
            ("In it", size(paper.count(), paper.minutes())),
            ("From", paper.sources().join(", ")),
        ];
        if !paper.missing.is_empty() {
            facts.push(("Did not answer", paper.missing.join(", ")));
        }
        let mut screen = self
            .topped("last", &day_and_month(paper.date))
            .heading("The end of the paper")
            .facts(facts);
        screen = if let Some(date) = self.newer() {
            screen.primary_button("newest", format!("Read the paper for {date}"))
        } else if let Some(press) = &self.press {
            screen.text(format!(
                "The paper for {} is being made.",
                day_and_month(press.date())
            ))
        } else if self.is_due() {
            screen.primary_button("make", "Make today\u{2019}s paper")
        } else {
            screen.text("The next paper is made when you open this app tomorrow.")
        };
        screen
            .page_turns("last-previous", "last-next")
            .action_bar([("front", "Front page"), ("earlier", "Earlier papers")])
            .build()
    }

    fn earlier_screen(&self, context: &Context, page: &mut usize) -> Screen {
        if self.papers.is_empty() {
            return self
                .topped("earlier", "Earlier papers")
                .splash(
                    Some(Glyph::News),
                    "No papers kept",
                    "Papers are kept here for a week.",
                )
                .build();
        }
        let items: Vec<Item> = self
            .papers
            .iter()
            .enumerate()
            .map(|(at, paper)| {
                Item::new(
                    format!("paper-{at}"),
                    &dateline(paper.date),
                    context.clamped_row(&format!("{}. {}", paper.size(), paper.lead), 2, false),
                    Mark::Leads(Glyph::News.into()),
                )
            })
            .collect();
        list(
            context,
            || self.topped("earlier", "Earlier papers"),
            &items,
            false,
            page,
        )
        .build()
    }

    fn settings_screen(&self, context: &Context, page: &mut usize) -> Screen {
        one_or_two(
            context,
            page,
            || self.topped("settings", "Settings"),
            |screen| self.paper_settings(screen),
            |screen| self.front_page_setting(screen),
        )
    }

    /// What goes into the next paper.
    fn paper_settings(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let count = u32::try_from(self.choices.count()).unwrap_or(u32::MAX);
        let length = LENGTHS
            .iter()
            .position(|minutes| *minutes == self.choices.minutes)
            .unwrap_or(1);
        screen
            .rows([(
                "feeds",
                "Feeds",
                format!("{} ticked", counted(count, "feed", "feeds")),
                Glyph::Rss,
            )])
            .section("Longest paper")
            .segmented(
                length,
                LENGTHS.map(|minutes| (format!("length-{minutes}"), format!("{minutes} min"))),
            )
            .toggle(
                "pictures",
                "Photographs",
                "One with each story that has one",
                self.choices.pictures,
            )
            .secondary("These change the next paper, not today\u{2019}s.")
    }

    /// How the front page of any paper is shown.
    fn front_page_setting(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("Front page")
            .segmented(
                usize::from(!self.choices.printed),
                [("front-printed", "Printed"), ("front-list", "List")],
            )
            .secondary("The printed page stays white when the screen is set to dark.")
    }
}

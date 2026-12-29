//! The first thing a new owner sees, once.
//!
//! The launcher and the developer preview share the same screens. Only the
//! launcher reads the catalog, remembers a start page or installs anything.
//! A reader can skip setup, choose Books, browse starter sets, combine
//! interests or read a short poem offline.
//!
//! The drawing is what gives way. A screen is measured with its words, its
//! buttons and nothing else, and the drawing is then cut to the room that is
//! left, so larger type or a smaller panel makes a smaller picture and never
//! a shorter sentence.

use crate::{described, may, Art, Bundle, Pick, BUNDLES};
use kobo_sdk::{
    ActionId, AppInfo, BandAlign, Chrome, Context, DeviceError, DeviceRequest, DeviceResult,
    DisplayMetrics, Glyph, PictureHandle, PictureLink, RowState, Screen, ScreenBuilder, SlotWidth,
    Space, TilePicture,
};
use std::collections::BTreeSet;

pub const BOOKS: &str = "welcome-books";
pub const APPS: &str = "welcome-apps";
pub const SAMPLE: &str = "welcome-sample";
pub const INTERESTS: &str = "welcome-interests";
pub const SKIP: &str = "welcome-skip";
pub const NEXT: &str = "welcome-next";
pub const BACK: &str = "welcome-back";
pub const INSTALL: &str = "welcome-install";
pub const MORE: &str = "welcome-more";
pub const LESS: &str = "welcome-less";
pub const WIFI: &str = "welcome-wifi";
pub const STOP: &str = "welcome-stop";
pub const AGAIN: &str = "welcome-again";
pub const DONE: &str = "welcome-done";

/// The first picture handle the welcome uses. The launcher draws no others.
const FIRST_PICTURE: u32 = 100;

/// The least a drawing may be, in tenths of a millimetre. Smaller than this
/// it reads as a mark somebody forgot, so the words have the screen.
const LEAST_ART: i32 = 220;

/// The least a bundle's drawing may be on the choice screen.
const LEAST_CARD: i32 = 120;

const CHOOSE_TITLE: &str = "What interests you?";
/// The same question where the type is too large for all of it.
const CHOOSE_TITLE_SHORT: &str = "What do you like?";
const CHOOSE_HINT: &str = "Pick one or more. You can review each app before installing.";
const REVIEW_TITLE: &str = "Install these apps?";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Intro,
    Start,
    Sets,
    Sample,
    Poem(usize),
    /// What the owner wants to do, and the page of the list at large type.
    Choose(usize),
    Review(usize),
    /// The reader has no Wi-Fi, so nothing can be fetched yet.
    Offline,
    Installing,
    /// Some of the apps did not arrive.
    Short,
}

/// What the launcher should do after a tap or an answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Draw the welcome again.
    Show,
    /// Nothing to draw.
    Stay,
    /// The welcome is over, with the apps it installed, newest last.
    Finished(Vec<String>),
    Books,
    /// Open Settings, and come back here afterwards.
    Settings,
}

/// Whether the list of apps has been fetched.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Catalog {
    #[default]
    Asked,
    Here,
    Preview,
    /// It could not be fetched, and whether that was for want of a network.
    Failed(DeviceError),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Source {
    #[default]
    Interests,
    Set(&'static str),
    Poem(usize),
}

pub struct Welcome {
    pub step: Step,
    /// What to return to, and which recommendations to review. A direct
    /// choice never overwrites the owner's multiple selections.
    source: Source,
    chosen: [bool; BUNDLES.len()],
    /// Apps the owner has turned on or off by hand, which outlast a change
    /// of mind about the bundles.
    turned: Vec<(&'static str, bool)>,
    catalog: Catalog,
    apps: Vec<AppInfo>,
    installed: BTreeSet<String>,
    /// Whether Install was pressed before the list of apps had arrived.
    waiting: bool,
    queue: Vec<&'static Pick>,
    total: usize,
    done: Vec<String>,
    failed: Vec<&'static Pick>,
    why: Option<DeviceError>,
    stopping: bool,
    /// How many pages the list of apps last ran to.
    pages: usize,
    /// The drawings the runtime holds, and at what size.
    pictures: Vec<(Art, TilePicture)>,
}

impl Default for Welcome {
    fn default() -> Self {
        Self {
            step: Step::Intro,
            source: Source::Interests,
            chosen: [false; BUNDLES.len()],
            turned: Vec::new(),
            catalog: Catalog::Asked,
            apps: Vec::new(),
            installed: BTreeSet::new(),
            waiting: false,
            queue: Vec::new(),
            total: 0,
            done: Vec::new(),
            failed: Vec::new(),
            why: None,
            stopping: false,
            pages: 1,
            pictures: Vec::new(),
        }
    }
}

fn choice(bundle: &Bundle) -> String {
    format!("welcome-bundle-{}", bundle.id)
}

fn toggle(pick: &Pick) -> String {
    format!("welcome-app-{}", pick.id)
}

fn is(action: ActionId, name: &str) -> bool {
    action == kobo_sdk::action_id(name)
}

/// The frame the runtime puts round the launcher's screens.
#[must_use]
pub fn chrome(screen: &Screen) -> Chrome {
    Chrome::measuring(screen.owns_back)
}

/// Whether everything on `screen` is drawn, whole.
///
/// The layout reports what does not fit, and is content to end a line in an
/// ellipsis. Nothing in the welcome is worth cutting short, so that counts.
#[must_use]
pub fn whole(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    let report = screen.diagnostics(metrics, &chrome(screen));
    report.issues.is_empty()
        && report
            .layout
            .nodes
            .iter()
            .flat_map(|node| &node.text_lines)
            .all(|line| !line.ends_with('\u{2026}'))
}

/// The question, as much of it as the bar has room for.
fn question(metrics: &DisplayMetrics) -> &'static str {
    let bar = ScreenBuilder::new("welcome-choose")
        .top_bar(CHOOSE_TITLE)
        .owns_back(true)
        .build();
    if whole(&bar, metrics) {
        CHOOSE_TITLE
    } else {
        CHOOSE_TITLE_SHORT
    }
}

/// Whether a drawing set in a column was drawn at its own size. A band that
/// finds its columns too narrow stacks them, and a picture then stretches
/// over the whole width.
fn beside(screen: &Screen, picture: TilePicture, metrics: &DisplayMetrics) -> bool {
    screen
        .layout_with(metrics, &chrome(screen))
        .nodes
        .iter()
        .any(|node| {
            let near = |drawn: i32, own: u32| {
                u32::try_from(drawn).is_ok_and(|drawn| drawn.abs_diff(own) <= 2)
            };
            near(node.rect.width, picture.source.0) && near(node.rect.height, picture.source.1)
        })
}

fn slot_width(width: i32, metrics: &DisplayMetrics) -> SlotWidth {
    SlotWidth::Fixed(
        u16::try_from(width * 254 / metrics.pixels_per_inch.max(1)).unwrap_or(u16::MAX),
    )
}

/// A picture on the page. One that fills its shape has a rule round it to say
/// where it stops; one with paper all about it needs none.
fn plate(builder: ScreenBuilder, art: Art, picture: TilePicture) -> ScreenBuilder {
    if art.fills() {
        builder.picture(picture, 300)
    } else {
        builder.unframed_picture(picture, 300)
    }
}

/// One side of a drawing set beside its words.
#[derive(Clone, Copy)]
enum Slot<'a> {
    Picture(Art, TilePicture),
    Air,
    Words(&'a dyn Fn(ScreenBuilder) -> ScreenBuilder),
}

impl Slot<'_> {
    fn build(self, builder: ScreenBuilder) -> ScreenBuilder {
        match self {
            Self::Picture(art, picture) => plate(builder, art, picture),
            Self::Air => builder,
            Self::Words(words) => words(builder),
        }
    }
}

const fn ticked_state(on: bool) -> RowState {
    if on {
        RowState::Checked
    } else {
        RowState::Unchecked
    }
}

/// "Sudoku, Crossword and Inkling".
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn turning(screen: ScreenBuilder, page: usize, of: usize) -> ScreenBuilder {
    if of < 2 {
        return screen;
    }
    screen.page_turns(LESS, MORE).page_position(
        u16::try_from(page + 1).unwrap_or(u16::MAX),
        u16::try_from(of).unwrap_or(u16::MAX),
    )
}

/// Where a list folds, asked of the layout itself: a page takes rows until
/// one more would not be drawn whole.
fn folds(
    count: usize,
    metrics: &DisplayMetrics,
    build: &dyn Fn(usize, usize, usize, usize) -> Screen,
) -> Vec<(usize, usize)> {
    if whole(&build(0, count, 0, 1), metrics) {
        return vec![(0, count)];
    }
    // Measured as a middle page, which carries both arrows.
    let fits = |from: usize, to: usize| whole(&build(from, to, 1, 3), metrics);
    let mut pages = Vec::new();
    let mut from = 0;
    // Pages hold about as much as each other, so the last one is where to
    // start looking. Every tick folds the list again, on a slow processor.
    let mut likely = 6;
    while from < count {
        let mut to = (from + likely).min(count);
        if fits(from, to) {
            while to < count && fits(from, to + 1) {
                to += 1;
            }
        } else {
            to -= 1;
            while to > from + 1 && !fits(from, to) {
                to -= 1;
            }
            to = to.max(from + 1);
        }
        likely = to - from;
        pages.push((from, to));
        from = to;
    }
    // Shared out evenly where that fits, so the last page is never one row
    // that looks as if something went missing.
    let each = count.div_ceil(pages.len());
    let even: Vec<(usize, usize)> = (0..count)
        .step_by(each)
        .map(|from| (from, (from + each).min(count)))
        .collect();
    if even
        .iter()
        .all(|&(from, to)| whole(&build(from, to, 1, 3), metrics))
    {
        even
    } else {
        pages
    }
}

/// Whether what stopped one install will stop the next one as well.
const fn stops_everything(error: DeviceError) -> bool {
    matches!(error, DeviceError::Unreachable | DeviceError::TimedOut)
}

/// Why an app did not arrive, in a sentence the owner can act on.
const fn because(error: DeviceError) -> &'static str {
    match error {
        DeviceError::Unreachable | DeviceError::TimedOut => "Check that Wi-Fi is connected.",
        DeviceError::Backend => "Check that your Kobo has free space.",
        _ => "You can also get them later from App Store.",
    }
}

impl Welcome {
    /// A rehearsal never fetches a catalog or starts an installation.
    #[must_use]
    pub fn preview() -> Self {
        Self {
            catalog: Catalog::Preview,
            ..Self::default()
        }
    }

    fn includes(&self, bundle: &Bundle, chosen: bool, pick: &Pick) -> bool {
        // Offer the News bundle's Browse pick with every starter set and
        // interest, without changing the bundles in the App Store.
        let browse = pick.id == "browser";
        match self.source {
            Source::Interests => chosen || (browse && self.chosen.contains(&true)),
            Source::Set(id) => bundle.id == id || browse,
            Source::Poem(_) => pick.id == "verses",
        }
    }

    /// The apps the ticked bundles offer, once each, in the bundles' order,
    /// without the ones this reader already has.
    ///
    /// Once the catalog is here an app it does not carry, or one that needs a
    /// newer Cobalt, is left out: an offer that can only fail is not one.
    fn offered(&self) -> Vec<&'static Pick> {
        let mut offered: Vec<&'static Pick> = Vec::new();
        for (bundle, chosen) in BUNDLES.iter().zip(self.chosen) {
            for pick in bundle.picks {
                if !self.includes(bundle, chosen, pick) {
                    continue;
                }
                let known = offered.iter().any(|other| other.id == pick.id);
                if !known && !self.installed.contains(pick.id) && self.can_install(pick) {
                    offered.push(pick);
                }
            }
        }
        offered
    }

    fn can_install(&self, pick: &Pick) -> bool {
        self.catalog != Catalog::Here
            || self.app(pick).is_some_and(|app| {
                !app.is_installed() && app.is_compatible_with(env!("CARGO_PKG_VERSION"))
            })
    }

    fn app(&self, pick: &Pick) -> Option<&AppInfo> {
        self.apps.iter().find(|app| app.id == pick.id)
    }

    fn is_ticked(&self, pick: &Pick) -> bool {
        self.turned
            .iter()
            .find(|(id, _)| *id == pick.id)
            .map_or(pick.ticked, |(_, on)| *on)
    }

    fn wanted(&self) -> Vec<&'static Pick> {
        self.offered()
            .into_iter()
            .filter(|pick| self.is_ticked(pick))
            .collect()
    }

    /// The apps of the ticked bundles this reader already has.
    fn held(&self) -> Vec<&'static str> {
        let mut held = Vec::new();
        for (bundle, chosen) in BUNDLES.iter().zip(self.chosen) {
            for pick in bundle.picks {
                let here = self.installed.contains(pick.id)
                    || self.app(pick).is_some_and(AppInfo::is_installed);
                if self.includes(bundle, chosen, pick) && here && !held.contains(&pick.name) {
                    held.push(pick.name);
                }
            }
        }
        held
    }

    /// The drawing as it will be, for a screen that is only being measured.
    /// Cutting one is work a slow reader can feel, so a screen is settled
    /// with these and each drawing is then cut once.
    fn outline(art: Art, width: i32, height: i32) -> Option<TilePicture> {
        Some(TilePicture::new(
            Self::handle(art)?,
            u32::try_from(width).ok().filter(|&width| width > 0)?,
            u32::try_from(height).ok().filter(|&height| height > 0)?,
        ))
    }

    fn handle(art: Art) -> Option<PictureHandle> {
        let place = Art::ALL.iter().position(|other| *other == art)?;
        Some(PictureHandle(FIRST_PICTURE + u32::try_from(place).ok()?))
    }

    /// Cuts the drawing `outline` stands for, unless it is already there at
    /// that size. A screen whose drawing could not be placed is drawn
    /// without it.
    fn cut(&mut self, context: &mut Context, art: Art, outline: TilePicture) -> bool {
        if self.pictures.contains(&(art, outline)) {
            return true;
        }
        let (width, height) = outline.source;
        let colour = context.panel_shows_colour();
        let placed = art.cut(width, height, colour).is_some_and(|cut| {
            context
                .put_picture_shown(outline.handle, cut.width, cut.height, cut.grey, cut.colour)
                .is_some()
        });
        self.pictures.retain(|(other, _)| *other != art);
        if placed {
            self.pictures.push((art, outline));
        }
        placed
    }

    /// A drawing over some words, or beside them on a panel held sideways.
    fn illustrated(
        &mut self,
        context: &mut Context,
        name: &str,
        art: Art,
        words: &dyn Fn(ScreenBuilder) -> ScreenBuilder,
        foot: &dyn Fn(ScreenBuilder) -> ScreenBuilder,
    ) -> Screen {
        let metrics = context.metrics();
        // Navigation belongs to the page, even when the words occupy one column.
        let page = || {
            let screen = ScreenBuilder::new(name);
            match self.step {
                Step::Intro if self.catalog == Catalog::Preview => {
                    screen.owns_back(true).top_bar("Preview onboarding")
                }
                Step::Start => screen.owns_back(true).top_bar("Start page"),
                Step::Sets => screen
                    .owns_back(true)
                    .top_bar("Cobalt")
                    .top_bar_action(SKIP, "Skip"),
                Step::Sample => screen.owns_back(true).top_bar("A first reading"),
                _ => screen,
            }
        };
        // What belongs to the foot of the screen stays there whatever is above
        // it, so it is measured without the space that pushes it down.
        let plain = foot(words(page()).fill()).build();
        let measured = foot(words(page())).build();
        let area = metrics.prose_area(plain.owns_back, true);
        let room = area.height - metrics.status_band_height();
        if metrics.width > metrics.height {
            // The width of the words' own column decides how tall they are,
            // so the drawing gives way in steps until both fit.
            for share in [9, 8, 7, 6] {
                let width = metrics.content_width() * share / 20;
                let height = (room - area.gap).min(width);
                let Some(picture) = Self::outline(art, width, height) else {
                    break;
                };
                let slot = slot_width(width, &metrics);
                let screen = foot(
                    page()
                        .band(
                            BandAlign::Middle,
                            [
                                (slot, Slot::Picture(art, picture)),
                                (SlotWidth::Fixed(40), Slot::Air),
                                (SlotWidth::Fill, Slot::Words(words)),
                            ]
                            .map(|(width, slot)| (width, move |builder| slot.build(builder))),
                        )
                        .fill(),
                )
                .build();
                if whole(&screen, &metrics) && beside(&screen, picture, &metrics) {
                    return if self.cut(context, art, picture) {
                        screen
                    } else {
                        plain
                    };
                }
            }
            return plain;
        }
        let used = measured
            .layout_with(&metrics, &chrome(&measured))
            .content_used();
        // Set on the page inside the margins, as a plate is in a book.
        let width = metrics.content_width();
        let tallest = if art == Art::Starters {
            width / 2
        } else if matches!(art, Art::Bookplate | Art::Nook | Art::Wren) || art.fills() {
            width * 2 / 3
        } else {
            width * 5 / 6
        };
        let mut height = (room - used - area.gap * 4).min(tallest);
        while height >= metrics.tenth_mm(LEAST_ART) {
            let Some(picture) = Self::outline(art, width, height) else {
                break;
            };
            let screen = foot(words(plate(page(), art, picture)).fill()).build();
            if whole(&screen, &metrics) {
                return if self.cut(context, art, picture) {
                    screen
                } else {
                    plain
                };
            }
            height -= metrics.tenth_mm(20);
        }
        plain
    }

    /// The screen for where the owner is.
    pub fn screen(&mut self, context: &mut Context) -> Screen {
        match self.step {
            Step::Intro => self.intro(context),
            Step::Start => self.start_page(context),
            Step::Sets => self.sets(context),
            Step::Sample => self.sample(context),
            Step::Poem(page) => self.poem(context, page),
            Step::Choose(page) => self.choose(context, page),
            Step::Review(page) => self.review(context, page),
            Step::Offline => Self::offline(),
            Step::Installing => self.installing(context),
            Step::Short => self.short(context),
        }
    }

    fn intro(&mut self, context: &mut Context) -> Screen {
        let preview = self.catalog == Catalog::Preview;
        self.illustrated(
            context,
            "welcome-page",
            Art::Bookplate,
            &|screen| {
                screen
                    .heading("Welcome to Cobalt")
                    .text("Add apps for reading, news and games. Your books stay on your Kobo.")
                    .secondary(if preview {
                        "Preview only. Nothing will be saved or installed."
                    } else {
                        "Tap Kobo reader to return to your books at any time."
                    })
            },
            &|screen| screen.action_pair((SKIP, "Skip"), (NEXT, "Get started")),
        )
    }

    fn start_page(&mut self, context: &mut Context) -> Screen {
        let preview = self.catalog == Catalog::Preview;
        self.illustrated(
            context,
            "welcome-start",
            Art::Nook,
            &|screen| {
                screen
                    .heading("Where would you like to start?")
                    .secondary(if preview {
                        "Preview only. Your start page won’t change."
                    } else {
                        "Cobalt will open here each time."
                    })
                    .rows([
                        (BOOKS, "Books", "Go straight to your library.", Glyph::Book),
                        (APPS, "Apps", "Choose apps for your Kobo.", Glyph::App),
                    ])
            },
            &|screen| screen.action_bar([(SKIP, "Skip"), (SAMPLE, "Try a poem")]),
        )
    }

    fn sets(&mut self, context: &mut Context) -> Screen {
        self.illustrated(
            context,
            "welcome-sets",
            Art::Starters,
            &|screen| {
                screen
                    .heading("Pick a starter set")
                    .secondary("See what’s inside before you install.")
                    .rows([
                        (
                            "set-books",
                            "Books and audiobooks",
                            "Classics, poems and comics",
                            1u16,
                        ),
                        ("set-puzzles", "Puzzles", "Sudoku, crosswords and more", 2),
                        (
                            "set-news",
                            "News and articles",
                            "Web pages, feeds and stories",
                            3,
                        ),
                    ])
            },
            &|screen| screen.bottom_action(INTERESTS, "Choose by interest"),
        )
    }

    fn sample(&mut self, context: &mut Context) -> Screen {
        self.illustrated(
            context, "welcome-sample", Art::Wren,
            &|screen| screen.heading("One small poem")
                .text("Meet Verses, an app that brings you a poem each day. Try a page here without installing anything."),
            &|screen| screen.action_pair((SKIP,"Skip"),(NEXT,"Read the poem")),
        )
    }

    /// Emily Dickinson, “Hope”, Poems, Second Series (1891).
    fn poem(&mut self, context: &Context, page: usize) -> Screen {
        const LINES: [&str; 12] = [
            "Hope is the thing with feathers",
            "That perches in the soul,",
            "And sings the tune without the words,",
            "And never stops at all,",
            "And sweetest in the gale is heard;",
            "And sore must be the storm",
            "That could abash the little bird",
            "That kept so many warm.",
            "I’ve heard it in the chillest land,",
            "And on the strangest sea;",
            "Yet, never, in extremity,",
            "It asked a crumb of me.",
        ];
        let build = |from: usize, to: usize, page: usize, of: usize| {
            let mut screen = ScreenBuilder::new("welcome-poem")
                .top_bar("Verses")
                .owns_back(true)
                .heading("Hope is the thing with feathers")
                .secondary("Emily Dickinson");
            let mut line = from;
            while line < to {
                let end = (line / 4 * 4 + 4).min(to);
                screen = screen.text(LINES[line..end].join("\n"));
                line = end;
            }
            turning(screen, page, of)
                .action_bar([(SKIP, "Go to apps"), (NEXT, "View Verses")])
                .build()
        };
        let pages = folds(LINES.len(), &context.metrics(), &build);
        let page = page.min(pages.len() - 1);
        self.pages = pages.len();
        build(pages[page].0, pages[page].1, page, pages.len())
    }

    /// Keep both buttons in place as choices are ticked and unticked.
    fn choice_foot(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let state = if self.chosen.contains(&true) {
            kobo_sdk::ControlState::Enabled
        } else {
            kobo_sdk::ControlState::Disabled
        };
        screen.band(
            BandAlign::Middle,
            [
                (
                    SlotWidth::Fill,
                    Box::new(|slot: ScreenBuilder| slot.outlined_button(SKIP, "Not now"))
                        as Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>,
                ),
                (
                    SlotWidth::Fill,
                    Box::new(move |slot: ScreenBuilder| {
                        slot.primary_button_with_state(NEXT, "Review apps", state)
                    }),
                ),
            ],
        )
    }

    fn choose(&mut self, context: &mut Context, page: usize) -> Screen {
        let metrics = context.metrics();
        let across = if metrics.width > metrics.height { 3 } else { 2 };
        let lines = BUNDLES.len().div_ceil(across);
        let title = question(&metrics);
        let plain = self.choice_cards(title, across, None);
        let area = metrics.prose_area(true, true);
        let used = plain.layout_with(&metrics, &chrome(&plain)).content_used();
        let room = area.height - metrics.status_band_height() - used;
        let gutter = metrics.space(Space::Small);
        let columns = i32::try_from(across).unwrap_or(2);
        let width = (metrics.content_width() - gutter * (columns - 1)) / columns;
        let rows = i32::try_from(lines).unwrap_or(3);
        let mut height = (room / rows - area.gap).min(width * 3 / 4);
        // Flatter than this, a picture is a strip with nobody's face in it.
        while height >= metrics.tenth_mm(LEAST_CARD).max(width * 3 / 10) {
            let pictures: Vec<TilePicture> = BUNDLES
                .iter()
                .filter_map(|bundle| Self::outline(bundle.art, width, height))
                .collect();
            if pictures.len() == BUNDLES.len() {
                let screen = self.choice_cards(title, across, Some(&pictures));
                if whole(&screen, &metrics) && beside(&screen, pictures[0], &metrics) {
                    let mut all = true;
                    for (bundle, picture) in BUNDLES.iter().zip(&pictures) {
                        all &= self.cut(context, bundle.art, *picture);
                    }
                    if all {
                        return screen;
                    }
                    break;
                }
            }
            height -= metrics.tenth_mm(10);
        }
        self.choice_list(&metrics, page)
    }

    /// Each bundle's drawing with its name and its tick box under it.
    fn choice_cards(&self, title: &str, across: usize, pictures: Option<&[TilePicture]>) -> Screen {
        let mut screen = ScreenBuilder::new("welcome-choose")
            .top_bar(title)
            .owns_back(true)
            .secondary(CHOOSE_HINT);
        for (line, bundles) in BUNDLES.chunks(across).enumerate() {
            screen = screen.band(
                BandAlign::Top,
                bundles.iter().enumerate().map(|(column, bundle)| {
                    let at = line * across + column;
                    let picture = pictures.map(|pictures| pictures[at]);
                    let state = ticked_state(self.chosen[at]);
                    (SlotWidth::Fill, move |slot: ScreenBuilder| {
                        let name = choice(bundle);
                        let slot = match picture {
                            Some(picture) => {
                                slot.picture(picture, 300).picture_links(vec![PictureLink {
                                    action: kobo_sdk::action_id(&name),
                                    x: 0,
                                    y: 0,
                                    width: picture.source.0,
                                    height: picture.source.1,
                                }])
                            }
                            None => slot,
                        };
                        slot.checked_rows([(name, bundle.title, "", Glyph::App, state)])
                    })
                }),
            );
        }
        // Measure without the flexible space, then pin the buttons below the cards.
        self.choice_foot(if pictures.is_some() {
            screen.fill()
        } else {
            screen
        })
        .build()
    }

    /// The same question as a list, where type is too large for drawings.
    fn choice_list(&self, metrics: &DisplayMetrics, page: usize) -> Screen {
        let title = question(metrics);
        let build = |from: usize, to: usize, page: usize, of: usize| {
            let screen = ScreenBuilder::new("welcome-choose")
                .top_bar(title)
                .owns_back(true)
                .secondary(CHOOSE_HINT)
                .checked_rows(BUNDLES[from..to].iter().enumerate().map(|(at, bundle)| {
                    (
                        choice(bundle),
                        bundle.title,
                        "",
                        Glyph::App,
                        ticked_state(self.chosen[from + at]),
                    )
                }));
            self.choice_foot(turning(screen, page, of).fill()).build()
        };
        let pages = folds(BUNDLES.len(), metrics, &build);
        let page = page.min(pages.len() - 1);
        build(pages[page].0, pages[page].1, page, pages.len())
    }

    fn review(&mut self, context: &mut Context, page: usize) -> Screen {
        let metrics = context.metrics();
        let offered = self.offered();
        let held = self.held();
        let wanted = self.wanted().len();
        if offered.is_empty() {
            let screen = ScreenBuilder::new("welcome-review")
                .top_bar("Nothing to install")
                .owns_back(true);
            return if held.is_empty() {
                screen.splash(
                    None,
                    "No apps available",
                    "Go back to choose another interest or visit the App Store later.",
                )
            } else {
                screen.splash(
                    Some(Glyph::Check),
                    "Already on your Kobo",
                    format!("{}.", listed(&held)),
                )
            }
            .bottom_action(DONE, "Done")
            .build();
        }
        let waiting = self.waiting && self.catalog == Catalog::Asked;
        // Install takes the apps on every page, so what they may do together
        // is on every page too. On a single page each row has said it.
        let together = may(self
            .wanted()
            .into_iter()
            .filter_map(|pick| self.app(pick))
            .flat_map(|app| &app.capabilities));
        let build = |from: usize, to: usize, page: usize, of: usize| {
            let mut screen = ScreenBuilder::new("welcome-review")
                .top_bar(match self.source {
                    Source::Set(id) => crate::bundle(id).map_or(REVIEW_TITLE, |b| b.title),
                    Source::Poem(_) => "Verses",
                    Source::Interests => REVIEW_TITLE,
                })
                .owns_back(true);
            if from == 0 && !held.is_empty() {
                screen = screen.secondary(format!("Already on your Kobo: {}.", listed(&held)));
            }
            if let (Some(together), true) = (&together, of > 1) {
                screen = screen.secondary(format!("Together these apps can {together}."));
            }
            let screen = screen.checked_rows(offered[from..to].iter().map(|pick| {
                let note = self.app(pick).map_or_else(
                    || pick.note.to_owned(),
                    |app| described(pick, &app.capabilities),
                );
                (
                    toggle(pick),
                    pick.name,
                    note,
                    Glyph::App,
                    ticked_state(self.is_ticked(pick)),
                )
            }));
            let screen = turning(screen, page, of);
            if self.catalog == Catalog::Preview {
                screen.bottom_action(DONE, "Finish preview")
            } else if waiting {
                screen.bottom_action(INSTALL, "Getting the list of apps")
            } else {
                match wanted {
                    0 => screen.bottom_action(DONE, "Continue without these"),
                    _ if self.catalog != Catalog::Here => {
                        screen.bottom_action(INSTALL, "Check availability")
                    }
                    1 => screen.bottom_action(INSTALL, "Install 1 app"),
                    more => screen.bottom_action(INSTALL, format!("Install {more} apps")),
                }
            }
            .build()
        };
        let pages = folds(offered.len(), &metrics, &build);
        let page = page.min(pages.len() - 1);
        let screen = build(pages[page].0, pages[page].1, page, pages.len());
        self.pages = pages.len();
        screen
    }

    /// The list of apps could not be fetched. Nothing here says the Wi-Fi is
    /// off, because the reader may be connected to a network that leads
    /// nowhere, so both ways on are offered.
    fn offline() -> Screen {
        ScreenBuilder::new("welcome-offline")
            .splash(
                Some(Glyph::Wifi),
                "Check your Wi-Fi",
                "The apps couldn't be reached. Your choices are kept.",
            )
            .action_bar([(SKIP, "Not now"), (WIFI, "Settings"), (AGAIN, "Try again")])
            .build()
    }

    fn installing(&mut self, context: &mut Context) -> Screen {
        let at = self.total - self.queue.len();
        let pick = self.queue.first().copied();
        let title = format!("Installing {}", pick.map_or("", |pick| pick.name));
        let count = format!("{} of {}", (at + 1).min(self.total), self.total);
        let percent = u8::try_from(at * 100 / self.total.max(1)).unwrap_or(100);
        let art = pick.map_or(Art::Armchair, |pick| self.art_for(pick));
        let stopping = self.stopping;
        self.illustrated(
            context,
            "welcome-installing",
            art,
            &|screen| {
                screen
                    .heading(title.clone())
                    .activity(count.clone(), Some(percent))
            },
            &|screen| {
                if stopping {
                    screen.bottom_action(STOP, "Stopping after this app")
                } else {
                    screen.bottom_action(STOP, "Stop")
                }
            },
        )
    }

    fn art_for(&self, pick: &Pick) -> Art {
        BUNDLES
            .iter()
            .zip(self.chosen)
            .find(|(bundle, chosen)| {
                *chosen && bundle.picks.iter().any(|other| other.id == pick.id)
            })
            .map_or(Art::Armchair, |(bundle, _)| bundle.art)
    }

    /// Some apps arrived and some did not. Says which, why, and what now.
    fn short(&mut self, context: &mut Context) -> Screen {
        let names: Vec<&str> = self.failed.iter().map(|pick| pick.name).collect();
        let metrics = context.metrics();
        let why = self.why.map_or("", because);
        let title = match self.done.len() {
            0 => "No apps were installed".to_owned(),
            1 => "1 app is ready".to_owned(),
            ready => format!("{ready} apps are ready"),
        };
        // At the largest type a long list of names is a count, never a cut.
        let long = format!("Not installed: {}. {why}", listed(&names));
        let brief = format!(
            "{} {} not installed. {why}",
            names.len(),
            if names.len() == 1 {
                "app was"
            } else {
                "apps were"
            }
        );
        let build = |says: String| {
            ScreenBuilder::new("welcome-short")
                .splash(Some(Glyph::Download), title.clone(), says)
                .action_bar([(DONE, "Continue"), (AGAIN, "Try again")])
                .build()
        };
        let screen = build(long.trim_end().to_owned());
        if whole(&screen, &metrics) {
            screen
        } else {
            build(brief.trim_end().to_owned())
        }
    }

    /// Fetches the list of apps while the owner reads the welcome, so it
    /// is usually here by the time it is wanted.
    pub fn begin(&mut self, context: &mut Context) {
        if self.catalog == Catalog::Preview {
            return;
        }
        self.catalog = Catalog::Asked;
        context.applications().refresh_catalog();
    }

    /// What this reader already has, from the launcher's own list.
    pub fn has(&mut self, apps: &[AppInfo]) {
        self.installed = apps.iter().map(|app| app.id.clone()).collect();
    }

    /// Back in front after Settings: the network may be there now.
    pub fn returned(&mut self, context: &mut Context) {
        if self.step == Step::Offline {
            self.step = Step::Review(0);
            self.waiting = false;
            self.begin(context);
        }
    }

    pub fn act(&mut self, context: &mut Context, action: ActionId) -> Outcome {
        if is(action, SKIP) {
            return Outcome::Finished(self.done.clone());
        }
        let back = action == ActionId::BACK || is(action, BACK);
        match self.step {
            Step::Intro if back => return Outcome::Finished(Vec::new()),
            Step::Intro if is(action, NEXT) => self.step = Step::Start,
            Step::Start if back => self.step = Step::Intro,
            Step::Start if is(action, BOOKS) => return Outcome::Books,
            Step::Start if is(action, APPS) => self.step = Step::Sets,
            Step::Start if is(action, SAMPLE) => self.step = Step::Sample,
            Step::Sample | Step::Sets if back => self.step = Step::Start,
            Step::Sample if is(action, NEXT) => self.step = Step::Poem(0),
            Step::Poem(_) if back => self.step = Step::Sample,
            Step::Poem(page) if is(action, MORE) => {
                self.step = Step::Poem((page + 1).min(self.pages.saturating_sub(1)));
            }
            Step::Poem(page) if is(action, LESS) => self.step = Step::Poem(page.saturating_sub(1)),
            Step::Poem(page) if is(action, NEXT) => {
                self.source = Source::Poem(page);
                self.step = Step::Review(0);
            }
            Step::Sets if is(action, INTERESTS) => {
                self.source = Source::Interests;
                self.step = Step::Choose(0);
            }
            Step::Sets => {
                let Some(id) = ["books", "puzzles", "news"]
                    .into_iter()
                    .find(|id| is(action, &format!("set-{id}")))
                else {
                    return Outcome::Stay;
                };
                self.source = Source::Set(id);
                self.step = Step::Review(0);
            }
            Step::Choose(_) if back => self.step = Step::Sets,
            Step::Choose(_) if is(action, NEXT) && self.chosen.contains(&true) => {
                self.step = Step::Review(0);
            }
            Step::Choose(page) if is(action, MORE) => self.step = Step::Choose(page + 1),
            Step::Choose(page) if is(action, LESS) => {
                self.step = Step::Choose(page.saturating_sub(1));
            }
            Step::Choose(_) => {
                let Some(at) = BUNDLES
                    .iter()
                    .position(|bundle| is(action, &choice(bundle)))
                else {
                    return Outcome::Stay;
                };
                self.chosen[at] = !self.chosen[at];
            }
            Step::Review(_) if back => {
                self.waiting = false;
                self.step = match self.source {
                    Source::Interests => Step::Choose(0),
                    Source::Set(_) => Step::Sets,
                    Source::Poem(page) => Step::Poem(page),
                };
            }
            Step::Review(page) if is(action, MORE) => {
                self.step = Step::Review((page + 1).min(self.pages.saturating_sub(1)));
            }
            Step::Review(page) if is(action, LESS) => {
                self.step = Step::Review(page.saturating_sub(1));
            }
            Step::Review(_) if is(action, INSTALL) => return self.install(context),
            Step::Review(_) if is(action, DONE) => return Outcome::Finished(self.done.clone()),
            Step::Review(_) => return self.toggle_app(action),
            Step::Offline if is(action, WIFI) => return Outcome::Settings,
            Step::Offline if is(action, AGAIN) => {
                self.step = Step::Review(0);
                return self.install(context);
            }
            Step::Offline if back => self.step = Step::Review(0),
            Step::Installing if is(action, STOP) || back => {
                if self.stopping {
                    return Outcome::Stay;
                }
                self.stopping = true;
            }
            Step::Short if is(action, AGAIN) => {
                self.queue = std::mem::take(&mut self.failed);
                self.total = self.queue.len();
                self.why = None;
                return self.next(context);
            }
            Step::Short if is(action, DONE) || back => {
                return Outcome::Finished(self.done.clone());
            }
            _ => return Outcome::Stay,
        }
        Outcome::Show
    }

    fn toggle_app(&mut self, action: ActionId) -> Outcome {
        let Some(pick) = self
            .offered()
            .into_iter()
            .find(|pick| is(action, &toggle(pick)))
        else {
            return Outcome::Stay;
        };
        let on = !self.is_ticked(pick);
        self.turned.retain(|(id, _)| *id != pick.id);
        self.turned.push((pick.id, on));
        Outcome::Show
    }

    fn install(&mut self, context: &mut Context) -> Outcome {
        match self.catalog {
            Catalog::Preview => Outcome::Finished(Vec::new()),
            Catalog::Here => {
                self.waiting = false;
                self.queue = self.wanted();
                self.total = self.queue.len();
                self.next(context)
            }
            Catalog::Asked => {
                self.waiting = true;
                Outcome::Show
            }
            Catalog::Failed(_) => {
                // Asked again rather than believed: the network may have come
                // up while the owner was choosing.
                self.waiting = true;
                self.begin(context);
                Outcome::Show
            }
        }
    }

    /// Starts the next install, or ends.
    fn next(&mut self, context: &mut Context) -> Outcome {
        while let Some(pick) = self.queue.first().copied() {
            if self.stopping {
                break;
            }
            self.step = Step::Installing;
            if context.applications().install(pick.id) {
                return Outcome::Show;
            }
            self.failed.push(self.queue.remove(0));
        }
        self.queue.clear();
        self.stopping = false;
        if self.failed.is_empty() {
            return Outcome::Finished(self.done.clone());
        }
        self.step = Step::Short;
        Outcome::Show
    }

    pub fn answered(
        &mut self,
        context: &mut Context,
        request: &DeviceRequest,
        result: &DeviceResult,
    ) -> Outcome {
        if self.catalog == Catalog::Preview {
            return Outcome::Stay;
        }
        match (request, result) {
            (DeviceRequest::RefreshAppCatalog, DeviceResult::Apps { entries }) => {
                self.apps.clone_from(entries);
                self.catalog = Catalog::Here;
                if self.waiting {
                    // What was listed may have changed: an app withdrawn, or
                    // one that needs a newer Cobalt. Nothing is installed
                    // that the owner has not seen with what it uses.
                    self.waiting = false;
                    self.step = Step::Review(0);
                    return Outcome::Show;
                }
                if matches!(self.step, Step::Review(_)) {
                    return Outcome::Show;
                }
                Outcome::Stay
            }
            (DeviceRequest::RefreshAppCatalog, DeviceResult::Failed(error)) => {
                self.unfetched(*error)
            }
            (DeviceRequest::RefreshAppCatalog, DeviceResult::Denied(_)) => {
                self.unfetched(DeviceError::Backend)
            }
            (DeviceRequest::InstallApp { id }, answer) if self.step == Step::Installing => {
                if self.queue.first().is_none_or(|pick| pick.id != id) {
                    return Outcome::Stay;
                }
                let pick = self.queue.remove(0);
                if matches!(answer, DeviceResult::Done) {
                    self.installed.insert(pick.id.to_owned());
                    self.done.push(pick.id.to_owned());
                } else {
                    self.failed.push(pick);
                    if let DeviceResult::Failed(error) = answer {
                        self.why = Some(*error);
                        // Whatever stopped this one stops the rest: no
                        // network, no room. They are counted, not tried.
                        if stops_everything(*error) {
                            self.failed.append(&mut self.queue);
                        }
                    }
                }
                self.next(context)
            }
            _ => Outcome::Stay,
        }
    }

    fn unfetched(&mut self, error: DeviceError) -> Outcome {
        self.catalog = Catalog::Failed(error);
        if !self.waiting {
            return Outcome::Stay;
        }
        self.waiting = false;
        self.step = Step::Offline;
        Outcome::Show
    }
}

/// Ways for the tests to stand on a screen without walking to it.
#[cfg(feature = "test-screens")]
impl Welcome {
    pub fn choose_only(&mut self, on: &[bool]) {
        self.chosen.copy_from_slice(on);
        self.turned.clear();
    }

    pub fn with_catalog(&mut self, context: &mut Context, entries: &[AppInfo]) {
        self.has(
            &entries
                .iter()
                .filter(|app| app.is_installed())
                .cloned()
                .collect::<Vec<_>>(),
        );
        self.answered(
            context,
            &DeviceRequest::RefreshAppCatalog,
            &DeviceResult::Apps {
                entries: entries.to_vec(),
            },
        );
    }

    #[must_use]
    pub const fn review_pages(&self) -> usize {
        self.pages
    }

    pub fn show_installing(&mut self, pick: &'static Pick, stopping: bool) {
        self.queue = vec![pick];
        self.total = 27;
        self.stopping = stopping;
        self.step = Step::Installing;
    }

    pub fn show_short(&mut self, failed: &[&'static Pick], ready: usize, why: Option<DeviceError>) {
        self.queue.clear();
        self.stopping = false;
        self.failed = failed.to_vec();
        self.done = (0..ready).map(|at| at.to_string()).collect();
        self.why = why;
        self.step = Step::Short;
    }
}

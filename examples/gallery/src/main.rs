//! Every UI primitive, on one device, so each can be checked by eye.
//!
//! This is a test instrument as much as a demonstration. If a primitive looks
//! wrong here it looks wrong everywhere, and the layout tests only prove that
//! sizes are right, not that the result is worth reading.

use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BandAlign, BannerLevel, Chrome, Context, ControlState, DisplayMetrics,
    FieldKind, Glyph, KoboApp, LayoutIssueKind, LogLevel, ParagraphPresentation, PictureHandle,
    QuoteRole, RichTextSpan, RowLead, RowState, Screen, ScreenBuilder, SlotWidth, Space, TableRow,
    Task, TaskId, TaskOutcome, TextPresentation, Tile, TilePicture, TileShape, TileState,
};
use std::process::ExitCode;

/// Every icon the system draws, with the name it is called by.
///
/// Derived from `Glyph::ALL` rather than written out, because the hand-written
/// table drifted: the enum grew from eighteen glyphs to twenty-nine and this
/// list stayed at eighteen, so eleven icons shipped without anyone ever having
/// looked at one on a panel. A table that cannot be out of date is worth more
/// than a prettier caption.
fn icons() -> Vec<(String, String, Glyph)> {
    Glyph::ALL
        .iter()
        .map(|glyph| {
            let name = format!("{glyph:?}");
            (format!("icon-{}", name.to_lowercase()), name, *glyph)
        })
        .collect()
}

/// The options the choice offers, named once so that what is drawn, what a tap
/// means, and which row is marked can never disagree.
const FILINGS: [(&str, &str); 4] = [
    ("file-keep", "Keep for later"),
    ("file-share", "Share it"),
    ("file-archive", "Archive"),
    ("file-discard", "Discard"),
];

/// The update channels the short option list offers, with what each means.
const CHANNELS: [(&str, &str, &str); 3] = [
    ("channel-stable", "Stable", "Updates every few weeks"),
    ("channel-beta", "Beta", "New things first, sometimes rough"),
    ("channel-off", "Off", "Only when you ask"),
];

/// The zones the full-screen option list pages through: enough of them that
/// the list takes several pages at every text size, which is the case the
/// control exists for.
const ZONES: [(&str, &str); 24] = [
    ("Reykjavik", "UTC+0"),
    ("Lisbon", "UTC+0, summer UTC+1"),
    ("London", "UTC+0, summer UTC+1"),
    ("Paris", "UTC+1, summer UTC+2"),
    ("Berlin", "UTC+1, summer UTC+2"),
    ("Athens", "UTC+2, summer UTC+3"),
    ("Istanbul", "UTC+3"),
    ("Dubai", "UTC+4"),
    ("Karachi", "UTC+5"),
    ("Kolkata", "UTC+5:30"),
    ("Dhaka", "UTC+6"),
    ("Bangkok", "UTC+7"),
    ("Singapore", "UTC+8"),
    ("Tokyo", "UTC+9"),
    ("Sydney", "UTC+10, summer UTC+11"),
    ("Noumea", "UTC+11"),
    ("Auckland", "UTC+12, summer UTC+13"),
    ("Honolulu", "UTC-10"),
    ("Anchorage", "UTC-9, summer UTC-8"),
    ("Los Angeles", "UTC-8, summer UTC-7"),
    ("Denver", "UTC-7, summer UTC-6"),
    ("Chicago", "UTC-6, summer UTC-5"),
    ("New York", "UTC-5, summer UTC-4"),
    ("Sao Paulo", "UTC-3"),
];

/// The rows that can be ticked, by name and label. Two, under a group row
/// that is ticked when both are: three rows and the bar are what a six inch
/// panel holds at the largest text size beside the gallery's own bars.
const SPECIES: [(&str, &str); 2] = [("species-wren", "Wren"), ("species-robin", "Robin")];

/// The step wedge: sixteen bands, one per grey the panel can actually resolve.
///
/// This is the instrument that tab exists for. A gradient of 256 values says
/// nothing on a display that quantises to sixteen; sixteen flat bands show
/// immediately whether the ends are clipping and whether the middle separates
/// at all under the reading light in the room.
const WEDGE_WIDTH: u32 = 320;
const WEDGE_HEIGHT: u32 = 96;

fn wedge() -> Vec<u8> {
    let mut grey = Vec::with_capacity((WEDGE_WIDTH * WEDGE_HEIGHT) as usize);
    for _ in 0..WEDGE_HEIGHT {
        for x in 0..WEDGE_WIDTH {
            let step = x * 16 / WEDGE_WIDTH;
            // 0, 17, 34 ... 255: the sixteen levels, evenly spaced.
            grey.push(u8::try_from(step * 17).unwrap_or(u8::MAX));
        }
    }
    grey
}

/// Something cover-shaped, for the portrait tile beside it.
const CARD_WIDTH: u32 = 190;
const CARD_HEIGHT: u32 = 300;

fn card() -> Vec<u8> {
    let mut grey = Vec::with_capacity((CARD_WIDTH * CARD_HEIGHT) as usize);
    for y in 0..CARD_HEIGHT {
        for x in 0..CARD_WIDTH {
            let border = x < 8 || y < 8 || x >= CARD_WIDTH - 8 || y >= CARD_HEIGHT - 8;
            let band = (y / 24) % 2 == 0;
            grey.push(if border {
                0
            } else if band {
                0xEE
            } else {
                0x66
            });
        }
    }
    grey
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Text,
    Lists,
    Input,
    States,
    Panel,
}

impl Tab {
    /// Five, and five is the ceiling: `max_nav_destinations` will not draw a
    /// sixth on a six inch panel, and a bar that silently drops its last
    /// destination is worse than a bar that never offered it. Everything past
    /// five is reached with `tabs()` inside a page, which is what `tabs()` is
    /// for.
    const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Text, "tab-text", "Type"),
        (Self::Lists, "tab-lists", "Lists"),
        (Self::Input, "tab-input", "Input"),
        (Self::States, "tab-states", "States"),
        (Self::Panel, "tab-panel", "Panel"),
    ];

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|(tab, _, _)| *tab == self)
            .unwrap_or(0)
    }

    /// The mark beside each destination. Five words on a six inch bar are five
    /// words; five marks are findable without reading them.
    const fn glyph(self) -> Glyph {
        match self {
            Self::Text => Glyph::Note,
            Self::Lists => Glyph::Book,
            Self::Input => Glyph::Search,
            Self::States => Glyph::Circle,
            Self::Panel => Glyph::Reader,
        }
    }

    /// The pages inside this tab, when one panel will not hold it.
    fn pages(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Text => &[
                ("page-type", "Type"),
                ("page-quotes", "Quotes"),
                ("page-marks", "Marks"),
                ("page-tone", "Tone"),
            ],
            Self::Lists => &[
                ("page-rows", "Rows"),
                ("page-tiles", "Tiles"),
                ("page-boards", "Boards"),
                ("page-icons", "Icons"),
            ],
            // Four, and four is the ceiling: `MAX_TABS` is 4, and a strip that
            // drops its fifth entry leaves a page with no way to reach it.
            Self::Input => &[
                ("page-buttons", "Buttons"),
                ("page-groups", "Groups"),
                ("page-input", "Fields"),
                ("page-over", "Overlays"),
            ],
            Self::States => &[
                ("page-nothing", "Empty"),
                ("page-offline", "Offline"),
                ("page-denied", "Denied"),
                ("page-trouble", "Error"),
            ],
            // One state per page, because a standard state is a splash and a
            // splash centres itself in the whole of what is left. Two of them
            // on one panel is two half-pages, which is neither.
            Self::Panel => &[
                ("page-folio", "Folio"),
                ("page-ghosting", "Ghosting"),
                ("page-transfer", "Transfer"),
                ("page-request", "Requests"),
            ],
        }
    }
}

/// One part of a page: the controls it draws, added to whatever is already
/// on the panel, and the builder calls that drew them.
///
/// The calls are printed under the sample. A reference that shows a control
/// without its name sends whoever wants one like it into the source, to find
/// which of sixty builder methods it was.
#[derive(Clone, Copy)]
struct Part {
    draw: fn(&Gallery, ScreenBuilder) -> ScreenBuilder,
    /// The `ScreenBuilder` methods behind the sample, comma separated.
    calls: &'static str,
}

impl Part {
    /// The line set under the sample, such as "Built with `grid()`".
    ///
    /// Without a leading dot on each call: a line may not break before a
    /// full stop, so "`.primary_button() .buttons()`" was one unbreakable
    /// run that wrapped after "Built" and cut a bracket onto a line of its
    /// own.
    fn caption(self) -> String {
        let calls = self
            .calls
            .split(", ")
            .map(|call| format!("{call}()"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("Built with {calls}")
    }
}

/// Where the reader is in the one job this gallery carries out end to end.
///
/// A reference application made only of pages showing controls teaches how
/// each control is drawn and nothing about how they follow one another. This
/// is the other half: choosing something, being asked to confirm it, watching
/// it happen, being told it is done, and then using what arrived. Each step
/// is drawn with the same controls the pages show, so nothing here is a
/// special case the toolkit does not offer everybody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Step {
    /// A book has been chosen and not yet asked for.
    Chosen,
    /// The question before anything is downloaded.
    Asked,
    /// It is arriving, and can still be stopped.
    Arriving,
    /// It arrived.
    Arrived,
    /// It is open, which is where a job about a book ends.
    Reading,
}

/// Where a tap inside the worked example leads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Move {
    To(Step),
    /// Out of the job altogether, back to the reference.
    Out,
}

/// What is floating above the screen, when something is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Floating {
    Menu,
    /// The Reader card's menu, and whether the Featured link raised it
    /// rather than the card's own mark, so it hangs from what was tapped.
    FolioMenu {
        from_link: bool,
    },
    Sheet,
    Confirm,
    /// The menu behind one row's overflow mark, by position in the list.
    RowMenu(usize),
    /// The sort picker's menu, hanging from its chip.
    Sort,
}

/// The orders the sort picker offers, by action and label.
///
/// One table for the picker and its handler, so an order the menu draws is
/// always an order a tap on it can choose.
const SORTS: [(&str, &str); 2] = [("sort-newest", "Newest"), ("sort-title", "Title")];

/// What an enabled specimen says when it is pressed. Disabled specimens
/// stay silent: saying no by being drawn unavailable is their whole point.
const SPECIMENS: &[(&str, &str)] = &[
    ("button-primary", "You pressed Download."),
    ("button-skip", "You pressed Skip."),
    ("button-one", "You pressed Keep."),
    ("button-two", "You pressed Discard."),
    ("button-second", "You pressed Keep both."),
    ("grp-save", "You pressed Save."),
    ("grp-share", "You pressed Share."),
    ("ctx-one", "You pressed Shelf."),
    ("ctx-one-menu", "You opened the Shelf menu."),
    ("ctx-two", "You pressed Feeds."),
    ("ctx-two-menu", "You opened the Feeds menu."),
    ("picture-one", "You pressed the tile with artwork."),
    (
        "picture-two",
        "You pressed the tile that is still arriving.",
    ),
    ("menu-one", "You pressed Ars Technica."),
    ("reading-controls", "You opened the reading menu."),
    ("state-browse", "You pressed Browse the catalogue."),
    ("state-retry", "You pressed Try again."),
    ("state-report", "You pressed Report it."),
    ("hold-here", "You held there."),
    ("banner-retry", "You pressed Check again."),
    ("store-birds", "You pressed Field guide to birds."),
    ("store-birds-update", "You pressed Update."),
    ("store-moths", "You pressed Moths."),
    ("store-moths-page", "You pressed the mark beside Moths."),
    ("species-delete", "You pressed Delete."),
    ("token-field", "You tapped the token field."),
    ("control-back", "You pressed Back 30 sec."),
    ("control-play", "You pressed Play."),
    ("control-forward", "You pressed Forward 30 sec."),
    ("inline-yes", "You pressed Delete."),
    ("inline-no", "You pressed Keep."),
    ("bar-search", "You pressed Search."),
    (
        kobo_sdk::JOIN_WIFI,
        "You pressed Join Wi-Fi. In an app, Cobalt opens Wi-Fi.",
    ),
    ("link-rich", "You followed the link in the rich text."),
    (
        "link-selectable",
        "You followed the link in the paragraph you can mark.",
    ),
    ("link-target", "You followed the link to somewhere else."),
    ("row-one", "You pressed Mrs Dalloway."),
    ("row-two", "You pressed Ulysses."),
    ("row-three", "You pressed The Waves."),
    ("long-row", "You pressed the row with the long title."),
    ("folio-settings", "You pressed Settings."),
    ("folio-terminal", "You pressed Terminal."),
    ("ghost-a", "You pressed Ink state."),
    ("ghost-b", "You pressed Paper state."),
];

/// What any other sample says when it is pressed: the boards, the pads, the
/// icon sheets and the tiles, which have no job in a reference but must not
/// feel dead either.
const ANY_SPECIMEN: &str = "The app got that tap. This sample does nothing more.";

#[allow(
    clippy::struct_excessive_bools,
    reason = "each specimen's on or off is its own, and folding them into one state would make two of them unable to be shown at once"
)]
struct Gallery {
    tab: Tab,
    /// Which page of the current tab is showing.
    ///
    /// One slot per tab rather than one number, so that leaving a tab and
    /// coming back returns to the page that was open. A tab bar that resets
    /// its own sub-page on every visit makes a five-tab app feel like it keeps
    /// forgetting where you were.
    page: [usize; Tab::ALL.len()],
    /// The two pictures, once the runtime has been given them.
    ///
    /// `None` until then, and a screen drawn while they are `None` is a
    /// perfectly good screen, a missing picture is a normal condition in this
    /// system, not an error, which is why every tile keeps its glyph.
    card: Option<TilePicture>,
    swatch: Option<TilePicture>,
    entry: TextEntry,
    answer: Option<String>,
    /// The search field on the Fields page, typed on its own keyboard.
    search: TextEntry,
    /// What was searched for, which only the search field shows.
    query: String,
    /// What the last pressed specimen said, so no enabled control feels dead.
    pressed: Option<&'static str>,
    /// Which page of the icon sheet is showing.
    icon_page: usize,
    /// Which panel of a page that takes more than one is showing.
    ///
    /// Several of these pages hold more controls than one panel of a Clara BW
    /// will take. Rather than thin the reference out until the worst case
    /// fits, they turn: the point of this application is that every control
    /// the toolkit draws is on the device somewhere.
    shown: usize,
    /// Which of the three checklist rows have been ticked.
    ticked: [bool; 2],
    /// Which filter chip is on.
    chip: usize,
    /// The size the stepper and the segments set. Apart from `chip`, so a
    /// specimen on one page never changes one on another.
    size: usize,
    /// Whether the long-labelled chip is on.
    long_chip: bool,
    /// Whether the folded replies on the Marks page are open.
    replies_open: bool,
    /// Whether the bookmark among the Fields page's controls is on.
    bookmarked: bool,
    /// Which of [`SORTS`] the sort picker says the list is in.
    sort: usize,
    /// Whether the keep-awake setting is on.
    ///
    /// Its own value rather than one read off `chip`. A switch whose state
    /// follows an unrelated control is a switch that cannot be switched, and
    /// a reference that draws one teaches the opposite of what it is for.
    keep_awake: bool,
    /// Whether the pushed detail screen is showing.
    detail: bool,
    /// What, if anything, is floating above the screen.
    ///
    /// One field rather than one bool per overlay, because only one thing can
    /// float at a time and two bools can both be true.
    floating: Option<Floating>,
    /// Bytes of the demonstration download that have arrived.
    received: u64,
    /// Whether that download is pretending to have failed.
    stalled: bool,
    loading: bool,
    task: Option<TaskId>,
    outcome: Option<String>,
    /// Where the worked example has got to, when it is running.
    step: Option<Step>,
    /// Whether the night light toggle is on.
    night_light: bool,
    /// Which of [`SPECIES`] are ticked.
    species: [bool; 2],
    /// Which of [`CHANNELS`] the short option list says is chosen.
    channel: usize,
    /// Which of [`ZONES`] is chosen.
    zone: usize,
    /// The page of the full-screen zone list, while it is open.
    zones: Option<u16>,
    /// Whether the labelled field is showing what a refusal looks like.
    refused: bool,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            tab: Tab::default(),
            page: [0; Tab::ALL.len()],
            card: None,
            swatch: None,
            // Binding the free-text row here is the whole mechanism: the row
            // drawn by `or_type` emits this action, and the field opens itself
            // when it sees it.
            entry: TextEntry::new().opened_by("file-other"),
            answer: None,
            search: TextEntry::new().opened_by("field-open"),
            query: String::new(),
            pressed: None,
            icon_page: 0,
            shown: 0,
            ticked: [true, false],
            chip: 0,
            size: 0,
            long_chip: false,
            replies_open: false,
            bookmarked: false,
            sort: 0,
            keep_awake: false,
            detail: false,
            floating: None,
            received: 1_150_000,
            stalled: false,
            loading: false,
            task: None,
            outcome: None,
            step: None,
            night_light: true,
            species: [true, false],
            channel: 0,
            zone: 2,
            zones: None,
            refused: false,
        }
    }
}

impl Gallery {
    /// Everything one page of the reference has to show, in the order it
    /// shows it.
    ///
    /// A page is a list of parts rather than one long method because how many
    /// of them fit on a panel is not known here: it depends on the device and
    /// on how large the reader has asked for the type to be, and the only
    /// honest answer to "does this fit" is to measure it.
    #[allow(
        clippy::too_many_lines,
        reason = "one table of every sample and its calls reads better whole than split"
    )]
    fn parts(tab: Tab, page: usize) -> &'static [Part] {
        match (tab, page) {
            (Tab::Text, 0) => &[
                Part {
                    draw: Gallery::type_page,
                    calls: "heading, text, secondary",
                },
                Part {
                    draw: Gallery::facts_page,
                    calls: "section_with_value, facts",
                },
            ],
            (Tab::Text, 1) => &[Part {
                draw: Gallery::quotes_page,
                calls: "paged_list, quote, command",
            }],
            (Tab::Text, 2) => &[
                Part {
                    draw: Gallery::marks_page,
                    calls: "heading_at_level, coloured_heading_at_level, coloured_quote, folding_byline",
                },
                Part {
                    draw: Gallery::quoted_page,
                    calls: "quote_as, table",
                },
                Part {
                    draw: Gallery::linked_text_page,
                    calls: "rich_text, text_linking, rich_text_linking, text_with_web_links, hold",
                },
            ],
            (Tab::Text, _) => &[
                Part {
                    draw: Gallery::banners_page,
                    calls: "banner",
                },
                Part {
                    draw: Gallery::acting_banners_page,
                    calls: "banner, banner_action",
                },
                Part {
                    draw: Gallery::tone_page,
                    calls: "picture, skeleton",
                },
                Part {
                    draw: Gallery::waiting_page,
                    calls: "progress, skeleton",
                },
            ],
            (Tab::Lists, 0) => &[
                Part {
                    draw: Gallery::rows_page,
                    calls: "rows_with_trailing",
                },
                Part {
                    draw: Gallery::checklist_page,
                    calls: "checklist",
                },
                Part {
                    draw: Gallery::selection_page,
                    calls: "checked_rows, selection_bar",
                },
                Part {
                    draw: Gallery::row_extras_page,
                    calls: "rows, row_button, row_badge",
                },
                Part {
                    draw: Gallery::long_labels_page,
                    calls: "rows_with_trailing, chips",
                },
            ],
            (Tab::Lists, 1) => &[
                Part {
                    draw: Gallery::bleed_page,
                    calls: "full_bleed_picture",
                },
                Part {
                    draw: Gallery::covers_page,
                    calls: "unframed_picture, picture_tiles",
                },
                Part {
                    draw: Gallery::marked_tiles,
                    calls: "contextual_tiles, apps",
                },
                Part {
                    draw: Gallery::tiles_page,
                    calls: "tile_grid",
                },
            ],
            (Tab::Lists, 2) => &[
                Part {
                    draw: Gallery::boards_page,
                    calls: "grid, grid_with_selection, board, board_with_selection",
                },
                Part {
                    draw: Gallery::pads_page,
                    calls: "pads",
                },
                Part {
                    draw: Gallery::crossword_page,
                    calls: "crossword_board",
                },
                Part {
                    draw: Gallery::marked_boards_page,
                    calls: "board_with_tones, numbered_board",
                },
                Part {
                    draw: Gallery::pencil_page,
                    calls: "pencil_board, terminal",
                },
            ],
            (Tab::Lists, _) => &[Part {
                draw: Gallery::icons_page,
                calls: "tiles, page_turns",
            }],
            (Tab::Input, 0) => &[
                Part {
                    draw: Gallery::buttons_page,
                    calls: "action_pair, choices, outlined_button, disabled_button",
                },
                Part {
                    draw: Gallery::stepper_page,
                    calls: "stepper, segmented, picker, toggles",
                },
                Part {
                    draw: Gallery::toggle_page,
                    calls: "toggle, toggle_with_state",
                },
            ],
            (Tab::Input, 1) => &[
                Part {
                    draw: Gallery::groups_page,
                    calls: "hero, band",
                },
                Part {
                    draw: Gallery::section_rows_page,
                    calls: "section_rows",
                },
            ],
            (Tab::Input, 2) => &[
                Part {
                    draw: Gallery::input_page,
                    calls: "field, chips, controls, control_on, confirm",
                },
                Part {
                    draw: Gallery::asking_page,
                    calls: "confirmation",
                },
                Part {
                    draw: Gallery::choice_page,
                    calls: "choose, chosen, or_type",
                },
                Part {
                    draw: Gallery::labelled_field_page,
                    calls: "field, field_label, field_hint, field_error, field_kind",
                },
                Part {
                    draw: Gallery::option_list_page,
                    calls: "option_list, chosen",
                },
            ],
            (Tab::Input, _) => &[Part {
                draw: Gallery::overlay_page,
                calls: "top_bar_overflow, row_overflow, rows_with_menu, modal",
            }],
            (Tab::States, 0) => &[
                Part {
                    draw: Gallery::nothing_page,
                    calls: "empty_state",
                },
                Part {
                    draw: |_, screen| screen.loading_page("Opening the shelf", Some((3, 8))),
                    calls: "loading_page",
                },
            ],
            (Tab::States, 1) => &[Part {
                draw: Gallery::offline_page,
                calls: "failure_state",
            }],
            (Tab::States, 2) => &[
                Part {
                    draw: Gallery::denied_page,
                    calls: "permission_denied_state",
                },
                Part {
                    draw: Gallery::offline_state_page,
                    calls: "offline_state",
                },
                Part {
                    draw: Gallery::faulted_page,
                    calls: "error_state",
                },
            ],
            (Tab::States, _) => &[Part {
                draw: Gallery::trouble_page,
                calls: "standard_state, buttons",
            }],
            (Tab::Panel, 0) => &[
                Part {
                    draw: Gallery::folio_page,
                    calls: "section_link, page_rail",
                },
                Part {
                    draw: Gallery::folio_tiles,
                    calls: "tile_grid, popover, rows",
                },
            ],
            (Tab::Panel, 1) => &[Part {
                draw: Gallery::ghosting_page,
                calls: "page_rail, tile_grid",
            }],
            (Tab::Panel, 2) => &[
                Part {
                    draw: Gallery::transfer_page,
                    calls: "transfer, transfer_failed, transfer_retry, cancellable",
                },
                Part {
                    draw: Gallery::unsized_transfer_page,
                    calls: "transfer",
                },
                Part {
                    draw: Gallery::steps_page,
                    calls: "steps",
                },
                Part {
                    draw: Gallery::code_page,
                    calls: "code",
                },
            ],
            (Tab::Panel, _) => &[Part {
                draw: Gallery::request_page,
                calls: "activity, cancellable",
            }],
        }
    }

    /// The page's parts, dealt out into panels that fit the device in hand.
    ///
    /// Greedy and measured: parts are added to a panel until the runtime's own
    /// diagnostics say something has been pushed off it, and then a new panel
    /// starts. This is what lets the same reference hold every control the
    /// toolkit draws on a six inch panel at 300% type without either thinning
    /// the reference out or drawing half of it through the navigation bar.
    fn panels(&self, metrics: DisplayMetrics, page: usize) -> Vec<Vec<Part>> {
        let parts = Self::parts(self.tab, page);
        // A standard state is a splash, and a splash centres itself in all
        // that is left. Two of them dealt onto one panel because they happen
        // to fit read as two half-pages, so each state has a panel of its own.
        if self.tab == Tab::States {
            return parts.iter().map(|part| vec![*part]).collect();
        }
        let mut panels: Vec<Vec<Part>> = Vec::new();
        let mut current: Vec<Part> = Vec::new();
        for part in parts {
            current.push(*part);
            // Measured against the largest the page turns can make the
            // position line, because "9 of 9" is wider than "1 of 1" and a
            // page that fits only while it is the only page is not fitting.
            if current.len() > 1
                && Self::overflows(self.frame(page, &current, parts.len()), metrics)
            {
                current.pop();
                panels.push(std::mem::take(&mut current));
                current.push(*part);
            }
        }
        if !current.is_empty() || panels.is_empty() {
            panels.push(current);
        }
        panels
    }

    /// Whether anything on this screen was pushed off the panel, or squeezed
    /// until it no longer fits what it says.
    ///
    /// A label counts as well as a rectangle: a deck of keys sized from what
    /// is left of a page does not overflow anything, it just shrinks until the
    /// words on the keys are unreadable, and the page turn is the fix for both.
    fn overflows(screen: ScreenBuilder, metrics: DisplayMetrics) -> bool {
        screen
            .build()
            .diagnostics(&metrics, &Chrome::measuring(false))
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

    /// One panel of the reference, whole: the bars, the strip, the parts that
    /// landed on this panel, and the page turns between panels.
    fn frame(&self, page: usize, parts: &[Part], total: usize) -> ScreenBuilder {
        self.frame_with(page, parts, total, true)
    }

    /// The same, with or without the line naming each sample's builder calls.
    /// A sample that takes a whole panel to itself at the largest text sizes
    /// has no room for its caption, and drawing it anyway pushes the sample
    /// off the panel.
    fn frame_with(
        &self,
        page: usize,
        parts: &[Part],
        total: usize,
        captions: bool,
    ) -> ScreenBuilder {
        let screen = ScreenBuilder::new("gallery")
            .top_bar_action("about-gallery", "About")
            .top_bar(match self.tab {
                Tab::Text => "Type and tone",
                Tab::Lists => "Lists, rows and tiles",
                Tab::Input => "Groups, fields and asking",
                Tab::States => "Nothing to show",
                Tab::Panel => "Folio",
            });

        // The sub-tab strip is drawn by the tab in the SDK rather than by a
        // row of buttons, so the selected page is a state the renderer knows
        // about and can draw as selected, rather than a mark someone wrote
        // into a label.
        let screen = screen.tabs(page, self.tab.pages().iter().copied());
        // Every state on this tab is a drawing of a failure rather than a
        // failure. Without the line, a reference application that says "the
        // catalogue came back malformed" reads as a reference application
        // that has just failed, and somebody files it. Said by the panel
        // rather than by each state, because two states that land on the same
        // panel would say it twice.
        let screen = if self.tab == Tab::States {
            screen.secondary("A drawing of this state. Nothing here has gone wrong.")
        } else {
            screen
        };
        let screen = parts.iter().fold(screen, |screen, part| {
            let screen = (part.draw)(self, screen);
            if captions {
                screen.secondary(part.caption())
            } else {
                screen
            }
        });
        let screen = match self.pressed {
            Some(caption) => screen.text(caption),
            None => screen,
        };
        let screen = if total > 1 {
            screen.page_turns("panel-back", "panel-next").page_position(
                u16::try_from(self.shown.min(total - 1) + 1).unwrap_or(1),
                u16::try_from(total).unwrap_or(1),
            )
        } else {
            screen
        };

        // The same five destinations, marked on four tabs and plain on the
        // first, because the two bars are the same bar and the only way to
        // judge whether the marks earn their height is to see both.
        if self.tab == Tab::Text {
            screen.nav_bar(
                self.tab.index(),
                Tab::ALL.map(|(_, name, label)| (name, label)),
            )
        } else {
            screen.nav_bar_marked(
                self.tab.index(),
                Tab::ALL.map(|(tab, name, label)| (name, label, tab.glyph())),
            )
        }
    }

    /// One step of the worked example, drawn whole.
    ///
    /// Every step keeps a way back out. A job that can only be finished is a
    /// job a reader is trapped in, and on a device whose only hardware button
    /// turns the light on, being trapped means holding the power key.
    fn step_screen(step: Step) -> kobo_sdk::Screen {
        let screen = ScreenBuilder::new("gallery").owns_back(true).top_bar(
            // The bar says where the reader is, which stops being "getting a
            // book" the moment they have one open.
            match step {
                Step::Reading => "Mrs Dalloway",
                _ => "Downloading a book",
            },
        );
        let screen = match step {
            Step::Chosen | Step::Asked => screen
                .section("Chosen")
                .rows_with_trailing([(
                    "flow-chosen",
                    "Mrs Dalloway",
                    "Virginia Woolf",
                    RowLead::from(Glyph::Book),
                    "1.1 MB",
                )])
                .secondary("Nothing has been downloaded yet.")
                // Pinned to the foot: the one thing this screen is for, on a
                // screen with no navigation bar to share the band with.
                .bottom_action_marked("flow-ask", "Download it", Glyph::Download)
                .compose(|screen| {
                    if step == Step::Asked {
                        screen.confirm(
                            "Download Mrs Dalloway?",
                            "1.1 MB over Wi-Fi. It lands on this device and stays there.",
                            ("flow-yes", "Download"),
                            ("flow-no", "Not now"),
                        )
                    } else {
                        screen
                    }
                }),
            Step::Arriving => screen
                .section("Arriving")
                .transfer("Mrs Dalloway", 640_000, Some(1_100_000))
                .cancellable("flow-cancel", "Stop")
                // Nothing is really downloading, and a progress bar that
                // never reaches the end would leave the last two steps of the
                // job unreachable. The same admission the transfer page
                // makes with its "Pretend it fails" button.
                .primary_button("flow-finish", "Let it finish"),
            Step::Arrived => screen
                .banner(BannerLevel::Info, "Mrs Dalloway is on this device.")
                .section("Ready")
                .rows_with_trailing([(
                    "flow-open",
                    "Mrs Dalloway",
                    "Virginia Woolf",
                    RowLead::from(Glyph::Book),
                    "1.1 MB",
                )])
                .action_bar([("flow-open", "Open it"), ("flow-remove", "Remove")]),
            Step::Reading => Self::reading_demonstration(screen),
        };
        screen.build()
    }

    /// Which sub-page of the tab showing is open, clamped to what that tab has.
    fn page(&self) -> usize {
        let pages = self.tab.pages().len();
        self.page[self.tab.index()].min(pages.saturating_sub(1))
    }

    fn show(&self, context: &mut Context) {
        // A raised keyboard is modal: it covers the panel, so nothing else is
        // drawn under it, including the tab bar.
        if self.search.is_open() {
            context.set_screen(
                ScreenBuilder::new("gallery")
                    .text_entry(&self.search, "Search the catalogue", "Search")
                    .build(),
            );
            return;
        }
        if self.entry.is_open() {
            context.set_screen(
                ScreenBuilder::new("gallery")
                    .text_entry(&self.entry, "Something else", "Use this")
                    .build(),
            );
            return;
        }

        // The worked example is a job rather than a page, so it takes the
        // whole panel: the tab bar underneath belongs to the reference, and
        // a reader part way through a download is not reading the reference.
        if let Some(step) = self.step {
            context.set_screen(Self::step_screen(step));
            return;
        }

        // A pushed screen replaces the panel the same way: it is a whole
        // screen with its own bar, not a panel drawn inside the last one.
        if self.detail {
            context.set_screen(Self::detail_page());
            return;
        }
        if let Some(page) = self.zones {
            context.set_screen(self.zones_page(page));
            return;
        }

        let page = self.page();
        let panels = self.panels(context.metrics(), page);
        let panel = self.shown.min(panels.len().saturating_sub(1));
        let parts = &panels[panel];
        let captions = !Self::overflows(self.frame(page, parts, panels.len()), context.metrics());
        context.set_screen(self.frame_with(page, parts, panels.len(), captions).build());
    }

    /// Every way the system sets words: the roles, the groupings and the
    /// facts, with no spacers, because the spacing is the component's job.
    fn type_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .heading("Heading")
            .text(
                "Body copy wraps at a measure chosen from the panel's physical width, \
                 not its pixel count.",
            )
            .secondary("Secondary, for the sentence under the sentence.")
    }

    /// A section, and the block of facts a section is usually there to head.
    fn facts_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("A section title")
            .text("A section is a title with the space around it already decided.")
            .section_with_value("With a value", "42")
            .facts([
                ("Author", "Virginia Woolf"),
                ("Language", "English"),
                ("Downloads", "12,455"),
                ("Format", "EPUB, plain text"),
            ])
    }

    /// The marks a document makes: heading levels, bylines, quoted roles, a
    /// table and text that carries links.
    fn marks_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let ink = TextPresentation {
            foreground: Some([32, 80, 152]),
            ..TextPresentation::default()
        };
        let screen = screen
            .coloured_heading_at_level(
                2,
                "A second-level heading",
                vec![RichTextSpan {
                    start: 2,
                    end: "A second-level".len(),
                    presentation: ink,
                }],
            )
            .heading_at_level(3, "and a third under it")
            .byline(0, "Set by the byline, which is who said this and when")
            .folding_byline(
                0,
                if self.replies_open {
                    "Three replies"
                } else {
                    "Three replies, folded away"
                },
                "fold-replies",
                !self.replies_open,
                3,
            );
        if self.replies_open {
            screen
                .coloured_quote(
                    1,
                    "The first reply.",
                    vec![RichTextSpan {
                        start: 4,
                        end: "The first".len(),
                        presentation: ink,
                    }],
                )
                .quote(1, "The second.")
                .quote(
                    1,
                    "And the third, which a tap on the byline folds away again.",
                )
        } else {
            screen
        }
    }

    /// A quotation with its own byline, and the table under it.
    fn quoted_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .quote_as(1, QuoteRole::Body, "A quoted body, one level in.")
            .quote_as(1, QuoteRole::Byline, "and who wrote it, smaller.")
            .spacer(Space::Small)
            .table(
                vec![
                    TableRow {
                        header: true,
                        cells: vec!["Size".into(), "Space it takes".into()],
                        spans: Vec::new(),
                    },
                    TableRow {
                        header: false,
                        cells: vec!["Tiny".into(), "2½ by 2½ ft".into()],
                        spans: Vec::new(),
                    },
                    TableRow {
                        header: false,
                        cells: vec!["Small".into(), "5 by 5 ft".into()],
                        spans: Vec::new(),
                    },
                ],
                // Empty rather than a pair of ratios: the weights are the
                // widths each column asks for in pixels, and a table given
                // "1, 1" is a table of two one pixel columns. Left empty,
                // every column asks for the width of its widest cell.
                Vec::new(),
            )
    }

    /// Text that carries a link, and the hold that marks a passage.
    fn linked_text_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .rich_text_linking(
                "Rich text can carry a link as well as emphasis.",
                vec![RichTextSpan {
                    start: 0,
                    end: 9,
                    presentation: TextPresentation {
                        emphasis: true,
                        ..TextPresentation::default()
                    },
                }],
                ParagraphPresentation::default(),
                [("link-rich", 27, 34)],
            )
            .selectable_rich_text_linking(
                "A paragraph the reader can hold to mark.",
                Vec::new(),
                ParagraphPresentation::default(),
                1,
                0,
                [("link-selectable", 2, 11)],
            )
            .rich_text(
                "Rich text carries its own emphasis.",
                vec![RichTextSpan {
                    start: 0,
                    end: 9,
                    presentation: TextPresentation {
                        strong: true,
                        ..TextPresentation::default()
                    },
                }],
                ParagraphPresentation::default(),
            )
            .text_linking(
                "Plain text can carry a link to somewhere else in the same document.",
                [("link-target", 31, 40)],
            )
            .text_with_web_links("Open https://example.org in Browse.")
            // A hold is not drawn; it is the gesture that opens the marking
            // list in the reader, and it is named here so the route can use it.
            .hold("hold-here")
    }

    /// The grids: what a keypad, a board, a deck of pads and the two puzzle
    /// boards are all made of.
    fn boards_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("A grid, and a grid that knows what is chosen")
            .grid(
                3,
                false,
                [("grid-a", "One"), ("grid-b", "Two"), ("grid-c", "Three")],
            )
            .grid_with_selection(
                3,
                false,
                [
                    ("grid-x", "Chosen", true),
                    ("grid-y", "Not", false),
                    ("grid-z", "Not", false),
                ],
            )
            .section("A board, and a board with a square in hand")
            .board(
                3,
                [
                    ("board-a", " ", Some(Glyph::Circle)),
                    ("board-b", " ", Some(Glyph::Close)),
                    ("board-c", " ", None),
                ],
            )
            .board_with_selection(
                3,
                [
                    ("board-d", " ", Some(Glyph::Circle), true),
                    ("board-e", " ", None, false),
                    ("board-f", " ", None, false),
                ],
            )
    }

    /// A deck of pads and a crossword.
    ///
    /// Their own panel because both are squares sized from what is left of
    /// the page: put them under the plain grids and the pad labels are drawn
    /// wider than the keys they name.
    fn pads_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.section("A deck of pads").pads([
            ("pad-one", "Todo", Some(Glyph::Check)),
            ("pad-two", "Shelf", Some(Glyph::Book)),
            ("pad-three", "", None),
        ])
    }

    /// A crossword, which is the other grid that carries letters.
    fn crossword_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.section("A crossword").crossword_board(
            3,
            [
                ("cw-a", 'C', Some(1), false),
                ("cw-b", 'A', None, true),
                ("cw-c", 'T', None, false),
            ],
        )
    }

    /// The boards that mark their squares: a word game's guess in its three
    /// tones, and a board whose squares carry printed numbers.
    ///
    /// Both need the release that draws tones, so an application using
    /// either names that release as its minimum.
    fn marked_boards_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("A word game's guess, in its three tones")
            .board_with_tones(
                3,
                [
                    ("tone-a", "C", kobo_sdk::CellTone::Solid),
                    ("tone-b", "A", kobo_sdk::CellTone::Shaded),
                    ("tone-c", "T", kobo_sdk::CellTone::Faded),
                ],
            )
            .section("A board with numbered squares")
            .numbered_board(
                3,
                [
                    (
                        "numbered-a",
                        " ",
                        Some(Glyph::BlackDisc),
                        1,
                        kobo_sdk::CellTone::Plain,
                        false,
                    ),
                    ("numbered-b", " ", None, 2, kobo_sdk::CellTone::Plain, true),
                    (
                        "numbered-c",
                        " ",
                        Some(Glyph::WhiteDisc),
                        3,
                        kobo_sdk::CellTone::Plain,
                        false,
                    ),
                ],
            )
    }

    /// The grids that carry their own meaning: a pencilled square and a
    /// terminal.
    fn pencil_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        let pencil = kobo_sdk::PencilBoard {
            columns: 3,
            rows: 2,
            cell_tenth_mm: 120,
            marks: vec![
                kobo_sdk::PencilMark {
                    column: 0,
                    row: 0,
                    kind: kobo_sdk::PencilMarkKind::Digit {
                        value: 7,
                        given: true,
                    },
                    action: None,
                    selected: false,
                    peer: false,
                },
                kobo_sdk::PencilMark {
                    column: 1,
                    row: 0,
                    kind: kobo_sdk::PencilMarkKind::Digit {
                        value: 4,
                        given: false,
                    },
                    // A square in hand has to be a square somebody chose, so
                    // a selected mark with no action of its own is rejected
                    // before it reaches the panel.
                    action: Some(action_id("pencil-four")),
                    selected: true,
                    peer: false,
                },
                kobo_sdk::PencilMark {
                    column: 2,
                    row: 0,
                    kind: kobo_sdk::PencilMarkKind::Block,
                    action: None,
                    selected: false,
                    peer: false,
                },
                kobo_sdk::PencilMark {
                    column: 0,
                    row: 1,
                    kind: kobo_sdk::PencilMarkKind::Clue(3),
                    action: None,
                    selected: false,
                    peer: false,
                },
                kobo_sdk::PencilMark {
                    column: 1,
                    row: 1,
                    kind: kobo_sdk::PencilMarkKind::Dot,
                    action: None,
                    selected: false,
                    peer: false,
                },
                kobo_sdk::PencilMark {
                    column: 2,
                    row: 1,
                    kind: kobo_sdk::PencilMarkKind::Island(2),
                    action: Some(action_id("pencil-island")),
                    selected: false,
                    peer: false,
                },
            ],
            edges: Vec::new(),
        };
        screen
            .section("Pencil marks, and a terminal")
            .pencil_board(pencil)
            .terminal(
                ["$ kobo doctor", "profile: clara-bw", "battery: 72%"],
                Some(kobo_sdk::Caret { row: 2, column: 12 }),
            )
    }

    /// Every way the toolkit offers a verb, including the ones that say no.
    fn buttons_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("Primary action and alternatives")
            .action_pair(("button-skip", "Skip"), ("button-primary", "Download"))
            // The same verb, refused: a control that cannot act says so by
            // being drawn as unavailable rather than by doing nothing.
            .primary_button_with_state("button-primary-off", "Download", ControlState::Disabled)
            .choices([("button-one", "Keep"), ("button-two", "Discard")])
            .outlined_button("button-second", "Keep both")
            .disabled_button("button-off", "Nothing to save")
    }

    /// A stepper, and the bar that pins two verbs to the foot of a panel.
    fn stepper_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("A stepper, which is one number and two ends")
            .stepper(
                format!("Brightness {}", self.size),
                "step-less",
                Glyph::Minus,
                "step-more",
                Glyph::Plus,
            )
            .stepper_ends(self.size > 0, self.size < 2)
            .stepper_track(u8::try_from(self.size * 50).unwrap_or(100))
            .section("One value of a few, all in view")
            // The same value the stepper steps, named outright. Not the
            // filter chips' value: sharing it made Large select Downloaded on
            // another page.
            .segmented(
                self.size,
                [
                    ("size-0", "Small"),
                    ("size-1", "Medium"),
                    ("size-2", "Large"),
                ],
            )
            .picker(
                "button-sort",
                "Sort",
                self.floating == Some(Floating::Sort),
                self.sort,
                SORTS,
            )
            .section("Settings that are on or off")
            .toggles([(
                "toggle-sleep",
                "Keep awake",
                "",
                Glyph::Light,
                self.keep_awake,
            )])
    }

    /// Settings drawn by the runtime as switches, one of which cannot change
    /// right now.
    fn toggle_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("Settings drawn as switches")
            .toggle(
                "toggle-night",
                "Night light",
                "Warms the light after sunset.",
                self.night_light,
            )
            .toggle_with_state(
                "toggle-sync",
                "Sync reading positions",
                "Needs Wi-Fi.",
                false,
                ControlState::Disabled,
            )
    }

    /// Nesting, and the two rules that separate things.
    fn quotes_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .paged_list(
                2,
                [
                    "A numbered list, drawn by the toolkit",
                    "so that the numbers line up",
                    "however long the lines are",
                ],
            )
            .section("Quoting")
            .quote(1, "A reply, set in from what it answers.")
            .quote(2, "A reply to the reply, one level further in.")
            .quote(9, "Past the cap the indent stops moving.")
            .command("kobo frame push ~/Pictures --fit pad")
            .divider()
            .secondary("A divider above, and the page position below the tab bar.")
            .page_position(2, 3)
    }

    /// Tone: the greys the panel resolves, the banners, and the two ways of
    /// showing that something is happening without saying how far along.
    /// A splash: a mark, a line and a sentence, centred in what is left.
    fn splash_demonstration(screen: ScreenBuilder) -> ScreenBuilder {
        screen.splash(
            Some(Glyph::News),
            "A splash",
            "A mark, a title and a sentence, centred in whatever is left of the panel.",
        )
    }

    /// A page of a book, with the two gestures a reader has: the middle column
    /// for the controls, and a hold for marking. Neither draws anything; both
    /// are named here because a gesture nobody is told about is a gesture
    /// nobody has.
    fn reading_demonstration(screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .heading("Mrs Dalloway")
            .text(
                "Mrs Dalloway said she would buy the flowers herself. For Lucy had \
                 her work cut out for her.",
            )
            .reading_menu("reading-controls")
            .page_position(1, 214)
            .bottom_action("reading-close", "Close the book")
    }

    /// The two levels that report how something went, and the one action a
    /// banner may carry.
    fn acting_banners_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .banner(BannerLevel::Success, "Saved. The note is on the reader.")
            .banner(
                BannerLevel::Error,
                "The catalogue did not answer. What you had is still here.",
            )
            .banner_action("banner-retry", "Check again")
    }

    /// The two banners, which are the loudest thing the toolkit will draw.
    fn banners_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .banner(BannerLevel::Info, "An informational banner.")
            .banner(
                BannerLevel::Attention,
                "An attention banner, for something worth seeing to before it \
                 goes wrong.",
            )
    }

    fn tone_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen
            .secondary(
                "Sixteen bands of grey, drawn as a picture. The panel resolves all of \
                 them; what it does not resolve is five of them used as five meanings \
                 on one screen, which is what the tone budget counts.",
            )
            .section("Sixteen greys, one flat band each");
        match self.card {
            Some(card) => screen.picture(card, 40),
            None => screen.skeleton(2),
        }
    }

    /// The two ways of saying that something is happening: one that knows how
    /// far along it is, and one that does not.
    fn waiting_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section_with_value("Determinate", "65%")
            .progress(65)
            .section("Not yet known")
            .skeleton(2)
    }

    /// A picture beside its metadata, and two columns that stay lined up.
    ///
    /// `hero` is not a node: it is a band with a picture in one slot and a
    /// stack of facts in the other, which is why it stacks by itself when the
    /// panel is too narrow to keep both readable.
    fn groups_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .hero(
                self.swatch,
                28,
                "Mrs Dalloway",
                Some("Virginia Woolf".to_owned()),
                [("Language", "English"), ("Downloads", "12,455")],
            )
            .section("Two columns, aligned")
            .band(
                BandAlign::Middle,
                [
                    (
                        SlotWidth::Fill,
                        Box::new(|screen: ScreenBuilder| screen.text("Fill takes what is left."))
                            as Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>,
                    ),
                    (
                        SlotWidth::Natural,
                        Box::new(|screen: ScreenBuilder| screen.secondary("Natural")),
                    ),
                ],
            )
    }

    /// A section that owns the rows under it, and says how many there are.
    fn section_rows_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            // Two rows, not three. A third fitted the panel this test used to
            // measure against and was drawn through the navigation bar on the
            // device, and the count in the section header has to be the count
            // of what is under it.
            .section_rows(
                "A section with its own rows",
                Some("2 items".to_owned()),
                [
                    (
                        "grp-one",
                        "First",
                        "with a subtitle",
                        RowLead::from(Glyph::Book),
                    ),
                    (
                        "grp-two",
                        "Second",
                        "and another",
                        RowLead::from(Glyph::Note),
                    ),
                ],
            )
    }

    /// Folio's visual acceptance surface: display hierarchy, feature cards,
    /// a section destination, page rail and the selected navigation notch.
    fn folio_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen
            .heading("COBALT")
            .secondary("Tuesday, September 1 · Folio")
            .divider()
            .section("Featured")
            .section_link("folio-details", "Reader details");
        // Raised from the link, the menu hangs from the link. The card it
        // belongs to is often on the next panel, where a menu raised from
        // here was drawn out of sight.
        let screen = if self.floating == Some(Floating::FolioMenu { from_link: true }) {
            screen.popover("folio-details", Self::folio_menu)
        } else {
            screen
        };
        screen
            .inline_action("folio-button", "Content-width action")
            // A heading that opens what it names, and a book's chapters as
            // columns with the ones read drawn dark.
            .quiet_button("folio-quiet", "All shelves")
            .chart(vec![40, 75, 55, 90, 30, 65], 2)
            .page_rail(0, 3)
    }

    /// The shelf of cards, and the menu one of them carries.
    ///
    /// The menu is drawn with the shelf rather than beside it: a popover is
    /// anchored to the control that raised it, and a popover whose anchor is
    /// on the panel before this one has nothing to point at.
    fn folio_tiles(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen.tile_grid(
            TileShape::Card,
            [
                (
                    "grp-one",
                    "Reader",
                    Glyph::Reader,
                    (|tile: Tile| {
                        tile.with_caption("Left open")
                            .with_value("Now")
                            .with_menu(action_id("folio-card-menu"))
                    }) as fn(Tile) -> Tile,
                ),
                (
                    "folio-store",
                    "App Store",
                    Glyph::Download,
                    (|tile: Tile| tile.with_caption("Updates").with_value("3")) as fn(Tile) -> Tile,
                ),
                (
                    "folio-settings",
                    "Settings",
                    Glyph::Settings,
                    (|tile: Tile| tile.with_caption("Wi-Fi · Bluetooth")) as fn(Tile) -> Tile,
                ),
                (
                    "folio-terminal",
                    "Terminal",
                    Glyph::Terminal,
                    (|tile: Tile| tile.with_caption("Local shell")) as fn(Tile) -> Tile,
                ),
            ],
        );
        if self.floating == Some(Floating::FolioMenu { from_link: false }) {
            screen.popover("grp-one", Self::folio_menu)
        } else {
            screen
        }
    }

    /// What the Reader card's menu offers, wherever it hangs from.
    fn folio_menu(menu: ScreenBuilder) -> ScreenBuilder {
        menu.rows([
            (
                "grp-one",
                "Open Reader",
                "Return to the selected item",
                Glyph::Reader,
            ),
            (
                "folio-close-menu",
                "Keep reading",
                "Dismiss this menu",
                Glyph::Check,
            ),
        ])
    }

    /// Alternating state marks make retained-image residue visible during a
    /// physical-device acceptance pass without any animation or timer.
    fn ghosting_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .heading("Ghosting")
            .secondary("Turn between Folio and this page on a physical panel.")
            .page_rail(1, 3)
            .tile_grid(
                TileShape::Card,
                [
                    (
                        "ghost-a",
                        "Ink state",
                        Glyph::App,
                        (|tile: Tile| {
                            tile.with_caption("Alternating state")
                                .with_state(TileState::Busy)
                        }) as fn(Tile) -> Tile,
                    ),
                    (
                        "ghost-b",
                        "Paper state",
                        Glyph::App,
                        (|tile: Tile| tile.with_caption("Quiet reference")) as fn(Tile) -> Tile,
                    ),
                ],
            )
    }

    /// A pushed screen: its own back arrow, and verbs where the navigation was.
    ///
    /// The panel has one bottom band. A screen that navigates cannot also act,
    /// which is not a limitation so much as the shape of the hardware, and it
    /// is why an action bar only ever appears on a screen you arrived at.
    /// The pushed screen, which keeps the plain bar: a screen reached from one
    /// place has one way back and nothing to mark.
    fn detail_page() -> Screen {
        ScreenBuilder::new("gallery")
            .top_bar("First")
            .owns_back(true)
            .heading("First")
            .text(
                "Tapping a row in a section pushes a screen. This one owns its \
                 back arrow, so the runtime hands the press to the application \
                 rather than closing the app.",
            )
            .facts([("Kind", "Row"), ("Section", "A section with its own rows")])
            // Marked, and deliberately only half marked: a bar where one verb
            // has a picture everyone knows and the other does not is the case
            // that has to keep lining up.
            .action_bar_marked([
                ("grp-save", "Save", Some(Glyph::Bookmark)),
                ("grp-share", "Share", None),
            ])
            .build()
    }

    /// Text entry, filters, and the two-button question.
    fn input_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let typed = self.query.clone();
        let screen =
            screen
                .section("A field")
                .field("field-open", typed.clone(), "Search the catalogue");
        let screen = if typed.is_empty() {
            screen
        } else {
            screen.field_clear("field-clear")
        };
        screen
            .section("Filters")
            .chips(
                ["Everything", "Unread", "Downloaded"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| (format!("chip-{index}"), label, index == self.chip)),
            )
            .section("Controls that have a picture everybody knows")
            .controls(
                4,
                [
                    ("control-back", "Back 30 sec", Glyph::Rewind30),
                    ("control-play", "Play", Glyph::Play),
                    ("control-forward", "Forward 30 sec", Glyph::Forward30),
                    ("control-bookmark", "Bookmark", Glyph::Bookmark),
                ],
            )
            // A control whose state is the point of it is drawn filled when on.
            .control_on("control-bookmark", self.bookmarked)
            .button_with_state("open-confirm", "Delete this shelf", ControlState::Enabled)
            .compose(|screen| {
                // A confirmation is an overlay, so it is drawn only while it
                // is being asked. Built unconditionally it is a modal on the
                // panel from the moment the page opens, with a scrim over
                // everything else -- which is how this page spent an
                // afternoon appearing to have a dead tab bar.
                if self.floating == Some(Floating::Confirm) {
                    screen.confirm_loss(
                        "Delete this shelf?",
                        "The books stay on the device. Only the shelf goes.",
                        ("confirm-yes", "Delete shelf"),
                        ("confirm-no", "Keep it"),
                    )
                } else {
                    screen
                }
            })
    }

    /// Rows: the trailing value, the picture lead, and the checklist.
    fn rows_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let cover = |glyph| match self.swatch {
            Some(picture) => RowLead::Picture(picture, glyph),
            None => RowLead::Icon(glyph),
        };
        screen
            .section_with_value("Rows with a trailing value", "3")
            .rows_with_trailing([
                (
                    "row-one",
                    "Mrs Dalloway",
                    "Virginia Woolf",
                    cover(Glyph::Book),
                    "12,455",
                ),
                (
                    "row-two",
                    "Ulysses",
                    "James Joyce",
                    cover(Glyph::Book),
                    "8,102",
                ),
                (
                    "row-three",
                    "The Waves",
                    "Virginia Woolf",
                    RowLead::from(Glyph::Book),
                    "3,914",
                ),
            ])
    }

    /// What the toolkit does with a label longer than the panel is wide.
    ///
    /// Every one of these is a real label somebody will eventually write: a
    /// book with a subtitle, a feed named after a sentence, a filter someone
    /// translated into German. A row cuts its title and keeps its trailing
    /// value; a tile wraps under its picture; a chip keeps its whole word.
    /// None of them is allowed to push anything off the panel, which is what
    /// the sweep across every panel and text size actually checks.
    fn long_labels_page(gallery: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("Labels longer than the panel")
            .rows_with_trailing([(
                "long-row",
                "Mrs Dalloway, and the Hours that were cut from it before publication",
                "Virginia Woolf, with an introduction by somebody else entirely",
                RowLead::from(Glyph::Book),
                "1,204",
            )])
            .chips([(
                "long-chip".to_owned(),
                "Everything downloaded and not yet read",
                gallery.long_chip,
            )])
    }

    /// Rows that can be ticked, a group row that is partly ticked, and the
    /// bar that acts on what is ticked.
    fn selection_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let ticked = self.species.iter().filter(|ticked| **ticked).count();
        let group = match ticked {
            0 => RowState::Unchecked,
            count if count == SPECIES.len() => RowState::Checked,
            _ => RowState::Mixed,
        };
        let rows = std::iter::once(("species-all", "Garden birds", "", Glyph::Folder, group))
            .chain(
                SPECIES
                    .iter()
                    .zip(self.species)
                    .map(|((name, label), ticked)| {
                        (
                            *name,
                            *label,
                            "",
                            Glyph::Book,
                            if ticked {
                                RowState::Checked
                            } else {
                                RowState::Unchecked
                            },
                        )
                    }),
            );
        screen
            .section("Rows that can be ticked")
            .checked_rows(rows)
            .selection_bar(
                u32::try_from(ticked).unwrap_or(0),
                [("species-clear", "Clear"), ("species-delete", "Delete")],
            )
    }

    /// A row with a button of its own and a count, and a row that opens
    /// what it names with a mark for the rest, which are Store rows.
    fn row_extras_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("Rows with a button, a count and a mark")
            .rows([
                (
                    "store-birds",
                    "Field guide to birds",
                    "Version 1.4",
                    Glyph::Book,
                ),
                (
                    "store-moths",
                    "Moths",
                    "Installed · example.org",
                    Glyph::Book,
                ),
            ])
            .row_button("store-birds", "store-birds-update", "Update")
            .row_badge("store-birds", 3)
            .row_menu("store-moths", "store-moths-page")
            .row_source("store-moths", "https://example.org/", "example.org")
    }

    /// A checklist, which is a row whose value is whether it is done.
    fn checklist_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.section("A checklist").checklist([
            ("tick-0", "Downloaded", "on this device", self.ticked[0]),
            ("tick-1", "Read", "finished last month", self.ticked[1]),
        ])
    }

    /// The tiles that carry a mark of their own, which opens a menu about the
    /// tile rather than following the tile.
    fn marked_tiles(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("Tiles that carry a mark of their own")
            .contextual_tiles(
                TileShape::Square,
                [
                    ("ctx-one", "Shelf", Glyph::Book, "ctx-one-menu"),
                    ("ctx-two", "Feeds", Glyph::Rss, "ctx-two-menu"),
                ],
            )
            .section("The shelf of applications, as the launcher draws it")
            .apps([
                kobo_sdk::AppMetadata::new(
                    "todo",
                    "Todo",
                    "What is left to do",
                    kobo_sdk::AppIcon::Glyph(Glyph::Check),
                ),
                kobo_sdk::AppMetadata::new(
                    "rss",
                    "Feeds",
                    "Articles, read offline",
                    kobo_sdk::AppIcon::Glyph(Glyph::Rss),
                ),
            ])
    }

    /// Tiles: every state a tile can be in, and what a badge does to one.
    fn tiles_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let swatch = self.swatch;
        screen.section("Tiles carry their own state").tile_grid(
            TileShape::Square,
            [
                (
                    "tile-normal",
                    "Normal",
                    Glyph::Book,
                    Box::new(|tile: Tile| tile.with_subtitle("nothing pending"))
                        as Box<dyn FnOnce(Tile) -> Tile>,
                ),
                (
                    "tile-badge",
                    "Unread",
                    Glyph::News,
                    Box::new(|tile: Tile| tile.with_badge("12").with_subtitle("since Tuesday")),
                ),
                (
                    "tile-busy",
                    "Syncing",
                    Glyph::Wifi,
                    Box::new(|tile: Tile| tile.with_state(TileState::Busy)),
                ),
                (
                    "tile-off",
                    "No radio",
                    Glyph::Power,
                    Box::new(|tile: Tile| {
                        tile.with_state(TileState::Unavailable)
                            .with_subtitle("turn wifi on")
                    }),
                ),
                (
                    "tile-held",
                    "Paused",
                    Glyph::Clock,
                    Box::new(|tile: Tile| tile.with_state(TileState::Held)),
                ),
                (
                    "tile-art",
                    "With artwork",
                    Glyph::Book,
                    Box::new(move |tile: Tile| match swatch {
                        Some(picture) => tile.with_picture(picture),
                        None => tile,
                    }),
                ),
            ],
        )
    }

    /// Portrait tiles, which is what a shelf of covers is.
    ///
    /// Its own page because a portrait tile is nearly five hundred pixels
    /// tall: put it under the square grid and the last row of covers falls off
    /// the bottom of the panel, which is exactly what the conformance test
    /// caught the first time this page was written.
    /// The covers, which used to have a page of their own. Two tiles are not
    /// a page; they are the end of the page about tiles.
    /// A picture measured against the panel rather than the text column.
    ///
    /// Its own page because that is the shape it is for: a screen whose whole
    /// content is one image, where the margins that keep prose off the bezel
    /// only crop the art. Paired with a hidden top bar, the picture has the
    /// panel to itself.
    fn bleed_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen.secondary(
            "Measured against the panel, so it reaches both bezels. A picture \
             that follows something still stays under it: the top edge is only \
             taken when there is nothing above to cover.",
        );
        match self.swatch {
            Some(swatch) => screen.full_bleed_picture(swatch, 60),
            None => screen.skeleton(2),
        }
    }

    fn covers_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = match self.swatch {
            // The same picture, framed by the tile beside it and unframed
            // below: a plate in a book has no border, and a cover does.
            Some(swatch) => screen
                .section("The same picture, with no frame around it")
                .unframed_picture(swatch, 30),
            None => screen,
        };
        screen
            .section("Artwork, and artwork still arriving")
            .picture_tiles(
                TileShape::Portrait,
                [
                    ("picture-one", "With artwork", Glyph::Book, self.swatch),
                    ("picture-two", "Still arriving", Glyph::Book, None),
                ],
            )
    }

    /// How many icons fit on one panel without the last row falling off it.
    ///
    /// Two rows of three. Three rows fits to within a few pixels on this panel
    /// and does not on a smaller one, and a sheet that silently drops its last
    /// row is the failure this whole page exists to catch.
    const ICONS_PER_PAGE: usize = 6;

    /// Every icon the system draws, so an icon nobody has looked at cannot
    /// ship.
    ///
    /// Paged with real page turns rather than one long grid: a grid does not
    /// scroll, so twenty-nine icons in one `tiles()` call is twenty-three
    /// icons drawn past the bottom of the panel.
    fn icons_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let all = icons();
        let pages = all.len().div_ceil(Self::ICONS_PER_PAGE);
        let page = self.icon_page.min(pages.saturating_sub(1));
        screen
            .secondary("Every icon the system draws, six to a page.")
            .tiles(
                all.into_iter()
                    .skip(page * Self::ICONS_PER_PAGE)
                    .take(Self::ICONS_PER_PAGE),
            )
            .page_turns("icons-back", "icons-next")
            .page_position(
                u16::try_from(page + 1).unwrap_or(u16::MAX),
                u16::try_from(pages).unwrap_or(u16::MAX),
            )
    }

    /// The same question the overlay asks, drawn in the page instead.
    fn asking_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.confirmation(
            "Asked in the page",
            "The same question, drawn inline rather than over the panel.",
            kobo_sdk::DialogAction::new("inline-yes", "Delete"),
            kobo_sdk::DialogAction::new("inline-no", "Keep"),
        )
    }

    /// A field that names itself, says how to fill it in, and says why what
    /// was in it was refused. It holds a secret, so it is drawn as dots.
    fn labelled_field_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen
            .field("token-field", "fake-token-sample", "Paste your token")
            .field_label("Lichess token")
            .field_hint("24 characters, from lichess.org/account/oauth/token")
            .field_kind(FieldKind::Secret);
        if self.refused {
            screen
                .field_error("Lichess refused this token. Make a new one and paste it here.")
                .button("token-accept", "Pretend it was accepted")
        } else {
            screen.button("token-refuse", "Pretend it was refused")
        }
    }

    /// A short option list that fits one page, and the way into a long one.
    fn option_list_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .option_list(
                "Update channel",
                0,
                "channel-previous",
                "channel-next",
                CHANNELS,
            )
            .chosen(self.channel)
            .button(
                "open-zones",
                format!("Time zone: {}", ZONES[self.zone.min(ZONES.len() - 1)].0),
            )
    }

    /// The long list, on a screen of its own: a page of zones at a time.
    fn zones_page(&self, page: u16) -> Screen {
        ScreenBuilder::new("gallery")
            .top_bar("Time zone")
            .owns_back(true)
            .option_list(
                "Choose the zone this reader keeps",
                page,
                "zones-previous",
                "zones-next",
                ZONES
                    .iter()
                    .enumerate()
                    .map(|(index, (zone, offset))| (format!("zone-{index}"), *zone, *offset)),
            )
            .chosen(self.zone)
            .build()
    }

    fn choice_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section_with_value(
                "Filing",
                self.answer
                    .clone()
                    .unwrap_or_else(|| "not chosen".to_owned()),
            )
            .choose("How should this note be filed?", FILINGS)
            // State rather than a mark in a label: the renderer draws it
            // from the icon atlas, so it exists whatever the face contains.
            .chosen(
                FILINGS
                    .iter()
                    .position(|(_, label)| Some(*label) == self.answer.as_deref())
                    .unwrap_or(usize::MAX),
            )
            .or_type("file-other", "Something else...")
    }

    /// The two things that float above a screen, and the three dots that open
    /// one of them.
    ///
    /// The dismissal is not written here. A popover raised over a scrim is
    /// dismissed by the runtime, which turns a tap anywhere off it into
    /// `ActionId::BACK`; an app that had to notice that tap itself would be an
    /// app that sometimes forgot.
    fn overlay_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen = screen
            .top_bar_glyph("bar-search", "Search", Glyph::Search)
            .top_bar_overflow(
                "bar-more",
                self.floating == Some(Floating::Menu),
                [("menu-rename", "Rename"), ("menu-delete", "Delete")],
            )
            .secondary(
                "The three dots in the bar open a menu. Tapping anywhere else closes it, \
                 and the app is not told about that tap.",
            )
            .row_overflow(
                "menu-one-more",
                self.floating == Some(Floating::RowMenu(0)),
                [
                    ("row-menu-rename", "Rename", Glyph::Note),
                    ("row-menu-forget", "Delete", Glyph::Trash),
                ],
            )
            .rows_with_menu([(
                "menu-one",
                "Ars Technica",
                "a row with a menu of its own",
                RowLead::from(Glyph::Rss),
                "menu-one-more",
            )])
            .outlined_button_with_state("open-sheet", "Open a modal", ControlState::Enabled);
        if self.floating == Some(Floating::Sheet) {
            screen.dialog("Details", "sheet-close", |sheet| {
                sheet
                    .facts([("Format", "EPUB"), ("Size", "1.1 MB")])
                    .button("sheet-close", "Close")
            })
        } else {
            screen
        }
    }

    /// A download, in all four of the states a download is ever in.
    fn transfer_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        let screen =
            screen
                .section("A download")
                .transfer("Mrs Dalloway", self.received, Some(2_400_000));
        if self.stalled {
            screen
                .transfer_failed("The connection dropped.", true)
                .transfer_retry("xfer-retry", "Resume")
        } else {
            screen
                .cancellable("xfer-cancel", "Cancel")
                .button("xfer-fail", "Pretend it fails")
        }
    }

    /// Where a reader is in a short sequence.
    fn steps_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("A step indicator")
            .steps(1, 3, ["Account", "Sign in", "Done"])
    }

    /// An address for a phone to read off the panel.
    fn code_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.section("A code for a phone").code(
            "https://github.com/BandarLabs/Cobalt",
            "Scan this with a phone to open Cobalt's source.",
        )
    }

    /// The same control, for work whose size the server never sent.
    fn unsized_transfer_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .section("Size not sent by the server")
            .transfer("The Waves", 412_000, None)
    }

    /// Work with no byte count, which is the other half of what a transfer is.
    ///
    /// Its own page rather than the foot of the transfer page: with both on
    /// one panel the last button was drawn through the navigation bar on the
    /// device, and a conformance screen that overflows teaches the overflow.
    fn request_page(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if !self.loading && self.outcome.is_none() {
            // Nothing has been asked for yet, which is a splash rather than a
            // section with an empty line under it.
            return Self::splash_demonstration(screen)
                .compact_primary("start-fetch", "Start a request");
        }
        let screen = screen.section("Work with no bytes at all");
        if self.loading {
            screen
                .activity("Fetching the catalogue", None)
                .cancellable("cancel-fetch", "Cancel")
        } else {
            screen
                .secondary(self.outcome.as_deref().unwrap_or("Idle."))
                .compact_primary("start-fetch", "Start a request")
        }
    }

    /// The four ways a screen has nothing to show, each of which says
    /// something different about whose problem it is.
    fn nothing_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            .empty_state("No books on this shelf. Anything you download lands here.")
            .button("state-browse", "Browse the catalogue")
    }

    /// The same, for a shelf that is only empty because the radio is off.
    ///
    /// Built through `failure_state` rather than by hand, because being
    /// offline is the one failure the reader can fix without leaving the
    /// device and the SDK adds the route to the Wi-Fi screen itself.
    fn offline_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.failure_state(
            kobo_sdk::Failure::of(kobo_sdk::TaskError::Offline),
            "state-retry",
        )
    }

    /// A state nobody can recover from by tapping, so nothing is chained on.
    fn denied_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.permission_denied_state("This app cannot read the library folder.")
    }

    /// The same denial, said the second of the three ways the SDK offers.
    ///
    /// Each of these is a splash that takes the whole panel, which is why the
    /// three of them are three panels rather than one crowded page.
    fn offline_state_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.offline_state("Nothing to show until the radio is on.")
    }

    /// And the third way, for the failure that is somebody's fault.
    fn faulted_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen.error_state("And the one that is somebody's fault.")
    }

    /// The two states that are somebody's fault, as opposed to merely empty.
    ///
    /// On their own page because each carries an attention banner, and a panel
    /// with four inverted bars on it teaches readers to ignore all of them.
    fn trouble_page(_: &Self, screen: ScreenBuilder) -> ScreenBuilder {
        screen
            // The same four states the SDK names, drawn through the one call
            // that takes the state as an argument rather than four of its own.
            .standard_state(
                kobo_sdk::StandardState::Error,
                "The catalogue came back malformed. Nothing was changed.",
            )
            // Side by side rather than Report it in the bottom band: this
            // frame's bottom band is the navigation bar, and a screen has one
            // band, so a bottom action here was never drawn. The worked
            // download shows a bottom action on a screen of its own.
            .buttons([("state-retry", "Try again"), ("state-report", "Report it")])
    }

    /// Raises and lowers the two things that float above a screen.
    ///
    /// Returns whether it took the tap.
    fn overlays(&mut self, context: &mut Context, action: ActionId) -> bool {
        let floating = if action == action_id("bar-more") {
            Some(Floating::Menu)
        } else if action == action_id("folio-details") {
            Some(Floating::FolioMenu { from_link: true })
        } else if action == action_id("folio-card-menu") {
            Some(Floating::FolioMenu { from_link: false })
        } else if action == action_id("menu-one-more") {
            Some(Floating::RowMenu(0))
        } else if action == action_id("open-sheet") {
            Some(Floating::Sheet)
        } else if action == action_id("open-confirm") {
            Some(Floating::Confirm)
        } else if action == action_id("button-sort") {
            // The chip is the menu's handle both ways: a second tap on it puts
            // the menu away, as a tap anywhere else already does.
            (self.floating != Some(Floating::Sort)).then_some(Floating::Sort)
        } else if action == action_id("sheet-close")
            || action == action_id("menu-rename")
            || action == action_id("menu-delete")
            || action == action_id("confirm-yes")
            || action == action_id("confirm-no")
            || action == action_id("row-menu-rename")
            || action == action_id("row-menu-forget")
            || action == action_id("folio-close-menu")
        {
            None
        } else {
            return false;
        };
        self.floating = floating;
        self.show(context);
        true
    }

    /// The filter chips and the segments, the stepper, the sort menu's
    /// choices and the keep-awake switch, which each change a value the page
    /// then draws.
    ///
    /// Returns whether it took the tap.
    fn settings(&mut self, context: &mut Context, action: ActionId) -> bool {
        if let Some(index) = (0..3).find(|index| action == action_id(&format!("chip-{index}"))) {
            self.chip = index;
        } else if let Some(index) =
            (0..3).find(|index| action == action_id(&format!("size-{index}")))
        {
            // A segment names its value outright, as a chip does.
            self.size = index;
        } else if action == action_id("step-less") {
            // The ends stop at the ends, which the stepper draws as
            // unavailable rather than as a tap that quietly does nothing.
            self.size = self.size.saturating_sub(1);
        } else if action == action_id("step-more") {
            self.size = (self.size + 1).min(2);
        } else if action == action_id("long-chip") {
            self.long_chip = !self.long_chip;
        } else if action == action_id("control-bookmark") {
            self.bookmarked = !self.bookmarked;
        } else if action == action_id("fold-replies") {
            self.replies_open = !self.replies_open;
        } else if action == action_id("toggle-sleep") {
            self.keep_awake = !self.keep_awake;
        } else if action == action_id("toggle-night") {
            // Applied the moment it is tapped, as a phone applies a setting.
            self.night_light = !self.night_light;
        } else if let Some(index) = SPECIES
            .iter()
            .position(|(name, _)| action == action_id(name))
        {
            self.species[index] = !self.species[index];
        } else if action == action_id("species-all") {
            // A group that is not wholly ticked ticks everything in it, the
            // way a mixed box does everywhere else.
            let all = !self.species.iter().all(|ticked| *ticked);
            self.species = [all; SPECIES.len()];
        } else if action == action_id("species-clear") {
            self.species = [false; SPECIES.len()];
        } else if let Some(index) = CHANNELS
            .iter()
            .position(|(name, _, _)| action == action_id(name))
        {
            self.channel = index;
        } else if action == action_id("token-refuse") || action == action_id("token-accept") {
            self.refused = action == action_id("token-refuse");
        } else if let Some(index) = SORTS.iter().position(|(name, _)| action == action_id(name)) {
            // Choosing an order is the whole of what the menu is for, so the
            // choice closes it as well as making it.
            self.sort = index;
            self.floating = None;
        } else {
            return false;
        }
        self.show(context);
        true
    }

    /// Moves the demonstration download between its four states.
    ///
    /// Returns whether it took the tap.
    fn transfers(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id("xfer-fail") {
            self.stalled = true;
        } else if action == action_id("xfer-retry") {
            self.stalled = false;
        } else if action == action_id("xfer-cancel") {
            // A cancelled download keeps nothing of what arrived.
            self.stalled = false;
            self.received = 0;
            self.pressed = Some("You cancelled the download.");
        } else {
            return false;
        }
        self.show(context);
        true
    }

    /// Decoded artwork, at both sizes the system draws it.
    ///
    /// Generated rather than downloaded, so this works with the radio off and
    /// shows exactly the same thing every time: a gallery whose picture
    /// depends on a server is a gallery that is sometimes empty for reasons
    /// that have nothing to do with the renderer.
    ///
    /// Handed over once, on start, rather than on every repaint: a picture is
    /// held by the runtime under its handle, and re-sending it on each paint
    /// would put the whole image back on the wire every time a tab was tapped.
    fn put_pictures(&mut self, context: &mut Context) {
        self.card = context.put_picture(PictureHandle(1), WEDGE_WIDTH, WEDGE_HEIGHT, wedge());
        self.swatch = context.put_picture(PictureHandle(2), CARD_WIDTH, CARD_HEIGHT, card());
    }

    /// The whole of the worked example's wiring, in one place.
    ///
    /// `None` is a tap that has nothing to do with the job, which is every
    /// tap while the job is not running.
    fn next_step(step: Option<Step>, action: ActionId) -> Option<Move> {
        if action == action_id("folio-store") {
            return Some(Move::To(Step::Chosen));
        }
        let step = step?;
        for (name, next) in [
            ("flow-ask", Step::Asked),
            ("flow-yes", Step::Arriving),
            ("flow-no", Step::Chosen),
            ("flow-finish", Step::Arrived),
            ("flow-open", Step::Reading),
            ("flow-cancel", Step::Chosen),
            ("flow-remove", Step::Chosen),
        ] {
            if action == action_id(name) {
                return Some(Move::To(next));
            }
        }
        // Backing out of the first step leaves the job; backing out of any
        // other goes back a step, which is what the bar promises.
        if action == ActionId::BACK || action == action_id("reading-close") {
            return Some(match step {
                Step::Chosen => Move::Out,
                Step::Asked | Step::Arriving | Step::Arrived => Move::To(Step::Chosen),
                Step::Reading => Move::To(Step::Arrived),
            });
        }
        None
    }

    /// The taps that move about the reference rather than change anything:
    /// the page strip, the panel a page spread onto, and the icon sheets.
    ///
    /// Returns whether it took the tap.
    fn navigated(&mut self, context: &mut Context, action: ActionId) -> bool {
        for (index, (name, _)) in self.tab.pages().iter().enumerate() {
            if action == action_id(name) {
                let tab = self.tab.index();
                self.page[tab] = index;
                // Back to the first panel: the page that was open two pages
                // ago has no third panel to be on.
                self.shown = 0;
                // What was pressed, and any menu, belong to the page left.
                self.pressed = None;
                self.floating = None;
                self.show(context);
                return true;
            }
        }

        if action == action_id("panel-next") || action == action_id("panel-back") {
            let page = self.page();
            let last = self.panels(context.metrics(), page).len().saturating_sub(1);
            let panel = self.shown.min(last);
            self.shown = if action == action_id("panel-next") {
                (panel + 1).min(last)
            } else {
                panel.saturating_sub(1)
            };
            self.pressed = None;
            self.floating = None;
            self.show(context);
            return true;
        }

        if action == action_id("icons-next") {
            let sheets = icons().len().div_ceil(Self::ICONS_PER_PAGE);
            self.icon_page = (self.icon_page + 1).min(sheets.saturating_sub(1));
            self.show(context);
            return true;
        }

        if action == action_id("icons-back") {
            self.icon_page = self.icon_page.saturating_sub(1);
            self.show(context);
            return true;
        }

        self.zoned(context, action)
    }

    /// Opens, pages and answers the full-screen zone list.
    ///
    /// The list opens on the page holding the zone already chosen, which
    /// the application works out from the panel and text size alone, the
    /// same count the runtime pages by.
    fn zoned(&mut self, context: &mut Context, action: ActionId) -> bool {
        let metrics = context.metrics();
        let per_page = kobo_sdk::options_per_page(&metrics, true);
        let last = kobo_sdk::options_pages(ZONES.len(), &metrics, true).saturating_sub(1);
        let page = |index: usize| u16::try_from(index).unwrap_or(u16::MAX);
        if action == action_id("open-zones") {
            self.zones = Some(page(self.zone / per_page));
        } else if action == action_id("zones-next") {
            self.zones = self
                .zones
                .map(|shown| page((usize::from(shown) + 1).min(last)));
        } else if action == action_id("zones-previous") {
            self.zones = self.zones.map(|shown| shown.saturating_sub(1));
        } else if let Some(index) =
            (0..ZONES.len()).find(|index| action == action_id(&format!("zone-{index}")))
        {
            // Choosing is the whole of what the list is for, so the choice
            // closes it as well as making it.
            self.zone = index;
            self.zones = None;
        } else {
            return false;
        }
        self.show(context);
        true
    }

    /// The search field on the Fields page: its keyboard, and its clear
    /// mark. Returns whether it took the tap.
    fn searched(&mut self, context: &mut Context, action: ActionId) -> bool {
        if let Some(event) = self.search.handle(action) {
            if let Typing::Submitted(text) = event {
                self.query = text;
            }
        } else if action == action_id("field-clear") {
            self.query.clear();
        } else {
            return false;
        }
        self.show(context);
        true
    }

    fn open_group(&mut self, context: &mut Context) {
        self.floating = None;
        self.detail = true;
        self.show(context);
    }
}

impl KoboApp for Gallery {
    fn on_start(&mut self, context: &mut Context) {
        self.put_pictures(context);
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        // The worked example is answered first. While it is running it owns
        // the panel, including the back the runtime sends: handled further
        // down, back would be swallowed by the rule that closes overlays and
        // the reader would be left in a job with no way out of it.
        if let Some(moved) = Self::next_step(self.step, action) {
            self.step = match moved {
                Move::To(step) => Some(step),
                Move::Out => None,
            };
            self.floating = None;
            self.show(context);
            return;
        }

        for (tab, name, _) in Tab::ALL {
            if action == action_id(name) {
                self.tab = tab;
                self.pressed = None;
                self.show(context);
                return;
            }
        }

        if action == ActionId::BACK {
            if self.floating.take().is_some() || self.detail || self.zones.is_some() {
                self.detail = false;
                self.zones = None;
                self.show(context);
            }
            return;
        }

        if action == action_id("grp-one") {
            self.open_group(context);
            return;
        }
        if action == action_id("folio-button") {
            self.page[Tab::Panel.index()] = 1;
            self.show(context);
            return;
        }

        if self.navigated(context, action) {
            return;
        }

        // The typed row is handled first, because while the keyboard is up it
        // owns the panel. This is what makes the free-text row actually raise
        // a keyboard rather than answer for the reader, which is what it used
        // to do.
        if self.searched(context, action) {
            return;
        }
        if let Some(event) = self.entry.handle(action) {
            if let Typing::Submitted(text) = event {
                self.answer = Some(text);
            }
            self.show(context);
            return;
        }

        for (name, label) in FILINGS {
            if action == action_id(name) {
                self.answer = Some(label.to_owned());
                self.show(context);
                return;
            }
        }

        for index in 0..self.ticked.len() {
            if action == action_id(&format!("tick-{index}")) {
                self.ticked[index] = !self.ticked[index];
                self.show(context);
                return;
            }
        }

        if let Some((_, caption)) = SPECIMENS.iter().find(|(id, _)| action == action_id(id)) {
            self.pressed = Some(caption);
            self.show(context);
            return;
        }

        if self.settings(context, action)
            || self.overlays(context, action)
            || self.transfers(context, action)
        {
            return;
        }

        if action == action_id("start-fetch") {
            // The simulator has no network, so this is expected to be refused.
            // That is the point: the failure path runs during development
            // rather than for the first time on someone's device.
            match context.spawn(Task::Fetch {
                url: "https://example.invalid/catalog".to_owned(),
                offset: 0,
                max_bytes: 4096,
                credential: None,
                headers: Vec::new(),
            }) {
                Some(task) => {
                    self.task = Some(task);
                    self.loading = true;
                    self.outcome = None;
                }
                None => self.outcome = Some("Too much already in flight.".to_owned()),
            }
            self.show(context);
            return;
        }

        if action == action_id("cancel-fetch") {
            if let Some(task) = self.task {
                context.cancel(task);
                context.log(LogLevel::Info, "reader cancelled the request");
            }
            return;
        }

        context.log(LogLevel::Info, format!("unhandled tap: {action:?}"));
        self.pressed = Some(ANY_SPECIMEN);
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.task != Some(task) {
            return;
        }
        self.task = None;
        self.loading = false;
        self.outcome = Some(match outcome {
            TaskOutcome::Completed(bytes) => format!("Received {} bytes.", bytes.len()),
            TaskOutcome::Failed(error) => format!("Request failed: {error}"),
            TaskOutcome::Cancelled => "Request cancelled.".to_owned(),
        });
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("gallery", Gallery::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gallery: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        card, icons, wedge, Gallery, Tab, CARD_HEIGHT, CARD_WIDTH, WEDGE_HEIGHT, WEDGE_WIDTH, ZONES,
    };
    use kobo_sdk::{
        action_id, BannerLevel, Chrome, Command, Context, DiagnosticSeverity, DisplayMetrics,
        FieldKind, Glyph, KoboApp, Node, RowState, Screen, CLARA_BW_METRICS,
    };

    #[test]
    fn every_sample_names_the_builder_calls_that_drew_it() {
        for (tab, _, _) in Tab::ALL {
            for page in 0..tab.pages().len() {
                for part in Gallery::parts(tab, page) {
                    assert!(
                        part.caption().starts_with("Built with ") && part.caption().ends_with("()"),
                        "{tab:?} {page}"
                    );
                }
            }
        }
        let gallery = Gallery {
            tab: Tab::Lists,
            page: [0, 2, 0, 0, 0],
            ..Gallery::default()
        };
        let screen = painted(&gallery, CLARA_BW_METRICS);
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            Node::Secondary { text, .. } if text.contains("board_with_selection()")
        )));
    }

    /// Paints one page and hands back what was drawn.
    ///
    /// `dispatch` drops a `SetScreen` identical to what is already displayed,
    /// so a test that asserts "the tap drew a screen" has to go through the
    /// app's own `show` rather than through an action, or it will occasionally
    /// find nothing and be right to.
    fn painted(gallery: &Gallery, metrics: DisplayMetrics) -> Screen {
        // A runner built for this panel installs the same typeface the
        // runtime lays out with and hands back a context that knows how large
        // the panel is. Without it every measurement here comes from the
        // built-in fallback bitmap, whose lines are about two thirds the
        // height of the real ones -- which is how the first version of this
        // test passed on a page whose last three nodes were off the bottom of
        // the panel.
        let runner = kobo_sdk::AppRunner::with_metrics(Gallery::default(), metrics);
        let mut context = runner.context();
        gallery.show(&mut context);
        context
            .take_commands()
            .into_iter()
            .rev()
            .find_map(|command| match command {
                Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("a screen was painted")
    }

    fn every_page(metrics: DisplayMetrics) -> Vec<(String, Screen)> {
        // One runner for the whole sweep. Building one discovers and parses
        // the system typeface, which is slow enough that doing it per page
        // turns a three second test into a three minute one.
        let runner = kobo_sdk::AppRunner::with_metrics(Gallery::default(), metrics);
        let painted = |gallery: &Gallery| {
            let mut context = runner.context();
            gallery.show(&mut context);
            context
                .take_commands()
                .into_iter()
                .rev()
                .find_map(|command| match command {
                    Command::SetScreen(screen) => Some(screen),
                    _ => None,
                })
                .expect("a screen was painted")
        };
        let mut screens = Vec::new();
        for (tab, _, _) in Tab::ALL {
            for (index, (name, _)) in tab.pages().iter().enumerate() {
                let mut gallery = Gallery::default();
                let mut context = runner.context();
                gallery.on_start(&mut context);
                gallery.tab = tab;
                gallery.page[tab.index()] = index;
                screens.push(((*name).to_owned(), painted(&gallery)));
                for panel in 1..gallery.panels(metrics, index).len() {
                    gallery.shown = panel;
                    screens.push((format!("{name}-panel-{panel}"), painted(&gallery)));
                }
                gallery.shown = 0;
                // The states that only exist after a tap are pages too: an
                // overlay nobody opens and a failure nobody provokes are two
                // more screens that have never been laid out.
                if tab == Tab::Input && index == 0 {
                    gallery.detail = true;
                    screens.push(("page-detail".to_owned(), painted(&gallery)));
                    gallery.detail = false;
                    // The sort menu hangs off a chip partway down the page, so
                    // it is measured on every panel the page was dealt onto
                    // while it is open, not only on the first.
                    gallery.floating = Some(super::Floating::Sort);
                    for panel in 0..gallery.panels(metrics, index).len() {
                        gallery.shown = panel;
                        screens.push((format!("page-buttons-sort-{panel}"), painted(&gallery)));
                    }
                    gallery.shown = 0;
                    gallery.floating = None;
                }
                if tab == Tab::Input && index == 1 {
                    gallery.floating = Some(super::Floating::Confirm);
                    screens.push(("page-input-confirm".to_owned(), painted(&gallery)));
                    gallery.floating = None;
                }
                if tab == Tab::Input && index == 2 {
                    // The refused field is a page too, and so is every page
                    // of the long zone list.
                    gallery.refused = true;
                    screens.push(("page-input-refused".to_owned(), painted(&gallery)));
                    for panel in 1..gallery.panels(metrics, index).len() {
                        gallery.shown = panel;
                        screens.push((format!("page-input-refused-{panel}"), painted(&gallery)));
                    }
                    gallery.shown = 0;
                    gallery.refused = false;
                    let pages = kobo_sdk::options_pages(super::ZONES.len(), &metrics, true);
                    for page in 0..pages {
                        gallery.zones = Some(u16::try_from(page).expect("a page"));
                        screens.push((format!("page-zones-{page}"), painted(&gallery)));
                    }
                    gallery.zones = None;
                }
                if tab == Tab::Input && index == 3 {
                    gallery.floating = Some(super::Floating::Menu);
                    screens.push(("page-over-menu".to_owned(), painted(&gallery)));
                    gallery.floating = Some(super::Floating::Sheet);
                    screens.push(("page-over-sheet".to_owned(), painted(&gallery)));
                }
                if tab == Tab::Panel && index == 0 {
                    gallery.stalled = true;
                    screens.push(("page-transfer-failed".to_owned(), painted(&gallery)));
                    gallery.stalled = false;
                    gallery.loading = true;
                    screens.push(("page-transfer-busy".to_owned(), painted(&gallery)));
                }
                if tab == Tab::Lists && *name == "page-icons" {
                    let pages = super::icons().len().div_ceil(Gallery::ICONS_PER_PAGE);
                    for icon_page in 1..pages {
                        gallery.icon_page = icon_page;
                        screens.push((format!("page-icons-{icon_page}"), painted(&gallery)));
                    }
                }
            }
        }
        // Every step of the worked example is a screen too, and the step a
        // reader spends the longest on is the one in the middle of a job.
        for step in [
            super::Step::Chosen,
            super::Step::Asked,
            super::Step::Arriving,
            super::Step::Arrived,
            super::Step::Reading,
        ] {
            let mut gallery = Gallery::default();
            let mut context = runner.context();
            gallery.on_start(&mut context);
            gallery.step = Some(step);
            screens.push((format!("flow-{step:?}").to_lowercase(), painted(&gallery)));
        }
        screens
    }

    /// The environment variable naming the one panel a child run lays out.
    const PANEL_UNDER_TEST: &str = "KOBO_GALLERY_PANEL";

    /// One supported panel, portrait, at the default type size.
    fn panel_metrics(profile: &kobo_profile::DeviceProfile) -> DisplayMetrics {
        DisplayMetrics {
            width: i32::try_from(profile.width).expect("a panel fits a layout"),
            height: i32::try_from(profile.height).expect("a panel fits a layout"),
            pixels_per_inch: i32::from(profile.pixels_per_inch),
            text_scale: kobo_ui::TextScale::Default,
        }
    }

    /// Every warning the reference provokes, and what provokes it.
    ///
    /// A developer diagnostic nobody has accounted for is a diagnostic
    /// everybody learns to scroll past, and this application is where people
    /// come to learn what the diagnostics mean. These two are drawn on
    /// purpose. Anything else is new, and the test below says so.
    const WARNINGS: [(&str, &str); 2] = [
        (
            "ToneBudget",
            "a shelf of tiles is a surface, the marked navigation bar under it is \
             inverted, and with a rule, a subtitle and a word of prose that is all \
             five inks on one panel. Every page here that shows tiles, cards or \
             an overlay spends them all, which is worth seeing: it is also what \
             a launcher home screen costs.",
        ),
        (
            "MultiplePrimaryActions",
            "the buttons page draws the same dominant verb twice, once refused. \
             A page cannot show a state and its opposite without showing both.",
        ),
    ];

    /// No page provokes a warning that is not one of the two above, and the
    /// one that belongs to a single page stays on it.
    #[test]
    fn every_warning_this_reference_provokes_is_one_it_means_to() {
        let mut unaccounted = Vec::new();
        for (name, screen) in every_page(CLARA_BW_METRICS) {
            for issue in screen
                .diagnostics(&CLARA_BW_METRICS, &Chrome::measuring(false))
                .issues
                .iter()
                .filter(|issue| issue.severity != DiagnosticSeverity::Error)
            {
                let kind = format!("{:?}", issue.kind);
                if !WARNINGS.iter().any(|(known, _)| kind.starts_with(known)) {
                    unaccounted.push(format!("{name}: {kind}"));
                } else if kind.starts_with("MultiplePrimaryActions")
                    && name != "page-buttons"
                    && !name.starts_with("page-buttons-")
                {
                    // The buttons page with its sort menu open is still the
                    // buttons page, drawing the same two verbs.
                    unaccounted.push(format!("{name}: {kind} belongs to the buttons page"));
                }
            }
        }
        assert!(unaccounted.is_empty(), "{unaccounted:#?}");
    }

    /// Every panel the runtime supports, at every size a reader can choose the
    /// type to be.
    ///
    /// A page that fits a Clara BW at the default size is not a page that
    /// fits: the smallest supported panel is shorter, and 170% type on it
    /// takes nearly twice the room. Both ends are checked because a reference
    /// that overflows anywhere is a reference somebody copies into an
    /// application that overflows there too.
    ///
    /// Each panel is laid out in a process of its own, with the real
    /// typesetter installed at that panel's metrics, because that is what the
    /// device draws with. The built-in bitmap fallback sizes type in pixels
    /// calibrated for a 300 ppi panel, so on the Nia's 212 ppi it sets body
    /// text two fifths larger than the device does and reports overflow that
    /// is not there. The typesetter is installed once per process and cannot
    /// be swapped, which is why this re-runs itself once per panel rather
    /// than looping.
    #[test]
    fn every_page_fits_every_supported_panel_at_every_text_size() {
        if let Ok(panel) = std::env::var(PANEL_UNDER_TEST) {
            every_page_fits_one_panel(&panel);
            return;
        }
        let executable = std::env::current_exe().expect("the test binary can find itself");
        let children = kobo_profile::SUPPORTED_PROFILES
            .iter()
            .map(|profile| {
                let child = std::process::Command::new(&executable)
                    .args([
                        "--exact",
                        "tests::every_page_fits_every_supported_panel_at_every_text_size",
                        "--test-threads=1",
                    ])
                    .env(PANEL_UNDER_TEST, profile.id)
                    .output();
                (profile.id, child)
            })
            .collect::<Vec<_>>();
        let failures = children
            .into_iter()
            .filter_map(|(panel, child)| {
                let child = child.expect("a panel run can be started");
                (!child.status.success()).then(|| {
                    format!(
                        "{panel}:\n{}{}",
                        String::from_utf8_lossy(&child.stdout),
                        String::from_utf8_lossy(&child.stderr)
                    )
                })
            })
            .collect::<Vec<_>>();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The child half of the test above: one panel, real type, every size.
    fn every_page_fits_one_panel(panel: &str) {
        let profile = kobo_profile::SUPPORTED_PROFILES
            .iter()
            .find(|profile| profile.id == panel)
            .expect("the parent names a supported panel");
        let base = panel_metrics(profile);
        kobo_text::install(base).expect("the bundled faces load");
        let mut failures = Vec::new();
        for scale in kobo_ui::TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale: scale,
                ..base
            };
            for (name, screen) in every_page(metrics) {
                let errors = screen
                    .diagnostics(&metrics, &Chrome::measuring(false))
                    .issues
                    .into_iter()
                    .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                    .map(|issue| format!("{:?}", issue.kind))
                    .collect::<Vec<_>>();
                if !errors.is_empty() {
                    failures.push(format!("{panel} at {scale:?}: {name}: {errors:?}"));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The gallery is the conformance screen: if a page of it lays out with an
    /// error the same mistake is waiting in every app that copies from here.
    ///
    /// Errors only. Warnings are advice and several of them are deliberately
    /// provoked on these pages: the tone page uses more inks than a reading
    /// screen should, because showing them is the point.
    ///
    /// Measured against the status band the runtime draws above every screen.
    /// With a bare chrome the content starts sixty pixels higher than it does
    /// on the device, and that slack is enough to hide a page that overflows:
    /// the groups page passed this test while drawing the last row's subtitle
    /// through the navigation bar on the panel.
    #[test]
    fn every_page_lays_out_without_an_error() {
        let mut failures = Vec::new();
        for (name, screen) in every_page(CLARA_BW_METRICS) {
            let chrome = Chrome::measuring(false);
            // Laid out as well as diagnosed so a failure names the control
            // that overflowed. "TextOverflow" six times over says a page is
            // too full; it does not say which six lines to move.
            let laid_out = screen.layout_with(&CLARA_BW_METRICS, &chrome);
            let errors = screen
                .diagnostics(&CLARA_BW_METRICS, &chrome)
                .issues
                .into_iter()
                .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                .map(|issue| {
                    // Matched on the rectangle as well as the identifier: a
                    // table's cells all carry the identifier of the table, so
                    // the first node with that identifier is rarely the one
                    // that overflowed.
                    let drawn = laid_out
                        .nodes
                        .iter()
                        .find(|node| Some(node.id) == issue.node && Some(node.rect) == issue.rect)
                        .map(|node| {
                            format!(
                                "{:?} {:?} {:?}",
                                node.kind,
                                node.rect,
                                node.text_lines.first().map(ToString::to_string)
                            )
                        });
                    format!("{:?} at {}", issue.kind, drawn.unwrap_or_default())
                })
                .collect::<Vec<_>>();
            if !errors.is_empty() {
                failures.push(format!("{name}: {errors:?}"));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Every component in the vocabulary is on a panel somewhere here.
    ///
    /// This is what stops the gallery drifting back into a demo. A component
    /// the gallery does not draw is a component nobody has ever seen rendered,
    /// and the layout tests only prove that its rectangle is the right size.
    #[test]
    fn every_node_the_system_has_is_drawn_somewhere() {
        let drawn = every_page(CLARA_BW_METRICS)
            .into_iter()
            .flat_map(|(_, screen)| {
                let mut kinds: Vec<String> = screen
                    .nodes
                    .iter()
                    .map(|node| format!("{node:?}"))
                    .map(|text| {
                        text.split(|c: char| !c.is_alphanumeric())
                            .next()
                            .unwrap_or_default()
                            .to_owned()
                    })
                    .collect();
                if screen.overlay.is_some() {
                    kinds.push("Overlay".to_owned());
                }
                kinds
            })
            .collect::<Vec<_>>();
        for wanted in [
            "Heading",
            "Text",
            "Secondary",
            "Section",
            "Facts",
            "Quote",
            "Divider",
            "Banner",
            "Picture",
            "Progress",
            "Skeleton",
            "Band",
            "Rows",
            "TileGrid",
            "Chips",
            "Tabs",
            "Field",
            "Choice",
            "Activity",
            "Button",
            "Splash",
            "Overlay",
            "Toggle",
            "SelectionBar",
            "Options",
            "Code",
            "Steps",
        ] {
            assert!(
                drawn.iter().any(|kind| kind == wanted),
                "Node::{wanted} is never drawn in the gallery"
            );
        }

        // A checklist is `Node::Rows` whose rows carry `done`, not a node of
        // its own, so the only way to prove it is drawn is to find a ticked
        // row and an unticked one.
        let rows = every_page(CLARA_BW_METRICS)
            .into_iter()
            .flat_map(|(_, screen)| screen.nodes)
            .filter_map(|node| match node {
                Node::Rows { rows, .. } => Some(rows),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        assert!(
            rows.iter().any(|row| row.state == kobo_sdk::RowState::Done)
                && rows.iter().any(|row| row.state != kobo_sdk::RowState::Done),
            "the checklist is never drawn both ticked and unticked"
        );
        assert!(
            rows.iter().any(|row| row.trailing.is_some()),
            "no row is drawn with a trailing value"
        );
        assert!(
            rows.iter()
                .any(|row| matches!(row.lead, kobo_sdk::RowLead::Picture(..))),
            "no row is drawn with a cover"
        );
    }

    /// Every state the protocol 16 controls can be in is on a panel here,
    /// not only every node: a box ticked, unticked and mixed, a row's button
    /// and count, a field with every part, and a banner of each new level.
    #[test]
    fn every_new_control_state_is_drawn_somewhere() {
        let rows = every_page(CLARA_BW_METRICS)
            .into_iter()
            .flat_map(|(_, screen)| screen.nodes)
            .filter_map(|node| match node {
                Node::Rows { rows, .. } => Some(rows),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        for state in [RowState::Checked, RowState::Unchecked, RowState::Mixed] {
            assert!(
                rows.iter().any(|row| row.state == state),
                "no row is drawn {state:?}"
            );
        }
        assert!(
            rows.iter().any(|row| row.button.is_some()),
            "no row is drawn with a button"
        );
        assert!(
            rows.iter().any(|row| row.badge.is_some()),
            "no row is drawn with a badge"
        );
        let nodes = every_page(CLARA_BW_METRICS)
            .into_iter()
            .flat_map(|(_, screen)| screen.nodes)
            .collect::<Vec<_>>();
        assert!(
            nodes.iter().any(|node| matches!(
                node,
                Node::Field {
                    label: Some(_),
                    hint: Some(_),
                    error: Some(_),
                    kind: FieldKind::Secret,
                    ..
                }
            )),
            "no field is drawn with a label, a hint and an error"
        );
        for level in [BannerLevel::Success, BannerLevel::Error] {
            assert!(
                nodes.iter().any(
                    |node| matches!(node, Node::Banner { level: drawn, .. } if *drawn == level)
                ),
                "no banner is drawn at {level:?}"
            );
        }
        assert!(
            nodes.iter().any(|node| matches!(
                node,
                Node::Banner {
                    action: Some(_),
                    ..
                }
            )),
            "no banner is drawn with an action"
        );
    }

    /// A toggle applies on the tap, as a phone's setting does, and only the
    /// toggle that was tapped changes.
    #[test]
    fn tapping_a_toggle_switches_it_and_nothing_else() {
        let (mut gallery, mut context) = on_the_buttons_page();
        assert!(gallery.night_light);
        let keep_awake = gallery.keep_awake;
        gallery.on_action(&mut context, action_id("toggle-night"));
        assert!(!gallery.night_light);
        assert_eq!(gallery.keep_awake, keep_awake);
        // The disabled one is drawn but answers nothing, so no handler moves.
        gallery.on_action(&mut context, action_id("toggle-sync"));
        assert!(!gallery.night_light);
    }

    /// Ticking a row changes the count on the bar, and the group row says
    /// whether some, all or none of its members are ticked.
    #[test]
    fn ticking_rows_moves_the_count_and_the_group_box() {
        let mut gallery = Gallery::default();
        let runner = kobo_sdk::AppRunner::new(Gallery::default());
        let mut context = runner.context();
        let drawn = |gallery: &Gallery| {
            let screen =
                Gallery::selection_page(gallery, kobo_sdk::ScreenBuilder::new("x")).build();
            let group = screen.nodes.iter().find_map(|node| match node {
                Node::Rows { rows, .. } => rows
                    .iter()
                    .find(|row| row.action == action_id("species-all"))
                    .map(|row| row.state),
                _ => None,
            });
            let count = screen.nodes.iter().find_map(|node| match node {
                Node::SelectionBar { count, .. } => Some(*count),
                _ => None,
            });
            (group, count)
        };
        assert_eq!(drawn(&gallery), (Some(RowState::Mixed), Some(1)));
        gallery.on_action(&mut context, action_id("species-all"));
        assert_eq!(gallery.species, [true; 2]);
        assert_eq!(drawn(&gallery), (Some(RowState::Checked), Some(2)));
        gallery.on_action(&mut context, action_id("species-clear"));
        assert_eq!(drawn(&gallery), (Some(RowState::Unchecked), Some(0)));
        gallery.on_action(&mut context, action_id("species-robin"));
        assert_eq!(gallery.species, [false, true]);
    }

    /// The long list opens on the page holding the answer, turns, and closes
    /// when a zone is chosen.
    #[test]
    fn the_zone_list_opens_on_its_answer_turns_and_closes_on_a_choice() {
        let mut gallery = Gallery::default();
        let runner = kobo_sdk::AppRunner::new(Gallery::default());
        let mut context = runner.context();
        gallery.zone = 13;
        gallery.on_action(&mut context, action_id("open-zones"));
        let per_page = kobo_sdk::options_per_page(&context.metrics(), true);
        let opened = u16::try_from(13 / per_page).unwrap();
        assert_eq!(gallery.zones, Some(opened));
        gallery.on_action(&mut context, action_id("zones-previous"));
        assert_eq!(gallery.zones, Some(opened.saturating_sub(1)));
        for _ in 0..ZONES.len() {
            gallery.on_action(&mut context, action_id("zones-next"));
        }
        let last = kobo_sdk::options_pages(ZONES.len(), &context.metrics(), true) - 1;
        assert_eq!(gallery.zones, Some(u16::try_from(last).unwrap()));
        gallery.on_action(&mut context, action_id("zone-3"));
        assert_eq!(gallery.zone, 3);
        assert_eq!(gallery.zones, None);
    }

    /// Leaving a tab and coming back returns to the page that was open.
    #[test]
    fn a_tab_remembers_which_of_its_pages_was_open() {
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_start(&mut context);
        gallery.on_action(&mut context, action_id("tab-lists"));
        gallery.on_action(&mut context, action_id("page-icons"));
        assert_eq!(gallery.page(), 3);
        gallery.on_action(&mut context, action_id("tab-text"));
        assert_eq!(gallery.page(), 0, "a different tab inherited the page");
        gallery.on_action(&mut context, action_id("tab-lists"));
        assert_eq!(gallery.page(), 3, "the tab forgot where it was");
    }

    /// A tap off an overlay arrives as BACK, and closes it.
    ///
    /// The app never sees the coordinates: the runtime raises the scrim and
    /// turns anything that misses the popover into `ActionId::BACK`. An app
    /// that had to notice that tap itself is an app that sometimes leaves a
    /// menu stuck open.
    #[test]
    fn tapping_away_from_the_menu_closes_it() {
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_start(&mut context);
        gallery.on_action(&mut context, action_id("tab-input"));
        gallery.on_action(&mut context, action_id("page-over"));
        gallery.on_action(&mut context, action_id("bar-more"));
        assert_eq!(
            gallery.floating,
            Some(super::Floating::Menu),
            "the three dots opened nothing"
        );
        assert!(
            painted(&gallery, CLARA_BW_METRICS).overlay.is_some(),
            "no overlay was raised"
        );
        gallery.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(gallery.floating, None, "the menu stayed up");
        assert!(painted(&gallery, CLARA_BW_METRICS).overlay.is_none());
    }

    /// The panel of the buttons page that holds the stepper, the segments,
    /// the sort picker and the switch, wherever the panel in hand dealt it.
    fn settings_panel(runner: &kobo_sdk::AppRunner<Gallery>, gallery: &mut Gallery) -> Screen {
        for panel in 0..gallery.panels(CLARA_BW_METRICS, gallery.page()).len() {
            gallery.shown = panel;
            let mut context = runner.context();
            gallery.show(&mut context);
            let screen = context
                .take_commands()
                .into_iter()
                .rev()
                .find_map(|command| match command {
                    Command::SetScreen(screen) => Some(screen),
                    _ => None,
                })
                .expect("a screen was painted");
            if keep_awake(&screen).is_some() {
                return screen;
            }
        }
        panic!("no panel of the buttons page holds the settings");
    }

    /// What the keep-awake row says at its trailing edge.
    fn keep_awake(screen: &Screen) -> Option<String> {
        screen.nodes.iter().find_map(|node| match node {
            Node::Rows { rows, .. } => rows
                .iter()
                .find(|row| row.title == "Keep awake")
                .and_then(|row| row.trailing.clone()),
            _ => None,
        })
    }

    /// The segments that are drawn filled, by the action each one sends.
    fn filled_segments(screen: &Screen) -> Vec<kobo_sdk::ActionId> {
        screen
            .layout_with(&CLARA_BW_METRICS, &Chrome::measuring(false))
            .nodes
            .iter()
            .filter_map(|node| match node.kind {
                kobo_ui::LayoutKind::Chip(action, true) => Some(action),
                _ => None,
            })
            .collect()
    }

    fn on_the_buttons_page() -> (Gallery, Context) {
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_start(&mut context);
        gallery.on_action(&mut context, action_id("tab-input"));
        gallery.on_action(&mut context, action_id("page-buttons"));
        (gallery, context)
    }

    /// A segment is the value it names. This is a regression: the segments
    /// sent actions nothing answered, so a tap on Large left Small filled.
    #[test]
    fn tapping_a_segment_fills_the_value_it_names() {
        let runner = kobo_sdk::AppRunner::with_metrics(Gallery::default(), CLARA_BW_METRICS);
        let (mut gallery, mut context) = on_the_buttons_page();
        assert_eq!(
            filled_segments(&settings_panel(&runner, &mut gallery)),
            [action_id("size-0")]
        );
        gallery.on_action(&mut context, action_id("size-2"));
        assert_eq!(gallery.size, 2);
        assert_eq!(
            filled_segments(&settings_panel(&runner, &mut gallery)),
            [action_id("size-2")],
            "the segment tapped is not the one filled"
        );
        gallery.on_action(&mut context, action_id("step-less"));
        assert_eq!(gallery.size, 1, "the stepper does not move the same value");
    }

    /// Each specimen holds its own value. The size segments shared one with
    /// the filter chips on the Fields page, so Large selected Downloaded.
    #[test]
    fn choosing_a_size_leaves_the_filter_chips_where_they_were() {
        let (mut gallery, mut context) = on_the_buttons_page();
        gallery.on_action(&mut context, action_id("size-2"));
        assert_eq!(gallery.chip, 0, "a size moved the filter");
        gallery.on_action(&mut context, action_id("chip-1"));
        assert_eq!(gallery.size, 2, "a filter moved the size");
    }

    /// What a sample said when pressed belongs to the page it is on, and is
    /// gone once another page of the strip is opened.
    #[test]
    fn what_was_pressed_is_not_carried_to_the_next_page() {
        let (mut gallery, mut context) = on_the_buttons_page();
        gallery.on_action(&mut context, action_id("button-primary"));
        assert!(gallery.pressed.is_some());
        gallery.on_action(&mut context, action_id("page-input"));
        assert_eq!(gallery.pressed, None);
    }

    /// Reader details is a link on one panel and the card it opens the menu
    /// of is often on the next, so the menu hangs from whatever raised it.
    #[test]
    fn reader_details_raises_its_menu_on_the_panel_it_was_tapped_on() {
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_start(&mut context);
        gallery.on_action(&mut context, action_id("tab-panel"));
        gallery.on_action(&mut context, action_id("folio-details"));
        let screen = painted(&gallery, CLARA_BW_METRICS);
        assert!(
            matches!(
                screen.overlay.as_ref().map(|overlay| &overlay.kind),
                Some(kobo_ui::OverlayKind::Popover { anchor }) if *anchor == action_id("folio-details")
            ),
            "{:?}",
            screen.overlay
        );
    }

    /// A state takes the panel to itself, so the Denied page's three states
    /// are three panels rather than two of them stacked on one.
    #[test]
    fn each_state_has_a_panel_of_its_own() {
        let gallery = Gallery {
            tab: Tab::States,
            page: [0, 0, 0, 2, 0],
            ..Gallery::default()
        };
        assert_eq!(gallery.panels(CLARA_BW_METRICS, 2).len(), 3);
    }

    /// The picker opens from its chip, takes a choice, says it, and closes,
    /// and a tap that misses the menu closes it without choosing.
    #[test]
    fn the_sort_picker_opens_takes_a_choice_and_closes() {
        let runner = kobo_sdk::AppRunner::with_metrics(Gallery::default(), CLARA_BW_METRICS);
        let (mut gallery, mut context) = on_the_buttons_page();
        gallery.on_action(&mut context, action_id("button-sort"));
        assert_eq!(gallery.floating, Some(super::Floating::Sort));
        assert!(
            settings_panel(&runner, &mut gallery).overlay.is_some(),
            "the chip opened no menu"
        );
        gallery.on_action(&mut context, action_id("sort-title"));
        assert_eq!(gallery.sort, 1);
        assert_eq!(gallery.floating, None, "choosing left the menu open");
        let shut = settings_panel(&runner, &mut gallery);
        assert!(shut.overlay.is_none());
        assert!(format!("{shut:?}").contains("Sort: Title"), "{shut:?}");

        gallery.on_action(&mut context, action_id("button-sort"));
        gallery.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(gallery.floating, None, "a missed tap left the menu up");
        assert_eq!(gallery.sort, 1, "dismissing the menu chose something");

        gallery.on_action(&mut context, action_id("button-sort"));
        gallery.on_action(&mut context, action_id("button-sort"));
        assert_eq!(
            gallery.floating, None,
            "a second tap on the chip kept it open"
        );
    }

    /// The keep-awake row is its own switch. This is a regression: it had no
    /// handler, and what it said followed the filter chips instead.
    #[test]
    fn the_keep_awake_row_switches_itself_and_nothing_else_switches_it() {
        let runner = kobo_sdk::AppRunner::with_metrics(Gallery::default(), CLARA_BW_METRICS);
        let (mut gallery, mut context) = on_the_buttons_page();
        assert_eq!(
            keep_awake(&settings_panel(&runner, &mut gallery)).as_deref(),
            Some("Off")
        );
        gallery.on_action(&mut context, action_id("toggle-sleep"));
        assert_eq!(
            keep_awake(&settings_panel(&runner, &mut gallery)).as_deref(),
            Some("On")
        );
        gallery.on_action(&mut context, action_id("size-0"));
        assert!(
            gallery.keep_awake,
            "choosing a segment turned the switch off"
        );
        gallery.on_action(&mut context, action_id("toggle-sleep"));
        assert_eq!(
            keep_awake(&settings_panel(&runner, &mut gallery)).as_deref(),
            Some("Off")
        );
    }

    #[test]
    fn the_answer_already_given_is_marked_on_the_row_that_gave_it() {
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_start(&mut context);
        gallery.on_action(&mut context, action_id("tab-input"));
        gallery.on_action(&mut context, action_id("page-input"));
        gallery.on_action(&mut context, action_id("panel-next"));
        gallery.on_action(&mut context, action_id("panel-next"));
        gallery.on_action(&mut context, action_id("file-archive"));
        let choice = painted(&gallery, CLARA_BW_METRICS)
            .nodes
            .iter()
            .find_map(|node| match node {
                Node::Choice { selected, .. } => Some(*selected),
                _ => None,
            })
            .expect("the ask tab offers a choice");
        assert_eq!(choice, Some(2));
    }

    #[test]
    fn the_free_text_row_raises_the_keyboard_rather_than_answering_for_the_reader() {
        // This is a regression. The row used to be wired to a canned string,
        // so tapping "Something else..." filled in an answer nobody typed and
        // the keyboard never appeared.
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_start(&mut context);
        gallery.on_action(&mut context, action_id("file-other"));
        assert!(gallery.entry.is_open(), "the free-text row opened nothing");
        assert!(
            gallery.answer.is_none(),
            "an answer appeared without typing"
        );
    }

    #[test]
    fn what_was_typed_becomes_the_answer() {
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_action(&mut context, action_id("file-other"));
        assert!(
            kobo_sdk::keyboard::testing::asked(&context.take_commands()).is_some(),
            "the runtime is asked for the field"
        );
        kobo_sdk::keyboard::testing::type_text(&mut gallery, &mut context, "qw");
        assert_eq!(gallery.answer.as_deref(), Some("qw"));
        assert!(!gallery.entry.is_open());
    }

    /// The gallery is a test instrument, so an icon it does not draw is an
    /// icon nobody has ever looked at on real hardware.
    ///
    /// The table is generated from `Glyph::ALL`, so this cannot fail by
    /// omission any more; what it still catches is two glyphs whose names
    /// collide into one action, which would make one of them untappable.
    #[test]
    fn every_glyph_is_on_the_panel_somewhere() {
        let table = icons();
        assert_eq!(table.len(), Glyph::ALL.len());
        for glyph in Glyph::ALL {
            assert!(
                table.iter().any(|(_, _, drawn)| *drawn == glyph),
                "{glyph:?} is never drawn in the gallery"
            );
        }
        let mut names = table
            .iter()
            .map(|(name, _, _)| name.clone())
            .collect::<Vec<_>>();
        names.sort();
        let mut unique = names.clone();
        unique.dedup();
        assert_eq!(names, unique, "two icons share an action");
    }

    #[test]
    fn the_generated_pictures_are_exactly_the_size_they_claim() {
        // The runtime refuses a picture whose bytes and dimensions disagree,
        // and refuses it silently, because a missing picture is a normal
        // condition here. So a mistake in this arithmetic would show up as a
        // page that is simply always empty.
        assert_eq!(wedge().len(), (WEDGE_WIDTH * WEDGE_HEIGHT) as usize);
        assert_eq!(card().len(), (CARD_WIDTH * CARD_HEIGHT) as usize);
        let mut levels = wedge()
            .into_iter()
            .take(WEDGE_WIDTH as usize)
            .collect::<Vec<_>>();
        levels.dedup();
        assert_eq!(levels.len(), 16, "the wedge is not one band per grey");
        assert_eq!(levels.first(), Some(&0));
        assert_eq!(levels.last(), Some(&255));
    }

    #[test]
    fn the_pictures_are_handed_over_once_and_then_drawn_by_handle() {
        let mut gallery = Gallery::default();
        let mut context = Context::default();
        gallery.on_start(&mut context);
        let commands = context.take_commands();
        let given = commands
            .iter()
            .filter(|command| matches!(command, Command::PutPicture { .. }))
            .count();
        assert_eq!(given, 2, "the pictures were not handed over on start");

        gallery.tab = Tab::Input;
        let screen = painted(&gallery, CLARA_BW_METRICS);
        let mut context = Context::default();
        gallery.show(&mut context);
        assert!(
            !context
                .take_commands()
                .iter()
                .any(|command| matches!(command, Command::PutPicture { .. })),
            "a repaint put the whole image back on the wire"
        );
        assert!(
            screen
                .nodes
                .iter()
                .any(|node| matches!(node, Node::Band { .. })),
            "the hero drew no band"
        );
    }

    /// Every control the toolkit draws is shown here, or is named below with
    /// the reason it is not a control.
    ///
    /// Read off the SDK rather than written out, for the same reason the icon
    /// table is: a hand-kept list drifts, and a reference that is missing
    /// eleven of the things it is the reference for is worse than no reference.
    #[test]
    fn every_control_the_toolkit_draws_is_somewhere_in_this_gallery() {
        const SOURCE: &str = include_str!("main.rs");
        const BUILDER: &str = include_str!("../../../crates/kobo-sdk/src/builder.rs");
        // Not controls: they build, inspect or arrange, and there is nothing
        // for an eye to check.
        const NOT_DRAWN: [(&str, &str); 25] = [
            ("edge_light", "lets the left edge set the front light without drawing a control"),
            ("pinch_zoom", "binds two-finger gestures to existing actions without drawing a control"),
            ("picture_links", "adds invisible hit regions to the picture already shown"),
            ("browser_scrollbar", "uses the compact browser bar's page controls in place of the gallery tabs"),
            ("compact_browser_bar", "a protocol 19 navigation bar that replaces the gallery tabs and cannot open on older supported runtimes"),
            ("loading_browser_bar", "the same browser bar with Stop while Browse loads a page"),
            ("recovery_browser_bar", "the same browser bar with recovery actions after a failed load"),
            ("reading_foot", "makes a reading page's footer tappable, and draws nothing itself"),
            ("turn_style", "chooses how a reading page is turned"),
            ("dark_page", "inverts a reading page, which is the reader's choice"),
            ("clean_page", "asks for a full refresh as a reading page arrives"),
            ("page_inset", "draws a reading page's sides in"),
            ("new", "starts a screen"),
            ("build", "ends one"),
            (
                "build_checked",
                "ends one and reports what the layout thought",
            ),
            ("action", "looks an identifier up"),
            ("warnings", "reports what the builder noticed"),
            ("fill", "spreads what is already there down the panel"),
            (
                "with_formulae",
                "attaches typeset mathematics to text already shown",
            ),
            ("text_scale", "sets the size of prose already shown"),
            (
                "modal",
                "shown as the dialog on the overlays page, the same frame with its own Close \
                 in place of the cross",
            ),
            (
                "crossword_board_with_struck",
                "the crossword on the boards page with a stroke through a letter, which a \
                 runtime before 0.3.44 refuses, and this reference has to open on every \
                 runtime it is installed on",
            ),
            (
                "bottom_picker",
                "a second control beside the bottom band's own, which a runtime before \
                 0.3.58 cannot read, for the same reason",
            ),
            (
                "terminal_in",
                "the terminal on the pencil marks page in a look an owner chose, the same \
                 grid and cursor, and a look is the owner's to pick, not a reference's",
            ),
            (
                "terminal_styled",
                "the terminal on the pencil marks page with the colours a program on the \
                 computer chose, which only that program's output has to show",
            ),
        ];
        let drawn: String = SOURCE
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut missing = Vec::new();
        for line in BUILDER.lines() {
            let Some(name) = line
                .strip_prefix("    pub fn ")
                .and_then(|rest| rest.split(['(', '<']).next())
            else {
                continue;
            };
            if NOT_DRAWN.iter().any(|(excused, _)| *excused == name) {
                continue;
            }
            if !drawn.contains(&format!(".{name}(")) {
                missing.push(name.to_owned());
            }
        }
        assert!(
            missing.is_empty(),
            "{} controls are not shown anywhere in the gallery: {}",
            missing.len(),
            missing.join(", ")
        );
    }

    /// The gallery is where people learn what each control does, so every
    /// enabled one answers a tap: it changes what is drawn, or says it was
    /// pressed. A chip or an option already chosen is the one exception,
    /// because choosing it again is correctly nothing.
    #[test]
    fn every_enabled_sample_on_every_panel_answers_a_tap() {
        let runner = kobo_sdk::AppRunner::with_metrics(Gallery::default(), CLARA_BW_METRICS);
        let opened = |tab: Tab, page: usize, panel: usize| {
            let mut gallery = Gallery {
                tab,
                shown: panel,
                ..Gallery::default()
            };
            gallery.page[tab.index()] = page;
            gallery.on_start(&mut runner.context());
            gallery
        };
        let mut silent = Vec::new();
        for (tab, _, _) in Tab::ALL {
            for (page, (name, _)) in tab.pages().iter().enumerate() {
                let panels = opened(tab, page, 0).panels(CLARA_BW_METRICS, page).len();
                for panel in 0..panels {
                    let before = painted(&opened(tab, page, panel), CLARA_BW_METRICS);
                    let layout = before.layout_with(&CLARA_BW_METRICS, &Chrome::measuring(false));
                    for node in &layout.nodes {
                        let Some(action) = node.kind.acts_on() else {
                            continue;
                        };
                        // Moving about the reference is checked elsewhere,
                        // and a choice already made is rightly a no-op.
                        if action == kobo_sdk::ActionId::BACK
                            || matches!(
                                node.kind,
                                kobo_ui::LayoutKind::NavDestination(..)
                                    | kobo_ui::LayoutKind::NavDestinationSelected(..)
                                    | kobo_ui::LayoutKind::Tab(..)
                                    | kobo_ui::LayoutKind::PageNext(..)
                                    | kobo_ui::LayoutKind::PagePrevious(..)
                                    | kobo_ui::LayoutKind::Chip(_, true)
                                    | kobo_ui::LayoutKind::OptionRow(_, true)
                            )
                        {
                            continue;
                        }
                        let mut gallery = opened(tab, page, panel);
                        let mut context = runner.context();
                        gallery.on_action(&mut context, action);
                        let asked = context.take_commands().iter().any(|command| {
                            !matches!(command, Command::SetScreen(_) | Command::Log { .. })
                        });
                        let opened_elsewhere = gallery.entry.is_open()
                            || gallery.search.is_open()
                            || gallery.step.is_some()
                            || gallery.detail
                            || gallery.zones.is_some();
                        if !asked
                            && !opened_elsewhere
                            && painted(&gallery, CLARA_BW_METRICS) == before
                        {
                            silent.push(format!(
                                "{name} panel {panel}: {:?} {:?}",
                                node.kind,
                                node.text_lines.first()
                            ));
                        }
                    }
                }
            }
        }
        assert!(silent.is_empty(), "{silent:#?}");
    }
}

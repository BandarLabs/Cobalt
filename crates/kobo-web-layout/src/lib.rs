//! A web document, cut into pages that fit the panel they are drawn on.
//!
//! Nothing here guesses at line heights. A page is full when the toolkit's
//! own layout of it says something was pushed off the bottom, measured with
//! the same frame (top bar, page turns, action bar) the page is drawn in, so
//! a page that fits here fits on the panel at every profile and text size.
//! The caller supplies that check as a closure, which is also what lets the
//! packing rules be tested without fonts.
//!
//! The document is first flattened into [`Piece`]s, one per thing the toolkit
//! can draw, and pieces are packed greedily. A piece that does not fit is cut:
//! prose at a word, preformatted text at a line, a table between rows with its
//! header repeated. A heading is never left alone at the foot of a page.

use std::collections::BTreeMap;
use std::sync::Arc;

use kobo_sdk::{DisplayMetrics, Screen, ScreenBuilder};
use kobo_ui::{
    BandAlign, Chrome, Face, FontSize, LayoutIssueKind, LayoutKind, ParagraphPresentation,
    PictureHandle, RichTextSpan, SlotWidth, Space, TableRow, TextPresentation, TilePicture,
};
use kobo_web_document::{Block, Document, Field, Form, Inline, Table, Warning};

/// The tallest a picture on a page may be drawn, in millimetres.
///
/// About half a Clara's reading area: tall enough for a photograph or a chart
/// to be read, short enough that a page with a picture still has words on it.
pub const PICTURE_MAX_MM: u16 = 45;

/// Pictures smaller than this on either side are left as their description.
/// They are icons, bullets, spacers and tracking pixels far more often than
/// anything a reader wants to see, and each would cost a fetch.
pub const PICTURE_MIN_SIDE: u32 = 48;

/// Pages past this are not made. A 2 MiB page of prose is well under it at
/// the largest text size; the cap exists so that no input can make the
/// packing loop run without end.
pub const MAX_PAGES: usize = 2_000;

/// The most buttons in one piece, so that a long bar of them can be cut
/// between two pages.
const MAX_BUTTONS_PER_PIECE: usize = 6;

/// The most letters a button of a page has and still gets a line around it.
const MAX_BUTTON_CHARS: usize = 40;

/// Inline links one piece of prose may carry. The toolkit draws at most this
/// many in a paragraph, so a paragraph with more is carried as several pieces
/// rather than having its later links silently lose their targets.
pub const MAX_LINKS_PER_PIECE: usize = kobo_ui::MAX_TEXT_LINKS;

/// Rows one table piece may carry, the toolkit's own ceiling.
pub const MAX_ROWS_PER_PIECE: usize = kobo_ui::MAX_TABLE_ROWS;

/// The action name a link is raised under.
#[must_use]
pub fn link_action(index: usize) -> String {
    format!("link-{index}")
}

/// The link index an action name was made from by [`link_action`].
#[must_use]
pub fn link_of(action: &str) -> Option<usize> {
    action.strip_prefix("link-")?.parse().ok()
}

/// A formula occupies one indivisible text range. The browser can supply
/// typeset ink before pagination, leaving the original text for fallback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Formula {
    pub tex: Arc<str>,
    pub ink: Option<(TilePicture, Arc<[u8]>)>,
}

/// A stretch of prose in one style.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Run {
    pub formula: Option<Arc<Formula>>,
    pub quote_depth: u8,
    pub text: String,
    pub code: bool,
    pub foreground: Option<[u8; 3]>,
    pub background: Option<[u8; 3]>,
    pub strong: bool,
    pub emphasis: bool,
    /// Index into [`Document::links`].
    pub link: Option<usize>,
}

/// One thing the toolkit draws.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Piece {
    /// `links` are the links the heading's words carry. The toolkit draws a
    /// heading without inline targets, so they are offered on the Links
    /// screen instead.
    Heading {
        level: u8,
        text: String,
        spans: Vec<RichTextSpan>,
        links: Vec<usize>,
    },
    Prose(Vec<Run>),
    /// Quoted prose, with its links offered as a heading's are.
    Quote {
        depth: u8,
        text: String,
        spans: Vec<RichTextSpan>,
        links: Vec<usize>,
    },
    Preformatted(String),
    ColouredPreformatted {
        text: String,
        spans: Vec<RichTextSpan>,
    },
    /// `links` holds, for each row, the links its cells carry.
    Table {
        rows: Vec<TableRow>,
        links: Vec<Vec<usize>>,
    },
    /// A form's index in the active document. The app opens its controls
    /// on a separate screen; the page keeps a small stable placeholder.
    Form {
        index: usize,
        label: String,
        look: Look,
    },
    /// Buttons of the page that stand next to each other.
    Buttons(Vec<PageButton>),
    /// Something in the page that is described rather than shown.
    Note(String),
    Rule,
    /// Room for an image whose size the page declares. `image` indexes
    /// [`Document::images`]. The room is the same before and after the picture
    /// arrives, so nothing on the page moves when it does; its description
    /// follows as its own piece.
    Picture {
        framed: bool,
        image: usize,
        link: Option<usize>,
        width: u32,
        height: u32,
    },
}

/// A button of the page: the link it is, and its words.
pub type PageButton = (usize, String);

/// How a form, or a field that stands alone, looks on the page.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum Look {
    /// A button that opens the form's own screen.
    #[default]
    Button,
    /// A box to write or choose in, with what is in it now.
    Entry(String),
    /// A box to tick beside its words.
    Tick(bool),
}

/// The handle an image's picture is sent to the runtime under.
#[must_use]
pub fn picture_handle(image: usize) -> PictureHandle {
    PictureHandle(u32::try_from(image).map_or(u32::MAX, |index| index.saturating_add(1)))
}

impl Piece {
    fn is_heading(&self) -> bool {
        matches!(self, Self::Heading { .. })
    }

    /// Links this piece makes tappable in the text, in reading order.
    #[must_use]
    pub fn links(&self) -> Vec<usize> {
        if let Self::Picture {
            link: Some(index), ..
        } = self
        {
            return vec![*index];
        }
        if let Self::Buttons(buttons) = self {
            return buttons.iter().map(|(link, _)| *link).collect();
        }
        let mut out: Vec<usize> = Vec::new();
        if let Self::Prose(runs) = self {
            for link in runs.iter().filter_map(|run| run.link) {
                if out.last() != Some(&link) {
                    out.push(link);
                }
            }
        }
        out
    }

    /// Every link on this piece, tappable in the text or not, in reading
    /// order: what the Links screen offers.
    #[must_use]
    pub fn all_links(&self) -> Vec<usize> {
        match self {
            Self::Heading { links, .. } | Self::Quote { links, .. } => links.clone(),
            Self::Table { links, .. } => links.iter().flatten().copied().collect(),
            _ => self.links(),
        }
    }
}

/// A document cut into pages.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Layout {
    pub pages: Vec<Vec<Piece>>,
    /// Page each fragment target starts on.
    pub anchors: BTreeMap<String, usize>,
    /// Whether [`MAX_PAGES`] was reached and the rest left out.
    pub truncated: bool,
}

impl Layout {
    /// The page a fragment points at, if the document has it.
    #[must_use]
    pub fn page_of(&self, fragment: &str) -> Option<usize> {
        self.anchors.get(fragment).copied()
    }
}

/// Whether a built page fits the panel: nothing pushed off it or clipped.
///
/// Only overflow counts. A character the face lacks is drawn as a
/// replacement and a touch target is the frame's business, not the text's.
#[must_use]
pub fn fits(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    !screen
        .diagnostics(metrics, &Chrome::measuring(true))
        .issues
        .iter()
        .any(|issue| {
            matches!(
                issue.kind,
                LayoutIssueKind::ContentOverflow { .. }
                    | LayoutIssueKind::Clipped
                    | LayoutIssueKind::TextOverflow
                    | LayoutIssueKind::InteractiveOffscreen
            )
        })
}

/// The browser's page: the frame every page is drawn in and measured in.
///
/// `page` is zero-based. `of` is the page count, or `None` while it is still
/// being worked out; the position strip is then left off rather than showing a
/// count that will change. Pages are measured with the strip in place, so the
/// words on a page are the same either way.
///
/// Pagination measures with the frame it will be drawn
/// in, so the frame lives here beside the packing rather than in the app,
/// where a change to one could quietly stop matching the other.
#[must_use]
pub fn page_screen(title: &str, pieces: &[Piece], page: usize, of: Option<usize>) -> ScreenBuilder {
    page_screen_with(title, pieces, page, of, None)
}

/// [`page_screen`] with the reader view's switch in the bar: `Some(false)`
/// offers the reader view, `Some(true)` the way back to the whole page, and
/// `None` leaves it out for a page without one.
#[must_use]
pub fn page_screen_with(
    title: &str,
    pieces: &[Piece],
    page: usize,
    of: Option<usize>,
    reader: Option<bool>,
) -> ScreenBuilder {
    page_screen_with_metrics(title, pieces, page, of, reader, &kobo_ui::CLARA_BW_METRICS)
}

/// Browser-specific presentation measured against the same panel as pagination.
#[must_use]
pub fn page_screen_with_metrics(
    title: &str,
    pieces: &[Piece],
    page: usize,
    of: Option<usize>,
    reader: Option<bool>,
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    page_screen_with_address(title, pieces, page, of, reader, metrics, None)
}

/// Browser page with a persistent, editable address entry point above content.
#[must_use]
pub fn page_screen_with_address(
    title: &str,
    pieces: &[Piece],
    page: usize,
    of: Option<usize>,
    reader: Option<bool>,
    metrics: &DisplayMetrics,
    address: Option<&str>,
) -> ScreenBuilder {
    let mut builder = ScreenBuilder::new("browser-page").top_bar(title);
    if let Some(reading) = reader {
        builder = builder.top_bar_action("reader", if reading { "Whole page" } else { "Reader" });
    }
    builder = builder.top_bar_action("navigate", "Navigate");
    // The bottom band is the application's transport row, not this screen's:
    // the browser pins its own bar with the same three verbs on it, and a bar
    // set here is dropped on the floor when that one arrives (the builder
    // reports the loss as a truncated bottom bar, which a checked screen
    // refuses).
    builder = builder
        .reading(true)
        .page_turns("previous-page", "next-page");
    if let Some(of) = of {
        builder = builder.page_position(
            u16::try_from(page.saturating_add(1)).unwrap_or(u16::MAX),
            u16::try_from(of.max(1)).unwrap_or(u16::MAX),
        );
    }
    if let Some(address) = address {
        builder = builder
            .field("edit-address", address, "Search or enter address")
            .field_kind(kobo_sdk::FieldKind::Address);
    }
    append_with_metrics(builder, pieces, metrics)
}

/// Pages a document for one panel, measured in [`page_screen`].
#[must_use]
pub fn paginate_for(document: &Document, title: &str, metrics: &DisplayMetrics) -> Layout {
    paginate(document, |pieces| page_fits(title, pieces, metrics))
}

/// Whether `pieces` fit one page of the browser's frame, pictures included.
///
/// [`fits`] alone is not enough once there are pictures: the toolkit shrinks
/// a picture to whatever room is left rather than letting it overflow, so a
/// picture at the foot of a page would always "fit", drawn as a sliver. Here
/// every picture must also get the full size it has on a page of its own.
#[must_use]
pub fn page_fits(title: &str, pieces: &[Piece], metrics: &DisplayMetrics) -> bool {
    page_fits_with_address(title, pieces, metrics, None)
}

/// Measures the same address field used on the displayed browser page.
#[must_use]
pub fn page_fits_with_address(
    title: &str,
    pieces: &[Piece],
    metrics: &DisplayMetrics,
    address: Option<&str>,
) -> bool {
    let screen =
        page_screen_with_address(title, pieces, 998, Some(999), Some(false), metrics, address)
            .build();
    if !fits(&screen, metrics) {
        return false;
    }
    if !pieces
        .iter()
        .any(|piece| matches!(piece, Piece::Picture { .. }))
    {
        return true;
    }
    let drawn = picture_heights(&screen, metrics);
    pieces.iter().all(|piece| {
        let Piece::Picture { image, .. } = piece else {
            return true;
        };
        let alone = page_screen_with_address(
            title,
            std::slice::from_ref(piece),
            998,
            Some(999),
            Some(false),
            metrics,
            address,
        )
        .build();
        let whole = picture_heights(&alone, metrics);
        let handle = picture_handle(*image);
        let height = |heights: &[(PictureHandle, i32)]| {
            heights
                .iter()
                .find(|(h, _)| *h == handle)
                .map(|(_, height)| *height)
        };
        height(&drawn) >= height(&whole)
    })
}

/// The width and height, in panel pixels, the picture under `handle` is drawn
/// at on `screen`: the size to fit the picture's pixels to before sending.
#[must_use]
pub fn picture_box(
    screen: &Screen,
    metrics: &DisplayMetrics,
    handle: PictureHandle,
) -> Option<(u32, u32)> {
    screen
        .layout_with(metrics, &Chrome::measuring(true))
        .nodes
        .iter()
        .find(|node| {
            matches!(node.kind, LayoutKind::Picture(h) | LayoutKind::FramedPicture(h) if h == handle)
        })
        .and_then(|node| {
            Some((
                u32::try_from(node.rect.width).ok()?,
                u32::try_from(node.rect.height).ok()?,
            ))
        })
}

fn picture_heights(screen: &Screen, metrics: &DisplayMetrics) -> Vec<(PictureHandle, i32)> {
    screen
        .layout_with(metrics, &Chrome::measuring(true))
        .nodes
        .iter()
        .filter_map(|node| match node.kind {
            LayoutKind::Picture(handle) | LayoutKind::FramedPicture(handle) => {
                Some((handle, node.rect.height))
            }
            _ => None,
        })
        .collect()
}

/// Adds a page's pieces to a screen.
#[must_use]
pub fn append(builder: ScreenBuilder, pieces: &[Piece]) -> ScreenBuilder {
    append_with_metrics(builder, pieces, &kobo_ui::CLARA_BW_METRICS)
}

fn append_with_metrics(
    builder: ScreenBuilder,
    pieces: &[Piece],
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    kobo_ui::with_reading_scale(metrics.text_scale, || {
        append_at_reading_scale(builder, pieces, metrics)
    })
}

fn append_at_reading_scale(
    mut builder: ScreenBuilder,
    pieces: &[Piece],
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    for piece in pieces {
        builder = match piece {
            Piece::Heading {
                level, text, spans, ..
            } => {
                if spans.is_empty() {
                    builder.heading_at_level(*level, text)
                } else {
                    builder.coloured_heading_at_level(*level, text, spans.clone())
                }
            }
            Piece::Prose(runs) => prose(builder, runs),
            Piece::Quote {
                depth, text, spans, ..
            } => {
                if spans.is_empty() {
                    builder.quote(*depth, text)
                } else {
                    builder.coloured_quote(*depth, text, spans.clone())
                }
            }
            Piece::Preformatted(text) => builder.rich_text(
                text,
                Vec::new(),
                ParagraphPresentation {
                    monospaced: true,
                    ..Default::default()
                },
            ),
            Piece::ColouredPreformatted { text, spans } => builder.rich_text(
                text,
                spans.clone(),
                ParagraphPresentation {
                    monospaced: true,
                    ..Default::default()
                },
            ),
            Piece::Table { rows, .. } => browser_table(builder, rows, metrics),
            Piece::Note(text) => builder.secondary(text),
            Piece::Form { index, label, look } => control(builder, *index, label, look),
            Piece::Buttons(buttons) => page_buttons(builder, buttons, metrics),
            Piece::Rule => builder.divider(),
            Piece::Picture {
                framed,
                image,
                link,
                width,
                height,
            } => {
                let tile = TilePicture::new(picture_handle(*image), *width, *height);
                let photo = if *framed {
                    builder.picture(tile, PICTURE_MAX_MM)
                } else {
                    builder.unframed_picture(tile, PICTURE_MAX_MM)
                };
                if let Some(index) = link {
                    photo.picture_links(vec![kobo_sdk::PictureLink {
                        action: kobo_sdk::action_id(&link_action(*index)),
                        x: 0,
                        y: 0,
                        width: *width,
                        height: *height,
                    }])
                } else {
                    photo
                }
            }
        };
    }
    builder
}

/// A form or a field of the page, drawn as what it is.
fn control(builder: ScreenBuilder, index: usize, label: &str, look: &Look) -> ScreenBuilder {
    let name = format!("form-{index}");
    match look {
        Look::Button => builder.outlined_button(name, label),
        // The box says what it is for until there is something in it, and
        // from then on its name stands above it.
        Look::Entry(value) if value.is_empty() => builder.field(name, "", label),
        Look::Entry(value) => builder.field(name, value, label).field_label(label),
        Look::Tick(on) => builder.checked_rows([(
            name,
            label,
            "",
            kobo_ui::RowLead::Icon(kobo_ui::Glyph::Check),
            if *on {
                kobo_ui::RowState::Checked
            } else {
                kobo_ui::RowState::Unchecked
            },
        )]),
    }
}

/// Buttons as wide as their words, as many beside each other as fit.
fn page_buttons(
    mut builder: ScreenBuilder,
    buttons: &[PageButton],
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    let room = metrics.content_width().min(metrics.control_width());
    let gap = metrics.space(Space::Small);
    let padding = metrics.tenth_mm(kobo_ui::BUTTON_HORIZONTAL_PADDING_TENTH_MM);
    let wide = |label: &str| {
        kobo_ui::measure_text(label, FontSize::Body)
            .0
            .saturating_add(padding.saturating_mul(2))
            .max(metrics.touch_target_default().saturating_mul(3) / 2)
            .min(room)
    };
    let mut at = 0;
    while at < buttons.len() {
        let mut used = wide(&buttons[at].1);
        let mut end = at + 1;
        while end < buttons.len() && end - at < kobo_ui::MAX_BAND_SLOTS {
            let with = used
                .saturating_add(gap)
                .saturating_add(wide(&buttons[end].1));
            if with > room {
                break;
            }
            used = with;
            end += 1;
        }
        let row = &buttons[at..end];
        builder = if row.len() == 1 && used == room {
            builder.outlined_button(link_action(row[0].0), &row[0].1)
        } else {
            builder.band(
                BandAlign::Middle,
                row.iter().map(|(link, label)| {
                    // Rounded up, or the last letter would go to a second line.
                    let tenths = wide(label).saturating_mul(254) / metrics.pixels_per_inch + 1;
                    let width = SlotWidth::Fixed(u16::try_from(tenths).unwrap_or(u16::MAX));
                    (width, move |slot: ScreenBuilder| {
                        slot.outlined_button(link_action(*link), label)
                    })
                }),
            )
        };
        at = end;
    }
    builder
}

// A bounded three-slot band centers a fitting browser table in the prose
// measure. Wide tables retain the panel width, without altering shared UI.
fn browser_table(
    builder: ScreenBuilder,
    rows: &[TableRow],
    metrics: &DisplayMetrics,
) -> ScreenBuilder {
    let columns = rows
        .iter()
        .map(|row| row.cells.len())
        .max()
        .unwrap_or(0)
        .min(kobo_ui::MAX_TABLE_COLUMNS);
    let natural = (0..columns)
        .map(|column| {
            rows.iter()
                .take(kobo_ui::MAX_TABLE_ROWS)
                .filter_map(|row| row.cells.get(column))
                .map(|cell| kobo_ui::measure_text_in(cell, FontSize::Body, Face::Reading).0)
                .max()
                .unwrap_or(0)
        })
        .fold(0_i32, i32::saturating_add)
        .saturating_add(
            metrics
                .space(Space::Small)
                .saturating_mul(i32::try_from(columns.saturating_sub(1)).unwrap_or(0)),
        );
    let gap = metrics.space(Space::Small);
    let band_width = metrics.content_width().min(metrics.control_width());
    let side = (band_width - metrics.readable_width()) / 2 - gap;
    if natural > metrics.readable_width() || side <= 0 {
        return builder.table(rows.to_vec(), Vec::new());
    }
    let physical = |pixels: i32| {
        u16::try_from(pixels.saturating_mul(254) / metrics.pixels_per_inch).unwrap_or(u16::MAX)
    };
    let widths = [
        physical(side),
        physical(metrics.readable_width()),
        physical(side),
    ];
    let slots = widths.into_iter().enumerate().map(|(index, width)| {
        (SlotWidth::Fixed(width), move |slot: ScreenBuilder| {
            if index == 1 {
                slot.table(rows.to_vec(), Vec::new())
            } else {
                slot
            }
        })
    });
    builder.band(BandAlign::Top, slots)
}

fn prose(builder: ScreenBuilder, runs: &[Run]) -> ScreenBuilder {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut links: Vec<(String, usize, usize)> = Vec::new();
    let mut formulae = Vec::new();
    for run in runs {
        let start = text.len();
        text.push_str(&run.text);
        let end = text.len();
        if start == end {
            continue;
        }
        if let Some((tile, _)) = run.formula.as_ref().and_then(|f| f.ink.as_ref()) {
            formulae.push(kobo_ui::InlineFormula {
                start,
                end,
                handle: tile.handle,
                source: tile.source,
            });
        }
        if run.code
            || run.strong
            || run.emphasis
            || run.foreground.is_some()
            || run.background.is_some()
        {
            spans.push(RichTextSpan {
                start,
                end,
                presentation: TextPresentation {
                    foreground: run.foreground,
                    background: run.background,
                    code: run.code,
                    strong: run.strong,
                    emphasis: run.emphasis,

                    ..TextPresentation::default()
                },
            });
        }
        if let Some(link) = run.link {
            match links.last_mut() {
                Some((name, _, last_end)) if *last_end == start && *name == link_action(link) => {
                    *last_end = end;
                }
                _ => links.push((link_action(link), start, end)),
            }
        }
    }
    spans.truncate(kobo_ui::MAX_RICH_TEXT_SPANS);
    let depth = runs.first().map_or(0, |r| r.quote_depth);
    if !formulae.is_empty() || depth > 0 {
        let presentation = ParagraphPresentation {
            start_indent_em: u16::from(depth) * 100,
            ..Default::default()
        };
        builder
            .rich_text_linking(text, spans, presentation, links)
            .with_formulae(formulae)
    } else if spans.is_empty() && links.is_empty() {
        builder.text(text)
    } else if spans.is_empty() {
        builder.text_linking(text, links)
    } else {
        builder.rich_text_linking(text, spans, ParagraphPresentation::default(), links)
    }
}

/// Flattens a document into pieces, with each anchor's piece index.
#[must_use]
pub fn pieces(document: &Document) -> (Vec<Piece>, Vec<(String, usize)>) {
    let mut flat = Flattener {
        links: &document.links,
        ..Flattener::default()
    };
    if let Some(note) = warnings_note(&document.warnings) {
        flat.out.push(Piece::Note(note));
    }
    flat.blocks(&document.blocks, 0);
    let mut reduced = false;
    let mut prose_reduced = false;
    let mut bound = |spans: &mut Vec<RichTextSpan>| {
        if spans.len() > kobo_ui::MAX_RICH_TEXT_SPANS {
            spans.truncate(kobo_ui::MAX_RICH_TEXT_SPANS);
            reduced = true;
        }
    };
    for piece in &mut flat.out {
        match piece {
            Piece::Heading { spans, .. }
            | Piece::Quote { spans, .. }
            | Piece::ColouredPreformatted { spans, .. } => bound(spans),
            Piece::Table { rows, .. } => {
                for row in rows {
                    for spans in &mut row.spans {
                        bound(spans);
                    }
                }
            }
            Piece::Prose(runs) => {
                if runs
                    .iter()
                    .filter(|r| {
                        r.code
                            || r.strong
                            || r.emphasis
                            || r.foreground.is_some()
                            || r.background.is_some()
                    })
                    .count()
                    > kobo_ui::MAX_RICH_TEXT_SPANS
                {
                    prose_reduced = true;
                }
            }
            _ => {}
        }
    }
    if reduced || prose_reduced {
        flat.out
            .push(Piece::Note("Some text colours simplified.".into()));
    }
    (flat.out, flat.anchors)
}

fn warnings_note(warnings: &[Warning]) -> Option<String> {
    let mut left_out = Vec::new();
    for warning in warnings {
        let what = match warning {
            Warning::InputTruncated | Warning::TooManyNodes | Warning::TextTruncated => {
                "the end of a very long page"
            }
            Warning::TooDeep => "deeply nested content",
            Warning::TooManyBlocks => "blocks past the page limit",
            Warning::TooManyLinks => "links past the link limit",
            Warning::TooManyImages => "images past the image limit",
            Warning::TableClipped => "rows or columns of a large table",
            Warning::ActiveContentRemoved(_)
            | Warning::AttributesDropped
            | Warning::UnsupportedLinks(_)
            | Warning::NotUtf8 => continue,
        };
        if !left_out.contains(&what) {
            left_out.push(what);
        }
    }
    (!left_out.is_empty()).then(|| format!("Left out: {}.", left_out.join(", ")))
}

#[derive(Default)]
struct Flattener<'a> {
    links: &'a [kobo_web_document::Link],
    out: Vec<Piece>,
    anchors: Vec<(String, usize)>,
    /// Images met so far, which is the next image's index in
    /// [`Document::images`].
    images: usize,
    forms: usize,
}

#[derive(Clone, Copy, Default)]
struct Style {
    strong: bool,
    emphasis: bool,
    link: Option<usize>,
}

impl Flattener<'_> {
    fn anchor(&mut self, anchor: Option<&String>) {
        if let Some(anchor) = anchor {
            self.anchors.push((anchor.clone(), self.out.len()));
        }
    }

    fn blocks(&mut self, blocks: &[Block], quote: u8) {
        for block in blocks {
            self.block(block, quote, None);
        }
    }

    #[expect(clippy::too_many_lines)]
    fn block(&mut self, block: &Block, quote: u8, marker: Option<String>) {
        match block {
            Block::Heading {
                level,
                content,
                anchor,
            } => {
                let text = plain(content);
                // Responsive and accessibility copies of the page title
                // can become adjacent in Reader. Retain both destinations
                // and never discard a heading with its own link.
                if *level == 1
                    && links_in(content).is_empty()
                    && matches!(self.out.last(), Some(Piece::Heading { level: 1, text: prior, links, .. })
                        if links.is_empty() && prior == text.trim())
                {
                    if let Some(id) = anchor {
                        self.anchors.push((id.clone(), self.out.len() - 1));
                    }
                    return;
                }
                self.anchor(anchor.as_ref());
                if !text.trim().is_empty() {
                    self.out.push(Piece::Heading {
                        level: (*level).clamp(1, 6),
                        text: text.trim().to_owned(),
                        spans: heading_spans(content),
                        links: links_in(content),
                    });
                }
            }
            Block::Paragraph { content, anchor } => {
                self.anchor(anchor.as_ref());
                self.paragraph(content, quote, marker);
            }
            Block::List {
                ordered,
                start,
                items,
            } => {
                let mut number = *start;
                for item in items {
                    let mark = if *ordered {
                        let mark = format!("{number}. ");
                        number = number.saturating_add(1);
                        mark
                    } else {
                        "\u{2022} ".to_owned()
                    };
                    let mut mark = Some(mark);
                    for inner in item {
                        self.block(inner, quote, mark.take());
                    }
                    if let Some(mark) = mark {
                        self.out.push(Piece::Prose(vec![Run {
                            text: mark.trim_end().to_owned(),
                            ..Run::default()
                        }]));
                    }
                }
            }
            Block::Quote(inner) => {
                for block in inner {
                    self.block(block, quote.saturating_add(1).min(3), None);
                }
            }
            Block::Preformatted(text) => {
                let text = text.trim_end_matches('\n');
                if !text.is_empty() {
                    self.out.push(Piece::Preformatted(drawable(text)));
                }
            }
            Block::ColouredPreformatted(content) => {
                let mut runs = Vec::new();
                inline_runs(content, Style::default(), &mut runs);
                let text: String = runs.iter().map(|run| run.text.as_str()).collect();
                if !text.is_empty() {
                    self.out.push(Piece::ColouredPreformatted {
                        text,
                        spans: spans_from_runs(&runs),
                    });
                }
            }
            Block::Table(table) => self.table(table),
            Block::Image(image) => {
                let index = self.images;
                self.images = self.images.saturating_add(1);
                // Reserve space for content photos whose dimensions normally
                // come from CSS. Keep icons, unknown endpoints and spacers out
                // of the automatic picture fetch path.
                let size = image.width.zip(image.height).or_else(|| {
                    let path = image.src.path().to_ascii_lowercase();
                    let photo = |path: &str| {
                        [".jpeg", ".jpg", ".png", ".webp"]
                            .iter()
                            .any(|ext| path.ends_with(ext))
                    };
                    // An image linking to a larger copy is still content.
                    // Do not enlarge unsized buttons leading to other pages.
                    let button = image.link.is_some_and(|id| {
                        self.links
                            .get(id)
                            .is_none_or(|link| !photo(&link.target.path().to_ascii_lowercase()))
                    });
                    if !photo(&path)
                        || button
                        || image.width.is_some_and(|x| x < 240)
                        || image.height.is_some_and(|y| y < 135)
                        || ["icon", "avatar", "logo", "badge", "sprite", "pixel"]
                            .iter()
                            .any(|word| path.contains(word))
                    {
                        return None;
                    }
                    let width = image.width.unwrap_or(800);
                    Some((width, image.height.unwrap_or(width.saturating_mul(9) / 16)))
                });
                if let Some((width, height)) = size {
                    if width >= PICTURE_MIN_SIDE && height >= PICTURE_MIN_SIDE {
                        self.out.push(Piece::Picture {
                            framed: !matches!(
                                image.local,
                                Some(kobo_web_document::LocalPicture::Formula(_))
                            ),
                            image: index,
                            link: image.link,
                            width,
                            height,
                        });
                        if matches!(image.local, Some(kobo_web_document::LocalPicture::Strip(_)))
                            || (image.link.is_none() && image.alt.trim().is_empty())
                        {
                            return;
                        }
                    }
                }
                // Tiny inline favicons are decorative. Do not turn each
                // one into a separate line between a title and its snippet.
                if image.link.is_none()
                    && image.alt.trim().is_empty()
                    && (image.width.is_some_and(|v| v < PICTURE_MIN_SIDE)
                        || image.height.is_some_and(|v| v < PICTURE_MIN_SIDE))
                {
                    return;
                }
                let alt = drawable(image.alt.trim());
                let label = if alt.is_empty() {
                    "Image".to_owned()
                } else {
                    format!("Image: {alt}")
                };
                // An image inside a link is often the only way to follow it,
                // so its description is the link.
                self.out.push(match image.link {
                    Some(link) => Piece::Prose(vec![Run {
                        text: label,
                        link: Some(link),
                        ..Run::default()
                    }]),
                    None => Piece::Note(label),
                });
            }
            Block::Form(form) => {
                let index = self.forms;
                self.forms += 1;
                let (label, look) = form_look(form);
                self.out.push(Piece::Form { index, label, look });
            }
            Block::Rule => self.out.push(Piece::Rule),
        }
    }

    fn paragraph(&mut self, content: &[Inline], quote: u8, marker: Option<String>) {
        let mut runs = Vec::new();
        if let Some(marker) = marker {
            runs.push(Run {
                text: marker,
                ..Run::default()
            });
        }
        inline_runs(content, Style::default(), &mut runs);
        let runs = tidy(runs);
        if runs.iter().all(|run| run.text.trim().is_empty()) {
            return;
        }
        if quote > 0 && !runs.iter().any(|run| run.formula.is_some()) {
            let text: String = runs.iter().map(|run| run.text.as_str()).collect();
            let mut links: Vec<usize> = Vec::new();
            for link in runs.iter().filter_map(|run| run.link) {
                if !links.contains(&link) {
                    links.push(link);
                }
            }
            self.out.push(Piece::Quote {
                depth: quote,
                text,
                spans: spans_from_runs(&runs),
                links,
            });
            return;
        }
        for (runs, buttons) in self.apart_from_buttons(runs) {
            for mut chunk in split_links(tidy(runs)) {
                for run in &mut chunk {
                    run.quote_depth = quote;
                }
                self.out.push(Piece::Prose(chunk));
            }
            for row in buttons.chunks(MAX_BUTTONS_PER_PIECE) {
                self.out.push(Piece::Buttons(row.to_vec()));
            }
        }
    }

    /// Takes the buttons out of a paragraph: what is written before some of
    /// them, and those that then stand next to each other.
    fn apart_from_buttons(&self, runs: Vec<Run>) -> Vec<(Vec<Run>, Vec<PageButton>)> {
        let mut parts: Vec<(Vec<Run>, Vec<PageButton>)> = vec![Default::default()];
        for run in runs {
            let button = run
                .link
                .filter(|&at| self.links.get(at).is_some_and(is_drawn_as_button));
            let Some((words, buttons)) = parts.last_mut() else {
                break;
            };
            match button {
                Some(link) => match buttons.last_mut() {
                    Some((last, label)) if *last == link => label.push_str(&run.text),
                    _ => buttons.push((link, run.text)),
                },
                None if buttons.is_empty() => words.push(run),
                // Space between two buttons is not a line of its own.
                None if run.text.trim().is_empty() => {}
                None => parts.push((vec![run], Vec::new())),
            }
        }
        for (words, buttons) in &mut parts {
            // The dot of a list item does not stand alone above its button.
            if !buttons.is_empty() && words.iter().all(|run| run.text.trim() == "\u{2022}") {
                words.clear();
            }
            for (_, label) in buttons.iter_mut() {
                *label = label.split_whitespace().collect::<Vec<_>>().join(" ");
            }
            buttons.retain(|(_, label)| !label.is_empty());
        }
        parts
    }

    fn table(&mut self, table: &Table) {
        if let Some(caption) = &table.caption {
            self.out.push(Piece::Note(drawable(caption)));
        }
        let rows: Vec<TableRow> = table
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| TableRow {
                header: table.header && index == 0,
                spans: {
                    let spans: Vec<_> = row.iter().map(|cell| heading_spans(cell)).collect();
                    if spans.iter().all(Vec::is_empty) {
                        Vec::new()
                    } else {
                        spans
                    }
                },
                cells: row
                    .iter()
                    .map(|cell| plain(cell).trim().to_owned())
                    .collect(),
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        let row_links: Vec<Vec<usize>> = table
            .rows
            .iter()
            .map(|row| row.iter().flat_map(|cell| links_in(cell)).collect())
            .collect();
        let header = rows.first().filter(|row| row.header).cloned();
        let body_start = usize::from(header.is_some());
        let per = MAX_ROWS_PER_PIECE - body_start;
        if rows.len() == body_start {
            self.out.push(Piece::Table {
                rows,
                links: row_links,
            });
            return;
        }
        let header_links: Vec<Vec<usize>> = row_links[..body_start].to_vec();
        for (chunk, chunk_links) in rows[body_start..]
            .chunks(per)
            .zip(row_links[body_start..].chunks(per))
        {
            let mut rows: Vec<TableRow> = header.iter().cloned().collect();
            rows.extend(chunk.iter().cloned());
            let mut links = header_links.clone();
            links.extend(chunk_links.iter().cloned());
            self.out.push(Piece::Table { rows, links });
        }
        if table.clipped {
            self.out.push(Piece::Note("Table cut short.".to_owned()));
        }
    }
}

/// Whether a button of the page gets a line around it. One that holds a whole
/// paragraph, as some pages have them, reads better as words.
fn is_drawn_as_button(link: &kobo_web_document::Link) -> bool {
    link.button && link.text.chars().count() <= MAX_BUTTON_CHARS
}

/// What a field is called and how it looks with what is in it now.
fn field_look(field: &Field) -> (String, Look) {
    let one_line = |value: &str| drawable(&value.split_whitespace().collect::<Vec<_>>().join(" "));
    let (label, without, look) = match field {
        Field::Text {
            label,
            value,
            search,
            ..
        } => (
            label,
            if *search { "Search" } else { "Text" },
            Look::Entry(one_line(value)),
        ),
        Field::TextArea { label, value, .. } => (label, "Text", Look::Entry(one_line(value))),
        Field::Checkbox { label, checked, .. } => (label, "Checkbox", Look::Tick(*checked)),
        Field::Select {
            options,
            chosen,
            radio: true,
            ..
        } if options.len() == 1 => (&options[0].label, "Choose", Look::Tick(chosen.is_some())),
        Field::Select {
            label,
            options,
            chosen,
            ..
        } => {
            let value = chosen
                .and_then(|at| options.get(at))
                .map_or("", |option| option.label.as_str());
            (label, "Choose", Look::Entry(one_line(value)))
        }
        Field::Hidden { .. } | Field::Submit { .. } => return Default::default(),
    };
    let label = label.trim().trim_end_matches(':');
    let label = if label.is_empty() { without } else { label };
    (drawable(label), look)
}

/// What a form is called on the page and how it looks. One that asks for a
/// single thing, as a search does, looks like the box it is.
fn form_look(form: &Form) -> (String, Look) {
    if form.stands_alone() {
        return field_look(&form.fields[0]);
    }
    let mut asked = form
        .fields
        .iter()
        .filter(|field| !matches!(field, Field::Hidden { .. } | Field::Submit { .. }));
    match (asked.next(), asked.next()) {
        (Some(field @ Field::Text { .. }), None) => field_look(field),
        _ => (form_note(form), Look::Button),
    }
}

fn form_note(form: &Form) -> String {
    let label = form.fields.iter().find_map(|field| match field {
        Field::Select { label, .. }
        | Field::Checkbox { label, .. }
        | Field::TextArea { label, .. } => Some(label.clone()),
        Field::Text { label, search, .. } if *search || !label.is_empty() => {
            Some(if label.is_empty() {
                "Search".to_owned()
            } else {
                label.clone()
            })
        }
        _ => None,
    });
    format!(
        "Open form: {}",
        label.unwrap_or_else(|| "fields".to_owned())
    )
}

/// Text with every character the panel's faces cannot draw replaced by one
/// they can. A page with a character the type lacks would otherwise draw a
/// gap, and an emoji in a comment is not a reason to lose the comment.
fn drawable(text: &str) -> String {
    let faces = [kobo_ui::Face::Reading, kobo_ui::Face::Text];
    if faces
        .iter()
        .all(|&face| kobo_ui::undrawable_in(text, face).is_none())
    {
        return text.to_owned();
    }
    let mut buffer = [0_u8; 4];
    let stand_in = if faces
        .iter()
        .all(|&face| kobo_ui::undrawable_in(REPLACEMENT, face).is_none())
    {
        REPLACEMENT
    } else {
        "?"
    };
    text.chars()
        .map(|character| {
            let one: &str = character.encode_utf8(&mut buffer);
            if faces
                .iter()
                .all(|&face| kobo_ui::undrawable_in(one, face).is_none())
            {
                one.to_owned()
            } else {
                stand_in.to_owned()
            }
        })
        .collect()
}

const REPLACEMENT: &str = "\u{fffd}";

fn inline_runs(content: &[Inline], style: Style, out: &mut Vec<Run>) {
    for inline in content {
        match inline {
            Inline::Formula { text, tex } => out.push(Run {
                text: drawable(text),
                formula: Some(Arc::new(Formula {
                    tex: tex.clone(),
                    ink: None,
                })),
                strong: style.strong,
                emphasis: style.emphasis,
                link: style.link,
                ..Run::default()
            }),
            Inline::Text(text) | Inline::Code(text) => out.push(Run {
                text: drawable(text),
                code: matches!(inline, Inline::Code(_)),
                foreground: None,
                background: None,
                strong: style.strong,
                emphasis: style.emphasis,
                link: style.link,
                ..Run::default()
            }),
            Inline::ColouredText {
                text,
                foreground,
                background,
                code,
            } => out.push(Run {
                code: *code,
                text: drawable(text),
                foreground: Some(*foreground),
                background: *background,
                strong: style.strong,
                emphasis: style.emphasis,
                link: style.link,
                ..Run::default()
            }),
            Inline::Emphasis(inner) => inline_runs(
                inner,
                Style {
                    emphasis: true,
                    ..style
                },
                out,
            ),
            Inline::Strong(inner) => inline_runs(
                inner,
                Style {
                    strong: true,
                    ..style
                },
                out,
            ),
            Inline::Link { index, label } => inline_runs(
                label,
                Style {
                    link: Some(*index),
                    ..style
                },
                out,
            ),
            Inline::Inert(inner) => inline_runs(
                inner,
                Style {
                    link: None,
                    ..style
                },
                out,
            ),
            Inline::LineBreak => out.push(Run {
                text: "\n".to_owned(),
                ..Run::default()
            }),
        }
    }
}

/// Merges neighbouring runs of one style and trims the paragraph's ends.
fn tidy(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        // Adjacent navigation links often rely on CSS margins. Keep the
        // gap outside both tap targets and leave source text unchanged.
        if let (Some(last), Some(link)) = (out.last(), run.link) {
            if last.link.is_some_and(|other| other != link)
                && last.text.ends_with(char::is_alphanumeric)
                && run.text.starts_with(char::is_alphanumeric)
            {
                out.push(Run {
                    text: " ".into(),
                    ..Run::default()
                });
            }
        }
        match out.last_mut() {
            Some(last)
                if last.formula.is_none()
                    && run.formula.is_none()
                    && last.code == run.code
                    && last.strong == run.strong
                    && last.emphasis == run.emphasis
                    && last.link == run.link
                    && last.foreground == run.foreground
                    && last.background == run.background =>
            {
                last.text.push_str(&run.text);
            }
            _ => out.push(run),
        }
    }
    if let Some(first) = out.first_mut() {
        first.text = first.text.trim_start().to_owned();
    }
    if let Some(last) = out.last_mut() {
        last.text = last.text.trim_end().to_owned();
    }
    out.retain(|run| !run.text.is_empty());
    out
}

/// Split before exceeding the toolkit’s link or inline formula limits.
fn split_links(runs: Vec<Run>) -> Vec<Vec<Run>> {
    let mut chunks = Vec::new();
    let mut chunk: Vec<Run> = Vec::new();
    let mut seen: Vec<usize> = Vec::new();
    let mut formulae = 0;
    for run in runs {
        if run.formula.is_some() && formulae == kobo_ui::MAX_INLINE_FORMULAE {
            chunks.push(tidy(std::mem::take(&mut chunk)));
            seen.clear();
            formulae = 0;
        }
        if let Some(link) = run.link {
            if seen.last() != Some(&link) {
                if seen.len() == MAX_LINKS_PER_PIECE {
                    chunks.push(tidy(std::mem::take(&mut chunk)));
                    seen.clear();
                    formulae = 0;
                }
                seen.push(link);
            }
        }
        formulae += usize::from(run.formula.is_some());
        chunk.push(run);
    }
    if !chunk.is_empty() {
        chunks.push(tidy(chunk));
    }
    chunks.retain(|chunk| !chunk.is_empty());
    chunks
}

/// Links carried anywhere in some inline content, in order, once each.
fn links_in(content: &[Inline]) -> Vec<usize> {
    let mut runs = Vec::new();
    inline_runs(content, Style::default(), &mut runs);
    let mut links: Vec<usize> = Vec::new();
    for link in runs.iter().filter_map(|run| run.link) {
        if !links.contains(&link) {
            links.push(link);
        }
    }
    links
}

fn heading_spans(content: &[Inline]) -> Vec<RichTextSpan> {
    let mut runs = Vec::new();
    inline_runs(content, Style::default(), &mut runs);
    spans_from_runs(&tidy(runs))
}

fn spans_from_runs(runs: &[Run]) -> Vec<RichTextSpan> {
    let mut at = 0;
    let mut spans = Vec::new();
    for run in runs {
        let start = at;
        at += run.text.len();
        if run.strong || run.emphasis || run.foreground.is_some() || run.background.is_some() {
            spans.push(RichTextSpan {
                start,
                end: at,
                presentation: TextPresentation {
                    foreground: run.foreground,
                    background: run.background,
                    strong: run.strong,
                    emphasis: run.emphasis,
                    ..Default::default()
                },
            });
        }
    }
    spans
}

fn plain(content: &[Inline]) -> String {
    let mut runs = Vec::new();
    inline_runs(content, Style::default(), &mut runs);
    let mut text = String::new();
    for run in runs {
        text.push_str(&run.text);
    }
    text
}

/// Cuts a document into pages.
///
/// `fits` answers whether a page made of these pieces fits the panel. It is
/// asked about candidate pages many times, so it must be deterministic: the
/// same pieces always get the same answer.
pub fn paginate(document: &Document, fits: impl FnMut(&[Piece]) -> bool) -> Layout {
    let (pieces, anchors) = pieces(document);
    paginate_pieces(pieces, &anchors, fits)
}

/// [`paginate`], from pieces already flattened.
pub fn paginate_pieces(
    pieces: Vec<Piece>,
    anchors: &[(String, usize)],
    mut fits: impl FnMut(&[Piece]) -> bool,
) -> Layout {
    let mut paginator = Paginator::new(pieces, anchors.to_vec());
    while paginator.next_page(&mut fits) {}
    paginator.into_layout()
}

/// Pagination a page at a time.
///
/// A long page costs hundreds of milliseconds to cut up even on the host, so
/// the browser makes the page being read and the one after it first, and the
/// rest while nobody is waiting. Pages come out exactly as [`paginate`] makes
/// them; only when they are made changes.
#[derive(Clone, Debug)]
pub struct Paginator {
    queue: std::collections::VecDeque<(usize, Piece)>,
    anchors: Vec<(String, usize)>,
    /// Page each original piece first appears on.
    starts: BTreeMap<usize, usize>,
    pages: Vec<Vec<Piece>>,
    truncated: bool,
    break_before: Option<usize>,
}

impl Paginator {
    #[must_use]
    pub fn new(pieces: Vec<Piece>, anchors: Vec<(String, usize)>) -> Self {
        Self {
            queue: pieces.into_iter().enumerate().collect(),
            anchors,
            starts: BTreeMap::new(),
            pages: Vec::new(),
            truncated: false,
            break_before: None,
        }
    }

    /// Flattens a document and starts paginating it.
    #[must_use]
    pub fn for_document(document: &Document) -> Self {
        let (pieces, anchors) = pieces(document);
        Self::new(pieces, anchors)
    }

    /// Pages made so far.
    #[must_use]
    pub fn pages(&self) -> &[Vec<Piece>] {
        &self.pages
    }

    /// Begin a fresh layout near a distant target. Keep source indices so
    /// history, headings and the scrollbar still refer to the whole document.
    pub fn start_at(&mut self, place: usize) {
        if self.pages.is_empty() {
            let remove = place.min(self.queue.len().saturating_sub(1));
            self.queue.drain(..remove);
        }
    }

    #[must_use]
    pub fn first_place(&self) -> usize {
        self.starts
            .first_key_value()
            .map_or_else(|| self.queue.front().map_or(0, |(i, _)| *i), |(&i, _)| i)
    }

    #[must_use]
    pub fn fragment_place(&self, fragment: &str) -> Option<usize> {
        self.anchors
            .iter()
            .find(|(name, _)| name == fragment)
            .map(|(_, place)| *place)
    }

    /// Last source piece, even before layout has reached the end. A
    /// scrollbar can target the document without paginating it up front.
    #[must_use]
    pub fn last_place(&self) -> usize {
        self.queue.back().map_or_else(
            || self.starts.last_key_value().map_or(0, |(&i, _)| i),
            |(i, _)| *i,
        )
    }

    /// Whether every page has been made.
    #[must_use]
    pub fn done(&self) -> bool {
        self.queue.is_empty() || self.truncated
    }

    /// Preserve a restored reading position as a page boundary after reflow.
    pub fn break_before_place(&mut self, place: usize) {
        self.break_before = Some(place);
    }

    /// Makes the next page. Returns false once there is nothing left to make.
    pub fn next_page(&mut self, fits: &mut impl FnMut(&[Piece]) -> bool) -> bool {
        // Hold the restored piece and everything after it out of this pass.
        // Once the prefix is consumed, the piece starts the following page.
        let split = self
            .break_before
            .and_then(|place| self.queue.iter().position(|(origin, _)| *origin >= place));
        let mut tail = match split {
            Some(0) => {
                self.break_before = None;
                None
            }
            Some(at) => Some(self.queue.split_off(at)),
            None => None,
        };
        let made = self.next_page_inner(fits);
        if let Some(tail) = tail.as_mut() {
            self.queue.append(tail);
        }
        made
    }

    fn next_page_inner(&mut self, fits: &mut impl FnMut(&[Piece]) -> bool) -> bool {
        if self.done() {
            return false;
        }
        if self.pages.len() >= MAX_PAGES {
            self.truncated = true;
            return false;
        }
        let mut page: Vec<Piece> = Vec::new();
        let mut origins: Vec<usize> = Vec::new();
        'fill: {
            // Take as many whole pieces as fit, found by galloping rather than
            // one at a time: every question lays out the whole candidate page.
            let whole = gallop(&page, &self.queue, fits);
            for _ in 0..whole {
                if let Some((origin, piece)) = self.queue.pop_front() {
                    page.push(piece);
                    origins.push(origin);
                }
            }
            let Some((origin, piece)) = self.queue.pop_front() else {
                break 'fill;
            };
            // A picture's fallback text is hidden after a successful
            // decode. Keep the pair on one page when possible so the
            // description cannot reappear after the next page turn.
            if page.len() > 1
                && matches!(page.last(), Some(Piece::Picture { link: None, .. }))
                && matches!(&piece, Piece::Note(text) if text.starts_with("Image: "))
            {
                if let (Some(picture), Some(from)) = (page.pop(), origins.pop()) {
                    self.queue.push_front((origin, piece));
                    self.queue.push_front((from, picture));
                    break 'fill;
                }
            }
            // Does not fit whole. Take as much of it as fits here.
            if let Some((head, tail)) = cut(&page, &piece, fits) {
                page.push(head);
                origins.push(origin);
                self.queue.push_front((origin, tail));
                break 'fill;
            }
            if page.is_empty() {
                // Nothing of it fits even on an empty page. Draw it alone and
                // let the toolkit clip it: a page that shows too little is
                // better than a loop that never ends or a piece that
                // disappears.
                page.push(piece);
                origins.push(origin);
                break 'fill;
            }
            // Keep a heading with what follows it, unless the heading is all
            // the page has.
            self.queue.push_front((origin, piece));
            while page.len() > 1 && page.last().is_some_and(Piece::is_heading) {
                if let (Some(heading), Some(from)) = (page.pop(), origins.pop()) {
                    self.queue.push_front((from, heading));
                }
            }
        }
        let index = self.pages.len();
        for origin in origins {
            self.starts.entry(origin).or_insert(index);
        }
        self.pages.push(page);
        true
    }

    /// Where `page` begins in the text: the first piece that starts on it,
    /// or the piece it continues. Kept instead of a page number, it finds
    /// the same place again after the pages are cut differently.
    #[must_use]
    pub fn place_of(&self, page: usize) -> Option<usize> {
        let first = self
            .starts
            .iter()
            .filter(|(_, &start)| start == page)
            .map(|(&origin, _)| origin)
            .min();
        first.or_else(|| {
            self.starts
                .iter()
                .filter(|(_, &start)| start < page)
                .map(|(&origin, _)| origin)
                .max()
        })
    }

    /// The page holding piece `place`, if that page has been made.
    #[must_use]
    pub fn page_of_place(&self, place: usize) -> Option<usize> {
        match self.starts.range(place..).next() {
            Some((_, &page)) => Some(page),
            None if self.done() => Some(self.pages.len().saturating_sub(1)),
            None => None,
        }
    }

    /// The page a fragment starts on, if that page has been made.
    #[must_use]
    pub fn page_of(&self, fragment: &str) -> Option<usize> {
        let (_, index) = self.anchors.iter().find(|(name, _)| name == fragment)?;
        match self.starts.range(*index..).next() {
            Some((_, &page)) => Some(page),
            None if self.done() => Some(self.pages.len().saturating_sub(1)),
            None => None,
        }
    }

    /// Whether the document has this fragment at all.
    #[must_use]
    pub fn has_fragment(&self, fragment: &str) -> bool {
        self.anchors.iter().any(|(name, _)| name == fragment)
    }

    #[must_use]
    pub fn into_layout(self) -> Layout {
        let mut layout = Layout {
            anchors: BTreeMap::new(),
            truncated: self.truncated,
            pages: Vec::new(),
        };
        for (anchor, _) in &self.anchors {
            if let Some(page) = self.page_of(anchor) {
                layout.anchors.entry(anchor.clone()).or_insert(page);
            }
        }
        layout.pages = self.pages;
        layout
    }
}

// Start with a short prefix of unusually long paragraphs. This is only a
// probe: when it fits, the panel still decides how much more it can hold.
const PROBE_BYTES: usize = 2048;

fn probe_end(piece: &Piece) -> Option<usize> {
    let boundary = |text: &str, mut at: usize| {
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let text = match piece {
        Piece::Prose(runs) => {
            let mut start = 0;
            for run in runs {
                if start + run.text.len() > PROBE_BYTES {
                    if run.formula.is_some() {
                        return (start != 0).then_some(start);
                    }
                    return Some(start + boundary(&run.text, PROBE_BYTES - start));
                }
                start += run.text.len();
            }
            return None;
        }
        Piece::Preformatted(text)
        | Piece::ColouredPreformatted { text, .. }
        | Piece::Quote { text, .. } => text,
        _ => return None,
    };
    (text.len() > PROBE_BYTES).then(|| boundary(text, PROBE_BYTES))
}

/// How many of the queue's leading pieces fit after `page`, all together.
fn gallop(
    page: &[Piece],
    queue: &std::collections::VecDeque<(usize, Piece)>,
    fits: &mut impl FnMut(&[Piece]) -> bool,
) -> usize {
    let mut try_count = |count: usize| {
        let mut candidate = page.to_vec();
        for (_, piece) in queue.iter().take(count) {
            if let Some(end) = probe_end(piece) {
                candidate.push(split_at(piece, end).0);
                if !fits(&candidate) {
                    return false;
                }
                candidate.pop();
            }
            candidate.push(piece.clone());
        }
        fits(&candidate)
    };
    // Largest count known to fit, and smallest known not to.
    let (mut good, mut bad) = (0_usize, None::<usize>);
    let mut step = 1_usize;
    while good < queue.len() {
        let next = (good + step).min(queue.len());
        if try_count(next) {
            good = next;
            step = step.saturating_mul(2);
        } else {
            bad = Some(next);
            break;
        }
    }
    let Some(mut bad) = bad else {
        return good;
    };
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if try_count(middle) {
            good = middle;
        } else {
            bad = middle;
        }
    }
    good
}

/// The largest leading part of `piece` that fits after `page`, and the rest.
fn cut(
    page: &[Piece],
    piece: &Piece,
    fits: &mut impl FnMut(&[Piece]) -> bool,
) -> Option<(Piece, Piece)> {
    let points = cut_points(piece);
    if points.is_empty() && !page.is_empty() {
        return None;
    }
    let try_at = |at: usize, fits: &mut dyn FnMut(&[Piece]) -> bool| {
        let (head, _) = split_at(piece, at);
        let mut candidate = page.to_vec();
        candidate.push(head);
        fits(&candidate)
    };
    let last_fit = |points: &[usize], fits: &mut dyn FnMut(&[Piece]) -> bool| {
        // Bracket the break before bisecting. Starting halfway through a
        // book-sized paragraph lays out thousands of lines on every turn.
        let mut low = 0;
        let mut high = points.partition_point(|&at| at <= PROBE_BYTES);
        while high < points.len() && try_at(points[high], fits) {
            low = high + 1;
            high = low.saturating_mul(2).min(points.len());
        }
        while low < high {
            let middle = low + (high - low) / 2;
            if try_at(points[middle], fits) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low.checked_sub(1).map(|i| points[i])
    };
    let at = last_fit(&points, fits).or_else(|| {
        // On an empty page only, split an oversized word at a character.
        if page.is_empty() {
            last_fit(&char_points(piece), fits)
        } else {
            None
        }
    })?;
    Some(split_at(piece, at))
}

fn text_of(piece: &Piece) -> Option<String> {
    match piece {
        Piece::Prose(runs) => Some(runs.iter().map(|run| run.text.as_str()).collect()),
        Piece::Quote { text, .. }
        | Piece::Preformatted(text)
        | Piece::ColouredPreformatted { text, .. } => Some(text.clone()),
        _ => None,
    }
}

// Both word and emergency character breaks must respect the same atomic
// ranges as the toolkit. The sorted break candidates need just one pass.
fn outside_formulae(piece: &Piece, mut points: Vec<usize>) -> Vec<usize> {
    let Piece::Prose(runs) = piece else {
        return points;
    };
    if !runs.iter().any(|r| r.formula.is_some()) {
        return points;
    }
    let mut start = 0;
    let mut ranges = runs
        .iter()
        .filter_map(|run| {
            let end = start + run.text.len();
            let range = start..end;
            start = end;
            run.formula.as_ref().map(|_| range)
        })
        .peekable();
    points.retain(|&at| {
        while ranges.peek().is_some_and(|range| range.end <= at) {
            ranges.next();
        }
        ranges.peek().is_none_or(|range| at <= range.start)
    });
    points
}

/// Places a piece may be cut, as offsets that leave both halves non-empty.
/// For tables, an offset is a row count.
fn cut_points(piece: &Piece) -> Vec<usize> {
    match piece {
        Piece::Table { rows, .. } => {
            let header = usize::from(rows.first().is_some_and(|row| row.header));
            (header + 1..rows.len()).collect()
        }
        Piece::Preformatted(text) | Piece::ColouredPreformatted { text, .. } => text
            .match_indices('\n')
            .map(|(at, _)| at + 1)
            .filter(|&at| at < text.len())
            .collect(),
        Piece::Prose(_) | Piece::Quote { .. } => {
            let text = text_of(piece).unwrap_or_default();
            let mut points = Vec::new();
            let mut previous_space = false;
            for (at, character) in text.char_indices() {
                let space = character.is_whitespace();
                if previous_space && !space && at > 0 {
                    points.push(at);
                }
                previous_space = space;
            }
            outside_formulae(piece, points)
        }
        _ => Vec::new(),
    }
}

fn char_points(piece: &Piece) -> Vec<usize> {
    let points = text_of(piece)
        .map(|text| {
            text.char_indices()
                .map(|(at, _)| at)
                .filter(|&at| at > 0)
                .collect()
        })
        .unwrap_or_default();
    outside_formulae(piece, points)
}

fn slice_spans(spans: &[RichTextSpan], start: usize, end: usize) -> Vec<RichTextSpan> {
    spans
        .iter()
        .filter_map(|span| {
            let from = span.start.max(start);
            let to = span.end.min(end);
            (from < to).then_some(RichTextSpan {
                start: from.saturating_sub(start),
                end: to.saturating_sub(start),
                presentation: span.presentation,
            })
        })
        .collect()
}

fn split_at(piece: &Piece, at: usize) -> (Piece, Piece) {
    match piece {
        Piece::Table { rows, links } => {
            let header = usize::from(rows.first().is_some_and(|row| row.header));
            let mut tail = rows[..header].to_vec();
            tail.extend(rows[at..].iter().cloned());
            let mut tail_links = links[..header].to_vec();
            tail_links.extend(links[at..].iter().cloned());
            (
                Piece::Table {
                    rows: rows[..at].to_vec(),
                    links: links[..at].to_vec(),
                },
                Piece::Table {
                    rows: tail,
                    links: tail_links,
                },
            )
        }
        // Only the line break that the cut itself ends is removed from the
        // head, so `head + "\n" + tail` is always the original text and a
        // blank line at the boundary is kept as the tail's first line.
        Piece::Preformatted(text) => (
            Piece::Preformatted(
                text[..at]
                    .strip_suffix('\n')
                    .unwrap_or(&text[..at])
                    .to_owned(),
            ),
            Piece::Preformatted(text[at..].to_owned()),
        ),
        Piece::ColouredPreformatted { text, spans } => {
            let head = text[..at].strip_suffix('\n').unwrap_or(&text[..at]);
            (
                Piece::ColouredPreformatted {
                    text: head.to_owned(),
                    spans: slice_spans(spans, 0, head.len()),
                },
                Piece::ColouredPreformatted {
                    text: text[at..].to_owned(),
                    spans: slice_spans(spans, at, text.len()),
                },
            )
        }
        // Both halves offer the quote's links: which half a link's words fell
        // in is not tracked, and a link offered twice is better than one lost.
        Piece::Quote {
            depth,
            text,
            spans,
            links,
        } => (
            Piece::Quote {
                depth: *depth,
                text: text[..at].trim_end().to_owned(),
                spans: slice_spans(spans, 0, text[..at].trim_end().len()),
                links: links.clone(),
            },
            Piece::Quote {
                depth: *depth,
                text: text[at..].to_owned(),
                spans: slice_spans(spans, at, text.len()),
                links: links.clone(),
            },
        ),
        Piece::Prose(runs) => {
            let mut head = Vec::new();
            let mut tail = Vec::new();
            let mut offset = 0;
            for run in runs {
                let end = offset + run.text.len();
                if end <= at {
                    head.push(run.clone());
                } else if offset >= at {
                    tail.push(run.clone());
                } else {
                    let split = at - offset;
                    head.push(Run {
                        text: run.text[..split].to_owned(),
                        ..run.clone()
                    });
                    tail.push(Run {
                        text: run.text[split..].to_owned(),
                        ..run.clone()
                    });
                }
                offset = end;
            }
            (Piece::Prose(tidy(head)), Piece::Prose(tidy(tail)))
        }
        other => (other.clone(), other.clone()),
    }
}

#[cfg(test)]
mod tests;

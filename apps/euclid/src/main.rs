//! Euclid: the first four books of the Elements, a step to a page, with the
//! figure above every step and the lines that step speaks of brought forward.
//!
//! A page of the printed book makes the reader look up and down between the
//! argument and a figure that shows all of it at once. Here the figure stays
//! where it is and changes with the words, which is the one thing this screen
//! does better than the paper it is copied from.

mod figure;
mod flow;
mod ink;
mod state;
mod text;

use figure::Figure;
use flow::Piece;
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Chrome, Context, DisplayMetrics, KoboApp, Orientation,
    ParagraphPresentation, PictureHandle, Position, RichTextSpan, RowLead, Screen, ScreenBuilder,
    StoreResult, TextPresentation, TilePicture,
};
use state::Saved;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::process::ExitCode;
use text::{Elements, Number, Set, FRONT};

const PLACE: &str = "place";
const BOOKS: [(&str, &str); 4] = [
    ("book-1", "Book I"),
    ("book-2", "Book II"),
    ("book-3", "Book III"),
    ("book-4", "Book IV"),
];
/// The share of the panel's height the figure is given, in hundredths. The
/// top bar takes a tenth and the longest usual step fits in what is left at
/// the size the reader comes with.
const FIGURE_SHARE: i32 = 46;
/// The same when the owner reads at the largest sizes, where the words need
/// the room more than the figure does.
const SMALLER_SHARE: i32 = 38;
const LARGE_TEXT: i32 = 130;
/// Citations followed one from another before the oldest is forgotten.
const TRAIL: usize = 32;

/// What is on the screen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    /// The propositions of a book, by the first one on the page.
    Contents {
        book: u16,
        first: usize,
    },
    /// A step of a proposition, from the letter its page opens on.
    Read {
        proposition: usize,
        step: usize,
        offset: usize,
    },
    /// What a proposition cites, or what cites it.
    Related {
        proposition: usize,
        used_by: bool,
        page: usize,
    },
    Groups {
        page: usize,
    },
    Front {
        group: usize,
        page: usize,
    },
}

/// How the record of the reader's place stands.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Store {
    #[default]
    Reading,
    /// It could not be read. Nothing is written over it until it can be.
    Unread,
    Ready,
    /// The last change did not reach the store.
    Unsaved,
}

/// The pages of one proposition as it was last measured.
struct Measured {
    proposition: usize,
    metrics: DisplayMetrics,
    banner: bool,
    pages: Vec<Piece>,
}

struct Shown {
    key: &'static str,
    marks: &'static str,
    picture: TilePicture,
}

struct Euclid {
    elements: Elements,
    figures: HashMap<&'static str, Figure>,
    read: BTreeSet<Number>,
    view: View,
    /// Where Back leads, nearest last. The list of propositions is under all
    /// of it and is not kept here.
    trail: Vec<View>,
    store: Store,
    menu: bool,
    /// A definition or axiom laid over the page that cites it.
    note: Option<&'static str>,
    measured: Option<Measured>,
    shown: Option<Shown>,
    /// The pages the last list or group was cut into.
    page_count: usize,
    /// What the store was last given, so that a page that changes nothing
    /// worth keeping writes nothing.
    kept: Vec<u8>,
}

impl Default for Euclid {
    fn default() -> Self {
        Self {
            elements: Elements::read(),
            figures: figure::read(),
            read: BTreeSet::new(),
            view: View::Contents { book: 1, first: 0 },
            trail: Vec::new(),
            store: Store::default(),
            menu: false,
            note: None,
            measured: None,
            shown: None,
            page_count: 1,
            kept: Vec::new(),
        }
    }
}

fn fits(metrics: &DisplayMetrics, screen: &Screen) -> bool {
    let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
    screen.diagnostics(metrics, &chrome).issues.is_empty()
}

fn position(page: usize) -> u16 {
    u16::try_from(page).unwrap_or(u16::MAX)
}

/// The figure's place on this panel: how many millimetres tall, and its size
/// in dots. It is drawn at exactly that size, so nothing is scaled after.
fn figure_box(metrics: &DisplayMetrics) -> (u16, u32, u32) {
    let share = if metrics.text_scale.percent() > LARGE_TEXT {
        SMALLER_SHARE
    } else {
        FIGURE_SHARE
    };
    let tall = metrics.height * 254 / metrics.pixels_per_inch.max(1) * share / 1000;
    let mm = u16::try_from(tall.clamp(30, 120)).unwrap_or(30);
    let dots = |length: i32| u32::try_from(length.max(1)).unwrap_or(1);
    (
        mm,
        dots(metrics.content_width()),
        dots(metrics.tenth_mm(i32::from(mm) * 10)),
    )
}

/// Sets a text behind an opening in bold, with its italics and its citations.
fn prose(builder: ScreenBuilder, opening: Option<&str>, set: &Set, space: u16) -> ScreenBuilder {
    let mut text = String::new();
    let mut spans = Vec::new();
    if let Some(opening) = opening {
        text.push_str(opening);
        spans.push(RichTextSpan {
            start: 0,
            end: text.len(),
            presentation: TextPresentation {
                strong: true,
                ..TextPresentation::default()
            },
        });
        text.push(' ');
    }
    let moved = text.len();
    text.push_str(set.text.trim_end());
    spans.extend(set.italics.iter().map(|&(start, end)| RichTextSpan {
        start: start + moved,
        end: (end + moved).min(text.len()),
        presentation: TextPresentation {
            emphasis: true,
            ..TextPresentation::default()
        },
    }));
    let links = set
        .links
        .iter()
        .map(|link| (cite(link.target), link.start + moved, link.end + moved))
        .collect::<Vec<_>>();
    let paragraph = ParagraphPresentation {
        margin_after_em: space,
        ..ParagraphPresentation::PLAIN
    };
    builder.rich_text_linking(text, spans, paragraph, links)
}

/// A clamped title without the half word its cut may leave.
fn whole_words(title: String) -> String {
    match title.strip_suffix('\u{2026}') {
        Some(cut) => {
            let end = cut.rfind(' ').unwrap_or(cut.len());
            format!("{}\u{2026}", cut[..end].trim_end_matches([',', ';', ' ']))
        }
        None => title,
    }
}

/// The number at the end of a label such as "Book IV".
fn number_of(label: &'static str) -> &'static str {
    label.rsplit(' ').next().unwrap_or(label)
}

fn cite(target: &str) -> String {
    format!("cite-{}", target.to_ascii_lowercase())
}

impl Euclid {
    fn banner(&self) -> Option<(&'static str, &'static str, &'static str)> {
        match self.store {
            Store::Unread => Some(("Your place could not be read.", "retry-load", "Try again")),
            Store::Unsaved => Some(("Your place was not saved.", "retry-save", "Retry saving")),
            Store::Reading | Store::Ready => None,
        }
    }

    fn with_banner(&self, builder: ScreenBuilder) -> ScreenBuilder {
        match self.banner() {
            Some((words, action, label)) => builder
                .banner(BannerLevel::Attention, words)
                .banner_action(action, label),
            None => builder,
        }
    }

    // The list of propositions.

    fn in_book(&self, book: u16) -> Range<usize> {
        let all = &self.elements.propositions;
        let first = all.partition_point(|one| one.number.book < book);
        first..all.partition_point(|one| one.number.book <= book)
    }

    fn contents_screen(
        &self,
        metrics: &DisplayMetrics,
        book: u16,
        rows: &[(usize, String)],
        page: (usize, usize),
    ) -> Screen {
        // Where the largest text leaves no room for the word four times over,
        // the title says it once and the tabs keep their numbers.
        let whole = metrics.nav_labels_fit(&BOOKS.map(|(_, label)| label));
        let tabs = BOOKS.map(|(name, label)| {
            let label = if whole { label } else { number_of(label) };
            (name, label)
        });
        let title = if whole {
            "Euclid"
        } else {
            BOOKS[usize::from(book - 1)].1
        };
        let builder = ScreenBuilder::new("contents")
            .top_bar(title)
            .top_bar_action("groups", "Definitions");
        self.with_banner(builder)
            .rows_with_trailing(rows.iter().map(|(index, title)| {
                let number = self.elements.propositions[*index].number;
                (
                    format!("open-{}", number.key()),
                    title.clone(),
                    String::new(),
                    RowLead::Number(number.at),
                    self.read_word(number),
                )
            }))
            .nav_bar(usize::from(book - 1), tabs)
            .page_turns("previous", "next")
            .page_position(position(page.0 + 1), position(page.1))
            .build()
    }

    fn read_word(&self, number: Number) -> &'static str {
        if self.read.contains(&number) {
            "Read"
        } else {
            ""
        }
    }

    fn contents_pages(&self, context: &Context, book: u16) -> Vec<Vec<(usize, String)>> {
        let range = self.in_book(book);
        let rows = range
            .clone()
            .map(|index| {
                let summary = self.elements.propositions[index].summary();
                let read = self.read_word(self.elements.propositions[index].number);
                (
                    index,
                    whole_words(context.clamped_row_beside(&summary, read, 3, true)),
                )
            })
            .collect::<Vec<_>>();
        if self.banner().is_some() {
            let metrics = context.metrics();
            return flow::rows(rows.len(), &|run| {
                fits(
                    &metrics,
                    &self.contents_screen(&metrics, book, &rows[run], (98, 99)),
                )
            })
            .into_iter()
            .map(|run| rows[run].to_vec())
            .collect();
        }
        let measured = rows
            .iter()
            .map(|(index, title)| {
                let number = self.elements.propositions[*index].number;
                (title.as_str(), "", self.read_word(number))
            })
            .collect::<Vec<_>>();
        let highest = position(range.len());
        context
            .paginate_ranked_rows_with_trailing(&measured, true, highest, Position::AtTheFoot)
            .into_iter()
            .map(|page| page.into_iter().map(|row| rows[row].clone()).collect())
            .collect()
    }

    // A proposition.

    fn menu_items(&self, proposition: usize, step: usize) -> Vec<(&'static str, &'static str)> {
        let mut items = Vec::new();
        if step > 0 {
            items.push(("statement", "Back to the statement"));
        }
        items.push(("related", "Related propositions"));
        items.push(("groups", "Definitions and axioms"));
        let number = self.elements.propositions[proposition].number;
        items.push(if self.read.contains(&number) {
            ("mark-unread", "Mark as not read")
        } else {
            ("mark-read", "Mark as read")
        });
        items
    }

    fn step_screen(
        &self,
        proposition: usize,
        piece: Piece,
        page: (usize, usize),
        picture: Option<(TilePicture, u16)>,
        overlays: bool,
    ) -> Screen {
        let whole = &self.elements.propositions[proposition];
        let builder = ScreenBuilder::new("step")
            .top_bar(whole.number.title())
            .top_bar_overflow(
                "more",
                overlays && self.menu,
                self.menu_items(proposition, piece.item),
            )
            .reading(true)
            .without_accent()
            .owns_back(true);
        let mut builder = self.with_banner(builder);
        if let Some((picture, mm)) = picture {
            builder = builder.unframed_picture(picture, mm);
        }
        let set = Set::new(whole.steps[piece.item].words).part(piece.start, piece.end);
        let opening = (piece.start == 0)
            .then(|| whole.opening(piece.item))
            .flatten();
        builder = prose(builder, opening.as_deref(), &set, 0)
            .page_turns("previous", "next")
            .page_position(position(page.0 + 1), position(page.1));
        if let Some((title, words)) = self
            .note
            .filter(|_| overlays)
            .and_then(|target| self.elements.cited(target))
        {
            builder = builder.modal(title, |sheet| prose(sheet, None, &words, 0));
        }
        builder.build()
    }

    /// Cuts a proposition into pages, one step or part of a step to each.
    fn measure(&mut self, context: &Context, proposition: usize) -> &[Piece] {
        let metrics = context.metrics();
        let banner = self.banner().is_some();
        let known = self.measured.as_ref().is_some_and(|known| {
            known.proposition == proposition && known.metrics == metrics && known.banner == banner
        });
        if !known {
            let (mm, wide, tall) = figure_box(&metrics);
            let picture = TilePicture::new(PictureHandle::typeset(1), wide, tall);
            let mut pages = Vec::new();
            for (item, step) in self.elements.propositions[proposition]
                .steps
                .iter()
                .enumerate()
            {
                let here = |piece: &Piece| Piece { item, ..*piece };
                let texts = [Set::new(step.words)];
                let cut = flow::pages(&texts, &|page| {
                    let screen = self.step_screen(
                        proposition,
                        here(&page[0]),
                        (98, 99),
                        Some((picture, mm)),
                        false,
                    );
                    fits(&metrics, &screen)
                });
                pages.extend(cut.iter().flatten().map(here));
            }
            self.measured = Some(Measured {
                proposition,
                metrics,
                banner,
                pages,
            });
        }
        self.measured
            .as_ref()
            .map_or(&[][..], |known| known.pages.as_slice())
    }

    fn page_of(pages: &[Piece], step: usize, offset: usize) -> usize {
        pages
            .iter()
            .rposition(|piece| (piece.item, piece.start) <= (step, offset))
            .unwrap_or(0)
    }

    /// Draws the figure for a step, unless it is the one already there.
    fn picture(
        &mut self,
        context: &mut Context,
        proposition: usize,
        step: usize,
    ) -> Option<(TilePicture, u16)> {
        let metrics = context.metrics();
        let (mm, wide, tall) = figure_box(&metrics);
        let step = self.elements.propositions[proposition].steps[step];
        if let Some(shown) = &self.shown {
            if (shown.key, shown.marks) == (step.figure, step.marks)
                && shown.picture.source == (wide, tall)
            {
                return Some((shown.picture, mm));
            }
        }
        #[allow(clippy::cast_precision_loss)]
        let per_mm = metrics.pixels_per_inch as f32 / 25.4;
        let grey = self.figures.get(step.figure)?.draw(
            step.marks,
            usize::try_from(wide).ok()?,
            usize::try_from(tall).ok()?,
            per_mm,
        );
        // The old figure stays until the new page is on the panel, so the two
        // take turns under two names.
        let handle = match &self.shown {
            Some(shown) if shown.picture.handle == PictureHandle::typeset(1) => {
                PictureHandle::typeset(2)
            }
            _ => PictureHandle::typeset(1),
        };
        let picture = context.put_picture(handle, wide, tall, grey)?;
        self.shown = Some(Shown {
            key: step.figure,
            marks: step.marks,
            picture,
        });
        Some((picture, mm))
    }

    // What a proposition leans on, and what leans on it.

    fn related_screen(
        &self,
        proposition: usize,
        used_by: bool,
        rows: &[(usize, String)],
        page: (usize, usize),
    ) -> Screen {
        let builder = ScreenBuilder::new("related")
            .top_bar(self.elements.propositions[proposition].number.title())
            .owns_back(true);
        let builder = self.with_banner(builder).segmented(
            usize::from(used_by),
            [("uses", "Cites"), ("used-by", "Cited by")],
        );
        if rows.is_empty() {
            return builder
                .text(if used_by {
                    "No later proposition of Books I to IV cites this one."
                } else {
                    "This proposition cites no earlier one."
                })
                .build();
        }
        builder
            .rows_with_trailing(rows.iter().map(|(index, title)| {
                let number = self.elements.propositions[*index].number;
                (
                    format!("open-{}", number.key()),
                    title.clone(),
                    String::new(),
                    RowLead::Number(number.at),
                    BOOKS[usize::from(number.book - 1)].1,
                )
            }))
            .page_turns("previous", "next")
            .page_position(position(page.0 + 1), position(page.1))
            .build()
    }

    fn related_pages(
        &self,
        context: &Context,
        proposition: usize,
        used_by: bool,
    ) -> Vec<Vec<(usize, String)>> {
        let whole = &self.elements.propositions[proposition];
        let related = if used_by {
            self.elements.used_by(whole.number)
        } else {
            whole
                .uses()
                .into_iter()
                .filter_map(|number| self.elements.find(number))
                .collect()
        };
        let rows = related
            .into_iter()
            .map(|index| {
                let summary = self.elements.propositions[index].summary();
                let book = BOOKS[usize::from(self.elements.propositions[index].number.book - 1)].1;
                (
                    index,
                    whole_words(context.clamped_row_beside(&summary, book, 3, false)),
                )
            })
            .collect::<Vec<_>>();
        let metrics = context.metrics();
        flow::rows(rows.len(), &|run| {
            let screen = self.related_screen(proposition, used_by, &rows[run], (98, 99));
            fits(&metrics, &screen)
        })
        .into_iter()
        .map(|run| rows[run].to_vec())
        .collect()
    }

    // The definitions, postulates and axioms.

    fn entries(&self, group: usize) -> Vec<(&'static str, Set)> {
        let prefix = FRONT[group].1;
        self.elements
            .front
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|&(key, words)| (key, Set::new(words)))
            .collect()
    }

    fn groups_screen(&self, groups: Range<usize>, page: (usize, usize)) -> Screen {
        let builder = ScreenBuilder::new("groups")
            .top_bar("Definitions and axioms")
            .owns_back(true);
        let builder = self
            .with_banner(builder)
            .rows_with_trailing(groups.map(|group| {
                (
                    format!("group-{group}"),
                    FRONT[group].0.to_owned(),
                    String::new(),
                    RowLead::Icon(kobo_sdk::Glyph::Note),
                    self.entries(group).len().to_string(),
                )
            }));
        // The six stand on one page at every size but the largest.
        if page.1 < 2 {
            return builder.build();
        }
        builder
            .page_turns("previous", "next")
            .page_position(position(page.0 + 1), position(page.1))
            .build()
    }

    fn groups_pages(&self, metrics: &DisplayMetrics) -> Vec<Range<usize>> {
        let whole = 0..FRONT.len();
        if fits(metrics, &self.groups_screen(whole.clone(), (0, 1))) {
            return vec![whole];
        }
        flow::rows(FRONT.len(), &|groups| {
            fits(metrics, &self.groups_screen(groups, (8, 9)))
        })
    }

    fn front_screen(
        &self,
        group: usize,
        entries: &[(&'static str, Set)],
        pieces: &[Piece],
        page: (usize, usize),
    ) -> Screen {
        let builder = ScreenBuilder::new("front")
            .top_bar(FRONT[group].0)
            .reading(true)
            .without_accent()
            .owns_back(true);
        let mut builder = self.with_banner(builder);
        for piece in pieces {
            let (key, set) = &entries[piece.item];
            let opening = (piece.start == 0)
                .then(|| text::entry_number(key))
                .flatten();
            let part = set.part(piece.start, piece.end);
            builder = prose(builder, opening.as_deref(), &part, 50);
        }
        builder
            .page_turns("previous", "next")
            .page_position(position(page.0 + 1), position(page.1))
            .build()
    }

    fn front_pages(&self, context: &Context, group: usize) -> Vec<Vec<Piece>> {
        let entries = self.entries(group);
        let texts = entries
            .iter()
            .map(|(_, set)| set.clone())
            .collect::<Vec<_>>();
        let metrics = context.metrics();
        flow::pages(&texts, &|pieces| {
            fits(
                &metrics,
                &self.front_screen(group, &entries, pieces, (98, 99)),
            )
        })
    }

    // Showing and moving.

    fn show(&mut self, context: &mut Context) {
        let screen = match self.view {
            View::Contents { book, first } => {
                let pages = self.contents_pages(context, book);
                let page = pages
                    .iter()
                    .position(|page| page.iter().any(|(index, _)| *index >= first))
                    .unwrap_or(0);
                self.page_count = pages.len();
                let rows = pages.get(page).map_or(&[][..], Vec::as_slice);
                self.contents_screen(&context.metrics(), book, rows, (page, pages.len()))
            }
            View::Read {
                proposition,
                step,
                offset,
            } => {
                let pages = self.measure(context, proposition).to_vec();
                let page = Self::page_of(&pages, step, offset);
                let Some(&piece) = pages.get(page) else {
                    return;
                };
                let picture = self.picture(context, proposition, piece.item);
                let at = (page, pages.len());
                let mut screen = self.step_screen(proposition, piece, at, picture, true);
                if self.note.is_some() && !fits(&context.metrics(), &screen) {
                    // At the largest sizes a long definition needs a page of
                    // its own, and Back returns from it to this step.
                    if let Some(target) = self.note.take() {
                        if let Some(front) = self.front_with(context, target) {
                            self.go(front);
                            self.show(context);
                            return;
                        }
                    }
                    screen = self.step_screen(proposition, piece, at, picture, true);
                }
                screen
            }
            View::Related {
                proposition,
                used_by,
                page,
            } => {
                let pages = self.related_pages(context, proposition, used_by);
                self.page_count = pages.len();
                let page = page.min(pages.len().saturating_sub(1));
                let rows = pages.get(page).map_or(&[][..], Vec::as_slice);
                self.related_screen(proposition, used_by, rows, (page, pages.len()))
            }
            View::Groups { page } => {
                let pages = self.groups_pages(&context.metrics());
                self.page_count = pages.len();
                let page = page.min(pages.len().saturating_sub(1));
                self.groups_screen(pages[page].clone(), (page, pages.len()))
            }
            View::Front { group, page } => {
                let pages = self.front_pages(context, group);
                self.page_count = pages.len();
                let page = page.min(pages.len().saturating_sub(1));
                let pieces = pages.get(page).map_or(&[][..], Vec::as_slice);
                self.front_screen(group, &self.entries(group), pieces, (page, pages.len()))
            }
        };
        context.set_screen(screen);
    }

    /// The page of the front matter an entry is printed on.
    fn front_with(&self, context: &Context, target: &str) -> Option<View> {
        let group = FRONT
            .iter()
            .position(|(_, prefix)| target.starts_with(prefix))?;
        let entry = self
            .entries(group)
            .iter()
            .position(|(key, _)| *key == target)?;
        let page = self
            .front_pages(context, group)
            .iter()
            .position(|page| page.iter().any(|piece| piece.item == entry))?;
        Some(View::Front { group, page })
    }

    fn go(&mut self, view: View) {
        if self.trail.len() == TRAIL {
            self.trail.remove(0);
        }
        self.trail.push(self.view);
        self.view = view;
        self.menu = false;
        self.note = None;
    }

    fn open(&mut self, proposition: usize) {
        self.go(View::Read {
            proposition,
            step: 0,
            offset: 0,
        });
    }

    /// The book's list, opened at the page that holds a proposition.
    fn contents_at(&self, proposition: usize) -> View {
        View::Contents {
            book: self.elements.propositions[proposition].number.book,
            first: proposition,
        }
    }

    /// Follows Back. False when there is nowhere left in here to go.
    fn back(&mut self) -> bool {
        if self.menu || self.note.is_some() {
            self.menu = false;
            self.note = None;
            return true;
        }
        if let Some(view) = self.trail.pop() {
            // The list is kept on the page of whatever was read last.
            self.view = match (view, self.view) {
                (View::Contents { .. }, View::Read { proposition, .. }) => {
                    self.contents_at(proposition)
                }
                _ => view,
            };
            return true;
        }
        match self.view {
            View::Contents { .. } => false,
            View::Read { proposition, .. } | View::Related { proposition, .. } => {
                self.view = self.contents_at(proposition);
                true
            }
            View::Groups { .. } | View::Front { .. } => {
                self.view = View::Contents { book: 1, first: 0 };
                true
            }
        }
    }

    fn turn(&mut self, context: &mut Context, forward: bool) {
        self.menu = false;
        self.note = None;
        let step_to = |page: usize, count: usize| {
            if forward {
                (page + 1 < count).then_some(page + 1)
            } else {
                page.checked_sub(1)
            }
        };
        match self.view {
            View::Contents { book, first } => {
                let pages = self.contents_pages(context, book);
                let page = pages
                    .iter()
                    .position(|page| page.iter().any(|(index, _)| *index >= first))
                    .unwrap_or(0);
                let first = step_to(page, pages.len())
                    .and_then(|page| pages.get(page))
                    .and_then(|page| page.first());
                let Some(&(first, _)) = first else { return };
                self.view = View::Contents { book, first };
            }
            View::Read {
                proposition,
                step,
                offset,
            } => {
                let pages = self.measure(context, proposition).to_vec();
                let page = Self::page_of(&pages, step, offset);
                if let Some(page) = step_to(page, pages.len()) {
                    self.view = View::Read {
                        proposition,
                        step: pages[page].item,
                        offset: pages[page].start,
                    };
                } else if forward && proposition + 1 < self.elements.propositions.len() {
                    self.view = View::Read {
                        proposition: proposition + 1,
                        step: 0,
                        offset: 0,
                    };
                } else if !forward && proposition > 0 {
                    let last = self.measure(context, proposition - 1).last().copied();
                    let Some(last) = last else { return };
                    self.view = View::Read {
                        proposition: proposition - 1,
                        step: last.item,
                        offset: last.start,
                    };
                } else {
                    return;
                }
                self.finish(context);
            }
            View::Related {
                proposition,
                used_by,
                page,
            } => {
                let Some(page) = step_to(page, self.page_count) else {
                    return;
                };
                self.view = View::Related {
                    proposition,
                    used_by,
                    page,
                };
            }
            View::Groups { page } => {
                let Some(page) = step_to(page, self.page_count) else {
                    return;
                };
                self.view = View::Groups { page };
            }
            View::Front { group, page } => {
                let Some(page) = step_to(page, self.page_count) else {
                    return;
                };
                self.view = View::Front { group, page };
            }
        }
        self.save(context);
        self.show(context);
    }

    /// A proposition counts as read when its last page is reached.
    fn finish(&mut self, context: &Context) {
        if let View::Read {
            proposition,
            step,
            offset,
        } = self.view
        {
            let pages = self.measure(context, proposition);
            if Self::page_of(pages, step, offset) + 1 == pages.len() {
                self.read
                    .insert(self.elements.propositions[proposition].number);
            }
        }
    }

    fn save(&mut self, context: &mut Context) {
        // Until the old record has been read, writing would lose it.
        if matches!(self.store, Store::Reading | Store::Unread) {
            return;
        }
        let number = |index: usize| self.elements.propositions[index].number;
        let read = |view: &View| match *view {
            View::Read {
                proposition, step, ..
            } => Some((number(proposition), step)),
            _ => None,
        };
        let list = match self.view {
            View::Contents { first, .. } => Some(number(first)),
            _ => None,
        };
        let saved = Saved {
            at: match list {
                Some(_) => None,
                None => read(&self.view).or_else(|| self.trail.iter().rev().find_map(read)),
            },
            list,
            read: self.read.clone(),
        };
        let bytes = saved.encode();
        if bytes != self.kept {
            context.store().save(PLACE, bytes.clone());
            self.kept = bytes;
        }
    }

    fn restore(&mut self, saved: Saved) {
        self.read.extend(saved.read);
        // Somebody who has already opened a proposition is left where they
        // are.
        if self.view != (View::Contents { book: 1, first: 0 }) || !self.trail.is_empty() {
            return;
        }
        let place = saved
            .at
            .and_then(|(number, step)| Some((self.elements.find(number)?, step)));
        if let Some((proposition, step)) = place {
            let last = self.elements.propositions[proposition].steps.len() - 1;
            self.view = View::Read {
                proposition,
                step: step.min(last),
                offset: 0,
            };
        } else if let Some(first) = saved.list.and_then(|number| self.elements.find(number)) {
            self.view = self.contents_at(first);
        }
    }

    /// Follows a citation that is on the page.
    fn follow(&mut self, action: ActionId) -> bool {
        let words = match self.view {
            View::Read {
                proposition, step, ..
            } => self.elements.propositions[proposition].steps[step].words,
            _ => return false,
        };
        let cited = Set::new(words)
            .links
            .into_iter()
            .map(|link| link.target)
            .find(|target| action_id(&cite(target)) == action);
        let Some(target) = cited else { return false };
        match Number::parse(target).and_then(|number| self.elements.find(number)) {
            Some(proposition) => self.open(proposition),
            None => self.note = Some(target),
        }
        true
    }

    fn named(&mut self, context: &mut Context, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        if is("more") {
            self.menu = !self.menu;
            self.note = None;
        } else if is("groups") {
            self.go(View::Groups { page: 0 });
        } else if is("retry-load") {
            self.store = Store::Reading;
            context.store().load(PLACE);
        } else if is("retry-save") {
            self.store = Store::Ready;
            self.kept.clear();
        } else if let Some(book) = BOOKS.iter().position(|(name, _)| is(name)) {
            let book = position(book + 1);
            self.view = View::Contents {
                book,
                first: self.in_book(book).start,
            };
        } else if let Some(group) = (0..FRONT.len()).find(|group| is(&format!("group-{group}"))) {
            self.go(View::Front { group, page: 0 });
        } else if let Some(proposition) = self
            .elements
            .propositions
            .iter()
            .position(|one| is(&format!("open-{}", one.number.key())))
        {
            self.open(proposition);
        } else {
            return self.in_proposition(action);
        }
        true
    }

    /// The controls that belong to the proposition on the screen.
    fn in_proposition(&mut self, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        let (View::Read { proposition, .. } | View::Related { proposition, .. }) = self.view else {
            return false;
        };
        let number = self.elements.propositions[proposition].number;
        let related = |used_by| View::Related {
            proposition,
            used_by,
            page: 0,
        };
        if is("uses") {
            self.view = related(false);
        } else if is("used-by") {
            self.view = related(true);
        } else if is("related") {
            self.go(related(false));
        } else if is("statement") {
            self.menu = false;
            self.view = View::Read {
                proposition,
                step: 0,
                offset: 0,
            };
        } else if is("mark-read") {
            self.menu = false;
            self.read.insert(number);
        } else if is("mark-unread") {
            self.menu = false;
            self.read.remove(&number);
        } else {
            return self.follow(action);
        }
        true
    }
}

impl KoboApp for Euclid {
    fn on_start(&mut self, context: &mut Context) {
        context.set_orientation(Orientation::Portrait);
        context.store().load(PLACE);
        self.show(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != PLACE || self.store != Store::Reading {
            return;
        }
        match result {
            StoreResult::Loaded { value, .. } => {
                self.store = Store::Ready;
                let saved = value.as_deref().map(Saved::decode).unwrap_or_default();
                if saved == Saved::default() {
                    return;
                }
                self.restore(saved);
            }
            StoreResult::Denied(_) => self.store = Store::Unread,
            _ => return,
        }
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != PLACE {
            return;
        }
        let store = match result {
            StoreResult::Saved { .. } => Store::Ready,
            StoreResult::Denied(_) => {
                self.kept.clear();
                Store::Unsaved
            }
            _ => return,
        };
        if self.store != store {
            self.store = store;
            self.show(context);
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        self.turn(context, forward);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            if self.back() {
                self.save(context);
                self.show(context);
            } else {
                context.exit();
            }
        } else if action == action_id("next") {
            self.turn(context, true);
        } else if action == action_id("previous") {
            self.turn(context, false);
        } else if self.named(context, action) {
            self.save(context);
            self.show(context);
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("euclid", Euclid::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-euclid: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;

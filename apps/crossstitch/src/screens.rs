//! What each screen shows.

use crate::chart::{Chart, Thread};
use crate::draw::{self, Canvas, Grid, Look, Strip};
use crate::library::{count, share, stitches, Entry, SAMPLE};
use crate::progress::{by_thread, in_block};
use crate::sides::{self, Part};
use crate::{App, Beside, Open, BLOCK, KEY, PART, WHOLE};
use kobo_sdk::{
    action_id, drawable, ActionId, BannerLevel, Chrome, Context, DisplayMetrics, Glyph,
    PictureHandle, PictureLink, RowLead, Screen, ScreenBuilder, TilePicture, MAX_ROWS,
};

const CHART: PictureHandle = PictureHandle(1);
/// The key's signs and the list's small pictures each have a run of handles
/// of their own, one a row.
const SIGNS: u32 = 100;
const LOOKS: u32 = 300;
/// How the chart on screen is laid out, to read a tap by.
pub enum Drawn {
    Whole { scale: u16 },
    Part { grid: Grid },
    Block { grid: Grid, strip: Strip },
}

/// The chart cut into the pages of the middle view.
pub struct Parts {
    /// Blocks across and down one part, and across and down the chart.
    blocks: (u16, u16),
    chart: (u16, u16),
}

impl Parts {
    pub fn of(chart: &Chart, grid: &Grid) -> Self {
        Self {
            blocks: ((grid.across / 10).max(1), (grid.down / 10).max(1)),
            chart: chart.blocks(),
        }
    }

    fn across(&self) -> u16 {
        self.chart.0.div_ceil(self.blocks.0)
    }

    pub fn count(&self) -> usize {
        usize::from(self.across()) * usize::from(self.chart.1.div_ceil(self.blocks.1))
    }

    /// The part a block is in.
    pub fn at(&self, block: (u16, u16)) -> usize {
        usize::from(block.1 / self.blocks.1) * usize::from(self.across())
            + usize::from(block.0 / self.blocks.0)
    }

    pub fn first_block(&self, part: usize) -> (u16, u16) {
        let across = usize::from(self.across());
        (
            u16::try_from(part % across).unwrap_or(0) * self.blocks.0,
            u16::try_from(part / across).unwrap_or(0) * self.blocks.1,
        )
    }
}

/// How many pixels square a row's picture is.
pub fn look_side(context: &Context) -> u16 {
    pixels(context.metrics().touch_target_default())
}

fn pixels(length: i32) -> u16 {
    u16::try_from(length.max(1)).unwrap_or(1)
}

fn short(number: usize) -> u16 {
    u16::try_from(number).unwrap_or(u16::MAX)
}

/// The room left for a picture on a screen, wide and tall. `build` makes the
/// screen round whatever picture it is given.
fn room(metrics: &DisplayMetrics, build: impl Fn(TilePicture) -> Screen) -> (i32, i32) {
    let layout =
        build(TilePicture::new(CHART, 100, 1)).layout_with(metrics, &Chrome::measuring(true));
    (
        metrics.content_width(),
        // Clear of the bar below, and of what rounding takes.
        layout.content.height - layout.content_used() - metrics.tenth_mm(15),
    )
}

/// Cuts rows into pages by laying them out, `prefix` and all.
///
/// The rows here lead with a picture, which leaves their words less width
/// than the paginators that count on an icon allow for.
fn pages(
    metrics: &DisplayMetrics,
    prefix: &ScreenBuilder,
    rows: &[(String, String, String, RowLead)],
) -> Vec<Vec<usize>> {
    let mut pages = Vec::new();
    let mut start = 0;
    while start < rows.len() {
        let end = (start + MAX_ROWS).min(rows.len());
        let layout = prefix
            .clone()
            .page_turns("page-previous", "page-next")
            .page_position(1, 2)
            .rows(rows[start..end].iter().cloned())
            .build()
            .layout_with(metrics, &Chrome::measuring(true));
        let foot = layout.content.y + layout.content.height;
        let fit = rows[start..end]
            .iter()
            .take_while(|row| {
                layout
                    .rect_of_action(action_id(&row.0))
                    .is_some_and(|rect| rect.y + rect.height <= foot)
            })
            .count()
            .max(1);
        pages.push((start..start + fit).collect());
        start += fit;
    }
    pages
}

/// The screen for a list that could not be read.
pub fn unread() -> Screen {
    ScreenBuilder::new("crossstitch-unread")
        .top_bar("Cross Stitch")
        .heading("Your charts could not be read")
        .text("Nothing has been changed. Try again, or close Cross Stitch and open it once more.")
        .primary_button("retry", "Try again")
        .build()
}

impl App {
    pub(crate) fn screen(&mut self, context: &mut Context) -> Screen {
        self.drawn = None;
        if let Some(opening) = &self.opening {
            return ScreenBuilder::new("crossstitch-opening")
                .top_bar("Cross Stitch")
                .activity(format!("Opening {}", drawable(&opening.title)), None)
                .build();
        }
        if self.library.is_none() {
            return unread();
        }
        match (self.beside, self.open.as_ref().map(|open| open.place.view)) {
            (Beside::Adding, None) => self.adding_screen(&context.metrics()),
            (_, None) => self.list_screen(context),
            (Beside::About, Some(_)) => self.about_screen(&context.metrics()),
            (_, Some(PART)) => self.part_screen(context),
            (_, Some(KEY)) => self.key_screen(context),
            (_, Some(BLOCK)) => self.block_screen(context),
            (_, Some(_)) => self.whole_screen(context),
        }
    }

    fn list_screen(&mut self, context: &mut Context) -> Screen {
        let mut prefix = ScreenBuilder::new("crossstitch-charts")
            .top_bar("Cross Stitch")
            .top_bar_action("add-chart", "Add");
        if let Some(trouble) = &self.trouble {
            prefix = prefix.banner(BannerLevel::Attention, drawable(trouble).into_owned());
        }
        if let Some(title) = &self.removed {
            prefix = prefix
                .banner(BannerLevel::Info, format!("Removed {}.", drawable(title)))
                .banner_action("put-back", "Undo");
        }
        if let Some((title, percent)) = &self.coming {
            prefix = prefix.activity(format!("Adding {}", drawable(title)), Some(*percent));
        }
        let Some(library) = &self.library else {
            return unread();
        };
        if library.charts.is_empty() {
            return prefix
                .heading("No charts")
                .text("Send an OXS chart or a picture from your computer:")
                .command("kobo send FILE --to crossstitch")
                .outlined_button("sample", "Use the sample chart")
                .build();
        }
        let rows: Vec<(String, String, String, RowLead)> = library
            .charts
            .iter()
            .map(|entry| self.list_row(context, entry))
            .collect();
        let metrics = context.metrics();
        let pages = pages(&metrics, &prefix, &rows);
        self.list_page = self.list_page.min(pages.len().saturating_sub(1));
        let mut shown = Vec::new();
        let mut wanted = Vec::new();
        for (slot, row) in pages[self.list_page].iter().enumerate() {
            let entry = &library.charts[*row];
            let mut row = rows[*row].clone();
            let side = look_side(context);
            match self.looks.get(&entry.id) {
                Some(look) => {
                    let handle = PictureHandle(LOOKS + u32::from(short(slot)));
                    let across = u32::from(side);
                    if let Some(picture) = context.put_picture(handle, across, across, look.clone())
                    {
                        row.3 = RowLead::Picture(picture, Glyph::Yarn);
                    }
                }
                None if !self.asked.contains(&entry.id) => wanted.push(entry.id.clone()),
                None => {}
            }
            shown.push(row);
        }
        for id in wanted {
            context.store().load(format!("look-{id}"));
            self.asked.push(id);
        }
        let mut screen = prefix.rows(shown);
        if pages.len() > 1 {
            screen = screen
                .page_turns("page-previous", "page-next")
                .page_position(short(self.list_page + 1), short(pages.len()));
        }
        screen.build()
    }

    fn list_row(&self, context: &Context, entry: &Entry) -> (String, String, String, RowLead) {
        // Measured with a picture in front even before there is one, so the
        // list does not move when the pictures arrive.
        let side = u32::from(look_side(context));
        let stand_in = TilePicture::new(PictureHandle(LOOKS + 99), side, side);
        (
            format!("chart-{}", entry.id),
            context.clamped_row(&drawable(&entry.title), 2, true),
            format!(
                "{} by {} · {}",
                entry.width,
                entry.height,
                share(entry.done, entry.stitches)
            ),
            if self.looks.contains_key(&entry.id) {
                RowLead::Picture(stand_in, Glyph::Yarn)
            } else {
                RowLead::Icon(Glyph::Yarn)
            },
        )
    }

    fn adding_screen(&mut self, metrics: &DisplayMetrics) -> Screen {
        let top = ScreenBuilder::new("crossstitch-add")
            .top_bar("Add a chart")
            .owns_back(true);
        let mut parts = vec![
            Part::Heading("From your computer".to_owned()),
            Part::Command("kobo send FILE --to crossstitch"),
            Part::Text(
                "FILE is an OXS chart, or a PNG or JPEG picture for the computer to turn into a \
                 chart."
                    .to_owned(),
            ),
            Part::Text("Stitches marked as done in the file stay marked.".to_owned()),
        ];
        if self.list_entry(SAMPLE).is_none() {
            parts.push(Part::Button("sample", "Use the sample chart"));
        }
        self.side(metrics, &top, parts)
    }

    fn side(&mut self, metrics: &DisplayMetrics, top: &ScreenBuilder, parts: Vec<Part>) -> Screen {
        let (screen, page, pages) = sides::page(metrics, top, parts, self.side_page);
        (self.side_page, self.side_pages) = (page, pages);
        screen
    }

    /// The bar every screen of a chart has, and the three ways to look at it.
    fn chart_bar(&self, open: &Open, name: &str) -> ScreenBuilder {
        let selected = match open.place.view {
            WHOLE => 0,
            PART => 1,
            _ => 2,
        };
        let mut items = vec![("about", "About this chart")];
        if open.progress.count() > 0 {
            items.push(("clear", "Unmark every stitch"));
        }
        items.push(("remove", "Remove this chart"));
        let mut screen = ScreenBuilder::new(name)
            .top_bar(drawable(&open.chart.title).into_owned())
            .owns_back(true)
            .top_bar_overflow("more", self.menu, items)
            .tabs(
                selected,
                [
                    ("view-whole", "Whole chart"),
                    ("view-part", "Closer"),
                    ("view-key", "Threads"),
                ],
            );
        if let Some(trouble) = &self.trouble {
            screen = screen.banner(BannerLevel::Attention, drawable(trouble).into_owned());
        }
        screen
    }

    fn whole_screen(&mut self, context: &mut Context) -> Screen {
        let Some(open) = &self.open else {
            return unread();
        };
        let metrics = context.metrics();
        let (done, all) = (open.progress.count(), open.chart.stitches());
        let sewn = if done == 0 {
            stitches(all)
        } else if done >= all {
            format!("All {} sewn", stitches(all))
        } else {
            format!("{} of {} sewn", count(done), stitches(all))
        };
        let build = |picture: TilePicture| {
            let screen = self
                .chart_bar(open, "crossstitch-whole")
                .text(sewn.clone())
                .unframed_picture(picture, height_mm(&metrics, picture));
            let screen = everywhere(screen, picture);
            screen
                .bottom_action(
                    "sew",
                    if done == 0 {
                        "Start sewing"
                    } else {
                        "Go on sewing"
                    },
                )
                .build()
        };
        let (wide, tall) = room(&metrics, build);
        let scale = ((wide - 3) / i32::from(open.chart.width))
            .min((tall - 3) / i32::from(open.chart.height))
            .clamp(1, 24);
        let scale = pixels(scale);
        let look = look(open);
        let canvas = draw::whole(&look, scale, open.place.block);
        let screen = shown(context, canvas).map(build);
        self.drawn = Some(Drawn::Whole { scale });
        screen.unwrap_or_else(too_large)
    }

    fn part_screen(&mut self, context: &mut Context) -> Screen {
        // Held apart while the rest of the app is only looked at.
        let mut signs = std::mem::take(&mut self.signs);
        let Some(open) = &self.open else {
            return unread();
        };
        let metrics = context.metrics();
        let build = |picture: TilePicture, part: (usize, usize)| {
            let screen = self
                .chart_bar(open, "crossstitch-part")
                .unframed_picture(picture, height_mm(&metrics, picture));
            everywhere(screen, picture)
                .page_turns("page-previous", "page-next")
                .page_position(short(part.0 + 1), short(part.1))
                .build()
        };
        let (wide, tall) = room(&metrics, |picture| build(picture, (0, 2)));
        let grid = part_grid(&metrics, &open.chart, wide, tall);
        let parts = Parts::of(&open.chart, &grid);
        let at = parts.at(open.place.block);
        let first = parts.first_block(at);
        let grid = Grid {
            column: first.0 * 10,
            row: first.1 * 10,
            ..grid
        };
        let look = look(open);
        let numbers = number_height(&metrics);
        let canvas = draw::squares(&look, &mut signs, &grid, numbers, 10, None);
        let screen = shown(context, canvas).map(|picture| build(picture, (at, parts.count())));
        self.signs = signs;
        self.drawn = Some(Drawn::Part { grid });
        screen.unwrap_or_else(too_large)
    }

    fn block_screen(&mut self, context: &mut Context) -> Screen {
        let Some(open) = &self.open else {
            return unread();
        };
        let metrics = context.metrics();
        let block = open.place.block;
        let chosen = Some(open.place.chosen).filter(|chosen| *chosen != 0);
        let here = in_block(&open.chart, block, chosen);
        let left = here
            .iter()
            .filter(|place| !open.progress.is_done(**place))
            .count();
        let label = match chosen {
            Some(thread) => named(&open.chart.threads[usize::from(thread) - 1]),
            None => "Every thread".to_owned(),
        };
        let label = context.clamped_row(&label, 1, true);
        let summary = match (here.len(), left) {
            (0, _) if chosen.is_some() => "None of it here".to_owned(),
            (0, _) => "Nothing to sew here".to_owned(),
            (all, 0) => format!("All {} here sewn", count(all)),
            (all, left) => format!("{} of {} left here", count(left), count(all)),
        };
        let title = format!(
            "Column {}, row {}",
            u32::from(block.0) * 10 + 1,
            u32::from(block.1) * 10 + 1
        );
        let lead = match chosen {
            Some(thread) => {
                let side = look_side(context);
                let across = u32::from(side);
                let sign = draw::sign(&mut self.signs, thread, side);
                context
                    .put_picture(PictureHandle(SIGNS - 1), across, across, sign.grey)
                    .map_or(RowLead::Icon(Glyph::Yarn), |picture| {
                        RowLead::Picture(picture, Glyph::Yarn)
                    })
            }
            None => RowLead::Icon(Glyph::Yarn),
        };
        let more = open.progress.count() < open.chart.stitches();
        let undo = open.progress.can_undo();
        let trouble = self.trouble.clone();
        let build = |brief: bool, picture: TilePicture| {
            let mut screen = ScreenBuilder::new("crossstitch-block")
                .top_bar(title.clone())
                .owns_back(true);
            if let Some(trouble) = &trouble {
                screen = screen.banner(BannerLevel::Attention, drawable(trouble).into_owned());
            }
            screen = screen.unframed_picture(picture, height_mm(&metrics, picture));
            screen = everywhere(screen, picture).rows([(
                "thread",
                if brief { &summary } else { &label }.clone(),
                if brief {
                    String::new()
                } else {
                    summary.clone()
                },
                lead,
            )]);
            if left > 0 {
                screen = screen.row_button("thread", "mark", format!("Mark {left}"));
            }
            let mut bar = Vec::new();
            if undo {
                bar.push(("undo", "Undo"));
            }
            if more {
                bar.push((
                    "next",
                    if chosen.is_some() {
                        "Next with this sign"
                    } else {
                        "Next to sew"
                    },
                ));
            }
            // A bar is for two or more. One by itself has the same band, so
            // the chart stays where it was when Undo comes to join it.
            screen = match bar[..] {
                [] => screen,
                [(name, label)] => screen.bottom_action(name, label),
                _ => screen.action_bar(bar),
            };
            screen.page_turns("page-previous", "page-next").build()
        };
        let gridded = |brief: bool| {
            let (wide, tall) = room(&metrics, |picture| build(brief, picture));
            block_grid(&metrics, block, wide, tall)
        };
        // Squares are what is tapped, so where the type is very large it is
        // the name beside the sign that makes way for them.
        let small = |grid: &Grid| i32::from(grid.cell) < metrics.tenth_mm(50);
        let grid = gridded(false);
        let brief = small(&grid);
        let grid = if brief { gridded(true) } else { grid };
        let look = look(open);
        let strip = strip(&look, block);
        let numbers = number_height(&metrics);
        let canvas = draw::squares(&look, &mut self.signs, &grid, numbers, 1, Some(&strip));
        let screen = shown(context, canvas).map(|picture| build(brief, picture));
        self.drawn = Some(Drawn::Block { grid, strip });
        screen.unwrap_or_else(too_large)
    }

    fn key_screen(&mut self, context: &mut Context) -> Screen {
        let Some(open) = &self.open else {
            return unread();
        };
        let mut prefix = self.chart_bar(open, "crossstitch-threads");
        if open.place.chosen != 0 {
            prefix = prefix.outlined_button("every", "Show every thread");
        }
        let side = look_side(context);
        let stand_in = TilePicture::new(PictureHandle(SIGNS), u32::from(side), u32::from(side));
        let counts = by_thread(&open.chart, &open.progress);
        let rows: Vec<(String, String, String, RowLead)> = open
            .chart
            .threads
            .iter()
            .zip(&counts)
            .enumerate()
            .map(|(at, (thread, (all, done)))| {
                (
                    format!("thread-{}", at + 1),
                    context.clamped_row(&named(thread), 2, true),
                    thread_summary(thread, *all, *done),
                    RowLead::Picture(stand_in, Glyph::Yarn),
                )
            })
            .collect();
        let metrics = context.metrics();
        if self.key_pages.is_empty() {
            self.key_pages = pages(&metrics, &prefix, &rows);
        }
        self.key_page = self.key_page.min(self.key_pages.len().saturating_sub(1));
        let visible = self
            .key_pages
            .get(self.key_page)
            .cloned()
            .unwrap_or_default();
        let mut shown = Vec::new();
        for (slot, row) in visible.into_iter().enumerate() {
            let Some(mut line) = rows.get(row).cloned() else {
                continue;
            };
            let sign = draw::sign(
                &mut self.signs,
                u8::try_from(row + 1).unwrap_or(u8::MAX),
                side,
            );
            let handle = PictureHandle(SIGNS + u32::from(short(slot)));
            let across = u32::from(side);
            if let Some(picture) = context.put_picture(handle, across, across, sign.grey) {
                line.3 = RowLead::Picture(picture, Glyph::Yarn);
            }
            shown.push(line);
        }
        let mut screen = prefix.rows(shown);
        if self.key_pages.len() > 1 {
            screen = screen
                .page_turns("page-previous", "page-next")
                .page_position(short(self.key_page + 1), short(self.key_pages.len()));
        }
        screen.build()
    }

    fn about_screen(&mut self, metrics: &DisplayMetrics) -> Screen {
        let Some(open) = &self.open else {
            return unread();
        };
        let chart = &open.chart;
        let said = |text: &str| drawable(text).into_owned();
        let mut parts = vec![Part::Heading(said(&chart.title))];
        for text in [&chart.credit, &chart.notes] {
            if !text.is_empty() {
                parts.push(Part::Text(said(text)));
            }
        }
        let size = |to_an_inch: u32| {
            format!(
                "{} by {}",
                centimetres(chart.width, to_an_inch),
                centimetres(chart.height, to_an_inch)
            )
        };
        let fact = |name: &str, value: String| (name.to_owned(), value);
        parts.push(Part::Facts(vec![
            fact(
                "Size",
                format!("{} by {} stitches", chart.width, chart.height),
            ),
            fact("Stitches", count(chart.stitches())),
            fact("Threads", chart.threads.len().to_string()),
        ]));
        parts.push(Part::Facts(vec![
            fact("On 14 count cloth", size(14)),
            fact("On 16 count cloth", size(16)),
            fact("On 18 count cloth", size(18)),
        ]));
        let top = ScreenBuilder::new("crossstitch-about")
            .top_bar("About this chart")
            .owns_back(true);
        self.side(metrics, &top, parts)
    }
}

fn look(open: &Open) -> Look<'_> {
    Look {
        chart: &open.chart,
        progress: &open.progress,
        chosen: Some(open.place.chosen).filter(|chosen| *chosen != 0),
    }
}

/// A thread's name as a row can draw it.
fn named(thread: &Thread) -> String {
    drawable(&thread.label()).into_owned()
}

fn thread_summary(thread: &Thread, all: usize, done: usize) -> String {
    let mut summary = if all == 0 {
        "Lines and knots only".to_owned()
    } else if done == 0 {
        stitches(all)
    } else if done >= all {
        format!("All {} sewn", stitches(all))
    } else {
        format!("{} of {} left", count(all - done), stitches(all))
    };
    match thread.strands {
        0 => {}
        1 => summary.push_str(" · 1 strand"),
        strands => {
            summary.push_str(" · ");
            summary.push_str(&strands.to_string());
            summary.push_str(" strands");
        }
    }
    summary
}

/// A length of cloth to the nearest half centimetre.
fn centimetres(stitches: u16, to_an_inch: u32) -> String {
    let halves = (u32::from(stitches) * 508 / to_an_inch + 50) / 100;
    if halves % 2 == 0 {
        format!("{} cm", halves / 2)
    } else {
        format!("{}.5 cm", halves / 2)
    }
}

/// How tall the numbers round a chart stand: two millimetres on any panel.
fn number_height(metrics: &DisplayMetrics) -> u16 {
    pixels(metrics.tenth_mm(19))
}

/// Three digits side by side, and the mark for the middle of the chart beside
/// them.
fn gutter(metrics: &DisplayMetrics) -> u16 {
    number_height(metrics) * 11 / 3
}

/// Ten squares by ten, as large as the width and the height allow.
pub fn block_grid(metrics: &DisplayMetrics, block: (u16, u16), wide: i32, tall: i32) -> Grid {
    let gutter = gutter(metrics);
    let across = (wide - i32::from(gutter) - 3) / 10;
    // The strip below takes a square and five sixths more, rounded up.
    let down = (tall - i32::from(gutter) - 3) * 6 / 71;
    Grid {
        column: block.0 * 10,
        row: block.1 * 10,
        across: 10,
        down: 10,
        cell: pixels(across.min(down).max(12)),
        gutter,
    }
}

/// As many whole blocks as fit at a size whose signs can still be read.
pub fn part_grid(metrics: &DisplayMetrics, chart: &Chart, wide: i32, tall: i32) -> Grid {
    let gutter = gutter(metrics);
    let (blocks_across, blocks_down) = chart.blocks();
    let (wide, tall) = (wide - i32::from(gutter) - 3, tall - i32::from(gutter) - 3);
    // A sign needs nearly two and a half millimetres, and enough pixels to be drawn
    // with on a coarser panel.
    let least = metrics.tenth_mm(24).max(26);
    let across = (wide / least / 10).clamp(1, i32::from(blocks_across).max(1));
    let largest = metrics.tenth_mm(50);
    let mut cell = (wide / (across * 10)).min(largest);
    let mut down = (tall / cell / 10).clamp(1, i32::from(blocks_down).max(1));
    // A chart, or a panel, too short for a second row of blocks at this size
    // may have room for it at one a little smaller.
    let tighter = tall / ((down + 1) * 10);
    if down < i32::from(blocks_down) && tighter >= least {
        down += 1;
        cell = cell.min(tighter);
    }
    cell = cell.min(tall / (down * 10)).max(12);
    Grid {
        column: 0,
        row: 0,
        across: pixels(across * 10),
        down: pixels(down * 10),
        cell: pixels(cell),
        gutter,
    }
}

/// The threads in a block, the ones with most left first, and never more
/// than there is width for.
fn strip(look: &Look<'_>, block: (u16, u16)) -> Strip {
    let mut threads: Vec<(u8, usize, usize)> = Vec::new();
    for place in in_block(look.chart, block, None) {
        let thread = look.chart.squares[place];
        let left = usize::from(!look.progress.is_done(place));
        match threads.iter_mut().find(|(own, ..)| *own == thread) {
            Some((_, all, own)) => {
                *all += 1;
                *own += left;
            }
            None => threads.push((thread, 1, left)),
        }
    }
    // By how many there are and not how many are left: marking a stitch must
    // not move the signs about under the finger.
    threads.sort_by_key(|(thread, all, _)| (std::cmp::Reverse(*all), *thread));
    if let Some(chosen) = look.chosen {
        // The one being sewn is always there, even in a block with eleven.
        if let Some(at) = threads.iter().position(|(thread, ..)| *thread == chosen) {
            if at >= 10 {
                threads.swap(at, 9);
            }
        }
    }
    threads.truncate(10);
    Strip {
        threads: threads
            .into_iter()
            .map(|(thread, _, left)| (thread, left))
            .collect(),
    }
}

/// Sends a picture to be drawn.
fn shown(context: &mut Context, canvas: Canvas) -> Option<TilePicture> {
    context.put_picture(
        CHART,
        u32::from(canvas.width),
        u32::from(canvas.height),
        canvas.grey,
    )
}

fn too_large() -> Screen {
    ScreenBuilder::new("crossstitch-large")
        .top_bar("Cross Stitch")
        .owns_back(true)
        .text("This part of the chart could not be drawn. Go back and open it again.")
        .build()
}

/// The height to allow a picture, in whole millimetres and never less than
/// it has: one drawn a pixel short is scaled, and its lines blur.
fn height_mm(metrics: &DisplayMetrics, picture: TilePicture) -> u16 {
    let height = i32::try_from(picture.source.1).unwrap_or(i32::MAX / 200);
    pixels(height / metrics.tenth_mm(10).max(1) + 2)
}

/// Makes the whole of a picture one place to tap, which then says where.
fn everywhere(screen: ScreenBuilder, picture: TilePicture) -> ScreenBuilder {
    screen.picture_links(vec![PictureLink {
        action: ActionId::PICTURE_POINT,
        x: 0,
        y: 0,
        width: picture.source.0,
        height: picture.source.1,
    }])
}

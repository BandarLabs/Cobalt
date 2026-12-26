//! Cross Stitch: a chart to sew from, ten stitches square at a time, and a
//! record of what is sewn.

mod arrivals;
mod chart;
mod draw;
mod library;
mod oxs;
mod progress;
mod screens;
mod sides;
mod signs;

use arrivals::{Arrivals, News};
use chart::Chart;
use draw::Hit;
use kobo_sdk::prelude::*;
use library::{Entry, Library, MOST_CHARTS, SAMPLE, SAMPLE_FILE};
use progress::{in_block, next_block, Place, Progress};
use signs::Signs;
use std::collections::BTreeMap;
use std::process::ExitCode;

const LIST: &str = "charts";
/// The chart that was on screen when the app was last left.
const OPEN: &str = "open";

/// The four screens of a chart, in the numbers progress is saved with.
const WHOLE: u8 = 0;
const PART: u8 = 1;
const KEY: u8 = 2;
const BLOCK: u8 = 3;

/// A chart being worked on.
struct Open {
    id: String,
    chart: Chart,
    progress: Progress,
    place: Place,
}

/// A chart on its way from the shelf, and then its progress.
struct Opening {
    id: String,
    title: String,
    file: ShelfDownload,
    chart: Option<Chart>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Beside {
    #[default]
    Nothing,
    /// How to add a chart, over the list.
    Adding,
    /// What the chart says about itself, over the chart.
    About,
}

#[derive(Default)]
struct App {
    /// `None` until the list has been read.
    library: Option<Library>,
    /// Saves of the list not yet acknowledged.
    list_saves: usize,
    open: Option<Open>,
    opening: Option<Opening>,
    /// The chart to go back to, once the list is known.
    resume: Option<String>,
    beside: Beside,
    /// The page of words on screen, and how many there are.
    side_page: usize,
    side_pages: usize,
    menu: bool,
    list_page: usize,
    key_page: usize,
    /// Where each page of the key starts. Worked out once a visit.
    key_pages: Vec<Vec<usize>>,
    arrivals: Arrivals,
    /// The chart being brought in, and how far it has got.
    coming: Option<(String, u8)>,
    /// What went wrong, in words the owner can act on.
    trouble: Option<String>,
    /// The chart just taken off the list, while it can still be put back.
    removed: Option<String>,
    /// The small picture of each chart, by id.
    looks: BTreeMap<String, Vec<u8>>,
    asked: Vec<String>,
    signs: Signs,
    /// How the chart on screen is laid out, to read a tap by.
    drawn: Option<screens::Drawn>,
}

impl App {
    fn list_entry(&self, id: &str) -> Option<&Entry> {
        self.library
            .as_ref()?
            .charts
            .iter()
            .find(|entry| entry.id == id)
    }

    fn save_list(&mut self, context: &mut Context) {
        if let Some(library) = &self.library {
            context.store().save(LIST, library.encode());
            self.list_saves += 1;
        }
    }

    fn save_progress(&self, context: &mut Context) {
        if let Some(open) = &self.open {
            context.store().save(
                format!("done-{}", open.id),
                open.progress.encode(&open.chart, open.place),
            );
        }
    }

    /// Copies what is sewn from the open chart to its line in the list.
    fn note_done(&mut self, context: &mut Context) {
        let Some(open) = &self.open else { return };
        let (id, done) = (open.id.clone(), open.progress.count());
        let changed = self
            .library
            .as_mut()
            .and_then(|library| library.charts.iter_mut().find(|entry| entry.id == id))
            .is_some_and(|entry| std::mem::replace(&mut entry.done, done) != done);
        if changed {
            self.save_list(context);
        }
    }

    fn list_loaded(&mut self, context: &mut Context, value: Option<&[u8]>) {
        let library = value.and_then(Library::decode);
        self.library = Some(library.unwrap_or_default());
        if value.is_none() {
            self.add_sample(context);
        }
        self.tidy(context);
        self.arrivals.look(context);
        if let Some(id) = self.resume.take() {
            self.open_chart(context, &id);
        }
        self.draw(context);
    }

    fn add_sample(&mut self, context: &mut Context) {
        if self.list_entry(SAMPLE).is_some() {
            return;
        }
        if let Some(chart) = arrivals::read_whole(SAMPLE_FILE) {
            self.add(context, SAMPLE, &chart, &[]);
        }
    }

    /// Puts a chart at the head of the list and draws its small picture.
    fn add(&mut self, context: &mut Context, id: &str, chart: &Chart, done: &[u32]) {
        let mut progress = Progress::new(chart);
        for place in done {
            if let Ok(place) = usize::try_from(*place) {
                if chart.squares.get(place).is_some_and(|square| *square != 0) {
                    progress.set(place, true);
                }
            }
        }
        let entry = Entry::new(id, chart, progress.count());
        if progress.count() > 0 {
            context.store().save(
                entry.progress_key(),
                progress.encode(chart, Place::default()),
            );
        }
        let look = library::thumbnail(chart, screens::look_side(context));
        context.store().save(entry.look_key(), look.clone());
        self.looks.insert(entry.id.clone(), look);
        if let Some(library) = &mut self.library {
            library.gone.retain(|gone| gone.id != entry.id);
            library.charts.insert(0, entry);
        }
        self.save_list(context);
    }

    /// Deletes the files of charts taken off the list, once the offer to put
    /// one back has passed.
    fn tidy(&mut self, context: &mut Context) {
        self.removed = None;
        let gone = self
            .library
            .as_mut()
            .map(|library| std::mem::take(&mut library.gone))
            .unwrap_or_default();
        if gone.is_empty() {
            return;
        }
        for entry in gone {
            if entry.id != SAMPLE {
                context.shelf().remove(entry.file());
            }
            context.store().forget(entry.progress_key());
            context.store().forget(entry.look_key());
            self.looks.remove(&entry.id);
        }
        self.save_list(context);
    }

    fn open_chart(&mut self, context: &mut Context, id: &str) {
        let Some(entry) = self.list_entry(id).cloned() else {
            return;
        };
        self.trouble = None;
        let mut opening = Opening {
            id: entry.id.clone(),
            title: entry.title.clone(),
            file: ShelfDownload::new(entry.file()),
            chart: None,
        };
        if id == SAMPLE {
            opening.chart = arrivals::read_whole(SAMPLE_FILE);
            context.store().load(entry.progress_key());
        } else {
            opening.file.start(context);
        }
        self.opening = Some(opening);
    }

    /// The chart's file has moved along. Once it is whole, asks for what was
    /// sewn of it.
    fn chart_read(&mut self, context: &mut Context, result: &StoreResult) {
        let Some(opening) = &mut self.opening else {
            return;
        };
        match opening.file.advance(context, result) {
            ShelfProgress::Done => {
                opening.chart = Chart::decode(opening.file.bytes());
                if opening.chart.is_some() {
                    context.store().load(format!("done-{}", opening.id));
                    return;
                }
            }
            ShelfProgress::Failed(_) => {}
            _ => return,
        }
        self.trouble = Some(format!(
            "{} could not be opened. Send it again from your computer.",
            opening.title
        ));
        self.opening = None;
        self.draw(context);
    }

    fn progress_read(&mut self, context: &mut Context, value: Option<&[u8]>) {
        let Some(Opening {
            id,
            chart: Some(chart),
            ..
        }) = self.opening.take()
        else {
            return;
        };
        let (progress, place) = value
            .and_then(|bytes| Progress::decode(bytes, &chart))
            .unwrap_or_else(|| (Progress::new(&chart), Place::default()));
        context.store().save(OPEN, id.clone());
        self.open = Some(Open {
            id,
            chart,
            progress,
            place,
        });
        self.key_pages.clear();
        self.key_page = 0;
        self.beside = Beside::Nothing;
        self.draw(context);
    }

    fn close_chart(&mut self, context: &mut Context) {
        self.note_done(context);
        self.save_progress(context);
        self.open = None;
        self.drawn = None;
        self.menu = false;
        self.beside = Beside::Nothing;
        context.store().forget(OPEN);
    }

    fn remove_chart(&mut self, context: &mut Context) {
        let Some(id) = self.open.as_ref().map(|open| open.id.clone()) else {
            return;
        };
        self.close_chart(context);
        self.tidy(context);
        if let Some(library) = &mut self.library {
            if let Some(at) = library.charts.iter().position(|entry| entry.id == id) {
                let entry = library.charts.remove(at);
                self.removed = Some(entry.title.clone());
                library.gone.push(entry);
            }
        }
        self.save_list(context);
    }

    fn put_back(&mut self, context: &mut Context) {
        self.removed = None;
        if let Some(library) = &mut self.library {
            while let Some(entry) = library.gone.pop() {
                library.charts.insert(0, entry);
            }
        }
        self.save_list(context);
    }

    fn go(&mut self, view: u8) {
        if let Some(open) = &mut self.open {
            open.place.view = view;
        }
    }

    /// Marks squares and keeps the record at once: a reader's battery can
    /// end an evening's sewing without notice.
    fn mark(&mut self, context: &mut Context, places: &[usize]) {
        if let Some(open) = &mut self.open {
            if open.progress.toggle(places) {
                self.save_progress(context);
            }
        }
    }

    fn tapped(&mut self, context: &mut Context, x: u32, y: u32) {
        let (Some(drawn), Some(open)) = (&self.drawn, &mut self.open) else {
            return;
        };
        let hit = match drawn {
            screens::Drawn::Whole { scale } => {
                let block = |at: u32, count: u16| {
                    u16::try_from(at / u32::from(*scale) / 10)
                        .unwrap_or(0)
                        .min(count.saturating_sub(1))
                };
                let (across, down) = open.chart.blocks();
                open.place.block = (block(x, across), block(y, down));
                open.place.view = PART;
                self.save_progress(context);
                return;
            }
            screens::Drawn::Part { grid } => {
                if let Some(Hit::Square(column, row)) = grid.hit(x, y) {
                    if column < open.chart.width && row < open.chart.height {
                        open.place.block = (column / 10, row / 10);
                        open.place.view = BLOCK;
                        self.save_progress(context);
                    }
                }
                return;
            }
            screens::Drawn::Block { grid, strip } => {
                strip.hit(grid, x, y).map(|hit| (hit, strip)).or_else(|| {
                    let hit = grid.hit(x, y)?;
                    Some((hit, strip))
                })
            }
        };
        let Some((hit, strip)) = hit else { return };
        let chosen = Some(open.place.chosen).filter(|chosen| *chosen != 0);
        let block = in_block(&open.chart, open.place.block, chosen);
        let width = usize::from(open.chart.width);
        let places: Vec<usize> = match hit {
            Hit::Square(column, row) => {
                // Any stitch can be marked, whichever thread is chosen: the
                // one under the needle is the one being asked about.
                if open.chart.square(column, row) == 0 {
                    Vec::new()
                } else {
                    vec![open.chart.place(column, row)]
                }
            }
            Hit::Row(row) => block
                .into_iter()
                .filter(|place| place / width == usize::from(row))
                .collect(),
            Hit::Column(column) => block
                .into_iter()
                .filter(|place| place % width == usize::from(column))
                .collect(),
            Hit::Sign(slot) => {
                let sign = strip.threads.get(slot).map_or(0, |(thread, _)| *thread);
                open.place.chosen = if open.place.chosen == sign { 0 } else { sign };
                self.save_progress(context);
                return;
            }
        };
        self.mark(context, &places);
    }

    /// Goes to the next block with something left of the chosen thread, or
    /// of any.
    fn next_to_sew(&mut self) {
        if let Some(open) = &mut self.open {
            let chosen = Some(open.place.chosen).filter(|chosen| *chosen != 0);
            if let Some(block) = next_block(&open.chart, &open.progress, open.place.block, chosen) {
                open.place.block = block;
            }
        }
    }

    /// One screen on or back, wherever the chart is.
    fn step(&mut self, context: &mut Context, forward: bool) {
        let along = |at: usize, count: usize| {
            if forward {
                (at + 1).min(count.saturating_sub(1))
            } else {
                at.saturating_sub(1)
            }
        };
        if self.beside != Beside::Nothing {
            self.side_page = along(self.side_page, self.side_pages);
            return;
        }
        let Some(open) = &mut self.open else {
            self.list_page = if forward {
                self.list_page + 1
            } else {
                self.list_page.saturating_sub(1)
            };
            return;
        };
        let (across, down) = open.chart.blocks();
        let at =
            |block: (u16, u16)| usize::from(block.1) * usize::from(across) + usize::from(block.0);
        let block = |at: usize| {
            (
                u16::try_from(at % usize::from(across)).unwrap_or(0),
                u16::try_from(at / usize::from(across)).unwrap_or(0),
            )
        };
        match (open.place.view, &self.drawn) {
            (BLOCK, _) => {
                let count = usize::from(across) * usize::from(down);
                open.place.block = block(along(at(open.place.block), count));
            }
            (PART, Some(screens::Drawn::Part { grid })) => {
                let parts = screens::Parts::of(&open.chart, grid);
                let next = along(parts.at(open.place.block), parts.count());
                open.place.block = parts.first_block(next);
            }
            (KEY, _) => {
                self.key_page = along(self.key_page, self.key_pages.len());
                return;
            }
            _ => return,
        }
        self.save_progress(context);
    }

    fn arrived(&mut self, context: &mut Context, sent: &kobo_inbox::Sent, chart: &oxs::Imported) {
        self.coming = None;
        let full = self
            .library
            .as_ref()
            .is_none_or(|library| library.charts.len() >= MOST_CHARTS);
        let id = arrivals::id(sent);
        if full {
            context.shelf().remove(arrivals::file(&id));
            self.trouble = Some(format!(
                "{} was not added, because there are {MOST_CHARTS} charts already. Remove one and \
                 open Cross Stitch again.",
                sent.title
            ));
            self.arrivals.unsettled(context);
            return;
        }
        self.add(context, &id, &chart.chart, &chart.done);
    }

    fn heard(&mut self, context: &mut Context, news: News) {
        match news {
            News::Reading(title, percent) => {
                // Said at the start and then in quarters. Every change is a
                // refresh of the panel, and each costs more than a slice.
                let said = self.coming.as_ref().map(|(_, percent)| *percent);
                if said.is_some_and(|said| said / 25 == percent / 25) {
                    return;
                }
                self.coming = Some((title, percent));
            }
            News::Arrived(sent, imported) => self.arrived(context, &sent, &imported),
            News::Refused(title, why) => {
                self.coming = None;
                self.trouble = Some(format!("{title} was not added. {why}"));
            }
        }
        if self.open.is_none() && self.opening.is_none() {
            self.draw(context);
        }
    }

    fn back(&mut self, context: &mut Context) {
        if self.menu {
            self.menu = false;
        } else if self.beside != Beside::Nothing {
            self.beside = Beside::Nothing;
        } else if let Some(open) = &mut self.open {
            if open.place.view == BLOCK {
                open.place.view = PART;
                self.save_progress(context);
            } else {
                self.close_chart(context);
            }
        }
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        self.trouble = None;
        let is = |name: &str| action == action_id(name);
        if is("view-whole") {
            self.go(WHOLE);
        } else if is("view-part") {
            self.go(PART);
        } else if is("view-key") || is("thread") {
            self.go(KEY);
            self.key_pages.clear();
            self.key_page = 0;
        } else if is("sew") {
            self.go(BLOCK);
        } else if is("next") {
            self.next_to_sew();
        } else if is("every") {
            if let Some(open) = &mut self.open {
                open.place.chosen = 0;
            }
        } else if is("page-next") || is("page-previous") {
            self.step(context, is("page-next"));
            return;
        } else if is("mark") {
            if let Some(open) = &self.open {
                let chosen = Some(open.place.chosen).filter(|chosen| *chosen != 0);
                let places = in_block(&open.chart, open.place.block, chosen);
                self.mark(context, &places);
            }
            return;
        } else if is("undo") {
            if let Some(open) = &mut self.open {
                if let Some(place) = open.progress.undo() {
                    // Shown where it happened, which may be some blocks ago.
                    let width = usize::from(open.chart.width);
                    let ten = |at: usize| u16::try_from(at / 10).unwrap_or(0);
                    open.place.block = (ten(place % width), ten(place / width));
                }
            }
        } else if is("clear") {
            if let Some(open) = &mut self.open {
                let sewn: Vec<usize> = (0..open.chart.squares.len())
                    .filter(|place| open.progress.is_done(*place))
                    .collect();
                open.progress.toggle(&sewn);
            }
        } else if let Some(open) = &mut self.open {
            let threads = u8::try_from(open.chart.threads.len()).unwrap_or(0);
            let chosen = (1..=threads).find(|thread| is(&format!("thread-{thread}")));
            let Some(thread) = chosen else { return };
            open.place.chosen = thread;
            open.place.view = BLOCK;
            // Stays put when there is some of it left right here.
            let here = in_block(&open.chart, open.place.block, Some(thread));
            if here.iter().all(|place| open.progress.is_done(*place)) {
                self.next_to_sew();
            }
        }
        self.save_progress(context);
    }

    fn act_on_list(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("put-back") {
            self.put_back(context);
            return;
        }
        self.tidy(context);
        self.trouble = None;
        if is("add-chart") {
            self.beside = Beside::Adding;
            self.side_page = 0;
        } else if is("sample") {
            self.beside = Beside::Nothing;
            self.add_sample(context);
        } else if is("page-next") || is("page-previous") {
            self.step(context, is("page-next"));
        } else {
            let id = self.library.as_ref().and_then(|library| {
                library
                    .charts
                    .iter()
                    .find(|entry| is(&format!("chart-{}", entry.id)))
                    .map(|entry| entry.id.clone())
            });
            if let Some(id) = id {
                self.open_chart(context, &id);
            }
        }
    }

    fn draw(&mut self, context: &mut Context) {
        let screen = self.screen(context);
        context.set_screen(screen);
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.set_screen(
            ScreenBuilder::new("crossstitch-start")
                .top_bar("Cross Stitch")
                .build(),
        );
        // The open chart first, so it is known by the time the list is.
        context.store().load(OPEN);
        context.store().load(LIST);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        if self.library.is_some() {
            self.arrivals.look(context);
        }
        self.draw(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.tidy(context);
        self.note_done(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.library.is_none() && action == action_id("retry") {
            context.store().load(LIST);
            return;
        }
        if self.library.is_none() || self.opening.is_some() {
            return;
        }
        if action == ActionId::BACK {
            self.back(context);
        } else if action == action_id("more") {
            self.menu = !self.menu;
        } else if self.menu {
            self.menu = false;
            if action == action_id("about") {
                self.beside = Beside::About;
                self.side_page = 0;
            } else if action == action_id("remove") {
                self.remove_chart(context);
            } else if action == action_id("clear") {
                self.act(context, action);
            }
        } else if let Some((x, y)) = action.picture_point().filter(|_| self.drawn.is_some()) {
            // Asked only with a chart on screen. The number made from a name
            // can fall among the numbers kept for points, as it does for the
            // Undo of the list, and as it could for any chart in it.
            self.tapped(context, x, y);
        } else if self.open.is_some() {
            self.act(context, action);
        } else {
            self.act_on_list(context, action);
        }
        self.draw(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.library.is_none() || self.opening.is_some() {
            return;
        }
        self.step(context, forward);
        self.draw(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let (value, failed) = match result {
            StoreResult::Loaded { value, .. } => (value, false),
            _ => (None, true),
        };
        if key == OPEN {
            self.resume = value.and_then(|id| String::from_utf8(id).ok());
        } else if key == LIST {
            if failed {
                // Not an empty list. Saving over it now would lose every
                // chart, so nothing is offered but another try.
                context.set_screen(screens::unread());
                return;
            }
            self.list_loaded(context, value.as_deref());
        } else if let Some(id) = key.strip_prefix("look-") {
            // Empty when there is none, so that it is not asked for again.
            self.looks.insert(id.to_owned(), value.unwrap_or_default());
            self.asked.retain(|asked| asked != id);
            // Once for the page, and not once for each of its charts.
            if self.asked.is_empty() && self.open.is_none() && self.opening.is_none() {
                self.draw(context);
            }
        } else if key.starts_with("done-") {
            if failed {
                if let Some(opening) = self.opening.take() {
                    self.trouble = Some(format!(
                        "What you have sewn of {} could not be read. Open it again.",
                        opening.title
                    ));
                }
                self.draw(context);
                return;
            }
            self.progress_read(context, value.as_deref());
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let saved = matches!(result, StoreResult::Saved { .. });
        if key == LIST {
            self.list_saves = self.list_saves.saturating_sub(1);
            if !saved {
                self.arrivals.unsettled(context);
            } else if self.list_saves == 0 {
                self.arrivals.settled(context);
            }
        }
        if !saved && !key.starts_with("look-") {
            self.trouble = Some(
                "Your last change could not be saved. The reader may be out of room.".to_owned(),
            );
            self.draw(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        let opening = self
            .opening
            .as_ref()
            .is_some_and(|opening| opening.chart.is_none() && opening.file.name() == name);
        if opening {
            self.chart_read(context, &result);
        } else if self.arrivals.owns(name) {
            let library = self.library.as_ref();
            let known = |id: &str| {
                library.is_some_and(|library| library.charts.iter().any(|entry| entry.id == id))
            };
            if let Some(news) = self.arrivals.advance(context, &result, known) {
                self.heard(context, news);
            }
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("crossstitch", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-crossstitch: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;

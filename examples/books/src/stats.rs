//! The Reading stats page: a year of days, and what has been read of books and
//! of articles. The copy made of it to share names nothing that was read.
//!
//! The numbers and the drawing of them are in `kobo_reading_stats`, because a
//! computer draws the same picture. Here they are counted, shown, and kept
//! where a computer can fetch them.
use super::{
    action_id, articles, days, position_id, ActionId, Books, Context, Screen, ScreenBuilder, Shelf,
    Space, StoreResult, Thumb, View, HERO_HANDLE,
};
use kobo_reading_stats::{calendar, Stats, Year, KEY, TITLE};
use kobo_sdk::clock::Clock as _;
use kobo_sdk::exports::{Export, Format};
use kobo_sdk::PictureHandle;
use kobo_ui::Chrome;
use std::collections::BTreeMap;

const HANDLE: PictureHandle = PictureHandle(92);

/// What is known of the numbers kept for a computer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) enum Card {
    #[default]
    Unknown,
    Asked,
    /// The record as it was last read or written, empty when there is none.
    Kept(Vec<u8>),
}

impl Books {
    fn stats(&self) -> Stats {
        let mut stats = Stats::default();
        for doc in self
            .documents
            .iter()
            .filter(|doc| doc.belongs_here() && !articles::is_article(&doc.id))
        {
            stats.books += 1;
            if let Some(entry) = self
                .recent
                .iter()
                .find(|item| item.id == doc.id && item.opened())
            {
                stats.opened += 1;
                stats.finished += usize::from(entry.page >= entry.pages);
            }
            let memory = self.progress.memory(&position_id(&doc.id));
            stats.bookmarks += memory.bookmarks.len();
            stats.highlights += memory.highlights.len() + memory.annotations.len();
            stats.notes += memory
                .annotations
                .values()
                .filter(|a| a.note.is_some())
                .count();
        }
        self.articles_and_days(&mut stats);
        stats
    }

    fn articles_and_days(&self, stats: &mut Stats) {
        stats.pages = self.days.pages;
        stats.unread = self
            .members(Shelf::Articles)
            .into_iter()
            .filter(|&index| self.is_unread(index))
            .count();
        let read = || {
            self.documents.iter().filter_map(|document| {
                let kept = self.articles.kept.get(&document.id)?;
                (articles::is_article(&document.id) && kept.read).then_some(kept)
            })
        };
        stats.articles_read = read().count() + self.days.gone as usize;
        stats.words = self.days.gone_words
            + read()
                .map(|kept| u64::from(kept.words.unwrap_or(0)))
                .sum::<u64>();
        let mut sites = BTreeMap::<&str, usize>::new();
        for site in read().filter_map(|kept| kept.site.as_deref()) {
            *sites.entry(site).or_default() += 1;
        }
        let mut sites: Vec<_> = sites
            .into_iter()
            .map(|(site, n)| (super::drawable(site), n))
            .collect();
        sites.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        sites.truncate(3);
        stats.sites = sites;
        let Some((now, date, today)) = kobo_sdk::clock::SystemClock::reader()
            .now()
            .ok()
            .and_then(|now| Some((now, now.date()?, now.local_day()?)))
        else {
            return;
        };
        let year = calendar::new_year(date.year)..calendar::new_year(date.year + 1);
        stats.year = Some(Year {
            year: date.year,
            levels: year.map(|day| self.days.level(day)).collect(),
        });
        stats.streak = self.streak;
        stats.today = today;
        stats.offset_minutes = now.utc_offset_minutes;
    }

    /// Keeps the numbers of the picture where a computer can fetch them, when
    /// they are not the ones already there.
    ///
    /// The record is read back before it is first written, so a Books that is
    /// opened and closed with nothing read writes nothing. Asked for once
    /// Books has nothing else to do after it starts, so opening it is enough
    /// to have one, then when a book is left, an article changes or the
    /// stats are looked at.
    pub(super) fn keep_card(&mut self, context: &mut Context) {
        // Before the store and the card have both answered, the counts are of
        // what has arrived so far, and a computer would draw them as if that
        // were all there is.
        if self.starting
            || self.library_failed
            || !self.arrivals.listed
            || !self.articles.loaded
            || !self.days.is_loaded()
        {
            return;
        }
        match &self.card {
            Card::Unknown => {
                context.store().load(KEY);
                self.card = Card::Asked;
            }
            Card::Asked => {}
            Card::Kept(kept) => {
                let record = self.stats().encode();
                if *kept != record {
                    context.store().save(KEY, record.clone());
                    self.card = Card::Kept(record);
                }
            }
        }
    }

    /// The record as it is on the card, or word that there is none.
    pub(super) fn card_loaded(&mut self, context: &mut Context, result: StoreResult) {
        self.card = Card::Kept(match result {
            StoreResult::Loaded { value, .. } => value.unwrap_or_default(),
            _ => Vec::new(),
        });
        self.keep_card(context);
    }

    /// A record that could not be written is written again with the next
    /// change, and not at once: a full card stays full.
    pub(super) fn card_saved(&mut self, result: &StoreResult) {
        if !matches!(result, StoreResult::Saved { .. }) {
            self.card = Card::Kept(Vec::new());
        }
    }

    /// The days record, or word that there is none yet. Asked for after the
    /// recent books, whose places are what a new record begins from.
    pub(super) fn days_loaded(&mut self, context: &mut Context, result: &StoreResult) {
        let StoreResult::Loaded { value, .. } = result else {
            return;
        };
        let pages = self
            .recent
            .iter()
            .filter(|recent| recent.opened() && !articles::is_article(&recent.id))
            .map(|recent| u64::from(recent.page))
            .sum();
        self.days.loaded(value.as_deref(), pages, self.streak);
        if self.removed_read {
            self.save_articles(context);
        }
        self.keep_days(context, false);
    }

    pub(super) fn keep_days(&mut self, context: &mut Context, leaving: bool) {
        if let Some(record) = self.days.record_due(leaving) {
            context.store().save(days::KEY, record);
        }
        // Not every few pages, as the days are: counting looks at every book
        // there is, and the page being turned to would wait for it.
        if leaving {
            self.keep_card(context);
        }
    }

    pub(super) fn count_words(&mut self, id: &str, document: &kobo_doc::Document) {
        if let Some(kept) = self.articles.kept.get_mut(id) {
            if kept.words.is_none() {
                kept.words = Some(days::words(document));
                self.articles.changed = true;
            }
        }
    }

    /// While the stats are up, reads the articles that were read before
    /// their words were counted, one at a time.
    pub(super) fn count_next(&mut self, context: &mut Context) -> bool {
        if self.going_to_sleep || self.view != View::Stats || self.counting.is_some() {
            return false;
        }
        let next = self.documents.iter().find(|document| {
            articles::is_article(&document.id)
                && !document.in_ranges()
                && self
                    .articles
                    .kept
                    .get(&document.id)
                    .is_some_and(|kept| kept.read && kept.words.is_none())
        });
        let Some(id) = next.map(|document| document.id.clone()) else {
            return false;
        };
        self.counting = Some(id.clone());
        context.device().read_library(id);
        true
    }

    /// An article read for its words has arrived, or cannot be read and has
    /// none to count. Returns whether that is all it was asked for.
    pub(super) fn counted(&mut self, context: &mut Context, id: &str, file: Option<&[u8]>) -> bool {
        if self.counting.as_deref() != Some(id) {
            return false;
        }
        self.counting = None;
        match file.and_then(|bytes| kobo_doc::epub::parse(bytes).ok()) {
            Some(document) => self.count_words(id, &document),
            None => {
                if let Some(kept) = self.articles.kept.get_mut(id) {
                    kept.words = Some(0);
                    self.articles.changed = true;
                }
            }
        }
        // The owner may have tapped it meanwhile, and be waiting for it.
        if matches!(self.view, View::Opening(_)) || self.describing.as_deref() == Some(id) {
            return false;
        }
        if !self.going_to_sleep && !self.count_next(context) {
            if self.view == View::Stats {
                self.show(context);
            } else {
                self.read_next(context);
            }
        }
        true
    }

    pub(super) fn stats_screen(&mut self, context: &mut Context) -> Screen {
        self.keep_card(context);
        let summary = self.stats();
        let base = ScreenBuilder::new("reading-stats")
            .top_bar("Reading stats")
            .owns_back(true)
            .top_bar_action("share-stats", "Export PNG");
        let metrics = context.metrics();
        if self.may_draw(context) {
            let size = context.page_room(true, false);
            let colour = context.panel_shows_colour();
            let key = format!("{size:?}{colour}{summary:?}");
            let there = self
                .placed
                .get(&HANDLE.0)
                .filter(|(held, _)| *held == key)
                .map(|(_, picture)| *picture);
            let picture = there.or_else(|| {
                let page = summary.page(size, colour)?;
                self.stats_turning = page.turning();
                let drawn = Thumb::from_picture(page.finish()?);
                self.put_away_page(context);
                self.place(context, HANDLE.0, key, || drawn)
            });
            if let Some(picture) = picture {
                let turning = self.stats_turning.clone();
                return base
                    .full_bleed_picture(picture, 500)
                    .picture_links(turning)
                    .build();
            }
        }
        if let Some(index) = self
            .current()
            .filter(|&i| !articles::is_article(&self.documents[i].id))
        {
            let cover = self.cover(context, HERO_HANDLE, index);
            let doc = &self.documents[index];
            let percent = self.percent_read(&doc.id).unwrap_or(0);
            let page = base
                .clone()
                .section_with_value("Last opened", format!("{percent}% read"))
                .hero(
                    cover,
                    22,
                    doc.title.clone(),
                    doc.author.clone(),
                    Vec::<(String, String)>::new(),
                )
                .progress(percent)
                .spacer(Space::Medium);
            let screen = summary.summary(page).build();
            if !screen
                .diagnostics(&metrics, &Chrome::measuring(true))
                .has_errors()
            {
                return screen;
            }
        }
        summary.summary(base).build()
    }

    pub(super) fn stats_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        match self.view {
            // The button is on every page the library has, and Back returns
            // to the one it was tapped on.
            View::Home | View::Shelf(_) if action == action_id("stats") => {
                self.came_from = self.view;
                self.view = View::Stats;
            }
            View::Stats if action == action_id("share-stats") => {
                self.stats_export = self
                    .stats()
                    .png()
                    .and_then(|png| Export::new(TITLE, Format::Png, png).ok());
                self.view = View::Share;
            }
            View::Share if action == ActionId::BACK => self.view = View::Stats,
            View::Share
                if action == action_id("export-confirm") || action == action_id("export-retry") =>
            {
                if let Some(copy) = &mut self.stats_export {
                    copy.begin(context);
                }
            }
            _ => return false,
        }
        self.show(context);
        true
    }
}

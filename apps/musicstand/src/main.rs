//! Music Stand: score pages, chord sheets and the setlists that play them.
//!
//! Scores are prepared and atomically published by `kobo musicstand`, and
//! this application only reads them. Songs arrive as the text files their
//! owner has, are copied to the shelf here, and are set for the panel at any
//! size and in any key. Both are turned, marked and played the same way.
//! Nothing here looks for music anywhere else.

mod arrivals;
mod chord;
mod chordpro;
mod included;
mod keeping;
mod library;
mod pages;
mod plain;
#[cfg(test)]
mod score_tests;
mod screens;
mod setting;
mod sheet;
mod shelf;
mod song;
#[cfg(test)]
mod tests;

use arrivals::{Arrivals, News};
use keeping::Keeping;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, Key, KeyPress, StoreError, TaskId, TaskOutcome};
use library::{file_name, Item, Library, Piece, Place, Setlist, Tab, MAX_ENTRIES, MAX_SETLISTS};
use pages::ScorePage;
use screens::numbered;
use sheet::Sheet;
use shelf::{ImportFailure, Manifest, Score, MANIFEST, MAX_MANIFEST};
use song::Song;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::Duration;

/// Setlists, marks and the place in every piece. Kept under this name since
/// the first release.
const STATE: &str = "musicstand-state";
const SONGS: &str = "musicstand-songs";
/// Whether the owner has been told how pages are turned: `told`, once they
/// have.
const TURNING: &str = "musicstand-turning";
/// Where a record that would not read is put, so that writing a new one does
/// not lose it.
const DAMAGED_STATE: &str = "musicstand-state.damaged";
const DAMAGED_SONGS: &str = "musicstand-songs.damaged";
/// How long the page stays lit after a tap or a turn. The runtime allows no
/// more than an hour at a time, and a piece on the stand is turned or left
/// well inside that.
const AWAKE: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum View {
    #[default]
    Library,
    Found,
    Setlists,
    Setlist,
    /// The library, offered for adding to the open setlist.
    Picker,
    Help,
    Stand,
}

/// What the open text field is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Asked {
    Search,
    SetlistName,
}

/// A question that has to be answered before anything is deleted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Asking {
    RemoveSong(u32),
    DeleteSetlist,
}

/// The page each list is open at.
#[derive(Clone, Copy, Debug, Default)]
pub struct ListPages {
    pub library: usize,
    pub found: usize,
    pub setlists: usize,
    pub setlist: usize,
    pub picker: usize,
}

/// What a turn of the page came to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Turned {
    Here,
    /// There is no more of this piece that way.
    Past,
}

/// What the owner knows of how pages are turned.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Turning {
    /// They have not been told.
    #[default]
    Untold,
    /// It is to be said over the page on the stand, once that is there.
    Telling,
    Told,
}

/// The answer to a check that brought nothing.
const NOTHING_NEW: &str = "Nothing new has arrived from your computer.";

#[derive(Default)]
struct MusicStand {
    view: View,
    library: Library,
    /// The files the last push could not make scores of.
    failures: Vec<ImportFailure>,
    place: Place,
    keeping: Keeping,
    /// The list of scores, while it is being read.
    manifest: Option<ShelfDownload>,
    listed: bool,
    arrivals: Arrivals,
    /// The owner asked whether anything has arrived and has to be told.
    checking: bool,
    page: ScorePage,
    /// How many pages each PDF opened since the start has, as the reader
    /// counted them.
    counted: BTreeMap<String, u32>,
    turning: Turning,
    sheet: Option<Sheet>,
    /// What the last turn came to, on the stand: the end of the music is
    /// news, and a page that cannot be read is an error.
    said: Option<(BannerLevel, String)>,
    panel: bool,
    pages: ListPages,
    /// The row whose menu is open, by the name of its action.
    menu: Option<String>,
    asking: Option<Asking>,
    field: TextEntry,
    asked: Option<Asked>,
    query: Option<String>,
    notice: Option<(BannerLevel, String)>,
}

impl MusicStand {
    const fn ready(&self) -> bool {
        self.keeping.state.answered && self.keeping.songs.answered && self.listed
    }

    /// Goes back to where the owner was, once both records and the list of
    /// scores are here.
    fn begin(&mut self, context: &mut Context) {
        if !self.ready() {
            return;
        }
        self.view = self.home();
        if self
            .place
            .setlist
            .is_some_and(|at| at >= self.library.setlists.len())
        {
            self.place.setlist = None;
        }
        if self.place.setlist.is_some() {
            self.view = View::Setlist;
        }
        match self.place.open.take() {
            Some((piece, position)) if self.library.has(&piece) => {
                self.put_on_stand(context, piece, position);
            }
            _ => {}
        }
        if self.library.find_wanted() {
            self.save_state(context);
        }
        self.look_for_files(context);
        self.show(context);
    }

    fn look_for_files(&mut self, context: &mut Context) {
        if !self.keeping.unread() {
            self.arrivals.look(context);
        }
    }

    /// Reads the list of scores again. A score pushed while the stand sat
    /// open in the background has to be here when its owner comes back,
    /// which is when somebody looks for what they just sent.
    fn look_for_scores(&mut self, context: &mut Context) {
        if self.manifest.is_none() {
            let mut manifest = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
            manifest.start(context);
            self.manifest = Some(manifest);
        }
    }

    fn save_songs(&mut self, context: &mut Context) {
        if !self.keeping.unread() {
            self.keeping.songs.saving += 1;
            context.store().save(SONGS, self.library.encode());
        }
    }

    fn save_state(&mut self, context: &mut Context) {
        if !self.keeping.unread() {
            self.keeping.state.saving += 1;
            let record = self.place.encode(&self.library.setlists);
            context.store().save(STATE, record);
        }
    }

    /// A score with the pages it has turned out to have.
    fn score(&self, id: &str) -> Option<Score> {
        let mut score = self.library.score(id)?.clone();
        if let Some(pages) = self.counted.get(id) {
            score.pages = *pages;
        }
        Some(score)
    }

    /// Whether how pages are turned is over the page.
    pub const fn is_telling(&self) -> bool {
        matches!(self.turning, Turning::Telling) && self.page.picture.is_some()
    }

    /// Puts away how pages are turned, for good.
    fn heard(&mut self, context: &mut Context) {
        self.turning = Turning::Told;
        context.store().save(TURNING, "told");
    }

    /// Opens a piece where it was left, or at its beginning when it was left
    /// at its end.
    fn open_piece(&mut self, context: &mut Context, piece: Piece, position: Option<usize>) {
        let played = match &piece {
            Piece::Score(id) => {
                let left = self.place.score(id);
                let pages = self.score(id).map_or(0, |score| score.pages);
                let to_the_end =
                    left.bottom_half || !pages::by_halves(left.zoomed, &context.metrics());
                pages > 0 && pages <= left.page + 1 && to_the_end
            }
            Piece::Song(id) => self.place.song(*id).ended,
        };
        if played {
            self.go_to_start(&piece);
        }
        self.page.clear(context);
        // Somebody who has played from here before is told too: a page used to
        // turn another way.
        if self.turning == Turning::Untold && matches!(piece, Piece::Score(_)) {
            self.turning = Turning::Telling;
        }
        self.put_on_stand(context, piece, position);
    }

    fn go_to_start(&mut self, piece: &Piece) {
        match piece {
            Piece::Score(id) => {
                let left = self.place.score_mut(id);
                left.page = 0;
                left.bottom_half = false;
            }
            Piece::Song(id) => self.place.song_mut(*id).line = 0,
        }
    }

    fn go_to_end(&mut self, piece: &Piece) {
        match piece {
            Piece::Score(id) => {
                let last = self
                    .score(id)
                    .map_or(0, |score| score.pages.saturating_sub(1));
                let left = self.place.score_mut(id);
                left.page = last;
                left.bottom_half = true;
            }
            Piece::Song(id) => self.place.song_mut(*id).line = usize::MAX,
        }
    }

    /// Puts a piece on the stand at the place that is kept for it.
    fn put_on_stand(&mut self, context: &mut Context, piece: Piece, position: Option<usize>) {
        self.said = None;
        self.panel = false;
        self.menu = None;
        self.sheet = None;
        if let Piece::Song(id) = &piece {
            let Some(entry) = self.library.song(*id) else {
                return;
            };
            let mut sheet = Sheet {
                id: *id,
                ..Sheet::default()
            };
            if *id == library::SAMPLE {
                sheet.song = Some(Song::read(library::SAMPLE_TEXT));
            } else {
                let mut load = ShelfDownload::new(file_name(entry.file)).at_most(song::MAX_FILE);
                load.start(context);
                sheet.load = Some(load);
            }
            self.page.clear(context);
            self.sheet = Some(sheet);
            self.set_pages(context);
            self.keep_place();
        }
        self.place.open = Some((piece, position));
        self.view = View::Stand;
        self.show_score_page(context);
        context.device().keep_awake(AWAKE);
        self.save_state(context);
    }

    /// Asks for the half of the score page that belongs on the stand, when a
    /// score is what is open.
    fn show_score_page(&mut self, context: &mut Context) {
        let Some((Piece::Score(id), _)) = &self.place.open else {
            return;
        };
        let left = self.place.score(id);
        if let Some(score) = self.score(id) {
            if let Err(why) = self.page.turn_to(context, &score, left) {
                self.said = Some((BannerLevel::Error, why.to_owned()));
            }
        }
    }

    fn leave_stand(&mut self, context: &mut Context) {
        let from_setlist = matches!(self.place.open.take(), Some((_, Some(_))));
        self.sheet = None;
        self.page.clear(context);
        if self.turning == Turning::Telling {
            self.turning = Turning::Untold;
        }
        self.said = None;
        self.panel = false;
        self.view = if from_setlist && self.place.setlist.is_some() {
            View::Setlist
        } else if self.query.is_some() {
            View::Found
        } else {
            self.home()
        };
        context.device().allow_sleep();
        self.save_state(context);
    }

    /// Turns the piece on the stand, and goes on to the next one of a
    /// setlist at the end of it. Says whether there is anything to draw.
    fn turn_piece(&mut self, context: &mut Context, forward: bool) -> bool {
        context.device().keep_awake(AWAKE);
        let turned = match &self.place.open {
            Some((Piece::Score(id), _)) => {
                let id = id.clone();
                // Until its first page is here nobody may know how many pages
                // a PDF has, and a press must not turn past the last one.
                let uncounted = self.score(&id).is_some_and(|score| score.pages == 0);
                if uncounted && self.page.is_loading() {
                    return false;
                }
                let zoomed = self.place.score(&id).zoomed;
                let halves = pages::by_halves(zoomed, &context.metrics());
                self.turn_score(&id, forward, halves)
            }
            Some((Piece::Song(_), _)) => {
                // A song still on its way from the shelf has no pages to
                // turn, and a press meant for it must not skip it.
                if self
                    .sheet
                    .as_ref()
                    .is_some_and(|sheet| sheet.load.is_some())
                {
                    return false;
                }
                self.turn_sheet(forward)
            }
            None => return false,
        };
        if turned == Turned::Here {
            self.said = None;
            self.show_score_page(context);
            self.save_state(context);
            return !self.is_waiting();
        }
        if let Some((piece, position)) = self.beside(forward) {
            // Going back leads to the last page of the piece before, which
            // is the page that was on the stand.
            if forward {
                self.go_to_start(&piece);
            } else {
                self.go_to_end(&piece);
            }
            self.put_on_stand(context, piece, Some(position));
            return !self.is_waiting();
        }
        if !forward {
            return self.said.take().is_some();
        }
        let was = self.said.is_some();
        if self.sheet.is_none() || self.can_say_the_end(context) {
            let end = if matches!(self.place.open, Some((_, Some(_)))) {
                "End of the setlist."
            } else {
                "Last page."
            };
            self.said = Some((BannerLevel::Info, end.to_owned()));
        }
        !was && self.said.is_some()
    }

    /// Whether what is on the panel stays there until the page asked for has
    /// been read. Drawing in between would be a second flash for one turn.
    const fn is_waiting(&self) -> bool {
        match &self.sheet {
            Some(sheet) => sheet.load.is_some(),
            None => self.page.is_loading(),
        }
    }

    /// Half a page at a time, so that the line being played stays in sight.
    ///
    /// Where whole pages are shown, being at the bottom half means that the
    /// top one has turned already. The last page has nothing to turn to, so
    /// there it means nothing.
    fn turn_score(&mut self, id: &str, forward: bool, halves: bool) -> Turned {
        let Some(pages) = self.score(id).map(|score| score.pages) else {
            return Turned::Past;
        };
        let last = pages.saturating_sub(1);
        let left = self.place.score_mut(id);
        left.page = left.page.min(last);
        let ends_whole = !halves && left.page == last;
        if ends_whole {
            left.bottom_half = false;
        }
        if forward && !left.bottom_half && !ends_whole {
            left.bottom_half = true;
        } else if forward && left.page < last {
            left.page += 1;
            left.bottom_half = false;
        } else if !forward && left.bottom_half {
            left.bottom_half = false;
        } else if !forward && left.page > 0 {
            left.page -= 1;
            left.bottom_half = true;
        } else {
            return Turned::Past;
        }
        Turned::Here
    }

    fn turn_sheet(&mut self, forward: bool) -> Turned {
        let Some(sheet) = &mut self.sheet else {
            return Turned::Past;
        };
        if forward && sheet.page + 1 < sheet.pages.len() {
            sheet.page += 1;
        } else if !forward && sheet.page > 0 {
            sheet.page -= 1;
        } else {
            return Turned::Past;
        }
        self.keep_place();
        Turned::Here
    }

    /// The piece after the open one in its setlist, or the one before it,
    /// with its place there. Titles that have not arrived are passed over.
    fn beside(&self, forward: bool) -> Option<(Piece, usize)> {
        let (_, position) = self.place.open.as_ref()?;
        let position = (*position)?;
        let list = self.library.setlists.get(self.place.setlist?)?;
        let mut pieces = self
            .library
            .shown(list)
            .filter_map(|(at, item)| match item {
                Item::Piece(piece) => Some((piece.clone(), at)),
                Item::Wanted(_) => None,
            });
        if forward {
            pieces.find(|(_, at)| *at > position)
        } else {
            pieces.take_while(|(_, at)| *at < position).last()
        }
    }

    /// Remembers the first line of the song page that is showing.
    fn keep_place(&mut self) {
        let Some(sheet) = &self.sheet else {
            return;
        };
        if let Some(page) = sheet.pages.get(sheet.page) {
            let left = self.place.song_mut(sheet.id);
            left.line = page.first_line();
            left.ended = sheet.page > 0 && sheet.page + 1 == sheet.pages.len();
        }
    }

    /// Changes how the open song is set, and keeps the same words in view.
    fn adjust(&mut self, context: &mut Context, name: &str) {
        let Some((id, written)) = self
            .sheet
            .as_ref()
            .and_then(|sheet| Some((sheet.id, sheet.song.as_ref()?.capo)))
        else {
            return;
        };
        let interface = context.metrics().text_scale;
        let fits_at = self.sheet.as_ref().and_then(|sheet| sheet.fits_at);
        let left = self.place.song_mut(id);
        let capo = left.capo.unwrap_or(written);
        let size = left.size.unwrap_or(interface);
        match name {
            sheet::KEY_DOWN => left.transpose = (left.transpose - 1).max(-11),
            sheet::KEY_UP => left.transpose = (left.transpose + 1).min(11),
            sheet::CAPO_DOWN => left.capo = Some((capo - 1).max(0)),
            sheet::CAPO_UP => left.capo = Some((capo + 1).min(11)),
            sheet::SMALLER => left.size = Some(size.smaller().unwrap_or(size)),
            sheet::LARGER => left.size = Some(size.larger().unwrap_or(size)),
            sheet::ONE_PAGE => left.size = fits_at.or(left.size),
            _ => return,
        }
        self.said = None;
        self.set_pages(context);
        self.save_state(context);
    }

    fn open_panel(&mut self, context: &Context) {
        self.panel = true;
        let fits = self.one_page_size(context);
        if let Some(sheet) = &mut self.sheet {
            sheet.fits_at = fits;
        }
    }

    /// Turns one of the two switches of the panel. A tap closes the panel:
    /// the page behind is what a player wants to see next, with no hand free
    /// for a second tap.
    fn switch(&mut self, context: &mut Context, name: &str) {
        let Some((piece, _)) = self.place.open.clone() else {
            return;
        };
        match &piece {
            Piece::Score(id) => {
                let left = self.place.score_mut(id);
                if name == screens::ZOOM {
                    left.zoomed = !left.zoomed;
                    // Sideways both widths still show the same half.
                    if !pages::by_halves(left.zoomed, &context.metrics()) {
                        left.bottom_half = false;
                    }
                    self.said = None;
                    self.show_score_page(context);
                } else {
                    left.marked = !left.marked;
                }
            }
            Piece::Song(id) => {
                let left = self.place.song_mut(*id);
                left.marked = !left.marked;
            }
        }
        self.panel = false;
        self.save_state(context);
    }

    fn ask(&mut self, asked: Asked) {
        self.menu = None;
        self.asked = Some(asked);
        if asked == Asked::SetlistName {
            // A name that is free is already in the field, so a setlist can
            // be had without typing one.
            self.field.open_with(self.library.free_name());
        } else {
            self.field.open();
        }
    }

    fn typed(&mut self, context: &mut Context, asked: Asked, text: String) {
        match asked {
            Asked::Search => {
                self.query = Some(text);
                if self.view == View::Picker {
                    self.pages.picker = 0;
                } else {
                    self.pages.found = 0;
                    self.place.setlist = None;
                    self.view = View::Found;
                }
            }
            Asked::SetlistName => {
                let at = self.library.new_setlist(&text);
                self.open_setlist(context, at);
                self.open_picker();
            }
        }
    }

    fn open_setlist(&mut self, context: &mut Context, at: usize) {
        self.place.setlist = Some(at);
        self.place.tab = Tab::Setlists;
        self.pages.setlist = 0;
        self.view = View::Setlist;
        self.save_state(context);
    }

    fn open_picker(&mut self) {
        self.query = None;
        self.pages.picker = 0;
        self.view = View::Picker;
    }

    fn open_tab(&mut self, context: &mut Context, tab: Tab) {
        self.place.tab = tab;
        self.place.setlist = None;
        self.query = None;
        self.menu = None;
        self.view = self.home();
        self.save_state(context);
    }

    fn list(&mut self) -> Option<&mut Setlist> {
        self.library.setlists.get_mut(self.place.setlist?)
    }

    /// Does what was chosen from the menu of a row.
    fn choose(&mut self, context: &mut Context, name: &str) {
        let Some(row) = self.menu.take() else {
            return;
        };
        if name == screens::REMOVE {
            self.asking = numbered(&row, "open-song-").map(Asking::RemoveSong);
            return;
        }
        let Some(at) = numbered(&row, "entry-").and_then(|at| usize::try_from(at).ok()) else {
            return;
        };
        // An entry changes places with the one its owner sees next to it,
        // which is not its neighbour when a score between them is gone.
        let seen: Vec<usize> = self
            .place
            .setlist
            .and_then(|list| self.library.setlists.get(list))
            .map(|list| self.library.shown(list).map(|(at, _)| at).collect())
            .unwrap_or_default();
        let before = seen.iter().rev().find(|other| **other < at).copied();
        let after = seen.iter().find(|other| **other > at).copied();
        let Some(list) = self.list().filter(|list| at < list.items.len()) else {
            return;
        };
        match (name, before, after) {
            (screens::MOVE_UP, Some(before), _) => list.items.swap(at, before),
            (screens::MOVE_DOWN, _, Some(after)) => list.items.swap(at, after),
            (screens::TAKE_OUT, ..) => {
                list.items.remove(at);
            }
            _ => return,
        }
        self.save_state(context);
    }

    /// Adds a piece to the end of the open setlist.
    fn pick(&mut self, context: &mut Context, piece: Piece) {
        let Some(list) = self.list() else {
            return;
        };
        if list.items.len() < MAX_ENTRIES {
            list.items.push(Item::Piece(piece));
            self.save_state(context);
        } else {
            let text = format!("A setlist holds {MAX_ENTRIES} pieces.");
            self.notice = Some((BannerLevel::Attention, text));
        }
    }

    fn answer(&mut self, context: &mut Context, yes: bool) {
        let Some(asking) = self.asking.take().filter(|_| yes) else {
            return;
        };
        match asking {
            Asking::RemoveSong(id) => {
                let file = self.library.remove(id);
                self.place.songs.remove(&id);
                self.save_songs(context);
                if let Some(file) = file.filter(|_| !self.keeping.unread()) {
                    context.shelf().remove(file_name(file));
                }
            }
            Asking::DeleteSetlist => {
                if let Some(at) = self.place.setlist.take() {
                    if at < self.library.setlists.len() {
                        self.library.setlists.remove(at);
                    }
                }
                self.view = View::Setlists;
            }
        }
        self.save_state(context);
    }

    /// Goes up one level. The library is the top, and Back there leaves.
    fn back(&mut self, context: &mut Context) {
        if self.panel {
            self.panel = false;
        } else if self.is_telling() {
            self.heard(context);
        } else if self.asking.is_some() {
            self.asking = None;
        } else if self.menu.is_some() {
            self.menu = None;
        } else {
            match self.view {
                View::Stand => self.leave_stand(context),
                View::Picker => {
                    self.query = None;
                    self.view = View::Setlist;
                }
                View::Setlist => self.open_tab(context, Tab::Setlists),
                View::Found | View::Setlists => self.open_tab(context, Tab::Library),
                View::Help => self.view = View::Library,
                View::Library => context.exit(),
            }
        }
    }

    fn turn_list(&mut self, context: &Context, forward: bool) -> bool {
        let last = self.screen(context).1.saturating_sub(1);
        let page = match self.view {
            View::Library => &mut self.pages.library,
            View::Found => &mut self.pages.found,
            View::Setlists => &mut self.pages.setlists,
            View::Setlist => &mut self.pages.setlist,
            View::Picker => &mut self.pages.picker,
            View::Help | View::Stand => return false,
        };
        let at = (*page).min(last);
        *page = if forward {
            (at + 1).min(last)
        } else {
            at.saturating_sub(1)
        };
        let moved = *page != at;
        moved | self.menu.take().is_some()
    }

    /// Page buttons, a keyboard and a pedal all come here.
    fn turn(&mut self, context: &mut Context, forward: bool) {
        if self.asked.is_some() || self.asking.is_some() || self.panel || !self.ready() {
            return;
        }
        // A turn is an answer to being told how to turn: it puts that away and
        // turns nothing, so the page under it is seen first.
        if self.is_telling() {
            self.heard(context);
            self.show(context);
            return;
        }
        // Where nothing moved nothing is drawn: a flash with the same page
        // under it looks like a turn that lost the place.
        let drawn = if self.view == View::Stand {
            self.turn_piece(context, forward)
        } else {
            self.turn_list(context, forward)
        };
        if drawn {
            self.show(context);
        }
    }

    /// Does what the arrival of files asks for, and shows it where a list is
    /// open. A piece on the stand is never redrawn under the player.
    fn heed(&mut self, context: &mut Context, news: News, was: Option<&str>) {
        match news {
            News::Save => {
                self.save_songs(context);
                self.save_state(context);
            }
            News::Finished => {
                self.report();
                self.tell_if_nothing_came();
            }
            News::Nothing => {}
        }
        let changed = self.arrivals.busy_with() != was;
        if (changed || news == News::Finished) && self.view != View::Stand {
            self.show(context);
        }
    }

    /// Good news has been read once the owner goes on to another screen. A
    /// problem stays until its own OK.
    fn moved_on(&mut self, from: View) {
        if self.view != from && matches!(self.notice, Some((BannerLevel::Success, _))) {
            self.notice = None;
        }
    }

    /// Says what came of the files that were waiting.
    fn report(&mut self) {
        let added = std::mem::take(&mut self.arrivals.added);
        let problems = std::mem::take(&mut self.arrivals.problems);
        if let Some(first) = problems.first() {
            let mut text = first.clone();
            match problems.len() - 1 {
                0 => {}
                1 => text.push_str(" One more file has a problem too."),
                more => text = format!("{text} {more} more files have a problem too."),
            }
            self.notice = Some((BannerLevel::Error, text));
        } else if let [first, rest @ ..] = added.as_slice() {
            let text = if rest.is_empty() {
                format!("Added \u{201c}{first}\u{201d}.")
            } else {
                format!("Added \u{201c}{first}\u{201d} and {} more.", rest.len())
            };
            self.notice = Some((BannerLevel::Success, text));
        }
        if self.notice.is_some() {
            self.checking = false;
        }
    }

    /// Looks for scores and songs because the owner asked to.
    fn check(&mut self, context: &mut Context) {
        self.notice = None;
        self.checking = true;
        self.view = View::Library;
        self.look_for_scores(context);
        self.look_for_files(context);
    }

    /// Answers a check that brought nothing, once both looks are done.
    fn tell_if_nothing_came(&mut self) {
        if self.checking && self.manifest.is_none() && !self.arrivals.is_looking() {
            self.checking = false;
            self.notice = Some((BannerLevel::Success, NOTHING_NEW.to_owned()));
        }
    }

    /// Finds which named row was tapped and opens it or its menu.
    fn tapped(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        for piece in self.library.pieces() {
            let name = format!("open-{}", piece.key());
            if is(&name) {
                self.place.setlist = None;
                self.open_piece(context, piece, None);
                return;
            }
            if is(&format!("{name}-menu")) {
                self.menu = Some(name);
                return;
            }
            if is(&format!("pick-{}", piece.key())) {
                self.pick(context, piece);
                return;
            }
        }
        if let Some(at) = (0..self.library.setlists.len()).find(|at| is(&format!("list-{at}"))) {
            self.open_setlist(context, at);
            return;
        }
        let items = self
            .list()
            .map(|list| list.items.clone())
            .unwrap_or_default();
        for (at, item) in items.into_iter().enumerate() {
            let name = format!("entry-{at}");
            if is(&format!("{name}-menu")) {
                self.menu = Some(name);
                return;
            }
            if is(&name) {
                match item {
                    Item::Piece(piece) if self.library.has(&piece) => {
                        self.open_piece(context, piece, Some(at));
                    }
                    Item::Piece(_) => {}
                    Item::Wanted(title) => {
                        let text = format!(
                            "\u{201c}{title}\u{201d} is not in your library. Send it from your computer and it takes its place here."
                        );
                        self.notice = Some((BannerLevel::Attention, text));
                    }
                }
                return;
            }
        }
    }

    /// Runs a named control. Says whether the action was one.
    fn command(&mut self, context: &mut Context, action: ActionId) -> bool {
        const PANEL: [&str; 7] = [
            sheet::KEY_DOWN,
            sheet::KEY_UP,
            sheet::CAPO_DOWN,
            sheet::CAPO_UP,
            sheet::SMALLER,
            sheet::LARGER,
            sheet::ONE_PAGE,
        ];
        const ROW: [&str; 4] = [
            screens::REMOVE,
            screens::MOVE_UP,
            screens::MOVE_DOWN,
            screens::TAKE_OUT,
        ];
        let is = |name: &str| action == action_id(name);
        if let Some(name) = PANEL.into_iter().find(|name| is(name)) {
            self.adjust(context, name);
        } else if let Some(name) = ROW.into_iter().find(|name| is(name)) {
            self.choose(context, name);
        } else if let Some(name) = [screens::ZOOM, screens::MARK]
            .into_iter()
            .find(|name| is(name))
        {
            self.switch(context, name);
        } else if is(screens::START) {
            self.heard(context);
        } else if is(screens::MENU) {
            self.open_panel(context);
        } else if is(screens::LEAVE) {
            self.leave_stand(context);
        } else if is(screens::LIBRARY) {
            self.open_tab(context, Tab::Library);
        } else if is(screens::SETLISTS) {
            self.open_tab(context, Tab::Setlists);
        } else if is(screens::FIND) {
            self.ask(Asked::Search);
        } else if is(screens::HELP) {
            self.view = View::Help;
        } else if is(screens::CHECK) {
            self.check(context);
        } else if is(screens::NEW_LIST) {
            if self.library.setlists.len() < MAX_SETLISTS {
                self.ask(Asked::SetlistName);
            } else {
                let text = format!("This reader holds {MAX_SETLISTS} setlists. Delete one first.");
                self.notice = Some((BannerLevel::Attention, text));
            }
        } else if is(screens::DELETE_LIST) {
            self.asking = Some(Asking::DeleteSetlist);
        } else if is(screens::ADD) {
            self.open_picker();
        } else if is(screens::DONE_ADDING) {
            self.query = None;
            self.view = View::Setlist;
        } else if is(screens::YES) || is(screens::NO) {
            self.answer(context, is(screens::YES));
        } else if is(screens::CLEAR) {
            self.notice = None;
        } else {
            return false;
        }
        true
    }

    fn on_sheet(&mut self, context: &mut Context, result: &StoreResult) {
        let Some(sheet) = &mut self.sheet else {
            return;
        };
        let Some(mut load) = sheet.load.take() else {
            return;
        };
        match load.advance(context, result) {
            ShelfProgress::Done => {
                sheet.song = Some(Song::read(&song::decode(load.bytes())));
                self.set_pages(context);
                self.keep_place();
            }
            ShelfProgress::Failed(_) => {
                sheet.failed = Some(
                    "This song could not be read. Send it from your computer again, and it takes its old place.",
                );
            }
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                sheet.load = Some(load);
                return;
            }
        }
        self.show(context);
    }

    fn on_score_page(&mut self, context: &mut Context, result: &StoreResult) {
        let Some((Piece::Score(id), _)) = &self.place.open else {
            return;
        };
        let left = self.place.score(id);
        let Some(score) = self.score(id) else {
            return;
        };
        match self.page.on_shelf(context, &score, left, result) {
            None => return,
            Some(Ok(())) => {}
            Some(Err(why)) => self.said = Some((BannerLevel::Error, why.to_owned())),
        }
        self.show(context);
    }

    fn on_manifest(&mut self, context: &mut Context, result: &StoreResult) {
        let Some(mut load) = self.manifest.take() else {
            return;
        };
        let read = match load.advance(context, result) {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                self.manifest = Some(load);
                return;
            }
            ShelfProgress::Done => Manifest::decode(load.bytes()),
            // Nothing has been pushed yet.
            ShelfProgress::Failed(StoreError::Missing) => Ok(Manifest::default()),
            ShelfProgress::Failed(_) => Err("the file could not be opened".to_owned()),
        };
        let first = !self.listed;
        self.listed = true;
        let mut changed = first;
        match read {
            Ok(manifest) => {
                if manifest.scores != self.library.scores || manifest.failures != self.failures {
                    changed = true;
                    // "Nothing new has arrived" is no longer true.
                    self.notice.take_if(|(_, text)| text == NOTHING_NEW);
                    self.checking = false;
                    self.library.scores = manifest.scores;
                    self.failures = manifest.failures;
                }
            }
            Err(why) if first => {
                self.notice = Some((
                    BannerLevel::Error,
                    format!("Your scores could not be listed: {why}. Send a score from your computer again."),
                ));
            }
            // A library already on screen is kept: a push half way through
            // is the likely cause, and the next look finds it whole.
            Err(_) => {}
        }
        if first {
            self.begin(context);
            return;
        }
        if self.library.find_wanted() {
            self.save_state(context);
        }
        let was = self.checking;
        self.tell_if_nothing_came();
        changed |= was != self.checking;
        // A piece on the stand is left alone, unless it is the one that went.
        let gone = matches!(&self.place.open, Some((piece, _)) if !self.library.has(piece));
        if changed && (self.view != View::Stand || gone) {
            self.show(context);
        }
    }

    fn come_back(&mut self, context: &mut Context) {
        if !self.ready() {
            return;
        }
        if self.view == View::Stand {
            context.device().keep_awake(AWAKE);
            // The text size may have been changed in Settings meanwhile.
            self.set_pages(context);
        }
        self.look_for_scores(context);
        self.look_for_files(context);
        self.show(context);
    }
}

impl KoboApp for MusicStand {
    fn on_start(&mut self, context: &mut Context) {
        // White, so it disappears into the page wherever it is drawn.
        let _ = context.put_picture(sheet::SPACER, 1, 1, vec![255]);
        context.listen_for_keys(true);
        context.store().load(TURNING);
        context.store().load(STATE);
        context.store().load(SONGS);
        self.look_for_scores(context);
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == TURNING {
            // One that cannot be read counts as told: to be told again each
            // time would be worse than never.
            if !matches!(result, StoreResult::Loaded { value: None, .. }) {
                self.turning = Turning::Told;
            }
            return;
        }
        let kept = match key {
            STATE => &mut self.keeping.state,
            SONGS => &mut self.keeping.songs,
            _ => return,
        };
        kept.answered = true;
        let value = if let StoreResult::Loaded { value, .. } = result {
            value.filter(|bytes| !bytes.is_empty())
        } else {
            kept.unread = true;
            None
        };
        if let Some(bytes) = value {
            let whole = if key == SONGS {
                self.library.read_songs(&bytes)
            } else if let Some((place, setlists)) = Place::decode(&bytes) {
                self.place = place;
                self.library.setlists = setlists;
                true
            } else {
                false
            };
            if !whole {
                let (aside, text) = if key == SONGS {
                    (
                        DAMAGED_SONGS,
                        "The list of songs was damaged. Send your songs from the computer again.",
                    )
                } else {
                    (
                        DAMAGED_STATE,
                        "Your setlists and marks were damaged and could not be opened.",
                    )
                };
                context.store().save(aside, bytes);
                self.notice = Some((BannerLevel::Error, text.to_owned()));
            }
        }
        self.begin(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let before = self.keeping.trouble();
        let kept = match key {
            STATE => &mut self.keeping.state,
            SONGS => &mut self.keeping.songs,
            _ => return,
        };
        kept.saving = kept.saving.saturating_sub(1);
        kept.unsaved = !matches!(result, StoreResult::Saved { .. });
        // Only the last of several saves says what is in the store now.
        let settled = self.keeping.state.saving + self.keeping.songs.saving == 0;
        if settled && self.arrivals.is_saving() {
            let busy = self.arrivals.busy_with().map(str::to_owned);
            let news = self.arrivals.saved(context, !self.keeping.unsaved());
            self.heed(context, news, busy.as_deref());
        } else if before != self.keeping.trouble() && self.view != View::Stand {
            self.show(context);
        }
    }

    /// Shelf answers go to the read that asked for them, by name.
    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        let for_sheet = self
            .sheet
            .as_ref()
            .and_then(|sheet| sheet.load.as_ref())
            .is_some_and(|load| load.name() == name);
        if for_sheet {
            self.on_sheet(context, &result);
        } else if self.page.is_for(name) {
            self.on_score_page(context, &result);
        } else if name == MANIFEST {
            self.on_manifest(context, &result);
        } else if self.arrivals.is_for(name) {
            let busy = self.arrivals.busy_with().map(str::to_owned);
            let news = self.arrivals.on_shelf(context, &mut self.library, &result);
            self.heed(context, news, busy.as_deref());
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let Some((Piece::Score(id), _)) = self.place.open.clone() else {
            return;
        };
        let Some(score) = self.score(&id) else {
            return;
        };
        let left = self.place.score(&id);
        let Some(drawn) = self.page.on_task(context, &score, left, task, outcome) else {
            return;
        };
        if let Some(pages) = drawn.pages {
            self.counted.insert(id, pages);
        }
        match drawn.shown {
            None => return,
            Some(Ok(())) => {}
            Some(Err(why)) => self.said = Some((BannerLevel::Error, why.to_owned())),
        }
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.come_back(context);
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.come_back(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        if self.view == View::Stand {
            context.device().allow_sleep();
        }
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        self.turn(context, forward);
    }

    /// A page-turning pedal is a keyboard with two keys, and which two it
    /// sends is a switch on its underside. All the usual pairs are taken.
    fn on_key(&mut self, context: &mut Context, press: KeyPress) {
        if press.repeat || press.modifiers.is_shortcut() {
            return;
        }
        match press.key {
            Key::PageDown | Key::Right | Key::Down | Key::Enter | Key::Character(' ') => {
                self.turn(context, true);
            }
            Key::PageUp | Key::Left | Key::Up => self.turn(context, false),
            _ => {}
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(asked) = self.asked {
            match self.field.handle(action) {
                Some(Typing::Submitted(text)) => {
                    self.asked = None;
                    self.typed(context, asked, text);
                }
                Some(Typing::Changed) => {}
                _ => {
                    self.field.close();
                    self.asked = None;
                }
            }
            self.show(context);
            return;
        }
        let is = |name: &str| action == action_id(name);
        if is(screens::NEXT) || is(screens::LIST_NEXT) {
            self.turn(context, true);
            return;
        }
        if is(screens::PREVIOUS) || is(screens::LIST_PREVIOUS) {
            self.turn(context, false);
            return;
        }
        let from = self.view;
        if action == ActionId::BACK {
            let leaving = !self.panel
                && self.asking.is_none()
                && self.menu.is_none()
                && self.view == View::Library;
            self.back(context);
            if leaving {
                return;
            }
        } else if self.ready() && !self.command(context, action) {
            self.tapped(context, action);
        }
        self.moved_on(from);
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("musicstand", MusicStand::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("musicstand: {error}");
            ExitCode::FAILURE
        }
    }
}

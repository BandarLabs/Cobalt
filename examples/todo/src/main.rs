//! A list of things to do, which is where a platform's state model shows.
//!
//! It replaced a counter, because a counter demonstrates that a number can go
//! up and nothing else. This exercises the four things an application on this
//! device actually has to get right:
//!
//! - **State that outlives the process.** The list is written through
//!   [`kobo_sdk::AppStore`], so closing the application and opening it again
//!   shows the same list. Nothing here knows where that is stored, and there
//!   is no path it could name.
//! - **Actions that change one thing.** Tapping a row completes it. Only that
//!   row changes, so the runtime repaints that row rather than the screen,
//!   which on this panel is the difference between a flicker and a flash.
//! - **A state, drawn as the renderer sees fit.** A finished item is struck
//!   through and muted. The application never asks for a line through text; it
//!   says the item is done.
//! - **Typing, only where it is unavoidable.** Adding an item needs words, so
//!   the keyboard is raised for exactly that and put away again afterwards.
//!
//! ## Why the list is saved on every change
//!
//! There is no save button and no "are you sure". E Ink devices are closed by
//! shutting a cover and are forgotten until the battery is flat, so any design
//! that relies on a clean exit loses data. Each write is atomic, so the worst
//! a power loss can cost is the change that was in flight.

use kobo_sdk::clock::{Clock, Snapshot, SystemClock};
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::{
    action_id, ActionId, BandAlign, Context, ControlState, Glyph, KoboApp, LogLevel, Position,
    RowLead, RowState, Screen, ScreenBuilder, SlotWidth, Space, StoreResult,
};
use std::process::ExitCode;

/// The one key this application uses.
const ITEMS: &str = "items";

/// How many items the list holds.
///
/// Not a storage limit: it is what fits on a panel that is turned rather than
/// scrolled, times a sensible number of pages. A list longer than this is a
/// different application.
const MAX_ITEMS: usize = 60;

const ADD: &str = "add";
const CLEAR_DONE: &str = "clear-done";
const UNDO_CLEAR: &str = "undo-clear";
const PREVIOUS: &str = "previous";
const NEXT: &str = "next";
/// What can be done to one item, on the screen that is about that item.
const EDIT: &str = "edit";
const MOVE_UP: &str = "move-up";
const MOVE_DOWN: &str = "move-down";
const DUE_TODAY: &str = "due-today";
const DUE_TOMORROW: &str = "due-tomorrow";
const DUE_WEEK: &str = "due-week";
const DUE_NONE: &str = "due-none";
const EXPORT: &str = "export";
const DELETE: &str = "delete";
/// The way into the screen where the list is changed rather than worked.
const EDIT_LIST: &str = "edit-list";
const EDIT_PREVIOUS: &str = "edit-previous";
const EDIT_NEXT: &str = "edit-next";
/// The way into ticking several items and acting on them at once, from the
/// list. A shopping trip ends with six things to cross off, and six taps on a
/// panel that repaints each one is slower than ticking six boxes and pressing
/// one verb.
const SELECT: &str = "select";
const SELECT_PREVIOUS: &str = "select-previous";
const SELECT_NEXT: &str = "select-next";
/// Finishes every ticked item, or reopens them when every one is finished.
const SELECT_FINISH: &str = "select-finish";
const SELECT_DELETE: &str = "select-delete";
const SELECT_ALL: &str = "select-all";
const SELECT_NONE: &str = "select-none";

/// Whether a control can act, said the way the toolkit says it.
const fn state_of(enabled: bool) -> ControlState {
    if enabled {
        ControlState::Enabled
    } else {
        ControlState::Disabled
    }
}

/// The action a row carries on the editing screen.
fn edit_name(index: usize) -> String {
    format!("edit.{index}")
}

/// Which item an editing row belongs to.
fn edit_index(action: ActionId) -> Option<usize> {
    (0..MAX_ITEMS).find(|index| action_id(&edit_name(*index)) == action)
}

/// The action a row carries while items are being ticked.
///
/// Its own name rather than the list's, because a tap on the same row means
/// "tick it" here and "finish it" there, and the two must never be confused
/// by a tap that lands as the screen changes.
fn select_name(index: usize) -> String {
    format!("select.{index}")
}

fn select_index(action: ActionId) -> Option<usize> {
    (0..MAX_ITEMS).find(|index| action_id(&select_name(*index)) == action)
}

/// Today, as days since the epoch on the reader's own calendar.
///
/// A Kobo that has been asleep for a week comes back with whatever its clock
/// says, which may be wrong. Nothing here is worse for that than a date shown
/// a day out, which is why an overdue item is only ever drawn as overdue and
/// never acted on. Counted in UTC, "due today" turned into "a day late" at
/// teatime in California.
fn today() -> i64 {
    SystemClock::reader()
        .now()
        .ok()
        .and_then(Snapshot::local_day)
        .unwrap_or_default()
}

/// What a date says on the row it belongs to.
///
/// Relative, because a list of things to do is read against today and nothing
/// else: "in 3 days" is the answer to the question being asked and
/// "2026-09-15" is arithmetic homework.
fn when(due: i64, today: i64) -> String {
    match due - today {
        0 => "due today".to_owned(),
        1 => "due tomorrow".to_owned(),
        -1 => "a day late".to_owned(),
        days if days < 0 => format!("{} days late", -days),
        days if days <= 14 => format!("due in {days} days"),
        days => format!("due in {} weeks", days / 7),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Item {
    text: String,
    done: bool,
    /// When this is meant to be done by, if the owner said.
    ///
    /// Days since the epoch rather than a date, because the only questions
    /// asked of it are "is this before today" and "how many days apart are
    /// these", and both are subtraction. Optional, and optional is the point:
    /// a list where every entry demands a date is a list people stop using
    /// after a fortnight.
    due: Option<i64>,
}

/// The whole list, as bytes.
///
/// One item a line, prefixed by a single character saying whether it is done.
/// A newline can therefore never appear inside an item, which is enforced when
/// an item is added rather than escaped here: an escape scheme is a parser, and
/// a parser is a thing that can be wrong.
///
/// An item with a date carries it in a second field, `due=<day>`, between the
/// flag and the text. A list written by the version before dates reads back
/// unchanged, because a line with no date simply has no field: the format
/// grew rather than changed, so nobody's list has to be migrated.
fn encode(items: &[Item]) -> Vec<u8> {
    let mut out = String::new();
    for item in items {
        out.push(if item.done { 'x' } else { '-' });
        out.push(' ');
        if let Some(day) = item.due {
            out.push_str("due=");
            out.push_str(&day.to_string());
            out.push(' ');
        }
        out.push_str(&item.text);
        out.push('\n');
    }
    out.into_bytes()
}

/// Reads the list back, skipping anything it does not recognise.
///
/// Deliberately forgiving in one direction only. A line this version cannot
/// read is dropped rather than refused, because refusing means an owner whose
/// state file was written by a newer build sees an empty list and no
/// explanation. Nothing here can be corrupted into something dangerous: the
/// worst case is a missing line.
fn decode(bytes: &[u8]) -> Vec<Item> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let (flag, rest) = line.split_at_checked(2)?;
            let done = match flag {
                "x " => true,
                "- " => false,
                _ => return None,
            };
            if rest.is_empty() {
                return None;
            }
            // The date field, if there is one. Anything that is not a number
            // is not a date, and the line keeps its text rather than being
            // thrown away over it.
            let (due, rest) = match rest.strip_prefix("due=") {
                Some(tail) => match tail.split_once(' ') {
                    Some((day, text)) => (day.parse().ok(), text),
                    None => (None, rest),
                },
                None => (None, rest),
            };
            if rest.is_empty() {
                return None;
            }
            Some(Item {
                text: rest.to_string(),
                done,
                due,
            })
        })
        .take(MAX_ITEMS)
        .collect()
}

/// Which screen the owner is on.
///
/// Changing an item is a different job from working through the list, and it
/// is a rarer one. Keeping it on its own screen leaves the list as a list:
/// every row is one tap, and that tap means the one thing a list of things to
/// do is for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    List,
    /// The same list, drawn to be changed rather than ticked off.
    Editing,
    /// One item, by its index.
    Item(usize),
    /// A copy being prepared for the owner's computer.
    Saving,
    /// The list with a box on every row, to act on several items at once.
    Selecting,
}

struct Todo {
    items: Vec<Item>,
    /// Nothing is drawn as an empty list until the store has answered, because
    /// "you have nothing to do" and "your list has not arrived yet" are
    /// different statements and only one of them is reassuring.
    loaded: bool,
    /// Why this list should not be trusted to survive a restart, or why the
    /// last thing typed is not on it.
    ///
    /// A refused save still leaves the words on screen, because throwing
    /// them away would be worse; the banner says the list is memory only
    /// until a save lands. Both things it says, a refused save and a full
    /// list, ask the owner to do something (free space, clear finished
    /// items), so it is drawn as an error rather than a passing note.
    notice: Option<String>,
    page: usize,
    /// The tag the list is narrowed to, if any.
    ///
    /// A hashtag the owner wrote into an item, never a category this
    /// application invented: the only tags that exist are the ones already in
    /// the text, so nothing here can claim the list is organised in a way the
    /// owner did not organise it.
    filter: Option<String>,
    entry: TextEntry,
    /// What the last Add put on the list, while the keyboard stays up for the
    /// next one. Shopping lists are written five items at a time, and
    /// dropping back to the list after each one cost two taps an item.
    added: Option<String>,
    /// Which screen is showing.
    view: View,
    /// The item whose words are being retyped, if any.
    ///
    /// The same keyboard adds an item and renames one; this is what says
    /// which of the two the words coming back belong to.
    renaming: Option<usize>,
    /// Which rows belong on each page, measured against this panel.
    ///
    /// A count used to be a constant. Six rows fit the panel it was written
    /// on at the size it was written at, and a list of long items at 170%
    /// drew four of them and lost the rest under the buttons.
    pages: Vec<Vec<usize>>,
    /// Which items a group heading stands above, by index.
    ///
    /// Kept rather than worked out while drawing, because the pagination was
    /// measured with these headings in these places: a screen that decides
    /// again where a heading goes draws one the measurement never counted,
    /// and the last row of that page goes through the buttons under it.
    headings: std::collections::BTreeMap<usize, &'static str>,
    /// The same, for the editing screen, which shows the list in the order it
    /// is kept rather than grouped by what is finished.
    edit_pages: Vec<Vec<usize>>,
    /// Which page of the editing screen is showing.
    edit_page: usize,
    /// What the last Clear finished or Delete took away, each with the place
    /// it held, until the next change.
    ///
    /// One undo, kept in memory only. The alternative to this is asking "are
    /// you sure" before a button that is pressed once a week, which trains
    /// everybody to answer without reading it. The places are kept so that
    /// undoing a delete puts unfinished items back where the owner had
    /// ordered them, not at the bottom of the list.
    cleared: Vec<(usize, Item)>,
    /// What the undo button says. "Undo clear" under a list the owner just
    /// deleted three items from names the wrong thing.
    undo_label: &'static str,
    /// The items ticked on the selecting screen, by index.
    ticked: std::collections::BTreeSet<usize>,
    /// Which rows belong on each page of the selecting screen.
    ///
    /// Measured on their own, because that screen draws a selection bar
    /// where the list draws its buttons and says less under each row.
    select_pages: Vec<Vec<usize>>,
    select_page: usize,
    /// Today, as days since the epoch, taken once per repaint.
    today: i64,
    /// The copy being prepared for a paired computer.
    export: Option<kobo_sdk::exports::Export>,
}

impl Default for Todo {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            loaded: false,
            notice: None,
            page: 0,
            filter: None,
            entry: TextEntry::new().opened_by(ADD),
            added: None,
            view: View::default(),
            renaming: None,
            pages: Vec::new(),
            headings: std::collections::BTreeMap::new(),
            edit_pages: Vec::new(),
            edit_page: 0,
            cleared: Vec::new(),
            undo_label: "Undo clear",
            ticked: std::collections::BTreeSet::new(),
            select_pages: Vec::new(),
            select_page: 0,
            today: today(),
            export: None,
        }
    }
}

/// The tag a word carries, if it is one.
///
/// A leading `#` and at least one character after it. Trailing punctuation is
/// dropped so that "#milk." and "#milk" are the one tag rather than two, which
/// is the difference between a filter that groups the list and a filter that
/// splinters it.
fn tag_of(word: &str) -> Option<&str> {
    let tag = word
        .strip_prefix('#')?
        .trim_end_matches(|character: char| !character.is_alphanumeric());
    (!tag.is_empty()).then_some(tag)
}

/// Every tag written into one item, in the order they appear.
fn tags_of(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace().filter_map(tag_of)
}

fn tag_action(tag: &str) -> String {
    format!("tag.{tag}")
}

impl Todo {
    fn show(&mut self, context: &mut Context) {
        self.today = today();
        self.repaginate(&*context);
        let screen = if self.entry.is_open() {
            // The same keyboard for both jobs, saying which one it is doing.
            let (prompt, submit) = match self.renaming {
                Some(_) => ("Change the words", "Save"),
                None => ("New item", "Add"),
            };
            // What the last Add did stays under the prompt on the reader's
            // keyboard, so a run of adds can be followed without leaving it.
            // Back puts the keyboard away when the run is over.
            let added = match (&self.added, self.renaming) {
                (Some(added), None) => format!("Added \u{201c}{added}\u{201d}."),
                _ => String::new(),
            };
            ScreenBuilder::new("Todo")
                .top_bar("Todo")
                .owns_back(true)
                .text_entry_with_hint(&self.entry, prompt, &added, submit)
                .build()
        } else {
            match self.view {
                View::List => self.list(),
                View::Editing => self.editing(),
                View::Item(index) => self.item(index),
                View::Selecting => self.selecting(),
                View::Saving => self
                    .export
                    .as_ref()
                    .map_or_else(|| self.list(), kobo_sdk::exports::Export::screen),
            }
        };
        context.set_screen(screen);
    }

    /// Which rows belong on each page of the list, measured against the panel
    /// this is actually running on.
    ///
    /// The two group headings are measured with the rows they introduce, so a
    /// page can never end with "Done" and nothing under it.
    fn repaginate(&mut self, context: &Context) {
        let order = self.ordered();
        self.headings.clear();
        for (at, &index) in order.iter().enumerate() {
            let item = &self.items[index];
            let first_done = item.done && (at == 0 || !self.items[order[at - 1]].done);
            if at == 0 && !item.done {
                self.headings.insert(index, "To do");
            } else if first_done {
                self.headings.insert(index, "Done");
            }
        }
        let rows: Vec<(Option<&str>, String, String)> = order
            .iter()
            .map(|&index| {
                let item = &self.items[index];
                (
                    self.headings.get(&index).copied(),
                    item.text.clone(),
                    self.summary(item),
                )
            })
            .collect();
        let borrowed: Vec<(Option<&str>, &str, &str)> = rows
            .iter()
            .map(|(section, title, summary)| (*section, title.as_str(), summary.as_str()))
            .collect();
        // Measured under everything the list is drawn around: the filter
        // chips above it and the buttons below. Both of those grow with the
        // reader's text setting, and a list measured without them puts its
        // last row through them at 170%.
        let pages = context.paginate_rows_in_sections_under(
            &borrowed,
            false,
            Position::AtTheFoot,
            &self.around_the_list(),
        );
        self.pages = pages
            .into_iter()
            .map(|page| page.into_iter().map(|at| order[at]).collect())
            .collect();
        if self.pages.is_empty() {
            self.pages.push(Vec::new());
        }
        self.page = self.page.min(self.pages.len() - 1);
        self.repaginate_selecting(context, &order);
        self.repaginate_editing(context);
    }

    /// The same, for the selecting screen: the rows the list showed, in the
    /// order it showed them, under the headings it drew, above a selection
    /// bar rather than buttons.
    fn repaginate_selecting(&mut self, context: &Context, order: &[usize]) {
        let rows: Vec<(Option<&str>, String, String)> = order
            .iter()
            .map(|&index| {
                let item = &self.items[index];
                (
                    self.headings.get(&index).copied(),
                    item.text.clone(),
                    self.select_summary(item),
                )
            })
            .collect();
        let borrowed: Vec<(Option<&str>, &str, &str)> = rows
            .iter()
            .map(|(section, title, summary)| (*section, title.as_str(), summary.as_str()))
            .collect();
        let pages = context.paginate_rows_in_sections_under(
            &borrowed,
            false,
            Position::AtTheFoot,
            &self.around_the_selection(),
        );
        self.select_pages = pages
            .into_iter()
            .map(|page| page.into_iter().map(|at| order[at]).collect())
            .collect();
        if self.select_pages.is_empty() {
            self.select_pages.push(Vec::new());
        }
        self.select_page = self.select_page.min(self.select_pages.len() - 1);
        // An item that was ticked and is no longer on the list, or no longer
        // shown, cannot be acted on, and counting it would make the bar
        // promise more than the verbs will do.
        self.ticked.retain(|index| order.contains(index));
    }

    /// Everything the selecting screen draws around its rows.
    fn around_the_selection(&self) -> Screen {
        let mut screen = ScreenBuilder::new("Todo");
        if let Some(notice) = &self.notice {
            screen = screen.banner(kobo_sdk::BannerLevel::Error, notice);
        }
        screen
            .selection_bar(
                u32::try_from(self.ticked.len()).unwrap_or(u32::MAX),
                self.selection_verbs(),
            )
            .build()
    }

    /// The same, for the editing screen.
    ///
    /// Its own measurement because it draws a different list: every item, in
    /// the order they are kept, under a line of instructions and above two
    /// buttons. Sixty items is what this application holds, and sixty rows
    /// drawn in one go is fifty of them past the bottom of the panel.
    fn repaginate_editing(&mut self, context: &Context) {
        let rows: Vec<(String, String)> = self
            .items
            .iter()
            .map(|item| (item.text.clone(), self.summary(item)))
            .collect();
        let borrowed: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, summary)| (title.as_str(), summary.as_str()))
            .collect();
        self.edit_pages = context.paginate_rows_under(
            &borrowed,
            false,
            Position::AtTheFoot,
            &self.around_the_editing_list(),
        );
        if self.edit_pages.is_empty() {
            self.edit_pages.push(Vec::new());
        }
        self.edit_page = self.edit_page.min(self.edit_pages.len() - 1);
    }

    /// Everything the editing screen is drawn around.
    fn around_the_editing_list(&self) -> Screen {
        let mut screen = ScreenBuilder::new("Todo")
            .secondary("Tap an item to rename it, move it, give it a date or remove it.");
        if let Some(notice) = &self.notice {
            screen = screen.banner(kobo_sdk::BannerLevel::Error, notice);
        }
        screen
            .spacer(Space::Medium)
            .buttons([(EXPORT, "Save a copy"), (ADD, "Add")])
            .build()
    }

    /// Everything the list is drawn around, built as a screen so it can be
    /// measured exactly as it will be drawn.
    ///
    /// The chips that narrow the list, and the buttons under it. Not the top
    /// bar: that is chrome the paginator already knows about.
    fn around_the_list(&self) -> Screen {
        let mut screen = ScreenBuilder::new("Todo");
        if let Some(notice) = &self.notice {
            screen = screen.banner(kobo_sdk::BannerLevel::Error, notice);
        }
        let tags = self.all_tags();
        if !tags.is_empty() {
            screen = screen.chips(tags.iter().map(|tag| {
                (
                    tag_action(tag),
                    format!("#{tag}"),
                    self.filter.as_deref() == Some(tag.as_str()),
                )
            }));
        }
        screen
            .spacer(Space::Medium)
            .buttons([(ADD, "Add"), (CLEAR_DONE, "Clear finished")])
            .build()
    }

    /// What a row says while it is being ticked. The list's "Tap to reopen"
    /// would be a lie here, where a tap ticks the box.
    fn select_summary(&self, item: &Item) -> String {
        if item.done {
            "Done.".to_owned()
        } else {
            item.due
                .map(|day| when(day, self.today))
                .unwrap_or_default()
        }
    }

    /// The two things that can be done to what is ticked.
    ///
    /// Always two, in the same places, so a finger that has learnt where
    /// Delete is does not find a different verb under it when the count
    /// changes. Two rather than three because at the largest text size a
    /// third verb cut all of them to their first three letters. The first
    /// finishes the ticked items, and reopens them when every one is already
    /// finished, which is the only thing left to do to them.
    fn selection_verbs(&self) -> [(&'static str, &'static str); 2] {
        let all_done = !self.ticked.is_empty()
            && self
                .ticked
                .iter()
                .all(|&index| self.items.get(index).is_some_and(|item| item.done));
        let finish = if all_done { "Reopen" } else { "Finish" };
        [(SELECT_FINISH, finish), (SELECT_DELETE, "Delete")]
    }

    /// Ticks every row the list shows, or none once they all are, from the
    /// top bar where it stays out of the way of the verbs.
    fn select_all(&self) -> (&'static str, &'static str) {
        let shown = self.ordered();
        if !shown.is_empty() && shown.iter().all(|index| self.ticked.contains(index)) {
            (SELECT_NONE, "Select none")
        } else {
            (SELECT_ALL, "Select all")
        }
    }

    /// The list again, with a box on every row and a bar at the foot that
    /// acts on everything ticked.
    ///
    /// The same rows in the same order under the same headings, so ticking
    /// starts from what the owner was already looking at. Back leaves without
    /// changing anything.
    fn selecting(&self) -> Screen {
        let (all, all_label) = self.select_all();
        let mut screen = ScreenBuilder::new("Todo")
            .top_bar("Select items")
            .top_bar_action(all, all_label)
            .owns_back(true);
        if let Some(notice) = &self.notice {
            screen = screen.banner(kobo_sdk::BannerLevel::Error, notice);
        }
        let page = self
            .select_pages
            .get(self.select_page)
            .cloned()
            .unwrap_or_default();
        let mut run: Vec<usize> = Vec::new();
        for &index in &page {
            if let Some(heading) = self.headings.get(&index) {
                if !run.is_empty() {
                    screen = screen.checked_rows(run.drain(..).map(|index| self.select_row(index)));
                }
                screen = screen.section(*heading);
            }
            run.push(index);
        }
        if !run.is_empty() {
            screen = screen.checked_rows(run.into_iter().map(|index| self.select_row(index)));
        }
        if self.select_pages.len() > 1 {
            screen = screen
                .page_turns(SELECT_PREVIOUS, SELECT_NEXT)
                .page_position(
                    u16::try_from(self.select_page + 1).unwrap_or(1),
                    u16::try_from(self.select_pages.len()).unwrap_or(1),
                );
        }
        screen
            .fill()
            .selection_bar(
                u32::try_from(self.ticked.len()).unwrap_or(u32::MAX),
                self.selection_verbs(),
            )
            .build()
    }

    /// One row of the selecting screen, ticked or not.
    fn select_row(&self, index: usize) -> (String, String, String, Glyph, RowState) {
        let item = &self.items[index];
        let state = if self.ticked.contains(&index) {
            RowState::Checked
        } else {
            RowState::Unchecked
        };
        (
            select_name(index),
            item.text.clone(),
            self.select_summary(item),
            Glyph::Note,
            state,
        )
    }

    /// What a row says under its words: when it is due, or that it is finished.
    fn summary(&self, item: &Item) -> String {
        let due = item.due.map(|day| when(day, self.today));
        match (item.done, due) {
            // A finished item's date is behind it, whatever it was.
            (true, _) => "Done. Tap to reopen.".to_owned(),
            (false, Some(due)) => due,
            (false, None) => String::new(),
        }
    }

    fn list(&self) -> Screen {
        // The bar names the app and nothing else. "Todo: 3 left" made the
        // title a sentence that changed under the reader with every tick;
        // the counts sit against each group's own heading instead.
        let mut screen = ScreenBuilder::new("Todo").top_bar("Todo");
        if let Some(notice) = &self.notice {
            screen = screen.banner(kobo_sdk::BannerLevel::Error, notice);
        }
        if !self.items.is_empty() {
            // Only where there is something to change. An Edit control over
            // an empty list is a promise about a screen with nothing on it.
            screen = screen.top_bar_action(EDIT_LIST, "Edit");
        }
        if self.loaded && self.items.len() > 1 {
            // Beside Edit, because ticking several items is the other way of
            // changing the list, and there is nothing to choose between with
            // one item on it.
            screen = screen.top_bar_action(SELECT, "Select");
        }
        if !self.loaded {
            // The shape of the answer, before the answer. The list appears in
            // place of these lines rather than pushing them down, so nothing
            // moves under a finger that is already reaching.
            return screen.skeleton(4).build();
        }
        if self.items.is_empty() {
            // A splash rather than a heading and a paragraph: six words set
            // ranged left at the top of a 1448-pixel panel read as a page
            // that failed to load. The splash centres them in the room that
            // is left, and the Add button below still lands under them.
            screen = screen.splash(
                Some(Glyph::Check),
                "Nothing to do",
                "Write down the first thing to do.",
            );
        } else {
            let tags = self.all_tags();
            if !tags.is_empty() {
                screen = screen.chips(tags.iter().map(|tag| {
                    (
                        tag_action(tag),
                        format!("#{tag}"),
                        self.filter.as_deref() == Some(tag.as_str()),
                    )
                }));
            }
            let page = self.pages.get(self.page).cloned().unwrap_or_default();
            if page.is_empty() {
                screen = screen.text("Nothing on the list carries that tag.");
            } else {
                // Two labelled groups rather than one list, so "finished" is
                // said in a heading and not left to a line through the middle
                // of the text -- which a struck word alone leaves the reader to
                // squint at. The headings go where they were measured, and a
                // page that begins in the middle of a group carries none: the
                // struck words say which group that is.
                let mut run: Vec<usize> = Vec::new();
                for &index in &page {
                    if let Some(heading) = self.headings.get(&index) {
                        if !run.is_empty() {
                            screen = screen.checklist(run.drain(..).map(|index| self.row(index)));
                        }
                        let count = self
                            .ordered()
                            .iter()
                            .filter(|&&shown| self.items[shown].done == (*heading == "Done"))
                            .count();
                        screen = screen.section_with_value(*heading, count.to_string());
                    }
                    run.push(index);
                }
                if !run.is_empty() {
                    screen = screen.checklist(run.into_iter().map(|index| self.row(index)));
                }
                if self.pages.len() > 1 {
                    // The strip as well as the turns. A side tap that nothing
                    // on the panel mentions is a gesture nobody has: the list
                    // used to page silently, so a reader whose list had grown
                    // past one panel could not tell that it had.
                    screen = screen.page_turns(PREVIOUS, NEXT).page_position(
                        u16::try_from(self.page + 1).unwrap_or(1),
                        u16::try_from(self.pages.len()).unwrap_or(1),
                    );
                }
            }
        }
        screen = screen.spacer(Space::Medium);
        // The buttons sit at the foot of the panel, where they stay put,
        // rather than under whichever row happens to be last. Floating under
        // a short list, Add moved every time an item was ticked or added.
        if !self.items.is_empty() {
            screen = screen.fill();
        }
        // Side by side, because stacked they were two full-width bars saying
        // one word each at the bottom of a list.
        if !self.cleared.is_empty() {
            // The way back from the one button here that throws something
            // away. Offered until the next change, and then gone: an undo
            // that outlives what it was undoing is a trap.
            screen = screen.buttons([(ADD, "Add"), (UNDO_CLEAR, self.undo_label)]);
        } else if self.items.iter().any(|item| item.done) {
            screen = screen.buttons([(ADD, "Add"), (CLEAR_DONE, "Clear finished")]);
        } else if self.items.is_empty() {
            screen = screen.primary_button(ADD, "Add a task");
        } else {
            screen = screen.button(ADD, "Add");
        }
        screen.build()
    }

    /// The same list, drawn to be changed.
    ///
    /// Every item, in the order they are kept rather than grouped by whether
    /// they are finished: this is the screen where that order can be moved,
    /// so it has to be the order that is shown.
    fn editing(&self) -> Screen {
        let mut screen = ScreenBuilder::new("Todo")
            .top_bar("Edit list")
            .owns_back(true)
            .secondary("Tap an item to rename it, move it, give it a date or remove it.");
        if let Some(notice) = &self.notice {
            screen = screen.banner(kobo_sdk::BannerLevel::Error, notice);
        }
        if self.items.is_empty() {
            screen = screen.empty_state("Nothing on the list yet.");
        } else {
            let page = self
                .edit_pages
                .get(self.edit_page)
                .cloned()
                .unwrap_or_default();
            let rows = page.iter().filter_map(|&index| {
                let item = self.items.get(index)?;
                Some((
                    edit_name(index),
                    item.text.clone(),
                    self.summary(item),
                    RowLead::from(if item.done { Glyph::Check } else { Glyph::Note }),
                ))
            });
            screen = screen.rows(rows);
            if self.edit_pages.len() > 1 {
                screen = screen.page_turns(EDIT_PREVIOUS, EDIT_NEXT).page_position(
                    u16::try_from(self.edit_page + 1).unwrap_or(1),
                    u16::try_from(self.edit_pages.len()).unwrap_or(1),
                );
            }
        }
        screen
            .spacer(Space::Medium)
            .fill()
            .buttons([(EXPORT, "Save a copy"), (ADD, "Add")])
            .build()
    }

    /// One item, and everything that can be done to it.
    fn item(&self, index: usize) -> Screen {
        let Some(item) = self.items.get(index) else {
            return self.list();
        };
        let last = self.items.len().saturating_sub(1);
        // Rename and Remove ride in the bar, apart from the controls for
        // when and where. As a pair of matching buttons Remove looked exactly
        // as safe as Rename beside it; in the bar it is the bin, the mark
        // every list on the panel uses for throwing something away.
        let screen = ScreenBuilder::new("Todo")
            .top_bar("Item")
            .owns_back(true)
            .top_bar_glyph(DELETE, "Remove", Glyph::Trash)
            .top_bar_action(EDIT, "Rename")
            // The words themselves, set as text rather than as a heading. A
            // heading at the largest reader text setting is four lines of a
            // six inch panel for something the reader wrote and can already
            // read, and the controls that this screen exists for were pushed
            // off the bottom by it.
            .text(item.text.clone())
            .secondary(self.summary(item));
        // When it is due comes first: it is what an item is opened to change
        // far more often than where it sits. One date out of four, side by
        // side with the one it has filled: a segmented control, because these
        // are one answer to one question. Chips read as filters, several of
        // which can be on at once. Where a label will not fit its quarter the
        // renderer wraps the four. A date already past is none of these, so
        // none is filled.
        let chosen = match item.due.map(|day| day - self.today) {
            Some(0) => 0,
            Some(1) => 1,
            Some(days) if days > 1 => 2,
            Some(_) => usize::MAX,
            None => 3,
        };
        let screen = screen.section("When it is due").segmented(
            chosen,
            [
                (DUE_TODAY, "Today"),
                (DUE_TOMORROW, "Tomorrow"),
                (DUE_WEEK, "In a week"),
                (DUE_NONE, "No date"),
            ],
        );
        // The pair stays a pair at the ends of the list, with whichever way
        // it cannot go drawn as unavailable. A control that disappears at the
        // edge of a list moves the other one under the finger reaching for it.
        let screen = if self.items.len() > 1 {
            let up = state_of(index > 0);
            let down = state_of(index < last);
            screen.section("Where it sits").band(
                BandAlign::Middle,
                [
                    (
                        SlotWidth::Fill,
                        Box::new(move |screen: ScreenBuilder| {
                            screen.button_with_state(MOVE_UP, "Move up", up)
                        })
                            as Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>,
                    ),
                    (
                        SlotWidth::Fill,
                        Box::new(move |screen: ScreenBuilder| {
                            screen.button_with_state(MOVE_DOWN, "Move down", down)
                        }),
                    ),
                ],
            )
        } else {
            screen
        };
        screen.build()
    }

    /// One checklist row: its action name, its text, what it says when done,
    /// and whether it is done.
    fn row(&self, index: usize) -> (String, String, String, bool) {
        let item = &self.items[index];
        (
            item_name(index),
            item.text.clone(),
            self.summary(item),
            item.done,
        )
    }

    /// Every distinct tag written into the list, in first-appearance order.
    ///
    /// First-appearance rather than alphabetical, because the owner sees the
    /// tags they typed in the order they typed them, and a list that quietly
    /// re-sorts what it was handed reads as if it knows better.
    fn all_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        for item in &self.items {
            for tag in tags_of(&item.text) {
                if !tags.iter().any(|existing| existing.as_str() == tag) {
                    tags.push(tag.to_string());
                }
            }
        }
        tags
    }

    /// The indices to draw, filtered to the active tag and grouped so the
    /// unfinished come before the finished.
    ///
    /// A stable sort, so within each group the items keep the order they were
    /// added; the reader's list is not reshuffled every time one is ticked off.
    fn ordered(&self) -> Vec<usize> {
        let mut order: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.shown(item))
            .map(|(index, _)| index)
            .collect();
        order.sort_by_key(|&index| self.items[index].done);
        order
    }

    fn shown(&self, item: &Item) -> bool {
        match &self.filter {
            None => true,
            Some(tag) => tags_of(&item.text).any(|candidate| candidate == tag),
        }
    }

    /// Puts a new item on the list and turns to the page it landed on.
    /// Returns false when the list is already full.
    fn add(&mut self, context: &mut Context, text: String) -> bool {
        if self.items.len() >= MAX_ITEMS {
            self.notice = Some(format!(
                "The list holds {MAX_ITEMS} items. Clear finished ones to add more."
            ));
            return false;
        }
        self.items.push(Item {
            text,
            done: false,
            due: None,
        });
        // A new item is unfinished, so it may sort above the page the reader
        // was on. Clear any filter and land on wherever it actually landed, or
        // it looks as if nothing happened.
        self.filter = None;
        let added = self.items.len() - 1;
        self.repaginate(&*context);
        // Onto the page it actually landed on, which depends on how many rows
        // this panel holds at this text size, so it is looked up rather than
        // divided out.
        self.page = self
            .pages
            .iter()
            .position(|page| page.contains(&added))
            .unwrap_or(0);
        self.save(context);
        true
    }

    /// Writes the list back. Called after every change, never batched.
    fn save(&mut self, context: &mut Context) {
        let bytes = encode(&self.items);
        context.store().save(ITEMS, bytes);
    }

    /// Keeps the page in range after items are removed, and drops a filter for
    /// a tag that no longer exists.
    ///
    /// Clearing finished items can take the last item carrying a tag with it.
    /// Left set, that filter would show an empty list with no chip to switch it
    /// off -- a dead end the reader did not ask for.
    fn clamp_page(&mut self) {
        if let Some(tag) = &self.filter {
            if !self.all_tags().iter().any(|existing| existing == tag) {
                self.filter = None;
            }
        }
        self.page = self.page.min(self.pages.len().saturating_sub(1));
    }

    fn toggle(&mut self, index: usize) -> bool {
        let Some(item) = self.items.get_mut(index) else {
            return false;
        };
        item.done = !item.done;
        true
    }

    /// The tag whose chip carries this action, if any.
    fn tapped_tag(&self, action: ActionId) -> Option<String> {
        self.all_tags()
            .into_iter()
            .find(|tag| action_id(&tag_action(tag)) == action)
    }
}

fn item_name(index: usize) -> String {
    format!("item.{index}")
}

fn item_index(action: ActionId) -> Option<usize> {
    (0..MAX_ITEMS).find(|index| action_id(&item_name(*index)) == action)
}

impl KoboApp for Todo {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(ITEMS);
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(export) = self.export.as_mut() {
            if export.on_save(context, key, &result) {
                self.show(context);
                return;
            }
        }
        // The runtime hands every save answer here, the list's included.
        // Leaving them at the door is how a refused save once said nothing.
        self.on_store(context, result);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(export) = self.export.as_mut() {
            if export.on_shelf(context, name, &result) {
                self.show(context);
            }
        }
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        // The copy being prepared for a computer travels through the same
        // store as the list, under its own keys. Answering every load with
        // "this is the list" is how saving a copy emptied one.
        if let Some(export) = self.export.as_mut() {
            let key = match &result {
                StoreResult::Loaded { key, .. } | StoreResult::Saved { key } => key.clone(),
                _ => String::new(),
            };
            if key != ITEMS && export.on_save(context, &key, &result) {
                self.show(context);
                return;
            }
        }
        match result {
            StoreResult::Loaded { key, value } if key == ITEMS => {
                self.items = value.map(|bytes| decode(&bytes)).unwrap_or_default();
                self.loaded = true;
                self.clamp_page();
                self.show(context);
            }

            // A save that failed is worth saying out loud. Silently carrying on
            // means the reader believes a list that is not there.
            StoreResult::Denied(reason) => {
                self.loaded = true;
                self.notice = Some("The list could not be saved. Check free space.".to_owned());
                context.log(
                    LogLevel::Warn,
                    format!("the list could not be saved: {reason}"),
                );
                self.show(context);
            }
            // The banner is on screen, so taking it down needs a redraw.
            StoreResult::Saved { key } if key == ITEMS => {
                if self.notice.take().is_some() {
                    self.show(context);
                }
            }
            // Listed rather than wildcarded, so adding a store answer to the
            // protocol makes every application decide what it means here.
            // This one keeps nothing on the shelf.
            // A load for anything else belongs to something that has already
            // been offered it, and is not the list.
            StoreResult::Loaded { .. }
            | StoreResult::Saved { .. }
            | StoreResult::Forgotten { .. }
            | StoreResult::Keys(_)
            | StoreResult::ShelfWritten { .. }
            | StoreResult::ShelfRead { .. }
            | StoreResult::ShelfRemoved { .. }
            | StoreResult::Shelf(_) => {}
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.entry.is_open() && action == ActionId::BACK {
            // Back from the keyboard is Cancel, never "leave the list" with
            // the keyboard still up behind it.
            self.entry.close();
            self.renaming = None;
            self.added = None;
            self.show(context);
            return;
        }
        // The field first, because while it is open it owns the panel.
        if let Some(event) = self.entry.handle(action) {
            if !matches!(event, Typing::Submitted(_) | Typing::Changed) {
                // A cancelled rename must not turn the next Add into a rename.
                self.added = None;
                self.renaming = None;
            }
            if let Typing::Submitted(text) = event {
                if let Some(index) = self.renaming.take() {
                    // The same words in the same place: renaming an item does
                    // not move it, and a list that reshuffles itself when a
                    // typo is fixed is a list nobody trusts.
                    if let Some(item) = self.items.get_mut(index) {
                        item.text = text;
                        self.cleared.clear();
                        self.save(context);
                    }
                    self.show(context);
                    return;
                }
                if self.add(context, text.clone()) {
                    // Straight back to an empty field for the next one. Back
                    // on the keyboard puts it away.
                    self.added = Some(text);
                    self.entry.open();
                } else {
                    self.added = None;
                }
            }
            self.show(context);
            return;
        }
        if let Some(tag) = self.tapped_tag(action) {
            self.filter = if self.filter.as_deref() == Some(tag.as_str()) {
                None
            } else {
                Some(tag)
            };
            self.page = 0;
            self.show(context);
            return;
        }
        if self.selecting_action(context, action) {
            return;
        }
        if self.editing_action(context, action) {
            return;
        }
        if let Some(index) = item_index(action) {
            if self.toggle(index) {
                self.cleared.clear();
                self.save(context);
                self.show(context);
            }
            return;
        }
        match action {
            action if action == action_id(CLEAR_DONE) => {
                // Kept, rather than gone: one undo, until the next change.
                let finished: Vec<usize> = (0..self.items.len())
                    .filter(|&index| self.items[index].done)
                    .collect();
                self.remove(&finished, "Undo clear");
                self.clamp_page();
                self.save(context);
                self.show(context);
            }
            action if action == action_id(UNDO_CLEAR) => {
                // Back in the places they were taken from, first place first,
                // so each insertion lands where it stood before the ones
                // after it were put back.
                let restored = std::mem::take(&mut self.cleared);
                for (index, item) in restored {
                    if self.items.len() < MAX_ITEMS {
                        let at = index.min(self.items.len());
                        self.items.insert(at, item);
                    }
                }
                self.save(context);
                self.show(context);
            }
            action if action == action_id(PREVIOUS) => {
                self.page = self.page.saturating_sub(1);
                self.show(context);
            }
            action if action == action_id(NEXT) => {
                self.page = (self.page + 1).min(self.pages.len().saturating_sub(1));
                self.show(context);
            }
            _ => {}
        }
    }
}

impl Todo {
    /// Takes the items at `indices` off the list and keeps them, with their
    /// places, for one undo labelled `undo`.
    fn remove(&mut self, indices: &[usize], undo: &'static str) {
        let mut removed = Vec::new();
        for &index in indices.iter().rev() {
            if index < self.items.len() {
                removed.push((index, self.items.remove(index)));
            }
        }
        removed.reverse();
        self.cleared = removed;
        self.undo_label = undo;
    }

    /// The taps that belong to the selecting screen and the way into it.
    ///
    /// Returns whether it took the tap.
    fn selecting_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(SELECT) {
            self.ticked.clear();
            self.view = View::Selecting;
            // Onto the page holding the first row the list was showing, so
            // the boxes appear beside the items the owner was looking at.
            let first = self.pages.get(self.page).and_then(|page| page.first());
            self.select_page = first
                .and_then(|first| {
                    self.select_pages
                        .iter()
                        .position(|page| page.contains(first))
                })
                .unwrap_or(0);
            self.show(context);
            return true;
        }
        if self.view != View::Selecting {
            return false;
        }
        if action == ActionId::BACK {
            self.ticked.clear();
            self.view = View::List;
            self.show(context);
            return true;
        }
        if let Some(index) = select_index(action) {
            if !self.ticked.remove(&index) && index < self.items.len() {
                self.ticked.insert(index);
            }
            self.show(context);
            return true;
        }
        if action == action_id(SELECT_PREVIOUS) || action == action_id(SELECT_NEXT) {
            self.select_page = if action == action_id(SELECT_NEXT) {
                (self.select_page + 1).min(self.select_pages.len().saturating_sub(1))
            } else {
                self.select_page.saturating_sub(1)
            };
            self.show(context);
            return true;
        }
        if action == action_id(SELECT_ALL) {
            self.ticked = self.ordered().into_iter().collect();
            self.show(context);
            return true;
        }
        if action == action_id(SELECT_NONE) {
            self.ticked.clear();
            self.show(context);
            return true;
        }
        let finish = action == action_id(SELECT_FINISH);
        if !finish && action != action_id(SELECT_DELETE) {
            return false;
        }
        // A verb with nothing ticked does nothing, rather than leaving the
        // screen as though it had acted.
        if self.ticked.is_empty() {
            return true;
        }
        let ticked: Vec<usize> = std::mem::take(&mut self.ticked).into_iter().collect();
        if finish {
            let done = ticked
                .iter()
                .any(|&index| self.items.get(index).is_some_and(|item| !item.done));
            for &index in &ticked {
                if let Some(item) = self.items.get_mut(index) {
                    item.done = done;
                }
            }
            self.cleared.clear();
        } else {
            self.remove(&ticked, "Undo delete");
            self.clamp_page();
        }
        // Back to the list, where the result can be seen and, after a
        // delete, undone.
        self.view = View::List;
        self.save(context);
        self.show(context);
        true
    }

    /// The taps that belong to editing: the screen itself, one item, and
    /// everything that can be done to that item.
    ///
    /// Returns whether it took the tap.
    fn editing_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == ActionId::BACK {
            // One step at a time: an item goes back to the editing list, and
            // the editing list goes back to the list itself.
            self.view = match self.view {
                View::Item(_) | View::Saving => View::Editing,
                _ => View::List,
            };
            if self.view == View::List {
                self.export = None;
            }
            self.show(context);
            return true;
        }
        if action == action_id(EDIT_LIST) {
            self.view = View::Editing;
            self.edit_page = 0;
            self.show(context);
            return true;
        }
        if action == action_id(EDIT_NEXT) {
            self.edit_page = (self.edit_page + 1).min(self.edit_pages.len().saturating_sub(1));
            self.show(context);
            return true;
        }
        if action == action_id(EDIT_PREVIOUS) {
            self.edit_page = self.edit_page.saturating_sub(1);
            self.show(context);
            return true;
        }
        if let Some(index) = edit_index(action) {
            self.view = View::Item(index);
            self.show(context);
            return true;
        }
        let View::Item(index) = self.view else {
            return self.export_action(context, action);
        };
        if action == action_id(EDIT) {
            self.renaming = Some(index);
            let text = self.items.get(index).map(|item| item.text.clone());
            self.entry.open_with(text.unwrap_or_default());
            self.show(context);
            return true;
        }
        if action == action_id(DELETE) {
            if index < self.items.len() {
                self.items.remove(index);
                self.cleared.clear();
                self.save(context);
            }
            self.view = View::Editing;
            self.show(context);
            return true;
        }
        if action == action_id(MOVE_UP) || action == action_id(MOVE_DOWN) {
            let up = action == action_id(MOVE_UP);
            let swap = if up {
                index.checked_sub(1)
            } else {
                Some(index + 1).filter(|next| *next < self.items.len())
            };
            if let Some(swap) = swap {
                self.items.swap(index, swap);
                self.view = View::Item(swap);
                self.cleared.clear();
                self.save(context);
            }
            self.show(context);
            return true;
        }
        for (name, days) in [
            (DUE_TODAY, Some(0)),
            (DUE_TOMORROW, Some(1)),
            (DUE_WEEK, Some(7)),
            (DUE_NONE, None),
        ] {
            if action == action_id(name) {
                if let Some(item) = self.items.get_mut(index) {
                    item.due = days.map(|days| self.today + days);
                    self.cleared.clear();
                    self.save(context);
                }
                self.show(context);
                return true;
            }
        }
        false
    }

    /// The copy offered to a paired computer.
    ///
    /// The whole list as plain text, which is what a list of things to do is:
    /// nothing here is worth a format that needs a program to read it.
    fn export_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if action == action_id(EXPORT) {
            let mut text = String::new();
            for item in &self.items {
                text.push_str(if item.done { "[x] " } else { "[ ] " });
                text.push_str(&item.text);
                if let Some(day) = item.due {
                    text.push_str(" (");
                    text.push_str(&when(day, self.today));
                    text.push(')');
                }
                text.push('\n');
            }
            match kobo_sdk::exports::Export::new(
                "Todo",
                kobo_sdk::exports::Format::Text,
                text.into_bytes(),
            ) {
                Ok(mut export) => {
                    export.begin(context);
                    self.export = Some(export);
                    self.view = View::Saving;
                }
                Err(reason) => {
                    context.log(LogLevel::Warn, format!("the copy was refused: {reason}"));
                }
            }
            self.show(context);
            return true;
        }
        let Some(export) = self.export.as_mut() else {
            return false;
        };
        if action == action_id("export-confirm") || action == action_id("export-retry") {
            export.begin(context);
            self.show(context);
            return true;
        }
        false
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("todo", Todo::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("todo: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, encode, item_name, tag_action, Item, Todo, ADD, CLEAR_DONE, ITEMS};
    use super::{today, when, View, DUE_TODAY, EDIT_LIST};
    use kobo_sdk::keyboard::testing::{asked, cancel_text, type_text};
    use kobo_sdk::{action_id, AppRunner, Command, Context, KoboApp, StoreRequest, StoreResult};
    use kobo_ui::{DiagnosticSeverity, LayoutKind, TextScale};

    fn started(items: &[(&str, bool)]) -> Todo {
        let mut todo = Todo::default();
        let mut context = Context::default();
        todo.on_start(&mut context);
        let stored = encode(
            &items
                .iter()
                .map(|(text, done)| Item {
                    text: (*text).to_string(),
                    done: *done,
                    due: None,
                })
                .collect::<Vec<_>>(),
        );
        todo.on_store(
            &mut context,
            StoreResult::Loaded {
                key: ITEMS.into(),
                value: Some(stored),
            },
        );
        todo
    }

    fn saved(commands: &[Command]) -> Option<Vec<u8>> {
        commands.iter().find_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key == ITEMS => {
                Some(value.clone())
            }
            _ => None,
        })
    }

    #[test]
    fn a_list_survives_being_written_and_read_back() {
        let items = vec![
            Item {
                text: "milk".into(),
                done: true,
                due: None,
            },
            Item {
                text: "a book with spaces and - dashes".into(),
                done: false,
                // A date on one item and none on the other, because the two
                // shapes of line have to survive the same round trip.
                due: Some(20_000),
            },
        ];
        assert_eq!(decode(&encode(&items)), items);
    }

    #[test]
    fn an_unreadable_line_costs_that_line_and_nothing_else() {
        let items = decode(b"- kept\nnonsense\nx also kept\n");
        assert_eq!(items.len(), 2);
        assert!(items[1].done);
    }

    #[test]
    fn the_first_run_shows_an_empty_list_rather_than_a_failure() {
        let mut todo = Todo::default();
        let mut context = Context::default();
        todo.on_start(&mut context);
        assert!(
            !todo.loaded,
            "the list was treated as empty before the store answered"
        );
        todo.on_store(
            &mut context,
            StoreResult::Loaded {
                key: ITEMS.into(),
                value: None,
            },
        );
        assert!(todo.loaded);
        assert!(todo.items.is_empty());
    }

    #[test]
    fn tapping_an_item_finishes_it_and_writes_the_list_immediately() {
        let mut todo = started(&[("milk", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(&item_name(0)));
        let commands = context.take_commands();
        assert!(todo.items[0].done);
        assert_eq!(
            saved(&commands).as_deref(),
            Some(b"x milk\n".as_slice()),
            "the change was kept in memory only"
        );
    }

    /// Every screen this application draws, for a list with something on it.
    fn every_screen(todo: &Todo) -> Vec<(String, kobo_sdk::Screen)> {
        let mut screens = vec![
            ("list".to_owned(), todo.list()),
            ("editing".to_owned(), todo.editing()),
            ("selecting".to_owned(), todo.selecting()),
        ];
        for index in 0..todo.items.len() {
            screens.push((format!("item-{index}"), todo.item(index)));
        }
        screens
    }

    #[test]
    fn every_screen_fits_the_panel_at_every_text_size() {
        // The count of rows a page holds used to be a constant. Six fits a
        // Clara BW at the default setting and four fit it at 170%, so a list
        // of long items drew its last rows through the buttons under them and
        // the renderer refused the whole screen: a reader who turned the type
        // up got a blank panel. Everything is measured now, and this is what
        // says so.
        let long = "book the van for the weekend and remember the deposit receipt \
                    from last time #errands";
        let mut failures = Vec::new();
        for scale in TextScale::STEPS {
            let metrics = kobo_ui::DisplayMetrics {
                text_scale: scale,
                ..kobo_ui::CLARA_BW_METRICS
            };
            let runner = AppRunner::with_metrics(Todo::default(), metrics);
            let mut items = vec![
                ("buy milk #shopping", false),
                (long, false),
                ("water the mint #garden", false),
                ("ring the vet", true),
            ];
            // Longer than any panel holds, so both lists really do page.
            for _ in 0..16 {
                items.push(("something else to do #later", false));
            }
            let mut todo = started(&items);
            todo.items[0].due = Some(today());
            // Enough ticked that the bar counts in two figures.
            todo.ticked = (0..12).collect();
            todo.repaginate(&runner.context());
            let pages = todo
                .pages
                .len()
                .max(todo.edit_pages.len())
                .max(todo.select_pages.len());
            for page in 0..pages {
                todo.page = page.min(todo.pages.len() - 1);
                todo.edit_page = page.min(todo.edit_pages.len() - 1);
                todo.select_page = page.min(todo.select_pages.len() - 1);
                for (name, screen) in every_screen(&todo) {
                    let errors = screen
                        .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(false))
                        .issues
                        .into_iter()
                        .filter(|issue| issue.severity == DiagnosticSeverity::Error)
                        .map(|issue| format!("{:?}", issue.kind))
                        .collect::<Vec<_>>();
                    if !errors.is_empty() {
                        failures.push(format!("{scale:?} {name} page {page}: {errors:?}"));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Ticks the items whose words are `texts` on the selecting screen.
    fn tick(todo: &mut Todo, context: &mut Context, texts: &[&str]) {
        for text in texts {
            let index = todo
                .items
                .iter()
                .position(|item| item.text == *text)
                .expect("an item with those words");
            todo.on_action(context, action_id(&super::select_name(index)));
        }
    }

    #[test]
    fn ticked_items_are_finished_together_and_the_rest_are_left_alone() {
        let mut todo = started(&[("milk", false), ("bread", false), ("eggs", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(super::SELECT));
        assert_eq!(todo.view, View::Selecting);
        tick(&mut todo, &mut context, &["milk", "eggs"]);
        let _ignored = context.take_commands();
        todo.on_action(&mut context, action_id(super::SELECT_FINISH));
        let done: Vec<_> = todo.items.iter().map(|item| item.done).collect();
        assert_eq!(done, [true, false, true]);
        assert_eq!(
            todo.view,
            View::List,
            "the list did not come back to show it"
        );
        assert_eq!(
            saved(&context.take_commands()).as_deref(),
            Some(b"x milk\n- bread\nx eggs\n".as_slice()),
            "the change was kept in memory only"
        );
    }

    #[test]
    fn ticking_only_finished_items_offers_to_reopen_them() {
        let mut todo = started(&[("milk", true), ("bread", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(super::SELECT));
        tick(&mut todo, &mut context, &["milk"]);
        assert_eq!(todo.selection_verbs()[0].1, "Reopen");
        todo.on_action(&mut context, action_id(super::SELECT_FINISH));
        assert!(!todo.items[0].done);
    }

    #[test]
    fn deleted_items_come_back_where_they_stood_when_the_delete_is_undone() {
        let mut todo = started(&[("milk", false), ("bread", false), ("eggs", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(super::SELECT));
        tick(&mut todo, &mut context, &["milk", "eggs"]);
        todo.on_action(&mut context, action_id(super::SELECT_DELETE));
        let texts: Vec<_> = todo.items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts, ["bread"]);
        assert_eq!(todo.undo_label, "Undo delete");
        todo.on_action(&mut context, action_id(super::UNDO_CLEAR));
        let texts: Vec<_> = todo.items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts, ["milk", "bread", "eggs"]);
    }

    #[test]
    fn select_all_ticks_what_the_list_shows_and_back_leaves_everything_as_it_was() {
        let mut todo = started(&[("milk #shop", false), ("vet", false), ("eggs #shop", true)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(&tag_action("shop")));
        todo.on_action(&mut context, action_id(super::SELECT));
        todo.on_action(&mut context, action_id(super::SELECT_ALL));
        assert_eq!(
            todo.ticked.iter().copied().collect::<Vec<_>>(),
            [0, 2],
            "an item the filter hid was ticked"
        );
        assert_eq!(todo.select_all().1, "Select none");
        todo.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert_eq!(todo.view, View::List);
        assert!(todo.ticked.is_empty());
        let done: Vec<_> = todo.items.iter().map(|item| item.done).collect();
        assert_eq!(done, [false, false, true]);
    }

    #[test]
    fn a_verb_with_nothing_ticked_does_nothing_and_stays_on_the_screen() {
        let mut todo = started(&[("milk", false), ("bread", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(super::SELECT));
        todo.on_action(&mut context, action_id(super::SELECT_DELETE));
        assert_eq!(todo.items.len(), 2);
        assert_eq!(todo.view, View::Selecting);
    }

    #[test]
    fn a_date_is_said_against_today_rather_than_as_a_date() {
        // A list of things to do is read against today and nothing else.
        assert_eq!(when(20_000, 20_000), "due today");
        assert_eq!(when(20_001, 20_000), "due tomorrow");
        assert_eq!(when(19_999, 20_000), "a day late");
        assert_eq!(when(19_997, 20_000), "3 days late");
        assert_eq!(when(20_003, 20_000), "due in 3 days");
        assert_eq!(when(20_030, 20_000), "due in 4 weeks");
    }

    #[test]
    fn a_date_survives_being_written_down_and_a_list_without_dates_still_reads() {
        let dated = vec![Item {
            text: "water the mint".into(),
            done: false,
            due: Some(20_000),
        }];
        assert_eq!(decode(&encode(&dated)), dated);
        // The format the version before dates wrote. Nobody's list has to be
        // migrated, so this still reads, and reads as having no date.
        let old = decode(b"- water the mint\n");
        assert_eq!(old.len(), 1);
        assert_eq!(old[0].due, None);
    }

    #[test]
    fn clearing_the_finished_items_can_be_undone_until_the_next_change() {
        let mut todo = started(&[("milk", true), ("bread", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(CLEAR_DONE));
        assert_eq!(todo.items.len(), 1);
        todo.on_action(&mut context, action_id(super::UNDO_CLEAR));
        assert_eq!(todo.items.len(), 2, "the cleared item did not come back");
        assert!(todo.items.iter().any(|item| item.text == "milk"));

        // And the offer goes as soon as anything else happens, because an
        // undo that outlives what it was undoing is a trap.
        todo.on_action(&mut context, action_id(CLEAR_DONE));
        todo.on_action(&mut context, action_id(&item_name(0)));
        assert!(todo.cleared.is_empty());
    }

    #[test]
    fn an_item_is_renamed_moved_and_dated_without_leaving_its_own_screen() {
        let mut todo = started(&[("first", false), ("second", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(EDIT_LIST));
        assert_eq!(todo.view, View::Editing);
        todo.on_action(&mut context, action_id(&super::edit_name(1)));
        assert_eq!(todo.view, View::Item(1));

        todo.on_action(&mut context, action_id(DUE_TODAY));
        assert_eq!(todo.items[1].due, Some(today()));

        todo.on_action(&mut context, action_id(super::MOVE_UP));
        assert_eq!(todo.items[0].text, "second", "the item did not move");
        assert_eq!(
            todo.view,
            View::Item(0),
            "the screen followed something else after the move"
        );

        todo.on_action(&mut context, action_id(super::EDIT));
        assert!(todo.entry.is_open(), "renaming did not raise the keyboard");
        assert_eq!(
            todo.entry.text(),
            "second",
            "the field did not open on the words already written"
        );
    }

    #[test]
    fn a_finished_item_is_drawn_struck_through() {
        let todo = started(&[("milk", true), ("bread", false)]);
        let screen = todo.list();
        let struck = screen
            .layout()
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::RowTitleDone))
            .count();
        assert_eq!(struck, 1, "the wrong number of items were drawn finished");
    }

    #[test]
    fn add_is_reachable_even_when_edit_and_select_fill_the_bar() {
        let todo = started(&[("bread", false), ("milk", false)]);
        let layout = todo.list().layout();
        for name in [super::EDIT_LIST, super::SELECT, ADD] {
            assert!(
                layout.rect_of_action(action_id(name)).is_some(),
                "missing {name}"
            );
        }
    }

    #[test]
    fn adding_an_item_needs_the_keyboard_and_the_row_opens_it() {
        let mut todo = started(&[]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(ADD));
        assert!(
            todo.entry.is_open(),
            "tapping add did not raise the keyboard"
        );
        assert!(
            asked(&context.take_commands()).is_some(),
            "the reader's keyboard was not asked for"
        );
        type_text(&mut todo, &mut context, "qw");
        assert!(
            todo.entry.is_open(),
            "the keyboard went away after one item, when lists are written several at a time"
        );
        assert!(todo.entry.text().is_empty(), "the field kept the last item");
        assert_eq!(todo.items.len(), 1);
        assert_eq!(todo.items[0].text, "qw");
        assert_eq!(
            saved(&context.take_commands()).as_deref(),
            Some(b"- qw\n".as_slice())
        );
    }

    #[test]
    fn a_run_of_adds_says_what_each_one_added_and_ends_when_the_keyboard_is_put_away() {
        let mut todo = started(&[]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(ADD));
        type_text(&mut todo, &mut context, "q");
        let Some(kobo_sdk::DeviceRequest::TypeText { hint, .. }) =
            asked(&context.take_commands()).cloned()
        else {
            panic!("the keyboard did not come back for the next item")
        };
        assert_eq!(hint, "Added \u{201c}q\u{201d}.");
        type_text(&mut todo, &mut context, "w");
        cancel_text(&mut todo, &mut context);
        assert!(!todo.entry.is_open());
        let texts: Vec<_> = todo.items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts, ["q", "w"]);
    }

    #[test]
    fn back_on_the_keyboard_cancels_and_a_cancelled_rename_leaves_add_as_add() {
        let mut todo = started(&[("first", false)]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(super::EDIT_LIST));
        todo.on_action(&mut context, action_id(&super::edit_name(0)));
        todo.on_action(&mut context, action_id(super::EDIT));
        assert!(todo.entry.is_open());
        todo.on_action(&mut context, kobo_sdk::ActionId::BACK);
        assert!(!todo.entry.is_open(), "back left the keyboard up");
        assert!(matches!(todo.view, View::Item(0)), "back left the item");
        todo.on_action(&mut context, action_id(super::EDIT));
        cancel_text(&mut todo, &mut context);
        todo.on_action(&mut context, action_id(ADD));
        type_text(&mut todo, &mut context, "q");
        let texts: Vec<_> = todo.items.iter().map(|item| item.text.as_str()).collect();
        assert_eq!(texts, ["first", "q"], "the add renamed the item instead");
    }

    #[test]
    fn an_item_keeps_rename_and_remove_in_the_bar_with_remove_as_the_bin() {
        let mut todo = started(&[("call the dentist", false), ("water the fern", false)]);
        todo.view = View::Item(0);
        let screen = todo.item(0);
        let bar = screen.top_bar.as_ref().expect("a top bar");
        assert!(
            bar.actions
                .iter()
                .any(|action| action.label == "Remove"
                    && action.glyph == Some(kobo_sdk::Glyph::Trash))
        );
        assert!(bar.actions.iter().any(|action| action.label == "Rename"));
        let buttons = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Button { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            !buttons
                .iter()
                .any(|label| label == "Remove" || label == "Rename"),
            "{buttons:?}"
        );
    }

    #[test]
    fn the_list_is_titled_todo_and_counts_each_group_against_its_heading() {
        let todo = started(&[("a", false), ("b", false), ("c", true)]);
        let screen = todo.list();
        assert_eq!(screen.top_bar.as_ref().expect("a top bar").title, "Todo");
        let sections = screen
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_sdk::Node::Section { title, value, .. } => {
                    Some((title.clone(), value.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            sections,
            [
                ("To do".to_owned(), Some("2".to_owned())),
                ("Done".to_owned(), Some("1".to_owned())),
            ]
        );
        let layout = screen.layout_with(&kobo_sdk::CLARA_BW_METRICS, &kobo_sdk::Chrome::default());
        let add = layout
            .rect_of_action(action_id(ADD))
            .expect("an Add button");
        assert!(
            add.y > layout.content.y + layout.content.height / 2,
            "Add sits at the foot rather than under the last row: {add:?}"
        );
    }

    #[test]
    fn the_compose_screen_is_titled_like_the_list_and_says_what_was_added() {
        let mut todo = started(&[]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(ADD));
        type_text(&mut todo, &mut context, "q");
        let screen = context
            .take_commands()
            .into_iter()
            .rev()
            .find_map(|command| match command {
                kobo_sdk::Command::SetScreen(screen) => Some(screen),
                _ => None,
            })
            .expect("a screen was drawn");
        assert_eq!(screen.top_bar.expect("a top bar").title, "Todo");
        assert!(screen.nodes.iter().any(|node| matches!(
            node,
            kobo_sdk::Node::Secondary { text, .. } if text.contains("Added")
        )));
    }

    #[test]
    fn backing_out_of_the_keyboard_adds_nothing() {
        let mut todo = started(&[]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(ADD));
        cancel_text(&mut todo, &mut context);
        assert!(!todo.entry.is_open());
        assert!(todo.items.is_empty());
    }

    #[test]
    fn clearing_finished_items_keeps_the_page_in_range() {
        // More than any panel holds, so the reader really is on a page that
        // the clearing takes away.
        let mut items: Vec<(&str, bool)> = Vec::new();
        for _ in 0..24 {
            items.push(("done", true));
        }
        items.push(("left", false));
        let mut todo = started(&items);
        todo.page = 2;
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(CLEAR_DONE));
        assert_eq!(todo.items.len(), 1);
        assert_eq!(todo.page, 0, "the list showed a page that no longer exists");
    }

    #[test]
    fn a_refused_save_puts_a_banner_on_the_list_until_a_save_lands() {
        let mut todo = started(&[("left", false)]);
        let mut context = Context::default();
        todo.on_save(
            &mut context,
            ITEMS,
            StoreResult::Denied(kobo_sdk::StoreError::NoRoom),
        );
        assert_eq!(
            todo.notice.as_deref(),
            Some("The list could not be saved. Check free space."),
            "a failed save left the list looking kept"
        );
        let mut context = Context::default();
        todo.on_save(
            &mut context,
            ITEMS,
            StoreResult::Saved {
                key: ITEMS.to_owned(),
            },
        );
        assert_eq!(todo.notice, None, "the banner outlived the save");
        let _ = &mut context;
    }

    #[test]
    fn a_save_that_lands_after_a_refused_one_redraws_the_list_without_the_banner() {
        let mut todo = started(&[("left", false)]);
        todo.on_save(
            &mut Context::default(),
            ITEMS,
            StoreResult::Denied(kobo_sdk::StoreError::NoRoom),
        );
        let mut context = Context::default();
        todo.on_save(
            &mut context,
            ITEMS,
            StoreResult::Saved {
                key: ITEMS.to_owned(),
            },
        );
        let redrawn = context.commands().iter().find_map(|command| match command {
            kobo_sdk::Command::SetScreen(screen) => Some(format!("{screen:?}")),
            _ => None,
        });
        let redrawn = redrawn.expect("the list was not drawn again");
        assert!(!redrawn.contains("could not be saved"), "{redrawn}");
    }

    #[test]
    fn a_refused_save_is_drawn_as_an_error_the_owner_has_to_act_on() {
        let mut todo = started(&[("left", false)]);
        let mut context = Context::default();
        todo.on_save(
            &mut context,
            ITEMS,
            StoreResult::Denied(kobo_sdk::StoreError::NoRoom),
        );
        let levels: Vec<_> = todo
            .list()
            .nodes
            .iter()
            .filter_map(|node| match node {
                kobo_ui::Node::Banner { level, .. } => Some(*level),
                _ => None,
            })
            .collect();
        assert_eq!(levels, [kobo_sdk::BannerLevel::Error]);
    }

    #[test]
    fn the_due_date_is_one_segmented_choice_with_the_date_already_set_filled_at_every_size_held_either_way(
    ) {
        let dates = [
            (super::DUE_TODAY, Some(0)),
            (super::DUE_TOMORROW, Some(1)),
            (super::DUE_WEEK, Some(7)),
            (super::DUE_NONE, None),
        ];
        for scale in TextScale::STEPS {
            for (width, height) in [(1072, 1448), (1448, 1072)] {
                let metrics = kobo_ui::DisplayMetrics {
                    text_scale: scale,
                    width,
                    height,
                    ..kobo_ui::CLARA_BW_METRICS
                };
                let _runner = AppRunner::with_metrics(Todo::default(), metrics);
                for (chosen, days) in dates {
                    let mut todo = started(&[("first", false), ("second", false)]);
                    todo.items[1].due = days.map(|days| todo.today + days);
                    let screen = todo.item(1);
                    let report = screen.diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true));
                    assert!(
                        !report.has_errors(),
                        "{scale:?} {width}x{height} {chosen}: {:?}",
                        report.issues
                    );
                    let chips: Vec<_> = report
                        .layout
                        .nodes
                        .iter()
                        .filter_map(|node| match node.kind {
                            LayoutKind::Chip(action, selected) => {
                                Some((action, selected, node.rect))
                            }
                            _ => None,
                        })
                        .collect();
                    assert_eq!(chips.len(), 4, "{scale:?} {width}x{height}");
                    let filled: Vec<_> = chips
                        .iter()
                        .filter(|(_, selected, _)| *selected)
                        .map(|(action, _, _)| *action)
                        .collect();
                    assert_eq!(filled, [action_id(chosen)], "{scale:?} {width}x{height}");
                }
            }
        }
        // At the default size upright the four fit side by side as equal
        // parts. The old chips were each as wide as its word.
        let metrics = kobo_ui::CLARA_BW_METRICS;
        let _runner = AppRunner::with_metrics(Todo::default(), metrics);
        let todo = started(&[("first", false), ("second", false)]);
        let report = todo
            .item(1)
            .diagnostics(&metrics, &kobo_sdk::Chrome::measuring(true));
        let chips: Vec<kobo_ui::Rect> = report
            .layout
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, LayoutKind::Chip(..)))
            .map(|node| node.rect)
            .collect();
        assert!(
            chips.iter().all(|rect| rect.y == chips[0].y)
                && chips[..3].iter().all(|rect| rect.width == chips[0].width),
            "the four dates are not four equal parts at the default size: {chips:?}"
        );
    }

    #[test]
    fn a_refused_save_is_reported_rather_than_swallowed() {
        let mut todo = started(&[]);
        let mut context = Context::default();
        todo.on_save(
            &mut context,
            ITEMS,
            StoreResult::Denied(kobo_sdk::StoreError::Unwritable),
        );
        assert!(
            context
                .take_commands()
                .iter()
                .any(|command| matches!(command, Command::Log { .. })),
            "a failed save said nothing"
        );
    }

    #[test]
    fn a_tag_chip_narrows_the_list_to_the_tag_the_owner_wrote() {
        let mut todo = started(&[("milk #shop", false), ("bank #errand", false)]);
        assert_eq!(todo.all_tags(), vec!["shop", "errand"]);
        let mut context = Context::default();
        todo.on_action(&mut context, action_id(&tag_action("shop")));
        assert_eq!(todo.filter.as_deref(), Some("shop"));
        assert_eq!(todo.ordered(), vec![0], "the filter kept the wrong items");
        // Tapping the same chip again lets the whole list back.
        todo.on_action(&mut context, action_id(&tag_action("shop")));
        assert!(todo.filter.is_none());
    }
}

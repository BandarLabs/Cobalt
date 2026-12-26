//! One game on the board: which move it stands at, the words under it, and
//! what turning the page does.
//!
//! The board is as wide as the page and stays where it is. What turns is the
//! position on it and the few lines of text there is room for underneath, so
//! a long note is several pages at one move.

use crate::guess::Guess;
use crate::library::Source;
use crate::prose::{self, Link, Paragraph, Room};
use crate::tree::{Game, START};
use kobo_sdk::{Chrome, Context, DisplayMetrics, ScreenBuilder, Space};

/// Stands in a link for the game after this one.
pub const NEXT_GAME: usize = usize::MAX;

/// Which game of which book or file this is, and what stands around it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Label {
    pub source: Source,
    pub index: u32,
    /// What the list calls it.
    pub name: String,
    /// The part of the book it opens, when it is the first page of one.
    pub section: String,
    /// The name of the game after it.
    pub following: Option<String>,
}

/// The whole game as text.
#[derive(Clone, Debug)]
pub struct Text {
    pub pages: Vec<Vec<Paragraph>>,
    pub page: usize,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub label: Label,
    pub game: Game,
    pub node: usize,
    pub page: usize,
    /// The words for this move, divided for the room under the board.
    pub pages: Vec<Vec<Paragraph>>,
    /// The stops of the line being read.
    line: Vec<usize>,
    /// How many pages the first and the last stop of the game take, which
    /// the count at the foot of the page includes.
    first_pages: usize,
    last_pages: usize,
    /// What the pages were divided for.
    measured: Option<DisplayMetrics>,
    pub text: Option<Text>,
    pub guess: Option<Guess>,
}

/// What a turn of the page came to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Turn {
    Moved,
    NextGame,
    PreviousGame,
}

impl Table {
    /// Opens a game at a move, or at its end when `node` is past it.
    pub fn new(context: &Context, label: Label, game: Game, node: usize, page: usize) -> Self {
        let node = if node < game.nodes.len() {
            node
        } else {
            game.line(START).last().copied().unwrap_or(START)
        };
        let mut table = Self {
            label,
            game,
            node,
            page,
            pages: Vec::new(),
            line: Vec::new(),
            first_pages: 1,
            last_pages: 1,
            measured: None,
            text: None,
            guess: None,
        };
        table.settle(context);
        table
    }

    /// Divides the words again when the move, the panel or the text size is
    /// not the one they were divided for.
    pub fn settle(&mut self, context: &Context) {
        let metrics = context.metrics();
        let room = self.room(&metrics);
        if self.measured != Some(metrics) {
            self.measured = Some(metrics);
            let last = self.last();
            self.first_pages = prose::pages(&self.stop(START), room, &metrics).len();
            self.last_pages = prose::pages(&self.stop(last), room, &metrics).len();
            if self.text.is_some() {
                self.open_text(context);
            }
        }
        self.line = self.game.line(self.game.line_start(self.node));
        self.pages = prose::pages(&self.stop(self.node), room, &metrics);
        self.page = self.page.min(self.pages.len().saturating_sub(1));
    }

    /// Measures everything again, after the page under the board has become
    /// another one.
    pub fn measure_again(&mut self, context: &Context) {
        self.measured = None;
        self.settle(context);
    }

    pub fn room(&self, metrics: &DisplayMetrics) -> Room {
        if self.guess.is_some() {
            return room_under(crate::reading::empty_question(&self.game), false, metrics);
        }
        let page = if self.game.has_board() {
            crate::reading::empty_board(&self.game)
        } else {
            crate::reading::empty_page()
        };
        room_under(page, true, metrics)
    }

    /// The last move that was played.
    pub fn last(&self) -> usize {
        self.game.line(START).last().copied().unwrap_or(START)
    }

    pub fn has_moves(&self) -> bool {
        self.last() != START
    }

    /// The words that belong to one stop.
    fn stop(&self, node: usize) -> Vec<Paragraph> {
        let mut words = if node == START {
            heading(&self.label, &self.game)
        } else {
            Vec::new()
        };
        words.extend(prose::at(&self.game, node));
        if node == self.last() {
            words.extend(prose::ending(&self.game));
            if let Some(following) = &self.label.following {
                let text = format!("Next: {following}");
                words.push(Paragraph {
                    links: vec![Link {
                        node: NEXT_GAME,
                        start: "Next: ".len(),
                        end: text.len(),
                    }],
                    ..Paragraph::plain(text)
                });
            }
        }
        words
    }

    pub fn words(&self) -> &[Paragraph] {
        self.pages.get(self.page).map_or(&[], Vec::as_slice)
    }

    /// The first move of the other line being read, if one is.
    pub fn aside(&self) -> Option<usize> {
        self.line.first().copied().filter(|first| *first != START)
    }

    /// The move of the game itself that the owner is at, or came from.
    pub fn main_node(&self) -> usize {
        let mut node = self.node;
        loop {
            let first = self.game.line_start(node);
            match self.game.nodes[first].host {
                Some(host) if first != START => node = host,
                _ => return node,
            }
        }
    }

    /// Where this is and how much there is, counted in stops of the board.
    ///
    /// A note of several pages is one stop, except at the two ends of the
    /// game. There it would otherwise say that nothing follows while the note
    /// goes on.
    pub fn position(&self) -> (u16, u16) {
        let at = self
            .line
            .iter()
            .position(|node| *node == self.node)
            .unwrap_or(0);
        let count = self.line.len();
        let (page, of) = if self.aside().is_some() {
            (at + 1, count)
        } else if count <= 1 {
            (self.page + 1, self.pages.len())
        } else {
            let before = self.first_pages.saturating_sub(1);
            let of = count + before + self.last_pages.saturating_sub(1);
            let page = if at == 0 {
                1 + self.page
            } else if at + 1 == count {
                at + 1 + before + self.page
            } else {
                at + 1 + before
            };
            (page, of)
        };
        let short = |number: usize| u16::try_from(number).unwrap_or(u16::MAX);
        (short(page), short(of))
    }

    /// Goes to a move, or to the page of its notes that mentions `line`.
    pub fn go(&mut self, context: &Context, node: usize, line: Option<usize>) {
        if node >= self.game.nodes.len() {
            return;
        }
        self.node = node;
        self.page = 0;
        self.settle(context);
        if let Some(line) = line {
            self.page = self
                .pages
                .iter()
                .position(|page| {
                    page.iter()
                        .flat_map(|paragraph| &paragraph.links)
                        .any(|link| link.node == line)
                })
                .unwrap_or(0);
        }
    }

    /// Leaves another line for the notes that mention it.
    pub fn leave_line(&mut self, context: &Context) -> bool {
        let Some(first) = self.aside() else {
            return false;
        };
        let host = self.game.nodes[first].host.unwrap_or(START);
        self.go(context, host, Some(first));
        true
    }

    pub fn turn(&mut self, context: &Context, forward: bool) -> Turn {
        if forward {
            if self.page + 1 < self.pages.len() {
                self.page += 1;
            } else if let Some(next) = self.game.nodes[self.node].next {
                self.go(context, next, None);
            } else if !self.leave_line(context) {
                return Turn::NextGame;
            }
            return Turn::Moved;
        }
        if self.page > 0 {
            self.page -= 1;
        } else if self.aside() == Some(self.node) {
            self.leave_line(context);
        } else if self.node == START {
            return Turn::PreviousGame;
        } else {
            let parent = self.game.nodes[self.node].parent;
            self.go(context, parent, None);
            self.page = self.pages.len().saturating_sub(1);
        }
        Turn::Moved
    }

    /// Opens the whole game as text, at the page with this move on it.
    pub fn open_text(&mut self, context: &Context) {
        let metrics = context.metrics();
        let mut words = heading(&self.label, &self.game);
        words.extend(prose::whole(&self.game));
        let room = room_under(crate::reading::empty_page(), true, &metrics);
        let pages = prose::pages(&words, room, &metrics);
        let at = self.game.nodes[self.main_node()].ply;
        let page = pages
            .iter()
            .rposition(|page| {
                page.iter()
                    .flat_map(|paragraph| &paragraph.links)
                    .map(|link| &self.game.nodes[link.node])
                    .any(|entry| entry.host.is_none() && entry.ply <= at)
            })
            .unwrap_or(0);
        self.text = Some(Text { pages, page });
    }

    /// Turns the text of the whole game. Says whether anything moved.
    pub fn turn_text(&mut self, forward: bool) -> bool {
        let Some(text) = &mut self.text else {
            return false;
        };
        let page = if forward {
            (text.page + 1).min(text.pages.len().saturating_sub(1))
        } else {
            text.page.saturating_sub(1)
        };
        let moved = page != text.page;
        text.page = page;
        moved
    }

    /// What to call the place in the game, for the row that leads back to it.
    pub fn place_name(&self) -> String {
        let node = self.main_node();
        if node == START {
            self.label.name.clone()
        } else {
            format!("{}, {}", self.label.name, self.game.label(node))
        }
    }
}

/// The opening lines of a game: what it is, who played it, where and when.
fn heading(label: &Label, game: &Game) -> Vec<Paragraph> {
    let players = match (game.tag("White"), game.tag("Black")) {
        (Some(white), Some(black)) => Some(format!("{white} \u{2013} {black}")),
        _ => None,
    };
    let name = if label.section.is_empty() {
        label.name.clone()
    } else {
        label.section.clone()
    };
    let mut facts = Vec::new();
    if !label.section.is_empty() && label.name != "Introduction" {
        facts.push(label.name.clone());
    }
    facts.extend(players.filter(|players| *players != name));
    let mut place = game.tag("Event").unwrap_or_default().to_owned();
    let book = match &label.source {
        Source::Book(key) => crate::books::Book::named(key).map(|book| book.title),
        Source::File(_) => None,
    };
    if book == Some(place.as_str()) {
        place.clear();
    }
    let year = game
        .tag("Date")
        .and_then(|date| date.get(..4))
        .filter(|year| year.bytes().all(|digit| digit.is_ascii_digit()));
    if let Some(year) = year.filter(|year| !place.contains(year)) {
        if !place.is_empty() {
            place.push_str(", ");
        }
        place.push_str(year);
    }
    facts.push(place);
    facts.extend(game.tag("Opening").map(str::to_owned));
    let facts = facts
        .into_iter()
        .filter(|fact| !fact.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let mut words = vec![Paragraph::bold(name)];
    if !facts.is_empty() {
        words.push(Paragraph::plain(prose::printed(&facts)));
    }
    words
}

/// The room left for words under everything already on `page`.
pub fn room_under(page: ScreenBuilder, hides_bar: bool, metrics: &DisplayMetrics) -> Room {
    let layout = page
        .build()
        .with_auto_hidden_top_bar(hides_bar)
        .layout_with(metrics, &Chrome::with_back(true));
    let gap = metrics.space(Space::Tight);
    let used = layout.content_used();
    let mut height = layout.content.height;
    if used > 0 {
        height -= used + gap;
        // Held sideways, the board gives way to the words rather than the
        // other way about, down to squares a finger can still find.
        if metrics.width > metrics.height {
            let smallest = 8 * metrics.touch_target_minimum();
            height = height.max(layout.content.height - smallest - gap);
        }
    }
    Room {
        width: metrics.width - 2 * metrics.screen_margin(),
        height,
        gap,
    }
}

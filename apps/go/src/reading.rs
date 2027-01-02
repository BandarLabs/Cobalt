//! What the owner does with game records: the old games that come with the
//! app, the ones kept or sent, and the game just finished.

use kobo_sdk::prelude::*;

use crate::library::News;
use crate::masters;
use crate::rules::{Board, MAX_LINES};
use crate::sgf;
use crate::table::{Ending, Opponent, Stage};
use crate::thinker;
use crate::viewer::Viewer;
use crate::{App, Asking, Page};

/// The name the game on the board is kept under while it is gone through.
pub const OWN: &str = "this-game";

/// How many positions of a game are looked at to see who was ahead.
const LOOKS: usize = 48;
/// How many random games each of them gets.
const LOOK_GAMES: u32 = 48;

/// Who was ahead through a game, worked out a position at a time.
#[derive(Clone, Debug)]
pub struct Survey {
    viewer: Viewer,
    /// The moves looked at, evenly through the game.
    pub stops: Vec<usize>,
    /// How far Black was ahead at each, in points, as far as it has got.
    pub leads: Vec<f32>,
}

impl Survey {
    pub fn new(viewer: &Viewer) -> Self {
        let length = viewer.record().length(viewer.node);
        let count = LOOKS.min(length);
        let mut stops: Vec<usize> = (0..=count)
            .map(|index| index * length / count.max(1))
            .collect();
        stops.dedup();
        let mut viewer = viewer.clone();
        viewer.trial = None;
        Self {
            viewer,
            stops,
            leads: Vec::new(),
        }
    }

    /// Whether this is about the same line of the same game.
    pub fn is_of(&self, viewer: &Viewer) -> bool {
        let end = |viewer: &Viewer| viewer.record().end_of(viewer.node);
        self.viewer.records == viewer.records
            && self.viewer.game == viewer.game
            && end(&self.viewer) == end(viewer)
    }

    pub fn done(&self) -> bool {
        self.leads.len() >= self.stops.len()
    }

    /// Looks at the next position.
    pub fn look(&mut self) {
        let Some(&stop) = self.stops.get(self.leads.len()) else {
            return;
        };
        let mut there = self.viewer.clone();
        there.go_to(stop);
        let record = there.record();
        let board = record.seen(there.node).board;
        let komi = record.komi_halves.unwrap_or(0);
        let lead = thinker::lead(&board, there.turn(), komi, LOOK_GAMES, stop as u64 + 1);
        self.leads.push(lead);
    }

    /// The first `count` leads without their spikes. In the middle of an
    /// exchange a few random games see stones about to be lost that no player
    /// would lose, so each is taken together with those round it.
    pub fn steady(&self, count: usize) -> Vec<f32> {
        let leads = &self.leads[..count.min(self.leads.len())];
        let near = |of: &[f32], index: usize, reach: usize| -> Vec<f32> {
            of[index.saturating_sub(reach)..(index + reach + 1).min(of.len())].to_vec()
        };
        let middles: Vec<f32> = (0..leads.len())
            .map(|index| {
                let mut round = near(leads, index, 2);
                round.sort_by(f32::total_cmp);
                round[round.len() / 2]
            })
            .collect();
        (0..middles.len())
            .map(|index| {
                let round = near(&middles, index, 1);
                #[allow(clippy::cast_precision_loss, reason = "three at most")]
                let count = round.len() as f32;
                round.iter().sum::<f32>() / count
            })
            .collect()
    }

    /// Which of the positions is nearest to a move.
    pub fn nearest(&self, number: usize) -> usize {
        (0..self.stops.len())
            .min_by_key(|&index| self.stops[index].abs_diff(number))
            .unwrap_or(0)
    }
}

impl App {
    /// Opens a record: at once when it came with the app or is the game on
    /// the board, and otherwise when the shelf has given it back.
    pub fn open_record(&mut self, context: &mut Context, file: &str) {
        let text = if file == OWN {
            self.table.as_ref().map(crate::table::Table::record)
        } else {
            masters::text(file).map(str::to_owned)
        };
        let Some(text) = text else {
            if file != OWN {
                self.library.open(context, file);
            }
            return;
        };
        if let Ok(records) = sgf::read(text.as_bytes()) {
            let (game, node) = self.reopen.take().unwrap_or((0, 0));
            self.viewer = Some(Viewer::new(file.to_owned(), records, game, node));
            self.come_to(context, Page::Record);
            self.keep_record_place(context);
        }
    }

    /// Whether the record being read is one that cannot be removed.
    pub fn reading_fixed(&self) -> bool {
        let file = self.viewer.as_ref().map(|viewer| viewer.file.as_str());
        file.is_some_and(|file| file == OWN || masters::find(file).is_some())
    }

    /// The page a record was opened from.
    pub fn shelf_behind(&self) -> Page {
        match &self.viewer {
            Some(viewer) if viewer.file == OWN => Page::Game,
            Some(viewer) if masters::find(&viewer.file).is_some() => Page::Masters,
            Some(viewer) if viewer.records.len() > 1 => Page::Games,
            _ => Page::Records,
        }
    }

    /// Goes through the game that has just finished, from its last move.
    pub fn review(&mut self, context: &mut Context) {
        self.reopen = None;
        self.open_record(context, OWN);
        self.keep_record_place(context);
    }

    pub fn keep_record_place(&mut self, context: &mut Context) {
        if let Some(viewer) = &self.viewer {
            self.progress.record = Some((viewer.file.clone(), viewer.game, viewer.node));
            self.save_progress(context);
        }
    }

    pub fn step_record(&mut self, context: &mut Context, forward: bool) {
        self.ghost = None;
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        if viewer.trial.is_some() {
            // The reader's own moves have no next one, and turning back takes
            // the last of them off.
            if !forward {
                viewer.untry();
            }
            return;
        }
        let moved = if forward {
            viewer.forward()
        } else {
            viewer.back()
        };
        if moved {
            self.keep_record_place(context);
        }
    }

    /// A tap on the board of a record: a lettered way on is followed, and any
    /// other point is somewhere to try a move.
    pub fn tap_record(&mut self, context: &mut Context, point: usize, steady: bool) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        if viewer.trial.is_none() && viewer.follow(point) {
            self.ghost = None;
            self.keep_record_place(context);
        } else if !viewer.allows(point) {
            self.ghost = None;
        } else if steady || self.ghost == Some(point) {
            self.ghost = None;
            // It is allowed, as was just asked.
            let _ = viewer.try_move(point);
        } else {
            self.ghost = Some(point);
        }
    }

    /// A tap on the graph goes to the move under it.
    pub fn tap_graph(&mut self, context: &mut Context, x: u32) {
        let width = u32::try_from(context.metrics().width).unwrap_or(1);
        let Some((survey, viewer)) = self.survey.as_ref().zip(self.viewer.as_mut()) else {
            return;
        };
        let place = crate::cover::along_graph(x, width, survey.stops.len());
        viewer.go_to(survey.stops[place]);
        self.keep_record_place(context);
    }

    pub fn keep_game_record(&mut self, context: &mut Context) {
        let Some(table) = &self.table else { return };
        let title = match table.opponent {
            Opponent::Computer => "Against the computer",
            Opponent::Person => "Two players",
        };
        let detail = format!(
            "{} lines, {}, {}",
            table.game.board().lines(),
            crate::library::moves(table.game.moves().len()),
            table.result()
        );
        self.library.keep(context, title, &detail, table.record());
    }

    pub fn library_news(&mut self, context: &mut Context, news: News) {
        match news {
            News::Nothing => return,
            News::Changed | News::NotOpened => {
                if news == News::NotOpened && self.reopen.take().is_some() {
                    // The record left open last time is gone.
                    self.progress.record = None;
                }
                if !matches!(self.page, Page::Home | Page::Records) {
                    return;
                }
            }
            News::KeptOwn => {
                if let Some(table) = &mut self.table {
                    table.kept = true;
                }
                self.save_game(context);
                if self.page != Page::Game {
                    return;
                }
                self.note = Some("Kept in your records".to_owned());
            }
            News::Opened(file, records) => {
                let at = self.reopen.take();
                let several = records.len() > 1;
                // Reading it took a moment, and the owner may have gone
                // somewhere else in that time.
                if !matches!(self.page, Page::Home | Page::Records) {
                    return;
                }
                let (game, node) = at.unwrap_or((0, 0));
                self.viewer = Some(Viewer::new(file, records, game, node));
                self.come_to(
                    context,
                    if several && at.is_none() {
                        Page::Games
                    } else {
                        Page::Record
                    },
                );
                self.keep_record_place(context);
            }
        }
        self.show(context);
    }

    pub fn act_record(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        match self.page {
            Page::Masters => {
                let chosen = masters::ALL.iter().enumerate();
                let mut chosen = chosen.filter(|(index, _)| is(&format!("master-{index}")));
                if let Some((_, master)) = chosen.next() {
                    self.reopen = None;
                    self.open_record(context, master.file);
                }
                return;
            }
            Page::Records => {
                let kept = self.library.kept.iter().enumerate();
                let mut chosen = kept.filter(|(index, _)| is(&format!("record-{index}")));
                if let Some((_, record)) = chosen.next() {
                    let file = record.file.clone();
                    self.reopen = None;
                    self.open_record(context, &file);
                }
                return;
            }
            _ => {}
        }
        if is("next-move") {
            self.step_record(context, true);
        } else if is("last-move") {
            self.step_record(context, false);
        } else if is("to-game") {
            if let Some(viewer) = &mut self.viewer {
                viewer.trial = None;
            }
            self.ghost = None;
        } else if is("play-here") {
            if let Some(point) = self.ghost {
                self.tap_record(context, point, true);
            }
        } else if is("letters") {
            self.progress.bare = !self.progress.bare;
            self.save_progress(context);
        } else if is("comment") {
            self.come_to(context, Page::Comment);
        } else if is("go-to") {
            self.come_to(context, Page::GoTo);
        } else if is("graph") {
            self.come_to(context, Page::Graph);
            let viewer = self.viewer.as_ref();
            // Looking through a game takes a while, so what was found is kept
            // for as long as the same game is being read.
            let kept = self.survey.as_ref().zip(viewer);
            if !kept.is_some_and(|(survey, viewer)| survey.is_of(viewer)) {
                self.survey = viewer.map(Survey::new);
            }
        } else if is("open-move") {
            self.come_to(context, Page::Record);
        } else if is("remove") && !self.reading_fixed() {
            self.asking = Some(Asking::RemoveRecord);
        } else if let Some(viewer) = &mut self.viewer {
            if self.page == Page::GoTo {
                let stop = viewer
                    .stops()
                    .into_iter()
                    .find(|stop| is(&format!("stop-{stop}")));
                if let Some(stop) = stop {
                    viewer.go_to(stop);
                    self.come_to(context, Page::Record);
                    self.keep_record_place(context);
                }
            } else if self.page == Page::Games {
                let game = (0..viewer.records.len()).find(|game| is(&format!("game-{game}")));
                if let Some(game) = game {
                    viewer.choose_game(game);
                    self.come_to(context, Page::Record);
                    self.keep_record_place(context);
                }
            }
        }
    }

    pub fn remove_record(&mut self, context: &mut Context) {
        if let Some(viewer) = self.viewer.take() {
            self.library.remove(context, &viewer.file);
            self.progress.record = None;
            self.come_to(context, Page::Records);
        }
    }

    pub fn give_up(&mut self, context: &mut Context) {
        self.stop_thinking(context);
        self.ghost = None;
        if let Some(table) = &mut self.table {
            if table.stage == Stage::Playing {
                // Against the computer only the owner can give up here, even
                // while it is the computer's turn.
                let loser = match table.opponent {
                    Opponent::Computer => table.side,
                    Opponent::Person => table.game.turn(),
                };
                table.stage = Stage::Over(Ending::Resigned(loser));
            }
        }
        self.save_game(context);
    }
}

/// The board of an old game after a move, and where that move was.
pub fn position(file: &str, number: usize) -> (Board, Option<usize>) {
    let seen = || {
        let text = masters::text(file)?;
        let record = sgf::read(text.as_bytes()).ok()?.into_iter().next()?;
        Some(record.seen(record.at_move(0, number)))
    };
    // Every one of them is read by a test, so there is always a board.
    seen().map_or_else(
        || (Board::new(MAX_LINES), None),
        |seen| (seen.board, seen.last),
    )
}

//! What the owner does with the problems, the old books and the lessons.

use kobo_sdk::prelude::*;

use crate::books::{Old, Trying};
use crate::lessons::{self, Pupil};
use crate::problems::{Attempt, Problem, Set};
use crate::screens::LIST_PAGE;
use crate::{App, Page};

impl App {
    /// The ids of a list's problems, in order.
    pub fn listed(&self, set: Set) -> Vec<&'static str> {
        if set.is_book() {
            let books = self.old.iter().filter(|old| old.set() == set);
            books.map(|old| old.id).collect()
        } else {
            let problems = self.problems.iter().filter(|problem| problem.set() == set);
            problems.map(|problem| problem.id).collect()
        }
    }

    pub fn is_solved(&self, id: &str) -> bool {
        self.progress.solved.contains(id)
    }

    /// The problem being shown: its list and its id.
    pub fn at_problem(&self) -> Option<(Set, &'static str)> {
        if self.page == Page::Old {
            let old = &self.old[self.trying.as_ref()?.index];
            Some((old.set(), old.id))
        } else {
            let problem = &self.problems[self.attempt.as_ref()?.index];
            Some((problem.set(), problem.id))
        }
    }

    /// The problem to go on with in a list: the last one opened, when it is in
    /// this list, and otherwise the first not solved yet.
    pub fn due(&self, set: Set) -> Option<&'static str> {
        let listed = self.listed(set);
        let last = self.progress.problem.as_ref().map(|(id, _)| id.as_str());
        let last = listed.iter().find(|id| Some(**id) == last);
        last.or_else(|| listed.iter().find(|id| !self.is_solved(id)))
            .copied()
    }

    /// The page of a list its next problem is on.
    pub fn leaf_of(&self, set: Set) -> usize {
        let due = self.due(set);
        let listed = self.listed(set);
        let place = listed.iter().position(|id| Some(*id) == due);
        place.unwrap_or(0) / LIST_PAGE
    }

    pub fn list_behind(&self) -> Page {
        self.at_problem()
            .map_or(Page::Sets, |(set, _)| Page::List(set))
    }

    /// Opens a problem by its id, at the start or where it was left.
    fn set_out(&mut self, id: &str, trail: &[usize]) -> Option<Page> {
        if let Some(index) = self.problems.iter().position(|problem| problem.id == id) {
            self.attempt = Some(Attempt::resume(index, &self.problems[index], trail));
            return Some(Page::Problem);
        }
        let index = self.old.iter().position(|old| old.id == id)?;
        self.trying = Some(Trying::new(index, &self.old[index], trail));
        Some(Page::Old)
    }

    fn open_problem(&mut self, context: &mut Context, id: &str) {
        if let Some(page) = self.set_out(id, &[]) {
            self.come_to(context, page);
            self.keep_problem_place(context);
        }
    }

    /// Goes back to the problem that was open when the app was closed.
    pub fn reopen_problem(&mut self) {
        if let Some((id, trail)) = self.progress.problem.clone() {
            if let Some(page) = self.set_out(&id, &trail) {
                self.page = page;
            }
        }
    }

    fn keep_problem_place(&mut self, context: &mut Context) {
        let Some((_, id)) = self.at_problem() else {
            return;
        };
        let trail = if self.page == Page::Old {
            self.trying.as_ref().map(Trying::trail)
        } else {
            let attempt = self.attempt.as_ref();
            if attempt.is_some_and(Attempt::solved) {
                self.progress.solved.insert(id.to_owned());
            }
            attempt.map(|attempt| attempt.trail().to_vec())
        };
        self.progress.problem = Some((id.to_owned(), trail.unwrap_or_default()));
        self.save_progress(context);
    }

    /// Whether a stone could be put on this point of the problem.
    pub fn may_try(&self, point: usize) -> bool {
        // More of the board may be drawn than the problem needs.
        let drawn = self.drawn.as_ref();
        if drawn.is_none_or(|drawn| drawn.sheet.centre(point).is_none()) {
            return false;
        }
        if self.page == Page::Old {
            let trying = self.trying.as_ref();
            trying.is_some_and(|trying| trying.game.allows(point).is_ok())
        } else {
            let attempt = self.attempt.as_ref();
            attempt.is_some_and(|attempt| attempt.allows(point))
        }
    }

    pub fn tap_problem(&mut self, context: &mut Context, point: usize, steady: bool) {
        if !self.may_try(point) {
            // Only a book's problem can be asked why. The others are over, or
            // the point has a stone on it for everybody to see.
            if let (Page::Old, Some(trying)) = (self.page, &self.trying) {
                self.note = trying
                    .game
                    .allows(point)
                    .err()
                    .map(|refusal| refusal.words().to_owned());
            }
        } else if steady || self.ghost == Some(point) {
            self.play_problem(context, point);
        } else {
            self.ghost = Some(point);
        }
    }

    fn play_problem(&mut self, context: &mut Context, point: usize) {
        self.ghost = None;
        let played = if self.page == Page::Old {
            let trying = self.trying.as_mut();
            trying.is_some_and(|trying| trying.play(point).is_ok())
        } else {
            let problems = &self.problems;
            let attempt = self.attempt.as_mut();
            attempt.is_some_and(|attempt| attempt.play(&problems[attempt.index], point))
        };
        if played {
            self.keep_problem_place(context);
        }
    }

    pub fn undo_problem(&mut self, context: &mut Context) {
        self.ghost = None;
        let undone = if self.page == Page::Old {
            let trying = self.trying.as_mut();
            trying.is_some_and(|trying| trying.game.take_back(1))
        } else {
            let problems = &self.problems;
            let attempt = self.attempt.as_mut();
            attempt.is_some_and(|attempt| attempt.undo(&problems[attempt.index]))
        };
        if undone {
            self.keep_problem_place(context);
        } else {
            self.note = Some(kobo_sdk::game::NOTHING_TO_UNDO.to_owned());
        }
    }

    /// The next problem of the same list not solved yet, going round to the
    /// start, or just the next one when all of them are.
    fn next_problem(&self) -> Option<&'static str> {
        let (set, id) = self.at_problem()?;
        let listed = self.listed(set);
        let here = listed.iter().position(|other| *other == id)?;
        let after = || (1..listed.len()).map(|step| listed[(here + step) % listed.len()]);
        after()
            .find(|id| !self.is_solved(id))
            .or_else(|| after().next())
    }

    pub fn act_study(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        match self.page {
            Page::Sets => {
                if let Some(set) = Set::ALL.into_iter().find(|set| is(set.name())) {
                    self.come_to(context, Page::List(set));
                    self.leaf = self.leaf_of(set);
                }
            }
            Page::List(set) => {
                let listed = self.listed(set).into_iter();
                let chosen = listed.into_iter().find(|id| is(&format!("problem-{id}")));
                if let Some(id) = chosen {
                    self.open_problem(context, id);
                }
            }
            Page::Problem | Page::Old => {
                if is("answer") {
                    self.ghost = None;
                    if let Some(attempt) = &mut self.attempt {
                        attempt.show(&self.problems[attempt.index]);
                    }
                } else if is("solved") {
                    if let Some((_, id)) = self.at_problem() {
                        if !self.progress.solved.remove(id) {
                            self.progress.solved.insert(id.to_owned());
                        }
                        self.save_progress(context);
                    }
                } else if is("next") {
                    if let Some(id) = self.next_problem() {
                        self.open_problem(context, id);
                    }
                } else if is("play-here") {
                    if let Some(point) = self.ghost {
                        self.play_problem(context, point);
                    }
                }
            }
            Page::Lessons => {
                let chosen = (0..lessons::ALL.len()).find(|index| is(&format!("lesson-{index}")));
                if let Some(index) = chosen {
                    self.open_lesson(context, index);
                }
            }
            Page::Lesson => {
                let index = self.pupil.as_ref().map_or(0, |pupil| pupil.index);
                if is("lesson-again") {
                    self.open_lesson(context, index);
                } else if is("lesson-next") && index + 1 < lessons::ALL.len() {
                    self.open_lesson(context, index + 1);
                } else if is("new") {
                    self.open_setup(context);
                }
            }
            _ => {}
        }
    }

    fn open_lesson(&mut self, context: &mut Context, index: usize) {
        self.pupil = Some(Pupil::new(index));
        self.progress.lesson = index;
        self.come_to(context, Page::Lesson);
        self.save_progress(context);
    }

    pub fn tap_lesson(&mut self, context: &mut Context, point: usize) {
        let Some(pupil) = &mut self.pupil else { return };
        let before = pupil.done;
        pupil.tap(point);
        if pupil.done && !before && self.progress.learned.insert(pupil.index) {
            self.save_progress(context);
        }
    }

    /// The lesson to go on with.
    pub fn due_lesson(&self) -> usize {
        (0..lessons::ALL.len())
            .find(|index| !self.progress.learned.contains(index))
            .unwrap_or(0)
    }

    /// A problem to show on the first page: the next one in the first list
    /// that still has one.
    pub fn due_problem(&self) -> Option<&Problem> {
        let id = Set::ALL
            .into_iter()
            .filter(|set| !set.is_book())
            .find_map(|set| self.listed(set).into_iter().find(|id| !self.is_solved(id)))
            .or_else(|| self.problems.first().map(|problem| problem.id))?;
        self.problems.iter().find(|problem| problem.id == id)
    }

    pub fn old_shown(&self) -> Option<(&Old, &Trying)> {
        let trying = self.trying.as_ref()?;
        Some((&self.old[trying.index], trying))
    }
}

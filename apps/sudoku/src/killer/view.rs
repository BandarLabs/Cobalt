//! The screens. The board is a picture drawn at the size it is shown, so each
//! screen first finds the largest board that leaves room for everything else.
use super::draw::{self, BoardArt, KeysArt, SheetArt, Small};
use super::explain::{self, Plan};
use super::game::{bit, digits_in};
use super::sheet::{Entry, Progress, SheetPlan};
use super::steps::{self, Step};
use super::{fit, Killer, Lesson, View};
use crate::grid::{Level, CELLS};
use crate::pages;
use crate::recover::Wording;
use kobo_sdk::game as chrome;
use kobo_sdk::{
    Chrome, Context, DisplayMetrics, Glyph, Node, NodeId, PictureHandle, PictureLink, Screen,
    ScreenBuilder, Space, TilePicture,
};

// Named as type rather than photographs, so that on a dark screen the board
// turns with the page, as the classic one does.
const BOARD: PictureHandle = PictureHandle::typeset(1);
const KEYS: PictureHandle = PictureHandle::typeset(2);
const SHEET: PictureHandle = PictureHandle::typeset(3);
/// Taller than any panel, because the size is worked out here and the runtime
/// only has to place the picture.
const ANY_HEIGHT_MM: u16 = 400;
/// How tall the digit keys are at the least and at the most, in tenths of a
/// millimetre. A thumb covers nine millimetres.
const KEY_TENTH_MM: (i32, i32) = (90, 125);

/// The longest line that ever stands over the board.
const LONGEST: &str = "Cage 27 needs 11 in 3 squares · 40 left";

/// The width of a square and the height of the digit keys, which share out
/// the page between them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Fit {
    pub cell: i32,
    pub keys: i32,
    /// Whether the way to the classic kind stands over the board. A small
    /// panel with large text has no room for it there, and has it in More.
    pub roomy: bool,
}

/// The largest size from `least` to `most` that `fits`. A smaller size always
/// fits where a larger one does, so halving the range finds it in a few
/// layouts. Nothing under `least`, a finger's width, is worth trying.
pub(crate) fn largest(least: i32, most: i32, fits: impl Fn(i32) -> bool) -> i32 {
    let (mut low, mut high) = (least, most.max(least));
    while low < high {
        let middle = low + (high - low + 1) / 2;
        if fits(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

/// Whether a screen has room for everything on it, with every picture drawn
/// pixel for pixel. The runtime shrinks one that is too tall, and a board made
/// a single pixel smaller has soft lines all over it.
fn whole(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    let chrome = Chrome::measuring(true);
    let layout = screen.layout_with(metrics, &chrome);
    let drawn = |id: NodeId| {
        layout.nodes.iter().find(|node| node.id == id).map(|node| {
            let pixels = |value: i32| u32::try_from(value).unwrap_or(0);
            (pixels(node.rect.width), pixels(node.rect.height))
        })
    };
    screen.nodes.iter().all(|node| match node {
        Node::Picture { id, source, .. } => drawn(*id) == Some(*source),
        _ => true,
    }) && !screen.diagnostics(metrics, &chrome).has_errors()
}

fn picture(handle: PictureHandle, (width, height): (i32, i32)) -> TilePicture {
    let pixels = |value: i32| u32::try_from(value).unwrap_or(0);
    TilePicture::new(handle, pixels(width), pixels(height))
}

/// "1 square" or "3 squares".
fn squares(count: usize) -> String {
    if count == 1 {
        "1 square".into()
    } else {
        format!("{count} squares")
    }
}

/// Text at this size leaves no room for a sentence beside the count.
fn brief(metrics: &DisplayMetrics) -> bool {
    metrics.text_scale.percent() > 100
}

/// Adds the board, with somewhere to tap for each of its squares.
fn with_board(builder: ScreenBuilder, cell: i32) -> ScreenBuilder {
    let side = draw::side(cell);
    builder
        .unframed_picture(picture(BOARD, (side, side)), ANY_HEIGHT_MM)
        .picture_links(draw::links(cell))
}

impl Killer {
    pub(crate) fn screen(&self, context: &Context) -> Screen {
        let metrics = context.metrics();
        if !self.keep.loaded {
            return self.keep.screen(
                context,
                &Wording {
                    title: "Cannot open puzzles",
                    kept: "Your saved puzzles have been kept.",
                    explain: "Your saved puzzles stay on the Kobo as a separate copy, and Killer Sudoku starts again on the first Easy puzzle.",
                },
                pages::CLASSIC,
            );
        }
        match self.view {
            View::Play => self.play_screen(self.fit(metrics), &metrics),
            View::Sums => self.sums_screen(&metrics),
            View::Step => match &self.lesson {
                Some(lesson) => {
                    let plan = self.plan(lesson, metrics);
                    let page = lesson.page.min(plan.pages.len().saturating_sub(1));
                    let (step, words) = &plan.pages[page];
                    let last = page + 1 == plan.pages.len();
                    self.step_screen(lesson, *step, words, plan.cell, (page == 0, last))
                }
                None => self.play_screen(self.fit(metrics), &metrics),
            },
            View::Puzzles => {
                let plan = self.sheet_plan(&metrics);
                let (listed, at) = self.listed(plan);
                self.list_screen(
                    picture(SHEET, plan.size()),
                    plan.links(listed.len(), |place| draw::puzzle_name(listed[place])),
                    at,
                )
            }
            View::Restart => {
                pages::restart("Killer Sudoku", "Clear answers and notes. You can undo.")
            }
            View::Help => pages::rules(&self.help_pages(context), self.help_page),
        }
    }

    /// Sends the pixels of whichever pictures on the coming screen are not
    /// already with the runtime.
    pub(crate) fn put_pictures(&mut self, context: &mut Context) {
        if !self.keep.loaded {
            return;
        }
        let metrics = context.metrics();
        let mut letters = std::mem::take(&mut self.letters);
        let board = match (self.view, &self.lesson) {
            (View::Help | View::Puzzles | View::Restart, _) => None,
            (View::Step, Some(lesson)) => {
                let plan = self.plan(lesson, metrics);
                let page = lesson.page.min(plan.pages.len().saturating_sub(1));
                let step = &lesson.steps[plan.pages[page].0];
                Some(self.step_art(step, plan.cell))
            }
            _ => Some(self.board_art(self.fit(metrics).cell)),
        };
        if let Some(art) = board {
            if self.held.board.as_ref() != Some(&art) {
                let drawn = art.draw(&self.puzzles[art.puzzle], &mut letters);
                let (width, height, grey) = drawn.into_picture();
                let _ = context.put_picture(BOARD, width, height, grey);
                self.held.board = Some(art);
            }
        }
        if matches!(self.view, View::Play | View::Sums) && !self.finished() {
            let art = self.keys_art(&metrics);
            if self.held.keys.as_ref() != Some(&art) {
                let (width, height, grey) = art.draw(&mut letters).into_picture();
                let _ = context.put_picture(KEYS, width, height, grey);
                self.held.keys = Some(art);
            }
        }
        if self.view == View::Puzzles {
            let art = self.sheet_art(&metrics);
            if self.held.sheet.as_ref() != Some(&art) {
                let drawn = art.draw(&self.puzzles, &mut letters);
                let (width, height, grey) = drawn.into_picture();
                let _ = context.put_picture(SHEET, width, height, grey);
                self.held.sheet = Some(art);
            }
        }
        self.letters = letters;
    }

    fn board_art(&self, cell: i32) -> BoardArt {
        let position = &self.game.position;
        // A finished board is shown clean, as the solution is printed.
        let selected = position.selected.filter(|_| !self.finished());
        let same = selected.map_or(self.lit, |square| {
            Some(position.board[square]).filter(|&digit| digit != 0)
        });
        BoardArt {
            puzzle: self.game.puzzle,
            cell,
            digits: position.board.to_vec(),
            notes: position.notes.to_vec(),
            selected,
            same: same.filter(|_| !self.finished()),
            wrong: if self.game.checking {
                (0..CELLS)
                    .filter(|&cell| self.game.wrong(cell, &self.puzzles))
                    .collect()
            } else {
                Vec::new()
            },
            ..BoardArt::default()
        }
    }

    fn step_art(&self, step: &Step, cell: i32) -> BoardArt {
        let mut notes = vec![0; CELLS];
        for &(cell, bits) in &step.notes {
            notes[cell] = bits;
        }
        BoardArt {
            puzzle: self.game.puzzle,
            cell,
            digits: self.game.position.board.to_vec(),
            notes,
            because: step.because.clone(),
            target: step.target.clone(),
            struck: step.struck.clone(),
            ..BoardArt::default()
        }
    }

    fn keys_art(&self, metrics: &DisplayMetrics) -> KeysArt {
        let fit = self.fit(*metrics);
        let position = &self.game.position;
        let marked = match position.selected {
            Some(cell) if self.game.pencil => position.notes[cell],
            Some(_) => 0,
            None => self.lit.map_or(0, bit),
        };
        KeysArt {
            size: (draw::side(fit.cell), fit.keys),
            gap: metrics.space(Space::Tight),
            corner: metrics.tenth_mm(kobo_ui::BUTTON_RADIUS_TENTH_MM),
            cap: metrics.tenth_mm(26) * metrics.text_scale.percent() / 100,
            small: metrics.tenth_mm(15),
            left: position.board.iter().fold([9; 9], |mut left, &digit| {
                if let Some(count) = usize::from(digit)
                    .checked_sub(1)
                    .and_then(|key| left.get_mut(key))
                {
                    *count = usize::saturating_sub(*count, 1);
                }
                left
            }),
            pencil: self.game.pencil,
            marked,
        }
    }

    /// How the play screen is shared between the board and the keys. The board
    /// takes what it can use first and the keys what is left, up to the size
    /// of a thumb.
    pub(crate) fn fit(&self, metrics: DisplayMetrics) -> Fit {
        let finished = self.finished();
        if let Some((measured, ended, fit)) = self.fitted.get() {
            if measured == metrics && ended == finished {
                return fit;
            }
        }
        let fit = if finished {
            self.fit_ending(&metrics)
        } else {
            self.fit_playing(&metrics)
        };
        self.fitted.set(Some((metrics, finished, fit)));
        fit
    }

    /// The board on the ending page, which has a heading over it and no keys.
    fn fit_ending(&self, metrics: &DisplayMetrics) -> Fit {
        let most = draw::largest(metrics.content_width());
        // Nothing on a finished board is tapped, so it may go under a finger's
        // width where a small panel has large text.
        let least = metrics.touch_target_minimum() / 2;
        let fits = |cell: i32, roomy: bool| {
            let fit = Fit {
                cell,
                keys: 0,
                roomy,
            };
            whole(&self.play_screen(fit, metrics), metrics)
        };
        let roomy = fits(least, true);
        Fit {
            cell: largest(least, most, |cell| fits(cell, roomy)),
            keys: 0,
            roomy,
        }
    }

    fn fit_playing(&self, metrics: &DisplayMetrics) -> Fit {
        let most = draw::largest(metrics.content_width());
        let touch = metrics.touch_target_minimum();
        let fits = |cell: i32, keys: i32, roomy: bool| {
            let fit = Fit { cell, keys, roomy };
            whole(&self.unsolved(fit, metrics, None).build(), metrics)
        };
        let roomy = fits(touch, touch, true);
        let thumb = metrics.tenth_mm(KEY_TENTH_MM.0).max(touch);
        // Only a small panel with large text has to go under a thumb's width.
        let least = [thumb, touch]
            .into_iter()
            .find(|&keys| fits(touch, keys, roomy))
            .unwrap_or(touch);
        let cell = largest(touch, most, |cell| fits(cell, least, roomy));
        let keys = largest(least, metrics.tenth_mm(KEY_TENTH_MM.1), |keys| {
            fits(cell, keys, roomy)
        });
        Fit { cell, keys, roomy }
    }

    fn head(&self, brief: bool, roomy: bool) -> ScreenBuilder {
        ScreenBuilder::new("sudoku").game_top_bar(
            self.title(brief),
            self.menu,
            self.more_items(roomy),
        )
    }

    /// The puzzle's grade and number, with less in front of them at the
    /// larger text sizes, where Rules and More leave no room for it.
    pub(crate) fn title(&self, brief: bool) -> String {
        let puzzle = self.puzzle();
        // The end of a puzzle names it over the board instead.
        if self.finished() && !brief {
            return "Killer Sudoku".into();
        }
        if brief {
            return format!("{} {}", puzzle.level.name(), puzzle.number);
        }
        format!("Killer · {} {}", puzzle.level.name(), puzzle.number)
    }

    /// The game's own entries in More, after New game, with the ones the
    /// classic kind has too in the same order. Retry saving is there only
    /// while a save has failed, because the line over the board sends the
    /// player here for it.
    fn more_items(&self, roomy: bool) -> Vec<(&'static str, &'static str)> {
        let mut items = Vec::with_capacity(7);
        if self.keep.failed() {
            items.push(("retry-save", "Retry saving"));
        }
        items.push(("restart", "Restart puzzle"));
        if !self.finished() {
            items.push((
                "checking",
                if self.game.checking {
                    "Hide mistakes"
                } else {
                    "Show mistakes"
                },
            ));
            items.push(("step", "Show a step"));
            items.push(("sums", "Cage sums"));
            items.push(("fill-notes", "Fill in notes"));
        }
        if !roomy {
            items.push(pages::CLASSIC);
        }
        items
    }

    fn play_screen(&self, fit: Fit, metrics: &DisplayMetrics) -> Screen {
        let brief = brief(metrics);
        if !self.finished() {
            return self.unsolved(fit, metrics, Some(&self.line(brief))).build();
        }
        let puzzle = self.puzzle();
        let level = puzzle.level;
        let (solved, graded) = (self.solved_in(level), self.graded(level));
        let head = over_board(self.head(brief, fit.roomy), fit, metrics, |words| {
            words.heading("Puzzle complete")
        })
        .section_with_value(
            format!("{} {}", level.name(), puzzle.number),
            if brief {
                format!("{solved} of {graded}")
            } else {
                format!("{solved} of {graded} {} solved", level.name())
            },
        );
        with_board(head, fit.cell)
            .secondary(self.solved_line())
            .game_actions(
                true,
                [("puzzles", "Puzzles"), ("next-puzzle", "Next puzzle")],
            )
            .build()
    }

    /// What is said under a finished board: how much help it took.
    pub(crate) fn solved_line(&self) -> String {
        if self.keep.failed() {
            return "Not saved · Retry saving in More.".into();
        }
        match self.game.position.shown {
            0 => "No step was shown.".into(),
            1 => "1 step was shown.".into(),
            shown => format!("{shown} steps were shown."),
        }
    }

    fn graded(&self, level: Level) -> usize {
        self.puzzles
            .iter()
            .filter(|puzzle| puzzle.level == level)
            .count()
    }

    fn solved_in(&self, level: Level) -> usize {
        self.game
            .solved
            .iter()
            .filter(|&&index| self.puzzles[index].level == level)
            .count()
    }

    /// Without a `line` it is the screen to measure by: the longest line, and
    /// the tick that makes the bar at the foot its tallest.
    fn unsolved(&self, fit: Fit, metrics: &DisplayMetrics, line: Option<&str>) -> ScreenBuilder {
        let keys = (draw::side(fit.cell), fit.keys);
        let head = over_board(
            self.head(brief(metrics), fit.roomy),
            fit,
            metrics,
            |words| words.secondary(line.unwrap_or(LONGEST)),
        );
        with_board(head, fit.cell)
            .unframed_picture(picture(KEYS, keys), ANY_HEIGHT_MM)
            .picture_links(draw::key_links(keys))
            // Some paper under the keys, or they would grow until they stood
            // on the line over the bar.
            .spacer(Space::Tight)
            .action_bar_marked([
                (chrome::UNDO, chrome::UNDO_LABEL, None),
                (
                    "pencil",
                    "Notes",
                    (self.game.pencil || line.is_none()).then_some(Glyph::Check),
                ),
                ("erase", "Erase", None),
            ])
    }

    /// The line over the board, with how much of it is still empty.
    fn line(&self, brief: bool) -> String {
        let status = self.status(brief);
        if brief || status.ends_with('.') {
            // What just happened is a sentence, and stands alone.
            return status;
        }
        format!("{status} · {} left", self.game.left())
    }

    /// The line over the board: what just happened, or else what the chosen
    /// square's cage still needs, which is the sum a player would otherwise
    /// keep doing in their head.
    pub(crate) fn status(&self, brief: bool) -> String {
        if self.keep.failed() {
            return if brief {
                "Not saved · See More.".into()
            } else {
                "Not saved · Retry saving in More.".into()
            };
        }
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        if self.game.left() == 0 {
            return if self.game.checking || brief {
                "Some digits are wrong".into()
            } else {
                "Some digits are wrong. More can show which.".into()
            };
        }
        let Some(cell) = self.game.position.selected else {
            return self.lit.map_or_else(
                || "Choose a square".into(),
                |digit| format!("Every {digit} is shaded"),
            );
        };
        let cage = self.puzzle().cage(cell);
        let board = &self.game.position.board;
        let written: u8 = cage.cells.iter().map(|&cell| board[cell]).sum();
        let open = cage.cells.iter().filter(|&&cell| board[cell] == 0).count();
        let sum = cage.sum;
        if open == 0 && written == sum {
            format!("Cage {sum} is full")
        } else if open == 0 || written >= sum {
            format!("Cage {sum} adds up to {written}")
        } else if written == 0 {
            format!("Cage of {sum} in {}", squares(open))
        } else {
            format!("Cage {sum} needs {} in {}", sum - written, squares(open))
        }
    }

    fn sums_screen(&self, metrics: &DisplayMetrics) -> Screen {
        let fit = self.fit(*metrics);
        let Some(cell) = self.game.position.selected else {
            return self.play_screen(fit, metrics);
        };
        let cage = self.puzzle().cage(cell);
        let sets = steps::cage_sets(self.puzzle(), &self.game.position.board, cell);
        let list = |open: bool| -> String {
            sets.iter()
                .filter(|(_, fits)| *fits == open)
                .map(|&(set, _)| {
                    digits_in(set)
                        .map(|digit| digit.to_string())
                        .collect::<Vec<_>>()
                        .join("+")
                })
                .collect::<Vec<String>>()
                .join(", ")
        };
        let (fits, rest) = (list(true), list(false));
        // The keys and the bar stay under the dialog, so closing it redraws no
        // more than opening it did.
        self.unsolved(fit, metrics, Some(&self.line(brief(metrics))))
            .dialog(
                format!("{} in {}", cage.sum, squares(cage.cells.len())),
                "play",
                |panel| {
                    let panel = if fits.is_empty() {
                        panel.text("The digits on the board leave no way to make this sum.")
                    } else {
                        panel.text(fits)
                    };
                    let panel = if rest.is_empty() {
                        panel
                    } else {
                        panel.secondary(format!("Ruled out by digits on the board: {rest}"))
                    };
                    panel.button("play", "Close")
                },
            )
            .build()
    }

    /// How a run of steps is laid out: beside one size of board, so it stays
    /// put from one page to the next.
    fn plan(&self, lesson: &Lesson, metrics: DisplayMetrics) -> Plan {
        lesson.plan.get(metrics, || {
            let texts: Vec<&str> = lesson.steps.iter().map(|step| step.text.as_str()).collect();
            let sizes = (metrics.touch_target_minimum(), self.fit(metrics).cell);
            explain::plan(&texts, sizes, |step, words, cell| {
                let screen = self.step_screen(lesson, step, words, cell, (false, false));
                whole(&screen, &metrics)
            })
        })
    }

    /// One page of an explanation. The board here is only to be looked at, so
    /// its squares are not something to tap.
    fn step_screen(
        &self,
        lesson: &Lesson,
        step: usize,
        words: &str,
        cell: i32,
        (first, last): (bool, bool),
    ) -> Screen {
        let side = draw::side(cell);
        let body = pages::away("Show a step")
            .section_with_value(
                format!("Step {} of {}", step + 1, lesson.steps.len()),
                format!("{} left", self.game.left()),
            )
            .unframed_picture(picture(BOARD, (side, side)), ANY_HEIGHT_MM)
            .text(words);
        let on = if last {
            ("step-fill", "Fill it in")
        } else {
            ("step-next", "Next")
        };
        if first {
            body.bottom_action(on.0, on.1).build()
        } else {
            body.action_bar([("step-previous", "Previous"), on]).build()
        }
    }

    pub(crate) fn sheet_plan(&self, metrics: &DisplayMetrics) -> SheetPlan {
        let room = fit::room(metrics, |picture, _| {
            self.list_screen(picture, Vec::new(), (0, 2))
        });
        SheetPlan::within(room, metrics, 140, 1)
    }

    /// The puzzles on the page of the list being looked at, and which page of
    /// how many it is.
    pub(crate) fn listed(&self, plan: SheetPlan) -> (Vec<usize>, (usize, usize)) {
        let graded: Vec<usize> = (0..self.puzzles.len())
            .filter(|&index| self.puzzles[index].level == self.level)
            .collect();
        let pages = graded.len().div_ceil(plan.page_length()).max(1);
        let page = self.page.min(pages - 1);
        let listed = graded
            .into_iter()
            .skip(page * plan.page_length())
            .take(plan.page_length())
            .collect();
        (listed, (page, pages))
    }

    fn sheet_art(&self, metrics: &DisplayMetrics) -> SheetArt {
        let plan = self.sheet_plan(metrics);
        let (listed, _) = self.listed(plan);
        SheetArt {
            plan,
            entries: listed.into_iter().map(|index| self.entry(index)).collect(),
        }
    }

    /// One puzzle in the list, drawn as it was left.
    fn entry(&self, index: usize) -> (Small, Entry) {
        let on_board = index == self.game.puzzle;
        let position = if on_board {
            Some(&self.game.position).filter(|_| !self.finished())
        } else {
            self.game.kept.get(&index)
        };
        let begun = position.filter(|position| position.started());
        let filled: Vec<bool> = begun.map_or_else(
            || vec![false; CELLS],
            |position| position.board.iter().map(|&digit| digit != 0).collect(),
        );
        let left = filled.iter().filter(|filled| !**filled).count();
        let (progress, fact) = if begun.is_some() {
            (Progress::Started, format!("{left} left"))
        } else if self.game.solved.contains(&index) {
            (Progress::Solved, "Solved".into())
        } else {
            let cages = self.puzzles[index].cages.len();
            (Progress::Untouched, format!("{cages} cages"))
        };
        (
            Small {
                puzzle: index,
                filled,
            },
            Entry {
                title: self.puzzles[index].number.to_string(),
                facts: vec![fact],
                progress,
                current: on_board,
            },
        )
    }

    fn list_screen(
        &self,
        picture: TilePicture,
        links: Vec<PictureLink>,
        (page, pages): (usize, usize),
    ) -> Screen {
        let screen = pages::away("Puzzles")
            .segmented(
                self.level.index(),
                Level::ALL.map(|level| (level.key(), level.name())),
            )
            .section_with_value(
                "Easiest first",
                format!(
                    "{} of {} solved",
                    self.solved_in(self.level),
                    self.graded(self.level)
                ),
            )
            .unframed_picture(picture, ANY_HEIGHT_MM)
            .picture_links(links);
        paged(screen, page, pages).build()
    }

    pub(crate) fn help_pages(&self, context: &Context) -> Vec<Vec<String>> {
        let each = self.puzzles.len() / Level::ALL.len();
        context.paginate(
            &format!(
                "Use 1 to 9 once in each row, each column and each heavy 3×3 box. No digit is given.

The dashed lines are cages. The small number in a cage is what its squares add up to, and no digit repeats inside a cage.

Tap a square, then a digit. The line over the board says what the cage still needs. The cage is shaded, its row, column and box more lightly, and every square with the same digit more darkly. The small number under a key is how many of that digit are left.

With no square chosen, a digit key shades every square that holds it.

Tap the chosen square again and every set of digits that makes its cage’s sum is listed. Notes writes small digits instead, until it is tapped again. Entering a digit takes it out of the notes in its row, column, box and cage. Erase empties the square. Undo takes back the last 64 changes, even after reopening.

More holds the rest. Fill in notes puts every digit that still fits in the empty squares. Show mistakes strikes through wrong digits.

Show a step gives the reasoning that leads to the next digit, one step to a page. The shaded squares are what it rests on, and the framed ones are what it settles.

A useful fact: each row, column and box adds up to 45. If the cages inside one leave a single square over, the difference is its digit.

There are {each} puzzles at each grade, and none needs a guess. Easy needs single digits, cage sums and one row, column or box of 45. Medium adds pairs, digits held to one line, and 45 across two or three rows, columns or boxes. Hard adds 45 with two or three squares left over, and three squares that share three digits.

Every puzzle keeps its own place. New game opens the list.

Classic Sudoku is the other kind of puzzle here, with some digits given and no cages. Each kind keeps its own game."
            ),
            true,
        )
    }
}

/// The words over the board, beside the way to the classic kind where there is
/// room for it.
fn over_board(
    head: ScreenBuilder,
    fit: Fit,
    metrics: &DisplayMetrics,
    words: impl FnOnce(ScreenBuilder) -> ScreenBuilder,
) -> ScreenBuilder {
    if fit.roomy {
        pages::beside_other(head, metrics, pages::CLASSIC, words)
    } else {
        words(head)
    }
}

/// The arrows and which page this is, when there is more than one.
fn paged(screen: ScreenBuilder, page: usize, pages: usize) -> ScreenBuilder {
    if pages < 2 {
        return screen;
    }
    let count = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
    screen
        .page_turns("page-previous", "page-next")
        .page_position(count(page + 1), count(pages))
}

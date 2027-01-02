//! The screens. The board is a picture drawn at the size it is shown, so each
//! screen first finds the largest board that leaves room for everything else.
use crate::draw::{self, BoardArt, SheetArt, Small};
use crate::explain::{self, Plan};
use crate::fit;
use crate::game::{count, Broken, Squares, Tool, SIDES};
use crate::sheet::{Entry, Progress, SheetPlan};
use crate::{recover, App, Lesson, View};
use kobo_sdk::game as chrome;
use kobo_sdk::{
    Chrome, Context, DisplayMetrics, Glyph, Node, NodeId, PictureHandle, PictureLink, Screen,
    ScreenBuilder, TilePicture,
};

const BOARD: PictureHandle = PictureHandle(1);
const SHEET: PictureHandle = PictureHandle(2);
/// Taller than any panel, because the size is worked out here and the runtime
/// only has to place the picture.
const ANY_HEIGHT_MM: u16 = 400;

/// The longest line that ever stands under the board.
const LONGEST: &str = "Dots will follow the next star.";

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

fn picture(handle: PictureHandle, width: i32, height: i32) -> TilePicture {
    let pixels = |value: i32| u32::try_from(value).unwrap_or(0);
    TilePicture::new(handle, pixels(width), pixels(height))
}

fn stars(count: usize) -> String {
    if count == 1 {
        "1 star".into()
    } else {
        format!("{count} stars")
    }
}

/// Text at this size leaves no room for a sentence beside the count.
fn brief(metrics: &DisplayMetrics) -> bool {
    metrics.text_scale.percent() > 100
}

pub fn side_name(side: usize) -> String {
    format!("side-{side}")
}

impl App {
    pub(crate) fn screen(&self, context: &Context) -> Screen {
        let metrics = context.metrics();
        if !self.loaded {
            return self.opening_screen(&metrics);
        }
        match self.view {
            View::Play => self.play_screen(self.cell(metrics), &metrics),
            View::Step => match &self.lesson {
                Some(lesson) => {
                    let plan = self.plan(lesson, metrics);
                    let page = lesson.page.min(plan.pages.len().saturating_sub(1));
                    let last = page + 1 == plan.pages.len();
                    self.step_screen(lesson, &plan.pages[page].1, plan.cell, (page == 0, last))
                }
                None => self.play_screen(self.cell(metrics), &metrics),
            },
            View::Puzzles => {
                let plan = self.sheet_plan(&metrics);
                let (listed, at) = self.listed(plan);
                let (width, height) = plan.size();
                self.list_screen(
                    picture(SHEET, width, height),
                    plan.links(listed.len(), |place| draw::puzzle_name(listed[place])),
                    at,
                )
            }
            View::Help => self.help_screen(context),
        }
    }

    /// Sends the pixels of whichever pictures on the coming screen are not
    /// already with the runtime.
    pub(crate) fn put_pictures(&mut self, context: &mut Context) {
        let metrics = context.metrics();
        let board = match (self.view, &self.lesson) {
            (View::Help | View::Puzzles, _) => None,
            (View::Step, Some(lesson)) => Some(BoardArt {
                puzzle: self.game.puzzle,
                cell: self.plan(lesson, metrics).cell,
                stars: self.game.position.stars,
                dots: lesson.step.out,
                because: lesson.step.because,
                target: lesson.step.target,
                ..BoardArt::default()
            }),
            _ => Some(self.board_art(self.cell(metrics))),
        };
        if let Some(art) = board {
            if self.held.board.as_ref() != Some(&art) {
                let drawn = art.draw(&self.puzzles[art.puzzle]);
                let (width, height, grey) = drawn.into_picture();
                let _ = context.put_picture(BOARD, width, height, grey);
                self.held.board = Some(art);
            }
        }
        if self.view == View::Puzzles {
            let art = self.sheet_art(&metrics);
            if self.held.sheet.as_ref() != Some(&art) {
                let drawn = art.draw(&self.puzzles, &mut self.letters);
                let (width, height, grey) = drawn.into_picture();
                let _ = context.put_picture(SHEET, width, height, grey);
                self.held.sheet = Some(art);
            }
        }
    }

    fn board_art(&self, cell: i32) -> BoardArt {
        let finished = self.finished();
        BoardArt {
            puzzle: self.game.puzzle,
            cell,
            shaded: !self.game.plain,
            stars: self.game.position.stars,
            // A finished board is shown as the solution is printed, with its
            // stars and nothing else.
            dots: if finished {
                0
            } else {
                self.game.dotted(&self.puzzles)
            },
            clash: self.game.clash(&self.puzzles),
            wrong: self.struck(),
            ..BoardArt::default()
        }
    }

    fn struck(&self) -> Squares {
        if self.game.checking {
            self.game.wrong(&self.puzzles)
        } else {
            0
        }
    }

    fn opening_screen(&self, metrics: &DisplayMetrics) -> Screen {
        let head = || ScreenBuilder::new("starbattle").top_bar("Star Battle");
        let Some(error) = &self.load_error else {
            return head().text("Opening your puzzles…").build();
        };
        self.set_aside.screen(
            head,
            metrics,
            error,
            &recover::Wording {
                title: "Cannot open puzzles",
                kept: "Your saved puzzles have been kept.",
                explain: "Your saved puzzles stay on the Kobo as a separate copy, and Star Battle starts again on the first Easy puzzle.",
            },
        )
    }

    /// The size of a square on the play screen. The ending has a heading over
    /// its board and is measured for itself.
    pub(crate) fn cell(&self, metrics: DisplayMetrics) -> i32 {
        let side = self.puzzle().side;
        let shape = (metrics, side, self.finished());
        if let Some((measured, cell)) = self.fitted.get() {
            if measured == shape {
                return cell;
            }
        }
        let most = draw::largest(side, metrics.content_width());
        let touch = metrics.touch_target_minimum();
        let cell = if self.finished() {
            // Nothing on a finished board is tapped, so it may go under a
            // finger's width where a small panel has large text.
            largest(touch / 2, most, |cell| {
                whole(&self.play_screen(cell, &metrics), &metrics)
            })
        } else {
            largest(touch, most, |cell| {
                whole(&self.unsolved_screen(cell, &metrics, None), &metrics)
            })
        };
        self.fitted.set(Some((shape, cell)));
        cell
    }

    fn board(&self, builder: ScreenBuilder, cell: i32) -> ScreenBuilder {
        let squares = self.puzzle().side;
        let side = draw::side(squares, cell);
        builder
            .unframed_picture(picture(BOARD, side, side), ANY_HEIGHT_MM)
            .picture_links(draw::links(squares, cell))
    }

    fn head(&self, brief: bool) -> ScreenBuilder {
        ScreenBuilder::new("starbattle").game_top_bar(
            self.title(brief),
            self.menu,
            self.more_items(),
        )
    }

    /// The puzzle's grade and number, with less in front of them at the
    /// larger text sizes, where Rules and More leave no room for it.
    pub(crate) fn title(&self, brief: bool) -> String {
        let puzzle = self.puzzle();
        // The end of a puzzle names it over the board instead.
        if self.finished() && !brief {
            return "Star Battle".into();
        }
        if brief {
            return format!("{} {}", puzzle.level.name(), puzzle.number);
        }
        let (side, level) = (puzzle.side, puzzle.level.name());
        format!("{side}×{side} · {level} {}", puzzle.number)
    }

    /// The game's own entries in More, after New game. Retry saving is there
    /// only while a save has failed, because the line over the board sends
    /// the player here for it.
    fn more_items(&self) -> Vec<(&'static str, &'static str)> {
        let mut items = Vec::with_capacity(3);
        if self.save_failed() {
            items.push(("retry-save", "Retry saving"));
        }
        if !self.finished() {
            items.push((
                "checking",
                if self.game.checking {
                    "Hide mistakes"
                } else {
                    "Show mistakes"
                },
            ));
            items.push((
                "shading",
                if self.game.plain {
                    "Shade regions"
                } else {
                    "Leave regions white"
                },
            ));
        }
        items.push(("restart", "Restart puzzle"));
        items
    }

    fn placed(&self) -> String {
        format!(
            "{} of {}",
            count(self.game.position.stars),
            stars(self.puzzle().total())
        )
    }

    fn play_screen(&self, cell: i32, metrics: &DisplayMetrics) -> Screen {
        let brief = brief(metrics);
        if !self.finished() {
            return self.unsolved_screen(cell, metrics, Some(&self.line(brief)));
        }
        let puzzle = self.puzzle();
        let side = puzzle.side;
        let (solved, all) = self.solved_in(side);
        let head = self.head(brief).heading("Solved").section_with_value(
            format!("{} {}", puzzle.level.name(), puzzle.number),
            if brief {
                format!("{solved} of {all}")
            } else {
                format!("{solved} of {all} solved at {side}×{side}")
            },
        );
        self.board(head, cell)
            .secondary(self.solved_line())
            .game_actions(
                true,
                [("puzzles", "Puzzles"), ("next-puzzle", "Next puzzle")],
            )
            .build()
    }

    /// How many puzzles of a size are solved, and how many there are.
    fn solved_in(&self, side: usize) -> (usize, usize) {
        let sized = || (0..self.puzzles.len()).filter(|&index| self.puzzles[index].side == side);
        let solved = sized().filter(|index| self.game.solved.contains(index));
        (solved.count(), sized().count())
    }

    /// What is said under a finished board: how much help it took.
    pub(crate) fn solved_line(&self) -> String {
        if self.save_failed() {
            return "Not saved. Retry saving in More.".into();
        }
        match self.game.position.shown {
            0 => "No step was shown.".into(),
            1 => "1 step was shown.".into(),
            shown => format!("{shown} steps were shown."),
        }
    }

    /// Without a `line` it is the screen to measure by: the longest line, and
    /// the tick that makes the bar at the foot its tallest.
    fn unsolved_screen(&self, cell: i32, metrics: &DisplayMetrics, line: Option<&str>) -> Screen {
        let brief = brief(metrics);
        let marks = [("tool-star", "Star"), ("tool-dot", "Dot")];
        let chosen = usize::from(self.game.tool == Tool::Dot);
        self.board(self.head(brief), cell)
            .secondary(line.unwrap_or(LONGEST))
            .segmented(chosen, marks)
            .action_bar_marked([
                (chrome::UNDO, chrome::UNDO_LABEL, None),
                (
                    "auto-dots",
                    "Auto dots",
                    (self.game.dotting || line.is_none()).then_some(Glyph::Check),
                ),
                ("step", if brief { "Step" } else { "Show a step" }, None),
            ])
            .build()
    }

    /// The line under the board, with how many stars are on it.
    fn line(&self, brief: bool) -> String {
        let status = self.status(brief);
        if status.is_empty() {
            return self.placed();
        }
        if self.game.position.started() || self.notice.is_some() || self.save_failed() {
            return status;
        }
        format!("{status} · {}", self.placed())
    }

    /// What there is to say: what just happened, or else a rule the stars
    /// break as they stand, or else the rule itself until the first mark.
    pub(crate) fn status(&self, brief: bool) -> String {
        if self.save_failed() {
            return if brief {
                "Not saved. See More.".into()
            } else {
                "Not saved. Retry saving in More.".into()
            };
        }
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        let each = self.puzzle().stars;
        match self.game.broken(&self.puzzles) {
            Some(Broken::Touching) => "Two stars touch".into(),
            Some(Broken::Row(row)) => format!("Too many stars in row {row}"),
            Some(Broken::Column(column)) => format!("Too many stars in column {column}"),
            Some(Broken::Region) => "Too many stars in one region".into(),
            None if self.game.position.started() => String::new(),
            None if brief => format!("{each} in each"),
            None => format!("{each} in each row, column and region"),
        }
    }

    /// How a step is laid out: beside the play screen's board, or a smaller
    /// one where its explanation needs some of the room.
    fn plan(&self, lesson: &Lesson, metrics: DisplayMetrics) -> Plan {
        lesson.plan.get(metrics, || {
            let sizes = (metrics.touch_target_minimum(), self.cell(metrics));
            explain::plan(&[&lesson.step.text], sizes, |_, words, cell| {
                let screen = self.step_screen(lesson, words, cell, (false, false));
                whole(&screen, &metrics)
            })
        })
    }

    /// One page of an explanation. The board here is only to be looked at, so
    /// its squares are not something to tap.
    fn step_screen(
        &self,
        lesson: &Lesson,
        words: &str,
        cell: i32,
        (first, last): (bool, bool),
    ) -> Screen {
        let side = draw::side(self.puzzle().side, cell);
        let body = ScreenBuilder::new("starbattle")
            .top_bar("Show a step")
            .owns_back(true)
            .unframed_picture(picture(BOARD, side, side), ANY_HEIGHT_MM)
            .text(words);
        let label = match (lesson.step.star, count(lesson.step.target)) {
            (true, 1) => "Place the star",
            (true, _) => "Place the stars",
            (false, 1) => "Add the dot",
            (false, _) => "Add the dots",
        };
        let on = if last {
            ("step-apply", label)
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

    /// Where a puzzle falls among all of its size, counting from zero.
    pub(crate) fn place_in_size(&self, puzzle: usize) -> usize {
        let side = self.puzzles[puzzle].side;
        let before = self.puzzles[..puzzle].iter();
        before.filter(|other| other.side == side).count()
    }

    /// The puzzles on the page of the list being looked at, and which page of
    /// how many it is.
    pub(crate) fn listed(&self, plan: SheetPlan) -> (Vec<usize>, (usize, usize)) {
        let sized: Vec<usize> = (0..self.puzzles.len())
            .filter(|&index| self.puzzles[index].side == self.side)
            .collect();
        let pages = sized.len().div_ceil(plan.page_length()).max(1);
        let page = self.page.min(pages - 1);
        let listed = sized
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
        let puzzle = &self.puzzles[index];
        let progress = if begun.is_some() {
            Progress::Started
        } else if self.game.solved.contains(&index) {
            Progress::Solved
        } else {
            Progress::Untouched
        };
        (
            Small {
                puzzle: index,
                stars: begun.map_or(0, |position| position.stars),
            },
            Entry {
                title: puzzle.number.to_string(),
                facts: vec![puzzle.level.name().into()],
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
        let chosen = SIDES
            .into_iter()
            .position(|side| side == self.side)
            .unwrap_or(0);
        let (solved, all) = self.solved_in(self.side);
        let screen = ScreenBuilder::new("starbattle-list")
            .top_bar("Puzzles")
            .owns_back(true)
            .segmented(
                chosen,
                SIDES.map(|side| (side_name(side), format!("{side}×{side}"))),
            )
            .section_with_value("Easiest first", format!("{solved} of {all} solved"))
            .unframed_picture(picture, ANY_HEIGHT_MM)
            .picture_links(links);
        paged(screen, page, pages).build()
    }

    pub(crate) fn help_pages(&self, context: &Context) -> Vec<Vec<String>> {
        let total = self.puzzles.len();
        context.paginate(
            &format!(
                "The heavy lines divide the board into regions. Put 1 star in every row, every column and every region. On the 9×9 and 10×10 boards it is 2 stars.

Stars never touch, not even at a corner.

Choose Star or Dot under the board, then tap a square to put that mark there. Tap it again to take it off. A dot marks a square as empty.

Auto dots puts a dot in every square the stars rule out, and goes on doing so until it is tapped again. Your own dots stay as they are. Undo takes back the last 64 changes, even after reopening.

Show a step finds the next thing you can work out. It rests on the shaded squares and settles the framed ones. Rows are counted from the top and columns from the left.

Stars that break a rule turn white on black, and the line under the board says which rule. Show mistakes in More strikes through every wrong mark. The greys only tell one region from the next, and More can take them away.

There are {total} puzzles from 6×6 to 10×10, and none needs a guess. Easy looks at one row, column or region at a time. Medium also counts what a star would fill, and two rows or columns together. Hard needs three or four rows or columns together.

Every puzzle keeps its own place. New game opens the list."
            ),
            true,
        )
    }

    fn help_screen(&self, context: &Context) -> Screen {
        let pages = self.help_pages(context);
        let page = self.help_page.min(pages.len().saturating_sub(1));
        let screen = ScreenBuilder::new("starbattle-rules")
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true);
        let words = pages.get(page).into_iter().flatten();
        let screen = words.fold(screen, ScreenBuilder::text);
        paged(screen, page, pages.len()).build()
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

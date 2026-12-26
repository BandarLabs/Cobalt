//! The pages for learning, for problems and for game records.

use kobo_sdk::game::Menu;
use kobo_sdk::prelude::*;
use kobo_sdk::{CellTone, Chrome, Glyph, Position};

use crate::cover::{self, Graph, Shelved, Small};
use crate::draw::{Marks, Players, Window};
use crate::lessons;
use crate::library::moves;
use crate::masters;
use crate::problems::Set;
use crate::reading::position;
use crate::rules::{Board, Stone};
use crate::screens::{
    facts, large_words, letters_choice, links, page_number, picture_room, place_picture, squared,
    text_page, told, Around, LIST_PAGE,
};
use crate::{App, Asking};

impl App {
    // Learning.

    /// A page of small boards, turned like the pages of a book.
    fn shelf_page(
        &mut self,
        context: &mut Context,
        head: &ScreenBuilder,
        count: usize,
        grid: (usize, usize),
        shelved: impl Fn(&Self, usize) -> Shelved,
    ) -> Screen {
        // Larger words need wider places to stand in.
        let large = large_words(context);
        let grid = if large { (2, grid.1) } else { grid };
        let page = grid.0 * grid.1;
        let pages = count.div_ceil(page).max(1);
        let leaf = self.turn_to(pages);
        let foot = |screen: ScreenBuilder| {
            if pages > 1 {
                screen
                    .page_turns("page-back", "page-on")
                    .page_position(page_number(leaf), page_number(pages - 1))
            } else {
                screen
            }
        };
        let size = picture_room(context, &|probe| {
            foot(place_picture(
                head.clone(),
                &context.metrics(),
                probe,
                vec![],
            ))
        });
        let metrics = context.metrics();
        let scale = metrics.text_scale.percent().min(125);
        let boards: Vec<Shelved> = (leaf * page..count.min((leaf + 1) * page))
            .map(|index| shelved(self, index))
            .collect();
        let name = format!("shelf {size:?} {scale} {boards:?}");
        let composed = self.compose(context, name, size, |kit| {
            cover::shelf(kit, size, scale, grid, &boards)
        });
        match composed {
            Some((picture, parts)) => foot(place_picture(
                head.clone(),
                &metrics,
                picture,
                links(&parts),
            ))
            .build(),
            // Only a panel of no size at all gets here.
            None => foot(head.clone().secondary("The page could not be drawn.")).build(),
        }
    }

    pub fn lessons_page(&mut self, context: &mut Context) -> Screen {
        let head = ScreenBuilder::new("go-lessons")
            .top_bar("Learn")
            .owns_back(true);
        self.shelf_page(context, &head, lessons::ALL.len(), (3, 3), |app, index| {
            let pupil = lessons::Pupil::new(index);
            Shelved {
                action: format!("lesson-{index}"),
                title: format!("{}. {}", index + 1, pupil.lesson().title),
                fact: if app.progress.learned.contains(&index) {
                    "Done".to_owned()
                } else {
                    String::new()
                },
                small: Small {
                    window: Window::whole(9),
                    board: pupil.board,
                    last: None,
                },
            }
        })
    }

    pub fn lesson_page(&mut self, context: &mut Context) -> Screen {
        let Some(pupil) = self.pupil.clone() else {
            return self.lessons_page(context);
        };
        let lesson = pupil.lesson();
        let place = format!("{} of {}", pupil.index + 1, lessons::ALL.len());
        // The board stands above the words, where it keeps its place however
        // many of them there are.
        let head = || {
            ScreenBuilder::new("go-lesson")
                .top_bar(lesson.title)
                .owns_back(true)
        };
        let last = pupil.index + 1 == lessons::ALL.len();
        let finished = pupil.done;
        let under = |screen: ScreenBuilder, said: &str| {
            facts(screen, lesson.ask, &place).text(said).action_bar([
                ("lesson-again", "Start again"),
                match (last, finished) {
                    (true, _) => ("new", "New game"),
                    (false, true) => ("lesson-next", "Next lesson"),
                    (false, false) => ("lesson-next", "Skip"),
                },
            ])
        };
        let said = match pupil.said() {
            "" => lesson.text,
            said => said,
        };
        let foot = |screen: ScreenBuilder| under(screen, said);
        // Room is kept for the longest of the things that can be said, so that
        // the board does not change when another one is.
        let tall = |said: &&str| {
            let screen = ScreenBuilder::new("go-lesson").text(*said).build();
            screen
                .layout_with(&context.metrics(), &Chrome::measuring(true))
                .content_used()
        };
        let longest = [lesson.text, lesson.done, lesson.wrong]
            .into_iter()
            .max_by_key(tall)
            .unwrap_or(lesson.text);
        let tallest = |screen: ScreenBuilder| under(screen, longest);
        let marks = Marks {
            last: pupil.last,
            ko: pupil.ko(),
            shapes: pupil.shapes(),
            labels: pupil.labels(),
            owners: if lesson.counted {
                pupil.board.owners(&[])
            } else {
                Vec::new()
            },
            ..Marks::default()
        };
        let around = Around {
            head: &head,
            foot: &foot,
            tallest: Some(&tallest),
            window: Window::whole(9),
            letters: false,
            ask: None,
        };
        self.board_page(context, &around, &pupil.board, marks)
    }

    // Problems.

    pub fn sets_page(&mut self, context: &mut Context) -> Screen {
        let head = ScreenBuilder::new("go-sets")
            .top_bar("Problems")
            .owns_back(true);
        self.shelf_page(context, &head, Set::ALL.len(), (2, 3), |app, index| {
            let set = Set::ALL[index];
            let listed = app.listed(set);
            let solved = listed.iter().filter(|id| app.is_solved(id)).count();
            let next = app.due(set).unwrap_or_default();
            let problem = app.problems.iter().find(|problem| problem.id == next);
            let old = app.old.iter().find(|old| old.id == next);
            let (window, board) = problem
                .map(|problem| (problem.window, problem.board.clone()))
                .or_else(|| old.map(|old| (old.window, old.board.clone())))
                .unwrap_or_else(|| (Window::whole(19), Board::new(19)));
            Shelved {
                action: set.name().to_owned(),
                title: set.title().to_owned(),
                fact: match set.about() {
                    "" if solved == 0 => format!("{} problems", listed.len()),
                    "" => format!("{solved} of {} solved", listed.len()),
                    about => about.to_owned(),
                },
                small: Small {
                    window: squared(window),
                    board,
                    last: None,
                },
            }
        })
    }

    pub fn list_page(&mut self, set: Set) -> Screen {
        let cells: Vec<(String, String, CellTone)> = self
            .listed(set)
            .into_iter()
            .enumerate()
            .map(|(number, id)| {
                let tone = if self.is_solved(id) {
                    CellTone::Shaded
                } else {
                    CellTone::Plain
                };
                (format!("problem-{id}"), (number + 1).to_string(), tone)
            })
            .collect();
        let solved = cells
            .iter()
            .filter(|(_, _, tone)| *tone == CellTone::Shaded)
            .count();
        let pages = cells.len().div_ceil(LIST_PAGE).max(1);
        let leaf = self.turn_to(pages);
        let all = cells.len();
        let screen = ScreenBuilder::new("go-list")
            .top_bar(set.title())
            .owns_back(true)
            .section_with_value("Solved ones are shaded", format!("{solved} of {all}"))
            .board_with_tones(6, cells.into_iter().skip(leaf * LIST_PAGE).take(LIST_PAGE));
        if pages > 1 {
            screen
                .page_turns("page-back", "page-on")
                .page_position(page_number(leaf), page_number(pages - 1))
                .build()
        } else {
            screen.build()
        }
    }

    /// "Escape 12": the list a problem is on and its place there.
    fn problem_title(&self) -> String {
        let Some((set, id)) = self.at_problem() else {
            return "Problems".to_owned();
        };
        let place = self.listed(set).iter().position(|other| *other == id);
        format!("{} {}", set.title(), place.unwrap_or(0) + 1)
    }

    fn not_saved(&self) -> Option<String> {
        self.progress_unsaved
            .then(|| "Not saved. The reader may be full".to_owned())
    }

    pub fn problem_page(&mut self, context: &mut Context) -> Screen {
        let Some(attempt) = self.attempt.clone() else {
            return self.sets_page(context);
        };
        let problem = &self.problems[attempt.index];
        let window = problem.window;
        let title = self.problem_title();
        let status = self
            .note
            .clone()
            .or_else(|| self.not_saved())
            .unwrap_or_else(|| attempt.status(problem));
        let aside = match problem.from {
            Some((file, number)) => masters::find(file)
                .filter(|master| !master.year.is_empty())
                .map_or(String::new(), |master| {
                    format!("{}, move {number}", master.year)
                }),
            None => String::new(),
        };
        // Where the words are large the line is needed for what is asked.
        let aside = if large_words(context) {
            String::new()
        } else {
            aside
        };
        let head = || {
            let screen = ScreenBuilder::new("go-problem")
                .top_bar(title.as_str())
                .owns_back(true);
            facts(screen, &status, &aside)
        };
        let playing = attempt.playing();
        let foot = |screen: ScreenBuilder| {
            if playing {
                screen.game_actions(true, [("answer", "Show answer"), ("next", "Skip")])
            } else {
                screen.game_actions(true, [("next", "Next problem")])
            }
        };
        let shown = attempt.shown();
        let marks = Marks {
            last: shown.last,
            labels: shown.labels,
            targets: problem.targets.clone(),
            ..Marks::default()
        };
        let around = Around {
            head: &head,
            foot: &foot,
            tallest: None,
            window,
            letters: false,
            ask: None,
        };
        self.board_page(context, &around, &shown.board, marks)
    }

    pub fn old_page(&mut self, context: &mut Context) -> Screen {
        let Some((old, trying)) = self.old_shown() else {
            return self.sets_page(context);
        };
        let (old, trying) = (old.clone(), trying.clone());
        let title = self.problem_title();
        let status = self.note.clone().or_else(|| self.not_saved());
        let status = status.unwrap_or_else(|| {
            if trying.game.moves().is_empty() {
                old.words()
            } else {
                format!("{} to play", trying.game.turn().name())
            }
        });
        let solved = self.is_solved(old.id);
        let head = || {
            let screen = ScreenBuilder::new("go-old")
                .top_bar(title.as_str())
                .owns_back(true);
            facts(screen, &status, if solved { "Solved" } else { "" })
        };
        let foot = |screen: ScreenBuilder| {
            let mark = if solved { "Not solved" } else { "I solved it" };
            screen.game_actions(true, [("solved", mark), ("next", "Next")])
        };
        let marks = Marks {
            last: trying.game.last_stone(),
            ko: trying.game.ko(),
            labels: trying.labels(),
            ..Marks::default()
        };
        let around = Around {
            head: &head,
            foot: &foot,
            tallest: None,
            window: old.window,
            letters: false,
            ask: None,
        };
        self.board_page(context, &around, trying.game.board(), marks)
    }

    // Records.

    pub fn masters_page(&mut self, context: &mut Context) -> Screen {
        let head = ScreenBuilder::new("go-masters")
            .top_bar("Old games")
            .owns_back(true);
        self.shelf_page(context, &head, masters::ALL.len(), (3, 3), |_, index| {
            let master = &masters::ALL[index];
            let (board, _) = position(master.file, usize::MAX);
            let about = [master.year, master.note];
            let about = about.into_iter().filter(|part| !part.is_empty());
            Shelved {
                action: format!("master-{index}"),
                title: master.players.to_owned(),
                fact: about.collect::<Vec<_>>().join(". "),
                small: Small {
                    window: Window::whole(board.lines()),
                    board,
                    last: None,
                },
            }
        })
    }

    pub fn records_page(&mut self, context: &Context) -> Screen {
        let head = || {
            let screen = ScreenBuilder::new("go-records")
                .top_bar("Your records")
                .owns_back(true);
            match &self.library.notice {
                Some(notice) => screen.secondary(kobo_sdk::drawable(notice)),
                None => screen,
            }
        };
        if self.library.kept.is_empty() {
            return head()
                .text("Keep a game when you finish one, or send an SGF file from your computer:")
                .command("kobo send FILE --to go")
                .build();
        }
        let placed = head();
        let rows: Vec<(String, String)> = self
            .library
            .kept
            .iter()
            .map(|record| {
                (
                    context.clamped_row(&kobo_sdk::drawable(&record.title), 1, true),
                    context.clamped_row(&kobo_sdk::drawable(&record.detail), 1, true),
                )
            })
            .collect();
        self.paged_rows(context, placed, "record", &rows)
    }

    pub fn games_page(&mut self, context: &Context) -> Screen {
        let Some(viewer) = &self.viewer else {
            return self.records_page(context);
        };
        let rows: Vec<(String, String)> = viewer
            .records
            .iter()
            .map(|record| {
                let outcome = record.outcome();
                let about = if outcome.is_empty() {
                    moves(record.length(0))
                } else {
                    format!("{}, {outcome}", moves(record.length(0)))
                };
                (
                    context.clamped_row(&kobo_sdk::drawable(&record.title()), 1, true),
                    context.clamped_row(&about, 1, true),
                )
            })
            .collect();
        let head = ScreenBuilder::new("go-games")
            .top_bar("Games in this file")
            .owns_back(true);
        self.paged_rows(context, head, "game", &rows)
    }

    /// A list cut into pages, each row acting by its place in the whole list.
    fn paged_rows(
        &self,
        context: &Context,
        head: ScreenBuilder,
        name: &str,
        rows: &[(String, String)],
    ) -> Screen {
        let placed = head.clone().build();
        let measured: Vec<(&str, &str)> = rows
            .iter()
            .map(|(title, about)| (title.as_str(), about.as_str()))
            .collect();
        let pages = context.paginate_rows_under(&measured, false, Position::AtTheFoot, &placed);
        let leaf = self.leaf.min(pages.len().saturating_sub(1));
        let shown = pages.get(leaf).cloned().unwrap_or_default();
        let screen = head.rows(shown.into_iter().map(|index| {
            let (title, about) = &rows[index];
            (
                format!("{name}-{index}"),
                title.clone(),
                about.clone(),
                Glyph::Circle,
            )
        }));
        if pages.len() > 1 {
            screen
                .page_turns("page-back", "page-on")
                .page_position(page_number(leaf), page_number(pages.len() - 1))
                .build()
        } else {
            screen.build()
        }
    }

    pub fn record_page(&mut self, context: &mut Context) -> Screen {
        let Some(viewer) = self.viewer.clone() else {
            return self.records_page(context);
        };
        let menu = self.menu;
        let fixed = self.reading_fixed();
        let status = self.note.clone().unwrap_or_else(|| viewer.status());
        let large = large_words(context);
        let letters = letters_choice(self.progress.bare);
        let head = || {
            let (title, line) = told(large, "Record", &status);
            let screen = ScreenBuilder::new("go-record").top_bar(title);
            let screen = record_bar(screen, menu, letters, fixed).owns_back(true);
            facts(screen, line, "")
        };
        let commented = !viewer.comment().is_empty();
        let trying = viewer.trial.is_some();
        let foot = |screen: ScreenBuilder| {
            if trying {
                return screen
                    .action_bar([("last-move", "Take back"), ("to-game", "Back to the game")]);
            }
            let middle = if commented {
                ("comment", "Comment")
            } else {
                ("graph", "Who led")
            };
            screen.action_bar([("last-move", "Back one"), middle, ("next-move", "Next")])
        };
        let (seen, mut marks) = viewer.shown();
        for (_, label) in &mut marks.labels {
            *label = kobo_sdk::drawable(label).into_owned();
        }
        let record = viewer.record();
        let named = |name: &str, side: Stone| {
            if name.is_empty() {
                side.name().to_owned()
            } else {
                kobo_sdk::drawable(name).into_owned()
            }
        };
        marks.players = Some(Players {
            names: [
                named(&record.black, Stone::Black),
                named(&record.white, Stone::White),
            ],
            taken: seen.taken,
            points: None,
            turn: None,
            between: String::new(),
        });
        let around = Around {
            head: &head,
            foot: &foot,
            tallest: None,
            window: Window::whole(viewer.record().lines),
            letters: true,
            ask: (self.asking == Some(Asking::RemoveRecord)).then_some((
                "Remove this record?",
                "It is deleted from this reader. A file on your computer stays there.",
                "Remove",
                "Keep",
            )),
        };
        self.board_page(context, &around, &seen.board, marks)
    }

    /// Who was ahead, move by move, over the board at the move picked.
    pub fn graph_page(&mut self, context: &mut Context) -> Screen {
        let Some((viewer, survey)) = self.viewer.clone().zip(self.survey.clone()) else {
            return self.records_page(context);
        };
        let place = format!("{} of {}", survey.leads.len(), survey.stops.len());
        let head = || {
            let screen = ScreenBuilder::new("go-graph")
                .top_bar("Who led")
                .owns_back(true);
            if survey.done() {
                facts(screen, "Tap the graph to see a move", "")
            } else {
                facts(screen, "Looking through the game", &place)
            }
        };
        let foot = |screen: ScreenBuilder| {
            screen.action_bar([
                ("last-move", "Back one"),
                ("open-move", "Open this move"),
                ("next-move", "Next"),
            ])
        };
        let metrics = context.metrics();
        let size = picture_room(context, &|probe| {
            foot(place_picture(head(), &metrics, probe, vec![]))
        });
        let scale = metrics.text_scale.percent().min(125);

        let number = viewer.number();
        let here = survey.nearest(number);
        let (seen, _) = viewer.shown();
        let title = survey
            .steady(survey.leads.len())
            .get(here)
            .map_or_else(|| "Not looked at yet".to_owned(), |&lead| ahead(lead));
        let about = vec![
            format!("Move {number}"),
            "A guess from random games. It is rough early on and on 19 lines".to_owned(),
        ];
        // Every position adds its piece to the graph, but drawing it for each
        // would make the panel flicker through the whole game.
        let known = if survey.done() {
            survey.leads.len()
        } else {
            survey.leads.len() / 8 * 8
        };
        let leads = survey.steady(known);
        let shown = Graph {
            stops: &survey.stops,
            leads: &leads,
            here,
            small: Small {
                window: Window::whole(viewer.record().lines),
                board: seen.board,
                last: seen.last,
            },
            title,
            facts: about,
        };
        let name = format!("graph {size:?} {scale} {shown:?}");
        let composed = self.compose(context, name, size, |kit| {
            (cover::graph(kit, size, scale, &shown), Vec::new())
        });
        let Some((picture, _)) = composed else {
            return self.records_page(context);
        };
        let (width, height) = picture.source;
        let whole = kobo_ui::PictureLink {
            action: ActionId::PICTURE_POINT,
            x: 0,
            y: 0,
            width,
            height: height * 45 / 100,
        };
        foot(place_picture(head(), &metrics, picture, vec![whole])).build()
    }

    pub fn comment_page(&mut self, context: &Context) -> Screen {
        let Some(viewer) = &self.viewer else {
            return self.records_page(context);
        };
        let text = format!("{}\n\n{}", viewer.players(), viewer.comment());
        let title = format!("Move {}", viewer.number());
        let pages = context.paginate(&kobo_sdk::drawable(&text), true);
        let leaf = self.turn_to(pages.len());
        text_page("go-comment", &title, &pages, leaf)
    }

    pub fn go_to_page(&mut self, context: &Context) -> Screen {
        let Some(viewer) = &self.viewer else {
            return self.records_page(context);
        };
        let now = viewer.number();
        let stops = viewer.stops();
        let last = stops.last().copied().unwrap_or(0);
        ScreenBuilder::new("go-to")
            .top_bar("Go to move")
            .owns_back(true)
            .section_with_value(format!("Now at move {now}"), format!("Last is {last}"))
            .grid_with_selection(
                5,
                false,
                stops.into_iter().map(|stop| {
                    let label = if stop == 0 {
                        "Start".to_owned()
                    } else {
                        stop.to_string()
                    };
                    (format!("stop-{stop}"), label, stop == now)
                }),
            )
            .build()
    }
}

/// "Black by about 6". A lead of less than two points is nothing a few dozen
/// random games can see.
pub fn ahead(lead: f32) -> String {
    if lead.abs() < 2.0 {
        return "About even".to_owned();
    }
    let side = if lead > 0.0 {
        Stone::Black
    } else {
        Stone::White
    };
    format!("{} by about {:.0}", side.name(), lead.abs())
}

/// The bar over a record: its title and the menu behind the three dots. An
/// old game that comes with the app has nothing to remove.
fn record_bar(
    screen: ScreenBuilder,
    menu: Menu,
    letters: (&'static str, &'static str),
    fixed: bool,
) -> ScreenBuilder {
    let mut items = vec![("go-to", "Go to move"), ("graph", "Who led"), letters];
    if !fixed {
        items.push(("remove", "Remove record"));
    }
    screen.top_bar_overflow(kobo_sdk::game::MORE, menu.is_open(), items)
}

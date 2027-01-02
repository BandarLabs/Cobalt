//! What the screens of the kanji say: the day's work, the two tables, and
//! the page of a kanji or of a part.

use super::draw::{self, part_action, Cell};
use super::learned::NEW;
use super::schedule::Task;
use super::Standing;
use crate::saved::Tab;
use crate::say::{sentence, thousands, times};
use crate::{stories, Reader, KANJI_PICTURES};
use kobo_gloss::show::{self, Block, Drawn, Room};
use kobo_gloss::Sheet;
use kobo_sdk::prelude::*;
use kobo_sdk::{DisplayMetrics, PictureLink};

fn days(count: i64) -> String {
    if count == 1 {
        "tomorrow".to_owned()
    } else {
        format!("in {count} days")
    }
}

fn block(drawn: &mut Drawn, sheet: Sheet, links: Vec<PictureLink>) -> Block {
    Block::Picture {
        picture: drawn.add(sheet),
        links,
    }
}

/// Where a kanji stands with the person learning, in a line. Nothing is said
/// of one they have not asked for or begun.
fn standing(standing: Standing) -> Option<(&'static str, String)> {
    let (section, said) = match standing {
        Standing::Untouched => return None,
        Standing::Today => ("Learning", "Among today’s new kanji.".to_owned()),
        Standing::Chosen { today: true } => (
            "Learning",
            "You added it to today’s new kanji. Tap Added to take it out.".to_owned(),
        ),
        Standing::Chosen { today: false } => (
            "Learning",
            "You added it. Today has its ten new kanji, so it comes on a later day. Tap Added to \
             take it out."
                .to_owned(),
        ),
        Standing::Begun(0) => ("Review", "Due today.".to_owned()),
        Standing::Begun(1) => ("Review", "Next tomorrow.".to_owned()),
        Standing::Begun(next) => ("Review", format!("Next in {next} days.")),
    };
    Some((section, said))
}

impl Reader {
    pub(crate) fn learn(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let work = self.study.work();
        let begun = !self.study.saved.queue.is_empty();
        let count = |wanted: Task| work.iter().filter(|(task, _)| *task == wanted).count();
        let reviews = count(Task::Review) + count(Task::Again);
        let fresh = count(Task::Try);
        let mut screen = self.tab_with_sources("Learn kanji").facts([
            (
                "Learned",
                format!(
                    "{} of {}",
                    thousands(self.study.saved.known.len()),
                    thousands(self.study.book.kanji.len())
                ),
            ),
            ("To review today", reviews.to_string()),
            ("New today", fresh.to_string()),
        ]);
        if work.is_empty() {
            screen = screen.text(match self.study.next_review() {
                Some(count) => format!(
                    "Nothing more for today. The next review is {}.",
                    days(count)
                ),
                None => "No new kanji are asked for. Choose how many a day below.".to_owned(),
            });
        } else {
            screen = screen.primary_button("study", if begun { "Go on" } else { "Start" });
        }
        let (new_a_day, meaning_first) =
            (self.study.saved.new_a_day, self.study.saved.meaning_first);
        let settings = |screen: ScreenBuilder| {
            let at = NEW
                .iter()
                .position(|count| *count == new_a_day)
                .unwrap_or(0);
            screen
                .section("New kanji a day")
                .segmented(
                    at,
                    NEW.map(|count| {
                        let label = if count == 0 {
                            "None".to_owned()
                        } else {
                            count.to_string()
                        };
                        (format!("new-{count}"), label)
                    }),
                )
                .section("A question shows")
                .segmented(
                    usize::from(meaning_first),
                    [("ask-kanji", "The kanji"), ("ask-meaning", "Its meaning")],
                )
        };
        let plain = settings(screen.clone()).build();
        // The new kanji of the day, where there is room for them under the
        // rest at the size of type the reader is set to.
        let coming: Vec<(usize, char, bool)> = work
            .iter()
            .filter(|(task, _)| *task == Task::Try)
            .take(draw::COLUMNS)
            .map(|(_, at)| (*at, self.study.book.kanji[*at].letter, false))
            .collect();
        let Some(faces) = self.faces.as_mut().filter(|_| !coming.is_empty()) else {
            return plain;
        };
        let mut drawn = Drawn::new(KANJI_PICTURES);
        let (sheet, links) = draw::table(&coming, &metrics, faces);
        let picture = drawn.add(sheet);
        let full = show::picture(
            screen.section("Today’s new kanji"),
            picture,
            links,
            &metrics,
        );
        let full = settings(full).build();
        if show::all_drawn(&full, &metrics) {
            drawn.send(context, full)
        } else {
            plain
        }
    }

    /// The rows of a table that go in one picture, and those that go on a
    /// page. A picture is kept short enough to be reversed on a dark page.
    fn table_shape(room: Room, row: i32, metrics: &DisplayMetrics) -> (usize, usize) {
        let each = ((metrics.height / 3 + room.gap) / (row + room.gap)).max(1);
        let tall = |rows: i32| rows * row + (rows - 1) * room.gap;
        let mut rows = 1;
        while tall(rows + 1) <= room.height {
            rows += 1;
        }
        let whole = |value: i32| usize::try_from(value).unwrap_or(1);
        (whole(each), whole(rows))
    }

    pub(crate) fn all(&mut self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let head = self.tab("All kanji");
        let room = Room::under(head.clone(), &metrics);
        let (each, rows) = Self::table_shape(room, draw::row_height(&metrics), &metrics);
        let cells = self.cells(0..self.study.book.kanji.len());
        let count = rows * draw::COLUMNS;
        let pages = cells.len().div_ceil(count);
        let page = self.table_page(Tab::Kanji, pages);
        let Some(faces) = &mut self.faces else {
            return head.build();
        };
        let mut drawn = Drawn::new(KANJI_PICTURES);
        let mut screen = head;
        for cells in cells
            .chunks(count)
            .nth(page)
            .unwrap_or_default()
            .chunks(each * draw::COLUMNS)
        {
            let (sheet, links) = draw::table(cells, &metrics, faces);
            screen = show::picture(screen, drawn.add(sheet), links, &metrics);
        }
        let screen = show::numbered(screen, page, pages).build();
        drawn.send(context, screen)
    }

    /// The page a table is on, brought back to the last where it is past it.
    fn table_page(&mut self, tab: Tab, pages: usize) -> usize {
        let page = &mut self.pages[tab.at()];
        *page = (*page).min(pages.saturating_sub(1));
        *page
    }

    /// A part with its meaning. It leads to its own page, except from a
    /// question, which one does not leave by the side.
    fn part_cell(&self, letter: char, leads: bool) -> Cell<'static> {
        Cell {
            letter,
            label: self.study.book.part_meaning(letter),
            action: leads.then(|| part_action(letter)),
        }
    }

    fn cells(&self, places: impl IntoIterator<Item = usize>) -> Vec<(usize, char, bool)> {
        places
            .into_iter()
            .map(|at| {
                (
                    at,
                    self.study.book.kanji[at].letter,
                    self.study.is_known(at),
                )
            })
            .collect()
    }

    pub(crate) fn parts(&mut self, context: &mut Context) -> Screen {
        const ACROSS: usize = 4;
        let metrics = context.metrics();
        let head = self.tab("Parts");
        let room = Room::under(head.clone(), &metrics);
        let (each, rows) = Self::table_shape(room, draw::part_height(&metrics), &metrics);
        let shapes = self.study.book.common_parts();
        let count = rows * ACROSS;
        let pages = shapes.len().div_ceil(count);
        let page = self.table_page(Tab::Parts, pages);
        let cells: Vec<Cell<'_>> = shapes
            .iter()
            .skip(page * count)
            .take(count)
            .map(|shape| self.part_cell(*shape, true))
            .collect();
        let Some(faces) = &mut self.faces else {
            return head.build();
        };
        let mut drawn = Drawn::new(KANJI_PICTURES);
        let mut screen = head;
        for cells in cells.chunks(each * ACROSS) {
            let (sheet, links) = draw::parts(cells, 4, &metrics, faces);
            screen = show::picture(screen, drawn.add(sheet), links, &metrics);
        }
        let screen = show::numbered(screen, page, pages).build();
        drawn.send(context, screen)
    }

    /// The page of one kanji, a block at a time. Those on the way to learning
    /// it come first: what it is, how it is written, what it is made of and
    /// the words it is in. A page that is not a question goes on with the
    /// stories it is met in and the kanji that have it in them.
    fn blocks(
        &mut self,
        at: usize,
        browsing: bool,
        drawn: &mut Drawn,
        metrics: &DisplayMetrics,
    ) -> Vec<Block> {
        let kanji = self.study.book.kanji[at];
        let words = self.study.book.words(at);
        let parts: Vec<Cell<'_>> = kanji
            .parts
            .chars()
            .map(|shape| self.part_cell(shape, browsing))
            .collect();
        let others = if browsing {
            self.cells(self.study.book.with_part(kanji.letter))
        } else {
            Vec::new()
        };
        let met = if browsing {
            stories::met(kanji.letter, &self.dictionary)
        } else {
            Vec::new()
        };
        let stands = browsing.then(|| self.study.standing(at)).and_then(standing);
        let Some(faces) = &mut self.faces else {
            return Vec::new();
        };
        let mut out = vec![block(drawn, draw::head(&kanji, metrics, faces), Vec::new())];
        let count = kanji.stroke_count();
        out.push(Block::Section(if count == 1 {
            "1 stroke".to_owned()
        } else {
            format!("{count} strokes")
        }));
        let steps = draw::steps(&kanji, metrics.content_width(), faces, metrics);
        out.push(block(drawn, steps, Vec::new()));
        if !parts.is_empty() {
            out.push(Block::Section("Made of".to_owned()));
            let columns = i32::try_from(parts.len()).unwrap_or(4).max(4);
            let (sheet, links) = draw::parts(&parts, columns, metrics, faces);
            out.push(block(drawn, sheet, links));
        }
        out.push(Block::Section("Words".to_owned()));
        for word in &words {
            let line = kobo_gloss::entry_line(
                word.written,
                word.read,
                word.meaning,
                metrics,
                metrics.content_width(),
                &mut faces.card(),
            );
            out.push(block(drawn, line, Vec::new()));
        }
        if !met.is_empty() {
            out.push(Block::Section("In the stories".to_owned()));
        }
        for met in &met {
            let line = draw::met_line(
                &met.written,
                self.cards[met.story].english,
                &times(met.count),
                metrics,
                faces,
            );
            let picture = drawn.add(line);
            out.push(Block::Picture {
                picture,
                links: show::whole(picture, &format!("met-{}", met.story)),
            });
        }
        if let Some((section, said)) = stands {
            out.push(Block::Section(section.to_owned()));
            out.push(Block::Text(said));
        }
        if !others.is_empty() {
            out.push(Block::Section("Part of".to_owned()));
            for cells in others.chunks(draw::COLUMNS * 2) {
                let (sheet, links) = draw::table(cells, metrics, faces);
                out.push(block(drawn, sheet, links));
            }
        }
        out
    }

    /// Shows a run of blocks and remembers which page of them it stopped at.
    fn flow(
        context: &mut Context,
        base: &ScreenBuilder,
        blocks: &[Block],
        page: &mut usize,
        drawn: Drawn,
    ) -> Screen {
        let screen = show::flowed(base, blocks, page, &context.metrics()).build();
        drawn.send(context, screen)
    }

    pub(crate) fn kanji_page(
        &mut self,
        context: &mut Context,
        at: usize,
        page: &mut usize,
    ) -> Screen {
        let kanji = self.study.book.kanji[at];
        let mut drawn = Drawn::new(KANJI_PICTURES);
        let blocks = self.blocks(at, true, &mut drawn, &context.metrics());
        let base = ScreenBuilder::new("kanji-page")
            .top_bar(sentence(kanji.name()))
            .owns_back(true);
        let base = match self.study.standing(at) {
            Standing::Untouched => base.top_bar_action("learn", "Learn"),
            Standing::Chosen { .. } => base.top_bar_action("leave", "Added"),
            Standing::Today | Standing::Begun(_) => base,
        };
        Self::flow(context, &base, &blocks, page, drawn)
    }

    pub(crate) fn part_page(
        &mut self,
        context: &mut Context,
        form: char,
        page: &mut usize,
    ) -> Screen {
        let metrics = context.metrics();
        let base = ScreenBuilder::new("part-page")
            .top_bar(sentence(self.study.book.part_meaning(form)))
            .owns_back(true);
        let cells = self.cells(self.study.book.with_part(form));
        let Some(faces) = &mut self.faces else {
            return base.build();
        };
        let mut drawn = Drawn::new(KANJI_PICTURES);
        let head = draw::part_head(form, &metrics, faces);
        let mut blocks = vec![
            block(&mut drawn, head, Vec::new()),
            Block::Section(format!("Part of {} kanji", cells.len())),
        ];
        for cells in cells.chunks(draw::COLUMNS * 2) {
            let (sheet, links) = draw::table(cells, &metrics, faces);
            blocks.push(block(&mut drawn, sheet, links));
        }
        Self::flow(context, &base, &blocks, page, drawn)
    }

    pub(crate) fn studying(&mut self, context: &mut Context) -> Screen {
        let left = self.study.saved.queue.len();
        let base = ScreenBuilder::new("study").owns_back(true);
        let Some((task, at)) = self
            .study
            .saved
            .queue
            .first()
            .and_then(|(task, letter)| Some((*task, self.study.book.place(*letter)?)))
        else {
            return base.top_bar("Kanji").build();
        };
        let title = match task {
            Task::Meet => "New kanji".to_owned(),
            _ if left == 1 => "Last question".to_owned(),
            _ => format!("{left} to go"),
        };
        let base = base.top_bar(title);
        if task != Task::Meet && !self.study.shown {
            return self.question(context, at, base);
        }
        let base = if task == Task::Meet {
            base.bottom_action("met", "Next")
        } else {
            base.action_bar([("forgot", "Forgot"), ("knew", "Knew it")])
        };
        let mut drawn = Drawn::new(KANJI_PICTURES);
        let blocks = self.blocks(at, false, &mut drawn, &context.metrics());
        Self::flow(context, &base, &blocks, &mut self.study.page, drawn)
    }

    fn question(&mut self, context: &mut Context, at: usize, base: ScreenBuilder) -> Screen {
        let metrics = context.metrics();
        let kanji = self.study.book.kanji[at];
        let screen = base.bottom_action("show", "Show the answer");
        let Some(faces) = &mut self.faces else {
            return screen.build();
        };
        let mut drawn = Drawn::new(KANJI_PICTURES);
        let screen = if self.study.saved.meaning_first {
            let picture = drawn.add(draw::meaning(&kanji, &metrics, faces));
            let screen = screen.text("Write the kanji, then look.").fill();
            show::picture(screen, picture, Vec::new(), &metrics).fill()
        } else {
            let picture = drawn.add(draw::written(&kanji, metrics.height / 3));
            let screen = screen.text("What does it mean, and how is it read?").fill();
            show::picture(screen, picture, Vec::new(), &metrics).fill()
        };
        drawn.send(context, screen.build())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_review_is_said_in_days() {
        assert_eq!(days(1), "tomorrow");
        assert_eq!(days(16), "in 16 days");
    }
}

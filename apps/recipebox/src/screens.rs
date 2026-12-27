//! What each screen shows.

use crate::amounts::{minutes, scaled, Scale};
use crate::folds::{fits, fold, height, room};
use crate::place::View;
use crate::recipe::{cut, Ingredient, Recipe, Step};
use crate::timer::length;
use crate::{App, Beside, Only};
use kobo_sdk::{
    action_id, drawable, BannerLevel, Context, DisplayMetrics, Glyph, RowLead, Screen,
    ScreenBuilder, MAX_ROWS,
};
use std::ops::Range;
use std::time::SystemTime;

/// Something to tell the owner, above the list.
pub struct Note {
    pub trouble: bool,
    pub words: String,
    pub action: Option<(&'static str, &'static str)>,
}

impl Note {
    pub fn trouble(words: &str) -> Self {
        Self {
            trouble: true,
            words: words.to_owned(),
            action: None,
        }
    }
}

/// One thing on the page of a recipe, in the order they are set.
enum Block {
    Section(&'static str, String),
    Group(String),
    Text(String),
    Small(String),
}

impl Block {
    fn put(&self, screen: ScreenBuilder) -> ScreenBuilder {
        match self {
            Self::Section(title, value) if value.is_empty() => screen.section(*title),
            Self::Section(title, value) => screen.section_with_value(*title, value.clone()),
            Self::Group(title) => screen.heading_at_level(3, title.clone()),
            Self::Text(text) => screen.text(text.clone()),
            Self::Small(text) => screen.secondary(text.clone()),
        }
    }

    fn leads(&self) -> bool {
        matches!(self, Self::Section(..) | Self::Group(_))
    }
}

fn short(number: usize) -> u16 {
    u16::try_from(number).unwrap_or(u16::MAX)
}

fn said(text: &str) -> String {
    drawable(text).into_owned()
}

pub fn recipes(count: usize) -> String {
    if count == 1 {
        "1 recipe".to_owned()
    } else {
        format!("{count} recipes")
    }
}

/// A time for a step: the one its recipe sets, or the one its words name.
pub fn step_minutes(step: &Step) -> Option<u32> {
    step.minutes.or_else(|| minutes(&step.text))
}

/// The sizes a recipe can be made at, and what each is called.
pub fn scales(recipe: &Recipe) -> Vec<(String, Scale)> {
    const SERVINGS: [u32; 16] = [1, 2, 3, 4, 5, 6, 8, 10, 12, 16, 20, 24, 30, 40, 50, 100];
    /// As many as a menu holds.
    const MOST: usize = 6;
    let Some(serves) = recipe.serves else {
        return [
            ("½×", 1, 2),
            ("1×", 1, 1),
            ("1½×", 3, 2),
            ("2×", 2, 1),
            ("3×", 3, 1),
        ]
        .into_iter()
        .map(|(name, times, over)| (name.to_owned(), Scale::new(times, over)))
        .collect();
    };
    let mut servings = SERVINGS.to_vec();
    if !servings.contains(&serves) {
        servings.push(serves);
        servings.sort_unstable();
    }
    let own = servings.iter().position(|one| *one == serves).unwrap_or(0);
    let start = own.saturating_sub(2).min(servings.len() - MOST);
    servings[start..start + MOST]
        .iter()
        .map(|one| (one.to_string(), Scale::new(*one, serves)))
        .collect()
}

fn same(left: Scale, right: Scale) -> bool {
    u64::from(left.times) * u64::from(right.over) == u64::from(right.times) * u64::from(left.over)
}

fn chosen(scales: &[(String, Scale)], scale: Scale) -> usize {
    let find = |wanted: Scale| scales.iter().position(|(_, one)| same(*one, wanted));
    find(scale).or_else(|| find(Scale::default())).unwrap_or(0)
}

/// An ingredient at the size being cooked.
///
/// A line whose amount could not be worked out says that it is as written.
/// Left bare among lines that had changed, it would be taken for one of them.
fn amount(ingredient: &Ingredient, scale: Scale) -> String {
    if ingredient.heading || scale.is_one() {
        return said(&ingredient.text);
    }
    let text = if ingredient.fixed {
        ingredient.text.clone()
    } else {
        scaled(&ingredient.text, scale)
    };
    if text == ingredient.text {
        said(&format!("{text} (as written)"))
    } else {
        said(&text)
    }
}

/// About the most characters of running text that fill two thirds of a page.
fn text_to_a_page(metrics: &DisplayMetrics, page: &ScreenBuilder) -> usize {
    const SAMPLE: &str = "Stir the milk slowly into the flour and cook until it is thick. ";
    const TIMES: usize = 4;
    let screen = page.clone().text(SAMPLE.repeat(TIMES)).build();
    let bare = height(metrics, &page.clone().build());
    let used = (height(metrics, &screen) - bare).max(1);
    let free = (room(metrics, &screen) - bare).max(0) * 2 / 3;
    let characters = SAMPLE.len() * TIMES * usize::try_from(free).unwrap_or(0)
        / usize::try_from(used).unwrap_or(1);
    characters.clamp(80, 1200)
}

/// Says which page this is, when there is more than one.
fn numbered(screen: ScreenBuilder, page: usize, pages: usize) -> ScreenBuilder {
    if pages < 2 {
        return screen;
    }
    paged(screen).page_position(short(page + 1), short(pages))
}

fn paged(screen: ScreenBuilder) -> ScreenBuilder {
    screen.page_turns("page-previous", "page-next")
}

impl App {
    pub(crate) fn screen(&mut self, context: &Context) -> Screen {
        if self.unread {
            return ScreenBuilder::new("recipebox-unread")
                .top_bar("Recipe Box")
                .heading("Your recipes could not be read")
                .text(
                    "Nothing has been changed. Try again, or close Recipe Box and open it once \
                     more.",
                )
                .primary_button("retry", "Try again")
                .build();
        }
        if self.search.is_open() {
            return ScreenBuilder::new("recipebox-search")
                .top_bar("Search")
                .owns_back(true)
                .text_entry(&self.search, "A recipe or an ingredient", "Search")
                .build();
        }
        match self.beside {
            Beside::Adding => return self.adding_screen(context),
            Beside::Categories => return self.categories_screen(context),
            Beside::Nothing => {}
        }
        match self.place.view {
            View::Box => self.box_screen(context),
            View::Recipe => self.recipe_screen(context),
            View::Step => self.step_screen(context),
            View::Ticks => self.ticks_screen(context),
        }
    }

    fn box_screen(&mut self, context: &Context) -> Screen {
        let title = match &self.only {
            Only::Everything => "Recipe Box".to_owned(),
            Only::Category(name) => said(name),
            Only::Words(words) => format!("Search: {}", said(words)),
        };
        let everything = self.only == Only::Everything;
        let mut bar = vec![("search", "Search")];
        if self
            .recipes
            .iter()
            .any(|recipe| !recipe.categories.is_empty())
        {
            bar.push(("categories", "Categories"));
        }
        bar.push(("add", "Add"));
        let plain = ScreenBuilder::new("recipebox-list")
            .top_bar(title)
            .owns_back(!everything)
            .action_bar(bar);
        let mut first = plain.clone();
        if let Some((title, percent)) = &self.coming {
            first = first.activity(format!("Reading {}", said(title)), Some(*percent));
        }
        if let Some(note) = &self.note {
            let level = if note.trouble {
                BannerLevel::Attention
            } else {
                BannerLevel::Info
            };
            first = first.banner(level, note.words.clone());
            if let Some((name, label)) = note.action {
                first = first.banner_action(name, label);
            }
        }
        if everything {
            if let Some((name, words)) = self.cooking_row(context) {
                first = first
                    .section_rows(
                        "Cooking",
                        None,
                        [("resume", name, words, RowLead::Icon(Glyph::Play))],
                    )
                    .section_with_value("Recipes", self.recipes.len().to_string());
            }
        }
        if self.shown.is_empty() {
            self.folds.set(Vec::new());
            return if everything {
                first
                    .heading("No recipes")
                    .text("Send a recipe from your computer:")
                    .command("kobo send FILE --to recipebox")
                    .build()
            } else {
                first
                    .text("No recipe has all of those words in its name or ingredients.")
                    .build()
            };
        }
        let pages = list_pages(&context.metrics(), self.shown.len(), &first, &plain);
        self.list_page = self.list_page.min(pages.len().saturating_sub(1));
        let shown = pages[self.list_page].clone();
        let rows: Vec<(String, String, String, RowLead)> = self.shown[shown]
            .iter()
            .filter_map(|at| {
                let recipe = self.recipes.get(*at)?;
                let line = |text: &str| context.one_line_row(&said(text), true);
                Some((
                    format!("recipe-{at}"),
                    line(&recipe.title),
                    line(&about(recipe)),
                    RowLead::Icon(lead(recipe)),
                ))
            })
            .collect();
        let screen = if self.list_page == 0 { first } else { plain };
        let count = pages.len();
        self.folds.set(pages);
        numbered(screen.rows(rows), self.list_page, count).build()
    }

    /// The recipe being cooked, and how far along it is.
    fn cooking_row(&self, context: &Context) -> Option<(String, String)> {
        let cooking = self.place.cooking.as_ref()?;
        let recipe = self.recipes.get(self.cooked?)?;
        let mut words = format!(
            "Step {} of {}",
            cooking.step.min(recipe.steps.len().saturating_sub(1)) + 1,
            recipe.steps.len()
        );
        if let Some(timer) = &self.timer {
            words.push_str(" · ");
            words.push_str(&timer.short(SystemTime::now()));
        }
        Some((context.one_line_row(&said(&recipe.title), true), words))
    }

    /// One page at most text sizes, and two where the type is largest.
    fn adding_screen(&mut self, context: &Context) -> Screen {
        let blocks = help();
        let page_of = |first: bool, range: Range<usize>| {
            let mut screen = ScreenBuilder::new("recipebox-add")
                .top_bar("Add recipes")
                .owns_back(true);
            if first {
                screen = screen
                    .heading("From your computer")
                    .command("kobo send FILE --to recipebox");
            }
            put(screen, &blocks[range])
        };
        let whole = page_of(true, 0..blocks.len()).build();
        if fits(&context.metrics(), &whole) {
            self.folds.set(Vec::new());
            return whole;
        }
        let pages = fold_blocks(&context.metrics(), &blocks, |first, range| {
            paged(page_of(first, range)).page_position(1, 2)
        });
        self.help_page = self.help_page.min(pages.len().saturating_sub(1));
        let page = pages[self.help_page].clone();
        let screen = page_of(self.help_page == 0, page);
        let screen = numbered(screen, self.help_page, pages.len()).build();
        self.folds.set(pages);
        screen
    }

    fn categories_screen(&mut self, context: &Context) -> Screen {
        let counts = self.category_counts();
        let plain = || {
            ScreenBuilder::new("recipebox-categories")
                .top_bar("Categories")
                .owns_back(true)
        };
        let row = |at: usize| {
            let (name, count) = &counts[at];
            (
                format!("category-{at}"),
                context.one_line_row(&said(name), false),
                recipes(*count),
                RowLead::Icon(Glyph::Tag),
            )
        };
        let pages = list_pages_of(
            &context.metrics(),
            counts.len(),
            |_, range| paged(plain()).page_position(1, 2).rows(range.map(row)),
            |at| format!("category-{at}"),
        );
        self.categories_page = self.categories_page.min(pages.len().saturating_sub(1));
        let screen = plain().rows(pages[self.categories_page].clone().map(row));
        let screen = numbered(screen, self.categories_page, pages.len()).build();
        self.folds.set(pages);
        screen
    }

    fn recipe_screen(&mut self, context: &Context) -> Screen {
        let Some(recipe) = self.open.and_then(|at| self.recipes.get(at)) else {
            return gone();
        };
        let metrics = context.metrics();
        let scales = scales(recipe);
        let selected = chosen(&scales, self.place.scale);
        let mut plain = ScreenBuilder::new("recipebox-recipe")
            .top_bar(said(&recipe.title))
            .owns_back(true);
        if !recipe.steps.is_empty() {
            let label = if self.cooked == self.open {
                "Go on cooking"
            } else {
                "Start cooking"
            };
            plain = plain.bottom_action("cook", label);
        }
        let options: Vec<(String, String)> = scales
            .iter()
            .enumerate()
            .map(|(at, (name, _))| (format!("scale-{at}"), name.clone()))
            .collect();
        let scaling = recipe
            .ingredients
            .iter()
            .any(|one| !one.heading && !one.fixed);
        let label = if recipe.serves.is_some() {
            "Serves"
        } else {
            "Amounts"
        };
        // Drawn shut while the pages are folded, since a menu over the page
        // takes nothing from it.
        let with_bars = |screen: ScreenBuilder, menu: bool, open: bool| {
            let screen = screen.top_bar_overflow("more", menu, [("remove", "Remove this recipe")]);
            if scaling {
                screen.bottom_picker("servings", label, open, selected, options.clone())
            } else {
                screen
            }
        };
        let first = || recipe_head(plain.clone().top_bar("Recipe").owns_back(true), recipe);
        let bare = with_bars(paged(plain.clone()).page_position(1, 2), false, false);
        let blocks = blocks(
            recipe,
            scales
                .get(selected)
                .map_or_else(Scale::default, |one| one.1),
            text_to_a_page(&metrics, &bare),
        );
        let page_of = |is_first: bool, range: Range<usize>| {
            let screen = if is_first { first() } else { plain.clone() };
            put(screen, &blocks[range])
        };
        let mut folds = std::mem::take(&mut self.folds);
        let pages = folds.of(metrics, "recipe", || {
            fold_blocks(&metrics, &blocks, |is_first, range| {
                with_bars(
                    paged(page_of(is_first, range)).page_position(1, 2),
                    false,
                    false,
                )
            })
        });
        let count = pages.len();
        self.place.page = self.place.page.min(count.saturating_sub(1));
        let page = pages.get(self.place.page).cloned().unwrap_or(0..0);
        let screen = numbered(page_of(self.place.page == 0, page), self.place.page, count);
        let screen = with_bars(screen, self.menu, self.servings).build();
        self.folds = folds;
        screen
    }

    fn step_screen(&mut self, context: &Context) -> Screen {
        let (Some(recipe), Some(cooking)) = (self.recipe(), &self.place.cooking) else {
            return gone();
        };
        let metrics = context.metrics();
        let last = recipe.steps.len().saturating_sub(1);
        let step = cooking.step.min(last);
        let Some(shown) = recipe.steps.get(step) else {
            return gone();
        };
        let uses: Vec<String> = shown
            .uses
            .iter()
            .map(|one| amount(one, cooking.scale))
            .collect();
        let build = |words: &str, large: bool, uses: &[String], end: bool| {
            let mut screen = self.cooking_top(0);
            let mut place = format!("Step {} of {}", step + 1, last + 1);
            if !shown.section.is_empty() {
                place.push_str(" · ");
                place.push_str(&said(&shown.section));
            }
            screen = screen.secondary(place);
            screen = if large {
                screen.heading_at_level(2, words)
            } else {
                screen.text(words)
            };
            if !uses.is_empty() {
                screen = screen.section("For this step").text(uses.join("\n"));
            }
            if self.timer.is_none() && end {
                if let Some(minutes) = step_minutes(shown) {
                    let label = format!("Start {} timer", length(u64::from(minutes)));
                    screen = screen.outlined_button("start-timer", label);
                }
            }
            if step == last && end {
                screen = screen.primary_button("finish", "Finish");
            }
            paged(screen)
                .page_position(short(step + 1), short(last + 1))
                .build()
        };
        let words = said(&shown.text);
        // Large when there is room, to be read from across a worktop. Then
        // smaller, then without the amounts, which are on the other tab, and
        // only then in parts.
        let whole = [(true, true), (false, true), (true, false), (false, false)]
            .into_iter()
            .map(|(large, with_uses)| {
                build(&words, large, if with_uses { &uses } else { &[] }, true)
            })
            .find(|screen| fits(&metrics, screen));
        let (screen, parts) = if let Some(screen) = whole {
            (screen, 1)
        } else {
            let mut most = 320;
            let pieces = loop {
                let pieces = cut(&words, most);
                let all_fit = pieces
                    .iter()
                    .all(|piece| fits(&metrics, &build(piece, false, &[], true)));
                if all_fit || most <= 60 {
                    break pieces;
                }
                most = most * 2 / 3;
            };
            let part = self.part.min(pieces.len().saturating_sub(1));
            let end = part + 1 == pieces.len();
            let piece = pieces.get(part).map_or("", String::as_str);
            (build(piece, false, &[], end), pieces.len())
        };
        self.part = self.part.min(parts - 1);
        self.folds.set(vec![0..0; parts]);
        screen
    }

    /// The top of both screens used while cooking.
    fn cooking_top(&self, tab: usize) -> ScreenBuilder {
        let title = self
            .recipe()
            .map(|recipe| said(&recipe.title))
            .unwrap_or_default();
        let mut screen = ScreenBuilder::new("recipebox-cook")
            .top_bar(title)
            .owns_back(true)
            .tabs(tab, [("steps", "Steps"), ("ingredients", "Ingredients")]);
        if let Some(timer) = &self.timer {
            let now = SystemTime::now();
            screen = if timer.is_over(now) {
                screen
                    .banner(BannerLevel::Attention, timer.banner(now))
                    .banner_action("stop-timer", "Clear")
            } else {
                screen
                    .banner(BannerLevel::Info, timer.banner(now))
                    .banner_action("stop-timer", "Stop timer")
            };
        }
        screen
    }

    fn ticks_screen(&mut self, context: &Context) -> Screen {
        let (Some(recipe), Some(cooking)) = (self.recipe(), &self.place.cooking) else {
            return gone();
        };
        if recipe.ingredients.is_empty() {
            return self
                .cooking_top(1)
                .text("This recipe has no list of ingredients. They are named in its steps.")
                .build();
        }
        // A heading goes with the first thing under it, so that a page never
        // ends with one.
        let mut lines: Vec<(Option<String>, usize)> = Vec::new();
        let mut heading = None;
        for (at, ingredient) in recipe.ingredients.iter().enumerate() {
            if ingredient.heading {
                heading = Some(said(&ingredient.text));
            } else {
                lines.push((heading.take(), at));
            }
        }
        let top = self.cooking_top(1);
        let build = |_: bool, range: Range<usize>| {
            let mut screen = top.clone();
            let mut run: Vec<(String, String, String, bool)> = Vec::new();
            for (heading, at) in &lines[range] {
                if let Some(heading) = heading {
                    if !run.is_empty() {
                        screen = screen.checklist(std::mem::take(&mut run));
                    }
                    screen = screen.section(heading.clone());
                }
                run.push((
                    format!("tick-{at}"),
                    amount(&recipe.ingredients[*at], cooking.scale),
                    String::new(),
                    cooking.ticked.contains(at),
                ));
            }
            if run.is_empty() {
                screen
            } else {
                screen.checklist(run)
            }
        };
        let pages = list_pages_of(
            &context.metrics(),
            lines.len(),
            |first, range| paged(build(first, range)).page_position(1, 2),
            |line| format!("tick-{}", lines[line].1),
        );
        let page = self.ticks_page.min(pages.len().saturating_sub(1));
        let screen = numbered(build(false, pages[page].clone()), page, pages.len()).build();
        self.ticks_page = page;
        self.folds.set(pages);
        screen
    }
}

fn put(screen: ScreenBuilder, blocks: &[Block]) -> ScreenBuilder {
    blocks
        .iter()
        .fold(screen, |screen, block| block.put(screen))
}

/// Folds a page of blocks. They have to be the last things on it, and each
/// is one node, whatever stands before them.
fn fold_blocks(
    metrics: &DisplayMetrics,
    blocks: &[Block],
    build: impl Fn(bool, Range<usize>) -> ScreenBuilder,
) -> Vec<Range<usize>> {
    fold(
        metrics,
        blocks.len(),
        build,
        |screen, layout, start, at| {
            let count = (blocks.len() - start).min(MAX_ROWS);
            let node = screen.nodes.len() - count + (at - start);
            let id = screen.nodes.get(node)?.id();
            layout
                .nodes
                .iter()
                .filter(|node| node.id == id)
                .map(|node| node.rect.y + node.rect.height)
                .max()
        },
        |at| blocks[at].leads(),
    )
}

/// Folds rows that can be found by the name each is tapped by.
fn list_pages_of(
    metrics: &DisplayMetrics,
    count: usize,
    build: impl Fn(bool, Range<usize>) -> ScreenBuilder,
    name: impl Fn(usize) -> String,
) -> Vec<Range<usize>> {
    fold(
        metrics,
        count,
        build,
        |_, layout, _, at| {
            layout
                .rect_of_action(action_id(&name(at)))
                .map(|rect| rect.y + rect.height)
        },
        |_| false,
    )
}

/// The pages of the list. Every row in it is two lines tall, so one page is
/// measured and the rest are the same: a box may hold thousands.
fn list_pages(
    metrics: &DisplayMetrics,
    count: usize,
    first: &ScreenBuilder,
    plain: &ScreenBuilder,
) -> Vec<Range<usize>> {
    let measured = |top: &ScreenBuilder| {
        let build = |_: bool, range: Range<usize>| {
            paged(top.clone()).page_position(1, 2).rows(range.map(|at| {
                let lead = RowLead::Icon(Glyph::Book);
                (format!("measure-{at}"), "Xg", "Xg", lead)
            }))
        };
        let pages = list_pages_of(metrics, MAX_ROWS, build, |at| format!("measure-{at}"));
        pages.first().map_or(0, ExactSizeIterator::len)
    };
    let mut pages = Vec::new();
    pages.push(0..measured(first).min(count));
    let each = measured(plain).max(1);
    let mut start = pages[0].end;
    while start < count {
        let end = (start + each).min(count);
        pages.push(start..end);
        start = end;
    }
    pages
}

/// Where a recipe came from: a page on the web, or a book and everything
/// else.
fn lead(recipe: &Recipe) -> Glyph {
    let site = !recipe.source.contains(' ') && recipe.source.contains('.');
    if site || (recipe.source.is_empty() && !recipe.url.is_empty()) {
        Glyph::Globe
    } else {
        Glyph::Book
    }
}

/// The line under a recipe's name in the list.
fn about(recipe: &Recipe) -> String {
    let mut facts = Vec::new();
    if let Some(serves) = recipe.serves {
        facts.push(format!("Serves {serves}"));
    }
    if let Some((name, time)) = recipe.times.last() {
        facts.push(if name == "Total" {
            time.clone()
        } else {
            format!("{name} {time}")
        });
    }
    if facts.len() < 2 {
        facts.extend(recipe.categories.first().cloned());
    }
    if facts.is_empty() {
        facts.push(if recipe.source.is_empty() {
            format!("{} ingredients", recipe.ingredients.len())
        } else {
            recipe.source.clone()
        });
    }
    facts.join(" · ")
}

fn recipe_head(screen: ScreenBuilder, recipe: &Recipe) -> ScreenBuilder {
    // Here in full. Later pages have it in the bar, cut short if need be.
    let mut screen = screen.heading(said(&recipe.title));
    if !recipe.source.is_empty() {
        screen = screen.secondary(said(&recipe.source));
    }
    let mut facts: Vec<(String, String)> = Vec::new();
    if !recipe.makes.is_empty() {
        facts.push(("Makes".to_owned(), said(&recipe.makes)));
    }
    for (name, time) in &recipe.times {
        facts.push((name.clone(), said(time)));
    }
    if facts.is_empty() {
        screen
    } else {
        screen.facts(facts)
    }
}

fn blocks(recipe: &Recipe, scale: Scale, most: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    let paragraphs = |blocks: &mut Vec<Block>, text: &str| {
        for paragraph in text.lines() {
            blocks.extend(cut(&said(paragraph), most).into_iter().map(Block::Text));
        }
    };
    paragraphs(&mut blocks, &recipe.about);
    if !recipe.ingredients.is_empty() {
        let size = if scale.is_one() {
            String::new()
        } else if let Some(serves) = recipe.serves {
            format!("for {}", serves * scale.times / scale.over)
        } else {
            scales(recipe)
                .into_iter()
                .find(|(_, one)| same(*one, scale))
                .map(|(name, _)| name)
                .unwrap_or_default()
        };
        blocks.push(Block::Section("Ingredients", size));
        for ingredient in &recipe.ingredients {
            let text = amount(ingredient, scale);
            if ingredient.heading {
                blocks.push(Block::Group(text));
            } else {
                blocks.push(Block::Text(text));
            }
        }
    }
    if !recipe.steps.is_empty() {
        blocks.push(Block::Section("Method", String::new()));
        let mut section = "";
        for (at, step) in recipe.steps.iter().enumerate() {
            if step.section != section {
                section = &step.section;
                if !section.is_empty() {
                    blocks.push(Block::Group(said(section)));
                }
            }
            let text = format!("{}. {}", at + 1, said(&step.text));
            blocks.extend(cut(&text, most).into_iter().map(Block::Text));
        }
    }
    if !recipe.notes.is_empty() {
        blocks.push(Block::Section("Notes", String::new()));
        paragraphs(&mut blocks, &recipe.notes);
    }
    if !recipe.url.is_empty() {
        blocks.push(Block::Small(said(&recipe.url)));
    }
    blocks
}

/// What stands under the command on the page about adding recipes.
fn help() -> Vec<Block> {
    let text = |text: &str| Block::Text(text.to_owned());
    vec![
        Block::Section("What FILE can be", String::new()),
        text("A recipe page saved from a web browser as HTML."),
        text("A Cooklang recipe, ending in .cook."),
        text("A Paprika export."),
        Block::Small("A recipe sent again takes the place of the one you have.".to_owned()),
    ]
}

/// For a recipe that is no longer there. Nothing leads here, and going back
/// is all there is to do.
fn gone() -> Screen {
    ScreenBuilder::new("recipebox-gone")
        .top_bar("Recipe Box")
        .owns_back(true)
        .text("This recipe is no longer in the box.")
        .build()
}

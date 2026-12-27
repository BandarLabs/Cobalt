//! Lists and passages set by the toolkit, shared out over as many pages as
//! they take. Each page is measured as it will be drawn.

use kobo_sdk::{Chrome, Context, Position, RowLead, Screen, ScreenBuilder};

/// The fewest words of a passage worth beginning at the foot of a page.
const FEW_WORDS: usize = 8;

pub struct Line {
    pub action: String,
    pub title: String,
    pub summary: String,
    pub lead: RowLead,
}

pub fn page_number(page: usize) -> u16 {
    u16::try_from(page).unwrap_or(u16::MAX)
}

pub fn fits(screen: &Screen, context: &Context) -> bool {
    let metrics = context.metrics();
    kobo_ui::with_text_scale(metrics.text_scale, || {
        !screen
            .diagnostics(&metrics, &Chrome::measuring(true))
            .has_errors()
    })
}

/// Something said on a page that can run on to the next one.
pub struct Passage {
    /// What it is headed with, on the page it begins on. A passage with no
    /// label is either the name at the top or the words right under it.
    pub label: Option<&'static str>,
    pub is_name: bool,
    pub text: String,
}

impl Passage {
    fn put(&self, screen: ScreenBuilder, begins: bool, text: String) -> ScreenBuilder {
        if self.is_name {
            return screen.heading(text);
        }
        match self.label.filter(|_| begins) {
            Some(label) => screen.section(label).text(text),
            None => screen.text(text),
        }
    }
}

/// Sets passages under `top` on as many pages as they take, whole. Each page
/// is measured as it will be drawn, page number and all.
pub fn flowed(context: &Context, top: &ScreenBuilder, passages: &[Passage]) -> Vec<ScreenBuilder> {
    let whole = passages.iter().fold(top.clone(), |screen, passage| {
        passage.put(screen, true, passage.text.clone())
    });
    if fits(&whole.clone().build(), context) {
        return vec![whole];
    }
    let mut pages = Vec::new();
    let mut page = top.clone();
    let mut is_empty = true;
    for passage in passages {
        let words: Vec<&str> = passage.text.split_whitespace().collect();
        let mut from = 0;
        while from < words.len() {
            let left = words.len() - from;
            let with = |count: usize| {
                let text = words[from..from + count].join(" ");
                passage.put(page.clone(), from == 0, text)
            };
            let holds = |count: usize| fits(&with_place(with(count), 0, 2).build(), context);
            let mut most = left;
            if !holds(left) {
                let mut too_many = left;
                most = 0;
                while too_many - most > 1 {
                    let middle = usize::midpoint(most, too_many);
                    if holds(middle) {
                        most = middle;
                    } else {
                        too_many = middle;
                    }
                }
            }
            // A few words alone at the foot of a page are harder to follow
            // than a short page.
            if most < left.min(FEW_WORDS) && !is_empty {
                pages.push(std::mem::replace(&mut page, top.clone()));
                is_empty = true;
                continue;
            }
            // An empty page always takes something, or this would never end.
            let count = most.max(1);
            page = with(count);
            is_empty = false;
            from += count;
            if from < words.len() {
                pages.push(std::mem::replace(&mut page, top.clone()));
                is_empty = true;
            }
        }
    }
    if !is_empty || pages.is_empty() {
        pages.push(page);
    }
    pages
}

/// The first of these drawings that fits the panel, or the last of them.
pub fn first_that_fits<T: Copy>(
    context: &Context,
    sizes: &[T],
    mut draw: impl FnMut(T) -> Screen,
) -> Screen {
    let mut screen = draw(sizes[0]);
    for size in &sizes[1..] {
        if fits(&screen, context) {
            break;
        }
        screen = draw(*size);
    }
    screen
}

pub fn with_place(mut screen: ScreenBuilder, page: usize, count: usize) -> ScreenBuilder {
    if count > 1 {
        screen = screen
            .page_turns("previous", "next")
            .page_position(page_number(page + 1), page_number(count));
    }
    screen
}

/// A list in labelled groups under `top`, cut to the page asked for. Returns
/// the screen, the page it settled on and how many there are. `bar` is
/// whether `top` has controls along the foot of the screen.
pub fn listed(
    context: &Context,
    top: ScreenBuilder,
    lines: &[(Option<String>, Line)],
    page: usize,
    bar: bool,
) -> (ScreenBuilder, usize, usize) {
    let measured: Vec<(Option<&str>, &str, &str)> = lines
        .iter()
        .map(|(section, line)| {
            (
                section.as_deref(),
                line.title.as_str(),
                line.summary.as_str(),
            )
        })
        .collect();
    let layout = context.paginate_rows_in_sections_under(
        &measured,
        bar,
        Position::AtTheFoot,
        &top.clone().build(),
    );
    let count = layout.len().max(1);
    let page = page.min(count - 1);
    let mut screen = top;
    let mut run: Vec<(String, String, String, RowLead)> = Vec::new();
    for index in layout.get(page).cloned().unwrap_or_default() {
        let (section, line) = &lines[index];
        if let Some(section) = section {
            if !run.is_empty() {
                screen = screen.rows(std::mem::take(&mut run));
            }
            screen = screen.section(section.clone());
        }
        run.push((
            line.action.clone(),
            line.title.clone(),
            line.summary.clone(),
            line.lead,
        ));
    }
    if !run.is_empty() {
        screen = screen.rows(run);
    }
    (with_place(screen, page, count), page, count)
}

/// The page a line of a list is on.
pub fn page_of(
    context: &Context,
    top: &ScreenBuilder,
    lines: &[(Option<String>, Line)],
    line: usize,
) -> usize {
    let measured: Vec<(Option<&str>, &str, &str)> = lines
        .iter()
        .map(|(section, line)| {
            (
                section.as_deref(),
                line.title.as_str(),
                line.summary.as_str(),
            )
        })
        .collect();
    context
        .paginate_rows_in_sections_under(&measured, true, Position::AtTheFoot, &top.clone().build())
        .iter()
        .position(|page| page.contains(&line))
        .unwrap_or(0)
}

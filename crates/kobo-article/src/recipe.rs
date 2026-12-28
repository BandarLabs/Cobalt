//! Putting a recipe back that was left out of its own page.
//!
//! A page with a recipe on it tells a story first, about the cook and how the
//! dish came about, and sets the recipe after it in a box of its own. The
//! story is prose and the recipe is two lists, so the extractor takes the
//! story and leaves the recipe, which is what somebody standing in a kitchen
//! opened the page for.
//!
//! A recipe says what it is. One part of it is headed "Ingredients" and
//! another "Directions", or a word of the kind, and few pages about anything
//! else have both.

use dom_query::{Document, NodeRef};

use crate::matching::Matching;

const INGREDIENTS: [&str; 12] = [
    "ingredients",
    "zutaten",
    "ingrédients",
    "ingredienti",
    "ingredientes",
    "ingrediënten",
    "ingredienser",
    "ainekset",
    "składniki",
    "ингредиенты",
    "材料",
    "المكونات",
];

const DIRECTIONS: [&str; 22] = [
    "directions",
    "instructions",
    "method",
    "preparation",
    "steps",
    "zubereitung",
    "préparation",
    "instructions de préparation",
    "preparazione",
    "procedimento",
    "preparación",
    "elaboración",
    "modo de preparo",
    "preparação",
    "bereiding",
    "bereidingswijze",
    "tillagning",
    "fremgangsmåde",
    "przygotowanie",
    "приготовление",
    "作り方",
    "طريقة التحضير",
];

/// The most letters in either part. A box larger than this is the page.
const MOST_LETTERS: usize = 12_000;

/// The most letters in the box that says how long it takes and how many it
/// serves.
const MOST_DETAILS: usize = 400;

/// One part of a recipe as the page had it.
pub struct Part {
    html: String,
    /// Lines of it, to see whether they came through extraction.
    lines: Vec<String>,
}

/// The parts of the recipe on a page, in its order, or nothing when it has
/// none. Looked for before extraction, which takes the page apart.
pub fn find(document: &Document) -> Vec<Part> {
    let ingredients = headed(document, &INGREDIENTS);
    let directions = headed(document, &DIRECTIONS);
    // A page may offer the words as links to the parts before it has the
    // parts. The first of each that has something under it is the part.
    let Some(first) = ingredients.iter().find_map(|heading| under(heading)) else {
        return Vec::new();
    };
    let Some(then) = directions.iter().find_map(|heading| under(heading)) else {
        return Vec::new();
    };
    let holds = |outer: &NodeRef<'_>, inner: &NodeRef<'_>| {
        outer.id == inner.id || inner.ancestors_it(None).any(|node| node.id == outer.id)
    };
    let mut parts: Vec<NodeRef<'_>> = Vec::new();
    // One box may be headed by both, with the lists one after the other in it.
    if holds(&first, &then) {
        parts.push(first);
    } else if holds(&then, &first) {
        parts.push(then);
    } else {
        parts.extend(details(&first));
        parts.push(first);
        parts.push(then);
    }
    parts
        .iter()
        .map(|part| Part {
            html: part.html().to_string(),
            lines: lines(part),
        })
        .collect()
}

/// Adds the parts that did not come through to the end of the story.
///
/// The ingredients go before the directions when those did come through.
pub fn put_back(content: &str, parts: &[Part]) -> String {
    if parts.is_empty() {
        return content.to_owned();
    }
    let document = Document::from(content);
    let text = plain(&document.select("body").text());
    let missing: Vec<&Part> = parts.iter().filter(|part| !part.is_in(&text)).collect();
    if missing.is_empty() {
        return content.to_owned();
    }
    let added: String = missing.iter().map(|part| part.html.as_str()).collect();
    let came = parts.last().is_some_and(|last| last.is_in(&text));
    let before = came
        .then(|| headed(&document, &DIRECTIONS).into_iter().next())
        .flatten();
    if let Some(heading) = before {
        heading.before_html(added);
    } else {
        let body = document.select("body");
        let root = body.select("#readability-page-1");
        let end = if root.exists() { root } else { body };
        end.append_html(added);
    }
    document.html().to_string()
}

impl Part {
    fn is_in(&self, text: &str) -> bool {
        let found = self.lines.iter().filter(|line| text.contains(*line));
        found.count() * 2 > self.lines.len()
    }
}

/// The elements that say one of `words` and no more, outside the menus.
fn headed<'a>(document: &'a Document, words: &[&str]) -> Vec<NodeRef<'a>> {
    let body = document.select("body");
    let Some(body) = body.nodes().first().copied() else {
        return Vec::new();
    };
    body.descendants_it()
        .filter(NodeRef::is_text)
        .filter(|node| {
            let text = node.text();
            let said = text.trim().trim_end_matches(':');
            said.len() <= 60 && words.contains(&said.to_lowercase().as_str())
        })
        .filter_map(|node| node.parent())
        .filter(|node| {
            !std::iter::once(*node)
                .chain(node.ancestors_it(None))
                .any(|outer| outer.is_any_of("a, button, nav, header, footer, select"))
        })
        .collect()
}

/// The smallest box around a heading that has a list under it, or a few
/// sentences.
fn under<'a>(heading: &NodeRef<'a>) -> Option<NodeRef<'a>> {
    let own = letters(heading);
    heading
        .ancestors_it(None)
        .take_while(|outer| !outer.is_any_of("body, html"))
        .find(|outer| {
            let items = outer
                .descendants_it()
                .filter(|inner| inner.has_name("li") && letters(inner) > 0)
                .count();
            items >= 2 || letters(outer) >= own + 200
        })
        .filter(|outer| letters(outer) <= MOST_LETTERS)
}

/// The box before the ingredients, when it says how many the recipe serves.
fn details<'a>(ingredients: &NodeRef<'a>) -> Option<NodeRef<'a>> {
    let before = ingredients.prev_element_sibling()?;
    let text = before.text().to_lowercase();
    let says = [
        "serves", "servings", "yield", "portion", "personen", "porzioni",
    ]
    .iter()
    .any(|word| text.contains(word));
    (says
        && text.contains(|letter: char| letter.is_ascii_digit())
        && letters(&before) <= MOST_DETAILS)
        .then_some(before)
}

/// A few lines of a part, as they are compared.
fn lines(part: &NodeRef<'_>) -> Vec<String> {
    let said = |name: &str| -> Vec<String> {
        part.descendants_it()
            .filter(|node| node.has_name(name))
            .map(|node| plain(&node.text()))
            .filter(|line| line.chars().count() >= 6)
            .take(12)
            .collect()
    };
    let items = said("li");
    if !items.is_empty() {
        return items;
    }
    let paragraphs = said("p");
    if paragraphs.is_empty() {
        vec![plain(&part.text())]
    } else {
        paragraphs
    }
}

fn letters(node: &NodeRef<'_>) -> usize {
    node.text().chars().filter(|c| !c.is_whitespace()).count()
}

fn plain(text: &str) -> String {
    text.chars()
        .filter(|letter| letter.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTS: &str = "<div class=\"facts\"><p>Cook time: 4 hrs</p><p>Serves 8</p></div>\
        <div class=\"what\"><h2>Ingredients</h2><ul><li>1 pound dried beans</li>\
        <li>3 tablespoons salt</li><li>2 whole chiles</li></ul></div>\
        <div class=\"how\"><h2>Directions</h2><ol><li>Soak the beans overnight.</li>\
        <li>Toast the chiles until they smell of smoke.</li></ol></div>";
    const STORY: &str = "<div id=\"readability-page-1\"><p>I came to chili late.</p></div>";

    fn page(recipe: &str) -> Document {
        Document::from(format!(
            "<html><body><nav><a>Ingredients</a></nav><div><p>I came to chili late.</p></div>\
             {recipe}</body></html>"
        ))
    }

    #[test]
    fn a_recipe_left_out_of_its_page_comes_after_the_story() {
        let parts = find(&page(LISTS));
        assert_eq!(parts.len(), 3);
        let made = put_back(STORY, &parts);
        let at = |words: &str| made.find(words).unwrap_or_else(|| panic!("no {words}"));
        assert!(at("came to chili") < at("Serves 8"));
        assert!(at("Serves 8") < at("dried beans"));
        assert!(at("dried beans") < at("Soak the beans"));
    }

    #[test]
    fn a_recipe_that_came_through_is_not_told_twice() {
        let parts = find(&page(LISTS));
        let whole = format!("<div>{STORY}{LISTS}</div>");
        assert_eq!(put_back(&whole, &parts), whole);
        // With its directions there, only the rest is put before them.
        let how = LISTS.find("<div class=\"how\">").expect("the directions");
        let made = put_back(&format!("{STORY}{}", &LISTS[how..]), &parts);
        assert_eq!(made.matches("Soak the beans").count(), 1);
        assert!(made.find("dried beans") < made.find("Soak the beans"));
    }

    #[test]
    fn a_page_with_one_of_the_two_is_no_recipe() {
        let method = "<div><h2>Method</h2><ol><li>We asked forty people.</li>\
                      <li>We asked them again a year later.</li></ol></div>";
        assert!(find(&page(method)).is_empty());
        assert!(find(&page("<p>Nothing to cook.</p>")).is_empty());
    }

    #[test]
    fn both_lists_in_one_box_are_one_part() {
        let flat = "<div class=\"card\"><p>Ingredients:</p><p>1 pound dried beans, a handful of \
                    dried chiles, salt, two onions, a head of garlic, and as much stock as covers \
                    all of it with room to spare, and then a little more than that to be safe on \
                    the day, for the beans drink it.</p><p>Method</p><ol><li>Soak them.</li>\
                    <li>Boil them slowly.</li></ol></div>";
        assert_eq!(find(&page(flat)).len(), 1);
    }
}

//! Finding the recipe in a saved web page.
//!
//! Sites that want their recipes found by search engines describe them once
//! more in the page, as schema.org data in a script the reader of the page
//! never sees. That is what is read here. The words on the page are not
//! guessed at: a page without the data is refused.

use crate::paprika::{servings, steps};
use crate::recipe::{Ingredient, Recipe, Step};
use kobo_json::Value;

/// How deep a list inside a list is followed.
const DEEPEST: usize = 8;

/// Every recipe the page describes.
pub fn read(html: &str) -> Vec<Recipe> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(at) = find_script(rest) {
        let after = &rest[at + "<script".len()..];
        let Some(open) = after.find('>') else { break };
        let (inside, body) = (&after[..open], &after[open + 1..]);
        let end = find_ignoring_case(body, "</script").unwrap_or(body.len());
        let described = kobo_html::attribute(inside, "type")
            .is_some_and(|kind| kind.to_ascii_lowercase().contains("ld+json"));
        if described {
            if let Some(value) = parsed(&body[..end]) {
                recipes(&value, 0, &mut found);
            }
        }
        rest = &body[end..];
    }
    found
}

fn find_script(html: &str) -> Option<usize> {
    find_ignoring_case(html, "<script")
}

fn find_ignoring_case(text: &str, wanted: &str) -> Option<usize> {
    text.as_bytes()
        .windows(wanted.len())
        .position(|window| window.eq_ignore_ascii_case(wanted.as_bytes()))
}

/// Parses the data, allowing for the two mistakes sites make most: line
/// breaks left inside a string, and the whole wrapped in a comment.
fn parsed(text: &str) -> Option<Value> {
    let text = text.trim();
    let text = text.strip_prefix("<!--").unwrap_or(text);
    let text = text.strip_suffix("-->").unwrap_or(text);
    let text = text.trim().trim_end_matches(';');
    if text.chars().any(char::is_control) {
        let plain: String = text
            .chars()
            .map(|character| {
                if character.is_control() {
                    ' '
                } else {
                    character
                }
            })
            .collect();
        return kobo_json::parse(&plain).ok();
    }
    kobo_json::parse(text).ok()
}

/// Gathers recipes from wherever they are: alone, in a list, or among the
/// other things a page describes.
pub fn recipes(value: &Value, depth: usize, found: &mut Vec<Recipe>) {
    if depth > DEEPEST {
        return;
    }
    if let Some(list) = value.as_array() {
        for one in list {
            recipes(one, depth + 1, found);
        }
        return;
    }
    if is_type(value, "Recipe") {
        if let Some(recipe) = recipe(value) {
            found.push(recipe);
        }
        return;
    }
    for key in [
        "@graph",
        "mainEntity",
        "mainEntityOfPage",
        "itemListElement",
        "item",
    ] {
        if let Some(inner) = value.get(key) {
            recipes(inner, depth + 1, found);
        }
    }
}

fn is_type(value: &Value, wanted: &str) -> bool {
    let named = |kind: &Value| {
        kind.as_str()
            .is_some_and(|kind| kind.rsplit(['/', '#']).next() == Some(wanted))
    };
    value.get("@type").is_some_and(|kind| {
        named(kind) || kind.as_array().is_some_and(|kinds| kinds.iter().any(named))
    })
}

fn recipe(value: &Value) -> Option<Recipe> {
    let mut recipe = Recipe {
        title: words(value.get("name")),
        source: named(value.get("publisher"))
            .or_else(|| named(value.get("author")))
            .unwrap_or_default(),
        url: words(value.get("url")),
        about: words(value.get("description")),
        ..Recipe::default()
    };
    if recipe.url.is_empty() {
        recipe.url = value
            .get("mainEntityOfPage")
            .map(|page| words(page.get("@id").or(Some(page))))
            .unwrap_or_default();
    }
    if recipe.source.is_empty() {
        site(&recipe.url).clone_into(&mut recipe.source);
    }
    // Often given twice, as "4" and as "4 servings".
    let yields = match value.get("recipeYield") {
        Some(Value::Array(yields)) => yields.iter().map(|one| words(Some(one))).collect(),
        other => vec![words(other)],
    };
    for one in yields {
        let (serves, makes) = servings(&one);
        recipe.serves = recipe.serves.or(serves);
        if recipe.makes.is_empty() {
            recipe.makes = makes;
        }
    }
    if recipe.serves.is_some() {
        recipe.makes.clear();
    }
    for (key, name) in [
        ("prepTime", "Preparation"),
        ("cookTime", "Cooking"),
        ("totalTime", "Total"),
    ] {
        if let Some(time) = value.get(key).and_then(Value::as_str).and_then(length) {
            recipe.times.push((name.to_owned(), time));
        }
    }
    for key in ["recipeCategory", "recipeCuisine"] {
        match value.get(key) {
            Some(Value::Array(list)) => recipe
                .categories
                .extend(list.iter().map(|one| words(Some(one)))),
            Some(Value::String(list)) => recipe
                .categories
                .extend(list.split(',').map(|one| one.trim().to_owned())),
            _ => {}
        }
    }
    let ingredients = value
        .get("recipeIngredient")
        .or_else(|| value.get("ingredients"));
    let ingredients = match ingredients {
        Some(Value::Array(list)) => list.iter().map(|one| words(Some(one))).collect(),
        Some(Value::String(text)) => plain(text).lines().map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    recipe.ingredients = ingredients
        .into_iter()
        .map(|text| Ingredient {
            text,
            ..Ingredient::default()
        })
        .collect();
    if let Some(method) = value.get("recipeInstructions") {
        instructions(method, "", 0, &mut recipe.steps);
    }
    recipe.is_worth_keeping().then_some(recipe)
}

fn instructions(value: &Value, section: &str, depth: usize, found: &mut Vec<Step>) {
    if depth > DEEPEST {
        return;
    }
    match value {
        Value::Array(list) => {
            for one in list {
                instructions(one, section, depth + 1, found);
            }
        }
        Value::String(text) => {
            found.extend(steps(&plain(text)).into_iter().map(|mut step| {
                if step.section.is_empty() {
                    section.clone_into(&mut step.section);
                }
                step
            }));
        }
        Value::Object(_) => {
            if let Some(inner) = value.get("itemListElement") {
                let name = words(value.get("name"));
                let section = if is_type(value, "HowToSection") && !name.is_empty() {
                    name.as_str()
                } else {
                    section
                };
                instructions(inner, section, depth + 1, found);
            } else {
                let text = words(value.get("text"));
                let text = if text.is_empty() {
                    words(value.get("name"))
                } else {
                    text
                };
                if !text.is_empty() {
                    found.push(Step {
                        text,
                        section: section.to_owned(),
                        ..Step::default()
                    });
                }
            }
        }
        _ => {}
    }
}

/// A person or an organisation, alone or in a list.
fn named(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let first = value.as_array().and_then(<[Value]>::first).unwrap_or(value);
    let name = words(first.get("name").or(Some(first)));
    (!name.is_empty()).then_some(name)
}

/// A value as plain text. Numbers count, since a yield is often one.
fn words(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => plain(text).trim().to_owned(),
        Some(Value::Number(_)) => value
            .and_then(Value::as_i64)
            .map(|number| number.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// Text with the markup and the entities taken out, which sites leave in
/// both, and sometimes twice over.
fn plain(text: &str) -> String {
    if !text.contains(['<', '&']) {
        return text.to_owned();
    }
    let once = kobo_html::to_text(text);
    if once.contains('&') && once.contains(';') {
        kobo_html::decode_entities(&once)
    } else {
        once
    }
}

fn site(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host)
}

/// `PT1H20M` as `1 h 20 min`.
fn length(time: &str) -> Option<String> {
    let mut minutes = 0_u32;
    let mut number = 0_u32;
    let mut in_time = false;
    for character in time.trim().strip_prefix('P')?.chars() {
        match character {
            'T' => in_time = true,
            digit if digit.is_ascii_digit() => {
                number = number
                    .checked_mul(10)?
                    .checked_add(digit.to_digit(10)?)
                    .filter(|number| *number < 100_000)?;
            }
            'D' => minutes = minutes.checked_add(std::mem::take(&mut number) * 24 * 60)?,
            'H' => minutes = minutes.checked_add(std::mem::take(&mut number) * 60)?,
            'M' if in_time => minutes = minutes.checked_add(std::mem::take(&mut number))?,
            // Seconds, and a fraction of them, are not worth a line.
            'S' | '.' => number = 0,
            _ => return None,
        }
    }
    match (minutes / 60, minutes % 60) {
        (0, 0) => None,
        (0, minutes) => Some(format!("{minutes} min")),
        (hours, 0) => Some(format!("{hours} h")),
        (hours, minutes) => Some(format!("{hours} h {minutes} min")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<html><head><title>x</title>
<script>var a = "<not this>";</script>
<script type="application/ld+json">{"@context":"https://schema.org","@graph":[
{"@type":"WebSite","name":"A site"},
{"@type":["Recipe","NewsArticle"],"name":"Lemon &amp; thyme chicken","author":{"@type":"Person","name":"A Cook"},
"url":"https://www.example.org/chicken","recipeYield":["4","4 servings"],"prepTime":"PT15M","cookTime":"PT1H20M",
"totalTime":"P0DT0S","recipeCategory":"Dinner, Main","description":"Crisp
skin.","recipeIngredient":["1 chicken","&frac12; lemon","2 sprigs thyme"],
"recipeInstructions":[{"@type":"HowToSection","name":"Roast","itemListElement":[
{"@type":"HowToStep","text":"<p>Heat the oven.</p>"},{"@type":"HowToStep","name":"Roast it."}]},
{"@type":"HowToStep","text":"Rest for 10 minutes."}]}]}</script></head></html>"#;

    #[test]
    fn the_recipe_a_page_describes_is_read() {
        let mut found = read(PAGE);
        assert_eq!(found.len(), 1);
        let recipe = found.remove(0).tidy();
        assert_eq!(recipe.title, "Lemon & thyme chicken");
        assert_eq!(recipe.source, "A Cook");
        assert_eq!(recipe.serves, Some(4));
        assert_eq!(
            recipe.times,
            [
                ("Preparation".to_owned(), "15 min".to_owned()),
                ("Cooking".to_owned(), "1 h 20 min".to_owned())
            ]
        );
        assert_eq!(recipe.categories, ["Dinner", "Main"]);
        assert_eq!(recipe.about, "Crisp skin.");
        assert_eq!(recipe.ingredients[1].text, "½ lemon");
        assert_eq!(recipe.steps.len(), 3);
        assert_eq!(recipe.steps[0].text, "Heat the oven.");
        assert_eq!(recipe.steps[0].section, "Roast");
        assert_eq!(recipe.steps[2].section, "");
    }

    #[test]
    fn a_method_in_one_string_is_a_step_to_a_line() {
        let page = r#"<SCRIPT TYPE='application/ld+json'>[{"@type":"http://schema.org/Recipe",
"name":"Rice","recipeYield":"24 balls","recipeIngredient":"1 cup rice",
"recipeInstructions":"1. Boil.\n2. Drain.","mainEntityOfPage":{"@id":"https://www.rice.example/a"}}]</SCRIPT>"#;
        let recipe = read(page).remove(0).tidy();
        assert_eq!(recipe.source, "rice.example");
        assert_eq!((recipe.serves, recipe.makes.as_str()), (None, "24 balls"));
        let steps: Vec<&str> = recipe.steps.iter().map(|step| step.text.as_str()).collect();
        assert_eq!(steps, ["Boil.", "Drain."]);
    }

    #[test]
    fn pages_without_a_recipe_give_none_and_broken_ones_never_panic() {
        for page in [
            "",
            "<script",
            "<script type=\"application/ld+json\">",
            "<script type=\"application/ld+json\">{\"@type\":\"Recipe\"</script>",
            "<script type=\"application/ld+json\">{\"@type\":\"Recipe\",\"name\":\"Empty\"}</script>",
            "<html><body><h1>Soup</h1></body></html>",
        ] {
            assert!(read(page).is_empty(), "{page}");
        }
        for end in 0..PAGE.len() {
            if PAGE.is_char_boundary(end) {
                let _ = read(&PAGE[..end]);
            }
        }
    }

    #[test]
    fn lengths_of_time_are_written_out() {
        for (time, wanted) in [
            ("PT45M", Some("45 min")),
            ("PT2H", Some("2 h")),
            ("P1DT2H", Some("26 h")),
            ("PT0M", None),
            ("45 minutes", None),
            ("PT99999999999H", None),
        ] {
            assert_eq!(length(time).as_deref(), wanted, "{time}");
        }
    }
}

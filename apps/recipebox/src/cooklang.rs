//! Reading Cooklang (`.cook`) files, where the ingredients are written
//! inside the method: `Fry the @onion{1} for ~{5%minutes}.`

use crate::recipe::{line, Ingredient, Recipe, Step};

/// Reads one file. `name` is its file name, which is the recipe's title when
/// the file gives none.
pub fn read(text: &str, name: &str) -> Recipe {
    let text = text.trim_start_matches('\u{feff}');
    let mut recipe = Recipe {
        title: name.to_owned(),
        ..Recipe::default()
    };
    let body = front_matter(text, &mut recipe);
    let body = without_comments(body);
    let mut section = String::new();
    let mut paragraph = String::new();
    for row in body.lines() {
        let row = row.trim();
        if let Some(entry) = row.strip_prefix(">>") {
            if let Some((key, value)) = entry.split_once(':') {
                detail(&mut recipe, key, value);
            }
            continue;
        }
        let heading = row.starts_with('=').then(|| row.trim_matches(['=', ' ']));
        if row.is_empty() || heading.is_some() || row.starts_with('>') {
            add_step(&mut recipe, &mut paragraph, &section);
        }
        if let Some(heading) = heading {
            heading.clone_into(&mut section);
        } else if let Some(note) = row.strip_prefix('>') {
            if !recipe.notes.is_empty() {
                recipe.notes.push('\n');
            }
            recipe.notes.push_str(note.trim());
        } else if !row.is_empty() {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(row);
        }
    }
    add_step(&mut recipe, &mut paragraph, &section);
    recipe
}

/// Reads the block of `key: value` lines between `---` marks at the top, and
/// returns what follows it.
///
/// Only the plain part of YAML that recipes use: single lines, and lists
/// either in brackets or a dash to a line.
fn front_matter<'a>(text: &'a str, recipe: &mut Recipe) -> &'a str {
    let Some(rest) = text.trim_start().strip_prefix("---") else {
        return text;
    };
    let Some(end) = rest.find("\n---") else {
        return text;
    };
    let mut key = String::new();
    for row in rest[..end].lines() {
        if let Some(item) = row.trim_start().strip_prefix("- ") {
            detail(recipe, &key, unquoted(item));
        } else if let Some((name, value)) = row.split_once(':') {
            name.trim().clone_into(&mut key);
            detail(recipe, &key, unquoted(value));
        }
    }
    let after = &rest[end + 4..];
    after.find('\n').map_or("", |at| &after[at..])
}

fn unquoted(value: &str) -> &str {
    value.trim().trim_matches(['"', '\''])
}

fn detail(recipe: &mut Recipe, key: &str, value: &str) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    let time = |recipe: &mut Recipe, name: &str| {
        let value = if value.bytes().all(|byte| byte.is_ascii_digit()) {
            format!("{value} min")
        } else {
            value.to_owned()
        };
        recipe.times.push((name.to_owned(), value));
    };
    match key.trim().to_lowercase().as_str() {
        "title" | "name" => value.clone_into(&mut recipe.title),
        "servings" | "serves" | "yield" => {
            // "4", "4 people", and "4|8|12" for the sizes it was tried at.
            let first = value.split('|').next().unwrap_or(value).trim();
            let digits: String = first.chars().take_while(char::is_ascii_digit).collect();
            let rest = first[digits.len()..].trim().to_lowercase();
            if matches!(
                rest.as_str(),
                "" | "people" | "persons" | "servings" | "portions"
            ) {
                recipe.serves = digits.parse().ok().filter(|serves| *serves > 0);
            } else {
                first.clone_into(&mut recipe.makes);
            }
        }
        "source" | "source.name" => {
            if value.starts_with("http") {
                value.clone_into(&mut recipe.url);
            } else {
                value.clone_into(&mut recipe.source);
            }
        }
        "source.url" => value.clone_into(&mut recipe.url),
        "author" | "source.author" => {
            if recipe.source.is_empty() {
                value.clone_into(&mut recipe.source);
            }
        }
        "tags" | "category" | "course" => recipe.categories.extend(
            value
                .trim_matches(['[', ']'])
                .split(',')
                .map(|tag| unquoted(tag).to_owned()),
        ),
        "prep time" | "time.prep" => time(recipe, "Preparation"),
        "cook time" | "time.cook" => time(recipe, "Cooking"),
        "time" | "time required" | "duration" | "total time" => time(recipe, "Total"),
        "description" | "introduction" => value.clone_into(&mut recipe.about),
        _ => {}
    }
}

/// Takes out `-- to the end of a line` and `[- in the middle -]`.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let block = rest.find("[-");
        // A line of dashes is a rule and not a comment, and a dash inside a
        // word is neither.
        let to_end = rest
            .match_indices("--")
            .find(|(at, _)| {
                (*at == 0 || rest[..*at].ends_with(char::is_whitespace))
                    && !rest[at + 2..].starts_with('-')
            })
            .map(|(at, _)| at);
        match (block, to_end) {
            (Some(start), other) if other.is_none_or(|other| start < other) => {
                out.push_str(&rest[..start]);
                rest = rest[start..]
                    .find("-]")
                    .map_or("", |end| &rest[start + end + 2..]);
            }
            (_, Some(start)) => {
                out.push_str(&rest[..start]);
                rest = rest[start..]
                    .find('\n')
                    .map_or("", |end| &rest[start + end..]);
            }
            _ => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

/// One paragraph is one step: takes the marks out of its words and keeps
/// what they marked.
fn add_step(recipe: &mut Recipe, paragraph: &mut String, section: &str) {
    if paragraph.trim().is_empty() {
        paragraph.clear();
        return;
    }
    let source = std::mem::take(paragraph);
    let mut step = Step {
        section: section.to_owned(),
        ..Step::default()
    };
    let mut rest = source.as_str();
    while let Some(at) = rest.find(['@', '#', '~']) {
        let mark = rest[at..].chars().next().unwrap_or('@');
        step.text.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        // An address or a lone sign is only punctuation.
        let begins_word = at == 0 || !rest[..at].ends_with(char::is_alphanumeric);
        let Some(item) = item(after, mark).filter(|_| begins_word) else {
            step.text.push(mark);
            rest = after;
            continue;
        };
        rest = item.rest;
        match mark {
            '@' => {
                step.text.push_str(&item.name);
                if !item.hidden {
                    let ingredient = item.ingredient();
                    step.uses.push(ingredient.clone());
                    if !item.again {
                        add_ingredient(recipe, ingredient, section);
                    }
                }
            }
            '#' => step.text.push_str(&item.name),
            _ => {
                let time = item.time();
                step.minutes = step.minutes.or(crate::amounts::minutes(&time));
                step.text
                    .push_str(if time.is_empty() { &item.name } else { &time });
            }
        }
    }
    step.text.push_str(rest);
    step.text = line(&step.text);
    recipe.steps.push(step);
}

fn add_ingredient(recipe: &mut Recipe, ingredient: Ingredient, section: &str) {
    // Ingredients are grouped as the method is, under the same names.
    let current = recipe
        .ingredients
        .iter()
        .rev()
        .find(|ingredient| ingredient.heading)
        .map_or("", |heading| heading.text.as_str());
    if current != section && !section.is_empty() {
        recipe.ingredients.push(Ingredient {
            text: section.to_owned(),
            heading: true,
            fixed: false,
        });
    }
    recipe.ingredients.push(ingredient);
}

struct Item<'a> {
    name: String,
    amount: String,
    unit: String,
    /// What to say after the name: how to prepare it, or that it may be left
    /// out.
    after: String,
    fixed: bool,
    /// `@&name`: something already listed, wanted again.
    again: bool,
    /// `@-name`: named in the method and left out of the list.
    hidden: bool,
    rest: &'a str,
}

impl Item<'_> {
    fn ingredient(&self) -> Ingredient {
        let mut text = String::new();
        for part in [&self.amount, &self.unit, &self.name] {
            if !part.is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(part);
            }
        }
        text.push_str(&self.after);
        Ingredient {
            text,
            heading: false,
            fixed: self.fixed,
        }
    }

    fn time(&self) -> String {
        match (self.amount.is_empty(), self.unit.is_empty()) {
            (false, false) => format!("{} {}", self.amount, self.unit),
            (false, true) => self.amount.clone(),
            _ => String::new(),
        }
    }
}

/// What follows an `@`, a `#` or a `~`: words up to a `{`, or one word.
fn item(after: &str, mark: char) -> Option<Item<'_>> {
    let mut start = after;
    let (mut again, mut hidden, mut optional) = (false, false, false);
    if mark == '@' {
        while let Some(modifier) = start.chars().next() {
            match modifier {
                '&' => again = true,
                '-' => hidden = true,
                '?' => optional = true,
                '@' | '+' => {}
                _ => break,
            }
            start = &start[modifier.len_utf8()..];
        }
    }
    // Braces belong to this item only when no other mark comes before them.
    let braced = start
        .find(['{', '@', '#', '~', '}'])
        .filter(|at| start[*at..].starts_with('{'))
        .and_then(|open| {
            let close = start[open..].find('}')? + open;
            Some((open, close))
        });
    let (name, inside, mut rest) = if let Some((open, close)) = braced {
        (&start[..open], &start[open + 1..close], &start[close + 1..])
    } else {
        let end = start
            .find(|character: char| {
                character.is_whitespace()
                    || (character.is_ascii_punctuation() && !matches!(character, '-' | '\'' | '/'))
            })
            .unwrap_or(start.len());
        (&start[..end], "", &start[end..])
    };
    if name.trim().is_empty() && (mark != '~' || inside.trim().is_empty()) {
        return None;
    }
    let mut said = String::new();
    if braced.is_some() && mark == '@' {
        if let Some(inner) = rest.strip_prefix('(') {
            if let Some(close) = inner.find(')') {
                said = format!(", {}", line(&inner[..close]));
                rest = &inner[close + 1..];
            }
        }
    }
    if optional {
        said.push_str(" (optional)");
    }
    let (amount, unit) = inside.split_once('%').unwrap_or((inside, ""));
    let (amount, fixed) = amount
        .trim()
        .strip_prefix('=')
        .map_or((amount.trim(), false), |amount| (amount.trim(), true));
    // A name may give the word to print after a bar, and a recipe kept
    // elsewhere is named by its path.
    let name = name.split('|').next().unwrap_or(name);
    let name = if name.starts_with('.') {
        name.rsplit('/').next().unwrap_or(name)
    } else {
        name
    };
    Some(Item {
        name: line(name),
        amount: line(amount),
        unit: line(unit),
        after: said,
        fixed,
        again,
        hidden,
        rest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANCAKES: &str = "---\ntitle: Thin pancakes\nservings: 4\ntags: [breakfast, 'sweet']\n\
        prep time: 10\nsource: https://example.org/pancakes\n---\n\n\
        >> cook time: 20 min\n\
        -- a comment on its own\n\
        Crack @eggs{3} into a #blender{}, then add @plain flour{125%g}(sifted),\n\
        @milk{250%ml} and @sea salt{=1%pinch}. [- not this -] Blend.\n\n\
        = To cook =\n\n\
        Leave to stand for ~{15%minutes}. Melt @butter in a #large frying pan{}.\n\n\
        > Good with lemon.\n\n\
        Fry for ~resting{1-2%minutes}, with more @&butter{} & write to a@example.org -- really\n";

    #[test]
    fn a_file_gives_its_details_its_ingredients_and_its_steps() {
        let recipe = read(PANCAKES, "pancakes").tidy();
        assert_eq!(recipe.title, "Thin pancakes");
        assert_eq!(recipe.serves, Some(4));
        assert_eq!(recipe.categories, ["breakfast", "sweet"]);
        assert_eq!(recipe.url, "https://example.org/pancakes");
        assert_eq!(recipe.notes, "Good with lemon.");
        assert_eq!(
            recipe.times,
            [
                ("Preparation".to_owned(), "10 min".to_owned()),
                ("Cooking".to_owned(), "20 min".to_owned())
            ]
        );
        let lines: Vec<&str> = recipe
            .ingredients
            .iter()
            .map(|ingredient| ingredient.text.as_str())
            .collect();
        assert_eq!(
            lines,
            [
                "3 eggs",
                "125 g plain flour, sifted",
                "250 ml milk",
                "1 pinch sea salt",
                "To cook",
                "butter"
            ]
        );
        assert!(recipe.ingredients[3].fixed && recipe.ingredients[4].heading);
        assert_eq!(
            recipe.steps[0].text,
            "Crack eggs into a blender, then add plain flour, milk and sea salt. Blend."
        );
        assert_eq!(recipe.steps[0].uses.len(), 4);
        assert_eq!(recipe.steps[1].section, "To cook");
        assert_eq!(
            recipe.steps[1].text,
            "Leave to stand for 15 minutes. Melt butter in a large frying pan."
        );
        assert_eq!(recipe.steps[1].minutes, Some(15));
        assert_eq!(
            recipe.steps[2].text,
            "Fry for 1-2 minutes, with more butter & write to a@example.org"
        );
        assert_eq!(recipe.steps[2].minutes, Some(1));
    }

    #[test]
    fn a_file_with_nothing_but_words_is_still_a_recipe() {
        let recipe = read("Boil the rice.\r\n\r\nDrain it.", "Rice").tidy();
        assert_eq!(recipe.title, "Rice");
        assert_eq!(recipe.steps.len(), 2);
        assert!(recipe.is_worth_keeping());
        assert!(!read("", "Empty").tidy().is_worth_keeping());
    }

    #[test]
    fn broken_marks_are_left_as_they_were_written_and_never_panic() {
        for text in [
            "@",
            "@{",
            "@{}",
            "~{",
            "~{}",
            "#",
            "@é{1%",
            "@a{1}(",
            "[-",
            "--",
            "=",
            ">>",
            ">> :",
            "@ @ # ~",
            "@./sauces/Mustard{1%spoon}",
            "@@@@",
            "@a{%%}",
            "~{5}",
            "---\n---",
        ] {
            let _ = read(text, "x").tidy();
        }
        let recipe = read("Cook at 180 @ gas 4 and mark #1.", "x").tidy();
        assert_eq!(recipe.steps[0].text, "Cook at 180 @ gas 4 and mark 1.");
    }

    #[test]
    fn a_yield_that_is_not_servings_is_kept_in_its_own_words() {
        let recipe = read(">> servings: 24 biscuits\nBake.", "x");
        assert_eq!(
            (recipe.serves, recipe.makes.as_str()),
            (None, "24 biscuits")
        );
        let recipe = read(">> servings: 2|4\nBake.", "x");
        assert_eq!(recipe.serves, Some(2));
    }
}

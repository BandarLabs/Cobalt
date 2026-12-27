//! A recipe, and the one file that all of them are kept in.
//!
//! The file is text, a tag and a value to a line. A tag this version does
//! not know is passed over, so an older app can still open a box a newer one
//! has written.

use std::collections::BTreeMap;

/// The most recipes kept, and the most bytes they may take.
pub const MOST_RECIPES: usize = 3000;
pub const MOST_BYTES: usize = 3 * 1024 * 1024;
/// The most text one step may hold and still be set large on a page of its
/// own at every text size.
const STEP_CHARS: usize = 420;
/// Text for a page of a recipe is cut to pieces no longer than this, so that
/// a paragraph never has to be split between two pages.
const PARAGRAPH_CHARS: usize = 500;
const MOST_LINES: usize = 400;
const HEADER: &str = "recipebox ";
const VERSION: u32 = 1;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Ingredient {
    pub text: String,
    /// The name of a group, such as "For the sauce".
    pub heading: bool,
    /// An amount that stays the same however many are served.
    pub fixed: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Step {
    pub text: String,
    /// The part of the method this step belongs to.
    pub section: String,
    /// The amounts this step calls for, when the recipe says.
    pub uses: Vec<Ingredient>,
    /// A time the recipe sets for this step.
    pub minutes: Option<u32>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Recipe {
    pub title: String,
    /// A book, a site or a person, as the recipe gives it.
    pub source: String,
    pub url: String,
    pub categories: Vec<String>,
    /// How many it serves, when that is a plain number.
    pub serves: Option<u32>,
    /// What it makes, in the recipe's own words, when it is not a number of
    /// servings: "Makes 24 biscuits".
    pub makes: String,
    /// Such as "Cooking" and "40 min".
    pub times: Vec<(String, String)>,
    pub about: String,
    pub notes: String,
    pub ingredients: Vec<Ingredient>,
    pub steps: Vec<Step>,
}

impl Recipe {
    /// What makes two recipes the same one, so that sending a recipe again
    /// replaces it instead of adding a second.
    pub fn key(&self) -> String {
        let plain = |text: &str| -> String {
            text.chars()
                .filter(|character| character.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .take(80)
                .collect()
        };
        format!("{}~{}", plain(&self.title), plain(&self.source))
    }

    /// Whether there is anything here to cook from.
    pub fn is_worth_keeping(&self) -> bool {
        let empty = self.ingredients.is_empty() && self.steps.is_empty();
        !(self.title.is_empty() || empty)
    }

    /// About how many bytes this takes in the box, and never fewer.
    fn size(&self) -> usize {
        let of = |text: &str| text.len() + 4;
        let list = |list: &[Ingredient]| list.iter().map(|one| of(&one.text)).sum::<usize>();
        of(&self.title)
            + of(&self.source)
            + of(&self.url)
            + of(&self.makes)
            // Every line of these has a tag of its own.
            + 3 * (of(&self.about) + of(&self.notes))
            + 16
            + self.categories.iter().map(|one| of(one)).sum::<usize>()
            + self
                .times
                .iter()
                .map(|(name, time)| of(name) + of(time))
                .sum::<usize>()
            + list(&self.ingredients)
            + self
                .steps
                .iter()
                .map(|step| of(&step.text) + of(&step.section) + list(&step.uses) + 16)
                .sum::<usize>()
    }

    /// Every line of text made fit to draw and to store, and steps too long
    /// for a page cut at their sentences.
    pub fn tidy(mut self) -> Self {
        for text in [&mut self.title, &mut self.source, &mut self.url] {
            *text = line(text);
        }
        self.title = shortened(&self.title, 160);
        self.source = shortened(&self.source, 120);
        self.makes = shortened(&line(&self.makes), 80);
        self.about = paragraphs(&self.about);
        self.notes = paragraphs(&self.notes);
        for category in &mut self.categories {
            *category = shortened(&line(category), 40);
        }
        self.categories.retain(|category| !category.is_empty());
        self.categories.dedup();
        self.categories.truncate(12);
        self.times = self
            .times
            .into_iter()
            .map(|(name, time)| (line(&name), shortened(&line(&time), 60)))
            .filter(|(name, time)| !name.is_empty() && !time.is_empty())
            .take(6)
            .collect();
        for ingredient in &mut self.ingredients {
            ingredient.text = shortened(&line(&ingredient.text), 240);
        }
        self.ingredients
            .retain(|ingredient| !ingredient.text.is_empty());
        self.ingredients.truncate(MOST_LINES);
        let mut steps = Vec::new();
        for step in self.steps {
            let text = line(&step.text);
            for (at, piece) in cut(&text, STEP_CHARS).into_iter().enumerate() {
                steps.push(Step {
                    text: piece,
                    section: shortened(&line(&step.section), 80),
                    // Said once, with the first of the pieces.
                    uses: if at == 0 {
                        step.uses.clone()
                    } else {
                        Vec::new()
                    },
                    minutes: step.minutes.filter(|_| at == 0),
                });
            }
        }
        steps.truncate(MOST_LINES);
        self.steps = steps;
        self
    }

    fn encode_into(&self, out: &mut String) {
        let mut put = |tag: char, text: &str| {
            if !text.is_empty() {
                out.push(tag);
                out.push(' ');
                out.push_str(text);
                out.push('\n');
            }
        };
        put('T', &self.title);
        put('s', &self.source);
        put('u', &self.url);
        for category in &self.categories {
            put('c', category);
        }
        if let Some(serves) = self.serves {
            put('n', &serves.to_string());
        }
        put('m', &self.makes);
        for (name, time) in &self.times {
            put('w', &format!("{name}\t{time}"));
        }
        for paragraph in self.about.lines() {
            put('d', paragraph);
        }
        for paragraph in self.notes.lines() {
            put('o', paragraph);
        }
        for ingredient in &self.ingredients {
            put(tag_of(ingredient, ['i', 'h', 'f']), &ingredient.text);
        }
        let mut section = "";
        for step in &self.steps {
            if step.section != section {
                section = &step.section;
                // A section that ends is a section with no name.
                put('S', if section.is_empty() { "-" } else { section });
            }
            put('p', &step.text);
            for used in &step.uses {
                put(tag_of(used, ['U', 'U', 'F']), &used.text);
            }
            if let Some(minutes) = step.minutes {
                put('M', &minutes.to_string());
            }
        }
    }
}

fn tag_of(ingredient: &Ingredient, [plain, heading, fixed]: [char; 3]) -> char {
    if ingredient.heading {
        heading
    } else if ingredient.fixed {
        fixed
    } else {
        plain
    }
}

pub fn encode(recipes: &[Recipe]) -> Vec<u8> {
    let mut out = format!("{HEADER}{VERSION}\n");
    for recipe in recipes {
        recipe.encode_into(&mut out);
    }
    out.into_bytes()
}

/// Reads a box back. `None` only when it is not one at all.
pub fn decode(bytes: &[u8]) -> Option<Vec<Recipe>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    lines.next()?.strip_prefix(HEADER)?;
    let mut recipes: Vec<Recipe> = Vec::new();
    let mut section = String::new();
    for whole in lines {
        let Some((tag, value)) = whole.split_once(' ') else {
            continue;
        };
        if tag == "T" {
            section.clear();
            recipes.push(Recipe {
                title: value.to_owned(),
                ..Recipe::default()
            });
            continue;
        }
        let Some(recipe) = recipes.last_mut() else {
            continue;
        };
        let ingredient = |heading: bool, fixed: bool| Ingredient {
            text: value.to_owned(),
            heading,
            fixed,
        };
        match tag {
            "s" => value.clone_into(&mut recipe.source),
            "u" => value.clone_into(&mut recipe.url),
            "c" => recipe.categories.push(value.to_owned()),
            "n" => recipe.serves = value.parse().ok().filter(|serves| *serves > 0),
            "m" => value.clone_into(&mut recipe.makes),
            "w" => {
                if let Some((name, time)) = value.split_once('\t') {
                    recipe.times.push((name.to_owned(), time.to_owned()));
                }
            }
            "d" => add_paragraph(&mut recipe.about, value),
            "o" => add_paragraph(&mut recipe.notes, value),
            "i" => recipe.ingredients.push(ingredient(false, false)),
            "h" => recipe.ingredients.push(ingredient(true, false)),
            "f" => recipe.ingredients.push(ingredient(false, true)),
            "S" => {
                section = if value == "-" {
                    String::new()
                } else {
                    value.to_owned()
                }
            }
            "p" => recipe.steps.push(Step {
                text: value.to_owned(),
                section: section.clone(),
                ..Step::default()
            }),
            "U" | "F" => {
                if let Some(step) = recipe.steps.last_mut() {
                    step.uses.push(ingredient(false, tag == "F"));
                }
            }
            "M" => {
                if let Some(step) = recipe.steps.last_mut() {
                    step.minutes = value.parse().ok().filter(|minutes| *minutes > 0);
                }
            }
            _ => {}
        }
    }
    Some(recipes)
}

/// Puts recipes into a box, each in place of the one it is a new copy of,
/// and the box in order of title. Gives back how many there was no room for.
pub fn merge(kept: &mut Vec<Recipe>, new: Vec<Recipe>) -> usize {
    let mut places: BTreeMap<String, usize> = kept
        .iter()
        .enumerate()
        .map(|(at, recipe)| (recipe.key(), at))
        .collect();
    let mut size: usize = kept.iter().map(Recipe::size).sum();
    let mut left_out = 0;
    for recipe in new {
        let key = recipe.key();
        let place = places.get(&key).copied();
        let grown = size + recipe.size() - place.map_or(0, |at| kept[at].size());
        if grown > MOST_BYTES || (place.is_none() && kept.len() >= MOST_RECIPES) {
            left_out += 1;
            continue;
        }
        size = grown;
        if let Some(at) = place {
            kept[at] = recipe;
        } else {
            places.insert(key, kept.len());
            kept.push(recipe);
        }
    }
    kept.sort_by_cached_key(|recipe| (recipe.title.to_lowercase(), recipe.source.clone()));
    left_out
}

fn add_paragraph(to: &mut String, paragraph: &str) {
    if !to.is_empty() {
        to.push('\n');
    }
    to.push_str(paragraph);
}

/// Text on one line, with every run of spaces made one.
pub fn line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split(|character: char| character.is_whitespace() || character.is_control()) {
        if !word.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
        }
    }
    out
}

/// Text with a paragraph to a line and none longer than a page allows.
fn paragraphs(text: &str) -> String {
    text.lines()
        .map(line)
        .filter(|paragraph| !paragraph.is_empty())
        .flat_map(|paragraph| cut(&paragraph, PARAGRAPH_CHARS))
        .take(60)
        .collect::<Vec<_>>()
        .join("\n")
}

fn shortened(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let short: String = text.chars().take(most).collect();
    let end = short.rfind(' ').unwrap_or(short.len());
    format!("{}…", &short[..end])
}

/// Text in pieces of at most `most` characters, each ending with a sentence
/// where there is one to end with and with a word where there is not.
pub fn cut(text: &str, most: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut rest = text.trim();
    while rest.chars().count() > most {
        let limit = rest
            .char_indices()
            .nth(most)
            .map_or(rest.len(), |(at, _)| at);
        let head = &rest[..limit];
        let sentence = [". ", "! ", "? ", "; "]
            .iter()
            .filter_map(|end| head.rfind(end).map(|at| at + 1))
            .max()
            .filter(|at| *at > limit / 3);
        let at = sentence
            .or_else(|| head.rfind(' '))
            .filter(|at| *at > 0)
            .unwrap_or(limit);
        pieces.push(rest[..at].trim().to_owned());
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        pieces.push(rest.to_owned());
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn soup() -> Recipe {
        let plain = |text: &str| Ingredient {
            text: text.to_owned(),
            ..Ingredient::default()
        };
        Recipe {
            title: "Leek soup".to_owned(),
            source: "A notebook".to_owned(),
            url: "https://example.org/soup".to_owned(),
            categories: vec!["Soups".to_owned(), "Quick".to_owned()],
            serves: Some(4),
            makes: String::new(),
            times: vec![("Cooking".to_owned(), "25 min".to_owned())],
            about: "Plain and quick.\nGood cold too.".to_owned(),
            notes: "Keeps for three days.".to_owned(),
            ingredients: vec![
                plain("3 leeks"),
                Ingredient {
                    text: "To serve".to_owned(),
                    heading: true,
                    fixed: false,
                },
                Ingredient {
                    text: "1 bay leaf".to_owned(),
                    heading: false,
                    fixed: true,
                },
            ],
            steps: vec![
                Step {
                    text: "Slice the leeks.".to_owned(),
                    section: "Soup".to_owned(),
                    uses: vec![plain("3 leeks")],
                    minutes: None,
                },
                Step {
                    text: "Simmer for 20 minutes.".to_owned(),
                    section: String::new(),
                    uses: Vec::new(),
                    minutes: Some(20),
                },
            ],
        }
    }

    #[test]
    fn a_box_reads_back_as_it_was_written() {
        let mut other = soup();
        other.title = "Another".to_owned();
        let recipes = vec![other, soup()];
        assert_eq!(decode(&encode(&recipes)), Some(recipes));
    }

    #[test]
    fn a_box_from_another_version_keeps_every_line_it_knows() {
        let text =
            "recipebox 4\nz before any recipe\nT Soup\nrating 5\ni 1 leek\nq\nn many\np Cook.\n\n";
        let recipes = decode(text.as_bytes()).expect("a box");
        assert_eq!(recipes.len(), 1);
        assert_eq!(recipes[0].ingredients[0].text, "1 leek");
        assert_eq!(recipes[0].steps[0].text, "Cook.");
        assert_eq!(recipes[0].serves, None);
        assert_eq!(decode(b""), None);
        assert_eq!(decode(b"something else\nT Soup"), None);
        assert_eq!(decode(&[0xff, 0xff]), None);
    }

    #[test]
    fn the_recipes_that_come_with_the_app_are_whole() {
        let recipes = decode(include_bytes!("../data/recipes.txt")).expect("a box");
        assert_eq!(recipes.len(), 3);
        for recipe in recipes {
            assert!(recipe.is_worth_keeping(), "{}", recipe.title);
            assert!(recipe.source.contains("Fannie Merritt Farmer"));
            assert!(recipe.ingredients.len() >= 5 && recipe.steps.len() >= 3);
            // Stored as it will be drawn, so nothing is changed by tidying.
            assert_eq!(recipe.clone().tidy(), recipe);
        }
    }

    #[test]
    fn a_recipe_sent_again_replaces_itself_and_the_box_stays_in_order() {
        let mut kept = vec![soup()];
        let mut newer = soup();
        newer.title = "Leek Soup".to_owned();
        newer.serves = Some(6);
        let mut bread = soup();
        bread.title = "bread".to_owned();
        let mut elsewhere = soup();
        elsewhere.source = "Another book".to_owned();
        assert_eq!(merge(&mut kept, vec![newer, bread, elsewhere]), 0);
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[0].title, "bread");
        assert_eq!(kept[1].serves, Some(6));
        assert_eq!(kept[2].source, "Another book");
    }

    #[test]
    fn a_full_box_keeps_what_it_has_and_counts_what_it_left_out() {
        assert!(soup().size() >= encode(&[soup()]).len() - HEADER.len() - 2);
        let mut kept = vec![soup()];
        let new = (0..2200)
            .map(|number| Recipe {
                title: format!("Recipe {number}"),
                notes: "x".repeat(490),
                ..soup()
            })
            .collect();
        let left_out = merge(&mut kept, new);
        assert!(left_out > 0);
        assert_eq!(kept.len() + left_out, 2201);
        assert!(encode(&kept).len() <= MOST_BYTES);
    }

    #[test]
    fn a_long_step_is_cut_at_its_sentences_and_nothing_is_lost() {
        let sentence = "Stir the pot and scrape the bottom of it well. ";
        let recipe = Recipe {
            title: " Stew \n with\ttabs ".to_owned(),
            steps: vec![Step {
                text: sentence.repeat(30),
                minutes: Some(5),
                ..Step::default()
            }],
            ..Recipe::default()
        }
        .tidy();
        assert_eq!(recipe.title, "Stew with tabs");
        assert!(recipe.steps.len() > 1);
        assert!(recipe
            .steps
            .iter()
            .all(|step| step.text.ends_with("well.") && step.text.chars().count() <= STEP_CHARS));
        let all: Vec<&str> = recipe.steps.iter().map(|step| step.text.as_str()).collect();
        assert_eq!(all.join(" "), sentence.repeat(30).trim());
        assert_eq!(recipe.steps[0].minutes, Some(5));
        assert_eq!(recipe.steps[1].minutes, None);
        // One word longer than a page still ends somewhere.
        assert!(cut(&"é".repeat(2000), 420).len() >= 4);
    }
}

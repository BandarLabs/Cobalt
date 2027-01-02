//! Reading Paprika exports.
//!
//! One recipe is a JSON object squeezed with gzip. An export of many is a zip
//! of those. The photographs inside are not read.

use crate::recipe::{Ingredient, Recipe, Step};
use kobo_json::Value;

/// The most one recipe may unpack to, photographs included.
const MOST_UNPACKED: usize = 24 * 1024 * 1024;

pub fn is_squeezed(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b, 8])
}

pub fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// Reads one recipe as it is stored in an export.
pub fn read(bytes: &[u8]) -> Option<Recipe> {
    let text = String::from_utf8(unsqueezed(bytes)?).ok()?;
    let value = kobo_json::parse(&text).ok()?;
    drop(text);
    recipe(&value)
}

/// What is inside a gzip file.
fn unsqueezed(bytes: &[u8]) -> Option<Vec<u8>> {
    if !is_squeezed(bytes) {
        return None;
    }
    let flags = *bytes.get(3)?;
    let mut at = 10;
    // The parts a header may have, in the order they come.
    if flags & 0x04 != 0 {
        let length = u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]);
        at += 2 + usize::from(length);
    }
    for named in [0x08, 0x10] {
        if flags & named != 0 {
            at += bytes.get(at..)?.iter().position(|byte| *byte == 0)? + 1;
        }
    }
    if flags & 0x02 != 0 {
        at += 2;
    }
    miniz_oxide::inflate::decompress_to_vec_with_limit(bytes.get(at..)?, MOST_UNPACKED).ok()
}

/// Whether a JSON object has the shape of one of these recipes, for a file
/// that was unpacked before it was sent.
pub fn looks_like(value: &Value) -> bool {
    value
        .get("name")
        .is_some_and(|name| name.as_str().is_some())
        && (value.get("directions").is_some() || value.get("ingredients").is_some())
        && value.get("@type").is_none()
}

pub fn recipe(value: &Value) -> Option<Recipe> {
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let mut recipe = Recipe {
        title: text("name"),
        source: text("source"),
        url: text("source_url"),
        about: text("description"),
        notes: text("notes"),
        ..Recipe::default()
    };
    (recipe.serves, recipe.makes) = servings(&text("servings"));
    for (key, name) in [
        ("prep_time", "Preparation"),
        ("cook_time", "Cooking"),
        ("total_time", "Total"),
    ] {
        let time = text(key);
        if !time.is_empty() {
            recipe.times.push((name.to_owned(), time));
        }
    }
    if let Some(categories) = value.get("categories").and_then(Value::as_array) {
        recipe.categories = categories
            .iter()
            .filter_map(|category| category.as_str().map(str::to_owned))
            .collect();
    }
    for row in text("ingredients").lines().map(str::trim) {
        if row.is_empty() {
            continue;
        }
        // A line that names a group ends with a colon.
        let heading = row.ends_with(':') && !row.starts_with(|first: char| first.is_ascii_digit());
        recipe.ingredients.push(Ingredient {
            text: row.trim_end_matches(':').to_owned(),
            heading,
            fixed: false,
        });
    }
    recipe.steps = steps(&text("directions"));
    recipe.is_worth_keeping().then_some(recipe)
}

/// One step to a line, as Paprika itself shows them, without numbers of its
/// own at the start: the screen counts them.
pub fn steps(directions: &str) -> Vec<Step> {
    let mut section = String::new();
    let mut steps = Vec::new();
    for row in directions.lines().map(str::trim) {
        let row = without_number(row);
        if row.is_empty() {
            continue;
        }
        if row.ends_with(':') && row.chars().count() < 40 {
            row.trim_end_matches(':').clone_into(&mut section);
            continue;
        }
        steps.push(Step {
            text: row.to_owned(),
            section: section.clone(),
            ..Step::default()
        });
    }
    steps
}

/// Takes `3.`, `3)` or `Step 3:` from the start of a step.
fn without_number(row: &str) -> &str {
    let rest = row
        .get(..5)
        .filter(|start| start.eq_ignore_ascii_case("step "))
        .map_or(row, |_| row[5..].trim_start());
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return row;
    }
    rest[digits..]
        .strip_prefix(['.', ')', ':'])
        // "1.5 kg of beef" is not step one.
        .filter(|after| !after.starts_with(|next: char| next.is_ascii_digit()))
        .map_or(row, str::trim_start)
}

/// A number of people when that is what the text says, and the text itself
/// when it says something else: `Serves 4`, `4`, `24 biscuits`.
pub fn servings(text: &str) -> (Option<u32>, String) {
    let lower = text.trim().to_lowercase();
    let mut rest = lower.as_str();
    for word in ["serves", "servings", "serving", "yield", "yields", ":"] {
        rest = rest.strip_prefix(word).unwrap_or(rest).trim_start();
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let mut after = rest[digits.len()..].trim().trim_end_matches('.');
    // "4-6" and "4 to 6" are taken as the fewer, so that there is enough.
    for joint in ["-", "–", "to "] {
        if let Some(more) = after.strip_prefix(joint) {
            after = more
                .trim_start()
                .trim_start_matches(|next: char| next.is_ascii_digit())
                .trim_start();
        }
    }
    let people = matches!(
        after,
        "" | "people" | "persons" | "servings" | "serving" | "portions" | "person"
    );
    match digits.parse() {
        Ok(serves) if people && (1..=500).contains(&serves) => (Some(serves), String::new()),
        _ => (None, text.trim().to_owned()),
    }
}

/// Text squeezed the way an export holds it, for tests.
#[cfg(test)]
pub fn squeezed(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = vec![0x1f, 0x8b, 8, 0x08, 0, 0, 0, 0, 0, 3];
    out.extend_from_slice(b"recipe\0");
    // One stored block to each 65,535 bytes, which every reader of the
    // format takes.
    let mut blocks = bytes.chunks(65_535).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        let length = u16::try_from(block.len()).unwrap_or(u16::MAX);
        out.push(u8::from(blocks.peek().is_none()));
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(!length).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&[0; 8]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHILLI: &str = r#"{"uid":"1","name":"Bean chilli","source":"example.org",
"source_url":"https://example.org/chilli","servings":"Serves 6","prep_time":"15 min",
"cook_time":"1 hour","total_time":"","categories":["Dinner"],"notes":"Better the next day.",
"description":"","ingredients":"2 onions\n1 tin (400 g) beans\n\nTo serve:\nrice",
"directions":"1. Fry the onions.\n\n2. Add the beans.\nStep 3: Simmer.\n1.5 kg is too much.",
"photo_data":"AAAA"}"#;

    #[test]
    fn one_exported_recipe_is_read() {
        let recipe = read(&squeezed(CHILLI)).expect("a recipe").tidy();
        assert_eq!(recipe.title, "Bean chilli");
        assert_eq!(recipe.serves, Some(6));
        assert_eq!(recipe.times.len(), 2);
        assert_eq!(recipe.categories, ["Dinner"]);
        assert_eq!(recipe.ingredients.len(), 4);
        assert!(recipe.ingredients[2].heading);
        assert_eq!(recipe.ingredients[2].text, "To serve");
        let steps: Vec<&str> = recipe.steps.iter().map(|step| step.text.as_str()).collect();
        assert_eq!(
            steps,
            [
                "Fry the onions.",
                "Add the beans.",
                "Simmer.",
                "1.5 kg is too much."
            ]
        );
    }

    #[test]
    fn a_recipe_cut_short_or_spoiled_is_refused_and_never_panics() {
        let whole = squeezed(CHILLI);
        for end in 0..whole.len() - 8 {
            assert!(read(&whole[..end]).is_none(), "{end} bytes");
        }
        for flags in 0..=255 {
            let mut spoiled = whole.clone();
            spoiled[3] = flags;
            let _ = read(&spoiled);
        }
        assert!(read(&squeezed("[]")).is_none());
        assert!(read(&squeezed(r#"{"name":"Nothing in it"}"#)).is_none());
        assert!(read(b"not squeezed").is_none());
    }

    #[test]
    fn servings_are_a_number_only_when_they_count_people() {
        for (text, wanted) in [
            ("4", (Some(4), "")),
            ("Serves 4", (Some(4), "")),
            ("Servings: 6", (Some(6), "")),
            ("8 people", (Some(8), "")),
            ("24 biscuits", (None, "24 biscuits")),
            ("Serves 4-6", (Some(4), "")),
            ("4 to 6 people", (Some(4), "")),
            ("12-15 biscuits", (None, "12-15 biscuits")),
            ("", (None, "")),
        ] {
            let (serves, makes) = servings(text);
            assert_eq!((serves, makes.as_str()), wanted, "{text}");
        }
    }
}

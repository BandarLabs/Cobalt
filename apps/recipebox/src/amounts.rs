//! Scaling the amounts in an ingredient line, and finding the times in a
//! step.
//!
//! A line is kept as its author wrote it and only its numbers are changed.
//! Anything that cannot be scaled with confidence is left alone: "1 tin
//! (400 g)" for twice as many is two tins, not two tins of 800 g.

/// Units that are themselves an amount, so that a second one beside them is
/// the same amount said again and is scaled as well.
const MEASURES: &[&str] = &[
    "g",
    "kg",
    "gr",
    "gram",
    "grams",
    "kilo",
    "kilos",
    "mg",
    "ml",
    "cl",
    "dl",
    "l",
    "litre",
    "litres",
    "liter",
    "liters",
    "oz",
    "ounce",
    "ounces",
    "lb",
    "lbs",
    "pound",
    "pounds",
    "cup",
    "cups",
    "tbsp",
    "tbs",
    "tablespoon",
    "tablespoons",
    "tsp",
    "teaspoon",
    "teaspoons",
    "pint",
    "pints",
    "pt",
    "quart",
    "quarts",
    "qt",
    "fl",
    "gill",
    "gills",
    "inch",
    "inches",
    "cm",
    "mm",
    "stick",
    "sticks",
    "c",
];
/// Units people weigh and pour by number. They read as decimals.
const METRIC: &[&str] = &[
    "g", "kg", "gr", "gram", "grams", "kilo", "kilos", "mg", "ml", "cl", "dl", "l", "litre",
    "litres", "liter", "liters", "cm", "mm",
];
/// One of a thing, and more than one.
const PLURALS: &[(&str, &str)] = &[
    ("cup", "cups"),
    ("tablespoon", "tablespoons"),
    ("teaspoon", "teaspoons"),
    ("pint", "pints"),
    ("quart", "quarts"),
    ("ounce", "ounces"),
    ("pound", "pounds"),
    ("clove", "cloves"),
    ("slice", "slices"),
    ("sprig", "sprigs"),
    ("stick", "sticks"),
    ("stalk", "stalks"),
    ("sheet", "sheets"),
    ("piece", "pieces"),
    ("pinch", "pinches"),
    ("bunch", "bunches"),
    ("handful", "handfuls"),
    ("can", "cans"),
    ("tin", "tins"),
    ("jar", "jars"),
    ("packet", "packets"),
    ("egg", "eggs"),
];
/// Words that may stand before an amount without being part of it.
const LEADING: &[&str] = &[
    "about",
    "approx",
    "approx.",
    "approximately",
    "scant",
    "heaped",
];

/// A multiple of the recipe as written, kept as a fraction so that six
/// servings scaled to four and back again are still six.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scale {
    pub times: u32,
    pub over: u32,
}

impl Default for Scale {
    fn default() -> Self {
        Self { times: 1, over: 1 }
    }
}

impl Scale {
    pub fn new(times: u32, over: u32) -> Self {
        if times == 0 || over == 0 {
            Self::default()
        } else {
            Self { times, over }
        }
    }

    pub fn is_one(self) -> bool {
        self.times == self.over
    }

    fn of(self, amount: f64) -> f64 {
        amount * f64::from(self.times) / f64::from(self.over)
    }
}

/// How an amount was written, and so how the new one should be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Style {
    Fractions,
    Decimals,
}

struct Amount {
    value: f64,
    style: Style,
    /// Bytes taken from the start of the text.
    length: usize,
}

/// An ingredient line for `scale` times the recipe.
pub fn scaled(line: &str, scale: Scale) -> String {
    if scale.is_one() {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut rest = line.trim_start();
    if let Some((word, after)) = rest.split_once(' ') {
        if LEADING.contains(&word.to_ascii_lowercase().as_str()) {
            out.push_str(word);
            out.push(' ');
            rest = after.trim_start();
        }
    }
    let Some(first) = amount(rest) else {
        return line.to_owned();
    };
    rest = &rest[first.length..];
    // "2-inch cube of pork" is a size, and twice as much is not a larger one.
    if rest
        .strip_prefix(['-', '–'])
        .is_some_and(|after| after.starts_with(char::is_alphabetic))
    {
        return line.to_owned();
    }
    let mut last = first.value;
    let (joint, second) =
        range(rest).map_or((None, None), |(joint, second)| (Some(joint), Some(second)));
    if let (Some(joint), Some(second)) = (joint, &second) {
        last = second.value;
        rest = &rest[joint.len() + second.length..];
    }
    let (space, unit) = unit(rest);
    let metric = METRIC.contains(&unit.to_ascii_lowercase().as_str());
    let style = if metric {
        Style::Decimals
    } else if first.style == Style::Decimals {
        first.style
    } else {
        Style::Fractions
    };
    out.push_str(&written(scale.of(first.value), style, metric));
    if let (Some(joint), Some(second)) = (joint, &second) {
        out.push_str(joint);
        out.push_str(&written(scale.of(second.value), style, metric));
    }
    out.push_str(space);
    out.push_str(&agreeing(unit, scale.of(last)));
    rest = &rest[space.len() + unit.len()..];
    if MEASURES.contains(&unit.to_ascii_lowercase().as_str()) {
        out.push_str(&restated(rest, scale));
    } else {
        out.push_str(rest);
    }
    out
}

/// The rest of a line whose first amount was a measure. "(8 oz)" or "/ 8 oz"
/// straight after it is the same amount in another unit.
fn restated(rest: &str, scale: Scale) -> String {
    let start = rest.len() - rest.trim_start_matches([' ', '(', '/']).len();
    let (lead, after) = rest.split_at(start);
    if !lead.contains(['(', '/']) {
        return rest.to_owned();
    }
    let Some(amount) = amount(after) else {
        return rest.to_owned();
    };
    let tail = &after[amount.length..];
    let (space, unit) = unit(tail);
    let lower = unit.to_ascii_lowercase();
    if !MEASURES.contains(&lower.as_str()) {
        return rest.to_owned();
    }
    let metric = METRIC.contains(&lower.as_str());
    let value = scale.of(amount.value);
    let style = if metric {
        Style::Decimals
    } else {
        amount.style
    };
    format!(
        "{lead}{}{space}{}{}",
        written(value, style, metric),
        agreeing(unit, value),
        &tail[space.len() + unit.len()..]
    )
}

/// The space before a unit and the unit, either of which may be empty.
fn unit(rest: &str) -> (&str, &str) {
    let word = rest.trim_start_matches(' ');
    let space = &rest[..rest.len() - word.len()];
    let end = word
        .find(|character: char| !character.is_alphabetic())
        .unwrap_or(word.len());
    (space, &word[..end])
}

fn agreeing(unit: &str, amount: f64) -> String {
    let plural = amount > 1.0 + 1e-6;
    let found = PLURALS
        .iter()
        .find(|(one, many)| *one == unit || *many == unit);
    match found {
        Some((_, many)) if plural => (*many).to_owned(),
        Some((one, _)) => (*one).to_owned(),
        None => unit.to_owned(),
    }
}

/// `-`, `–` or `to` between two amounts, and the second of them.
fn range(rest: &str) -> Option<(&str, Amount)> {
    let trimmed = rest.trim_start_matches(' ');
    let after = ["-", "–", "to "]
        .iter()
        .find_map(|joint| trimmed.strip_prefix(joint))?
        .trim_start_matches(' ');
    let joint = &rest[..rest.len() - after.len()];
    let second = amount(after)?;
    Some((joint, second))
}

/// The amount a text starts with: `2`, `2.5`, `1/2`, `1 1/2`, `½` or `1½`.
fn amount(text: &str) -> Option<Amount> {
    let (whole, length) = digits(text);
    let after = &text[length..];
    if let Some(whole) = whole {
        // A fraction written with a stroke, on its own.
        if let Some((value, taken)) = stroke(text) {
            return Some(Amount {
                value,
                style: Style::Fractions,
                length: taken,
            });
        }
        // Decimals, with a point or a comma.
        if let Some(tail) = after.strip_prefix(['.', ',']) {
            let (_, taken) = digits(tail);
            if taken > 0 && taken <= 3 {
                let written = format!("{}.{}", &text[..length], &tail[..taken]);
                // "1,000 g" is a thousand and not one.
                let value = if after.starts_with(',') && taken == 3 {
                    f64::from(whole) * 1000.0 + tail[..taken].parse::<f64>().ok()?
                } else {
                    written.parse().ok()?
                };
                return Some(Amount {
                    value,
                    style: Style::Decimals,
                    length: length + 1 + taken,
                });
            }
        }
        // A whole number and a fraction.
        let spaced = after.trim_start_matches(' ');
        let gap = after.len() - spaced.len();
        if let Some((part, taken)) = glyph(spaced).or_else(|| stroke(spaced)) {
            if part < 1.0 {
                return Some(Amount {
                    value: f64::from(whole) + part,
                    style: Style::Fractions,
                    length: length + gap + taken,
                });
            }
        }
        return Some(Amount {
            value: f64::from(whole),
            style: Style::Fractions,
            length,
        });
    }
    glyph(text).map(|(value, length)| Amount {
        value,
        style: Style::Fractions,
        length,
    })
}

fn digits(text: &str) -> (Option<u32>, usize) {
    let length = text.bytes().take_while(u8::is_ascii_digit).count();
    if length > 6 {
        return (None, 0);
    }
    (text[..length].parse().ok(), length)
}

/// `1/2` at the start of a text.
fn stroke(text: &str) -> Option<(f64, usize)> {
    let (top, length) = digits(text);
    let after = text[length..].strip_prefix(['/', '\u{2044}'])?;
    let mark = text.len() - length - after.len();
    let (bottom, taken) = digits(after);
    let (top, bottom) = (top?, bottom?);
    // "200/7 oz" is two measures of one thing and not a fraction.
    if bottom == 0 || bottom > 16 || top >= bottom * 4 {
        return None;
    }
    Some((f64::from(top) / f64::from(bottom), length + mark + taken))
}

const FRACTIONS: &[(char, f64)] = &[
    ('⅛', 0.125),
    ('¼', 0.25),
    ('⅓', 1.0 / 3.0),
    ('⅜', 0.375),
    ('½', 0.5),
    ('⅝', 0.625),
    ('⅔', 2.0 / 3.0),
    ('¾', 0.75),
    ('⅞', 0.875),
];

fn glyph(text: &str) -> Option<(f64, usize)> {
    let first = text.chars().next()?;
    FRACTIONS
        .iter()
        .find(|(fraction, _)| *fraction == first)
        .map(|(_, value)| (*value, first.len_utf8()))
}

/// An amount as somebody would measure it out.
fn written(value: f64, style: Style, metric: bool) -> String {
    if metric && value >= 10.0 {
        return trimmed(value, 0);
    }
    if style == Style::Decimals {
        return trimmed(value, if value < 1.0 { 2 } else { 1 });
    }
    let whole = value.floor();
    let part = value - whole;
    if part < 0.06 && whole >= 1.0 {
        return trimmed(whole, 0);
    }
    if part > 0.94 {
        return trimmed(whole + 1.0, 0);
    }
    let nearest = FRACTIONS
        .iter()
        .min_by(|left, right| (left.1 - part).abs().total_cmp(&(right.1 - part).abs()));
    match nearest {
        Some((fraction, near)) if (near - part).abs() < 0.045 => {
            if whole >= 1.0 {
                format!("{}{fraction}", trimmed(whole, 0))
            } else {
                fraction.to_string()
            }
        }
        _ => trimmed(value, if value < 1.0 { 2 } else { 1 }),
    }
}

/// A number without the zeros that say nothing.
fn trimmed(value: f64, places: usize) -> String {
    // Rounded first: written with no places, 62.5 would come out as 62.
    let value = if places == 0 { value.round() } else { value };
    let text = format!("{value:.places$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// The first length of time a step names, in minutes, for a timer.
///
/// Of a range it is the shorter: looking early costs a minute, and looking
/// late costs the dish.
pub fn minutes(step: &str) -> Option<u32> {
    let words: Vec<String> = step
        .split_whitespace()
        .flat_map(|word| word.split(['-', '–']))
        .map(|word| {
            word.trim_matches(|character: char| {
                !character.is_alphanumeric() && !FRACTIONS.iter().any(|(own, _)| *own == character)
            })
            .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect();
    let at = words
        .iter()
        .position(|word| is_hours(word) || is_minutes(word))?;
    let mut total = length(&words, at)? * if is_hours(&words[at]) { 60.0 } else { 1.0 };
    // "1 hour 20 minutes", "one hour and a quarter" being beyond it.
    if is_hours(&words[at]) {
        let next = if words.get(at + 1).is_some_and(|word| word == "and") {
            at + 2
        } else {
            at + 1
        };
        if let Some(offset) = (next + 1..next + 3)
            .find(|after| words.get(*after).is_some_and(|word| is_minutes(word)))
        {
            if words[next..offset]
                .iter()
                .all(|word| number(word).is_some())
            {
                total += length(&words, offset).unwrap_or(0.0);
            }
        }
    }
    let total = total.round();
    if !(1.0..=24.0 * 60.0).contains(&total) {
        return None;
    }
    // Between one and a day's worth of minutes, checked above.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let minutes = total as u32;
    Some(minutes)
}

fn is_hours(word: &str) -> bool {
    matches!(word, "hour" | "hours" | "hr" | "hrs")
}

fn is_minutes(word: &str) -> bool {
    matches!(word, "minute" | "minutes" | "min" | "mins")
}

/// The number of hours or minutes before the word at `at`.
fn length(words: &[String], at: usize) -> Option<f64> {
    let last = at.checked_sub(1)?;
    // "half an hour"
    if matches!(words[last].as_str(), "an" | "a") {
        let half = last
            .checked_sub(1)
            .is_some_and(|before| words[before] == "half");
        return Some(if half { 0.5 } else { 1.0 });
    }
    // "one and a half hours", "one and one-half hours", "one-half hour"
    if words[last] == "half" {
        let one = last.checked_sub(1)?;
        if !matches!(words[one].as_str(), "a" | "one") {
            return None;
        }
        let more = one
            .checked_sub(2)
            .filter(|_| words[one - 1] == "and")
            .and_then(|at| number(&words[at]));
        return Some(more.unwrap_or(0.0) + 0.5);
    }
    let whole = |at: usize| -> Option<(f64, usize)> {
        let value = number(&words[at])?;
        // "twenty five", split from its hyphen above, and "1 1/2".
        if let Some(before) = at.checked_sub(1) {
            let joined = number(&words[before]).filter(|tens| {
                (value < 10.0 && *tens >= 20.0 && *tens % 10.0 == 0.0 && spelled(&words[at]))
                    || (value < 1.0 && *tens >= 1.0)
            });
            if let Some(tens) = joined {
                return Some((tens + value, before));
            }
        }
        Some((value, at))
    };
    let (value, start) = whole(last)?;
    // Back over "to" or "or", or nothing where a hyphen was, to the shorter.
    let before = start.checked_sub(1).map(|before| {
        if matches!(words[before].as_str(), "to" | "or") {
            before.checked_sub(1)
        } else {
            Some(before)
        }
    });
    if let Some(Some(before)) = before {
        if let Some((shorter, _)) = whole(before) {
            if shorter < value {
                return Some(shorter);
            }
        }
    }
    Some(value)
}

fn spelled(word: &str) -> bool {
    word.chars().all(char::is_alphabetic)
}

fn number(word: &str) -> Option<f64> {
    const SPELLED: &[(&str, f64)] = &[
        ("one", 1.0),
        ("two", 2.0),
        ("three", 3.0),
        ("four", 4.0),
        ("five", 5.0),
        ("six", 6.0),
        ("seven", 7.0),
        ("eight", 8.0),
        ("nine", 9.0),
        ("ten", 10.0),
        ("twelve", 12.0),
        ("fifteen", 15.0),
        ("eighteen", 18.0),
        ("twenty", 20.0),
        ("thirty", 30.0),
        ("forty", 40.0),
        ("fifty", 50.0),
        ("sixty", 60.0),
        ("ninety", 90.0),
    ];
    if let Some((_, value)) = SPELLED.iter().find(|(name, _)| *name == word) {
        return Some(*value);
    }
    amount(word)
        .filter(|amount| amount.length == word.len())
        .map(|amount| amount.value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn twice(line: &str) -> String {
        scaled(line, Scale::new(2, 1))
    }

    fn half(line: &str) -> String {
        scaled(line, Scale::new(1, 2))
    }

    #[test]
    fn amounts_scale_however_they_are_written() {
        for (line, wanted) in [
            ("2 eggs", "4 eggs"),
            ("1 egg", "2 eggs"),
            ("½ onion", "1 onion"),
            ("1½ teaspoons salt", "3 teaspoons salt"),
            ("1 1/2 cups milk", "3 cups milk"),
            ("3/4 cup sugar", "1½ cups sugar"),
            ("200 g flour", "400 g flour"),
            ("200g flour", "400g flour"),
            ("0.5 l stock", "1 l stock"),
            ("1,5 dl cream", "3 dl cream"),
            ("1,000 g beef", "2000 g beef"),
            ("2-3 cloves garlic", "4-6 cloves garlic"),
            ("2 to 3 carrots", "4 to 6 carrots"),
            ("about 2 tbsp oil", "about 4 tbsp oil"),
            ("1 pinch of salt", "2 pinches of salt"),
        ] {
            assert_eq!(twice(line), wanted);
        }
        for (line, wanted) in [
            ("2 cups flour", "1 cup flour"),
            ("1 cup flour", "½ cup flour"),
            ("¾ cup sugar", "⅜ cup sugar"),
            ("3 eggs", "1½ eggs"),
            ("5 g yeast", "2.5 g yeast"),
            ("125 g butter", "63 g butter"),
        ] {
            assert_eq!(half(line), wanted);
        }
        assert_eq!(scaled("1 cup rice", Scale::new(4, 3)), "1⅓ cups rice");
    }

    #[test]
    fn the_same_amount_in_a_second_unit_scales_and_the_size_of_a_tin_does_not() {
        assert_eq!(twice("1 cup (240 ml) milk"), "2 cups (480 ml) milk");
        assert_eq!(twice("250 g / 9 oz flour"), "500 g / 18 oz flour");
        assert_eq!(twice("1 tin (400 g) tomatoes"), "2 tins (400 g) tomatoes");
        assert_eq!(twice("1 (14 oz) can beans"), "2 (14 oz) can beans");
        assert_eq!(twice("1 cup flour (sifted)"), "2 cups flour (sifted)");
    }

    #[test]
    fn a_line_without_an_amount_is_left_as_it_was_written() {
        for line in [
            "Few grains pepper",
            "2–inch cube fat salt pork",
            "Salt",
            "Grated rind ½ lemon",
            "",
            "–",
            "/",
            "½",
        ] {
            assert_eq!(scaled(line, Scale::default()), line);
        }
        assert_eq!(twice("Few grains pepper"), "Few grains pepper");
        assert_eq!(twice("2–inch cube pork"), "2–inch cube pork");
        assert_eq!(
            twice("12345678901234567890 grains"),
            "12345678901234567890 grains"
        );
    }

    #[test]
    fn scaling_never_panics_on_odd_text() {
        for line in [
            "1/", "1/0 cup", "1.", "2-", "2 to", "é2", "1½½", "１ cup", "3 (", "4 g (",
        ] {
            let _ = twice(line);
        }
    }

    #[test]
    fn a_step_gives_the_time_it_names() {
        for (step, wanted) in [
            ("Bake for 20 minutes.", Some(20)),
            ("Simmer 10-12 min, stirring.", Some(10)),
            ("Simmer three or four hours, or until soft;", Some(180)),
            ("and bake twenty-five minutes in a moderate oven.", Some(25)),
            ("Bake fifteen minutes in buttered tins", Some(15)),
            ("Rest for half an hour.", Some(30)),
            ("Cook 1 hour 20 minutes.", Some(80)),
            ("Cook for 1½ hours.", Some(90)),
            ("Cook for one and a half hours.", Some(90)),
            ("cook one and one-half hours", Some(90)),
            ("Leave one-half hour.", Some(30)),
            ("Leave for an hour and serve.", Some(60)),
            ("Slice the onion.", None),
            ("Come back in a few minutes.", None),
            ("Cook 0 minutes", None),
        ] {
            assert_eq!(minutes(step), wanted, "{step}");
        }
    }
}

//! The waits a recipe step names, for the timers beside it.
//!
//! A step is a sentence somebody typed, so a wait is only taken where the
//! words leave no doubt: a number, then a unit of time. "Stir every 5
//! minutes" and "make 2 hours ahead" are times too, and nothing anybody
//! waits for, so they are passed over. A timer that is not offered costs a
//! cook a tap on the oven's own; one that is wrong costs dinner.

/// The most waits one step is given a timer for.
pub const MOST: usize = 3;

/// Longer than this is a marinade or a ferment, which nobody times.
const LONGEST: f64 = 24.0 * 3600.0;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Word(String),
    /// A dash between two numbers or a number and its unit.
    Dash,
    /// The end of a clause.
    Stop,
}

/// Every wait `step` names, in seconds, in the order it names them. A range
/// gives its start, when there is something to look at.
#[must_use]
pub fn waits(step: &str) -> Vec<u32> {
    let tokens = tokens(step);
    let mut found = Vec::new();
    let mut at = 0;
    while at < tokens.len() && found.len() < MOST {
        let Some((mut seconds, unit, mut end)) = amount(&tokens, at) else {
            at += 1;
            continue;
        };
        // "1 hour 30 minutes" and "1 hour and 30 minutes" are one wait.
        let next = match tokens.get(end) {
            Some(Token::Word(word)) if word == "and" || word == "&" => end + 1,
            _ => end,
        };
        match amount(&tokens, next) {
            Some((more, smaller, after)) if smaller < unit && more < unit => {
                seconds += more;
                end = after;
            }
            _ => {}
        }
        // "1 hour to 1 1/2 hours" is one range with its unit said twice.
        if joined(&tokens, end) {
            if let Some((_, _, after)) = amount(&tokens, end + 1) {
                end = after;
            }
        }
        if (1.0..=LONGEST).contains(&seconds) && waited_for(&tokens, at, end) {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            found.push(seconds.round() as u32);
        }
        at = end;
    }
    found
}

/// Whether the word at `at` joins the two ends of a range.
fn joined(tokens: &[Token], at: usize) -> bool {
    match tokens.get(at) {
        Some(Token::Dash) => true,
        Some(Token::Word(word)) => matches!(word.as_str(), "to" | "or" | "bis" | "à" | "a"),
        _ => false,
    }
}

/// A number and its unit starting at `at`: the seconds, the unit's own
/// length, and where what follows begins.
fn amount(tokens: &[Token], at: usize) -> Option<(f64, f64, usize)> {
    let (first, mut next) = number(tokens, at)?;
    // The far end of a range, which only says when to stop looking.
    if joined(tokens, next) {
        if let Some((_, after)) = number(tokens, next + 1) {
            next = after;
        } else if tokens.get(next) == Some(&Token::Dash) {
            next += 1;
        } else {
            return None;
        }
    }
    if matches!(tokens.get(next), Some(Token::Word(word)) if matches!(word.as_str(), "more" | "further" | "additional" | "extra"))
    {
        next += 1;
    }
    // "1/2 an hour" and "3/4 of an hour".
    if first < 1.0 {
        for part in ["of", "an"] {
            if matches!(tokens.get(next), Some(Token::Word(word)) if word == part) {
                next += 1;
            }
        }
    }
    let Some(Token::Word(word)) = tokens.get(next) else {
        return None;
    };
    let unit = unit(word)?;
    Some((first * unit, unit, next + 1))
}

/// A number at `at`, in figures or in words, with a fraction after it if one
/// follows, and "half an" for half of the unit it stands before.
fn number(tokens: &[Token], at: usize) -> Option<(f64, usize)> {
    match tokens.get(at)? {
        Token::Number(whole) => match tokens.get(at + 1) {
            Some(Token::Number(part)) if *part < 1.0 && whole.fract() == 0.0 => {
                Some((whole + part, at + 2))
            }
            _ => Some((*whole, at + 1)),
        },
        Token::Word(word) if word == "half" => match tokens.get(at + 1) {
            Some(Token::Word(word)) if word == "an" || word == "a" => Some((0.5, at + 2)),
            _ => None,
        },
        Token::Word(word) => {
            const WORDS: [&str; 12] = [
                "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
                "eleven", "twelve",
            ];
            let value = match word.as_str() {
                "a" | "an" => 1.0,
                "fifteen" => 15.0,
                "twenty" => 20.0,
                "thirty" => 30.0,
                "forty" => 40.0,
                word => {
                    let place = WORDS.iter().position(|known| *known == word)?;
                    #[allow(clippy::cast_precision_loss)]
                    let value = (place + 1) as f64;
                    value
                }
            };
            Some((value, at + 1))
        }
        Token::Dash | Token::Stop => None,
    }
}

/// How many seconds a unit of time is, in the languages Mealie's recipes
/// are most often kept in. The whole word, so "mint" and "mince" are food.
fn unit(word: &str) -> Option<f64> {
    match word {
        "s" | "sec" | "secs" | "second" | "seconds" | "sekunden" | "secondes" | "segundos"
        | "secondi" => Some(1.0),
        "m" | "min" | "mins" | "minute" | "minutes" | "minuten" | "minuto" | "minutos"
        | "minuti" | "minuut" => Some(60.0),
        "h" | "hr" | "hrs" | "hour" | "hours" | "stunde" | "stunden" | "heure" | "heures"
        | "hora" | "horas" | "ora" | "ore" | "uur" => Some(3600.0),
        _ => None,
    }
}

/// Whether the time between `start` and `end` is one a cook waits out, by
/// the words either side of it.
fn waited_for(tokens: &[Token], start: usize, end: usize) -> bool {
    let word = |at: Option<usize>| match at.and_then(|at| tokens.get(at)) {
        Some(Token::Word(word)) => word.as_str(),
        _ => "",
    };
    let before = word(start.checked_sub(1));
    let after = word(Some(end));
    // "Should brown in 20 seconds" is a test of the oil and "up to 24 hours"
    // a limit.
    let within = matches!(
        before,
        "every" | "last" | "final" | "first" | "within" | "in" | "than"
    ) || (before == "to" && word(start.checked_sub(2)) == "up");
    // "Take it out 30 minutes before serving", but not "rest for 10 minutes
    // before serving", which is a wait with a reason.
    let ahead = matches!(after, "ahead" | "beforehand" | "earlier" | "ago")
        || (after == "in" && word(Some(end + 1)) == "advance")
        || (after == "before" && !matches!(before, "for" | "least" | "about"));
    // "A minute" and "an hour" are only a length after a word that says so.
    let vague = matches!(tokens.get(start), Some(Token::Word(word)) if word == "a" || word == "an")
        && !matches!(
            before,
            "for" | "about" | "another" | "after" | "around" | "roughly" | "least"
        );
    !(within || ahead || vague)
}

fn tokens(step: &str) -> Vec<Token> {
    let letters: Vec<char> = step.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        let letter = letters[at];
        if letter.is_ascii_digit() {
            let start = at;
            let decimal = |at: usize| {
                matches!(letters.get(at), Some('.' | ','))
                    && letters.get(at + 1).is_some_and(char::is_ascii_digit)
            };
            while at < letters.len() && (letters[at].is_ascii_digit() || decimal(at)) {
                at += 1;
            }
            let text: String = letters[start..at]
                .iter()
                .collect::<String>()
                .replace(',', ".");
            let mut value: f64 = text.parse().unwrap_or(f64::MAX);
            // "1/2", and not the date or the ratio "1/2/3".
            if matches!(letters.get(at), Some('/' | '⁄'))
                && letters.get(at + 1).is_some_and(char::is_ascii_digit)
            {
                let below = at + 1;
                at = below;
                while letters.get(at).is_some_and(char::is_ascii_digit) {
                    at += 1;
                }
                let under: f64 = letters[below..at]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .unwrap_or(1.0);
                value /= under.max(1.0);
            }
            tokens.push(Token::Number(value));
            continue;
        }
        if let Some(part) = fraction(letter) {
            tokens.push(Token::Number(part));
        } else if letter.is_alphabetic() {
            let start = at;
            while letters.get(at).is_some_and(|letter| letter.is_alphabetic()) {
                at += 1;
            }
            tokens.push(Token::Word(
                letters[start..at].iter().collect::<String>().to_lowercase(),
            ));
            continue;
        } else if matches!(letter, '-' | '–' | '—' | '‑' | '~') {
            tokens.push(Token::Dash);
        } else if letter == '.'
            && matches!(tokens.last(), Some(Token::Word(word)) if unit(word).is_some())
        {
            // "20 min. more" is an abbreviation, not the end of a sentence.
        } else if !letter.is_whitespace() {
            tokens.push(Token::Stop);
        }
        at += 1;
    }
    tokens
}

fn fraction(letter: char) -> Option<f64> {
    match letter {
        '½' => Some(0.5),
        '⅓' => Some(1.0 / 3.0),
        '⅔' => Some(2.0 / 3.0),
        '¼' => Some(0.25),
        '¾' => Some(0.75),
        _ => None,
    }
}

/// A length of time as the timer's line says it: "20 min", "1 h 30 min",
/// "45 sec".
#[must_use]
pub fn said(seconds: u32) -> String {
    // A length somebody wrote in seconds keeps them; one counting down is
    // only given to this in whole minutes until the last.
    if seconds < 60 {
        return format!("{seconds} sec");
    }
    if seconds < 600 && seconds % 60 != 0 {
        return format!("{} min {} sec", seconds / 60, seconds % 60);
    }
    let minutes = seconds.div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u32 = 60;
    const HOUR: u32 = 3600;

    #[test]
    fn a_wait_is_found_however_a_recipe_writes_it() {
        for (step, wait) in [
            ("Simmer for 20 minutes.", 20 * MIN),
            ("rest 5 min", 5 * MIN),
            ("Cook 20min. Serve.", 20 * MIN),
            ("Bake for 1 hour 30 minutes.", 90 * MIN),
            ("Bake for 1 hour and 15 mins", 75 * MIN),
            ("Roast 1h30min", 90 * MIN),
            ("Braise for 1 1/2 hours", 90 * MIN),
            ("Braise for 1½ hours", 90 * MIN),
            ("Prove for 1.5 hours", 90 * MIN),
            ("Chill for half an hour", 30 * MIN),
            ("Chill for an hour", HOUR),
            ("Chill for at least an hour", HOUR),
            ("Refrigerate for 1/2 an hour", 30 * MIN),
            ("Rest for about 10 minutes before slicing.", 10 * MIN),
            ("Chill for at least 15 min before serving", 15 * MIN),
            ("Leave for ten minutes", 10 * MIN),
            ("Cook for 5 more minutes", 5 * MIN),
            ("Blanch for 30 seconds", 30),
            ("Fry for 1 min 30 secs on each side", 90),
            ("Give it a 10-minute rest", 10 * MIN),
            ("20 Minuten kochen", 20 * MIN),
        ] {
            assert_eq!(waits(step), [wait], "{step}");
        }
    }

    #[test]
    fn a_range_gives_its_start() {
        for (step, wait) in [
            ("Bake 30-35 minutes until golden.", 30 * MIN),
            ("Cook 8–10 minutes", 8 * MIN),
            ("Cook 8 to 10 minutes", 8 * MIN),
            ("Stew for 1 to 1 1/2 hours", HOUR),
            ("Stew for 2-2½ hours", 2 * HOUR),
            ("Stew for 2 1⁄2 – 3 hours", 150 * MIN),
            ("Stew for 1 hour to 1 1/2 hours", HOUR),
            ("Fry for 30 seconds - 1 minute", 30),
            ("Chill at least 1 hour and up to 2 hours", HOUR),
        ] {
            assert_eq!(waits(step), [wait], "{step}");
        }
    }

    #[test]
    fn every_wait_in_a_step_is_found_in_order() {
        assert_eq!(
            waits("Soften the garlic for 2 minutes, add tomatoes, cook 8-10 minutes until saucy."),
            [2 * MIN, 8 * MIN]
        );
        assert_eq!(
            waits("Bake at 200C for 20 minutes, then at 180C for 1 hour."),
            [20 * MIN, HOUR]
        );
    }

    #[test]
    fn a_time_nobody_waits_out_is_passed_over() {
        for step in [
            "Warm the oil.",
            "Add 2 tins of tomatoes.",
            "Add 4 mint leaves.",
            "Fry 2 cloves minced garlic.",
            "Stir every 5 minutes.",
            "Add the peas for the last 3 minutes.",
            "Can be made 2 hours ahead.",
            "Take it out 30 minutes before serving.",
            "Make the dough 3 hours in advance.",
            "Pickle for 72 hours.",
            "Marinate for up to 24 hours.",
            "A cube of bread should brown in 20 secs.",
            "Wait a minute.",
            "Chill overnight.",
        ] {
            assert_eq!(waits(step), [0; 0], "{step}");
        }
    }

    #[test]
    fn a_length_is_said_in_hours_and_minutes() {
        assert_eq!(said(45), "45 sec");
        assert_eq!(said(20 * MIN), "20 min");
        assert_eq!(said(90), "1 min 30 sec");
        assert_eq!(said(HOUR), "1 h");
        assert_eq!(said(90 * MIN), "1 h 30 min");
    }
}

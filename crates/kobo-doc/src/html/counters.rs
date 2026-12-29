//! Counters live through sibling elements, and leave scope with the parent.
use super::{attribute, declarations};

#[derive(Default)]
pub(super) struct Counters(Vec<(String, i32, usize)>);

impl Counters {
    pub(super) fn leave(&mut self, depth: usize) {
        self.0.retain(|(_, _, d)| *d <= depth);
    }

    pub(super) fn apply(&mut self, css: &str, depth: usize) {
        if !css.contains("counter-") && !css.contains("-cobalt-increment") {
            return;
        }
        for property in [
            "counter-reset",
            "counter-set",
            "counter-increment",
            "-cobalt-increment",
        ] {
            let Some((_, value)) = declarations(Some(css))
                .filter(|(k, _)| *k == property)
                .last()
            else {
                continue;
            };
            let mut words = value.split_whitespace().peekable();
            while let Some(name) = words.next() {
                if name == "none" || name.len() > 64 {
                    break;
                }
                let delta = words.peek().and_then(|n| n.parse::<i32>().ok());
                if delta.is_some() {
                    words.next();
                }
                let increment = property.ends_with("increment");
                let amount = delta.unwrap_or(i32::from(increment));
                let reset = property == "counter-reset";
                if let Some((_, number, _)) = self
                    .0
                    .iter_mut()
                    .rev()
                    .find(|(key, _, level)| key == name && (!reset || *level == depth))
                {
                    *number = if increment {
                        number.saturating_add(amount)
                    } else {
                        amount
                    };
                } else if self.0.len() < 64 {
                    self.0.push((name.to_owned(), amount, depth));
                }
            }
        }
    }

    pub(super) fn content(&self, css: &str, side: &str, tag: &str) -> Option<String> {
        let (_, mut rest) = declarations(Some(css)).filter(|(k, _)| *k == side).last()?;
        let mut output = String::new();
        while let Some(ch) = rest.trim_start().chars().next() {
            rest = rest.trim_start();
            if matches!(ch, '\'' | '"') {
                let (literal, after) = rest[1..].split_once(ch)?;
                if literal.contains('\\') {
                    return None;
                }
                output.push_str(literal);
                rest = after;
            } else {
                let (function, after) = rest.split_once(')')?;
                if let Some(key) = function.strip_prefix("attr(") {
                    output.push_str(attribute(tag, key.trim())?);
                } else {
                    let mut args = function.strip_prefix("counter(")?.split(',');
                    let key = args.next()?.trim();
                    let (_, n, _) = self.0.iter().rev().find(|(name, _, _)| name == key)?;
                    match args.next().map(str::trim) {
                        None | Some("decimal") => output.push_str(&n.to_string()),
                        Some("decimal-leading-zero") => output.push_str(&format!("{n:02}")),
                        _ => return None,
                    }
                }
                rest = after;
            }
            if output.len() > 256 {
                return None;
            }
        }
        Some(output)
    }
}

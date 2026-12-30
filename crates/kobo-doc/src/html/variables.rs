//! Resolve inherited custom properties at the element that declares them.
use super::{declarations, BlockScope};

pub(super) fn properties(css: &str) -> Vec<(String, String)> {
    if !css.contains("--") {
        return Vec::new();
    }
    declarations(Some(css))
        .filter(|(k, v)| k.starts_with("--") && k.len() <= 128 && v.len() <= 512)
        .take(64)
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn substitute(input: &str, local: &[(String, String)], ancestors: &[BlockScope]) -> Option<String> {
    let mut result = input.to_owned();
    // Bound both chains and expanding cycles, including nested fallbacks.
    for _ in 0..16 {
        let Some(at) = result.rfind("var(") else {
            return Some(result);
        };
        let rest = &result[at + 4..];
        let mut depth = 0;
        let end = rest.find(|c| match c {
            '(' => {
                depth += 1;
                false
            }
            ')' if depth == 0 => true,
            ')' => {
                depth -= 1;
                false
            }
            _ => false,
        })?;
        let mut args = rest[..end].splitn(2, ',');
        let key = args.next()?.trim();
        let value = local
            .iter()
            .rev()
            .chain(
                ancestors
                    .iter()
                    .rev()
                    .flat_map(|a| a.variables.iter().rev()),
            )
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .or_else(|| args.next().map(str::trim))?
            .to_owned();
        if result.len() + value.len() > 4096 {
            return None;
        }
        result.replace_range(at..at + 5 + end, &value);
    }
    None
}

pub(super) fn resolve(css: String, ancestors: &[BlockScope]) -> String {
    if !css.contains("var(") {
        return css;
    }
    let local = properties(&css);
    let mut output = String::new();
    for part in css.split(';') {
        if part.is_empty() {
            continue;
        }
        if let Some(value) = substitute(part, &local, ancestors) {
            if output.len() + value.len() > 65536 {
                break;
            }
            output.push_str(&value);
            output.push(';');
        }
    }
    output
}

pub(super) fn supports(condition: &str) -> bool {
    let q = condition.trim();
    let (negative, q) = q
        .strip_prefix("not ")
        .map_or((false, q), |rest| (true, rest.trim()));
    let Some((prop, value)) = q
        .strip_prefix('(')
        .and_then(|q| q.strip_suffix(')'))
        .and_then(|q| q.split_once(':'))
    else {
        return false;
    };
    let supported = match prop.trim() {
        "writing-mode" | "-epub-writing-mode" | "-webkit-writing-mode" => matches!(
            value.trim(),
            "vertical-rl" | "vertical-lr" | "horizontal-tb"
        ),
        "text-orientation" => matches!(value.trim(), "mixed" | "upright"),
        "display" => matches!(value.trim(), "none" | "block" | "inline"),
        "ruby-position" => matches!(value.trim(), "over" | "under"),
        "hyphens" => matches!(value.trim(), "auto" | "manual" | "none"),
        _ => false,
    };
    supported != negative
}

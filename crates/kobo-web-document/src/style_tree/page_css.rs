//! Additional token handling for Page. Quoted strings are opaque here. An
//! escaped token must never become a new declaration, delimiter or rule.
use std::borrow::Cow;

pub(crate) fn tokens(input: &str) -> Cow<'_, str> {
    if !input.contains('\\') && !input.contains("/*") {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len());
    let mut it = input.chars().peekable();
    let mut quote = None;
    while let Some(c) = it.next() {
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' {
                out.extend(it.next());
            } else if c == q {
                quote = None;
            }
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
            out.push(c);
        } else if c == '/' && it.next_if_eq(&'*').is_some() {
            loop {
                match it.next() {
                    None => return Cow::Borrowed(input),
                    Some('*') if it.next_if_eq(&'/').is_some() => break,
                    _ => {}
                }
            }
            if out.ends_with(|c: char| c.is_alphanumeric())
                && it.peek().is_some_and(|c| c.is_alphanumeric())
            {
                out.push(' ');
            }
        } else if c == '\\' {
            let mut code = 0;
            let mut digits = 0;
            while digits < 6 {
                let Some(n) = it.peek().and_then(|c| c.to_digit(16)) else {
                    break;
                };
                it.next();
                code = 16 * code + n;
                digits += 1;
            }
            let decoded = if digits > 0 {
                if it.next_if(|c| matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0c')) == Some('\r') {
                    it.next_if_eq(&'\n');
                }
                char::from_u32(code)
            } else {
                it.next()
            };
            let Some(ch) = decoded.filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_')) else {
                return Cow::Borrowed(input);
            };
            out.push(ch);
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

// Physical dimensions use the CSS reference pixel, independent of panel DPI.
// Keep integral hundredths until the existing used-value conversion.
fn physical(t: &str) -> Option<String> {
    let (n, mul, div) = [
        "in", "pc", "mm", "cm", "q", "px", "pt", "rem", "em", "ex", "%", "",
    ]
    .into_iter()
    .find_map(|unit| {
        let number = t.strip_suffix(unit)?;
        let (mul, div) = match unit {
            "in" => (96, 1),
            "pc" => (16, 1),
            "cm" => (9600, 254),
            "mm" => (960, 254),
            "q" => (240, 254),
            _ => (0, 1),
        };
        Some((number, mul, div))
    })?;
    if n.len() > 18 {
        return None;
    }
    let unsigned = n.strip_prefix(['-', '+']).unwrap_or(n);
    let (a, b) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if a.is_empty() && b.is_empty()
        || unsigned.ends_with('.')
        || b.len() > 6
        || !a.bytes().chain(b.bytes()).all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = 10_i64.pow(u32::try_from(b.len()).ok()?);
    let raw = a
        .parse::<i64>()
        .unwrap_or(0)
        .checked_mul(scale)?
        .checked_add(b.parse::<i64>().unwrap_or(0))?;
    if raw == 0 && !t.ends_with('%') {
        return (t != "0" && t != "0px").then(|| "0px".into());
    }
    if mul == 0 {
        return t
            .strip_prefix('+')
            .filter(|_| t.ends_with("px") || t.ends_with("pt"))
            .map(str::to_owned);
    }
    let scaled = raw.checked_mul(mul)?;
    let px = scaled.checked_add(div * scale / 2)? / (div * scale);
    if px > 1_000_000 {
        return None;
    }
    Some(format!("{}px", if n.starts_with('-') { -px } else { px }))
}

pub(super) fn declarations(
    input: &str,
    media: Option<crate::media_query::MediaContext>,
) -> Cow<'_, str> {
    if input.len() > crate::style_syntax::MAX_BYTES {
        return Cow::Borrowed(input);
    }
    let s = tokens(input);
    // Avoid parsing ordinary stylesheets twice. Only dimensions with a
    // numeric prefix need unit conversion.
    if ordinary(&s) {
        return s;
    }
    if !crate::style_syntax::declarations_complete(&s) {
        return s;
    }
    let mut result = String::new();
    let mut changed = false;
    for (name, raw) in crate::style_syntax::declarations(&s) {
        result.push_str(name);
        result.push(':');
        if name.starts_with("--") || raw.contains(['"', '\'', '\\']) || raw.contains("url(") {
            result.push_str(raw);
            result.push(';');
            continue;
        }
        let (val, important) = raw
            .rsplit_once('!')
            .filter(|(_, tail)| tail.trim().eq_ignore_ascii_case("important"))
            .map_or((raw, false), |(v, _)| (v.trim(), true));
        if important && !raw.ends_with("!important") {
            changed = true;
        }
        let prop = name.trim().to_ascii_lowercase();
        if prop == "font" {
            if let Some(expanded) = font(val, important) {
                result.truncate(result.len() - name.len() - 1);
                result.push_str(&expanded);
                changed = true;
                continue;
            }
        }
        let dimensions = prop.starts_with("border")
            || prop.starts_with("padding")
            || prop.starts_with("margin")
            || prop.ends_with("width")
            || prop.ends_with("height")
            || matches!(
                prop.as_str(),
                "top" | "left" | "right" | "bottom" | "font-size" | "text-indent"
            );
        if let Some(channels) = val.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
            let rgb = channels
                .split(',')
                .map(|c| c.trim().parse::<i32>().map(|v| v.clamp(0, 255)))
                .collect::<Result<Vec<_>, _>>();
            if let Ok([r, g, b]) = rgb.as_deref() {
                use std::fmt::Write;
                let _ = write!(result, "#{r:02x}{g:02x}{b:02x}");
                changed = true;
            } else {
                result.push_str(val);
            }
        } else if dimensions || val.contains("orange") {
            for (i, t) in val.split_ascii_whitespace().enumerate() {
                if i != 0 {
                    result.push(' ');
                }
                // The font adapter has no zero advance at cascade time.
                // Use the CSS fallback of half an em until font selection.
                if let Some(ch) = t
                    .strip_suffix("ch")
                    .filter(|_| dimensions)
                    .and_then(|v| v.parse::<u16>().ok())
                {
                    use std::fmt::Write;
                    let _ = write!(result, "{}em", f32::from(ch) / 2.0);
                    changed = true;
                } else if t.eq_ignore_ascii_case("orange") {
                    result.push_str("#ffa500");
                    changed = true;
                } else if let Some(px) = dimensions
                    .then(|| viewport(t, media).or_else(|| physical(t)))
                    .flatten()
                {
                    result.push_str(&px);
                    changed = true;
                } else {
                    result.push_str(t);
                }
            }
        } else {
            result.push_str(val);
        }
        if important {
            result.push_str("!important");
        }
        result.push(';');
    }
    if changed {
        Cow::Owned(result)
    } else {
        s
    }
}

// A single dimension times a unitless integer can be folded without
// guessing the font, viewport, or any intermediate layout values.
fn product(value: &str) -> Option<String> {
    let (a, b) = value
        .strip_prefix("calc(")?
        .strip_suffix(')')?
        .split_once('*')?;
    let (a, b) = (a.trim(), b.trim());
    let (n, px) = if let Some(px) = a.strip_suffix("px") {
        (b, px)
    } else {
        (a, b.strip_suffix("px")?)
    };
    let size = n
        .parse::<u32>()
        .ok()?
        .checked_mul(px.parse::<u32>().ok()?)?;
    (1..=4096).contains(&size).then(|| format!("{size}px"))
}

// Only expand complete shorthands with a supported generic family.
fn font(value: &str, important: bool) -> Option<String> {
    let (size, family) = value.rsplit_once(char::is_whitespace)?;
    if !matches!(family, "serif" | "sans-serif" | "monospace") {
        return None;
    }
    let size = size.trim();
    let (size, height) = size.split_once('/').unwrap_or((size, "normal"));
    let folded = product(size);
    let size = folded.as_deref().unwrap_or(size);
    if !(super::parse_em(size).is_some()
        || matches!(
            super::parse_width(size),
            Some(super::Length::Px(_) | super::Length::Percent(_))
        ))
        || !(height == "normal" || super::parse_ten_thousandths(height).is_some())
    {
        return None;
    }
    let priority = if important { "!important" } else { "" };
    Some(format!("font-style:normal{priority};font-weight:normal{priority};font-size:{size}{priority};line-height:{height}{priority};font-family:{family}{priority};"))
}

// Decode only an entire class token. Decoded punctuation is identifier
// data, never interpolated into selector source.
pub(super) fn escaped_class(input: &str) -> Option<super::css::Selector> {
    let input = input
        .split_once("/*")
        .filter(|(_, tail)| {
            tail.split_once("*/")
                .is_some_and(|(_, rest)| rest.trim().is_empty())
        })
        .map_or(input, |(s, _)| s.trim_end());
    let class = input.strip_prefix('.')?;
    if !class.contains('\\') || class.len() > 256 {
        return None;
    }
    let mut it = class.chars().peekable();
    let mut out = String::new();
    while let Some(c) = it.next() {
        if c != '\\' {
            if !(c.is_alphanumeric() || matches!(c, '_' | '-'))
                || (out.is_empty() && c.is_ascii_digit())
            {
                return None;
            }
            out.push(c);
            continue;
        }
        let mut code = 0;
        let mut digits = 0;
        while digits < 6 {
            let Some(n) = it.peek().and_then(|ch| ch.to_digit(16)) else {
                break;
            };
            it.next();
            code = code * 16 + n;
            digits += 1;
        }
        let c = if digits == 0 {
            it.next()?
        } else {
            if it.next_if(char::is_ascii_whitespace) == Some('\r') {
                it.next_if_eq(&'\n');
            }
            char::from_u32(code)?
        };
        if c.is_control() || c.is_ascii_whitespace() {
            return None;
        }
        out.push(c);
    }
    super::css::self_class_selector(out)
}

fn viewport(token: &str, media: Option<crate::media_query::MediaContext>) -> Option<String> {
    let context = media?;
    let width = context.viewport_width_px();
    let height = context.viewport_height_px;
    let (unit, basis) = if token.ends_with("vw") {
        ("vw", width)
    } else if token.ends_with("vh") {
        ("vh", height?)
    } else if token.ends_with("vmin") {
        ("vmin", width.min(height?))
    } else if token.ends_with("vmax") {
        ("vmax", width.max(height?))
    } else {
        return None;
    };
    let value = token.strip_suffix(unit)?.parse::<f64>().ok()?;
    let pixels = value * f64::from(basis) / 100.0;
    (pixels.abs() <= 1_000_000.0).then(|| format!("{pixels:.0}px"))
}
fn ordinary(s: &str) -> bool {
    !s.contains("font:")
        && !s.contains("pc")
        && !s.contains('!')
        && !s.contains("orange")
        && !s.contains("rgb(")
        && !s.as_bytes().windows(2).any(|pair| {
            matches!(
                pair,
                [b'0'..=b'9', b'i' | b'm' | b'c' | b'q' | b'v'] | [b'+' | b'-', b'0'..=b'9']
            )
        })
}

//! Processing instructions: how HTML writes them, and the attributes that their
//! data may consist of.

use crate::text::Text;

/// The target and data of an instruction in HTML, from what stands between
/// `<` and `>`. What cannot be one is a comment.
pub(crate) fn from_markup(text: &str) -> Option<(Text, Text)> {
    let all = text.strip_prefix('?')?;
    let all = all.strip_suffix('?').unwrap_or(all);
    let end = target_len(all);
    let (target, data) = all.split_at(end);
    let is_xml = ["xml", "xml-stylesheet"].iter();
    if end == 0 || is_xml.into_iter().any(|x| target.eq_ignore_ascii_case(x)) {
        return None;
    }
    let space = |c: char| matches!(c, '\t' | '\n' | '\x0C' | ' ');
    if !data.is_empty() && !data.starts_with(space) && !data.starts_with('?') {
        return None;
    }
    let data = data.trim_start_matches(space);
    Some((Text::from(target), Text::from(data)))
}
fn target_len(s: &str) -> usize {
    if !s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return 0;
    }
    s.find(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .unwrap_or(s.len())
}

/// The `name="value"` pairs that an instruction's data consists of. None at
/// all when anything in it is not one, or a name comes twice.
pub fn attributes(data: &Text) -> Vec<(Text, Text)> {
    read(data).unwrap_or_default()
}
fn read(data: &Text) -> Option<Vec<(Text, Text)>> {
    let space = |u: u16| matches!(u, 9 | 10 | 13 | 32);
    let len = data.len();
    let skip = |mut i: usize| {
        while i < len && space(data.at(i)) {
            i += 1;
        }
        i
    };
    let mut out: Vec<(Text, Text)> = Vec::new();
    let mut i = skip(0);
    let mut apart = true;
    while i < len {
        if !apart {
            return None;
        }
        let from = i;
        while i < len && !space(data.at(i)) && data.at(i) != u16::from(b'=') {
            i += 1;
        }
        let name = data.slice(from, i);
        if !is_attribute_name(&name) || out.iter().any(|a| a.0 == name) {
            return None;
        }
        i = skip(i);
        if i >= len || data.at(i) != u16::from(b'=') {
            return None;
        }
        i = skip(i + 1);
        let quote = (i < len).then(|| data.at(i))?;
        if quote != u16::from(b'"') && quote != u16::from(b'\'') {
            return None;
        }
        let from = i + 1;
        let end = (from..len).find(|&j| data.at(j) == quote)?;
        out.push((name, read_value(&data.slice(from, end))?));
        i = skip(end + 1);
        apart = i > end + 1;
    }
    Some(out)
}
pub fn is_attribute_name(name: &Text) -> bool {
    name.well_formed() == *name && crate::xml::is_name(&name.to_str())
}
/// A character XML allows in a document.
pub fn is_xml_char(c: u32) -> bool {
    matches!(c, 9 | 10 | 13 | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10_FFFF)
}
/// A value with its character references replaced.
fn read_value(raw: &Text) -> Option<Text> {
    let raw = raw.to_str();
    if raw.contains('<') {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw.as_str();
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let (name, after) = rest[i + 1..].split_once(';')?;
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = name.strip_prefix('#')?;
                let (digits, base) = match number.strip_prefix('x') {
                    Some(hex) => (hex, 16),
                    None => (number, 10),
                };
                if digits.is_empty() || !digits.chars().all(|c| c.is_digit(base)) {
                    return None;
                }
                let c = u32::from_str_radix(digits, base).ok()?;
                char::from_u32(c).filter(|_| is_xml_char(c))?
            }
        });
        rest = after;
    }
    out.push_str(rest);
    Some(Text::from(&*out))
}

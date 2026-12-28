//! Reading date patterns such as `d 'de' MMMM y`.

/// A run of one letter, or text that stands for itself.
#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Field(char, usize),
    Text(String),
}

/// Takes a pattern apart. Every ASCII letter outside quotes is a field.
#[inline(never)]
pub fn read(pattern: &str) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut quoted = false;
    for c in pattern.chars() {
        if c == '\'' {
            quoted = !quoted;
            continue;
        }
        if c.is_ascii_alphabetic() && !quoted {
            match out.last_mut() {
                Some(Item::Field(last, n)) if *last == c => *n += 1,
                _ => out.push(Item::Field(c, 1)),
            }
            continue;
        }
        push_text(&mut out, c.encode_utf8(&mut [0; 4]));
    }
    out
}

#[inline(never)]
pub fn push_text(out: &mut Vec<Item>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Item::Text(last)) = out.last_mut() {
        last.push_str(text);
    } else {
        out.push(Item::Text(text.to_owned()));
    }
}

/// Two patterns joined by text. Text that meets is one piece.
#[inline(never)]
pub fn append(out: &mut Vec<Item>, more: Vec<Item>) {
    for item in more {
        match item {
            Item::Text(t) => push_text(out, &t),
            field => out.push(field),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_words_and_foreign_letters_are_text() {
        let items = read("d 'de' MMMM y年");
        let text = |t: &str| Item::Text(t.into());
        let expected = vec![
            Item::Field('d', 1),
            text(" de "),
            Item::Field('M', 4),
            text(" "),
            Item::Field('y', 1),
            text("年"),
        ];
        assert_eq!(items, expected);
    }
}

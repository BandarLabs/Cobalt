//! `text-emphasis`: a small mark at each letter of a text, as Chinese and
//! Japanese have it where others write in italics.

use crate::css::value::tokens;
use kobo_dom::token::Token;
use std::rc::Rc;

/// How large the marks are beside the letters.
pub const SIZE: f32 = 0.5;

/// The mark that the computed value of `text-emphasis-style` asks for.
pub fn sign(style: &str, vertical: bool) -> Option<Rc<str>> {
    if style == "none" {
        return None;
    }
    if let Some(Token::Str(s)) = tokens(style).into_iter().next().map(|t| t.t) {
        // Only the first letter of it counts.
        let end = kobo_flow::clusters::end(&s);
        return (end > 0).then(|| s[..end].into());
    }
    let has = |w: &str| style.split(' ').any(|x| x == w);
    let shapes = [
        ("dot", "\u{2022}", "\u{25e6}"),
        ("double-circle", "\u{25c9}", "\u{25ce}"),
        ("triangle", "\u{25b2}", "\u{25b3}"),
        ("sesame", "\u{fe45}", "\u{fe46}"),
        ("circle", "\u{25cf}", "\u{25cb}"),
    ];
    // Without a shape it is what is usual for lines like these.
    let usual = if vertical { shapes[3] } else { shapes[4] };
    let (_, filled, open) = shapes.into_iter().find(|s| has(s.0)).unwrap_or(usual);
    Some(if has("open") { open } else { filled }.into())
}
/// Spaces and what ends or holds a sentence have none.
pub fn takes_mark(c: char) -> bool {
    let is_held = c.is_ascii_punctuation() && !matches!(c, '#' | '%' | '&' | '@');
    let is_other = matches!(c, '\u{a0}'..='\u{a9}' | '\u{2000}'..='\u{206f}' | '\u{3000}'..='\u{3003}'
        | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301f}' | '\u{30fb}' | '\u{ff01}'..='\u{ff0f}'
        | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff3d}' | '\u{ff5b}'..='\u{ff65}');
    !(c.is_whitespace() || c.is_control() || is_held || is_other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_the_first_letter_of_a_text_or_a_shape_that_goes_by_the_line() {
        let of = |t: &str, v| sign(t, v).map(|s| s.to_string());
        assert_eq!(of("none", false), None);
        assert_eq!(of("\"xy\"", false).as_deref(), Some("x"));
        assert_eq!(of("dot", false).as_deref(), Some("\u{2022}"));
        assert_eq!(of("open", false).as_deref(), Some("\u{25cb}"));
        assert_eq!(of("filled", true).as_deref(), Some("\u{fe45}"));
        assert!(takes_mark('a') && takes_mark('\u{5f37}'));
        assert!(!takes_mark(' ') && !takes_mark('\u{3002}') && !takes_mark('.'));
    }
}

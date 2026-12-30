//! What a color input makes of what it is given.

use crate::css::color::{parse, Around, Color, Space, BLACK};
use kobo_dom::Text;

/// A color as an input holds it: as `#rrggbb`, or with more to it where the
/// input asks for that. Black for what is none.
pub fn held(t: &Text, alpha: bool, wide: bool) -> String {
    let around = Around {
        current: BLACK,
        dark: false,
    };
    let read = parse(&t.to_str()).and_then(|c| match c {
        Color::Sums(..) => None,
        c => c.resolve(&around),
    });
    let mut c = read.unwrap_or(BLACK);
    let old = matches!(c.space, Space::Rgb | Space::Hsl | Space::Hwb);
    c.alpha = Some(match c.alpha.unwrap_or(0.0) {
        _ if !alpha => 1.0,
        // Old ways to write a color keep all of it in bytes.
        a if old => (a * 255.0).round() / 255.0,
        a => a,
    });
    if wide || alpha {
        let to = if wide { Space::DisplayP3 } else { Space::Srgb };
        c.parts = c.parts.map(|p| Some(p.unwrap_or(0.0)));
        let mut c = c.to(to);
        // Nearly nothing, left over from the way there.
        c.parts = c.parts.map(|p| p.map(|x| (x * 1e6).round() / 1e6));
        return c.write();
    }
    let [r, g, b] = c.to(Space::Rgb).parts.map(|p| {
        let x = p.unwrap_or(0.0);
        x.round().clamp(0.0, 255.0) as u8
    });
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::held;

    #[test]
    fn a_color_input_understands_colors_and_takes_the_rest_for_black() {
        for (given, simple) in [
            ("#FFF", "#ffffff"),
            (" Red ", "#ff0000"),
            ("rgb(1 2 3 / 50%)", "#010203"),
            ("hsl(120, 100%, 50%)", "#00ff00"),
            ("", "#000000"),
            ("fff", "#000000"),
        ] {
            assert_eq!(held(&given.into(), false, false), simple, "{given}");
        }
        let half = held(&"#ffffff80".into(), true, false);
        assert_eq!(half, "color(srgb 1 1 1 / 0.501961)");
    }
}

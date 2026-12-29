//! Which face of a family is nearest to a style, by the rules of CSS Fonts.

use kobo_flow::style::Font;

/// The first and the last letter of a stretch of them.
pub type Span = (u32, u32);

pub fn holds(spans: &[Span], c: u32) -> bool {
    let after = spans.partition_point(|s| s.0 <= c);
    after > 0 && c <= spans[after - 1].1
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Slope {
    #[default]
    Normal,
    Italic,
    /// Letters that lean, from one angle in degrees to another.
    Oblique(f32, f32),
}

/// From this weight on a face counts as bold.
pub const BOLD: f32 = 600.0;

/// What a style asks of a family.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub stretch: f32,
    pub italic: bool,
    pub weight: f32,
}
impl Request {
    pub fn of(font: &Font) -> Request {
        Request {
            stretch: font.stretch,
            italic: font.italic,
            weight: font.weight,
        }
    }
    /// How far a face is from it. Less is better, and the width of the letters
    /// goes before their slope, which goes before their weight.
    pub fn distance(&self, stretch: (f32, f32), slope: Slope, weight: (f32, f32)) -> [f32; 3] {
        // What lies on the wrong side is worse than all on the right one.
        const FAR: f32 = 10_000.0;
        let away = |x: f32, (low, high): (f32, f32), prefer_less: bool| {
            if x < low {
                low - x + if prefer_less { FAR } else { 0.0 }
            } else if x > high {
                x - high + if prefer_less { 0.0 } else { FAR }
            } else {
                0.0
            }
        };
        let slope = match (self.italic, slope) {
            (true, Slope::Italic) | (false, Slope::Normal) => 0.0,
            (true, Slope::Oblique(..)) => 1.0,
            (false, Slope::Oblique(low, high)) if low <= 0.0 && high >= 0.0 => 0.0,
            (false, Slope::Oblique(..)) => 1.0,
            (true, Slope::Normal) | (false, Slope::Italic) => 2.0,
        };
        let w = self.weight;
        let heavy = if (400.0..=500.0).contains(&w) {
            // A little heavier is looked at first, then lighter ones, then
            // the rest.
            if weight.0 > w && weight.0 <= 500.0 {
                weight.0 - w
            } else if weight.0 > w {
                weight.0 - w + 2.0 * FAR
            } else if weight.1 < w {
                w - weight.1 + FAR
            } else {
                0.0
            }
        } else {
            away(w, weight, w < 400.0)
        };
        [
            away(self.stretch, stretch, self.stretch <= 100.0),
            slope,
            heavy,
        ]
    }
}

/// The language that a list of families ends with, after a colon. Whoever asks
/// for a font puts it there for those that have faces of their own.
pub fn language(list: &str) -> &str {
    list.rsplit_once(",:").map_or("", |x| x.1)
}

/// Families that are whatever a machine has of a kind, and never one that a page
/// brings along. In quotes they are names like any other.
const KINDS: [&str; 11] = [
    "serif",
    "sans-serif",
    "cursive",
    "fantasy",
    "monospace",
    "system-ui",
    "math",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
];
/// Whether a name without quotes would be one of a kind.
pub fn is_kind(name: &str) -> bool {
    KINDS.contains(&name)
}
/// The names in a list of families, without quotes.
pub fn names(list: &str) -> impl Iterator<Item = String> + '_ {
    families(list).map(|f| f.0)
}
/// The same, each with whether it is one of [`KINDS`].
pub fn families(list: &str) -> impl Iterator<Item = (String, bool)> + '_ {
    let mut rest = list;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        // A quoted name may have commas in it.
        let (mut quote, mut end) = (None, rest.len());
        for (i, c) in rest.char_indices() {
            match (quote, c) {
                (None, '"' | '\'') => quote = Some(c),
                (Some(q), c) if q == c => quote = None,
                (None, ',') => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        let name = rest[..end].trim();
        rest = rest.get(end + 1..).unwrap_or("");
        let bare = name.trim_matches(['"', '\'']);
        let is_quoted = bare.len() < name.len();
        let words: Vec<&str> = bare.split_whitespace().collect();
        let name = words.join(" ").to_lowercase();
        let is_kind = !is_quoted && (KINDS.contains(&&*name) || name.starts_with("generic("));
        Some((name, is_kind))
    })
    .filter(|f| !f.0.is_empty())
}

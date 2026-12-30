//! How wide each letter is in the families that pages ask for by name.
//!
//! The faces that stand for them here have other widths. A line that is as
//! full on the whole still ends at another word, and each time that happens
//! the page gets a line longer or shorter. So every letter gets the room it has
//! in the family that was asked for, and stands in the middle of it.

use unicode_normalization::UnicodeNormalization;

/// Rows of a name, a `k` where pairs of letters draw nearer to each other, and
/// the width of each letter in thousandths of the em.
static ROWS: &str = include_str!("letters.txt");
/// The letters of a row that come after those of plain English.
const MORE: &str = "‘’“”–—…•·©®™«»°£€ßæø×−§›‹";
const PLAIN: std::ops::Range<u32> = 0x20..0x7f;
const COUNT: usize = 95 + 25;

/// The room of letters in one style, in units of the em.
#[derive(Clone)]
pub struct Room {
    wide: [f32; COUNT],
    /// Some pairs of letters are nearer to each other.
    pub kerned: bool,
    /// Numbers keep the widths of the file.
    pub leaves_numbers: bool,
    /// It is the family of the interface.
    pub is_interface: bool,
}

/// The family of the interface is drawn anew at each size: its letters are set
/// wider apart the smaller they are. This is how much, and between two sizes it
/// is in between.
const APART: [(f32, f32); 19] = [
    (9.0, 0.0381),
    (10.0, 0.0312),
    (11.0, 0.0254),
    (12.0, 0.0195),
    (13.0, 0.0137),
    (14.0, 0.0088),
    (15.0, 0.0039),
    (16.0, 0.0),
    (17.0, -0.0059),
    (19.0, -0.0051),
    (20.0, -0.0101),
    (22.0, -0.0112),
    (24.0, -0.0084),
    (28.0, 0.0),
    (32.0, -0.001),
    (36.0, -0.0034),
    (48.0, -0.0063),
    (64.0, -0.0103),
    (80.0, -0.0137),
];
/// Nearly all its pairs of small letters are a little nearer to each other than
/// their widths say. The faces here do that only beside capitals.
const NEARER: f32 = 0.0017;
/// From here to there the letters for reading turn into those for titles.
const TITLES: [f32; 2] = [17.0, 28.0];

/// How wide signs are elsewhere that come from no family a page names, and how
/// wide they are in that of the interface, which has most of them itself.
/// Those left out are as wide here.
const SIGNS: &[(&str, f32, f32)] = &[
    ("←→", 1.0, 0.888),
    ("↑↓", 0.644, 0.763),
    ("↔", 0.92, 0.938),
    ("↖↗↘↙", 1.0, 0.744),
    ("↩↪↵", 1.0, 1.0),
    ("⇐", 1.0, 0.925),
    ("⇒⇔", 0.92, 0.863),
    ("⇧", 1.0, 0.963),
    ("⟵⟶⟹", 1.063, 1.063),
    ("✓", 0.763, 0.844),
    ("✔", 0.844, 0.844),
    ("✕✖", 0.763, 0.763),
    ("✗", 0.569, 0.788),
    ("✘", 0.675, 0.675),
    ("★☆", 1.0, 0.994),
    ("●○", 0.6, 0.906),
    ("■□", 0.544, 0.888),
    ("▲▼", 0.988, 0.75),
    ("△▽", 1.0, 0.75),
    ("▶", 0.881, 0.781),
    ("◀", 1.0, 0.781),
    ("◆", 0.725, 0.981),
    ("◇", 0.613, 0.981),
    ("◯", 1.0, 0.925),
    ("∙", 0.631, 0.613),
    ("≥≤≠≈", 0.556, 0.613),
    ("⌘", 1.0, 0.9),
    ("⌥", 1.0, 0.956),
    ("⌃", 0.794, 0.856),
    ("⌫", 1.213, 0.994),
    ("⏎", 1.0, 0.994),
    ("⎋", 1.0, 0.906),
    ("☞☜☎☀☁☂☃", 1.0, 0.925),
    ("☐", 0.831, 0.831),
    ("☑☒", 0.831, 0.888),
    ("⚠", 1.0, 0.944),
    ("❤", 0.913, 0.913),
    ("❯❮", 0.506, 0.506),
];
pub fn sign(c: char, in_interface: bool) -> Option<f32> {
    if c < '\u{2190}' {
        return None;
    }
    let row = SIGNS.iter().find(|s| s.0.contains(c))?;
    Some(if in_interface { row.2 } else { row.1 })
}

/// Whether the letters of a family have other widths at each size.
pub fn is_sized(name: &str) -> bool {
    matches!(name, "system-ui" | "blinkmacsystemfont")
}

impl Room {
    /// The room in a style of a family, if it is known.
    pub fn new(name: &str, [weight, size]: [f32; 2], is_bold: bool, italic: bool) -> Option<Room> {
        if is_sized(name) {
            return Room::of_interface(weight, size);
        }
        let name = match name {
            "ui-serif" | "times" | "times new roman" | "tinos" | "liberation serif" => "serif",
            name => name,
        };
        // A style that is not there is as wide as the one it is made from.
        let bold = if is_bold { " bold" } else { "" };
        let slanted = italic
            .then(|| row(name, &format!("{bold} italic")))
            .flatten();
        slanted
            .or_else(|| row(name, bold))
            .or_else(|| row(name, ""))
    }
    fn of_interface(weight: f32, size: f32) -> Option<Room> {
        let at = |x: f32, [a, b]: [f32; 2]| (x - a) / (b - a);
        let bold = at(weight, [400.0, 700.0]).clamp(-1.0, 2.0);
        let large = at(size, TITLES).clamp(0.0, 1.0);
        let mut out = row("system-ui", "")?;
        out.is_interface = true;
        let others = [
            row("system-ui", " bold")?,
            row("system-ui", " large")?,
            row("system-ui", " large bold")?,
        ];
        let next = APART.partition_point(|a| a.0 < size);
        let apart = match (next.checked_sub(1).map(|n| APART[n]), APART.get(next)) {
            (Some(a), Some(b)) => a.1 + (b.1 - a.1) * at(size, [a.0, b.0]),
            (Some(a), None) => a.1,
            (None, _) => APART[0].1,
        };
        for (n, wide) in out.wide.iter_mut().enumerate() {
            let [b, l, both] = [0, 1, 2].map(|o| others[o].wide[n]);
            let (small, large_one) = (*wide + (b - *wide) * bold, l + (both - l) * bold);
            *wide = small + (large_one - small) * large + apart - NEARER;
        }
        Some(out)
    }
    /// All numbers get the same room.
    pub fn line_up_numbers(&mut self) {
        let zero = self.wide[usize::from(b'0' - b' ')];
        self.wide[usize::from(b'0' - b' ')..][..10].fill(zero);
    }
    /// Tabular figures keep a fixed advance, regardless of kerning in the
    /// substitute face. Families with proportional figures keep their pairs.
    pub fn tabular(&self) -> bool {
        let digits = &self.wide[usize::from(b'0' - b' ')..][..10];
        !self.leaves_numbers && digits[1..].iter().all(|d| *d == digits[0])
    }
    pub fn scale(&mut self, by: f32) {
        self.wide.iter_mut().for_each(|w| *w *= by);
    }
    /// The room of a letter with all its marks.
    pub fn of(&self, c: char) -> Option<f32> {
        if self.leaves_numbers && c.is_ascii_digit() {
            return None;
        }
        let place = |c: char| match u32::from(c) {
            n if PLAIN.contains(&n) => Some((n - PLAIN.start) as usize),
            0..0xa0 => None,
            _ => MORE.chars().position(|m| m == c).map(|n| 95 + n),
        };
        // One with a mark is as wide as the bare one.
        let bare = || c.nfd().next().filter(|b| b.is_ascii_alphabetic());
        let letter = place(c).or_else(|| place(bare()?)).map(|n| self.wide[n]);
        letter.or_else(|| sign(c, true).filter(|_| self.is_interface))
    }
}
/// The row of a family in a style.
fn row(name: &str, style: &str) -> Option<Room> {
    let is = |l: &&str| {
        let rest = l.strip_prefix(name).and_then(|l| l.strip_prefix(style));
        rest.is_some_and(|l| l.starts_with('|'))
    };
    let mut parts = ROWS.lines().find(is)?.split('|').skip(1);
    let kerned = parts.next() == Some("k");
    let mut wide = [0.0; COUNT];
    for (to, w) in wide.iter_mut().zip(parts.next()?.split(',')) {
        *to = w.parse::<f32>().ok()? / 1000.0;
    }
    Some(Room {
        wide,
        kerned,
        leaves_numbers: false,
        is_interface: false,
    })
}

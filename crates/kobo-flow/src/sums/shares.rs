//! How far the parts of a formula stand from each other, as shares of the size
//! of its letters.
//!
//! A font that is made for formulas says so itself. Those that come along here
//! do not, and what they were made for is known from printed books.

/// Lengths in shares of the size of the letters. Where there are two of one
/// kind, the second is for a formula with room, and those for signs with a line
/// of their own go before those without.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Shares {
    /// They were measured for the fonts that come along, whose boxes are higher
    /// than the letters in them look.
    pub is_usual: bool,
    /// The middle of the line above the one that letters stand on.
    pub middle: f32,

    /// The line of a fraction, and what is above and below it.
    pub line: f32,
    pub over_up: [f32; 2],
    pub over_gap: [f32; 2],
    pub under_down: [f32; 2],
    pub under_gap: [f32; 2],
    /// The same without a line.
    pub pile_up: [f32; 2],
    pub pile_down: [f32; 2],
    pub pile_gap: [f32; 2],

    /// Things that are lowered: how far, by themselves and with a raised one,
    /// how far they go up at most, and how far below the end of a high one.
    pub low: [f32; 2],
    pub low_top: f32,
    pub low_drop: f32,
    /// Things that are raised: with room, without, and less than that.
    pub high: [f32; 3],
    pub high_bottom: f32,
    pub high_drop: f32,
    /// Between the two, and how far the upper one gives way.
    pub apart: f32,
    pub high_most: f32,
    /// Room after both.
    pub after: f32,

    /// What is above and below a large sign: how far its line is from the sign
    /// at least, and its edge.
    pub limit_rise: f32,
    pub limit_over: f32,
    pub limit_drop: f32,
    pub limit_under: f32,
    /// What is above and below a sign that grows along the line.
    pub arrow_up: f32,
    pub arrow_over: f32,
    pub arrow_down: f32,
    pub arrow_under: f32,
    /// What is above and below anything else: the gap, and room beyond it.
    pub bar_over: f32,
    pub bar_above: f32,
    pub bar_under: f32,
    pub bar_below: f32,
    /// Marks are made to stand on letters of this height.
    pub mark: f32,

    /// The line over a root, the gap below it and the room above it.
    pub root_line: f32,
    pub root_gap: [f32; 2],
    pub root_above: f32,
    /// Room before the number on a root and after it, and how far that is up.
    pub root_before: f32,
    pub root_after: f32,
    pub root_raise: f32,
}

impl Shares {
    /// Those of the fonts that come along, of which the height of a small letter
    /// is asked for.
    pub fn usual(x: f32) -> Shares {
        const LINE: f32 = 0.04;
        // A box goes so much further than what is seen in it.
        const SLACK: f32 = 0.08;
        Shares {
            is_usual: true,
            middle: 0.25,
            line: LINE,
            over_up: [0.394, 0.677],
            over_gap: [LINE, 2.0 * LINE],
            under_down: [0.345, 0.686],
            under_gap: [LINE, 2.0 * LINE],
            pile_up: [0.444, 0.677],
            pile_down: [0.345, 0.686],
            pile_gap: [3.0 * LINE, 7.0 * LINE],
            low: [0.15, 0.247],
            low_top: 0.8 * x + 0.1,
            low_drop: 0.035,
            high: [0.413, 0.363, 0.289],
            high_bottom: x / 4.0 - 0.05,
            high_drop: 0.27,
            apart: 4.0 * LINE - 0.25,
            high_most: 0.8 * x,
            after: 0.05,
            root_line: LINE,
            root_gap: [LINE, (LINE + x / 4.0 - SLACK).max(LINE)],
            root_above: LINE,
            root_after: -0.45,
            root_raise: 0.6,
            ..Shares::default()
        }
    }
    /// Those for a font that says nothing of formulas: a line of it is so thick,
    /// and it raises and lowers small letters by so much.
    pub fn of_text(x: f32, line: f32, [low, high]: [f32; 2]) -> Shares {
        Shares {
            is_usual: false,
            middle: x / 2.0,
            line,
            over_gap: [line, 3.0 * line],
            under_gap: [line, 3.0 * line],
            pile_gap: [3.0 * line, 7.0 * line],
            low: [low; 2],
            low_top: 0.8 * x,
            high: [high, high, 0.0],
            high_bottom: x / 4.0,
            apart: 4.0 * line,
            high_most: 0.8 * x,
            after: 1.0 / 24.0,
            bar_over: 3.0 * line,
            bar_above: line,
            bar_under: 3.0 * line,
            bar_below: line,
            mark: x,
            root_line: line,
            root_gap: [1.25 * line, line + x / 4.0],
            root_above: line,
            root_before: 5.0 / 18.0,
            root_after: -10.0 / 18.0,
            root_raise: 0.6,
            ..Shares::default()
        }
    }
}

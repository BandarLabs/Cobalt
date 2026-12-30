//! Where the letters stand that are typed in a field. They are no part of the
//! tree and none of them has a box, so their places are worked out the way
//! [`crate::scene::controls`] paints them.

use super::Boxes;
use crate::forms::{self, Type};
use crate::page::Page;
use crate::rect::Rect;
use kobo_dom::{NodeId, Text};

/// The byte of a text at which so many units of 16 bits are over. In the middle
/// of a character it is the end of that.
fn byte_at(text: &str, units: u32) -> usize {
    let mut left = units as usize;
    for (i, c) in text.char_indices() {
        if left == 0 {
            return i;
        }
        left = left.saturating_sub(c.len_utf16());
    }
    text.len()
}

/// How far the text of a field is moved to the left: as far as it is scrolled,
/// but so that the place that is typed at, `far` in the text, is to be seen.
pub fn moved_by(scrolled: f32, far: Option<f32>, room: f32) -> f32 {
    match far {
        Some(far) => scrolled.max(far - (room - 1.0)).min(far.max(0.0)).max(0.0),
        None => scrolled,
    }
}

impl Boxes {
    /// Whether an element is a field with a single line that is typed in.
    pub fn is_line_field(&self, p: &Page, n: NodeId) -> bool {
        !forms::is_text_area(&p.dom, n)
            && crate::field::is_field(p, n)
            && !forms::input_type(&p.dom, n).is_temporal()
    }
    /// How much wider the text of such a field is than what it shows.
    pub fn typed_beyond(&self, p: &Page, n: NodeId) -> Option<f32> {
        let (d, id) = self.find(p, n)?;
        let fonts = self.fonts.as_deref()?;
        let (look, place) = (d.flow.look(id), d.flow.place(id));
        let sides = [1, 3].map(|i| place.border[i] + place.padding[i]);
        let room = place.size[0] - sides[0] - sides[1];
        let text = forms::value_of(p, n).to_str();
        let whole = match forms::input_type(&p.dom, n) {
            Type::Password => {
                let dots = "\u{2022}".repeat(text.chars().count());
                fonts.width(&look.font, &dots)
            }
            _ => fonts.width(&look.font, &text),
        };
        Some((whole - room).ceil().max(0.0))
    }
    /// The boxes of a stretch of what is typed in a field, one for each line. A
    /// place between two letters has one that is as wide as nothing. A field
    /// that is not shown has none.
    pub fn typed_rects(
        &self,
        p: &Page,
        n: NodeId,
        value: &Text,
        (from, to): (u32, u32),
    ) -> Vec<Rect> {
        let (Some((d, id)), Some(fonts)) = (self.find(p, n), self.fonts.as_deref()) else {
            return Vec::new();
        };
        let look = d.flow.look(id);
        let place = d.flow.place(id);
        let around = |i: usize| place.border[i] + place.padding[i];
        let corner = [around(3), around(0)];
        let room = [
            (place.size[0] - corner[0] - around(1)).max(0.0),
            (place.size[1] - corner[1] - around(2)).max(0.0),
        ];
        let font = &look.font;
        let m = fonts.metrics(font);
        let line = kobo_flow::text::line_height(fonts, look);
        // As high as the letters, which is what the text of a page tells too.
        let high = m.ascent + m.descent;
        let down = (line - high) / 2.0;
        let text = value.to_str();
        let (from, to) = (byte_at(&text, from), byte_at(&text, to));
        let way = self.way(p, d, p.dom.node(n).doc, id, false);
        let rect = |x: f32, y: f32, w: f32| {
            way.rect([
                f64::from(corner[0] + x),
                f64::from(corner[1] + y + down),
                f64::from(w.max(0.0)),
                f64::from(high),
            ])
        };
        let back = look.mode.reversed;
        let align = crate::boxes::typed::share_before(look.align, back);
        if !forms::is_text_area(&p.dom, n) {
            let hides = forms::input_type(&p.dom, n) == Type::Password;
            let wide = |part: &str| match hides {
                true => fonts.width(font, &"\u{2022}".repeat(part.chars().count())),
                false => fonts.width(font, &part.replace(['\n', '\r'], " ")),
            };
            let whole = wide(&text);
            let (a, b) = (wide(&text[..from]), wide(&text[..to]));
            // The place that is typed at is always to be seen.
            let mut start = ((room[0] - whole) * align).max(0.0);
            let far = (crate::focus::now(p) == Some(n)).then(|| {
                let (_, end, _) = forms::selection_of(p, n);
                wide(&text[..byte_at(&text, end)])
            });
            let shift = moved_by(self.scrolled_by(n)[0], far, room[0]);
            if shift > 0.0 {
                start = 0.0;
            }
            let y = (room[1] - line) / 2.0;
            let (x, w) = match back {
                true => (whole - b, b - a),
                false => (a, b - a),
            };
            return vec![rect(start + x - shift, y, w)];
        }
        let [aside, up] = self.scrolled_by(n);
        let along = if look.space.wrap {
            room[0]
        } else {
            f32::INFINITY
        };
        let mut lines = crate::boxes::typed::wrapped(fonts, font, &text, along);
        if lines.is_empty() {
            lines.push((0, 0));
        }
        let mut out = Vec::new();
        for (i, &(start, end)) in lines.iter().enumerate() {
            let y = i as f32 * line - up;
            // Each line stands at the side that the style names.
            let long = fonts.width(font, &text[start..end]);
            let first = crate::boxes::typed::start(look, room[0] - long) - aside;
            let stretch = |a: f32, b: f32| match back {
                true => rect(first + long - b, y, b - a),
                false => rect(first + a, y, b - a),
            };
            if from == to {
                // Where a line breaks, the place is at the start of the next.
                if (start..=end).contains(&from) {
                    out.clear();
                    let x = fonts.width(font, &text[start..from]);
                    out.push(stretch(x, x));
                }
                continue;
            }
            let (a, b) = (from.max(start), to.min(end));
            if a < b {
                let x = fonts.width(font, &text[start..a]);
                out.push(stretch(x, fonts.width(font, &text[start..b])));
            } else if start == end && from <= start && start < to {
                // An empty line that is marked as a whole.
                out.push(stretch(0.0, 0.0));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{byte_at, moved_by};

    #[test]
    fn a_field_stays_where_it_is_scrolled_as_long_as_the_caret_is_seen() {
        assert_eq!(moved_by(10.0, None, 100.0), 10.0);
        assert_eq!(moved_by(10.0, Some(50.0), 100.0), 10.0);
        assert_eq!(moved_by(0.0, Some(150.0), 100.0), 51.0);
        assert_eq!(moved_by(60.0, Some(20.0), 100.0), 20.0);
    }

    #[test]
    fn a_place_within_a_character_is_the_end_of_it() {
        let text = "a\u{1f600}b";
        let all: Vec<_> = (0..6).map(|i| byte_at(text, i)).collect();
        assert_eq!(all, [0, 1, 5, 5, 6, 6]);
    }
}

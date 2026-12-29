//! Where in what stands within a box a place in view is: in the page of a
//! frame, and between which letters of a text field. What is typed is no text
//! of the page, so its letters have no boxes.

use super::Boxes;
use crate::field;
use crate::page::{page, Page};
use kobo_dom::NodeId;
use kobo_flow::style::{Font, TextAlign};
use kobo_flow::text::{line_height, Fonts};
use kobo_flow::Style;
use kobo_js::Vm;

impl Boxes {
    /// How far a place in view is from the first corner of the room that an
    /// element has within its padding, in its own measure, and how large that
    /// room is.
    pub fn place_inside(
        &self,
        p: &Page,
        n: NodeId,
        at: (f64, f64),
    ) -> Option<((f64, f64), [f64; 2])> {
        let (x, y) = self.event_offset(p, n, at)?;
        let id = self.rec(n)?.id?;
        let place = self.doc(p, n)?.flow.place(id);
        let [top, right, bottom, left] = place.padding.map(f64::from);
        let [_, _, w, h] = self.client(p, n);
        let room = [(w - left - right).max(0.0), (h - top - bottom).max(0.0)];
        Some(((x - left, y - top), room))
    }
    /// How many letters of what a field shows stand before a place in view, in
    /// bytes. `tip` is where its caret is seen, which moves a long line along.
    fn typed_before(
        &self,
        p: &Page,
        n: NodeId,
        shown: &str,
        tip: Option<&str>,
        at: (f64, f64),
    ) -> Option<usize> {
        let fonts = self.fonts.as_deref()?;
        let ((x, y), [wide, _]) = self.place_inside(p, n, at)?;
        let id = self.rec(n)?.id?;
        let look = self.doc(p, n)?.flow.look(id);
        if look.mode.vertical {
            return None;
        }
        let font = &*look.font;
        let (x, y, wide) = (x as f32, y as f32, wide as f32);
        let share = share_before(look.align, look.mode.reversed);
        if field::is_area(p, n) {
            let (aside, down) = self.scrolls.get(&n).copied().unwrap_or_default();
            let (aside, down) = (aside as f32, down as f32);
            let room = if look.space.wrap { wide } else { f32::INFINITY };
            let lines = wrapped(fonts, font, shown, room);
            let line = line_height(fonts, look).max(1.0);
            let i = ((y + down) / line).max(0.0) as usize;
            let &(from, to) = lines.get(i).or(lines.last())?;
            let line = &shown[from..to];
            let long = fonts.width(font, line);
            let x = x + aside - start(look, wide - long);
            let along = if look.mode.reversed { long - x } else { x };
            return Some(from + nearest(fonts, font, line, along));
        }
        // A line stands where it is drawn, see the scene of a field.
        let whole = fonts.width(font, shown);
        let slack = wide - 1.0;
        let far = tip.map(|t| fonts.width(font, t));
        let scrolled = self.scrolled_by(n)[0];
        let from = match super::query::typed::moved_by(scrolled, far, wide) {
            shift if shift > 0.0 => -shift,
            _ => ((slack - whole) * share).max(0.0),
        };
        let along = match look.mode.reversed {
            true => whole - (x - from),
            false => x - from,
        };
        Some(nearest(fonts, font, shown, along))
    }
}

/// How much of the room that a line of a field leaves free is before it, which
/// the style of the field tells.
pub fn share_before(align: TextAlign, reversed: bool) -> f32 {
    match align {
        TextAlign::Center => 0.5,
        TextAlign::Right => 1.0,
        TextAlign::Left => 0.0,
        TextAlign::End => f32::from(u8::from(!reversed)),
        _ => f32::from(u8::from(reversed)),
    }
}
/// How far from the left a line of a long text begins that leaves so much of
/// the room free. What there is no room for goes beyond the end of the line.
pub fn start(look: &Style, free: f32) -> f32 {
    let is_back = look.mode.reversed;
    if free < 0.0 {
        return if is_back { free } else { 0.0 };
    }
    free * share_before(look.align, is_back)
}
/// The place between two letters of a line that is nearest to one so far along.
fn nearest(fonts: &dyn Fonts, font: &Font, line: &str, x: f32) -> usize {
    let stops: Vec<usize> = line
        .char_indices()
        .map(|(i, _)| i)
        .chain([line.len()])
        .collect();
    let reach = |i: usize| fonts.width(font, &line[..stops[i]]);
    let (mut low, mut high) = (0, stops.len() - 1);
    while low < high {
        let middle = low + (high - low) / 2;
        match reach(middle) < x {
            true => low = middle + 1,
            false => high = middle,
        }
    }
    if low > 0 && x - reach(low - 1) < reach(low) - x {
        low -= 1;
    }
    stops[low]
}

/// The lines of a text that keeps its spaces and breaks.
pub fn wrapped(fonts: &dyn Fonts, font: &Font, text: &str, room: f32) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for part in text.split_inclusive('\n') {
        let end = start + part.trim_end_matches(['\n', '\r']).len();
        let mut from = start;
        let mut x = 0.0;
        let mut at = start;
        for word in text[start..end].split_inclusive([' ', '\t', '-']) {
            let bare = word.trim_end();
            if x + fonts.width(font, bare) > room + 0.5 && at > from {
                out.push((from, at));
                (from, x) = (at, 0.0);
            }
            // One word that is wider than all of the room.
            if fonts.width(font, bare) > room + 0.5 {
                let mut w = 0.0;
                let mut buf = [0; 4];
                for (i, c) in word.char_indices() {
                    let one = fonts.width(font, c.encode_utf8(&mut buf));
                    if w + one > room && at + i > from {
                        out.push((from, at + i));
                        from = at + i;
                        w = 0.0;
                    }
                    w += one;
                }
                x = w;
            } else {
                x += fonts.width(font, word);
            }
            at += word.len();
        }
        out.push((from, end));
        start += part.len();
    }
    if text.ends_with('\n') {
        out.push((text.len(), text.len()));
    }
    out
}

/// Between which letters of what is typed in a field a place in view is, as
/// scripts count them. Nothing where the page has no layout of its own, and for
/// fields that show something else than what they hold.
pub fn letter(vm: &mut Vm, n: NodeId, at: (f64, f64)) -> Option<usize> {
    use crate::forms::{self, Type};
    if !field::is_field(page(vm), n) {
        return None;
    }
    crate::layout::own(page(vm))?;
    let p = page(vm);
    let ty = match field::is_area(p, n) {
        true => Type::Text,
        false => forms::input_type(&p.dom, n),
    };
    if ty.is_temporal() {
        return None;
    }
    let (text, start, end) = field::content(page(vm), n);
    let text = text.to_str().to_string();
    let hides = ty == Type::Password;
    let as_shown = |t: &str| match hides {
        true => "\u{2022}".repeat(t.chars().count()),
        false => t.to_owned(),
    };
    let shown = as_shown(&text);
    let has_focus = crate::focus::focused(page(vm)) == Some(n);
    let tip = has_focus.then(|| {
        let before: Vec<u16> = text.encode_utf16().take(start.max(end) as usize).collect();
        as_shown(&String::from_utf16_lossy(&before))
    });
    let found = crate::geometry::ask(vm, |b, p| b.typed_before(p, n, &shown, tip.as_deref(), at));
    let bytes = found.flatten()?;
    let before = shown.get(..bytes)?;
    if hides {
        let letters = before.chars().count();
        return Some(text.chars().take(letters).map(char::len_utf16).sum());
    }
    Some(before.encode_utf16().count())
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use std::rc::Rc;

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.org/", options, net);
        p.read(&format!(
            "<style>body {{ margin: 0 }} input, textarea {{ font: 16px/20px serif; \
             display: block; padding: 0; border: 0; margin: 0; width: 200px }}</style>{html}"
        ));
        p
    }
    fn letters(p: &mut LivePage, places: &[(f64, f64)]) -> Vec<Option<usize>> {
        let all = p.act(|vm| {
            let n = crate::geometry::hit(vm, None, (5.0, 5.0)).expect("a field");
            Ok(places
                .iter()
                .map(|&at| super::letter(vm, n, at))
                .collect::<Vec<_>>())
        });
        all.expect("the page is laid out")
    }

    #[test]
    fn a_place_in_a_field_is_between_two_of_its_letters() {
        let mut p = page_of("<input value='iiiiWWWW'>");
        let all = letters(&mut p, &[(0.0, 10.0), (199.0, 10.0), (-5.0, 10.0)]);
        assert_eq!(all, [Some(0), Some(8), Some(0)]);
        // Letters are not all of the same width.
        let middle = letters(&mut p, &[(24.0, 10.0)])[0];
        assert!(matches!(middle, Some(4..=5)), "{middle:?}");
    }
    #[test]
    fn a_place_in_a_long_text_is_on_the_line_that_is_there() {
        let mut p = page_of("<textarea rows=5>one\ntwo\n\nfour</textarea>");
        let ends = letters(
            &mut p,
            &[(190.0, 5.0), (190.0, 25.0), (190.0, 45.0), (190.0, 90.0)],
        );
        assert_eq!(ends, [Some(3), Some(7), Some(8), Some(13)]);
    }
    #[test]
    fn a_place_in_a_long_text_is_found_where_its_lines_are_moved_to() {
        let mut p = page_of("<textarea rows=5 style='text-align: right'>ii\niiii</textarea>");
        let all = letters(&mut p, &[(100.0, 5.0), (199.5, 5.0), (100.0, 25.0)]);
        assert_eq!(all, [Some(0), Some(2), Some(3)]);
    }
    #[test]
    fn a_line_that_is_not_broken_goes_beyond_the_end_of_the_room() {
        let long = "W".repeat(60);
        let mut p = page_of(&format!(
            "<textarea rows=5 style='white-space: pre'>{long}\nii</textarea>"
        ));
        let all = letters(&mut p, &[(0.0, 5.0), (190.0, 25.0)]);
        assert_eq!(all, [Some(0), Some(63)]);
        let long = "\u{5d0}".repeat(60);
        let mut p = page_of(&format!(
            "<textarea rows=5 style='white-space: pre; direction: rtl'>{long}</textarea>"
        ));
        assert_eq!(letters(&mut p, &[(200.0, 5.0)]), [Some(0)]);
    }
    #[test]
    fn what_a_password_hides_is_counted_as_it_is_and_not_as_it_looks() {
        let mut p = page_of("<input type=password value='a\u{1f600}b'>");
        assert_eq!(letters(&mut p, &[(199.0, 10.0)]), [Some(4)]);
    }
}

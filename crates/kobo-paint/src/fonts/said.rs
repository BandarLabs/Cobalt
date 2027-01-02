//! What a font that is made for formulas says of them: how far their parts
//! stand from each other, and what its signs look like when they grow.

use super::formula::{From, Piece, Shape};
use kobo_flow::sums::Shares;
use kobo_flow::text::Grown;
use rustybuzz::ttf_parser::math::{GlyphAssembly, MathValue};
use rustybuzz::ttf_parser::{Face, GlyphId};
use rustybuzz::{Direction, UnicodeBuffer};

/// The distances that a font tells, or those that fit to what it is like. The
/// height of a small letter is in units of the em.
pub fn shares(face: &Face, x: f32) -> Shares {
    let em = f32::from(face.units_per_em()).max(1.0);
    let part = |v: i16| f32::from(v) / em;
    let Some(c) = face.tables().math.and_then(|t| t.constants) else {
        let line = face.underline_metrics().map(|l| part(l.thickness));
        let line = line.filter(|l| *l > 0.0).unwrap_or(0.05);
        let low = face.subscript_metrics().map_or(0.2, |s| part(s.y_offset));
        let high = face
            .superscript_metrics()
            .map_or(0.35, |s| part(s.y_offset));
        return Shares::of_text(x, line, [low, high]);
    };
    let of = |v: MathValue| part(v.value);
    Shares {
        is_usual: false,
        middle: of(c.axis_height()),
        line: of(c.fraction_rule_thickness()),
        over_up: [
            of(c.fraction_numerator_shift_up()),
            of(c.fraction_numerator_display_style_shift_up()),
        ],
        over_gap: [
            of(c.fraction_numerator_gap_min()),
            of(c.fraction_num_display_style_gap_min()),
        ],
        under_down: [
            of(c.fraction_denominator_shift_down()),
            of(c.fraction_denominator_display_style_shift_down()),
        ],
        under_gap: [
            of(c.fraction_denominator_gap_min()),
            of(c.fraction_denom_display_style_gap_min()),
        ],
        pile_up: [
            of(c.stack_top_shift_up()),
            of(c.stack_top_display_style_shift_up()),
        ],
        pile_down: [
            of(c.stack_bottom_shift_down()),
            of(c.stack_bottom_display_style_shift_down()),
        ],
        pile_gap: [of(c.stack_gap_min()), of(c.stack_display_style_gap_min())],
        low: [of(c.subscript_shift_down()); 2],
        low_top: of(c.subscript_top_max()),
        low_drop: of(c.subscript_baseline_drop_min()),
        high: [
            of(c.superscript_shift_up()),
            of(c.superscript_shift_up()),
            of(c.superscript_shift_up_cramped()),
        ],
        high_bottom: of(c.superscript_bottom_min()),
        high_drop: of(c.superscript_baseline_drop_max()),
        apart: of(c.sub_superscript_gap_min()),
        high_most: of(c.superscript_bottom_max_with_subscript()),
        after: of(c.space_after_script()),
        limit_rise: of(c.upper_limit_baseline_rise_min()),
        limit_over: of(c.upper_limit_gap_min()),
        limit_drop: of(c.lower_limit_baseline_drop_min()),
        limit_under: of(c.lower_limit_gap_min()),
        arrow_up: of(c.stretch_stack_top_shift_up()),
        arrow_over: of(c.stretch_stack_gap_above_min()),
        arrow_down: of(c.stretch_stack_bottom_shift_down()),
        arrow_under: of(c.stretch_stack_gap_below_min()),
        bar_over: of(c.overbar_vertical_gap()),
        bar_above: of(c.overbar_extra_ascender()),
        bar_under: of(c.underbar_vertical_gap()),
        bar_below: of(c.underbar_extra_descender()),
        mark: of(c.accent_base_height()),
        root_line: of(c.radical_rule_thickness()),
        root_gap: [
            of(c.radical_vertical_gap()),
            of(c.radical_display_style_vertical_gap()),
        ],
        root_above: of(c.radical_extra_ascender()),
        root_before: of(c.radical_kern_before_degree()),
        root_after: of(c.radical_kern_after_degree()),
        root_raise: f32::from(c.radical_degree_bottom_raise_percent()) / 100.0,
    }
}

/// Whether a font has signs that grow.
pub fn has_signs(face: &Face) -> bool {
    face.tables().math.is_some_and(|t| t.variants.is_some())
}
/// The shape of a sign on a line that goes from right to left: that of the sign
/// which is its image in a mirror, or another one that the font has for it.
pub fn turned(face: &Face, sign: char) -> Option<GlyphId> {
    let mut text = UnicodeBuffer::new();
    text.add(sign, 0);
    text.set_direction(Direction::RightToLeft);
    let shaped = rustybuzz::shape(&rustybuzz::Face::from_face(face.clone()), &[], text);
    match shaped.glyph_infos() {
        [one] => u16::try_from(one.glyph_id)
            .ok()
            .filter(|g| *g > 0)
            .map(GlyphId),
        _ => None,
    }
}
/// A sign of such a font that is at least so high, or so long; see
/// [`kobo_flow::Fonts::grown`]. The letter itself is one of them. `None` if the
/// font has none that is larger where any will do.
pub fn grown(face: &Face, own: GlyphId, upright: bool, size: f32) -> Option<(Grown, Vec<Piece>)> {
    let math = face.tables().math?;
    let all = math.variants?;
    let em = f32::from(face.units_per_em()).max(1.0);
    let italics = math.glyph_info.and_then(|i| i.italic_corrections);
    let leans = |g: GlyphId| {
        let v = italics.and_then(|i| i.get(g));
        v.map_or(0.0, |v| f32::from(v.value) / em)
    };
    let one = |g: GlyphId| Shape::of(face, g).map(|s| alone(s, upright, leans(g)));
    let is_enough = |g: &Grown, size: f32| {
        let has = if upright { g.high } else { g.wide };
        has >= size - 0.001
    };
    let ways = match upright {
        true => all.vertical_constructions,
        false => all.horizontal_constructions,
    };
    let is_large = size < 0.0;
    let size = match is_large {
        true => f32::from(math.constants?.display_operator_min_height()) / em,
        false => size.min(super::formula::MOST),
    };
    let mut largest = one(own).filter(|_| !is_large);
    if largest.as_ref().is_some_and(|g| is_enough(&g.0, size)) {
        return largest;
    }
    let Some(ways) = ways.get(own) else {
        return largest;
    };
    // The list goes from small to large. Nobody makes it long.
    for v in ways.variants.into_iter().take(64) {
        let Some(g) = one(v.variant_glyph) else {
            continue;
        };
        if is_enough(&g.0, size) {
            return Some(g);
        }
        largest = Some(g);
    }
    let made = ways.assembly.and_then(|a| {
        let over = f32::from(all.min_connector_overlap) / em;
        assembled(face, &a, em, over, upright, size)
    });
    made.or(largest)
}

fn alone(s: Shape, upright: bool, lean: f32) -> (Grown, Vec<Piece>) {
    // One that lies along the line goes from one end to the other.
    let (wide, x) = match upright {
        true => (s.wide, 0.0),
        false => (s.right - s.left, -s.left),
    };
    let grown = Grown {
        wide,
        high: s.high(),
        up: s.top,
        lean: 0.0,
        tuck: if upright { lean.max(0.0) } else { 0.0 },
    };
    (grown, vec![at(s, x, s.top)])
}
fn at(s: Shape, x: f32, y: f32) -> Piece {
    Piece {
        from: From::Own,
        glyph: s.glyph,
        scale: 1.0,
        at: [x, y],
    }
}

/// One part of a sign that is put together, and how far it may lie over those
/// before and after it.
struct Part {
    shape: Shape,
    is_more: bool,
    start: f32,
    end: f32,
    long: f32,
}
/// Puts a sign together, with as many of the pieces that may come again as it
/// takes to be at least of that size.
fn assembled(
    face: &Face,
    a: &GlyphAssembly,
    em: f32,
    least_over: f32,
    upright: bool,
    size: f32,
) -> Option<(Grown, Vec<Piece>)> {
    /// Nobody makes a sign of more pieces than this.
    const PIECES: usize = 2000;
    let part = |x: u16| f32::from(x) / em;
    let mut parts = Vec::new();
    for p in a.parts.into_iter().take(32) {
        parts.push(Part {
            shape: Shape::of(face, p.glyph_id)?,
            is_more: p.part_flags.extender(),
            start: part(p.start_connector_length),
            end: part(p.end_connector_length),
            long: part(p.full_advance),
        });
    }
    // How long they are with the least that goes over, and how often those come
    // that may come again.
    let long = |more: bool| -> (f32, usize) {
        let own = parts.iter().filter(|p| p.is_more == more);
        own.fold((0.0, 0), |s, p| (s.0 + p.long, s.1 + 1))
    };
    let ((fixed, few), (each, many)) = (long(false), long(true));
    let step = each - many as f32 * least_over;
    let short = size - (fixed - few.saturating_sub(1) as f32 * least_over);
    let times = match (many > 0 && step > 0.0, few) {
        (false, _) => usize::from(many > 0),
        // With nothing else, one less goes over.
        (true, 0) => (((size - least_over) / step).ceil().max(1.0)) as usize,
        (true, _) => ((short / step).ceil().max(0.0)) as usize,
    };
    let times = times.min(PIECES / many.max(1));
    let list: Vec<&Part> = parts
        .iter()
        .flat_map(|p| std::iter::repeat_n(p, if p.is_more { times } else { 1 }))
        .collect();
    if list.is_empty() {
        return None;
    }
    // What is too long goes over more, as far as every piece allows that.
    let gaps = list.len() - 1;
    let whole = fixed + each * times as f32;
    let most = list
        .windows(2)
        .map(|w| w[0].end.min(w[1].start).min(w[0].long).min(w[1].long))
        .fold(f32::INFINITY, f32::min);
    let over = match gaps {
        0 => 0.0,
        n => ((whole - size) / n as f32)
            .min(most)
            .max(least_over.min(most)),
    };
    let total = whole - over * gaps as f32;
    let shapes = || list.iter().map(|p| p.shape);
    let mut out = Vec::with_capacity(list.len());
    let lean = f32::from(a.italics_correction.value) / em;
    let grown = match upright {
        true => {
            // They are listed from below.
            let mut from = total;
            for p in &list {
                from -= p.long;
                out.push(at(p.shape, 0.0, from + p.shape.top));
                from += over;
            }
            Grown {
                wide: shapes().map(|s| s.wide).fold(0.0, f32::max),
                high: total,
                up: total,
                lean: 0.0,
                tuck: lean.max(0.0),
            }
        }
        false => {
            let top = shapes().map(|s| s.top).fold(f32::MIN, f32::max);
            let bottom = shapes().map(|s| s.bottom).fold(f32::MAX, f32::min);
            let mut x = 0.0;
            for p in &list {
                out.push(at(p.shape, x - p.shape.left, top));
                x += p.long - over;
            }
            Grown {
                wide: total,
                high: top - bottom,
                up: top,
                ..Grown::default()
            }
        }
    };
    Some((grown, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(all: &[i32]) -> Vec<u8> {
        let two = |x: &i32| (*x as u16).to_be_bytes();
        all.iter().flat_map(two).collect()
    }
    /// A shape that is a box.
    fn square(wide: i32, bottom: i32, top: i32) -> Vec<u8> {
        let high = top - bottom;
        let mut all = words(&[1, 0, bottom, wide, top, 3, 0]);
        all.extend([1; 4]);
        all.extend(words(&[0, wide, 0, -wide, bottom, 0, high, 0]));
        all
    }
    /// A small font with a table for formulas, in which every distance is
    /// another one: the first is 100 thousandths, the next one more.
    ///
    /// Its bracket is 600 high. There is one of 1200, and larger ones are made
    /// of a foot, as many pieces of 500 as it takes, and a head.
    fn font(has_table: bool) -> Vec<u8> {
        let shapes = [(400, -100, 500), (500, -300, 900), (300, 0, 500)];
        let shapes = [(100, 0, 100)].into_iter().chain(shapes);
        let (mut glyf, mut loca, mut hmtx) = (Vec::new(), vec![0], Vec::new());
        for (wide, bottom, top) in shapes {
            glyf.extend(square(wide, bottom, top));
            loca.push(glyf.len() as i32 / 2);
            hmtx.extend(words(&[wide, 0]));
        }
        let head = words(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0]);
        let head = [head, words(&[0, -300, 500, 900, 0, 8, 2, 0, 0])].concat();
        let hhea = words(&[1, 0, 900, -300, 0, 500, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4]);
        let maxp = words(&[0, 0x5000, 4]);
        // One group of one letter.
        let cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 28, 0, 0, 0, 1]);
        let cmap = [cmap, words(&[0, 0x28, 0, 0x28, 0, 1])].concat();
        let constants: Vec<i32> = [80, 60, 1500, 1000]
            .into_iter()
            .chain((0..51).flat_map(|i| [100 + i, 0]))
            .chain([60])
            .collect();
        let from = 10 + 2 * constants.len() as i32;
        let math = words(&[1, 0, 10, 0, from]);
        // How far pieces lie over each other at least, which signs there are,
        // and for the only one where its sizes and its pieces are.
        let variants = [50, 12, 0, 1, 0, 18, 1, 1, 1];
        let sizes = [12, 2, 1, 600, 2, 1200];
        let pieces = [
            0, 0, 3, 3, 0, 100, 500, 0, 3, 100, 100, 500, 1, 3, 100, 0, 500, 0,
        ];
        let math = [
            math,
            words(&constants),
            words(&variants),
            words(&sizes),
            words(&pieces),
        ];
        let mut tables = vec![
            (*b"cmap", cmap),
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"loca", words(&loca)),
            (*b"maxp", maxp),
        ];
        if has_table {
            tables.insert(0, (*b"MATH", math.concat()));
        }
        let mut out = words(&[1, 0, tables.len() as i32, 0, 0, 0]);
        let mut at = out.len() + 16 * tables.len();
        for (tag, t) in &tables {
            out.extend(tag);
            for x in [0, at as u32, t.len() as u32] {
                out.extend(x.to_be_bytes());
            }
            at += t.len();
        }
        out.extend(tables.into_iter().flat_map(|t| t.1));
        out
    }

    #[test]
    fn a_font_for_formulas_says_how_far_the_parts_stand_from_each_other() {
        let bytes = font(true);
        let face = Face::parse(&bytes, 0).expect("a font");
        let s = shares(&face, 0.5);
        assert!(!s.is_usual);
        assert_eq!([s.middle, s.mark, s.low[0]], [0.101, 0.102, 0.104]);
        assert_eq!([s.high[0], s.high[2]], [0.107, 0.108]);
        assert_eq!([s.over_up, s.under_down], [[0.128, 0.129], [0.13, 0.131]]);
        assert_eq!([s.line, s.root_raise], [0.134, 0.6]);
        // Any other one says how thick its lines are at most, and the rest goes
        // by the height of its letters.
        let bytes = font(false);
        let face = Face::parse(&bytes, 0).expect("a font");
        assert_eq!(shares(&face, 0.5), Shares::of_text(0.5, 0.05, [0.2, 0.35]));
        assert!(!has_signs(&face));
    }
    #[test]
    fn a_sign_of_a_font_for_formulas_grows_as_that_says() {
        let bytes = font(true);
        let face = Face::parse(&bytes, 0).expect("a font");
        assert!(has_signs(&face));
        let of = |c| face.glyph_index(c).expect("a letter");
        let high = |size| grown(&face, of('('), true, size).expect("a bracket");
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        let (g, own) = high(0.5);
        assert!(near(g.high, 0.6) && own.len() == 1 && own[0].glyph == 1);
        // As large as the font wants large signs to be.
        for size in [1.1, -1.0] {
            let (g, one) = high(size);
            assert!(near(g.high, 1.2) && near(g.up, 0.9) && one[0].glyph == 2);
        }
        // Three pieces are 1400 at most, so they lie over each other somewhat.
        let (g, all) = high(1.35);
        assert_eq!(all.len(), 3);
        assert!(near(g.high, 1.35) && near(g.wide, 0.3), "{g:?}");
        // Four of them would be 1850.
        let (g, all) = high(1.7);
        assert!(all.len() == 4 && near(g.high, 1.7), "{g:?}");
        let (g, all) = high(f32::INFINITY);
        assert!(g.high >= 399.0 && all.len() < 2100);
        // It does not lie down, and nobody else grows.
        assert!(grown(&face, of('('), false, 3.0).is_some_and(|g| g.1.len() == 1));
    }
}

//! Reads drawings, and paints them in no more room than there is.
//!
//! A drawing of a few bytes can ask for any amount of it: a pattern whose tile
//! is as large as it likes, layers inside of layers, a picture of a million
//! rows. So all of that is counted before anything is painted.

use crate::careful::or_none;
use crate::raster::Area;
use resvg::tiny_skia::{FilterQuality, IntRect, Pixmap, PixmapPaint, Transform};
use resvg::usvg::filter::{CompositeOperator, Filter, Kind};
use resvg::usvg::fontdb::{Database, Source};
use resvg::usvg::{Group, ImageKind, Node, NonZeroRect, Options, Paint, Tree};
use std::sync::Arc;

/// So many bytes one drawing may take while it is painted.
const ROOM: f32 = (24 << 20) as f32;
/// So many things it may paint, those in a pattern counted wherever that is
/// used.
const MANY: usize = 200_000;

/// So many times its effects may look at a pixel. The library goes through all
/// pixels around one again for the next, which has no end where the radius is
/// large.
const LOOKS: f32 = 2e8;
/// The painting library loses count of places further out than this, in
/// pixels, and ends the program over it.
const FAR: f32 = 3e5;
/// What becomes a whole number there may be this large, so that some of them
/// can still be added up.
const WHOLE: f32 = 5e8;
/// A blur that is still this many pixels wide on a smaller picture looks the
/// same once that is made larger again.
const STILL_SOFT: f32 = 6.0;
/// A blur of so many pixels leaves nothing to be seen.
const SOFT: f32 = 1e5;
/// A picture in a drawing has no more bytes than this when it is decoded.
const PICTURE: f32 = (8 << 20) as f32;

/// How many times longer a line gets by a transform at most.
fn grows(t: Transform) -> f32 {
    t.sx.hypot(t.ky).max(t.kx.hypot(t.sy))
}
/// How far from the corner a part of a drawing gets to, in pixels. This never
/// is less than it, and no number for ends that are none.
fn reach([left, top, right, bottom]: [f32; 4], t: Transform) -> f32 {
    let x = left.abs().max(right.abs());
    let y = top.abs().max(bottom.abs());
    let across = t.sx.abs() * x + t.kx.abs() * y + t.tx.abs();
    let down = t.ky.abs() * x + t.sy.abs() * y + t.ty.abs();
    if across.is_nan() {
        across
    } else {
        down.max(across)
    }
}
/// Whether it is a number and no larger than that.
fn within(n: f32, most: f32) -> bool {
    n <= most
}
/// The bytes of so many pixels.
fn bytes(w: f32, h: f32) -> f32 {
    w * h * 4.0
}
/// A group that is still to be looked at.
struct Within<'a> {
    group: &'a Group,
    /// The bytes of all layers around it.
    over: f32,
    /// Where its own numbers are painted.
    to: Transform,
    /// The bytes of what it is painted on.
    canvas: f32,
}
/// How often an effect looks at a pixel for each that it makes, where the
/// layer has so many of them.
fn looks(kind: &Kind, grown: f32, pixels: f32) -> f32 {
    match kind {
        Kind::Morphology(m) => {
            let around = |r: f32| r * grown * 2.0 + 1.0;
            (around(m.radius_x().get()) * around(m.radius_y().get())).min(pixels)
        }
        Kind::ConvolveMatrix(c) => (c.matrix().columns() * c.matrix().rows()) as f32,
        Kind::Turbulence(t) => t.num_octaves() as f32 * 16.0,
        _ => 4.0,
    }
}
/// The bytes of a picture that a filter makes itself. The library cuts the
/// layer an effect works on, but not the region it makes new pictures for.
fn made(filter: &Filter, to: Transform) -> f32 {
    let works_on_the_layer = |k: &Kind| {
        matches!(
            k,
            Kind::GaussianBlur(_)
                | Kind::DropShadow(_)
                | Kind::Offset(_)
                | Kind::ColorMatrix(_)
                | Kind::ComponentTransfer(_)
                | Kind::ConvolveMatrix(_)
                | Kind::Morphology(_)
        )
    };
    let mut kinds = filter.primitives().iter().map(|p| p.kind());
    if kinds.all(works_on_the_layer) {
        return 0.0;
    }
    let [w, h] = [filter.rect().width(), filter.rect().height()];
    bytes(
        to.sx.abs() * w + to.kx.abs() * h + 4.0,
        to.ky.abs() * w + to.sy.abs() * h + 4.0,
    )
}
/// Whether the whole numbers the library makes for an effect are ones it can
/// go on counting with. The layer ends `out` away from the corner in its own
/// numbers, and is painted so many times larger.
fn is_countable(kind: &Kind, out: f32, by: f32) -> bool {
    let is_soft = |x: f32, y: f32| within(x.max(y) * by, SOFT);
    let is_near = |x: f32, y: f32| within((x.abs() + y.abs()) * by, WHOLE);
    match kind {
        Kind::Turbulence(t) => {
            let often = t.base_frequency_x().get().max(t.base_frequency_y().get());
            // Its places are whole numbers, twice as many each time.
            let last = out * often * (t.num_octaves().min(99) as f32).exp2();
            within(last, WHOLE)
        }
        Kind::Offset(o) => is_near(o.dx(), o.dy()),
        Kind::DropShadow(d) => {
            is_near(d.dx(), d.dy()) && is_soft(d.std_dev_x().get(), d.std_dev_y().get())
        }
        Kind::GaussianBlur(b) => is_soft(b.std_dev_x().get(), b.std_dev_y().get()),
        Kind::Morphology(m) => is_near(m.radius_x().get(), m.radius_y().get()),
        _ => true,
    }
}
/// Whether all layers that are open at once fit into the room, painted there
/// on a picture of so many bytes, and whether its effects are done
/// within reason. Not if a shape goes further out than the library counts.
/// `None` if there is something that cannot be painted at any size.
fn fits(tree: &Tree, to: Transform, canvas: f32) -> Option<bool> {
    let mut most = canvas;
    let mut looked = 0.0;
    let mut left = MANY;
    let mut work = vec![Within {
        group: tree.root(),
        over: canvas,
        to,
        canvas,
    }];
    while let Some(Within {
        group: g,
        over,
        to,
        canvas,
    }) = work.pop()
    {
        let mut deep = over;
        let grown = grows(to);
        // Where what belongs to the group is painted.
        let own_to = to.pre_concat(g.abs_transform());
        let by = grows(own_to);
        let copies = g.filters().iter().map(|f| f.primitives().len() + 3);
        let copies: usize = copies.sum::<usize>()
            + if g.clip_path().is_some() { 2 } else { 0 }
            + if g.mask().is_some() { 2 } else { 0 };
        if copies > 0 || g.should_isolate() {
            // The library cuts a layer to five times what it is painted on.
            let r = g.abs_layer_bounding_box();
            let own = bytes(r.width() * grown + 4.0, r.height() * grown + 4.0);
            let own = own.min(canvas * 25.0);
            let regions = g.filters().iter().map(|f| made(f, own_to));
            let own = regions.fold(own, f32::max);
            deep += own * (1 + copies) as f32;
            let r = g.layer_bounding_box();
            let out = [r.left(), r.top(), r.right(), r.bottom()].map(f32::abs);
            let out = out.into_iter().fold(0.0, f32::max);
            let ends = |r: NonZeroRect| [r.left(), r.top(), r.right(), r.bottom()];
            if !within(reach(ends(r), own_to), WHOLE) {
                return None;
            }
            for f in g.filters() {
                if !within(reach(ends(f.rect()), own_to), FAR) {
                    return None;
                }
            }
            for p in g.filters().iter().flat_map(|f| f.primitives()) {
                let is_near = within(reach(ends(p.rect()), own_to), WHOLE);
                if !is_near || !is_countable(p.kind(), out, by) {
                    return None;
                }
                looked += own / 4.0 * looks(p.kind(), by, own / 4.0);
            }
        }
        // One that is no number is too much as well.
        if deep.is_nan() {
            return None;
        }
        most = most.max(deep);
        let mut inner = |group, over, to, canvas| {
            work.push(Within {
                group,
                over,
                to,
                canvas,
            });
        };
        if let Some(c) = g.clip_path() {
            inner(c.root(), deep, own_to, canvas);
        }
        if let Some(m) = g.mask() {
            inner(m.root(), deep, own_to, canvas);
        }
        for f in g.filters() {
            for p in f.primitives() {
                if let Kind::Image(i) = p.kind() {
                    inner(i.root(), deep, own_to, canvas);
                }
            }
        }
        for n in g.children() {
            left = left.checked_sub(1)?;
            match n {
                Node::Group(g) => inner(g, deep, to, canvas),
                Node::Path(p) => {
                    let r = p.abs_stroke_bounding_box();
                    let far = reach([r.left(), r.top(), r.right(), r.bottom()], to);
                    if !within(far, FAR) {
                        // It may get there on a smaller picture.
                        return far.is_finite().then_some(false);
                    }
                    let paints = [p.fill().map(|f| f.paint()), p.stroke().map(|s| s.paint())];
                    for paint in paints.into_iter().flatten() {
                        let Paint::Pattern(t) = paint else { continue };
                        let r = t.rect();
                        let by = grown * grows(p.abs_transform()) * grows(t.transform());
                        let tile = bytes(r.width() * by, r.height() * by);
                        let all = deep + tile;
                        if all.is_nan() {
                            return None;
                        }
                        most = most.max(all);
                        inner(t.root(), all, Transform::from_scale(by, by), tile);
                    }
                }
                Node::Image(i) => match i.kind() {
                    ImageKind::SVG(t) => {
                        let to = to.pre_concat(i.abs_transform());
                        inner(t.root(), deep + canvas, to, canvas)
                    }
                    _ => {
                        let s = i.size();
                        let own = bytes(s.width(), s.height());
                        if own.is_nan() || own > PICTURE {
                            return None;
                        }
                        most = most.max(deep + own);
                    }
                },
                Node::Text(t) => inner(t.flattened(), deep, to, canvas),
            }
        }
    }
    Some(most <= ROOM && looked <= LOOKS)
}
/// The least blur, in pixels, that all of a drawing has gone through last.
/// Nothing for one that has anything sharp in it.
fn softness(tree: &Tree, to: Transform) -> f32 {
    let size = tree.size();
    let mut least = f32::INFINITY;
    for n in tree.root().children() {
        let Node::Group(g) = n else { return 0.0 };
        let last = g.filters().last();
        let Some((f, Kind::GaussianBlur(b))) =
            last.and_then(|f| Some((f, f.primitives().last()?.kind())))
        else {
            return 0.0;
        };
        let to = to.pre_concat(g.abs_transform());
        // The end of its region would be a sharp line.
        let (x, y) = (size.width() + 0.01, size.height() + 0.01);
        let is_whole = f.rect().transform(g.abs_transform()).is_some_and(|r| {
            r.left() <= 0.01 && r.top() <= 0.01 && r.right() >= x - 0.02 && r.bottom() >= y - 0.02
        });
        if !is_whole || g.clip_path().is_some() || g.mask().is_some() || to.has_skew() {
            return 0.0;
        }
        let across = b.std_dev_x().get() * to.sx.abs();
        let down = b.std_dev_y().get() * to.sy.abs();
        least = least.min(across).min(down);
    }
    if least.is_finite() {
        least
    } else {
        0.0
    }
}
/// Whether an effect ends the program when the picture it works on is not
/// exactly as large as the region of its filter.
fn is_strict(kind: &Kind) -> bool {
    match kind {
        Kind::Composite(c) => matches!(c.operator(), CompositeOperator::Arithmetic { .. }),
        Kind::DisplacementMap(_) | Kind::DiffuseLighting(_) | Kind::SpecularLighting(_) => true,
        _ => false,
    }
}
/// Whether the layers with such effects come out as large as the regions of
/// their filters. The library works out the one apart from the other, so where
/// a layer is cut, or a sum is rounded another way, they are not the same. This
/// goes through the same sums as it does.
fn regions_agree(tree: &Tree, to: Transform, [w, h]: [u32; 2]) -> bool {
    let (wide, high) = (w as i32, h as i32);
    let Some(all) = IntRect::from_ltrb(-2 * wide, -2 * high, 3 * wide, 3 * high) else {
        return false;
    };
    // Without a transform it is not known how it will be painted.
    let mut work: Vec<(&Group, Option<Transform>)> = vec![(tree.root(), Some(to))];
    while let Some((g, to)) = work.pop() {
        let mut to = to;
        // The one on top is painted without a look at its own transform.
        if !std::ptr::eq(g, tree.root()) {
            to = to.map(|t| t.pre_concat(g.transform()));
        }
        let strict = |f: &Arc<Filter>| f.primitives().iter().any(|p| is_strict(p.kind()));
        if g.should_isolate() && !std::ptr::eq(g, tree.root()) {
            let strict = g.filters().iter().any(strict);
            let of_layer = to.and_then(|t| {
                let r = g.layer_bounding_box().transform(t)?;
                let mut cut = r.to_int_rect();
                if g.filters().is_empty() {
                    let [x, y] = [cut.x().saturating_sub(2), cut.y().saturating_sub(2)];
                    let [w, h] =
                        [r.width(), r.height()].map(|x| (x.ceil() as u32).saturating_add(4));
                    cut = IntRect::from_xywh(x, y, w, h)?;
                }
                let cut = IntRect::from_ltrb(
                    cut.left().max(all.left()),
                    cut.top().max(all.top()),
                    cut.right().min(all.right()),
                    cut.bottom().min(all.bottom()),
                )?;
                let dx = r.x() - (r.x() - cut.x() as f32);
                let dy = r.y() - (r.y() - cut.y() as f32);
                Some((cut, Transform::from_translate(-dx, -dy).pre_concat(t)))
            });
            match of_layer {
                // Nothing of it is painted.
                None if to.is_some() => continue,
                None if strict => return false,
                None => {}
                Some((cut, t)) => {
                    let agrees = |f: &Arc<Filter>| {
                        let own = f.rect().transform(t).map(|r| r.to_int_rect());
                        own.is_none_or(|o| (o.width(), o.height()) == (cut.width(), cut.height()))
                    };
                    if strict && !g.filters().iter().all(agrees) {
                        return false;
                    }
                    to = Some(t);
                }
            }
        }
        if let Some(m) = g.mask() {
            work.push((m.root(), None));
        }
        for f in g.filters() {
            for p in f.primitives() {
                if let Kind::Image(i) = p.kind() {
                    work.push((i.root(), None));
                }
            }
        }
        for n in g.children() {
            match n {
                Node::Group(g) => work.push((g, to)),
                Node::Path(p) => {
                    let paints = [p.fill().map(|f| f.paint()), p.stroke().map(|s| s.paint())];
                    for paint in paints.into_iter().flatten() {
                        if let Paint::Pattern(t) = paint {
                            work.push((t.root(), None));
                        }
                    }
                }
                Node::Image(i) => {
                    if let ImageKind::SVG(t) = i.kind() {
                        work.push((t.root(), None));
                    }
                }
                Node::Text(t) => work.push((t.flattened(), to)),
            }
        }
    }
    true
}
/// A drawing's file as it is painted from, if it can be read.
pub fn read(svg: &str) -> Option<Tree> {
    or_none(|| tree_of(svg))
}
fn tree_of(svg: &str) -> Option<Tree> {
    thread_local! {
        static BARE: Options<'static> = bare();
        static LETTERS: Options<'static> = with_letters();
    }
    let svg = crate::drawing::tame(svg);
    // Few drawings have words, and looking through the fonts takes a while.
    let options = if svg.contains("<text") {
        &LETTERS
    } else {
        &BARE
    };
    options.with(|options| Tree::from_str(&svg, options).ok())
}
/// Without a way to the files of the device: the library would open whatever
/// path a page names as a picture. What a picture is has to be all in its
/// address.
fn bare() -> Options<'static> {
    let mut options = Options::default();
    let to_pictures = &mut options.image_href_resolver;
    to_pictures.resolve_string = Box::new(|_, _| None);
    to_pictures.resolve_data = Box::new(|_, file, options| picture(file, &options.fontdb));
    options
}
/// A picture by its first bytes, whatever its address says it is. A packed
/// drawing is none, as nobody knows how large it gets.
fn picture(file: Arc<Vec<u8>>, fonts: &Arc<Database>) -> Option<ImageKind> {
    if file.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(ImageKind::PNG(file));
    }
    if file.starts_with(b"\xff\xd8\xff") {
        return Some(ImageKind::JPEG(file));
    }
    if file.starts_with(b"GIF8") {
        return Some(ImageKind::GIF(file));
    }
    if file.starts_with(b"RIFF") && file.get(8..12) == Some(b"WEBP") {
        return Some(ImageKind::WEBP(file));
    }
    let text = std::str::from_utf8(&file).ok()?;
    let is_drawing = text.trim_start_matches('\u{feff}').trim_start();
    if !is_drawing.starts_with('<') {
        return None;
    }
    // A drawing in a drawing has no pictures of its own at all.
    let mut options = Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    options.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    options.fontdb = fonts.clone();
    let tree = Tree::from_str(&crate::drawing::tame(text), &options).ok()?;
    Some(ImageKind::SVG(tree))
}
fn with_letters() -> Options<'static> {
    let mut options = bare();
    let fonts = options.fontdb_mut();
    for f in &crate::fonts::bundled::FILES {
        fonts.load_font_source(Source::Binary(Arc::new(f.bytes)));
    }
    fonts.set_sans_serif_family("Liberation Sans");
    fonts.set_serif_family("Literata");
    fonts.set_monospace_family("DejaVu Sans Mono");
    options.font_family = "Liberation Sans".into();
    options
}
/// The pixels of `part` of a drawing that is `size` large.
pub fn paint(tree: &Tree, size: [u32; 2], part: Area) -> Option<Vec<u8>> {
    or_none(|| {
        let (more, scale) = with_room(tree, size, part);
        let all = painted(tree, scale, more)?;
        if more == part {
            return Some(all);
        }
        let row = more.width() * 4;
        let from = (part.left - more.left) as usize * 4;
        let rows = all.chunks_exact(row).skip((part.top - more.top) as usize);
        let own = rows
            .take(part.height())
            .map(|r| &r[from..from + part.width() * 4]);
        Some(own.collect::<Vec<_>>().concat())
    })
}
fn at_part(scale: Transform, part: Area) -> Transform {
    scale.post_translate(-part.left as f32, -part.top as f32)
}
/// The part, or a larger one that begins there. The library cuts all layers to
/// five times what it paints on, and the last few rows of a high drawing would
/// have none with effects in them that do not stand such a cut.
///
/// Where a region ends right between two pixels the library may count one more
/// for its effects than for its layer. As large as a hair more or less of it
/// ends elsewhere, which nobody sees, while one that is painted at half its size
/// is soft, and a line of one pixel in it becomes a strip of three.
///
/// A larger part has to fit in the room of one drawing. Beside a few rows of
/// one that a page has made as high as a mountain it would not fit in any.
fn with_room(tree: &Tree, size: [u32; 2], part: Area) -> (Area, Transform) {
    const HAIRS: [f32; 7] = [1.0, 1.0001, 0.9999, 1.0003, 0.9997, 1.0006, 0.9994];
    let own = tree.size();
    let [w, h] = size.map(|x| x as f32);
    let scale = Transform::from_scale(w / own.width(), h / own.height());
    let agrees = |scale: Transform, a: Area| {
        let size = [a.width() as u32, a.height() as u32];
        regions_agree(tree, at_part(scale, a), size)
    };
    if agrees(scale, part) {
        return (part, scale);
    }
    // Two parts before it and three from there on, and some more for what
    // reaches out of the drawing.
    let enough = |from: i32, to: i32, all: u32| {
        let all = i64::from(all);
        let (before, after) = (i64::from(from).max(0), (all - i64::from(from)).max(0));
        let least = (before / 2).max(after / 3) + all / 8 + 8;
        from + i32::try_from(least).unwrap_or(0).max(to - from)
    };
    let more = Area::new(
        part.left,
        part.top,
        enough(part.left, part.right, size[0]),
        enough(part.top, part.bottom, size[1]),
    );
    let has_room = bytes(more.width() as f32, more.height() as f32) <= ROOM;
    let more = has_room.then_some(more);
    for by in HAIRS {
        let scale = scale.post_scale(by, by);
        let mut either = [Some(part), more].into_iter().flatten();
        if let Some(a) = either.find(|&a| agrees(scale, a)) {
            return (a, scale);
        }
    }
    (part, scale)
}
fn painted(tree: &Tree, scale: Transform, part: Area) -> Option<Vec<u8>> {
    let (width, height) = (part.width() as u32, part.height() as u32);
    let to = at_part(scale, part);
    let canvas = bytes(width as f32, height as f32);
    let mut out = Pixmap::new(width, height)?;
    let soft = softness(tree, scale);
    if soft < STILL_SOFT * 2.0
        && fits(tree, scale, canvas)?
        && regions_agree(tree, to, [width, height])
    {
        resvg::render(tree, to, &mut out.as_mut());
        return Some(out.take());
    }
    // What needs more room than there is gets it by being painted smaller,
    // which leaves it soft but whole. One that is soft anyway loses nothing,
    // and to blur all of its pixels takes seconds on a slow device.
    for less in [2, 4, 8].into_iter().filter(|less| {
        let next = less * 2;
        next > 8 || soft < STILL_SOFT * next as f32
    }) {
        let by = 1.0 / less as f32;
        let (w, h) = (width.div_ceil(less), height.div_ceil(less));
        let to = to.post_scale(by, by);
        if !fits(tree, scale.post_scale(by, by), bytes(w as f32, h as f32))?
            || !regions_agree(tree, to, [w, h])
        {
            continue;
        }
        let mut small = Pixmap::new(w, h)?;
        resvg::render(tree, to, &mut small.as_mut());
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        let back = Transform::from_scale(less as f32, less as f32);
        out.draw_pixmap(0, 0, small.as_ref(), &paint, back, None);
        return Some(out.take());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::trials;

    fn drawn(inner: &str, size: [u32; 2]) -> Option<Vec<u8>> {
        let svg =
            format!("<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>{inner}</svg>");
        let tree = Tree::from_str(&svg, &Options::default()).expect("a drawing");
        let [w, h] = size.map(|x| x.min(300) as i32);
        paint(&tree, size, Area::new(0, 0, w, h))
    }

    #[test]
    fn a_part_of_a_drawing_with_effects_is_as_sharp_as_the_whole() {
        let tiles = [(54, 174, 't'), (174, 294, 'u')].map(|(x, y, id)| {
            format!(
                "<filter id='{id}' x='{x}' y='{}' width='108' height='114' \
                 filterUnits='userSpaceOnUse'><feOffset dy='-1'/>\
                 <feComposite in2='SourceAlpha' operator='arithmetic' k2='-1' k3='1'/>\
                 <feBlend in2='SourceGraphic'/></filter><g filter='url(#{id})'>\
                 <rect x='{x}' y='{y}' width='108' height='108' rx='10'/></g>",
                y - 4
            )
        });
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='576' height='576'>{}</svg>",
            tiles.concat()
        );
        let tree = read(&svg).expect("a drawing");
        for size in 1150..1190 {
            for top in [0, size / 3, size / 2] {
                let part = Area::new(0, top, size, size * 3 / 4);
                let (a, scale) = with_room(&tree, [size as u32; 2], part);
                let own = [a.width() as u32, a.height() as u32];
                assert!(regions_agree(&tree, at_part(scale, a), own), "{size} {top}");
            }
        }
    }
    #[test]
    fn a_part_of_an_endless_drawing_takes_no_more_room_than_a_drawing_may() {
        let tree = read(
            "<svg xmlns='http://www.w3.org/2000/svg' width='90' height='90'>\
             <filter id='f'><feFlood result='a'/><feComposite in='SourceGraphic' in2='a' \
             operator='arithmetic' k2='1'/></filter>\
             <rect width='90' height='90' filter='url(#f)'/></svg>",
        )
        .expect("a drawing");
        for size in [3000, 30_000, 300_000] {
            for from in [0, size / 2, size - 90] {
                let part = Area::new(from, from, from + 90, from + 90);
                let (a, _) = with_room(&tree, [size as u32; 2], part);
                let room = bytes(a.width() as f32, a.height() as f32);
                assert!(room <= ROOM, "{size} from {from}: {room} bytes");
            }
        }
    }
    #[test]
    fn what_is_too_far_out_to_be_counted_is_painted_softer_and_in_its_place() {
        let tree = read(
            "<svg xmlns='http://www.w3.org/2000/svg' width='2000' height='1'>\
             <rect width='2000' height='1' fill='#00f'/>\
             <rect x='1000' width='1' height='1' fill='#f00'/></svg>",
        )
        .expect("a drawing");
        for by in [100, 200, 800] {
            let at = 1000 * by;
            let part = Area::new(at - 50, 0, at + 150, 20);
            let all = paint(&tree, [2000 * by as u32, by as u32], part).expect("it is painted");
            let red = |x: usize| all[(10 * 200 + x) * 4];
            assert_eq!([red(30), red(70), red(130)], [0, 255, 255]);
        }
    }
    #[test]
    fn a_drawing_in_another_may_reach_past_its_own_box() {
        let at = |overflow: &str| {
            let inner = format!(
                "<svg x='4' y='4' width='2' height='2' overflow='{overflow}'>\
                 <rect x='-3' width='8' height='2'/></svg>"
            );
            let all = drawn(&inner, [10, 10]).expect("it is painted");
            [2, 5].map(|x| all[(5 * 10 + x) * 4 + 3])
        };
        assert_eq!(at("visible"), [255; 2]);
        assert_eq!(at("hidden"), [0, 255]);
    }
    #[test]
    fn words_in_a_drawing_are_painted() {
        let tree = read(
            "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'>\
             <text y='15'>Word</text></svg>",
        );
        let pixels = paint(&tree.unwrap(), [40, 20], Area::new(0, 0, 40, 20)).unwrap();
        assert!(pixels.chunks(4).any(|p| p[3] > 200));
    }
    /// A black picture of one pixel.
    const DOT: &str = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAAAAACwAAAAAAQABAAACAkQBADs=";
    fn shows(svg: &str, options: &Options) -> bool {
        let tree = Tree::from_str(svg, options).expect("a drawing");
        let pixels = paint(&tree, [9, 9], Area::new(0, 0, 9, 9)).expect("it is painted");
        pixels.chunks(4).any(|p| p[3] > 200)
    }
    fn with_picture(address: &str) -> String {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>\
             <image width='9' height='9' href='{address}'/></svg>"
        )
    }
    fn packed(kind: &str, file: &str) -> String {
        let hex = file.bytes().map(|b| format!("%{b:02x}"));
        format!("data:{kind},{}", hex.collect::<Vec<_>>().concat())
    }
    #[test]
    fn no_drawing_has_a_file_of_the_device_opened() {
        let name = format!("kobo-paint-{}.svg", std::process::id());
        let path = std::env::temp_dir().join(name);
        let black = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>\
                     <rect width='9' height='9'/></svg>";
        std::fs::write(&path, black).unwrap();
        let path = path.to_str().unwrap();
        let ways = [path.to_string(), format!("file://{path}")];
        let mut opened = Vec::new();
        // The library would open it, or this test would say nothing.
        let usual = shows(&with_picture(path), &Options::default());
        for way in &ways {
            let plain = with_picture(way);
            let inner = with_picture(&packed("image/svg+xml", &plain));
            let text = with_picture(&packed("text/plain", &plain));
            let filter = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><filter id='f'>\
                 <feImage href='{way}'/></filter><rect width='9' height='9' filter='url(#f)'/></svg>"
            );
            for svg in [plain, inner, text, filter] {
                for options in [bare(), with_letters()] {
                    opened.push(shows(&svg, &options));
                }
            }
        }
        std::fs::remove_file(path).unwrap();
        assert!(usual);
        assert!(opened.iter().all(|o| !o), "{opened:?}");
    }
    const RINGS: [&str; 4] = [
        "<clipPath id='a'><rect width='9' height='9' mask='url(#b)'/></clipPath><mask id='b'><rect width='9' height='9' fill='white' clip-path='url(#a)'/></mask><rect width='9' height='9' clip-path='url(#a)'/>",
        "<mask id='a'><rect width='9' height='9' mask='url(#b)'/></mask><mask id='b'><rect width='9' height='9' mask='url(#c)'/></mask><mask id='c'><rect width='9' height='9' mask='url(#a)'/></mask><rect width='9' height='9' mask='url(#a)'/>",
        "<clipPath id='a' clip-path='url(#b)'><rect width='9' height='9'/></clipPath><clipPath id='b' clip-path='url(#c)'><rect width='9' height='9'/></clipPath><clipPath id='c' clip-path='url(#a)'><rect width='9' height='9'/></clipPath><rect width='9' height='9' clip-path='url(#a)'/>",
        "<clipPath id='a'><rect width='9' height='9' mask='url(#b)'/></clipPath><mask id='b'><rect width='9' height='9' fill='url(#c)'/></mask><pattern id='c' width='9' height='9' patternUnits='userSpaceOnUse'><rect width='9' height='9' clip-path='url(#a)'/></pattern><rect width='9' height='9' clip-path='url(#a)'/>",
    ];
    #[test]
    fn a_drawing_that_has_no_end_does_not_end_the_program() {
        let shapes = "<rect width='9' height='9'/>";
        let ring = |parts: &[(&str, &str)]| {
            // Each is cut, masked or filled with the next, and the last one
            // with the first.
            let all = parts.iter().enumerate().map(|(i, (name, by))| {
                let to = (i + 1) % parts.len();
                format!(
                    "<{name} id='a{i}' {by}='url(#a{to})'>\
                     <rect width='9' height='9' {by}='url(#a{to})'/></{name}>"
                )
            });
            all.collect::<String>() + &format!("<g {}='url(#a0)'>{shapes}</g>", parts[0].1)
        };
        let mut all = vec![
            ring(&[("clipPath", "clip-path"), ("mask", "mask")]),
            ring(&[("mask", "mask"); 3]),
            ring(&[("clipPath", "clip-path"); 3]),
            ring(&[("mask", "clip-path"), ("pattern", "mask"), ("clipPath", "fill")]),
            ring(&[("pattern", "fill"); 3]),
            ring(&[("marker", "marker-start"); 3]),
            ring(&[("filter", "filter"), ("mask", "mask"), ("pattern", "fill")]),
            format!("<g fill='url(#p)'><pattern id='p' width='1' height='1'>{shapes}</pattern>{shapes}</g>"),
            format!("<g id='a'><use href='#b'/></g><g id='b'><use href='#c'/></g><g id='c'><use href='#a'/>{shapes}</g>"),
        ];
        for name in [
            "g", "a", "svg", "symbol", "switch", "clipPath", "mask", "pattern", "marker", "text",
            "tspan",
        ] {
            for n in [195, 20_000] {
                let (open, close) = (format!("<{name}>"), format!("</{name}>"));
                all.push(format!("{}{shapes}{}", open.repeat(n), close.repeat(n)));
            }
        }
        // As long as one may be that is painted.
        let mut row = String::new();
        for i in 0..160 {
            row += &format!(
                "<mask id='a{i}'><g mask='url(#a{})'>{shapes}</g></mask>",
                i + 1
            );
        }
        all.push(format!("{row}<g mask='url(#a0)'>{shapes}</g>"));
        // Each of these did, with a stack of two megabytes.
        all.extend(RINGS.map(String::from));
        for svg in all {
            let svg =
                format!("<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>{svg}</svg>");
            if let Some(tree) = read(&svg) {
                let _ = paint(&tree, [9, 9], Area::new(0, 0, 9, 9));
            }
        }
    }
    #[test]
    fn a_picture_that_is_all_in_its_address_is_painted() {
        let black = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>\
                     <rect width='9' height='9'/></svg>";
        for address in [DOT, &packed("image/svg+xml", black)] {
            assert!(shows(&with_picture(address), &bare()), "{address}");
        }
        // One in a drawing that is in a drawing is not.
        let inner = packed("image/svg+xml", &with_picture(DOT));
        assert!(!shows(&with_picture(&inner), &bare()));
        // Nor is one that says it is as large as can be, or is no picture.
        let large = "%89PNG%0d%0a%1a%0a%00%00%00%0dIHDR%00%00%ff%ff%00%00%ff%ff%08%06%00%00%00";
        let large = with_picture(&format!("data:image/png,{large}"));
        let tree = read(&large).expect("a drawing");
        assert!(
            paint(&tree, [9, 9], Area::new(0, 0, 9, 9)).is_none_or(|p| p.iter().all(|b| *b == 0))
        );
        assert!(!shows(&with_picture("data:image/png,none"), &bare()));
        assert!(!shows(
            &with_picture("data:image/svg+xml,%1f%8b%08"),
            &bare()
        ));
    }
    #[test]
    fn a_picture_in_a_drawing_is_painted_and_no_file_of_the_device_is_opened() {
        let dot = Canvas::new([2, 2]).map(|mut c| {
            c.write([0, 0], 2, &[0, 0, 0, 255].repeat(4), [0, 0, 2, 2]);
            c.png()
        });
        let name = format!("kobo-paint-{}.png", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, dot.unwrap()).unwrap();
        let image = |address: &str| {
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'>\
                 <image width='9' height='9' href='{address}'/></svg>"
            );
            let tree = read(&svg).expect("a drawing");
            let pixels = paint(&tree, [9, 9], Area::new(0, 0, 9, 9)).unwrap();
            pixels.chunks(4).any(|p| p[3] > 200)
        };
        let opened = image(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(!opened);
        // One black point.
        assert!(image(
            "data:text/plain;base64,R0lGODlhAQABAIAAAAAAAAAAACwAAAAAAQABAAACAkQBADs="
        ));
    }
    #[test]
    fn a_drawing_with_many_layers_is_painted_whole() {
        // The second one has no room for all its layers at full size.
        for n in [20, 300] {
            let open = if n == 20 {
                "<g opacity='.9'>"
            } else {
                "<g opacity='.99'>"
            };
            let g = open.repeat(n) + "<circle cx='5' cy='5' r='4'/>" + &"</g>".repeat(n);
            let pixels = drawn(&g, [300, 300]).expect("it is painted");
            let dark = |y: usize| pixels[(y * 300 + 150) * 4 + 3];
            assert_eq!(pixels.len(), 300 * 300 * 4);
            assert!(dark(10) == 0 && dark(290) == 0);
            let other = (40..260).find(|&y| dark(y) != dark(150) || dark(y) == 0);
            assert_eq!(other.map(|y| (y, dark(y), dark(150))), None);
        }
    }
    #[test]
    fn a_shadow_that_is_made_of_sums_is_painted_at_any_size() {
        let g = "<filter id='s' x='-.13' y='-.17' width='1.3' height='1.31'>\
                 <feOffset dy='1' result='o'/>\
                 <feComposite in2='SourceAlpha' operator='arithmetic' k2='-1' k3='1'/>\
                 <feBlend in2='SourceGraphic'/></filter>\
                 <g filter='url(#s)'><circle cx='5.3' cy='5' r='4.1'/></g>";
        for size in 1..300 {
            assert!(drawn(g, [size, size + 7]).is_some(), "at {size}");
        }
    }
    #[test]
    fn the_last_rows_of_a_high_drawing_with_effects_are_those_of_the_whole() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 60 60'>\
             <filter id='f' x='3' y='3' width='54' height='54' filterUnits='userSpaceOnUse'>\
             <feOffset dy='2'/><feGaussianBlur stdDeviation='1'/>\
             <feComposite in2='SourceAlpha' operator='arithmetic' k2='1' k3='-1'/></filter>\
             <g filter='url(#f)'><rect x='6' y='6' width='48' height='48'/></g></svg>";
        let tree = read(svg).unwrap();
        let whole = paint(&tree, [600, 600], Area::new(0, 0, 600, 600)).unwrap();
        for (top, bottom) in [(500, 590), (520, 570), (250, 300)] {
            let part = Area::new(40, top, 440, bottom);
            let own = paint(&tree, [600, 600], part).expect("it is painted");
            let rows = whole.chunks_exact(600 * 4).skip(top as usize);
            let all = rows.take((bottom - top) as usize);
            let all: Vec<_> = all.flat_map(|r| &r[160..1760]).copied().collect();
            assert!(all.iter().any(|v| *v > 0));
            assert_eq!(own.len(), all.len());
            // The library may round where the effect ends to the row beside it.
            let far = own.iter().zip(&all).filter(|(a, b)| a.abs_diff(**b) > 2);
            let row = 400 * 4;
            assert!(far.count() <= row, "{top}");
        }
    }
    #[test]
    fn a_pattern_larger_than_there_is_room_for_is_not_painted() {
        let with = |n: &str| {
            format!(
                "<pattern id='p' width='{n}' height='{n}' patternUnits='userSpaceOnUse'>\
                 <path d='M0 0h9v9'/></pattern><rect width='9' height='9' fill='url(#p)'/>"
            )
        };
        assert!(drawn(&with("5"), [100, 100]).is_some());
        assert!(drawn(&with("90000"), [100, 100]).is_none());
        assert!(drawn(&with("50"), [90_000, 90_000]).is_none());
    }

    /// `$` stands for a number.
    const PARTS: &[&str] = &[
        "<rect x='$' y='$' width='$' height='$' rx='$'",
        "<circle cx='$' cy='$' r='$'",
        "<path d='M$ $L$ $C$ $ $ $ $ $A$ $ $ 0 1 $ $z'",
        "<ellipse cx='5' cy='5' rx='$' ry='3'",
        "<use href='#r'",
        "<g filter='url(#f)'><rect width='5' height='5'/></g><rect width='5' height='5'",
        "<text font-size='$' x='$'>A</text><line x1='$' y1='0' x2='$' y2='9'",
        "<text x='$ $' dy='$' rotate='$' textLength='$' letter-spacing='$'>Ab c</text><rect width='$' height='9'",
        "<path d='M1 1l$ $l$ $q$ $ $ $t$ $a$ $ $ 1 0 $ $h$v$'",
        "<path d='M1 1L$ 5L9 $' marker-start='url(#a)' marker-mid='url(#a)' marker-end='url(#a)'",
        "<g transform='scale($)'><g transform='matrix($ $ $ $ $ $)'><rect width='$' height='5' stroke='red'/></g></g><rect width='5' height='5'",
        "<svg x='$' width='$' height='$' viewBox='$ $ $ $'><rect width='$' height='5'/></svg><rect width='5' height='5'",
        "<use href='#s' width='$' height='$' x='$'",
        "<image href='data:image/gif;base64,R0lGODlhAQABAIAAAAAAAAAAACwAAAAAAQABAAACAkQBADs=' x='$' width='$' height='$' preserveAspectRatio='xMinYMax slice'",
        "<rect width='$%' height='$em' x='$in'",
    ];
    const ATTRIBUTES: &[&str] = &[
        " fill='url(#l)'",
        " fill='url(#c)'",
        " fill='url(#p)'",
        " stroke='red' stroke-width='$'",
        " stroke='url(#p)' stroke-width='2' stroke-dasharray='$ $' stroke-dashoffset='$'",
        " stroke='#000' stroke-dasharray='$'",
        " stroke='#000' stroke-linejoin='miter' stroke-miterlimit='$'",
        " opacity='$'",
        " transform='scale($)'",
        " transform='matrix($ $ $ $ $ $)'",
        " transform='rotate($) skewX($)'",
        " filter='url(#f)'",
        " filter='url(#t)'",
        " mask='url(#m)'",
        " mask='url(#n)'",
        " filter='url(#g)'",
        " filter='url(#h)'",
        " filter='url(#i)'",
        " fill='url(#q)'",
        " transform='translate($ $) scale($ $)'",
        " style='filter:blur($px) hue-rotate($deg) brightness($)'",
        " clip-path='url(#k)'",
        " style='filter:drop-shadow($px $px $px red)'",
    ];
    const NAMED: &str = "<defs><rect id='r' width='$' height='$'/>
        <linearGradient id='l' x1='$' x2='$' gradientTransform='scale($)'><stop offset='$'/><stop offset='1' stop-color='red'/></linearGradient>
        <radialGradient id='c' r='$' fx='$' cx='$'><stop offset='$'/><stop offset='$' stop-color='red'/></radialGradient>
        <pattern id='p' width='$' height='$' patternUnits='userSpaceOnUse' patternTransform='scale($)'><path d='M0 0h9v9'/></pattern>
        <filter id='f' x='$' y='$' width='$' height='$'><feGaussianBlur stdDeviation='$'/><feOffset dx='$' dy='$'/><feMorphology operator='dilate' radius='$'/></filter>
        <filter id='t'><feTurbulence baseFrequency='$' numOctaves='$'/><feDisplacementMap in='SourceGraphic' scale='$'/><feConvolveMatrix order='$' kernelMatrix='1 1 1 1 1 1 1 1 1'/><feTile/></filter>
        <mask id='m' x='$' y='$' width='$' height='$'><rect width='9' height='9' fill='#fff'/></mask>
        <mask id='n' maskContentUnits='objectBoundingBox'><rect x='$' width='$' height='1' fill='#fff'/></mask>
        <pattern id='q' width='$' height='$' viewBox='$ 0 $ $' patternContentUnits='objectBoundingBox'><path d='M0 0h9v9' stroke-width='$' stroke='red'/></pattern>
        <symbol id='s' viewBox='0 $ $ $'><path d='M0 0h9v9'/></symbol>
        <marker id='a' markerWidth='$' markerHeight='$' refX='$' orient='$' viewBox='0 0 $ $'><path d='M0 0h9v9'/></marker>
        <filter id='g' primitiveUnits='objectBoundingBox'><feFlood x='$' y='$' width='$' height='$' result='a'/><feDropShadow dx='$' dy='$' stdDeviation='$ $'/><feComposite in2='a' operator='arithmetic' k1='$' k2='$' k3='$' k4='$'/></filter>
        <filter id='h' x='$' width='$'><feImage href='#r' x='$' width='$' height='$'/><feTile x='$' width='$'/><feMerge><feMergeNode/><feMergeNode in='SourceAlpha'/></feMerge><feColorMatrix type='saturate' values='$'/></filter>
        <filter id='i'><feDiffuseLighting surfaceScale='$' diffuseConstant='$'><fePointLight x='$' y='$' z='$'/></feDiffuseLighting><feSpecularLighting specularExponent='$'><feSpotLight x='$' z='$' pointsAtX='$' limitingConeAngle='$'/></feSpecularLighting><feComponentTransfer><feFuncR type='gamma' amplitude='$' exponent='$'/><feFuncG type='table' tableValues='$ $'/></feComponentTransfer></filter>
        <clipPath id='k'><circle r='$'/></clipPath></defs>";
    const NUMBERS: &[&str] = &[
        "0",
        "1",
        "3",
        "-7",
        "0.3",
        "40",
        "250",
        "1e-30",
        "1e-6",
        "1e30",
        "-1e30",
        "3e38",
        "3.4028235e38",
        "1e39",
        "1e-45",
        "2147483647",
        "-2147483648",
        "4294967296",
        "16777217",
        "65536",
        "1e5",
    ];

    #[test]
    fn shapes_too_thin_for_their_place_are_read_and_painted() {
        // The next number after 100 is further away than a tenth of the line is
        // wide, so in parts of the line there is nothing between the two.
        let thin = [
            "<path d='M100 9h.00001v80h-.00001'",
            "<path d='M100 9v80' stroke='red' stroke-width='.00001'",
            "<path d='M9 100v.00001h80v-.00001'",
            "<rect x='-100' y='9' width='.00001' height='80'",
            "<g><path d='M100 9h.00001v80h-.00001'/></g><path d='M9 9h2v2' stroke='#000'",
        ];
        let within = [
            (
                "fill",
                "<pattern id='a' width='.1' height='.1'><path d='M0 0h9v9'/></pattern>",
            ),
            (
                "stroke",
                "<pattern id='a' width='.1' height='.1'><path d='M0 0h9v9'/></pattern>",
            ),
            (
                "mask",
                "<mask id='a' width='.1' height='.1'><path d='M0 0h999v999'/></mask>",
            ),
            (
                "filter",
                "<filter id='a' width='.1' height='.1'><feOffset dx='1'/></filter>",
            ),
            (
                "filter",
                "<filter id='a' primitiveUnits='objectBoundingBox'>\
                 <feFlood x='.1' width='.1' height='.1'/></filter>",
            ),
        ];
        for shape in thin {
            for (name, what) in within {
                let svg = format!(
                    "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='200'>{what}\
                     {shape} style='{name}:url(#a)'/><path d='M0 0h9v9H0'/></svg>"
                );
                let Some(tree) = read(&svg) else {
                    panic!("it is not read: {svg}");
                };
                let pixels = paint(&tree, [200, 200], Area::new(0, 0, 200, 200));
                let pixels = pixels.expect("it is painted");
                assert_eq!(pixels[3], 255, "{svg}");
            }
        }
    }
    /// Paints drawings with numbers nobody means for so long. It goes on after
    /// one that ends in a panic, as each place where one ends counts.
    fn try_many(long: std::time::Duration) {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        if let Some(s) = std::env::var("SEED").ok().and_then(|s| s.parse().ok()) {
            seed = s;
        }
        let one_of = |all: &[&'static str], seed: &mut u64| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            all[(*seed >> 8) as usize % all.len()]
        };
        trials::keep_places();
        let mut found = std::collections::BTreeMap::new();
        let start = std::time::Instant::now();
        let mut count = 0;
        while start.elapsed() < long {
            let from = seed;
            let mut text = NAMED.to_string();
            for _ in 0..3 {
                text += one_of(PARTS, &mut seed);
                for _ in 0..2 {
                    let a = one_of(ATTRIBUTES, &mut seed);
                    // Nothing has the same attribute twice.
                    let name = a.split('=').next().unwrap_or_default();
                    let own = text.rfind('<').map_or("", |i| &text[i..]);
                    if !own.contains(name) {
                        text += a;
                    }
                }
                text += "/>";
            }
            let mut svg =
                "<svg xmlns='http://www.w3.org/2000/svg' width='90' height='90'".to_string();
            if seed % 5 == 0 {
                text = format!(" viewBox='$ $ $ $'>{text}");
            } else {
                text.insert(0, '>');
            }
            for (i, part) in text.split('$').enumerate() {
                if i > 0 {
                    // Most are harmless, so that the others are reached.
                    let few = if seed % 3 == 0 {
                        NUMBERS
                    } else {
                        &NUMBERS[..7]
                    };
                    svg += one_of(few, &mut seed);
                }
                svg += part;
            }
            svg += "</svg>";
            trials::now(format!("SEED={from}\n{svg}"));
            let one = std::time::Instant::now();
            let size: [u32; 2] = std::array::from_fn(|_| {
                let few = ["90", "90", "90", "1", "3000", "300000"];
                one_of(&few, &mut seed).parse().expect("a number")
            });
            let painted = std::panic::catch_unwind(|| {
                if let Some(tree) = read(&svg) {
                    let [w, h] = size.map(|n| n as i32);
                    paint(&tree, size, Area::new(0, 0, w.min(90), h.min(90)));
                    paint(
                        &tree,
                        size,
                        Area::new((w - 50).max(0), (h - 9).max(0), w, h),
                    );
                }
            });
            let place = trials::last_place();
            if painted.is_err() {
                found
                    .entry(place)
                    .or_insert(format!("SEED={from} {size:?}\n{svg}"));
            }
            let took = one.elapsed();
            if took > std::time::Duration::from_secs(5) {
                found
                    .entry("it took too long".into())
                    .or_insert(format!("SEED={from}\n{svg}"));
            }
            count += 1;
        }
        println!("{count} drawings");
        for (place, svg) in &found {
            eprintln!("{place}\n{svg}\n");
        }
        assert!(found.is_empty(), "{:?}", found.keys());
    }
    #[test]
    fn drawings_with_numbers_that_nobody_means_do_no_harm() {
        try_many(std::time::Duration::from_secs(3));
    }
    #[test]
    #[ignore = "takes a minute"]
    fn a_minute_of_drawings_with_numbers_that_nobody_means_does_no_harm() {
        // Such numbers may ask for all the memory there is, which would take
        // the machine along.
        trials::watch_memory();
        try_many(trials::long());
    }

    /// What stands behind a photo on many pages until it has come.
    const SMUDGE: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 300 200'>\
        <filter id='b' color-interpolation-filters='sRGB'>\
        <feGaussianBlur stdDeviation='20'/>\
        <feColorMatrix values='1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 100 -1' result='s'/>\
        <feFlood x='0' y='0' width='100%' height='100%'/>\
        <feComposite operator='out' in='s'/><feComposite in2='SourceGraphic'/>\
        <feGaussianBlur stdDeviation='20'/></filter>\
        <g style='filter: url(#b);'><rect width='150' height='200' fill='#333'/>\
        <rect x='150' width='150' height='200' fill='#ccc'/></g></svg>";

    #[test]
    fn a_smudge_is_painted_small_and_looks_as_it_would_have() {
        let tree = read(SMUDGE).expect("a drawing");
        let scale = Transform::from_scale(2.0, 2.0);
        assert!((softness(&tree, scale) - 40.0).abs() < 0.01);
        let part = Area::new(0, 0, 600, 400);
        let small = paint(&tree, [600, 400], part).expect("pixels");
        let mut whole = Pixmap::new(600, 400).expect("room");
        resvg::render(&tree, scale, &mut whole.as_mut());
        let off = small.iter().zip(whole.data()).map(|(a, b)| a.abs_diff(*b));
        // The edges are where making it larger has less to go by.
        let far = off.filter(|by| *by > 6).count();
        assert!(far < small.len() / 100, "{far} of {}", small.len());
    }
    #[test]
    fn a_drawing_with_anything_sharp_in_it_is_painted_as_it_is() {
        for sharp in [
            "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><path d='M0 0h9v9'/></svg>".into(),
            SMUDGE.replace("</g>", "</g><path d='M0 0h9v9'/>"),
            // Something is laid over the blur in the end.
            SMUDGE.replace("stdDeviation='20'/></filter>", "stdDeviation='20'/><feFlood/></filter>"),
            SMUDGE.replace("<filter id='b'", "<filter id='b' x='20%' width='50%'"),
        ] {
            let tree = read(&sharp).expect("a drawing");
            assert_eq!(softness(&tree, Transform::identity()), 0.0, "{sharp}");
        }
    }
}

//! Resolution-independent icon drawing.
//!
//! # Why this replaces a bitmap grid
//!
//! Icons used to be sixteen-by-sixteen bitmaps scaled by whole cells. Whole
//! cells because a resampled bitmap blurs, and blur is the one thing a panel
//! with sixteen grey levels cannot render convincingly. That was the right
//! trade for a first version and it produced exactly what you would expect: at
//! three pixels per cell a book is a fat rounded blob and a diagonal is a
//! staircase. Photographs of the panel showed it plainly.
//!
//! The scale is the problem, not the artwork. A 300 pixel-per-inch panel draws
//! a 48 pixel icon; the source had sixteen. So the source is now geometry, in a
//! 1000 by 1000 box, rasterised at whatever size the layout asks for.
//!
//! # Why coverage, when thin antialiased strokes are supposed to ghost
//!
//! Because the alternative is worse, and the panel already does this for text.
//! The renderer picks its waveform from the pixels themselves, so an icon with
//! grey edges is driven by the same sixteen-level update that draws the
//! sentence beside it. What ghosts on E Ink is a *two-level* waveform crushing
//! antialiased edges, that is a waveform choice, not an antialiasing one.
//!
//! # Why applications cannot supply paths
//!
//! Nothing here is reachable over the protocol. An application names a
//! [`Glyph`] and the runtime draws it. Arbitrary path data from
//! an application is an untrusted input to a scanline rasteriser and a way for
//! one application to draw something indistinguishable from a system control.
//! A curated set is the same choice the rest of this UI layer makes everywhere.

use crate::{Glyph, Percent, Signal};

mod apps;
mod tabler;
pub(super) use apps::{app_mark, icon};

/// The side of the box every icon is designed in.
///
/// A round number well above the pixel size of any panel, so an icon is
/// authored in proportions rather than in pixels and the same definition is
/// crisp on a 212 and a 300 pixel-per-inch screen.
pub const UNITS: i32 = 1000;

/// The stroke weight every icon is drawn at.
///
/// One weight for the whole set: a row of icons at mixed weights looks like a
/// row from different sets.
///
/// One and a half source units in the source's twenty-four unit box, which is
/// the lighter of the two weights the artwork is published at, rather than the
/// two units it is drawn at by default. Measured against the type: at the size
/// a list row draws a glyph, two units puts about twice as much ink in the
/// stroke as there is in a text stem beside it, which is what makes an icon
/// read as clip art next to a sentence. It is not the whole of that fault, and
/// the rest of it cannot be fixed here: the stroke scales with the box, so an
/// icon drawn far larger than the title it leads is heavy however thinly it is
/// drawn. Making the icon the right size is a layout question.
///
/// Not thinner than this, tempting as the arithmetic is. The artwork was
/// designed against a weight, and a corner radius authored for two units looks
/// slack at one.
const WEIGHT: i32 = 62;

/// Sub-pixel precision for edge intersections.
const FIXED: i32 = 256;
/// Sub-scanlines per pixel row. Four is the point where more stops being
/// visible at icon sizes on a sixteen-level panel.
const SUB: i32 = 4;
/// Straight segments per quadratic curve. Twelve keeps the error below a
/// quarter of a pixel at every size this draws at.
const CURVE_STEPS: i32 = 12;

/// One step of an outline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Cmd {
    Move(i32, i32),
    Line(i32, i32),
    /// One control point and an end point.
    Quad(i32, i32, i32, i32),
    /// Two control points and an end point.
    ///
    /// Here because imported artwork is authored in cubics. Nothing in this
    /// file writes one by hand: a shape that needs a curve is easier to reason
    /// about with a single control point.
    Cubic(i32, i32, i32, i32, i32, i32),
    Close,
}

/// An outline in icon units.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Path {
    commands: Vec<Cmd>,
}

impl Path {
    #[must_use]
    fn new() -> Self {
        Self::default()
    }

    #[must_use]
    fn move_to(mut self, x: i32, y: i32) -> Self {
        self.commands.push(Cmd::Move(x, y));
        self
    }

    #[must_use]
    fn line_to(mut self, x: i32, y: i32) -> Self {
        self.commands.push(Cmd::Line(x, y));
        self
    }

    #[must_use]
    fn quad_to(mut self, cx: i32, cy: i32, x: i32, y: i32) -> Self {
        self.commands.push(Cmd::Quad(cx, cy, x, y));
        self
    }

    #[must_use]
    fn close(mut self) -> Self {
        self.commands.push(Cmd::Close);
        self
    }

    /// An outline that was authored somewhere else.
    ///
    /// The generated artwork in [`tabler`] is a flat `static` rather than a
    /// run of builder calls, because a hundred icons written as method chains
    /// is a megabyte of source for no gain: none of it is read by a person and
    /// none of it is edited by hand.
    #[must_use]
    fn from_commands(commands: &[Cmd]) -> Self {
        Self {
            commands: commands.to_vec(),
        }
    }

    /// A circle, as eight quadratic arcs.
    ///
    /// Eight rather than the usual four: four leaves an error of about three
    /// percent of the radius, which at icon sizes is a visibly flat-sided
    /// circle. Eight puts the error below a fifth of a pixel.
    #[must_use]
    fn circle(cx: i32, cy: i32, r: i32) -> Self {
        // The control point of each 45 degree arc sits where the tangents
        // meet, at radius / cos(22.5 degrees).
        let mut path = Self::new();
        let step = std::f64::consts::FRAC_PI_4;
        let control = f64::from(r) / (step / 2.0).cos();
        let at = |angle: f64, radius: f64| {
            (
                f64::from(cx) + radius * angle.cos(),
                f64::from(cy) + radius * angle.sin(),
            )
        };
        let (sx, sy) = at(0.0, f64::from(r));
        path = path.move_to(round(sx), round(sy));
        for index in 0..8 {
            let mid = step.mul_add(f64::from(index), step / 2.0);
            let end = step * f64::from(index + 1);
            let (cx, cy) = at(mid, control);
            let (ex, ey) = at(end, f64::from(r));
            path = path.quad_to(round(cx), round(cy), round(ex), round(ey));
        }
        path.close()
    }

    /// A rectangle with equal corner radii.
    #[must_use]
    fn rounded(x: i32, y: i32, width: i32, height: i32, radius: i32) -> Self {
        let (right, bottom) = (x + width, y + height);
        let r = radius.min(width / 2).min(height / 2).max(0);
        Self::new()
            .move_to(x + r, y)
            .line_to(right - r, y)
            .quad_to(right, y, right, y + r)
            .line_to(right, bottom - r)
            .quad_to(right, bottom, right - r, bottom)
            .line_to(x + r, bottom)
            .quad_to(x, bottom, x, bottom - r)
            .line_to(x, y + r)
            .quad_to(x, y, x + r, y)
            .close()
    }

    #[must_use]
    fn line(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self::new().move_to(x0, y0).line_to(x1, y1)
    }
}

fn round(value: f64) -> i32 {
    #[allow(clippy::cast_possible_truncation)]
    {
        value.round() as i32
    }
}

/// What to do with an outline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Shape {
    Fill(Path),
    /// Centred on the outline, with round caps and joins. Round because an
    /// icon set with mitred corners needs every corner angle checked by eye,
    /// and round never produces a spike.
    Stroke {
        path: Path,
        width: i32,
    },
}

/// A rasterised icon: one alpha value per pixel of a square.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Coverage {
    pub size: i32,
    /// Row-major, `size * size` values, 0 for untouched and 255 for solid.
    pub alpha: Vec<u8>,
}

impl Coverage {
    #[must_use]
    pub fn at(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.size || y >= self.size {
            return 0;
        }
        usize::try_from(y * self.size + x)
            .ok()
            .and_then(|index| self.alpha.get(index).copied())
            .unwrap_or(0)
    }
}

/// An edge in fixed-point pixel space.
#[derive(Clone, Copy)]
struct Edge {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

/// Where `value` of the icon's own units falls in an icon this size.
///
/// Worked out in 32 bits, which every icon on a reader fits in, because the
/// readers' processors have no instruction for a 64-bit division and an icon
/// asks for thousands.
fn scaled(value: i32, size: i32) -> i32 {
    let small = size
        .checked_mul(FIXED)
        .and_then(|pixels| pixels.checked_mul(value));
    small.map_or_else(
        || {
            let wide = i64::from(value) * i64::from(size) * i64::from(FIXED) / i64::from(UNITS);
            i32::try_from(wide).unwrap_or(if wide < 0 { i32::MIN / 4 } else { i32::MAX / 4 })
        },
        |scaled| scaled / UNITS,
    )
}

/// `one * other / by` and what is left over, in 32 bits when they are enough.
fn divided(one: u32, other: u32, by: u32) -> (i32, i32) {
    let held = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
    if let Some(product) = one.checked_mul(other) {
        return (held(product / by), held(product % by));
    }
    let (product, by) = (u64::from(one) * u64::from(other), u64::from(by));
    let held = |value: u64| i32::try_from(value).unwrap_or(i32::MAX);
    (held(product / by), held(product % by))
}

/// Rasterises `shapes` into a `size` by `size` coverage map.
///
/// Returns an empty map for a non-positive size rather than panicking: a
/// layout can legitimately produce a zero-height row, and an icon is not the
/// place to discover it.
#[must_use]
pub fn render(shapes: &[Shape], size: i32) -> Coverage {
    if size <= 0 {
        return Coverage {
            size: 0,
            alpha: Vec::new(),
        };
    }
    fill(&edges_of(shapes, size), size)
}

/// The outlines of `shapes` as edges, in the pixels of an icon this size.
fn edges_of(shapes: &[Shape], size: i32) -> Vec<Edge> {
    let scale = |value: i32| scaled(value, size);
    let mut edges = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Fill(path) => {
                for contour in flatten(path) {
                    push_contour(&mut edges, &contour, &scale);
                }
            }
            Shape::Stroke { path, width } => {
                for contour in flatten(path) {
                    for polygon in outline(&contour, *width) {
                        push_contour(&mut edges, &polygon, &scale);
                    }
                }
            }
        }
    }
    edges
}

/// The most coverage the icons already drawn are kept in, in bytes.
const KEPT_ICONS: usize = 256 * 1024;

type Kept = std::collections::VecDeque<(Vec<Shape>, i32, std::rc::Rc<Coverage>)>;

thread_local! {
    static ICONS: std::cell::RefCell<(Kept, usize)> =
        const { std::cell::RefCell::new((Kept::new(), 0)) };
}

/// [`render`], keeping what it drew. The same few icons are on nearly every
/// screen at the same few sizes, and rasterising one takes 64-bit divisions
/// that the reader's processor has no instruction for.
#[must_use]
pub fn rendered(shapes: &[Shape], size: i32) -> std::rc::Rc<Coverage> {
    ICONS.with(|icons| {
        let (kept, bytes) = &mut *icons.borrow_mut();
        if let Some(found) = kept
            .iter()
            .position(|(drawn, at, _)| *at == size && drawn.as_slice() == shapes)
        {
            if let Some(entry) = kept.remove(found) {
                let coverage = std::rc::Rc::clone(&entry.2);
                kept.push_back(entry);
                return coverage;
            }
        }
        let coverage = std::rc::Rc::new(render(shapes, size));
        if coverage.alpha.len() <= KEPT_ICONS / 4 {
            *bytes += coverage.alpha.len();
            kept.push_back((shapes.to_vec(), size, std::rc::Rc::clone(&coverage)));
            while *bytes > KEPT_ICONS {
                let Some((_, _, gone)) = kept.pop_front() else {
                    break;
                };
                *bytes -= gone.alpha.len();
            }
        }
        coverage
    })
}

/// Splits a path into contours of straight points, in icon units.
fn flatten(path: &Path) -> Vec<Vec<(i32, i32)>> {
    let mut contours = Vec::new();
    let mut current: Vec<(i32, i32)> = Vec::new();
    let mut cursor = (0, 0);
    for command in &path.commands {
        match *command {
            Cmd::Move(x, y) => {
                if current.len() > 1 {
                    contours.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
                cursor = (x, y);
                current.push(cursor);
            }
            Cmd::Line(x, y) => {
                cursor = (x, y);
                current.push(cursor);
            }
            Cmd::Quad(cx, cy, x, y) => {
                let (x0, y0) = cursor;
                for step in 1..=CURVE_STEPS {
                    let t = f64::from(step) / f64::from(CURVE_STEPS);
                    let inverse = 1.0 - t;
                    let bx = inverse.mul_add(
                        inverse.mul_add(f64::from(x0), 2.0 * t * f64::from(cx)),
                        t * t * f64::from(x),
                    );
                    let by = inverse.mul_add(
                        inverse.mul_add(f64::from(y0), 2.0 * t * f64::from(cy)),
                        t * t * f64::from(y),
                    );
                    current.push((round(bx), round(by)));
                }
                cursor = (x, y);
            }
            Cmd::Cubic(ax, ay, bx, by, x, y) => {
                let (x0, y0) = cursor;
                for step in 1..=CURVE_STEPS {
                    let t = f64::from(step) / f64::from(CURVE_STEPS);
                    let inverse = 1.0 - t;
                    let (w0, w1, w2, w3) = (
                        inverse * inverse * inverse,
                        3.0 * inverse * inverse * t,
                        3.0 * inverse * t * t,
                        t * t * t,
                    );
                    let at = |p0: i32, p1: i32, p2: i32, p3: i32| {
                        w3.mul_add(
                            f64::from(p3),
                            w2.mul_add(
                                f64::from(p2),
                                w1.mul_add(f64::from(p1), w0 * f64::from(p0)),
                            ),
                        )
                    };
                    current.push((round(at(x0, ax, bx, x)), round(at(y0, ay, by, y))));
                }
                cursor = (x, y);
            }
            Cmd::Close => {
                if let Some(&first) = current.first() {
                    current.push(first);
                    cursor = first;
                }
                if current.len() > 1 {
                    contours.push(std::mem::take(&mut current));
                    current.push(cursor);
                }
            }
        }
    }
    if current.len() > 1 {
        contours.push(current);
    }
    contours
}

/// Turns one open contour into the polygons that cover its stroke.
///
/// A quadrilateral per segment plus a disc at every joint and both ends. The
/// pieces overlap, which is exactly why the fill rule is non-zero winding: any
/// number of overlapping same-direction polygons is still simply inside.
fn outline(points: &[(i32, i32)], width: i32) -> Vec<Vec<(i32, i32)>> {
    let radius = (width / 2).max(1);
    let mut polygons = Vec::new();
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let (dx, dy) = (f64::from(x1 - x0), f64::from(y1 - y0));
        let length = dx.hypot(dy);
        if length < 1.0 {
            continue;
        }
        let (nx, ny) = (
            -dy / length * f64::from(radius),
            dx / length * f64::from(radius),
        );
        polygons.push(vec![
            (x0 + round(nx), y0 + round(ny)),
            (x1 + round(nx), y1 + round(ny)),
            (x1 - round(nx), y1 - round(ny)),
            (x0 - round(nx), y0 - round(ny)),
        ]);
    }
    let disc = disc(radius);
    for &(x, y) in points {
        polygons.push(disc.iter().map(|&(dx, dy)| (x + dx, y + dy)).collect());
    }
    polygons
}

/// A twelve-sided approximation of a disc about the origin, used for caps and
/// joins.
fn disc(radius: i32) -> [(i32, i32); 12] {
    std::array::from_fn(|index| {
        #[allow(clippy::cast_precision_loss)]
        let angle = std::f64::consts::TAU * index as f64 / 12.0;
        (
            round(f64::from(radius) * angle.cos()),
            round(f64::from(radius) * angle.sin()),
        )
    })
}

/// Adds one closed contour's edges, in a consistent winding direction.
///
/// The direction is normalised because the stroke pieces are generated from
/// segment directions and discs independently: two overlapping polygons wound
/// oppositely would cancel under the non-zero rule and punch a hole in the
/// stroke exactly at a corner.
fn push_contour(edges: &mut Vec<Edge>, points: &[(i32, i32)], scale: &impl Fn(i32) -> i32) {
    if points.len() < 2 {
        return;
    }
    let mut points = points.to_vec();
    if points.first() != points.last() {
        if let Some(&first) = points.first() {
            points.push(first);
        }
    }
    let area: i64 = points
        .windows(2)
        .map(|pair| {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            i64::from(x0) * i64::from(y1) - i64::from(x1) * i64::from(y0)
        })
        .sum();
    if area < 0 {
        points.reverse();
    }
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if y0 == y1 {
            continue;
        }
        edges.push(Edge {
            x0: scale(x0),
            y0: scale(y0),
            x1: scale(x1),
            y1: scale(y1),
        });
    }
}

/// The distance between two scanlines, in fixed point.
const LINE: i32 = FIXED / SUB;

/// How far into its pixel the first scanline is. The rest follow a [`LINE`]
/// apart, which holds because that distance is a whole, even number.
const FIRST_LINE: i32 = LINE / 2;

const _: () = assert!(FIXED % SUB == 0 && LINE % 2 == 0);

/// One edge being followed down the scanlines it crosses.
///
/// Where it crosses is `dx * (y - y0) / dy`, a division the readers' processors
/// do in software. From one scanline to the next only the
/// whole part and the remainder move, by the same amount each time, so the
/// division is done where the edge begins and added up from there. The
/// answers are the division's own, not close to them.
#[derive(Clone, Copy)]
struct Crossing {
    /// The first scanline it crosses, and the first past its end.
    from: i32,
    to: i32,
    x0: i32,
    /// Which way x moves from `x0`, and the winding it adds.
    side: i32,
    direction: i32,
    /// Whether the distance from `x0` shrinks on the way down.
    closing: bool,
    whole: i32,
    rest: i32,
    whole_step: i32,
    rest_step: i32,
    height: i32,
}

impl Crossing {
    fn new(edge: &Edge, lines: i32) -> Option<Self> {
        // The first scanline at or below a height.
        let line_from = |y: i32| (y - FIRST_LINE + LINE - 1).div_euclid(LINE).max(0);
        let from = line_from(edge.y0.min(edge.y1));
        let to = line_from(edge.y0.max(edge.y1)).min(lines);
        if from >= to {
            return None;
        }
        let height = edge.y1.abs_diff(edge.y0);
        let across = edge.x1.abs_diff(edge.x0);
        let down = (from * LINE + FIRST_LINE).abs_diff(edge.y0);
        let (whole, rest) = divided(across, down, height);
        let (whole_step, rest_step) = divided(across, LINE.unsigned_abs(), height);
        Some(Self {
            from,
            to,
            x0: edge.x0,
            side: (edge.x1 - edge.x0).signum(),
            direction: if edge.y1 > edge.y0 { 1 } else { -1 },
            closing: edge.y1 < edge.y0,
            whole,
            rest,
            whole_step,
            rest_step,
            height: i32::try_from(height).unwrap_or(i32::MAX),
        })
    }

    fn x(&self) -> i32 {
        self.x0 + self.side * self.whole
    }

    fn next_line(&mut self) {
        if self.closing {
            self.whole -= self.whole_step;
            self.rest -= self.rest_step;
            if self.rest < 0 {
                self.whole -= 1;
                self.rest += self.height;
            }
        } else {
            self.whole += self.whole_step;
            self.rest += self.rest_step;
            if self.rest >= self.height {
                self.whole += 1;
                self.rest -= self.height;
            }
        }
    }
}

/// Scanline fill with non-zero winding and vertical supersampling.
///
/// The edges are taken up as the scanlines reach them and let go where they
/// end, so a line is compared with the few that cross it and not with the
/// thousands a stroked curve is made of.
fn fill(edges: &[Edge], size: i32) -> Coverage {
    let width = usize::try_from(size).unwrap_or(0);
    let mut alpha = vec![0_u8; width.saturating_mul(width)];
    // A whole pixel's worth of coverage, so the accumulator can be divided
    // once at the end rather than rounded on every span.
    let full = FIXED * SUB;
    let lines = size.saturating_mul(SUB);
    let mut waiting: Vec<Crossing> = edges
        .iter()
        .filter_map(|edge| Crossing::new(edge, lines))
        .collect();
    waiting.sort_unstable_by_key(|crossing| crossing.from);
    let mut waiting = waiting.into_iter().peekable();
    let mut active: Vec<Crossing> = Vec::new();
    let mut accumulator = vec![0_i32; width];
    let mut crossings: Vec<(i32, i32)> = Vec::new();
    let mut line = 0;
    for row in alpha.chunks_exact_mut(width.max(1)) {
        accumulator.fill(0);
        for _ in 0..SUB {
            active.retain(|crossing| crossing.to > line);
            while let Some(crossing) = waiting.next_if(|crossing| crossing.from == line) {
                active.push(crossing);
            }
            crossings.clear();
            for crossing in &mut active {
                crossings.push((crossing.x(), crossing.direction));
                crossing.next_line();
            }
            crossings.sort_unstable();
            let mut winding = 0;
            let mut span_start = 0_i32;
            for &(x, direction) in &crossings {
                if winding == 0 {
                    span_start = x;
                }
                winding += direction;
                if winding == 0 {
                    add_span(&mut accumulator, span_start, x);
                }
            }
            line += 1;
        }
        for (pixel, value) in row.iter_mut().zip(&accumulator) {
            let coverage = (value * 255 / full).clamp(0, 255);
            *pixel = u8::try_from(coverage).unwrap_or(255);
        }
    }
    Coverage { size, alpha }
}

/// Adds one inside span, in fixed-point x, to a row of accumulators.
fn add_span(accumulator: &mut [i32], from: i32, to: i32) {
    let end =
        i32::try_from(accumulator.len()).map_or(i32::MAX, |width| width.saturating_mul(FIXED));
    let (from, to) = (from.max(0), to.min(end));
    if to <= from {
        return;
    }
    let pixel = |x: i32| usize::try_from(x / FIXED).unwrap_or(0);
    let (first, last) = (pixel(from), pixel(to - 1));
    if first == last {
        accumulator[first] += to - from;
        return;
    }
    accumulator[first] += FIXED - from % FIXED;
    for value in &mut accumulator[first + 1..last] {
        *value += FIXED;
    }
    accumulator[last] += (to - 1) % FIXED + 1;
}

/// The geometry of one glyph.
///
/// Line art at a single stroke weight rather than filled silhouettes, because
/// a page of solid black icons on a reflective panel reads as heavier than the
/// text it sits beside, and the icon is subordinate to the label next to it.
///
/// The artwork is Tabler Icons, imported into [`tabler`] rather than drawn
/// here. Forty hand-authored icons were forty separate judgements about how
/// round a corner runs and how long a tail is, and a set drawn that way looks
/// like a set only from across the room. A published set is one designer's
/// judgement applied five thousand times, and it costs nothing to adopt: the
/// source is stroked outlines at a single weight with round caps and joins in
/// a square box, which is exactly what this rasteriser already draws.
#[must_use]
pub fn shapes(glyph: Glyph) -> Vec<Shape> {
    if glyph == Glyph::Shift {
        return vec![Shape::Stroke {
            path: Path::new()
                .move_to(500, 100)
                .line_to(100, 500)
                .line_to(350, 500)
                .line_to(350, 850)
                .line_to(650, 850)
                .line_to(650, 500)
                .line_to(900, 500)
                .close(),
            width: WEIGHT,
        }];
    }
    if glyph == Glyph::Backspace {
        // Original geometry for the conventional erase key; no font fallback.
        return vec![
            Shape::Stroke {
                path: Path::new()
                    .move_to(350, 250)
                    .line_to(850, 250)
                    .line_to(850, 750)
                    .line_to(350, 750)
                    .line_to(100, 500)
                    .close(),
                width: WEIGHT,
            },
            Shape::Stroke {
                path: Path::new().move_to(470, 385).line_to(700, 615),
                width: WEIGHT,
            },
            Shape::Stroke {
                path: Path::new().move_to(700, 385).line_to(470, 615),
                width: WEIGHT,
            },
        ];
    }
    if let Some(shapes) = game_piece_shapes(glyph) {
        return shapes;
    }
    if let Some(shapes) = drawn_shapes(glyph) {
        return shapes;
    }
    if let Some(black) = chess_side(glyph) {
        // Both sides have the same silhouette. The white interior is painted
        // separately so the square never shows through a white piece.
        let mut shapes = if black { chess_fill(glyph) } else { Vec::new() };
        shapes.extend(tabler::outline(glyph).iter().map(|commands| Shape::Stroke {
            path: Path::from_commands(commands),
            width: 46,
        }));
        return shapes;
    }
    tabler::outline(glyph)
        .iter()
        .map(|commands| Shape::Stroke {
            path: Path::from_commands(commands),
            width: WEIGHT,
        })
        .collect()
}

/// True for a black chessman, false for white. Other icons are monochrome.
pub(crate) fn chess_side(glyph: Glyph) -> Option<bool> {
    match glyph {
        Glyph::ChessBlackKing
        | Glyph::ChessBlackQueen
        | Glyph::ChessBlackRook
        | Glyph::ChessBlackBishop
        | Glyph::ChessBlackKnight
        | Glyph::ChessBlackPawn => Some(true),
        Glyph::ChessWhiteKing
        | Glyph::ChessWhiteQueen
        | Glyph::ChessWhiteRook
        | Glyph::ChessWhiteBishop
        | Glyph::ChessWhiteKnight
        | Glyph::ChessWhitePawn => Some(false),
        _ => None,
    }
}

fn chess_fill(glyph: Glyph) -> Vec<Shape> {
    tabler::outline(glyph)
        .iter()
        .map(|commands| Shape::Fill(Path::from_commands(commands)))
        .collect()
}

/// A few cuts in solid ink keep the rook and bishop recognisable at board size.
pub(crate) fn chess_inlay(glyph: Glyph) -> Vec<Shape> {
    let cut = |x, y, u, v| Shape::Stroke {
        path: Path::line(x, y, u, v),
        width: 33,
    };
    let mut cuts = vec![cut(345, 667, 655, 667)];
    match glyph {
        Glyph::ChessBlackBishop => cuts.push(cut(625, 333, 500, 458)),
        Glyph::ChessBlackRook => cuts.extend([cut(417, 165, 417, 250), cut(583, 165, 583, 250)]),
        Glyph::ChessBlackKnight => cuts.push(Shape::Fill(Path::circle(467, 315, 28))),
        _ => {}
    }
    cuts
}

/// A glyph's "on" form: its outline filled as well as stroked.
///
/// Only for the marks whose filled form is the convention for a state, a
/// bookmarked page and a favorite. Filling any other outline would draw a
/// different picture rather than the same one switched on.
#[must_use]
pub fn held(glyph: Glyph) -> Option<Vec<Shape>> {
    if !matches!(glyph, Glyph::Bookmark | Glyph::Heart) {
        return None;
    }
    let mut filled: Vec<Shape> = tabler::outline(glyph)
        .iter()
        .map(|commands| Shape::Fill(Path::from_commands(commands)))
        .collect();
    filled.extend(shapes(glyph));
    Some(filled)
}

/// The marks drawn here rather than imported: the four puzzles, the comic
/// and the board games.
///
/// Each puzzle is played on a grid, and drawn as Tabler draws a grid they were
/// four squares of lines a glance could not tell apart. So each is drawn as
/// the grid only its own puzzle has, in Tabler's terms: the frame of its
/// `square` (four to twenty on its grid of twenty-four, with a corner of two)
/// at the stroke weight of every other icon.
///
/// - Noughts and crosses is the open board with a cross and a nought in two
///   of its corners, drawn to the edge of the box so the marks can be read.
/// - The crossword is nine cells with two black squares in opposite
///   corners, as a printed grid sets them.
/// - The number puzzle is nine boxes with a nine drawn in the middle one
///   and no black squares, so it is not the crossword.
/// - The nonogram is nine cells with four filled as a shape and its clues
///   counted off above the columns, which no other grid has.
/// - The comic is a page cut into panels of unequal size, one gutter slanted.
/// - The board games are a board of four squares with a black piece and a
///   white one.
fn drawn_shapes(glyph: Glyph) -> Option<Vec<Shape>> {
    const LOW: i32 = 167;
    const HIGH: i32 = 833;
    const CORNER: i32 = 83;
    let stroke = |path| Shape::Stroke {
        path,
        width: WEIGHT,
    };
    let frame = || stroke(Path::rounded(LOW, LOW, HIGH - LOW, HIGH - LOW, CORNER));
    match glyph {
        Glyph::NoughtsCrosses => {
            // The board's lines run nearly to the edge of the box and are
            // lighter than the marks, and the outer cells are the larger, so
            // the cross and the nought in two corners are big enough to read
            // as a game in play rather than as specks on a grid.
            const SPAN: (i32, i32) = (80, 920);
            const LINES: [i32; 2] = [360, 640];
            let mut shapes = Vec::new();
            for at in LINES {
                for path in [
                    Path::line(at, SPAN.0, at, SPAN.1),
                    Path::line(SPAN.0, at, SPAN.1, at),
                ] {
                    shapes.push(Shape::Stroke { path, width: 44 });
                }
            }
            let (cross, nought, arm) = (190, 810, 100);
            shapes.push(stroke(Path::line(
                cross - arm,
                cross - arm,
                cross + arm,
                cross + arm,
            )));
            shapes.push(stroke(Path::line(
                cross + arm,
                cross - arm,
                cross - arm,
                cross + arm,
            )));
            shapes.push(stroke(Path::circle(nought, nought, 105)));
            Some(shapes)
        }
        Glyph::CrosswordGrid => {
            // Nine cells in a frame a little inside the usual one, with two
            // black squares in opposite corners. The cell walls are lighter
            // than the frame and the black squares stand off them, so the
            // grid carries about as much ink as the line icons beside it
            // instead of reading as a blot.
            const LOW: i32 = 200;
            const HIGH: i32 = 800;
            const CELL: i32 = (HIGH - LOW) / 3;
            const INSET: i32 = 40;
            let mut shapes = Vec::new();
            for (row, column) in [(0, 2), (2, 0)] {
                shapes.push(Shape::Fill(Path::rounded(
                    LOW + column * CELL + INSET,
                    LOW + row * CELL + INSET,
                    CELL - 2 * INSET,
                    CELL - 2 * INSET,
                    12,
                )));
            }
            shapes.push(stroke(Path::rounded(LOW, LOW, HIGH - LOW, HIGH - LOW, 75)));
            for at in [LOW + CELL, HIGH - CELL] {
                for path in [Path::line(at, LOW, at, HIGH), Path::line(LOW, at, HIGH, at)] {
                    shapes.push(Shape::Stroke { path, width: 40 });
                }
            }
            Some(shapes)
        }
        Glyph::CellGrid => {
            // Nine boxes in the crossword's frame, with no black squares and
            // a nine drawn in the middle one as the other marks are drawn: a
            // ring and a tail at one stroke weight, rather than a display
            // digit. Cell walls inside the boxes made a mesh nearly twice the
            // weight of the marks around it, so there are none.
            const LOW: i32 = 200;
            const HIGH: i32 = 800;
            const BOX: i32 = (HIGH - LOW) / 3;
            let mut shapes = vec![stroke(Path::rounded(LOW, LOW, HIGH - LOW, HIGH - LOW, 75))];
            for at in [LOW + BOX, HIGH - BOX] {
                for path in [Path::line(at, LOW, at, HIGH), Path::line(LOW, at, HIGH, at)] {
                    shapes.push(Shape::Stroke { path, width: 34 });
                }
            }
            // The nine, in units of its box: a ring above, and a stem down
            // the right of it that turns under to the left.
            let at = |x: i32, y: i32| {
                (
                    500 + (x - 500) * BOX * 115 / 20_000,
                    500 + (y - 500) * BOX * 115 / 20_000,
                )
            };
            let (ring, radius) = (at(500, 476), 40 * BOX * 115 / 20_000);
            let tail = [
                at(540, 476),
                at(540, 520),
                at(540, 566),
                at(496, 566),
                at(472, 560),
            ];
            for path in [
                Path::circle(ring.0, ring.1, radius),
                Path::new()
                    .move_to(tail[0].0, tail[0].1)
                    .line_to(tail[1].0, tail[1].1)
                    .quad_to(tail[2].0, tail[2].1, tail[3].0, tail[3].1)
                    .line_to(tail[4].0, tail[4].1),
            ] {
                shapes.push(Shape::Stroke { path, width: 40 });
            }
            Some(shapes)
        }
        Glyph::CluedGrid => {
            // Nine cells in a frame, four of them filled as an L, with a clue
            // mark above each column. Nothing else: the clues along the left
            // and the cell walls made it noise at launcher size.
            const X: i32 = 245;
            const Y: i32 = 323;
            const CELL: i32 = 170;
            const INSET: i32 = 20;
            let mut shapes = Vec::new();
            for (row, column) in [(0, 0), (1, 0), (2, 0), (2, 1)] {
                shapes.push(Shape::Fill(Path::rounded(
                    X + column * CELL + INSET,
                    Y + row * CELL + INSET,
                    CELL - 2 * INSET,
                    CELL - 2 * INSET,
                    12,
                )));
            }
            shapes.push(stroke(Path::rounded(X, Y, 3 * CELL, 3 * CELL, 50)));
            for column in 0..3 {
                let at = X + column * CELL + CELL / 2;
                shapes.push(stroke(Path::line(at, LOW, at, 245)));
            }
            Some(shapes)
        }
        Glyph::ComicPanels => Some(vec![
            frame(),
            stroke(Path::line(LOW, 458, HIGH, 458)),
            stroke(Path::line(542, LOW, 542, 458)),
            stroke(Path::line(417, 458, 354, HIGH)),
        ]),
        Glyph::BoardPieces => Some(vec![
            frame(),
            stroke(Path::line(500, LOW, 500, HIGH)),
            stroke(Path::line(LOW, 500, HIGH, 500)),
            Shape::Fill(Path::circle(333, 333, 96)),
            stroke(Path::circle(667, 667, 92)),
        ]),
        _ => None,
    }
}

/// A game piece is drawn the way a printed diagram draws it, seen from
/// above: a disc, solid for black and a heavy ring for white, nearly filling
/// its square. A king is the same piece with a ring set inside it, which on a
/// black piece is cut out of the ink by [`king_inlay`].
fn game_piece_shapes(glyph: Glyph) -> Option<Vec<Shape>> {
    let (black, king) = match glyph {
        Glyph::BlackDisc => (true, false),
        Glyph::WhiteDisc => (false, false),
        Glyph::BlackDraughtsKing => (true, true),
        Glyph::WhiteDraughtsKing => (false, true),
        Glyph::BlackDraughtsMan => (true, false),
        Glyph::WhiteDraughtsMan => (false, false),
        // An empty point on a board of lines: a small dot where the lines
        // meet, so it is never taken for a piece.
        Glyph::BoardPoint => {
            return Some(vec![Shape::Fill(Path::circle(500, 500, 90))]);
        }
        Glyph::Mill => {
            // Three points on a rule: the line a player is trying to make.
            // Drawn a shade heavier than a single board point, because this
            // one is read as an emblem on a card rather than counted on a
            // board.
            return Some(vec![
                Shape::Stroke {
                    path: Path::new().move_to(170, 500).line_to(830, 500),
                    width: 44,
                },
                Shape::Fill(Path::circle(170, 500, 105)),
                Shape::Fill(Path::circle(500, 500, 105)),
                Shape::Fill(Path::circle(830, 500, 105)),
            ]);
        }
        // Where a move may go: a solid dot a third the size of a piece. A
        // ring the size of a small piece was too easily read as a white one.
        // The renderer sets it in grey.
        Glyph::LegalPoint => {
            return Some(vec![Shape::Fill(Path::circle(500, 500, 150))]);
        }
        _ => return None,
    };
    let piece = if black {
        Shape::Fill(Path::circle(500, 500, 400))
    } else {
        Shape::Stroke {
            path: Path::circle(500, 500, 365),
            width: 70,
        }
    };
    let mut shapes = vec![piece];
    if king && !black {
        shapes.push(Shape::Stroke {
            path: Path::circle(500, 500, 200),
            width: 60,
        });
    }
    Some(shapes)
}

/// The paper inside a white piece, drawn before its ink.
///
/// A white piece is a ring of ink, and without a ground the square under it
/// shows through: on a grey square a white man read as an empty outline
/// rather than a piece standing on the board. A real white piece is solid,
/// so it covers what it stands on, and a white checker in a stack covers the
/// one beneath it.
#[must_use]
pub fn piece_ground(glyph: Glyph) -> Option<Vec<Shape>> {
    if chess_side(glyph) == Some(false) {
        return Some(chess_fill(glyph));
    }
    matches!(
        glyph,
        Glyph::WhiteDisc | Glyph::WhiteDraughtsMan | Glyph::WhiteDraughtsKing
    )
    .then(|| vec![Shape::Fill(Path::circle(500, 500, 365))])
}

/// A flag on a mine field square: a pole on a short foot, with a pennant
/// that fills the top half of it. Heavy enough to read on the grey of a
/// covered square from arm's length.
#[must_use]
pub fn flag() -> Vec<Shape> {
    vec![
        Shape::Stroke {
            path: Path::line(420, 150, 420, 840),
            width: 90,
        },
        Shape::Stroke {
            path: Path::line(270, 840, 660, 840),
            width: 90,
        },
        Shape::Fill(
            Path::new()
                .move_to(420, 110)
                .line_to(840, 310)
                .line_to(420, 510)
                .close(),
        ),
    ]
}

/// A mine: a round body with eight spikes, as a printed field draws one.
#[must_use]
pub fn mine() -> Vec<Shape> {
    let mut shapes = vec![Shape::Fill(Path::circle(500, 500, 290))];
    for (x0, y0, x1, y1) in [
        (500, 110, 500, 890),
        (110, 500, 890, 500),
        (250, 250, 750, 750),
        (250, 750, 750, 250),
    ] {
        shapes.push(Shape::Stroke {
            path: Path::line(x0, y0, x1, y1),
            width: 110,
        });
    }
    shapes
}

/// The ring cut out of a black king, drawn over it in paper.
#[must_use]
pub fn king_inlay() -> Vec<Shape> {
    vec![Shape::Stroke {
        path: Path::circle(500, 500, 200),
        width: 60,
    }]
}

/// The back control, drawn rather than typed.
///
/// The built-in typeface has no arrow, and an application must never be able
/// to substitute this control by writing a character that looks like one. It
/// lives here, in the same geometry as the icons, because the version drawn
/// from rectangles was the fattest thing on the screen.
///
/// The geometry is Tabler's own `chevron-left`, transcribed rather than
/// imported because it is not a [`Glyph`] and an application must not be able
/// to ask for it. It used to be taller than that and drawn half again as
/// heavy, which made the one control guaranteed to be on every screen the odd
/// one out in its own bar: the back mark read as different chrome from the
/// refresh mark sitting a centimetre away from it.
#[must_use]
pub fn back_arrow() -> Vec<Shape> {
    vec![Shape::Stroke {
        path: Path::new()
            .move_to(625, 250)
            .line_to(375, 500)
            .line_to(625, 750),
        width: WEIGHT,
    }]
}

/// What a notice is about, as the mark ahead of its words.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NoticeMark {
    /// Something worth knowing: a lower-case i in a ring.
    Note,
    /// Something the reader may want to deal with: a stroke and a point in a
    /// triangle, the sign a road or a manual uses for care.
    Caution,
    /// Something that went wrong: a stroke and a point in a ring.
    Fault,
}

/// The mark a notice sets ahead of its words.
///
/// Not a [`Glyph`], because these belong to the runtime's notices and an
/// application has no reason to draw one anywhere else. An error used to wear
/// the cross that closes things, which beside a sentence read as a button
/// that would put the notice away, and an attention notice wore nothing at
/// all. These are drawn on the same box and at the same weight as the icons,
/// so a notice's mark and a row's icon look like one set.
#[must_use]
pub fn notice(mark: NoticeMark) -> Vec<Shape> {
    let stroke = |path| Shape::Stroke {
        path,
        width: WEIGHT,
    };
    // A point is a stroke with no length: its round cap is a dot exactly as
    // heavy as the lines beside it.
    let point = |x, y| stroke(Path::line(x, y, x + 1, y));
    match mark {
        NoticeMark::Note => vec![
            stroke(Path::circle(500, 500, 375)),
            point(500, 333),
            stroke(Path::line(500, 458, 500, 667)),
        ],
        NoticeMark::Caution => vec![
            stroke(
                Path::new()
                    .move_to(500, 145)
                    .line_to(85, 840)
                    .line_to(915, 840)
                    .close(),
            ),
            stroke(Path::line(500, 400, 500, 580)),
            point(500, 715),
        ],
        NoticeMark::Fault => vec![
            stroke(Path::circle(500, 500, 375)),
            stroke(Path::line(500, 312, 500, 520)),
            point(500, 678),
        ],
    }
}

/// A battery showing how much is left, rather than a battery.
///
/// The icon in [`shapes`] is a symbol: it means "battery" and says nothing
/// about charge. A status band that showed it would tell a reader the device
/// has a battery, which they know. The fill is proportional and the whole mark
/// is drawn wider than tall so it reads at status-band size, where the square
/// design box would leave it about three millimetres across.
///
/// `percent` is clamped by [`Percent`]. `charging` replaces the fill with a
/// bolt, because a charging battery's level is the least interesting thing
/// about it and an animated fill is not something this panel can afford.
#[must_use]
pub fn battery(percent: Percent, charging: bool) -> Vec<Shape> {
    const W: i32 = 60;
    // The shell, leaving room on the right for the terminal nub.
    let (x, y, width, height) = (60, 300, 780, 400);
    let mut shapes = vec![
        Shape::Stroke {
            path: Path::rounded(x, y, width, height, 60),
            width: W,
        },
        Shape::Fill(Path::rounded(x + width + 40, 430, 60, 140, 30)),
    ];
    if charging {
        // A bolt across the shell. Drawn as a fill so it survives being
        // rasterised at eight pixels tall, where a stroked one closes up.
        shapes.push(Shape::Fill(
            Path::new()
                .move_to(520, 340)
                .line_to(300, 530)
                .line_to(430, 530)
                .line_to(380, 660)
                .line_to(600, 470)
                .line_to(470, 470)
                .close(),
        ));
        return shapes;
    }
    // Inset by the stroke and one gap, so the fill never touches the shell:
    // at this size a fill that meets the outline reads as a solid black brick.
    let inset = W + 40;
    let room = width - 2 * inset;
    let filled = room * i32::from(percent.get()) / 100;
    if filled > 0 {
        shapes.push(Shape::Fill(Path::rounded(
            x + inset,
            y + inset,
            filled,
            height - 2 * inset,
            20,
        )));
    }
    shapes
}

/// The radio, drawn at the strength it is actually running at.
///
/// All three arcs are always drawn: lit ones at full weight, unlit ones as a
/// hairline. Leaving unlit arcs out made a weak signal a lone dot that read as
/// nothing at all, and made the mark change shape, so the eye could not find
/// it in the strip. The hairline keeps the silhouette constant and lets the
/// weight carry the strength, the way phones draw it. It stays pure ink, so
/// it is as sharp as the lit arcs rather than a grey ghost of them.
///
/// The geometry is placed so that the full mark is centred in the design box,
/// which puts it on the same line as the headphones mark and the battery beside
/// it, and nothing moves when the strength changes.
#[must_use]
pub fn wifi(strength: Signal) -> Vec<Shape> {
    const LIT: i32 = 118;
    const UNLIT: i32 = 40;
    let arcs = [
        Path::new().move_to(360, 640).quad_to(500, 520, 640, 640),
        Path::new().move_to(225, 485).quad_to(500, 285, 775, 485),
        Path::new().move_to(90, 330).quad_to(500, 40, 910, 330),
    ];
    let lit = match strength {
        Signal::Off | Signal::Disconnected => 0,
        Signal::Weak => 1,
        Signal::Fair => 2,
        Signal::Strong => 3,
    };
    let mut shapes = Vec::with_capacity(5);
    for (index, arc) in arcs.into_iter().enumerate() {
        let width = if index < lit { LIT } else { UNLIT };
        shapes.push(Shape::Stroke { path: arc, width });
    }
    match strength {
        // Struck through, and with no dot: nothing is being sent or received.
        Signal::Off => shapes.push(Shape::Stroke {
            path: Path::line(170, 150, 830, 850),
            width: LIT,
        }),
        _ => shapes.push(Shape::Fill(Path::circle(500, 790, 75))),
    }
    shapes
}

/// A history arrow has a shaft to distinguish it from the page chevron.
/// The magnifier on the browser toolbar adjusts scale.
pub(super) fn browser_mark(glyph: Glyph) -> Vec<Shape> {
    let stroke = |path| Shape::Stroke {
        path,
        width: WEIGHT,
    };
    match glyph {
        Glyph::Previous | Glyph::Next => {
            let (tip, shoulder, end) = if glyph == Glyph::Previous {
                (135, 435, 865)
            } else {
                (865, 565, 135)
            };
            vec![
                stroke(Path::line(tip, 500, end, 500)),
                stroke(
                    Path::new()
                        .move_to(shoulder, 200)
                        .line_to(tip, 500)
                        .line_to(shoulder, 800),
                ),
            ]
        }
        Glyph::Search => vec![
            stroke(Path::circle(420, 420, 295)),
            stroke(Path::line(633, 633, 880, 880)),
            stroke(Path::line(295, 420, 545, 420)),
            stroke(Path::line(420, 295, 420, 545)),
        ],
        Glyph::More => [205, 500, 795]
            .map(|x| Shape::Fill(Path::circle(x, 500, 66)))
            .to_vec(),
        _ => shapes(glyph),
    }
}

#[cfg(test)]
mod tests {
    use super::{back_arrow, render, shapes, Path, Shape, UNITS};
    use crate::{Glyph, Signal};

    const EVERY: [Glyph; Glyph::ALL.len()] = Glyph::ALL;

    fn inked(glyph: Glyph, size: i32) -> usize {
        render(&shapes(glyph), size)
            .alpha
            .iter()
            .filter(|&&value| value > 0)
            .count()
    }

    /// The vertical extent of the ink, in design units.
    fn ink_band(shapes: &[Shape]) -> (i32, i32) {
        const SIZE: i32 = 200;
        let coverage = render(shapes, SIZE);
        let (mut top, mut bottom) = (i32::MAX, i32::MIN);
        for row in 0..SIZE {
            for column in 0..SIZE {
                if coverage.at(column, row) > 0 {
                    top = top.min(row);
                    bottom = bottom.max(row);
                }
            }
        }
        let to_units = |value: i32| value * UNITS / SIZE;
        (to_units(top), to_units(bottom))
    }

    #[test]
    fn black_chess_pieces_carry_more_ink_than_white_pieces() {
        for (white, black) in [
            (Glyph::ChessWhiteKing, Glyph::ChessBlackKing),
            (Glyph::ChessWhiteQueen, Glyph::ChessBlackQueen),
            (Glyph::ChessWhiteRook, Glyph::ChessBlackRook),
            (Glyph::ChessWhiteBishop, Glyph::ChessBlackBishop),
            (Glyph::ChessWhiteKnight, Glyph::ChessBlackKnight),
            (Glyph::ChessWhitePawn, Glyph::ChessBlackPawn),
        ] {
            let centre = |glyph| render(&shapes(glyph), 96).at(48, 54);
            assert_eq!(centre(black), 255, "{black:?} must be solid");
            assert_eq!(centre(white), 0, "{white:?} must be open inside");
            let ground = super::piece_ground(white).unwrap();
            assert_eq!(render(&ground, 96).at(48, 54), 255);
            assert!(inked(black, 96) > inked(white, 96));
        }
    }

    #[test]
    fn the_status_marks_sit_on_one_line() {
        // These are drawn side by side in a strip eight pixels tall, where a
        // mark hung fifty units low out of a thousand is plainly crooked to
        // the eye but invisible to a test that only asks whether the glyph
        // drew anything. The wifi mark was exactly that for a long time: its
        // dot was pinned to the bottom of the box and the arcs grew upward
        // from there, so the whole mark sat low beside the Bluetooth mark.
        let marks = [
            ("headphones", super::shapes(Glyph::Headphones)),
            ("wifi", super::wifi(Signal::Strong)),
            ("wifi off", super::wifi(Signal::Off)),
            ("wifi disconnected", super::wifi(Signal::Disconnected)),
            ("wifi weak", super::wifi(Signal::Weak)),
        ];
        for (name, shapes) in marks {
            let (top, bottom) = ink_band(&shapes);
            let centre = (top + bottom) / 2;
            let drift = (centre - UNITS / 2).abs();
            assert!(
                drift <= 20,
                "the {name} mark centres at {centre} rather than {}, which reads as crooked \
                 beside the marks either side of it",
                UNITS / 2
            );
        }
    }

    #[test]
    fn every_glyph_draws_something_at_every_size_a_panel_asks_for() {
        // The sizes the row and tile layouts produce across the supported
        // panels. An icon that vanishes at one of them is a blank space beside
        // a label, which is exactly the failure a bitmap grid used to hide by
        // always drawing *something*.
        for glyph in EVERY {
            for size in [24, 32, 40, 48, 56, 64, 96] {
                assert!(inked(glyph, size) > 0, "{glyph:?} vanished at {size}");
            }
        }
    }

    #[test]
    fn nothing_is_drawn_outside_the_box() {
        // Coverage is indexed by the caller against the rect it asked for, so
        // an icon whose geometry left the unit box would silently overdraw the
        // text beside it.
        for glyph in EVERY {
            let coverage = render(&shapes(glyph), 64);
            assert_eq!(coverage.alpha.len(), 64 * 64, "{glyph:?}");
            for edge in 0..64 {
                assert_eq!(coverage.at(-1, edge), 0);
                assert_eq!(coverage.at(64, edge), 0);
            }
        }
    }

    #[test]
    fn an_icon_grows_with_the_box_rather_than_staying_the_same_size() {
        // The whole point. A bitmap grid scaled by whole cells drew the same
        // number of inked cells at 33 pixels as at 48.
        for glyph in EVERY {
            let small = inked(glyph, 32);
            let large = inked(glyph, 64);
            assert!(large > small * 2, "{glyph:?}: {small} then {large}");
        }
    }

    #[test]
    fn edges_are_grey_rather_than_stepped() {
        // If every value is 0 or 255 the rasteriser is not antialiasing at
        // all, and diagonals will stair-step exactly as the bitmaps did.
        let coverage = render(&shapes(Glyph::Search), 64);
        let partial = coverage
            .alpha
            .iter()
            .filter(|&&value| value > 0 && value < 255)
            .count();
        assert!(partial > 40, "only {partial} grey pixels");
    }

    #[test]
    fn chess_pieces_are_vector_art_with_distinct_sides() {
        let white = inked(Glyph::ChessWhiteQueen, 64);
        let black = inked(Glyph::ChessBlackQueen, 64);
        assert!(white > 200, "white queen is too faint: {white}");
        assert!(black > white, "black queen must read darker than white");
        for glyph in [
            Glyph::ChessWhiteKing,
            Glyph::ChessWhiteQueen,
            Glyph::ChessWhiteRook,
            Glyph::ChessWhiteBishop,
            Glyph::ChessWhiteKnight,
            Glyph::ChessWhitePawn,
            Glyph::ChessBlackKing,
            Glyph::ChessBlackQueen,
            Glyph::ChessBlackRook,
            Glyph::ChessBlackBishop,
            Glyph::ChessBlackKnight,
            Glyph::ChessBlackPawn,
        ] {
            assert!(inked(glyph, 64) > 150, "{glyph:?} did not render");
        }
    }

    #[test]
    fn a_stroke_corner_is_solid_rather_than_holed() {
        // The failure this covers: the quadrilateral for a segment and the
        // disc at its joint are generated independently, and if they are wound
        // oppositely the non-zero rule cancels them and punches a hole at every
        // corner.
        let path = Path::new()
            .move_to(200, 200)
            .line_to(800, 200)
            .line_to(800, 800);
        let coverage = render(&[Shape::Stroke { path, width: 120 }], 100);
        assert_eq!(coverage.at(80, 20), 255, "the corner has a hole in it");
    }

    #[test]
    fn the_back_arrow_is_cut_like_every_other_mark() {
        // First it was drawn from rectangles and was the heaviest thing on the
        // panel. Then it was a hand-cut stroke half again the weight the icon
        // set uses, which made the one control guaranteed to be on every
        // screen the odd one out in its own bar.
        let shapes = back_arrow();
        let Some(Shape::Stroke { width, .. }) = shapes.first() else {
            panic!("the back mark is a stroke");
        };
        assert_eq!(
            *width,
            super::WEIGHT,
            "the back mark is cut to its own weight"
        );
        let coverage = render(&shapes, 60);
        let inked = coverage.alpha.iter().filter(|&&value| value > 0).count();
        assert!(inked * 3 < 60 * 60, "the arrow still fills {inked} pixels");
        assert!(inked > 100, "the arrow is too faint at {inked} pixels");
    }

    #[test]
    fn a_zero_sized_box_is_empty_rather_than_a_panic() {
        assert!(render(&shapes(Glyph::App), 0).alpha.is_empty());
        assert!(render(&shapes(Glyph::App), -5).alpha.is_empty());
    }

    #[test]
    fn the_design_box_is_the_one_the_geometry_uses() {
        // A guard on the constant: every icon above is authored against it.
        assert_eq!(UNITS, 1000);
    }
}

#[cfg(test)]
mod sheet {
    use crate::Glyph;

    /// Draws every glyph onto one sheet, for looking at.
    ///
    /// Not an assertion. Icon artwork is judged by eye and nothing else, and
    /// the alternative to this is deploying to a reader and photographing it,
    /// which is a slow way to find out that a corner radius is wrong. Run it
    /// with `cargo test -p kobo-ui contact_sheet -- --ignored` and open the
    /// file it names.
    #[test]
    #[ignore = "writes a sheet to look at rather than asserting anything"]
    fn contact_sheet() {
        const CELL: i32 = 96;
        const COLUMNS: usize = 8;
        let rows = Glyph::ALL.len().div_ceil(COLUMNS);
        let width = CELL * i32::try_from(COLUMNS).unwrap();
        let height = CELL * i32::try_from(rows).unwrap();
        let mut pixels = vec![255u8; usize::try_from(width * height).unwrap()];
        for (index, glyph) in Glyph::ALL.iter().enumerate() {
            let coverage = super::render(&super::shapes(*glyph), CELL - 16);
            let column = i32::try_from(index % COLUMNS).unwrap();
            let row = i32::try_from(index / COLUMNS).unwrap();
            for y in 0..coverage.size {
                for x in 0..coverage.size {
                    let at = (row * CELL + 8 + y) * width + column * CELL + 8 + x;
                    let at = usize::try_from(at).unwrap();
                    pixels[at] = pixels[at].saturating_sub(coverage.at(x, y));
                }
            }
        }
        let path = std::env::temp_dir().join("cobalt-glyph-sheet.pgm");
        let mut out = format!("P5\n{width} {height}\n255\n").into_bytes();
        out.extend_from_slice(&pixels);
        std::fs::write(&path, out).unwrap();
        println!("{} glyphs written to {}", Glyph::ALL.len(), path.display());
    }
}

#[cfg(test)]
mod fill_tests {
    use super::{divided, fill, scaled, Coverage, Edge, UNITS};

    const FIXED: i64 = super::FIXED as i64;
    const SUB: i64 = super::SUB as i64;

    /// The fill as it was first written: every edge against every scanline,
    /// with the division done for each, and all of it in 64 bits.
    fn fill_line_by_line(edges: &[Edge], size: i32) -> Coverage {
        let width = usize::try_from(size).unwrap_or(0);
        let mut alpha = vec![0_u8; width.saturating_mul(width)];
        // A whole pixel's worth of coverage, so the accumulator can be divided
        // once at the end rather than rounded on every span.
        let full = FIXED * SUB;
        let mut accumulator = vec![0_i64; width];
        let mut crossings: Vec<(i64, i32)> = Vec::new();
        for row in 0..size {
            accumulator.fill(0);
            for sub in 0..SUB {
                let y = i64::from(row) * FIXED + (sub * FIXED * 2 + FIXED) / (SUB * 2);
                crossings.clear();
                for edge in edges {
                    let edge = Wide::of(edge);
                    let (top, bottom) = (edge.y0.min(edge.y1), edge.y0.max(edge.y1));
                    if y < top || y >= bottom {
                        continue;
                    }
                    let x = edge.x0 + (edge.x1 - edge.x0) * (y - edge.y0) / (edge.y1 - edge.y0);
                    crossings.push((x, if edge.y1 > edge.y0 { 1 } else { -1 }));
                }
                crossings.sort_unstable();
                let mut winding = 0;
                let mut span_start = 0_i64;
                for &(x, direction) in &crossings {
                    if winding == 0 {
                        span_start = x;
                    }
                    winding += direction;
                    if winding == 0 {
                        add_span(&mut accumulator, span_start, x);
                    }
                }
            }
            for (column, value) in accumulator.iter().enumerate() {
                let coverage = (value * 255 / full).clamp(0, 255);
                let index = usize::try_from(row).unwrap_or(0) * width + column;
                if let Some(pixel) = alpha.get_mut(index) {
                    *pixel = u8::try_from(coverage).unwrap_or(255);
                }
            }
        }
        Coverage { size, alpha }
    }

    struct Wide {
        x0: i64,
        y0: i64,
        x1: i64,
        y1: i64,
    }

    impl Wide {
        fn of(edge: &Edge) -> Self {
            Self {
                x0: edge.x0.into(),
                y0: edge.y0.into(),
                x1: edge.x1.into(),
                y1: edge.y1.into(),
            }
        }
    }

    fn add_span(accumulator: &mut [i64], from: i64, to: i64) {
        let last = i64::try_from(accumulator.len()).unwrap();
        for pixel in (from / FIXED).max(0)..last {
            let left = (pixel * FIXED).max(from);
            let right = ((pixel + 1) * FIXED).min(to);
            if right > left {
                accumulator[usize::try_from(pixel).unwrap()] += right - left;
            }
        }
    }

    fn edges(count: usize, size: i32, seed: &mut u64) -> Vec<Edge> {
        // Closed shapes, reaching past every side of the icon.
        let reach = i64::from(size) * FIXED * 2;
        let mut next = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            let at = i64::try_from(*seed % u64::try_from(reach).unwrap()).unwrap() - reach / 4;
            i32::try_from(at).unwrap()
        };
        let mut edges = Vec::new();
        for _ in 0..count {
            let mut points: Vec<(i32, i32)> = (0..4).map(|_| (next(), next())).collect();
            if points[0].0 % 3 == 0 {
                // Upright, short and grazing edges too.
                points[1].0 = points[0].0;
                points[2].1 = points[1].1 + 1;
            }
            for at in 0..points.len() {
                let ((x0, y0), (x1, y1)) = (points[at], points[(at + 1) % points.len()]);
                if y0 != y1 {
                    edges.push(Edge { x0, y0, x1, y1 });
                }
            }
        }
        edges
    }

    #[test]
    fn arithmetic_in_32_bits_gives_what_64_bits_would() {
        for size in (1..400).chain([1_000, 5_000, 46_000, 4_000_000]) {
            for value in (-600..1_700).step_by(7) {
                let wide = i64::from(value) * i64::from(size) * FIXED / i64::from(UNITS);
                assert_eq!(scaled(value, size), i32::try_from(wide).unwrap());
            }
        }
        let mut seed = 0x51f1_5e3d_9e37_79b9_u64;
        for round in 0..200_000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            // Some of these fit in 32 bits once multiplied and some do not.
            let bits = 10 + round % 13;
            let one = u32::try_from(seed & ((1 << bits) - 1)).unwrap();
            let by = 1 + u32::try_from((seed >> 24) & ((1 << bits) - 1)).unwrap();
            let other = u32::try_from((seed >> 48) % u64::from(by)).unwrap();
            let product = u64::from(one) * u64::from(other);
            let expected = (
                i32::try_from(product / u64::from(by)).unwrap(),
                i32::try_from(product % u64::from(by)).unwrap(),
            );
            assert_eq!(divided(one, other, by), expected);
        }
    }

    #[test]
    fn edges_followed_down_cross_where_dividing_says_they_do() {
        let mut seed = 0x9e37_79b9_7f4a_7c15;
        for size in [1, 2, 7, 24, 61, 96, 230] {
            for count in [0, 1, 2, 9, 40] {
                for _ in 0..12 {
                    let edges = edges(count, size, &mut seed);
                    assert_eq!(fill(&edges, size), fill_line_by_line(&edges, size));
                }
            }
        }
    }

    #[test]
    fn every_icon_is_drawn_as_it_was() {
        use super::{shapes, Path, Shape};
        use crate::Glyph;
        let mut drawn = 0;
        for glyph in Glyph::ALL {
            for size in [18, 44, 96] {
                let edges = super::edges_of(&shapes(glyph), size);
                assert_eq!(
                    fill(&edges, size),
                    fill_line_by_line(&edges, size),
                    "{glyph:?}"
                );
                drawn += edges.len();
            }
        }
        assert!(drawn > 10_000);
        let dot = [Shape::Fill(Path::new())];
        assert!(super::render(&dot, 5).alpha.iter().all(|alpha| *alpha == 0));
    }
}

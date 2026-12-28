//! Where letters reach through a line below them.

use super::{FaceId, FontBook};
use tiny_skia::{Path, PathSegment, Point};

impl FontBook {
    /// From where to where the ink of a letter is between two lines, which
    /// are measured down from the one it stands on. A line under text is left
    /// out there.
    pub fn crossing(
        &self,
        face: FaceId,
        glyph: u16,
        size: f32,
        band: [f32; 2],
    ) -> Option<[f32; 2]> {
        let p = self.outline(face, glyph)?;
        if p.bounds().bottom() * size <= band[0] {
            return None;
        }
        crossing(&p, size, band)
    }
}

/// Where an outline, drawn `size` large, is between two lines.
fn crossing(p: &Path, size: f32, [y0, y1]: [f32; 2]) -> Option<[f32; 2]> {
    use PathSegment::*;
    let mut out: Option<[f32; 2]> = None;
    let mut see = |x: f32| {
        let o = out.get_or_insert([x, x]);
        *o = [o[0].min(x), o[1].max(x)];
    };
    let mut line = |a: [f32; 2], b: [f32; 2]| {
        let (lo, hi) = (a[1].min(b[1]), a[1].max(b[1]));
        if hi <= y0 || lo >= y1 {
            return;
        }
        let at = |y: f32| {
            if hi - lo < 1e-4 {
                return b[0];
            }
            a[0] + (b[0] - a[0]) * ((y - a[1]) / (b[1] - a[1])).clamp(0.0, 1.0)
        };
        see(at(y0.max(lo)));
        see(at(y1.min(hi)));
    };
    let (mut at, mut first) = ([0.0; 2], [0.0; 2]);
    let on = |p: Point| [p.x * size, p.y * size];
    for s in p.segments() {
        match s {
            MoveTo(p) => (at, first) = (on(p), on(p)),
            LineTo(p) => {
                line(at, on(p));
                at = on(p);
            }
            QuadTo(c, p) => {
                let (a, c, p) = (at, on(c), on(p));
                let mut last = a;
                for i in 1..=6 {
                    let t = i as f32 / 6.0;
                    let u = 1.0 - t;
                    let q =
                        std::array::from_fn(|i| u * u * a[i] + 2.0 * u * t * c[i] + t * t * p[i]);
                    line(last, q);
                    last = q;
                }
                at = p;
            }
            CubicTo(c, e, p) => {
                let (a, c, e, p) = (at, on(c), on(e), on(p));
                let mut last = a;
                for i in 1..=8 {
                    let t = i as f32 / 8.0;
                    let u = 1.0 - t;
                    let q = std::array::from_fn(|i| {
                        u * u * u * a[i]
                            + 3.0 * u * u * t * c[i]
                            + 3.0 * u * t * t * e[i]
                            + t * t * t * p[i]
                    });
                    line(last, q);
                    last = q;
                }
                at = p;
            }
            Close => {
                line(at, first);
                at = first;
            }
        }
    }
    out
}

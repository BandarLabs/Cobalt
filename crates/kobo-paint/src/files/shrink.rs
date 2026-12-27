//! A picture that gets smaller while its rows come in.

use super::{Order, Sheet};
use crate::raster::grey;
use crate::scene::Image;

/// Adds up the rows of a picture to as many as are wanted.
///
/// Every pixel counts as far as it is within the one it goes into. A photo is
/// added up as light, or bright spots among dark ones would be lost, and
/// anything with paper in it as numbers, the way fine lines on paper were
/// drawn to look. Which of them it is shows only when all of it has been
/// there, so both are kept until then.
pub struct Shrink {
    size: [usize; 2],
    to: [usize; 2],
    greys: bool,
    /// It goes on paper: nothing is seen through, and light does not count.
    paper: bool,
    /// A row as it is on paper.
    line: Vec<u8>,
    /// Planes of color: one or three.
    planes: usize,
    /// The next row that comes, and the one it goes into.
    next: usize,
    row: usize,
    /// For each plane a row of sums, as numbers and as light, and one of the
    /// alpha.
    sums: Vec<f32>,
    lights: Vec<f32>,
    alphas: Vec<f32>,
    /// For each result the first pixel, the one after the last, and how much
    /// of these two is not in it.
    ends: Vec<(usize, usize, f32, f32)>,
    plain: Vec<u8>,
    lit: Vec<u8>,
    alpha: Vec<u8>,
    /// Pixels that were looked at, and those of them that are as good as
    /// black or white.
    all: usize,
    flat: usize,
}
impl Shrink {
    pub fn new(size: [usize; 2], order: Order) -> Option<Shrink> {
        if size.contains(&0) {
            return None;
        }
        let to = [0, 1].map(|i| order.need[i].clamp(1, size[i]));
        let ratio = size[0] as f64 / to[0] as f64;
        let ends = (0..to[0]).map(|i| {
            let a = i as f64 * ratio;
            let b = (a + ratio).min(size[0] as f64);
            let first = (a as usize).min(size[0] - 1);
            let end = (b.ceil() as usize).clamp(first + 1, size[0]);
            (
                first,
                end,
                (a - first as f64) as f32,
                (end as f64 - b) as f32,
            )
        });
        let planes = if order.greys { 1 } else { 3 };
        let is_same = size == to;
        let line = if is_same { 0 } else { size[0] };
        let pixels = to[0].checked_mul(to[1])?;
        Some(Shrink {
            size,
            to,
            greys: order.greys,
            paper: order.paper,
            line: Vec::new(),
            planes,
            next: 0,
            row: 0,
            sums: vec![0.0; line * planes],
            lights: vec![0.0; if order.paper { 0 } else { line * planes }],
            alphas: Vec::new(),
            ends: if is_same { Vec::new() } else { ends.collect() },
            plain: Vec::with_capacity(pixels * planes),
            lit: Vec::with_capacity(if is_same || order.paper {
                0
            } else {
                pixels * planes
            }),
            alpha: Vec::new(),
            all: 0,
            flat: 0,
        })
    }
    /// One row: a grey, a grey and its alpha, a color, or a color and its
    /// alpha for each pixel.
    pub fn row<const S: usize>(&mut self, row: &[u8]) {
        if !self.paper || S == 1 || S == 3 && !self.greys {
            return self.take::<S>(row);
        }
        let mut line = std::mem::take(&mut self.line);
        line.clear();
        for p in row.chunks_exact(S) {
            // What is seen through shows the paper.
            let on = |v: u8| match S {
                2 | 4 => {
                    let a = u32::from(p[S - 1]);
                    ((u32::from(v) * a + 255 * (255 - a) + 127) / 255) as u8
                }
                _ => v,
            };
            match (S, self.greys) {
                (2, _) => line.push(on(p[0])),
                (_, true) => line.push(on_grey_paper([on(p[0]), on(p[1]), on(p[2])])),
                (_, false) => line.extend([on(p[0]), on(p[1]), on(p[2])]),
            }
        }
        match S == 2 || self.greys {
            true => self.take::<1>(&line),
            false => self.take::<3>(&line),
        }
        self.line = line;
    }
    fn take<const S: usize>(&mut self, row: &[u8]) {
        if self.next == self.size[1] || row.len() != self.size[0] * S {
            return;
        }
        let y = self.next;
        self.next += 1;
        let is_clear = S % 2 == 0;
        let step = (self.size[0] * self.size[1] / 2000).max(1);
        let first = (step - y * self.size[0] % step) % step;
        for p in row.chunks_exact(S).skip(first).step_by(step) {
            self.all += 1;
            let bright = if S < 3 { p[0] } else { grey(p[0], p[1], p[2]) };
            self.flat += usize::from(!(12..=243).contains(&bright));
        }
        if self.ends.is_empty() {
            for p in row.chunks_exact(S) {
                match (S, self.greys) {
                    (1 | 2, true) => self.plain.push(p[0]),
                    (1 | 2, false) => self.plain.extend([p[0]; 3]),
                    (_, true) => self.plain.push(grey(p[0], p[1], p[2])),
                    (_, false) => self.plain.extend(&p[..3]),
                }
            }
            if is_clear {
                self.alpha.extend(row.chunks_exact(S).map(|p| p[S - 1]));
            }
            return;
        }
        if is_clear && self.alphas.is_empty() {
            self.alphas = vec![0.0; self.size[0]];
        }
        let ratio = self.size[1] as f64 / self.to[1] as f64;
        // It may be on the line between two.
        while self.row < self.to[1] {
            let from = self.row as f64 * ratio;
            let end = if self.row + 1 == self.to[1] {
                self.size[1] as f64
            } else {
                from + ratio
            };
            let much = (end.min(y as f64 + 1.0) - from.max(y as f64)) as f32;
            if much > 0.0 {
                self.add::<S>(row, much);
            }
            if end > y as f64 + 1.0 {
                return;
            }
            self.close();
        }
    }
    fn add<const S: usize>(&mut self, row: &[u8], much: f32) {
        let w = self.size[0];
        for k in 0..self.planes {
            let sums = &mut self.sums[k * w..(k + 1) * w];
            let of = |p: &[u8]| match S {
                1 | 2 => p[0],
                _ if self.greys => grey(p[0], p[1], p[2]),
                _ => p[k],
            };
            if self.paper {
                for (s, p) in sums.iter_mut().zip(row.chunks_exact(S)) {
                    *s += f32::from(of(p)) * much;
                }
                continue;
            }
            let lights = &mut self.lights[k * w..(k + 1) * w];
            for ((s, l), p) in sums.iter_mut().zip(lights).zip(row.chunks_exact(S)) {
                let v = f32::from(of(p));
                // The square is close to how much light a number is.
                *l += v * v * much;
                // What is not seen has no part in the color.
                *s += match S {
                    2 | 4 => v * f32::from(p[S - 1]) * (much / 255.0),
                    _ => v * much,
                };
            }
        }
        if S % 2 == 0 {
            for (s, p) in self.alphas.iter_mut().zip(row.chunks_exact(S)) {
                *s += f32::from(p[S - 1]) * much;
            }
        }
    }
    /// One row of those that are wanted is whole.
    fn close(&mut self) {
        let w = self.size[0];
        let part = self.to[0] as f32 / w as f32 * (self.to[1] as f32 / self.size[1] as f32);
        let along = |sums: &[f32], &(first, end, less, over): &(usize, usize, f32, f32)| {
            let own = &sums[first..end];
            let all: f32 = own.iter().sum();
            ((all - own[0] * less - own[own.len() - 1] * over) * part).max(0.0)
        };
        for e in &self.ends {
            let alpha = match self.alphas.is_empty() {
                true => 255.0,
                false => along(&self.alphas, e),
            };
            for k in 0..self.planes {
                let own = k * w..(k + 1) * w;
                let v = along(&self.sums[own.clone()], e);
                let v = if alpha > 0.0 { v * 255.0 / alpha } else { 0.0 };
                self.plain.push((v + 0.5) as u8);
                if !self.paper {
                    let light = along(&self.lights[own], e);
                    self.lit.push((light.sqrt() + 0.5) as u8);
                }
            }
            if !self.alphas.is_empty() {
                self.alpha.push((alpha + 0.5) as u8);
            }
        }
        self.sums.fill(0.0);
        self.lights.fill(0.0);
        self.alphas.fill(0.0);
        self.row += 1;
    }
    /// The picture for paper, which stays white where nothing came.
    pub fn sheet(mut self) -> Option<Sheet> {
        if self.plain.is_empty() {
            return None;
        }
        self.plain
            .resize(self.to[0] * self.to[1] * self.planes, 255);
        Some(Sheet {
            size: self.to.map(|n| n as u32),
            each: self.planes,
            pixels: self.plain,
        })
    }
    /// The picture. What never came of it is not seen.
    pub fn finish(mut self) -> Option<Image> {
        let pixels = self.to[0] * self.to[1];
        let have = self.plain.len() / self.planes;
        if have == 0 {
            return None;
        }
        if have < pixels {
            self.alpha.resize(have, 255);
            self.alpha.resize(pixels, 0);
            self.plain.resize(pixels * self.planes, 0);
        }
        let is_clear = self.alpha.iter().any(|a| *a < 255);
        let is_lit = !is_clear && !self.lit.is_empty() && self.flat * 3 < self.all;
        let color = if is_lit { self.lit } else { self.plain };
        let is_grey =
            self.planes == 1 || color.chunks_exact(3).all(|p| p[0] == p[1] && p[1] == p[2]);
        let grey = color.chunks_exact(self.planes).map(|p| p[0]);
        let rgba = match (is_grey, is_clear) {
            (true, false) if self.planes == 1 => color.into(),
            (true, false) => grey.collect(),
            (true, true) => grey.zip(&self.alpha).flat_map(|(v, a)| [v, *a]).collect(),
            (false, _) => {
                let mut out = Vec::with_capacity(pixels * 4);
                for (i, p) in color.chunks_exact(3).enumerate() {
                    let a = self.alpha.get(i).copied().unwrap_or(255);
                    out.extend([p[0], p[1], p[2], a]);
                }
                out.into()
            }
        };
        Some(Image {
            size: self.to.map(|n| n as u32),
            rgba,
        })
    }
}

/// The grey that makes of a color what the picture library of the other apps
/// does.
fn on_grey_paper([r, g, b]: [u8; 3]) -> u8 {
    ((u32::from(r) * 2126 + u32::from(g) * 7152 + u32::from(b) * 722) / 10000) as u8
}

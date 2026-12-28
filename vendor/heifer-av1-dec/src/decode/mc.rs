//! Inter prediction (§7.11.3): motion vector scaling, translation and warp filters, compound
//! masks, inter-intra blending and overlapped motion compensation.

use std::sync::OnceLock;

use super::inter::*;
use super::*;
use crate::frame::relative_dist;
use crate::motion::{self, Depth, Kind, Pixels, Raw, RefPlane, at_least};

fn round2_64(x: i64, n: u32) -> i64 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

fn round2_signed_64(x: i64, n: u32) -> i64 {
    if x >= 0 {
        round2_64(x, n)
    } else {
        -round2_64(-x, n)
    }
}

fn round2_signed_128(x: i128, n: u32) -> i128 {
    let r = |x: i128| if n == 0 { x } else { (x + (1 << (n - 1))) >> n };
    if x >= 0 { r(x) } else { -r(-x) }
}

/// The resolve divisor process (§7.11.3.7): `(divShift, divFactor)`.
fn resolve_divisor(d: i64) -> (u32, i64) {
    let a = d.unsigned_abs();
    let n = 63 - a.leading_zeros();
    let e = (a - (1 << n)) as i64;
    let f = if n > 8 {
        round2_64(e, n - 8)
    } else {
        e << (8 - n)
    };
    let factor = i64::from(DIV_LUT[f as usize]);
    (n + 14, if d < 0 { -factor } else { factor })
}

/// The setup shear process (§7.11.3.6): `alpha`, `beta`, `gamma`, `delta`, when `warpValid`.
fn setup_shear(p: &[i32; 6]) -> Option<[i32; 4]> {
    if p[2] == 0 {
        return None;
    }
    let clamp16 = |v: i64| v.clamp(-32768, 32767);
    let alpha0 = clamp16(i64::from(p[2]) - (1 << 16));
    let beta0 = clamp16(i64::from(p[3]));
    let (shift, factor) = resolve_divisor(i64::from(p[2]));
    let v = i64::from(p[4]) << 16;
    let gamma0 = clamp16(round2_signed_64(v * factor, shift));
    let w = i64::from(p[3]) * i64::from(p[4]);
    let delta0 = clamp16(i64::from(p[5]) - round2_signed_64(w * factor, shift) - (1 << 16));
    let reduce = |v: i64| (round2_signed_64(v, 6) << 6) as i32;
    let s = [
        reduce(alpha0),
        reduce(beta0),
        reduce(gamma0),
        reduce(delta0),
    ];
    let valid =
        4 * s[0].abs() + 7 * s[1].abs() < 1 << 16 && 4 * s[2].abs() + 4 * s[3].abs() < 1 << 16;
    valid.then_some(s)
}

/// How a block moves from a reference frame.
#[derive(Clone, Copy)]
pub(super) enum Motion {
    /// The motion vector scaling process: `[startX, startY, stepX, stepY]`, and `InterpFilters`.
    Translate([i32; 4], [u8; 2]),
    /// The parameters of a warp and those of its setup shear process.
    Warp([i32; 6], [i32; 4]),
}

/// A prediction from one reference frame.
#[derive(Clone, Copy)]
pub(super) struct Reference {
    /// `LAST_FRAME`…`ALTREF_FRAME`: a frame that exists.
    pub frame: u8,
    pub motion: Motion,
}

/// How the predictions of a block make its samples.
#[derive(Clone, Copy)]
pub(super) enum Blend {
    /// One reference.
    Single,
    Average,
    /// With `FwdWeight` and `BckWeight`.
    Distance((i32, i32)),
    /// With the mask that the luma of the block made.
    Masked(Mask),
    /// Over the intra prediction already painted: `interintra_mode`.
    InterIntra(u8),
    InterIntraWedge(Mask),
}

/// Where the mask of a block comes from.
#[derive(Clone, Copy)]
pub(super) enum Mask {
    Wedge {
        size: u8,
        sign: u8,
        index: u8,
    },
    /// `mask_type`
    Difference(bool),
}

/// The inter prediction of a block of a plane.
#[derive(Clone, Copy)]
pub(super) struct Inter {
    pub plane: u8,
    pub x: usize,
    pub y: usize,
    pub w: u8,
    pub h: u8,
    /// Filled in place: copies of what was just written part by part are slow. Only a compound has
    /// the second.
    pub references: [Reference; 2],
    pub blend: Blend,
}

/// Overlapped prediction from the motion of a neighbour, over what the block has.
#[derive(Clone, Copy)]
pub(super) struct Overlap {
    pub plane: u8,
    pub x: usize,
    pub y: usize,
    pub w: u8,
    pub h: u8,
    pub from_left: bool,
    pub reference: Reference,
}

/// A change of an inter frame that needs the samples of its block alone.
pub(super) enum Move {
    Block(Inter),
    Overlap(Overlap),
    /// The coefficients come from the same [`paint::Moves`].
    Residual(Residual),
}

pub(super) type Refs = [Option<Arc<RefFrame>>; 8];

impl Reference {
    const NONE: Self = Self {
        frame: 0,
        motion: Motion::Translate([0; 4], [0; 2]),
    };

    /// How many rows of luma of `rf` the prediction of a block needs, from the top.
    fn rows(
        &self,
        rf: &RefFrame,
        (sx, sy): (usize, usize),
        (x, y): (usize, usize),
        (w, h): (usize, usize),
    ) -> u32 {
        // The last row of the filters.
        let last = match self.motion {
            Motion::Translate([_, y, 1024, 1024], _) => i64::from(y >> 10) + h as i64 + 3,
            // The whole frame is put together.
            Motion::Translate(..) => i64::from(rf.frame_height),
            Motion::Warp(p, _) => {
                // The furthest of the blocks of 8x8, whose centers the warp moves, is in a corner.
                let x8 = if p[4] > 0 { w - 8 } else { 0 };
                let y8 = if p[5] > 0 { h - 8 } else { 0 };
                let (x, y) = (((x + x8 + 4) << sx) as i64, ((y + y8 + 4) << sy) as i64);
                let y4 = i64::from(p[4]) * x + i64::from(p[5]) * y + i64::from(p[1]);
                (y4 >> sy >> 16) + 8
            }
        };
        ((last + 1) << sy).clamp(1, i64::from(rf.frame_height)) as u32
    }
}

impl paint::Row {
    /// Notes the rows of the reference frames that the prediction of a block needs.
    fn needs(
        &mut self,
        refs: &Refs,
        references: &[Reference],
        sub: (usize, usize),
        at: (usize, usize),
        size: (usize, usize),
    ) {
        for r in references {
            let frame = usize::from(r.frame);
            if let Some(rf) = &refs[frame] {
                self.needs[frame] = self.needs[frame].max(r.rows(rf, sub, at, size));
            }
        }
    }
}

/// Makes the inter predictions, with memory reused from block to block.
pub(super) struct Mover<S: Sample> {
    bit_depth: u32,
    sub: (usize, usize),
    scratch: motion::Scratch<S>,
    raw: [Vec<i16>; 2],
    pixels: Vec<S>,
    /// `Mask`, `mask_w` entries per row, and its rows for a subsampled plane.
    mask: Vec<u8>,
    mask_w: usize,
    chroma_mask: Vec<u8>,
    /// For references of another size.
    wide: [Vec<i32>; 2],
}

/// A block of a plane: where it is, and what its samples need.
struct Area {
    plane: usize,
    at: (usize, usize),
    size: (usize, usize),
    sub: (usize, usize),
    depth: Depth,
}

impl Area {
    /// The plane of a reference frame.
    fn source<'a>(&self, rf: &'a RefFrame) -> RefPlane<'a> {
        let (sx, sy) = self.sub;
        RefPlane {
            bands: &rf.bands,
            band_log2: rf.band_log2 - if rf.band_log2 == WHOLE { 0 } else { sy as u32 },
            plane: self.plane,
            stride: (rf.stride + sx) >> sx,
            last_x: ((rf.upscaled_width as usize + sx) >> sx) as i32 - 1,
            last_y: ((rf.frame_height as usize + sy) >> sy) as i32 - 1,
        }
    }

    /// The samples that the prediction from a reference copies, if it filters none.
    fn copied<'b, S: Sample>(
        &self,
        refs: &'b Refs,
        reference: &Reference,
        buf: &'b mut Vec<S>,
    ) -> Option<(&'b [S], usize)> {
        let Motion::Translate([x, y, 1024, 1024], _) = reference.motion else {
            return None;
        };
        if (x | y) >> 6 & 15 != 0 {
            return None;
        }
        let rf = refs[usize::from(reference.frame)].as_deref()?;
        let (x, y, (w, h)) = (x >> 10, y >> 10, self.size);
        Some(self.source(rf).window(x, y, w, h, buf))
    }

    /// The prediction of the block from one reference, into `out`.
    fn predict<S: Sample, K: Kind<S>>(
        &self,
        refs: &Refs,
        reference: &Reference,
        (out, out_stride): (&mut [K::Out], usize),
        scratch: &mut motion::Scratch<S>,
        wide: &mut [Vec<i32>; 2],
    ) {
        // `FrameState::reference()` found it.
        let Some(rf) = refs[usize::from(reference.frame)].as_deref() else {
            return;
        };
        let src = self.source(rf);
        let (d, (w, h)) = (self.depth, self.size);
        match reference.motion {
            Motion::Warp(p, shear) => {
                motion::warp::<S, K>(
                    &src, self.sub, self.at, self.size, &p, shear, d, out, out_stride, scratch,
                );
            }
            Motion::Translate([x, y, 1024, 1024], filters) => {
                motion::translate::<S, K>(
                    &src,
                    (x, y),
                    self.size,
                    filters,
                    d,
                    out,
                    out_stride,
                    scratch,
                );
            }
            Motion::Translate([x, y, step_x, step_y], filters) => {
                let [tmp, pred] = wide;
                let Some(planes) = rf.whole().and_then(S::planes) else {
                    return;
                };
                predict::block_inter_into(
                    &planes[self.plane],
                    src.last_x as usize + 1,
                    src.last_x,
                    src.last_y,
                    x,
                    y,
                    step_x,
                    step_y,
                    w,
                    h,
                    filters.map(usize::from),
                    [d.round0, K::round1(d)],
                    tmp,
                    pred,
                );
                for (out, pred) in out.chunks_mut(out_stride).zip(pred.chunks(w)).take(h) {
                    for (out, &v) in out.iter_mut().zip(pred) {
                        *out = K::rounded(v, d.max);
                    }
                }
            }
        }
    }
}

/// The planes that `plane` stands for: both of chroma have the same predictions.
fn alike(plane: usize) -> std::ops::Range<usize> {
    plane..plane + 1 + usize::from(plane > 0)
}

/// The samples of a plane from the top left corner of a block, and its stride.
pub(super) fn corner<S: Sample>(plane: &mut Plane<S>, x: usize, y: usize) -> (&mut [S], usize) {
    let start = plane.idx(x, y);
    (&mut plane.data[start..], plane.stride)
}

impl<S: Sample> Mover<S> {
    pub fn new(bit_depth: u32, sub: (usize, usize)) -> Self {
        Self {
            bit_depth,
            sub,
            scratch: motion::Scratch::default(),
            raw: Default::default(),
            pixels: Vec::new(),
            mask: Vec::new(),
            mask_w: 0,
            chroma_mask: Vec::new(),
            wide: Default::default(),
        }
    }

    fn area(&self, plane: u8, at: (usize, usize), w: u8, h: u8) -> Area {
        Area {
            plane: usize::from(plane),
            at,
            size: (usize::from(w), usize::from(h)),
            sub: if plane > 0 { self.sub } else { (0, 0) },
            depth: Depth::new(self.bit_depth),
        }
    }

    /// The inter prediction process (§7.11.3.1), without the overlapped prediction, into `out`:
    /// samples from the corner of the block, and their stride.
    pub fn block(&mut self, (out, stride): (&mut [S], usize), refs: &Refs, op: &Inter) {
        let area = self.area(op.plane, (op.x, op.y), op.w, op.h);
        let ((w, h), d) = (area.size, area.depth);
        let Self {
            bit_depth,
            scratch,
            raw,
            pixels,
            mask,
            mask_w,
            chroma_mask,
            wide,
            ..
        } = self;
        match &op.blend {
            Blend::Single => {
                let r = &op.references[0];
                area.predict::<S, Pixels>(refs, r, (out, stride), scratch, wide);
            }
            Blend::Average | Blend::Distance(_) | Blend::Masked(_) => {
                let both = &op.references;
                if matches!(op.blend, Blend::Average) {
                    if let Some(a) = area.copied(refs, &both[0], &mut scratch.window) {
                        if let Some(b) = area.copied(refs, &both[1], pixels) {
                            return motion::average_whole(a, b, (w, h), out, stride);
                        }
                    }
                }
                let [a, b] = raw.each_mut().map(|raw| at_least(raw, w * h));
                area.predict::<S, Raw>(refs, &both[0], (a, w), scratch, wide);
                area.predict::<S, Raw>(refs, &both[1], (b, w), scratch, wide);
                match op.blend {
                    Blend::Distance(weights) => {
                        motion::weighted((a, b), weights, w, d, out, stride);
                    }
                    Blend::Masked(from) => {
                        if area.plane == 0 {
                            match from {
                                Mask::Wedge { size, sign, index } => {
                                    wedge_mask(size, sign, index, mask);
                                }
                                Mask::Difference(inverse) => {
                                    motion::difference_mask(a, b, *bit_depth, d.post, inverse, mask)
                                }
                            }
                            *mask_w = w;
                        }
                        let mask = subsampled_mask(mask, *mask_w, area.sub, (w, h), chroma_mask);
                        motion::masked((a, b), mask, w, d, out, stride);
                    }
                    _ => motion::average(a, b, w, d, out, stride),
                }
            }
            Blend::InterIntra(_) | Blend::InterIntraWedge(_) => {
                let r = &op.references[0];
                let pred = at_least(pixels, w * h);
                area.predict::<S, Pixels>(refs, r, (pred, w), scratch, wide);
                let rows = out.chunks_mut(stride).zip(pred.chunks_exact(w)).enumerate();
                if let &Blend::InterIntra(mode) = &op.blend {
                    let weights = &II_WEIGHTS_1D;
                    let scale = 128 / w.max(h);
                    for (i, (out, pred)) in rows {
                        let out = &mut out[..w];
                        let row = weights[i * scale];
                        let columns = weights.iter().step_by(scale).copied();
                        match mode {
                            1 => motion::blend(out, pred, std::iter::repeat(row)),
                            2 => motion::blend(out, pred, columns),
                            3 => motion::blend(out, pred, columns.map(|m| m.max(row))),
                            _ => motion::blend(out, pred, std::iter::repeat(32)),
                        }
                    }
                } else {
                    if let (0, &Blend::InterIntraWedge(Mask::Wedge { size, sign, index })) =
                        (area.plane, &op.blend)
                    {
                        wedge_mask(size, sign, index, mask);
                        *mask_w = w;
                    }
                    let mask = subsampled_mask(mask, *mask_w, area.sub, (w, h), chroma_mask);
                    for (i, (out, pred)) in rows {
                        motion::blend(&mut out[..w], pred, mask[i * w..][..w].iter().copied());
                    }
                }
            }
        }
    }

    /// `predict_overlap()` and the overlap blending process (§7.11.3.10).
    pub fn overlap(&mut self, (out, stride): (&mut [S], usize), refs: &Refs, op: &Overlap) {
        let area = self.area(op.plane, (op.x, op.y), op.w, op.h);
        let (w, h) = area.size;
        let pred = at_least(&mut self.pixels, w * h);
        let (scratch, wide) = (&mut self.scratch, &mut self.wide);
        area.predict::<S, Pixels>(refs, &op.reference, (pred, w), scratch, wide);
        let rows = out.chunks_mut(stride);
        let mask = obmc_mask(if op.from_left { w } else { h });
        for (i, (out, pred)) in rows.zip(pred.chunks_exact(w)).enumerate() {
            let out = &mut out[..w];
            if op.from_left {
                motion::blend(out, pred, mask.iter().copied());
            } else {
                motion::blend(out, pred, std::iter::repeat(mask[i]));
            }
        }
    }
}

/// The mask of a plane from that of the luma (§7.11.3.14), `size.0` entries per row.
fn subsampled_mask<'a>(
    mask: &'a [u8],
    mask_w: usize,
    (sx, sy): (usize, usize),
    (w, h): (usize, usize),
    buf: &'a mut Vec<u8>,
) -> &'a [u8] {
    if sx == 0 {
        return mask;
    }
    let buf = at_least(buf, w * h);
    for (i, out) in buf.chunks_exact_mut(w).enumerate() {
        let top = mask[(i << sy) * mask_w..][..2 * w].chunks_exact(2);
        let bottom = mask[((i << sy) + sy) * mask_w..][..2 * w].chunks_exact(2);
        // 4:2:2 counts its only row twice, which rounds the same.
        for ((out, t), b) in out.iter_mut().zip(top).zip(bottom) {
            let sum: u16 = [t[0], t[1], b[0], b[1]].map(u16::from).iter().sum();
            *out = ((sum + 2) >> 2) as u8;
        }
    }
    buf
}

/// `MasterMask` of `initialise_wedge_mask_table()`, per wedge direction.
fn master_masks() -> &'static [[[u8; 64]; 64]; 6] {
    const HORIZONTAL: usize = 0;
    const VERTICAL: usize = 1;
    const OBLIQUE27: usize = 2;
    const OBLIQUE63: usize = 3;
    const OBLIQUE117: usize = 4;
    const OBLIQUE153: usize = 5;
    static MASKS: OnceLock<Box<[[[u8; 64]; 64]; 6]>> = OnceLock::new();
    MASKS.get_or_init(|| {
        let mut m = Box::new([[[0u8; 64]; 64]; 6]);
        let at = |t: &[u8; 64], i: isize| t[i.clamp(0, 63) as usize];
        for j in 0..64 {
            let mut shift = 16;
            for i in (0..64).step_by(2) {
                m[OBLIQUE63][i][j] = at(&WEDGE_MASTER_OBLIQUE_EVEN, j as isize - shift);
                shift -= 1;
                m[OBLIQUE63][i + 1][j] = at(&WEDGE_MASTER_OBLIQUE_ODD, j as isize - shift);
                m[VERTICAL][i][j] = WEDGE_MASTER_VERTICAL[j];
                m[VERTICAL][i + 1][j] = WEDGE_MASTER_VERTICAL[j];
            }
        }
        for i in 0..64 {
            for j in 0..64 {
                let msk = m[OBLIQUE63][i][j];
                m[OBLIQUE27][j][i] = msk;
                m[OBLIQUE117][i][63 - j] = 64 - msk;
                m[OBLIQUE153][63 - j][i] = 64 - msk;
                m[HORIZONTAL][j][i] = m[VERTICAL][i][j];
            }
        }
        m
    })
}

/// `WedgeMasks[ size ][ sign ][ index ]`.
fn wedge_mask(size: u8, sign: u8, index: u8, mask: &mut Vec<u8>) {
    let [size, sign, index] = [size, sign, index].map(usize::from);
    let w4 = NUM_4X4_BLOCKS_WIDE[size];
    let h4 = NUM_4X4_BLOCKS_HIGH[size];
    let shape = match h4.cmp(&w4) {
        std::cmp::Ordering::Greater => 0,
        std::cmp::Ordering::Less => 1,
        std::cmp::Ordering::Equal => 2,
    };
    let (w, h) = (4 * usize::from(w4), 4 * usize::from(h4));
    let [dir, xo, yo] = WEDGE_CODEBOOK[shape][index].map(usize::from);
    let (xoff, yoff) = (32 - ((xo * w) >> 3), 32 - ((yo * h) >> 3));
    let m = &master_masks()[dir];
    let sum: usize = (0..w)
        .map(|i| usize::from(m[yoff][xoff + i]))
        .sum::<usize>()
        + (1..h)
            .map(|i| usize::from(m[yoff + i][xoff]))
            .sum::<usize>();
    let avg = (sum + (w + h - 1) / 2) / (w + h - 1);
    let flip = usize::from(avg < 32);
    mask.clear();
    for row in &m[yoff..yoff + h] {
        let row = &row[xoff..xoff + w];
        if sign == flip {
            mask.extend_from_slice(row);
        } else {
            mask.extend(row.iter().map(|v| 64 - v));
        }
    }
}

fn obmc_mask(len: usize) -> &'static [u8] {
    match len {
        2 => &OBMC_MASK_2,
        4 => &OBMC_MASK_4,
        8 => &OBMC_MASK_8,
        16 => &OBMC_MASK_16,
        _ => &OBMC_MASK_32,
    }
}

impl<S: Sample> FrameState<'_, S> {
    fn reference(&self, r: i8) -> Result<&RefFrame, Error> {
        self.refs
            .get(r as usize)
            .and_then(|r| r.as_deref())
            .ok_or(Error::Invalid("reference to an empty slot"))
    }

    /// `xScale` and `yScale` of a reference frame.
    fn ref_scale(&self, rf: &RefFrame) -> (i64, i64) {
        // Almost always, and without divisions.
        if (rf.upscaled_width, rf.frame_height) == (self.fh.frame_width, self.fh.frame_height) {
            return (1 << 14, 1 << 14);
        }
        let (fw, fh) = (
            i64::from(self.fh.frame_width),
            i64::from(self.fh.frame_height),
        );
        (
            ((i64::from(rf.upscaled_width) << 14) + fw / 2) / fw,
            ((i64::from(rf.frame_height) << 14) + fh / 2) / fh,
        )
    }

    /// `is_scaled( refFrame )`.
    pub(super) fn is_scaled(&self, r: i8) -> bool {
        self.reference(r)
            .is_ok_and(|rf| self.ref_scale(rf) != (1 << 14, 1 << 14))
    }

    /// The global motion of the blocks from each reference frame, where it is a warp, with its
    /// setup shear process.
    pub(super) fn global_warps(&self) -> [Option<([i32; 6], [i32; 4])>; 8] {
        std::array::from_fn(|r| {
            let gm = self.fh.gm_params[r];
            let warps = self.fh.gm_types[r] > TRANSLATION && !self.is_scaled(r as i8);
            warps.then(|| Some((gm, setup_shear(&gm)?))).flatten()
        })
    }

    /// The motion vector scaling process (§7.11.3.3): `[startX, startY, stepX, stepY]`.
    fn scale_mv(
        &self,
        rf: &RefFrame,
        plane: usize,
        x: usize,
        y: usize,
        mv: [i32; 2],
    ) -> Result<[i32; 4], Error> {
        let (sx, sy) = self.sub(plane);
        if (rf.upscaled_width, rf.frame_height) == (self.fh.frame_width, self.fh.frame_height) {
            // What follows comes to this without a scale.
            let start =
                |at: usize, mv: i32, sub: usize| (((at as i32) << 4) + ((2 * mv) >> sub)) * 64 + 32;
            return Ok([start(x, mv[1], sx), start(y, mv[0], sy), 1 << 10, 1 << 10]);
        }
        let (fw, fh) = (
            i64::from(self.fh.frame_width),
            i64::from(self.fh.frame_height),
        );
        let (rw, rh) = (i64::from(rf.upscaled_width), i64::from(rf.frame_height));
        if 2 * fw < rw || 2 * fh < rh || fw > 16 * rw || fh > 16 * rh {
            return Err(Error::Invalid("reference frame size"));
        }
        let (x_scale, y_scale) = self.ref_scale(rf);
        let orig_x = ((x as i64) << 4) + ((2 * i64::from(mv[1])) >> sx) + 8;
        let orig_y = ((y as i64) << 4) + ((2 * i64::from(mv[0])) >> sy) + 8;
        let start_x = round2_signed_64(orig_x * x_scale - (8 << 14), 8) + 32;
        let start_y = round2_signed_64(orig_y * y_scale - (8 << 14), 8) + 32;
        Ok([
            start_x as i32,
            start_y as i32,
            round2_signed_64(x_scale, 4) as i32,
            round2_signed_64(y_scale, 4) as i32,
        ])
    }

    /// Puts in `out` the translation of the block of `plane` at `x`, `y` by the motion vector `list` of unit
    /// `cand`, with its filters.
    fn translation(
        &self,
        plane: usize,
        x: usize,
        y: usize,
        cand: usize,
        list: usize,
        out: &mut Reference,
    ) -> Result<(), Error> {
        let frame = self.units[cand].refs[list];
        let rf = self.reference(frame)?;
        let start = self.scale_mv(rf, plane, x, y, self.units[cand].mv(list))?;
        *out = Reference {
            frame: frame as u8,
            motion: Motion::Translate(start, self.units[cand].filters),
        };
        Ok(())
    }
}

impl<S: Sample> TileDecoder<'_, S> {
    /// `compute_prediction()` of an inter block (of an inter frame).
    pub(super) fn predict_inter_block(&mut self) -> Result<(), Error> {
        let (row, col, size) = (self.b.row, self.b.col, self.b.size);
        let sb_mask = if self.f.seq.use_128x128_superblock {
            31
        } else {
            15
        };
        for plane in 0..1 + usize::from(self.b.has_chroma) {
            let plane_size = self.residual_size(size, plane);
            let n4w = usize::from(NUM_4X4_BLOCKS_WIDE[plane_size]);
            let n4h = usize::from(NUM_4X4_BLOCKS_HIGH[plane_size]);
            let (sx, sy) = self.plane_sub(plane);
            let (base_x, base_y) = ((col >> sx) * 4, (row >> sy) * 4);
            if self.b.ref_frame[1] == INTRA_FRAME {
                // The intra half of an inter-intra block.
                let (sr, sc) = ((row & sb_mask) >> sy, (col & sb_mask) >> sx);
                let flags = &self.block_decoded[plane];
                let b = &self.b;
                let intra = IntraBlock {
                    x: base_x,
                    y: base_y,
                    log2w: 2 + u32::from(MI_WIDTH_LOG2[plane_size]),
                    log2h: 2 + u32::from(MI_HEIGHT_LOG2[plane_size]),
                    have_left: if plane == 0 {
                        b.avail_l
                    } else {
                        b.avail_l_chroma
                    },
                    have_above: if plane == 0 {
                        b.avail_u
                    } else {
                        b.avail_u_chroma
                    },
                    have_above_right: flags[sr] >> (sc + n4w + 1) & 1 != 0,
                    have_below_left: flags[sr + n4h + 1] & 1 << sc != 0,
                    // II_DC_PRED, II_V_PRED, II_H_PRED, II_SMOOTH_PRED.
                    mode: [DC_PRED, 1, 2, SMOOTH_PRED][usize::from(b.interintra_mode)],
                    angle_delta: 0,
                    filter_intra_mode: None,
                    edge_filter: self.f.seq.enable_intra_edge_filter,
                    smooth_neighbour: self.f.seq.enable_intra_edge_filter
                        && self.filter_type(plane),
                    max_x: ((self.f.mi_cols * 4) >> sx) - 1,
                    max_y: ((self.f.mi_rows * 4) >> sy) - 1,
                    bit_depth: self.f.bit_depth,
                };
                for plane in alike(plane) {
                    if let Some(queue) = &mut self.queue {
                        let op = Op::Intra(plane as u8, Intra::of(&intra));
                        queue.row.batch.ops.push(op);
                    } else {
                        let out = &mut self.f.planes[plane];
                        predict::predict_intra(out, &intra, &mut self.paint.intra);
                    }
                }
            }
            let (mut cand_row, mut cand_col) = ((row >> sy) << sy, (col >> sx) << sx);
            let (mut pred_w, mut pred_h) = ((4 * self.b.bw4) >> sx, (4 * self.b.bh4) >> sy);
            // Only chroma blocks that take in luma blocks before this one have other units.
            let several = (cand_row, cand_col) != (row, col);
            let some_use_intra = several
                && (0..n4h << sy).any(|r| {
                    (0..n4w << sx).any(|c| {
                        self.f.units[self.f.mi(cand_row + r, cand_col + c)].refs[0] == INTRA_FRAME
                    })
                });
            if some_use_intra {
                (pred_w, pred_h) = (n4w * 4, n4h * 4);
                (cand_row, cand_col) = (row, col);
            }
            for (r, y) in (0..n4h * 4).step_by(pred_h).enumerate() {
                for (c, x) in (0..n4w * 4).step_by(pred_w).enumerate() {
                    self.predict_inter(
                        plane,
                        base_x + x,
                        base_y + y,
                        pred_w,
                        pred_h,
                        cand_row + r,
                        cand_col + c,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// The inter prediction process (§7.11.3.1).
    #[allow(clippy::too_many_arguments)]
    fn predict_inter(
        &mut self,
        plane: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        cand_row: usize,
        cand_col: usize,
    ) -> Result<(), Error> {
        let cand = self.f.mi(cand_row, cand_col);
        let refs = self.f.units[cand].refs;
        let compound = refs[1] > INTRA_FRAME;
        let fh = self.f.fh;
        if plane == 0 && self.b.motion_mode == LOCALWARP {
            self.b.local_warp = self
                .warp_estimation()
                .and_then(|p| Some((p, setup_shear(&p)?)));
        }
        let global = self.b.y_mode == GLOBALMV || self.b.y_mode == GLOBAL_GLOBALMV;
        let mut op = Inter {
            plane: plane as u8,
            x,
            y,
            w: w as u8,
            h: h as u8,
            references: [Reference::NONE; 2],
            blend: Blend::Single,
        };
        let used = 1 + usize::from(compound);
        for (list, out) in op.references[..used].iter_mut().enumerate() {
            let rf = refs[list];
            let warp = if w < 8 || h < 8 || fh.force_integer_mv {
                None
            } else if self.b.motion_mode == LOCALWARP && self.b.local_warp.is_some() {
                self.b.local_warp
            } else if global {
                self.global_warps[rf as usize]
            } else {
                None
            };
            match warp {
                Some((p, shear)) => {
                    self.f.reference(rf)?;
                    *out = Reference {
                        frame: rf as u8,
                        motion: Motion::Warp(p, shear),
                    };
                }
                None => self.f.translation(plane, x, y, cand, list, out)?,
            }
        }
        let b = &self.b;
        if b.ref_frame[1] != INTRA_FRAME {
            // Nothing reads the rows past the last unit. At least 8 are left in each plane, for blocks
            // of 4 have other filters, and warps make 8 at a time.
            let rows = 4 * (self.f.mi_rows - b.row);
            let warps = |r: &Reference| matches!(r.motion, Motion::Warp(..));
            let rows = if op.references[..used].iter().any(warps) {
                rows.next_multiple_of(16)
            } else {
                rows.max(16)
            };
            op.h = h.min(rows >> self.f.sub(plane).1) as u8;
        }
        let wedge = Mask::Wedge {
            size: b.size as u8,
            sign: b.wedge_sign as u8,
            index: b.wedge_index as u8,
        };
        op.blend = if compound {
            match b.compound_type {
                COMPOUND_DISTANCE => Blend::Distance(self.distance_weights(cand)),
                COMPOUND_WEDGE => Blend::Masked(wedge),
                COMPOUND_DIFFWTD => Blend::Masked(Mask::Difference(b.mask_type)),
                _ => Blend::Average,
            }
        } else if b.ref_frame[1] != INTRA_FRAME {
            Blend::Single
        } else if b.wedge_interintra {
            Blend::InterIntraWedge(wedge)
        } else {
            Blend::InterIntra(b.interintra_mode)
        };
        if let Some(queue) = &mut self.queue {
            let (refs, sub) = (&op.references[..used], self.f.sub(plane));
            let size = (w, usize::from(op.h));
            queue.row.needs(&self.f.refs, refs, sub, (x, y), size);
            for plane in alike(plane) {
                op.plane = plane as u8;
                if self.b.ref_frame[1] == INTRA_FRAME {
                    queue.row.batch.ops.push(Op::InterIntra(Box::new(op)));
                } else {
                    queue.row.moves.ops.push(Move::Block(op));
                }
            }
        } else {
            for plane in alike(plane) {
                op.plane = plane as u8;
                let out = corner(&mut self.f.planes[plane], x, y);
                self.paint.inter.block(out, &self.f.refs, &op);
            }
        }
        if self.b.motion_mode == OBMC {
            self.overlapped(plane, w, h)?;
        }
        Ok(())
    }

    /// The distance weights process (§7.11.3.15): `(FwdWeight, BckWeight)`.
    fn distance_weights(&self, cand: usize) -> (i32, i32) {
        let refs = self.f.units[cand].refs;
        let fh = self.f.fh;
        let dist = |l: usize| {
            relative_dist(self.f.seq, fh.order_hints[refs[l] as usize], fh.order_hint)
                .abs()
                .clamp(0, 31)
        };
        let (d0, d1) = (dist(1), dist(0));
        let order = usize::from(d0 <= d1);
        let i = if d0 == 0 || d1 == 0 {
            3
        } else {
            (0..3)
                .find(|&i| {
                    let c0 = i32::from(QUANT_DIST_WEIGHT[i][order]);
                    let c1 = i32::from(QUANT_DIST_WEIGHT[i][1 - order]);
                    if order == 1 {
                        d0 * c0 > d1 * c1
                    } else {
                        d0 * c0 < d1 * c1
                    }
                })
                .unwrap_or(3)
        };
        (
            i32::from(QUANT_DIST_LOOKUP[i][order]),
            i32::from(QUANT_DIST_LOOKUP[i][1 - order]),
        )
    }

    /// The warp estimation process (§7.11.3.8): `LocalWarpParams` when `LocalValid`.
    fn warp_estimation(&self) -> Option<[i32; 6]> {
        let b = &self.b;
        let mut a = [[0i64; 2]; 2];
        let (mut bx, mut by) = ([0i64; 2], [0i64; 2]);
        let mid_y = (b.row * 4 + b.bh4 * 2) as i64 - 1;
        let mid_x = (b.col * 4 + b.bw4 * 2) as i64 - 1;
        let (suy, sux) = (mid_y * 8, mid_x * 8);
        let (duy, dux) = (suy + i64::from(b.mv[0][0]), sux + i64::from(b.mv[0][1]));
        let ls = |a: i64, b: i64| ((a * b) >> 2) + (a + b);
        for c in &self.cand_list[..b.num_samples] {
            let (sy, sx) = (i64::from(c[0]) - suy, i64::from(c[1]) - sux);
            let (dy, dx) = (i64::from(c[2]) - duy, i64::from(c[3]) - dux);
            if (sx - dx).abs() < 256 && (sy - dy).abs() < 256 {
                a[0][0] += ls(sx, sx) + 8;
                a[0][1] += ls(sx, sy) + 4;
                a[1][1] += ls(sy, sy) + 8;
                bx[0] += ls(sx, dx) + 8;
                bx[1] += ls(sy, dx) + 4;
                by[0] += ls(sx, dy) + 4;
                by[1] += ls(sy, dy) + 8;
            }
        }
        let det = a[0][0] * a[1][1] - a[0][1] * a[0][1];
        if det == 0 {
            return None;
        }
        let (shift, mut factor) = resolve_divisor(det);
        let mut shift = shift as i32 - 16;
        if shift < 0 {
            factor <<= -shift;
            shift = 0;
        }
        let div = |v: i64| round2_signed_128(i128::from(v) * i128::from(factor), shift as u32);
        const CLAMP: i128 = 1 << 13;
        let nondiag = |v: i64| div(v).clamp(-CLAMP + 1, CLAMP - 1) as i32;
        let diag = |v: i64| div(v).clamp((1 << 16) - CLAMP + 1, (1 << 16) + CLAMP - 1) as i32;
        let mut p = [0i32; 6];
        p[2] = diag(a[1][1] * bx[0] - a[0][1] * bx[1]);
        p[3] = nondiag(-a[0][1] * bx[0] + a[0][0] * bx[1]);
        p[4] = nondiag(a[1][1] * by[0] - a[0][1] * by[1]);
        p[5] = diag(-a[0][1] * by[0] + a[0][0] * by[1]);
        let (mvx, mvy) = (i64::from(b.mv[0][1]), i64::from(b.mv[0][0]));
        let vx =
            mvx * (1 << 13) - (mid_x * (i64::from(p[2]) - (1 << 16)) + mid_y * i64::from(p[3]));
        let vy =
            mvy * (1 << 13) - (mid_x * i64::from(p[4]) + mid_y * (i64::from(p[5]) - (1 << 16)));
        p[0] = vx.clamp(-(1 << 23), (1 << 23) - 1) as i32;
        p[1] = vy.clamp(-(1 << 23), (1 << 23) - 1) as i32;
        Some(p)
    }

    /// The overlapped motion compensation process (§7.11.3.9).
    fn overlapped(&mut self, plane: usize, w: usize, h: usize) -> Result<(), Error> {
        let (row, col, size) = (self.b.row, self.b.col, self.b.size);
        let (sx, sy) = self.plane_sub(plane);
        if self.b.avail_u && self.residual_size(size, plane) >= BLOCK_8X8 {
            let n_limit = 4.min(usize::from(MI_WIDTH_LOG2[size]));
            let (mut n, mut x4) = (0, col);
            while n < n_limit && x4 < self.f.mi_cols.min(col + self.b.bw4) {
                let cand = self.f.mi(row - 1, x4 | 1);
                let step4 = usize::from(NUM_4X4_BLOCKS_WIDE[usize::from(self.f.units[cand].size)])
                    .clamp(2, 16);
                if self.f.units[cand].refs[0] > INTRA_FRAME {
                    n += 1;
                    let pred_w = w.min((step4 * 4) >> sx);
                    let pred_h = (h >> 1).min(32 >> sy);
                    self.predict_overlap(plane, cand, x4, row, pred_w, pred_h, false)?;
                }
                x4 += step4;
            }
        }
        if self.b.avail_l {
            let n_limit = 4.min(usize::from(MI_HEIGHT_LOG2[size]));
            let (mut n, mut y4) = (0, row);
            while n < n_limit && y4 < self.f.mi_rows.min(row + self.b.bh4) {
                let cand = self.f.mi(y4 | 1, col - 1);
                let step4 = usize::from(NUM_4X4_BLOCKS_HIGH[usize::from(self.f.units[cand].size)])
                    .clamp(2, 16);
                if self.f.units[cand].refs[0] > INTRA_FRAME {
                    n += 1;
                    let pred_w = (w >> 1).min(32 >> sx);
                    let pred_h = h.min((step4 * 4) >> sy);
                    self.predict_overlap(plane, cand, col, y4, pred_w, pred_h, true)?;
                }
                y4 += step4;
            }
        }
        Ok(())
    }

    /// `predict_overlap()`.
    #[allow(clippy::too_many_arguments)]
    fn predict_overlap(
        &mut self,
        plane: usize,
        cand: usize,
        x4: usize,
        y4: usize,
        w: usize,
        h: usize,
        from_left: bool,
    ) -> Result<(), Error> {
        let (sx, sy) = self.plane_sub(plane);
        let (x, y) = ((x4 * 4) >> sx, (y4 * 4) >> sy);
        let mut op = Overlap {
            plane: plane as u8,
            x,
            y,
            w: w as u8,
            h: h as u8,
            from_left,
            reference: Reference::NONE,
        };
        self.f
            .translation(plane, x, y, cand, 0, &mut op.reference)?;
        if let Some(queue) = &mut self.queue {
            let refs = std::slice::from_ref(&op.reference);
            queue
                .row
                .needs(&self.f.refs, refs, (sx, sy), (x, y), (w, h));
            for plane in alike(plane) {
                op.plane = plane as u8;
                queue.row.moves.ops.push(Move::Overlap(op));
            }
        } else {
            for plane in alike(plane) {
                op.plane = plane as u8;
                let out = corner(&mut self.f.planes[plane], x, y);
                self.paint.inter.overlap(out, &self.f.refs, &op);
            }
        }
        Ok(())
    }
}

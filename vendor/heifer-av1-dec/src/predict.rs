//! Intra prediction (AV1 §7.11.2): predicts a transform block from the reconstructed samples
//! above and to its left. Also the block inter prediction of §7.11.3.4, which intra block copy
//! uses on the frame being decoded.

use crate::chunks::InChunks;
use std::ops::{Add, BitAnd, BitOr, Mul, Not, Shr};

use crate::decode::filter::store_square;
use crate::spec_tables::{
    DR_INTRA_DERIVATIVE, INTRA_EDGE_KERNEL, INTRA_FILTER_TAPS, MODE_TO_ANGLE, SM_WEIGHTS_TX_4X4,
    SM_WEIGHTS_TX_8X8, SM_WEIGHTS_TX_16X16, SM_WEIGHTS_TX_32X32, SM_WEIGHTS_TX_64X64,
    SUBPEL_FILTERS,
};

/// `DC_PRED`.
pub const DC_PRED: u8 = 0;
/// `V_PRED`, the first directional mode.
pub const V_PRED: u8 = 1;
/// `D67_PRED`, the last directional mode.
pub const D67_PRED: u8 = 8;
/// `SMOOTH_PRED`.
pub const SMOOTH_PRED: u8 = 9;
/// `SMOOTH_V_PRED`.
pub const SMOOTH_V_PRED: u8 = 10;
/// `SMOOTH_H_PRED`.
pub const SMOOTH_H_PRED: u8 = 11;

/// `is_directional_mode()`.
pub fn is_directional(mode: u8) -> bool {
    (V_PRED..=D67_PRED).contains(&mode)
}

mod private {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
}

/// Sample storage type for decoded AV1 planes (`u8` for 8-bit, `u16` for 10/12-bit).
pub trait Sample:
    private::Sealed
    + bytemuck::Pod
    + Ord
    + Default
    + Into<i32>
    + Add<Output = Self>
    + Mul<Output = Self>
    + BitAnd<Output = Self>
    + BitOr<Output = Self>
    + Not<Output = Self>
    + Shr<u32, Output = Self>
    + Send
    + Sync
    + crate::motion::Lanes
    + 'static
{
    const ZERO: Self;
    fn to_i32(self) -> i32;
    fn to_i16(self) -> i16;
    fn to_u16(self) -> u16;
    fn from_i32(v: i32) -> Self;
    fn from_i16(v: i16) -> Self;
    fn from_u16(v: u16) -> Self;
    fn from_i32_clamped(v: i32, max: i32) -> Self;
    fn saturating_add(self, other: Self) -> Self;
    fn saturating_sub(self, other: Self) -> Self;
    fn abs_diff(self, other: Self) -> Self;
    fn into_sample_planes(planes: Vec<Vec<Self>>) -> crate::decode::SamplePlanes;
    /// The planes, if their samples have this type.
    fn planes(planes: &crate::decode::SamplePlanes) -> Option<&[Vec<Self>]>;
}

impl Sample for u8 {
    const ZERO: Self = 0;
    #[inline(always)]
    fn to_i32(self) -> i32 {
        i32::from(self)
    }
    #[inline(always)]
    fn to_i16(self) -> i16 {
        i16::from(self)
    }
    #[inline(always)]
    fn to_u16(self) -> u16 {
        u16::from(self)
    }
    #[inline(always)]
    fn from_i32(v: i32) -> Self {
        v as u8
    }
    #[inline(always)]
    fn from_i16(v: i16) -> Self {
        v as u8
    }
    #[inline(always)]
    fn from_u16(v: u16) -> Self {
        v as u8
    }
    #[inline(always)]
    fn from_i32_clamped(v: i32, max: i32) -> Self {
        v.clamp(0, max) as u8
    }
    #[inline(always)]
    fn saturating_add(self, other: Self) -> Self {
        self.saturating_add(other)
    }
    #[inline(always)]
    fn saturating_sub(self, other: Self) -> Self {
        self.saturating_sub(other)
    }
    #[inline(always)]
    fn abs_diff(self, other: Self) -> Self {
        self.abs_diff(other)
    }
    #[inline(always)]
    fn into_sample_planes(planes: Vec<Vec<Self>>) -> crate::decode::SamplePlanes {
        crate::decode::SamplePlanes::U8(planes)
    }
    #[inline(always)]
    fn planes(planes: &crate::decode::SamplePlanes) -> Option<&[Vec<Self>]> {
        match planes {
            crate::decode::SamplePlanes::U8(planes) => Some(planes),
            _ => None,
        }
    }
}

impl Sample for u16 {
    const ZERO: Self = 0;
    #[inline(always)]
    fn to_i32(self) -> i32 {
        i32::from(self)
    }
    #[inline(always)]
    fn to_i16(self) -> i16 {
        self as i16
    }
    #[inline(always)]
    fn to_u16(self) -> u16 {
        self
    }
    #[inline(always)]
    fn from_i32(v: i32) -> Self {
        v as u16
    }
    #[inline(always)]
    fn from_i16(v: i16) -> Self {
        v as u16
    }
    #[inline(always)]
    fn from_u16(v: u16) -> Self {
        v
    }
    #[inline(always)]
    fn from_i32_clamped(v: i32, max: i32) -> Self {
        v.clamp(0, max) as u16
    }
    #[inline(always)]
    fn saturating_add(self, other: Self) -> Self {
        self.saturating_add(other)
    }
    #[inline(always)]
    fn saturating_sub(self, other: Self) -> Self {
        self.saturating_sub(other)
    }
    #[inline(always)]
    fn abs_diff(self, other: Self) -> Self {
        self.abs_diff(other)
    }
    #[inline(always)]
    fn into_sample_planes(planes: Vec<Vec<Self>>) -> crate::decode::SamplePlanes {
        crate::decode::SamplePlanes::U16(planes)
    }
    #[inline(always)]
    fn planes(planes: &crate::decode::SamplePlanes) -> Option<&[Vec<Self>]> {
        match planes {
            crate::decode::SamplePlanes::U16(planes) => Some(planes),
            _ => None,
        }
    }
}

/// One plane of the frame being decoded.
#[derive(Clone)]
pub struct Plane<S: Sample = u16> {
    /// Samples, row by row.
    pub data: Vec<S>,
    /// Samples per row of `data`.
    pub stride: usize,
    /// Frame position of the first sample: not 0 in the planes of one tile.
    pub x0: usize,
    /// Frame row of the first sample.
    pub y0: usize,
}

impl<S: Sample> Plane<S> {
    /// Index in `data` of the sample at frame position (`x`, `y`).
    pub fn idx(&self, x: usize, y: usize) -> usize {
        (y - self.y0) * self.stride + x - self.x0
    }

    /// The sample at frame position (`x`, `y`).
    pub fn at(&self, x: usize, y: usize) -> i32 {
        self.data[self.idx(x, y)].to_i32()
    }

    /// Sets the sample at frame position (`x`, `y`).
    pub fn set(&mut self, x: usize, y: usize, v: i32) {
        let i = self.idx(x, y);
        self.data[i] = S::from_i32(v);
    }
}

/// Everything about a transform block that intra prediction needs.
pub struct IntraBlock {
    /// Top left sample of the block.
    pub x: usize,
    /// Top row of the block.
    pub y: usize,
    /// log2 of the width.
    pub log2w: u32,
    /// log2 of the height.
    pub log2h: u32,
    /// `haveLeft`.
    pub have_left: bool,
    /// `haveAbove`.
    pub have_above: bool,
    /// `haveAboveRight`.
    pub have_above_right: bool,
    /// `haveBelowLeft`.
    pub have_below_left: bool,
    /// The intra prediction mode (`DC_PRED` to `PAETH_PRED`).
    pub mode: u8,
    /// `AngleDeltaY` or `AngleDeltaUV`.
    pub angle_delta: i32,
    /// `filter_intra_mode` when the recursive filter applies (luma with `use_filter_intra`).
    pub filter_intra_mode: Option<u8>,
    /// `enable_intra_edge_filter`.
    pub edge_filter: bool,
    /// `get_filter_type()`: a neighbouring block uses a smooth mode.
    pub smooth_neighbour: bool,
    /// Largest valid coordinates of the plane (`maxX`, `maxY`).
    pub max_x: usize,
    /// See `max_x`.
    pub max_y: usize,
    /// Bits per sample.
    pub bit_depth: u32,
}

/// Room before index 0 of the edge arrays: a corner, and the samples that whole vectors read
/// before it.
const OFF: usize = 80;
const EDGE: usize = OFF + 2 * 128 + 16;

/// The samples on one side of a block, from index `OFF - 1`, its corner.
type Edge = [u16; EDGE];

fn round2(x: i32, n: u32) -> i32 {
    if n == 0 { x } else { (x + (1 << (n - 1))) >> n }
}

fn sm_weights(log2: u32) -> &'static [u8] {
    match log2 {
        2 => &SM_WEIGHTS_TX_4X4,
        3 => &SM_WEIGHTS_TX_8X8,
        4 => &SM_WEIGHTS_TX_16X16,
        5 => &SM_WEIGHTS_TX_32X32,
        _ => &SM_WEIGHTS_TX_64X64,
    }
}

/// Working memory of the intra prediction process, kept between blocks.
pub struct Scratch {
    above: Edge,
    left: Edge,
}

impl Scratch {
    /// Zeroed working memory.
    pub fn new() -> Box<Self> {
        Box::new(Scratch {
            above: [0; EDGE],
            left: [0; EDGE],
        })
    }
}

/// `slice.fill( v )`, without the call to `memset` for the sizes that blocks have: it costs more
/// than the few bytes to write.
#[inline(always)]
pub(crate) fn fill<T: Copy>(slice: &mut [T], v: T) {
    #[inline(always)]
    fn exactly<const N: usize, T: Copy>(slice: &mut [T], v: T) {
        *slice.first_chunk_mut().expect("N items") = [v; N];
    }
    match slice.len() {
        1 => exactly::<1, T>(slice, v),
        2 => exactly::<2, T>(slice, v),
        4 => exactly::<4, T>(slice, v),
        8 => exactly::<8, T>(slice, v),
        16 => exactly::<16, T>(slice, v),
        32 => exactly::<32, T>(slice, v),
        _ => slice.fill(v),
    }
}

/// [`fill`] of `h` rows of `w` items from `start`, in an array whose rows are `stride` items
/// apart: the units of a block. The size is matched once for all the rows.
#[inline(always)]
pub(crate) fn fill_rect<T: Copy>(
    units: &mut [T],
    start: usize,
    stride: usize,
    (w, h): (usize, usize),
    v: T,
) {
    #[inline(always)]
    fn rows<const N: usize, T: Copy>(units: &mut [T], start: usize, stride: usize, h: usize, v: T) {
        for row in 0..h {
            *units[start + row * stride..]
                .first_chunk_mut()
                .expect("N items") = [v; N];
        }
    }
    match w {
        1 => rows::<1, T>(units, start, stride, h, v),
        2 => rows::<2, T>(units, start, stride, h, v),
        4 => rows::<4, T>(units, start, stride, h, v),
        8 => rows::<8, T>(units, start, stride, h, v),
        16 => rows::<16, T>(units, start, stride, h, v),
        32 => rows::<32, T>(units, start, stride, h, v),
        _ => (0..h).for_each(|row| units[start + row * stride..][..w].fill(v)),
    }
}

/// Repeats sample `n - 1` of `edge` up to `len`, at least. In whole vectors: loops that end at the
/// exact sample cost more than the samples.
#[inline(always)]
fn extend_edge(edge: &mut Edge, n: usize, len: usize) {
    let last = edge[OFF + n - 1];
    for at in (n..len).step_by(16) {
        *edge[OFF + at..].first_chunk_mut().expect("16 samples") = [last; 16];
    }
}

/// The intra prediction process: writes the predicted block into `plane`.
pub fn predict_intra<S: Sample>(plane: &mut Plane<S>, b: &IntraBlock, scratch: &mut Scratch) {
    let (w, h) = (1usize << b.log2w, 1usize << b.log2h);
    let (x, y) = (b.x, b.y);
    let base_value = 1i32 << (b.bit_depth - 1);

    // Direct sample-domain fast paths for DC_PRED, V_PRED, and H_PRED (angle_delta == 0):
    // neither reads the perpendicular/extended edge, runs edge_filter/upsample, nor needs i32 scratch.
    if b.filter_intra_mode.is_none() {
        if b.mode == DC_PRED {
            return match b.log2w {
                2 => dc::<4, S>(plane, b),
                3 => dc::<8, S>(plane, b),
                4 => dc::<16, S>(plane, b),
                5 => dc::<32, S>(plane, b),
                _ => dc::<64, S>(plane, b),
            };
        }
        if b.angle_delta == 0 {
            if b.mode == 1 {
                return match b.log2w {
                    2 => vertical::<4, S>(plane, b),
                    3 => vertical::<8, S>(plane, b),
                    4 => vertical::<16, S>(plane, b),
                    5 => vertical::<32, S>(plane, b),
                    _ => vertical::<64, S>(plane, b),
                };
            }
            if b.mode == 2 {
                match (b.have_left, b.have_above) {
                    (false, true) => {
                        let (v, start) = (S::from_i32(plane.at(x, y - 1)), plane.idx(x, y));
                        fill_rect(&mut plane.data, start, plane.stride, (w, h), v);
                    }
                    (false, false) => {
                        let (v, start) = (S::from_i32(base_value + 1), plane.idx(x, y));
                        fill_rect(&mut plane.data, start, plane.stride, (w, h), v);
                    }
                    _ => {
                        let n = h.min(b.max_y + 1 - y);
                        let start = plane.idx(x - 1, y);
                        let from_left = &mut plane.data[start..];
                        match b.log2w {
                            2 => horizontal::<4, S>(from_left, plane.stride, n, h),
                            3 => horizontal::<8, S>(from_left, plane.stride, n, h),
                            4 => horizontal::<16, S>(from_left, plane.stride, n, h),
                            5 => horizontal::<32, S>(from_left, plane.stride, n, h),
                            _ => horizontal::<64, S>(from_left, plane.stride, n, h),
                        }
                    }
                }
                return;
            }
        }
    }

    let Scratch { above, left } = scratch;
    // The samples of each edge that the mode reads: only directional modes read past the
    // block's sides, below 90 degrees only above it, past 180 only on its left.
    let past = b.filter_intra_mode.is_none() && is_directional(b.mode);
    let (above_len, left_len) = if past {
        match i32::from(MODE_TO_ANGLE[usize::from(b.mode)]) + b.angle_delta * 3 {
            ..90 => (w + h, 0),
            181.. => (0, w + h),
            _ => (w, h),
        }
    } else {
        (w, h)
    };
    if above_len > 0 {
        let edge = &mut above[OFF..][..above_len];
        match (b.have_above, b.have_left) {
            (false, true) => edge.fill(plane.at(x - 1, y) as u16),
            (false, false) => edge.fill((base_value - 1) as u16),
            _ => {
                let available = if b.have_above_right { 2 * w } else { w };
                let n = available.min(b.max_x + 1 - x).min(above_len);
                let row = &plane.data[plane.idx(x, y - 1)..];
                // Whole vectors, except at the end of the plane.
                if let Some(row) = row.get(..n.next_multiple_of(8)) {
                    let edge = above[OFF..].in_chunks_mut::<8>().0;
                    for (edge, row) in edge.iter_mut().zip(row.in_chunks::<8>().0) {
                        *edge = row.map(S::to_u16);
                    }
                } else {
                    for (edge, v) in edge.iter_mut().zip(&row[..n]) {
                        *edge = v.to_u16();
                    }
                }
                extend_edge(above, n, above_len);
            }
        }
    }
    if left_len > 0 {
        let edge = &mut left[OFF..][..left_len];
        match (b.have_left, b.have_above) {
            (false, true) => edge.fill(plane.at(x, y - 1) as u16),
            (false, false) => edge.fill((base_value + 1) as u16),
            _ => {
                let available = if b.have_below_left { 2 * h } else { h };
                let n = available.min(b.max_y + 1 - y).min(left_len);
                let column = &plane.data[plane.idx(x - 1, y)..];
                for (i, edge) in edge[..n].iter_mut().enumerate() {
                    *edge = column[i * plane.stride].to_u16();
                }
                extend_edge(left, n, left_len);
            }
        }
    }
    let corner = match (b.have_above, b.have_left) {
        (true, true) => plane.at(x - 1, y - 1),
        (true, false) => plane.at(x, y - 1),
        (false, true) => plane.at(x - 1, y),
        (false, false) => base_value,
    };
    above[OFF - 1] = corner as u16;
    left[OFF - 1] = corner as u16;

    let start = plane.idx(x, y);
    let (out, stride) = (&mut plane.data[start..], plane.stride);
    if let Some(mode) = b.filter_intra_mode {
        recursive(
            out,
            stride,
            above,
            left,
            (w, h),
            usize::from(mode),
            b.bit_depth,
        );
    } else if past {
        match b.log2w {
            2 => directional::<4, S>(out, stride, above, left, b),
            3 => directional::<8, S>(out, stride, above, left, b),
            4 => directional::<16, S>(out, stride, above, left, b),
            5 => directional::<32, S>(out, stride, above, left, b),
            _ => directional::<64, S>(out, stride, above, left, b),
        }
    } else {
        let (above, left) = (&above[OFF - 1..], &left[OFF..][..h]);
        match b.log2w {
            2 => smooth_or_paeth::<4, S>(out, stride, above, left, b),
            3 => smooth_or_paeth::<8, S>(out, stride, above, left, b),
            4 => smooth_or_paeth::<16, S>(out, stride, above, left, b),
            5 => smooth_or_paeth::<32, S>(out, stride, above, left, b),
            _ => smooth_or_paeth::<64, S>(out, stride, above, left, b),
        }
    }
}

/// `DC_PRED` on `W` columns.
#[inline(never)]
fn dc<const W: usize, S: Sample>(plane: &mut Plane<S>, b: &IntraBlock) {
    let (x, y, h) = (b.x, b.y, 1usize << b.log2h);
    let mut sum = 0;
    if b.have_above {
        let row = &plane.data[plane.idx(x, y - 1)..];
        let n = b.max_x + 1 - x;
        sum += if n >= W {
            let row: &[S; W] = row.first_chunk().expect("W samples");
            row.iter().map(|v| v.to_i32()).sum::<i32>()
        } else {
            let row = &row[..n];
            row.iter().map(|v| v.to_i32()).sum::<i32>() + (W - n) as i32 * row[n - 1].to_i32()
        };
    }
    if b.have_left {
        let n = h.min(b.max_y + 1 - y);
        let column = &plane.data[plane.idx(x - 1, y)..];
        let mut last = 0;
        for i in 0..n {
            last = column[i * plane.stride].to_i32();
            sum += last;
        }
        sum += (h - n) as i32 * last;
    }
    let avg = match (b.have_left, b.have_above) {
        (true, true) => (sum as u32 + ((W + h) as u32 >> 1)) / (W + h) as u32,
        (true, false) => (sum as u32 + (h as u32 >> 1)) >> b.log2h,
        (false, true) => (sum as u32 + (W as u32 >> 1)) >> b.log2w,
        (false, false) => 1 << (b.bit_depth - 1),
    };
    let start = plane.idx(x, y);
    for i in 0..h {
        *plane.data[start + i * plane.stride..]
            .first_chunk_mut()
            .expect("W samples") = [S::from_i32(avg as i32); W];
    }
}

/// `V_PRED` on `W` columns.
fn vertical<const W: usize, S: Sample>(plane: &mut Plane<S>, b: &IntraBlock) {
    let row = match (b.have_above, b.have_left) {
        (false, true) => [S::from_i32(plane.at(b.x - 1, b.y)); W],
        (false, false) => [S::from_i32((1 << (b.bit_depth - 1)) - 1); W],
        _ => {
            let above = &plane.data[plane.idx(b.x, b.y - 1)..];
            let mut row: [S; W] = *above.first_chunk().expect("W samples");
            let n = b.max_x + 1 - b.x;
            if n < W {
                row[n..].fill(above[n - 1]);
            }
            row
        }
    };
    let start = plane.idx(b.x, b.y);
    for out in plane.data[start..]
        .chunks_mut(plane.stride)
        .take(1 << b.log2h)
    {
        *out.first_chunk_mut().expect("W samples") = row;
    }
}

/// `H_PRED` on `W` columns and `h` rows: `out` starts with the sample on the left of the block, of
/// which the first `n` rows are in the plane.
fn horizontal<const W: usize, S: Sample>(out: &mut [S], stride: usize, n: usize, h: usize) {
    let mut left = S::ZERO;
    for (i, row) in out.chunks_mut(stride).take(h).enumerate() {
        if i < n {
            left = row[0];
        }
        *row[1..].first_chunk_mut().expect("W samples") = [left; W];
    }
}

/// The smooth prediction processes and Paeth's, on `W` columns: `above` starts at the corner.
#[inline(never)]
fn smooth_or_paeth<const W: usize, S: Sample>(
    out: &mut [S],
    stride: usize,
    above: &[u16],
    left: &[u16],
    b: &IntraBlock,
) {
    let corner = above[0];
    let top: [u16; W] = *above[1..].first_chunk().expect("W samples");
    let (bottom, right) = (left[left.len() - 1], top[W - 1]);
    let wx: &[u8; W] = sm_weights(b.log2w).first_chunk().expect("W weights");
    let wx = wx.map(u16::from);
    let wy = sm_weights(b.log2h);
    let rows = out.chunks_mut(stride).zip(left).zip(wy);
    for ((row, &left), &wy) in rows {
        let row: &mut [S; W] = row.first_chunk_mut().expect("W samples");
        let wy = u16::from(wy);
        // In 8-bit pictures, the sums below have 16 bits.
        match (b.mode, b.bit_depth) {
            (SMOOTH_PRED, 8) => {
                for j in 0..W {
                    let vertical = wy * top[j] + (256 - wy) * bottom;
                    let horizontal = wx[j] * left + (256 - wx[j]) * right;
                    let half = ((u32::from(vertical) + u32::from(horizontal)) >> 1) as u16;
                    row[j] = S::from_i16(((half + 128) >> 8) as i16);
                }
            }
            (SMOOTH_V_PRED, 8) => {
                for j in 0..W {
                    row[j] = S::from_i16(((wy * top[j] + (256 - wy) * bottom + 128) >> 8) as i16);
                }
            }
            (SMOOTH_H_PRED, 8) => {
                for j in 0..W {
                    let sum = wx[j] * left + (256 - wx[j]) * right;
                    row[j] = S::from_i16(((sum + 128) >> 8) as i16);
                }
            }
            (SMOOTH_PRED | SMOOTH_V_PRED | SMOOTH_H_PRED, _) => {
                let blend = |w: u16, a: u16, b: u16| {
                    u32::from(w) * u32::from(a) + u32::from(256 - w) * u32::from(b)
                };
                for j in 0..W {
                    let vertical = blend(wy, top[j], bottom);
                    let horizontal = blend(wx[j], left, right);
                    row[j] = S::from_i32(match b.mode {
                        SMOOTH_PRED => (vertical + horizontal + 256) >> 9,
                        SMOOTH_V_PRED => (vertical + 128) >> 8,
                        _ => (horizontal + 128) >> 8,
                    } as i32);
                }
            }
            _ => {
                // PAETH_PRED: the basic intra prediction process.
                for j in 0..W {
                    let (top, left, corner) = (top[j] as i16, left as i16, corner as i16);
                    let p_left = (top - corner).abs();
                    let p_top = (left - corner).abs();
                    let p_corner = (top - corner + left - corner).abs();
                    let other = if p_top <= p_corner { top } else { corner };
                    let first = (p_left <= p_top) & (p_left <= p_corner);
                    row[j] = S::from_i16(if first { left } else { other });
                }
            }
        }
    }
}

/// The recursive intra prediction process (filter intra).
#[inline(never)]
fn recursive<S: Sample>(
    out: &mut [S],
    stride: usize,
    above: &Edge,
    left: &Edge,
    (w, h): (usize, usize),
    mode: usize,
    bit_depth: u32,
) {
    let max = (1i32 << bit_depth) - 1;
    // The taps of each neighbour, on the 8 samples of a 4×2 block.
    let taps: [[i32; 8]; 7] =
        std::array::from_fn(|i| std::array::from_fn(|k| i32::from(INTRA_FILTER_TAPS[mode][k][i])));
    let mut top = [0; 33];
    for (top, v) in top.iter_mut().zip(&above[OFF - 1..][..=w]) {
        *top = i32::from(*v);
    }
    let sides = left[OFF..][..h].in_chunks::<2>().0;
    for (rows, sides) in out.chunks_mut(2 * stride).zip(sides) {
        let (mut row0, mut row1) = ([0; 32], [0; 32]);
        let mut side = sides.map(i32::from);
        let blocks = row0[..w].in_chunks_mut::<4>().0.iter_mut();
        let blocks = blocks.zip(row1[..w].in_chunks_mut::<4>().0);
        for (j4, (out0, out1)) in blocks.enumerate() {
            let p: &[i32; 5] = top[j4 << 2..].first_chunk().expect("5 samples above");
            let p = [p[0], p[1], p[2], p[3], p[4], side[0], side[1]];
            let mut sum = [0; 8];
            for (taps, p) in taps.iter().zip(p) {
                for (sum, tap) in sum.iter_mut().zip(taps) {
                    *sum += tap * p;
                }
            }
            // Round2Signed( pr, INTRA_FILTER_SCALE_BITS ): the negative ones are clamped to 0.
            let v = sum.map(|pr| round2(pr, 4).max(0).min(max));
            out0.copy_from_slice(&v[..4]);
            out1.copy_from_slice(&v[4..]);
            side = [v[3], v[7]];
        }
        for (out, row) in rows.chunks_mut(stride).zip([&row0, &row1]) {
            for (out, v) in out[..w].iter_mut().zip(row) {
                *out = S::from_i32(*v);
            }
        }
        top[0] = i32::from(sides[1]);
        top[1..=w].copy_from_slice(&row1[..w]);
    }
}

/// The intra edge filter strength selection process.
fn edge_strength(w: usize, h: usize, filter_type: bool, delta: i32) -> usize {
    let d = delta.abs();
    let wh = w + h;
    if !filter_type {
        match wh {
            ..=8 => usize::from(d >= 56),
            9..=16 => usize::from(d >= 40),
            17..=24 => usize::from(d >= 8) + usize::from(d >= 16) + usize::from(d >= 32),
            25..=32 => 1 + usize::from(d >= 4) + usize::from(d >= 32),
            _ => 3,
        }
    } else {
        match wh {
            ..=8 => usize::from(d >= 40) + usize::from(d >= 64),
            9..=16 => usize::from(d >= 20) + usize::from(d >= 48),
            17..=24 => 3 * usize::from(d >= 4),
            _ => 3,
        }
    }
}

/// The intra edge upsample selection process.
fn use_upsample(w: usize, h: usize, filter_type: bool, delta: i32) -> bool {
    let d = delta.abs();
    if d <= 0 || d >= 40 {
        false
    } else if !filter_type {
        w + h <= 16
    } else {
        w + h <= 8
    }
}

/// The intra edge filter process on `buf` (indices -1 and up), `sz` samples.
#[inline(never)]
fn edge_filter(buf: &mut Edge, sz: usize, strength: usize) {
    if strength == 0 {
        return;
    }
    let [far, near, middle, ..] = INTRA_EDGE_KERNEL[strength - 1].map(u16::from);
    // The samples as they were, the first repeated once before them and the last twice after.
    let mut old = [0; 1 + 129 + 2];
    let edge = &mut buf[OFF - 1..][..sz];
    old[0] = edge[0];
    for (old, edge) in old[1..].iter_mut().zip(&*edge) {
        *old = *edge;
    }
    old[sz + 1] = edge[sz - 1];
    old[sz + 2] = edge[sz - 1];
    // 16 samples of 12 bits and the rounding fit in 16 bits.
    for (v, old) in edge[1..].iter_mut().zip(old.windows(5)) {
        let sum = far * (old[0] + old[4]) + near * (old[1] + old[3]) + middle * old[2];
        *v = (sum + 8) >> 4;
    }
}

/// The intra edge upsample process on `buf`, `num_px` samples.
fn upsample(buf: &mut Edge, num_px: usize, bit_depth: u32) {
    let max = (1i32 << bit_depth) - 1;
    // At most 16 samples are upsampled.
    let mut dup = [0i32; 20];
    dup[0] = i32::from(buf[OFF - 1]);
    for (dup, v) in dup[1..].iter_mut().zip(&buf[OFF - 1..][..=num_px]) {
        *dup = i32::from(*v);
    }
    dup[num_px + 2] = dup[num_px + 1];
    buf[OFF - 2] = dup[0] as u16;
    let out = buf[OFF - 1..].in_chunks_mut::<2>().0;
    for (out, dup) in out.iter_mut().zip(dup.windows(4)).take(num_px) {
        let s = 9 * (dup[1] + dup[2]) - dup[0] - dup[3];
        *out = [round2(s, 4).clamp(0, max) as u16, dup[2] as u16];
    }
}

/// `N` samples between those of `edge` from `at`, `1 << up` apart, and the next ones: `shift` 32nds
/// of the way.
#[inline(always)]
fn interpolate<const N: usize, S: Sample>(
    edge: &Edge,
    at: usize,
    up: u32,
    shift: u16,
    bit_depth: u32,
    out: &mut [S; N],
) {
    let (from, to): ([u16; N], [u16; N]) = if up == 0 {
        let from = edge[at..].first_chunk().expect("N samples");
        (*from, *edge[at + 1..].first_chunk().expect("N samples"))
    } else {
        let pairs = edge[at..].in_chunks::<2>().0;
        let pairs: &[[u16; 2]; N] = pairs.first_chunk().expect("N pairs");
        (pairs.map(|p| p[0]), pairs.map(|p| p[1]))
    };
    // 32 samples of 10 bits fit in 16 bits. It only wraps on what vectors read past the samples of
    // the edge, where nothing keeps the result.
    let blend = |i: usize| {
        let sum = from[i].wrapping_mul(32 - shift);
        let sum = sum.wrapping_add(to[i].wrapping_mul(shift));
        sum.wrapping_add(16) >> 5
    };
    if size_of::<S>() == 1 {
        for (i, out) in out.iter_mut().enumerate() {
            *out = S::from_u16(blend(i));
        }
        return;
    }
    // In an array of its own, which keeps the loops vectorized.
    let mut samples = [0u16; N];
    if bit_depth > 10 {
        for i in 0..N {
            let sum =
                u32::from(from[i]) * u32::from(32 - shift) + u32::from(to[i]) * u32::from(shift);
            samples[i] = ((sum + 16) >> 5) as u16;
        }
    } else {
        for (i, sample) in samples.iter_mut().enumerate() {
            *sample = blend(i);
        }
    }
    *out = samples.map(S::from_u16);
}

/// Where a row or a column starts on an edge, `idx` 64ths of a sample from its start, and the
/// weight of the next sample in 32nds.
#[inline(always)]
fn position(idx: i32, up: u32) -> (i32, u16) {
    (idx >> (6 - up), (((idx << up) >> 1) & 0x1F) as u16)
}

/// The directional intra prediction process, on `W` columns.
#[inline(never)]
fn directional<const W: usize, S: Sample>(
    out: &mut [S],
    stride: usize,
    above: &mut Edge,
    left: &mut Edge,
    b: &IntraBlock,
) {
    let h = 1usize << b.log2h;
    let p_angle = i32::from(MODE_TO_ANGLE[usize::from(b.mode)]) + b.angle_delta * 3;
    let (mut up_above, mut up_left) = (0u32, 0u32);
    if b.edge_filter {
        if p_angle > 90 && p_angle < 180 && W + h >= 24 {
            // The filter corner process.
            let s = (left[OFF] + above[OFF]) * 5 + above[OFF - 1] * 6;
            above[OFF - 1] = (s + 8) >> 4;
            left[OFF - 1] = above[OFF - 1];
        }
        let filter_type = b.smooth_neighbour;
        // Past 180 degrees the edge above is not read, below 90 the one on the left.
        if p_angle < 180 {
            let past = if p_angle < 90 { h } else { 0 };
            if b.have_above {
                let strength = edge_strength(W, h, filter_type, p_angle - 90);
                edge_filter(above, W.min(b.max_x - b.x + 1) + past + 1, strength);
            }
            if use_upsample(W, h, filter_type, p_angle - 90) {
                up_above = 1;
                upsample(above, W + past, b.bit_depth);
            }
        }
        if p_angle > 90 {
            let past = if p_angle > 180 { W } else { 0 };
            if b.have_left {
                let strength = edge_strength(W, h, filter_type, p_angle - 180);
                edge_filter(left, h.min(b.max_y - b.y + 1) + past + 1, strength);
            }
            if use_upsample(W, h, filter_type, p_angle - 180) {
                up_left = 1;
                upsample(left, h + past, b.bit_depth);
            }
        }
    }
    let from_left = match h {
        4 => from_left::<4, S>,
        8 => from_left::<8, S>,
        _ => from_left::<16, S>,
    };
    let derivative = |angle: i32| i32::from(DR_INTRA_DERIVATIVE[angle as usize]);
    if p_angle < 90 {
        let dx = derivative(p_angle);
        // The last sample goes on past the end of the edge.
        let last = (W + h - 1) << up_above;
        let v = above[OFF + last];
        above[OFF + last + 1..][..(W << up_above) + 1].fill(v);
        for (i, row) in out.chunks_mut(stride).take(h).enumerate() {
            let (base, shift) = position((i as i32 + 1) * dx, up_above);
            let at = OFF + (base as usize).min(last);
            let row: &mut [S; W] = row.first_chunk_mut().expect("W samples");
            interpolate(above, at, up_above, shift, b.bit_depth, row);
        }
        return;
    }
    if p_angle > 180 {
        let dy = derivative(270 - p_angle);
        from_left(out, stride, left, (W, h), dy, up_left, b.bit_depth);
        return;
    }
    let (dx, dy) = (derivative(180 - p_angle), derivative(p_angle - 90));
    // How many samples of row `i` the left edge predicts: j * 64 - (i + 1) * dx < -64.
    let on_left = |i: usize| (((i as i32 + 1) * dx - 1) >> 6) as usize;
    let cols = on_left(h - 1).min(W);
    from_left(out, stride, left, (cols, h), -dy, up_left, b.bit_depth);
    for (i, row) in out.chunks_mut(stride).take(h).enumerate() {
        let n = on_left(i);
        if n >= W {
            break;
        }
        let (base, shift) = position(-(i as i32 + 1) * dx, up_above);
        let at = (OFF as i32 + base) as usize;
        let mut samples = [S::ZERO; W];
        interpolate(above, at, up_above, shift, b.bit_depth, &mut samples);
        let row: &mut [S; W] = row.first_chunk_mut().expect("W samples");
        let mut mask = [S::ZERO; W];
        for (j, mask) in mask.iter_mut().enumerate() {
            *mask = if j as u8 >= n as u8 {
                !S::ZERO
            } else {
                S::ZERO
            };
        }
        for j in 0..W {
            row[j] = (samples[j] & mask[j]) | (row[j] & !mask[j]);
        }
    }
}

/// Predicts the first columns of a block, `cols` or a few more, from its left edge: column `j`
/// starts `(j + 1) * step` 64ths of a sample after its first one. The samples of a column are next
/// to each other on the edge: they are predicted by tiles of 4 columns and `R` rows, or 16 of each.
#[inline(never)]
fn from_left<const R: usize, S: Sample>(
    out: &mut [S],
    stride: usize,
    left: &Edge,
    (cols, h): (usize, usize),
    step: i32,
    up: u32,
    bit_depth: u32,
) {
    let column = |x: usize, y: usize, out: &mut [S; R]| {
        let (base, shift) = position((x + 1) as i32 * step, up);
        // Columns that start further before the edge are not read there.
        let at = (OFF as i32 + base + (y << up) as i32).max(0) as usize;
        interpolate(left, at, up, shift, bit_depth, out);
    };
    let mut done = 0;
    // The block has 16 columns more if it has over 8 of them.
    while R == 16 && cols > done + 8 {
        for y in (0..h).step_by(16) {
            let mut columns = [[S::ZERO; 16]; 16];
            for (j, out) in columns.iter_mut().enumerate() {
                column(done + j, y, out.first_chunk_mut().expect("R samples"));
            }
            store_square(&columns, &mut out[y * stride + done..], stride);
        }
        done += 16;
    }
    for x in (done..cols).step_by(4) {
        for y in (0..h).step_by(R) {
            let mut tile = [[S::ZERO; R]; 4];
            for (j, out) in tile.iter_mut().enumerate() {
                column(x + j, y, out);
            }
            let mut rows = [[S::ZERO; 4]; R];
            transpose(&tile, &mut rows);
            for (i, row) in rows.iter().enumerate() {
                out[(y + i) * stride + x..][..4].copy_from_slice(row);
            }
        }
    }
}

/// Turns 4 columns into rows. It is not inlined: in a larger function, its loop is not vectorized.
#[inline(never)]
fn transpose<const R: usize, S: Sample>(columns: &[[S; R]; 4], rows: &mut [[S; 4]; R]) {
    for i in 0..R {
        for j in 0..4 {
            rows[i][j] = columns[j][i];
        }
    }
}

/// The block inter prediction process (§7.11.3.4): a `w`×`h` block of `src` at `x`, `y` (in
/// 1/1024 samples, `step_x`/`step_y` apart), filtered horizontally then vertically with the
/// `Subpel_Filters` sets `filters` (`[vertical, horizontal]`, as `InterpFilters`) and rounded by
/// `rounds` (`InterRound0`, `InterRound1`). Positions are clamped to `last_x`, `last_y`.
#[allow(clippy::too_many_arguments)]
pub fn block_inter<S: Sample>(
    src: &[S],
    stride: usize,
    last_x: i32,
    last_y: i32,
    x: i32,
    y: i32,
    step_x: i32,
    step_y: i32,
    w: usize,
    h: usize,
    filters: [usize; 2],
    rounds: [u32; 2],
) -> Vec<i32> {
    let mut intermediate = Vec::new();
    let mut pred = Vec::new();
    block_inter_into(
        src,
        stride,
        last_x,
        last_y,
        x,
        y,
        step_x,
        step_y,
        w,
        h,
        filters,
        rounds,
        &mut intermediate,
        &mut pred,
    );
    pred
}

/// Like [`block_inter`], reusing `intermediate` and `pred` scratch buffers across blocks.
#[allow(clippy::too_many_arguments)]
pub fn block_inter_into<S: Sample>(
    src: &[S],
    stride: usize,
    last_x: i32,
    last_y: i32,
    x: i32,
    y: i32,
    step_x: i32,
    step_y: i32,
    w: usize,
    h: usize,
    filters: [usize; 2],
    rounds: [u32; 2],
    intermediate: &mut Vec<i32>,
    pred: &mut Vec<i32>,
) {
    // 4-tap variants for small blocks: EIGHTTAP and EIGHTTAP_SHARP use set 4, EIGHTTAP_SMOOTH 5.
    let narrow = |filter: usize, size: usize| match (filter, size <= 4) {
        (0 | 2, true) => 4,
        (1, true) => 5,
        _ => filter,
    };
    let (fh, fv) = (narrow(filters[1], w), narrow(filters[0], h));
    let round2 = |v: i32, n: u32| (v + (1 << (n - 1))) >> n;
    let inter_h = ((((h as i32 - 1) * step_y + (1 << 10) - 1) >> 10) + 8) as usize;
    let inter_len = inter_h * w;
    if intermediate.len() < inter_len {
        intermediate.resize(inter_len, 0);
    }
    let inter = &mut intermediate[..inter_len];
    for r in 0..inter_h {
        let row = ((y >> 10) + r as i32 - 3).clamp(0, last_y) as usize;
        let samples = &src[row * stride..];
        for c in 0..w {
            let p = x + step_x * c as i32;
            let taps = &SUBPEL_FILTERS[fh][((p >> 6) & 15) as usize];
            let s: i32 = (0..8)
                .map(|t| {
                    let col = ((p >> 10) + t as i32 - 3).clamp(0, last_x) as usize;
                    i32::from(taps[t]) * samples[col].to_i32()
                })
                .sum();
            inter[r * w + c] = round2(s, rounds[0]);
        }
    }
    let pred_len = w * h;
    if pred.len() < pred_len {
        pred.resize(pred_len, 0);
    }
    let out = &mut pred[..pred_len];
    for r in 0..h {
        let p = (y & 1023) + step_y * r as i32;
        let taps = &SUBPEL_FILTERS[fv][((p >> 6) & 15) as usize];
        let base = (p >> 10) as usize;
        for c in 0..w {
            let s: i32 = (0..8)
                .map(|t| i32::from(taps[t]) * inter[(base + t) * w + c])
                .sum();
            out[r * w + c] = round2(s, rounds[1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_rect_fills_the_rows_of_the_block() {
        let mut seed = 3u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..2_000 {
            let w = [1, 2, 3, 4, 5, 8, 16, 32][next(8) as usize];
            let h = 1 + next(32) as usize;
            let stride = w + next(40) as usize;
            let start = next(100) as usize;
            let len = start + (h - 1) * stride + w + next(50) as usize;
            let old: Vec<u16> = (0..len).map(|_| next(1000) as u16).collect();
            let v = 1000 + next(1000) as u16;
            let mut expected = old.clone();
            for row in 0..h {
                expected[start + row * stride..][..w].fill(v);
            }
            let mut units = old;
            fill_rect(&mut units, start, stride, (w, h), v);
            assert_eq!(
                units, expected,
                "w {w}, h {h}, stride {stride}, start {start}"
            );
        }
    }

    #[test]
    fn dc_is_the_mean_of_the_edges() {
        let at = |x: usize, y: usize| (x * 797 + y * y * 61) % 4096;
        let data: Vec<u16> = (0..128 * 128)
            .map(|i| at(i % 128, i / 128) as u16)
            .collect();
        for case in 0..5 * 5 * 4 * 2 {
            let (log2w, log2h) = (2 + case % 5, 2 + case / 5 % 5);
            let (have_left, have_above) = ((case / 25) % 2 == 1, (case / 50) % 2 == 1);
            let (w, h) = (1usize << log2w, 1usize << log2h);
            // The frame ends in the block or after it.
            let (max_x, max_y) = if case >= 100 { (34, 33) } else { (127, 127) };
            let b = IntraBlock {
                x: 32,
                y: 32,
                log2w: log2w as u32,
                log2h: log2h as u32,
                have_left,
                have_above,
                have_above_right: false,
                have_below_left: false,
                mode: DC_PRED,
                angle_delta: 0,
                filter_intra_mode: None,
                edge_filter: false,
                smooth_neighbour: false,
                max_x,
                max_y,
                bit_depth: 12,
            };
            let above = (32..32 + w).map(|x| at(x.min(max_x), 31));
            let left = (32..32 + h).map(|y| at(31, y.min(max_y)));
            let edges = above
                .filter(|_| have_above)
                .chain(left.filter(|_| have_left));
            let n = edges.clone().count();
            let mean = (edges.sum::<usize>() + n / 2)
                .checked_div(n)
                .unwrap_or(2048);
            let mut plane = Plane {
                data: data.clone(),
                stride: 128,
                x0: 0,
                y0: 0,
            };
            predict_intra(&mut plane, &b, &mut Scratch::new());
            for (i, (&got, &was)) in plane.data.iter().zip(&data).enumerate() {
                let inside = (32..32 + w).contains(&(i % 128)) && (32..32 + h).contains(&(i / 128));
                let want = if inside { mean as u16 } else { was };
                assert_eq!(got, want, "{w}x{h} {have_left} {have_above} {max_x} {i}");
            }
        }
    }

    #[test]
    fn directional_reads_only_the_edges_it_fills() {
        let mut seed = 7u32;
        let data: Vec<u8> = (0..128 * 128)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) as u8
            })
            .collect();
        let sizes = [
            (2, 2),
            (2, 3),
            (3, 2),
            (3, 3),
            (2, 4),
            (4, 2),
            (4, 4),
            (4, 5),
            (5, 5),
        ];
        for mode in 1..=8 {
            for angle_delta in -3..=3 {
                for (log2w, log2h) in sizes {
                    for flags in 0..16 {
                        let b = IntraBlock {
                            x: 32,
                            y: 32,
                            log2w,
                            log2h,
                            have_left: true,
                            have_above: true,
                            have_above_right: flags & 1 != 0,
                            have_below_left: flags & 2 != 0,
                            mode,
                            angle_delta,
                            filter_intra_mode: None,
                            edge_filter: flags & 4 != 0,
                            smooth_neighbour: flags & 8 != 0,
                            max_x: 127,
                            max_y: 127,
                            bit_depth: 8,
                        };
                        // Edge samples left unfilled hold one of two values: the output must
                        // not depend on which.
                        let [a, c] = [u16::MAX, 0].map(|unfilled| {
                            let mut scratch = Scratch::new();
                            scratch.above.fill(unfilled);
                            scratch.left.fill(unfilled);
                            let mut plane = Plane {
                                data: data.clone(),
                                stride: 128,
                                x0: 0,
                                y0: 0,
                            };
                            predict_intra(&mut plane, &b, &mut scratch);
                            plane.data
                        });
                        assert!(
                            a == c,
                            "mode {mode} delta {angle_delta} {log2w}x{log2h} {flags}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn interpolation_is_exact_at_every_depth() {
        for bit_depth in [8, 10, 12] {
            let max = (1u16 << bit_depth) - 1;
            // The extremes next to each other, then samples in between.
            let edge: Edge = std::array::from_fn(|i| match i % 4 {
                0 | 1 => max,
                2 => 0,
                _ => (i as u16 * 37) % (max + 1),
            });
            for up in 0..2 {
                for shift in 0..32 {
                    let at = |i: usize| i32::from(edge[OFF + i]);
                    let want: [i32; 16] = std::array::from_fn(|i| {
                        let (from, to) = (at(i << up), at((i << up) + 1));
                        round2(from * (32 - shift) + to * shift, 5)
                    });
                    let mut out = [0u16; 16];
                    interpolate(&edge, OFF, up, shift as u16, bit_depth, &mut out);
                    assert_eq!(out.map(i32::from), want);
                    if bit_depth == 8 {
                        let mut out = [0u8; 16];
                        interpolate(&edge, OFF, up, shift as u16, bit_depth, &mut out);
                        assert_eq!(out.map(i32::from), want);
                    }
                }
            }
        }
    }

    /// Zones 2 and 3 of the directional process against its formulas (§7.11.2.4), without the
    /// edge filter: `AboveRow` and `LeftCol` are then the samples around the block.
    #[test]
    fn directional_zones_2_and_3_match_the_spec() {
        let mut seed = 3u32;
        let data: Vec<u8> = (0..256 * 256)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) as u8
            })
            .collect();
        let (x, y, stride) = (64, 64, 256);
        let at = |c: usize, r: usize| i32::from(data[r * stride + c]);
        for mode in 4..=7 {
            for angle_delta in -3..=3 {
                for log2w in 2..=6 {
                    for log2h in 2..=6 {
                        let (w, h) = (1usize << log2w, 1usize << log2h);
                        let b = IntraBlock {
                            x,
                            y,
                            log2w,
                            log2h,
                            have_left: true,
                            have_above: true,
                            have_above_right: true,
                            have_below_left: true,
                            mode,
                            angle_delta,
                            filter_intra_mode: None,
                            edge_filter: false,
                            smooth_neighbour: false,
                            max_x: 255,
                            max_y: 255,
                            bit_depth: 8,
                        };
                        let mut plane = Plane {
                            data: data.clone(),
                            stride,
                            x0: 0,
                            y0: 0,
                        };
                        predict_intra(&mut plane, &b, &mut Scratch::new());
                        // Index -1 of both is the corner; past 2 sides, the last sample again.
                        let above_row = |i: i32| match i {
                            -1 => at(x - 1, y - 1),
                            _ => at(x + (i as usize).min(2 * w - 1), y - 1),
                        };
                        let left_col = |i: i32| match i {
                            -1 => at(x - 1, y - 1),
                            _ => at(x - 1, y + (i as usize).min(2 * h - 1)),
                        };
                        let p_angle = i32::from(MODE_TO_ANGLE[usize::from(mode)]) + angle_delta * 3;
                        for i in 0..h as i32 {
                            for j in 0..w as i32 {
                                let blend = |edge: &dyn Fn(i32) -> i32, idx: i32, base: i32| {
                                    let shift = (idx >> 1) & 0x1F;
                                    round2(edge(base) * (32 - shift) + edge(base + 1) * shift, 5)
                                };
                                let expected = if p_angle > 180 {
                                    let dy =
                                        i32::from(DR_INTRA_DERIVATIVE[(270 - p_angle) as usize]);
                                    let idx = (j + 1) * dy;
                                    blend(&left_col, idx, (idx >> 6) + i)
                                } else {
                                    let dx =
                                        i32::from(DR_INTRA_DERIVATIVE[(180 - p_angle) as usize]);
                                    let dy =
                                        i32::from(DR_INTRA_DERIVATIVE[(p_angle - 90) as usize]);
                                    let idx = (j << 6) - (i + 1) * dx;
                                    if idx >> 6 >= -1 {
                                        blend(&above_row, idx, idx >> 6)
                                    } else {
                                        let idx = (i << 6) - (j + 1) * dy;
                                        blend(&left_col, idx, idx >> 6)
                                    }
                                };
                                let got = plane.at(x + j as usize, y + i as usize);
                                assert_eq!(
                                    got, expected,
                                    "mode {mode} delta {angle_delta} {w}x{h} at {i},{j}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn smooth_8bit_matches_the_wide_sums() {
        let mut seed = 1u32;
        let mut sample = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            // Often the extremes, where a sum of 16 bits could overflow.
            match seed >> 30 {
                0 => 0,
                1 | 2 => 255,
                _ => (seed >> 16 & 255) as u16,
            }
        };
        for _ in 0..200 {
            let above: [u16; 17] = std::array::from_fn(|_| sample());
            let left: [u16; 32] = std::array::from_fn(|_| sample());
            for mode in [SMOOTH_PRED, SMOOTH_V_PRED, SMOOTH_H_PRED] {
                let [narrow, wide] = [8, 10].map(|bit_depth| {
                    let b = IntraBlock {
                        x: 0,
                        y: 0,
                        log2w: 4,
                        log2h: 5,
                        have_left: true,
                        have_above: true,
                        have_above_right: false,
                        have_below_left: false,
                        mode,
                        angle_delta: 0,
                        filter_intra_mode: None,
                        edge_filter: false,
                        smooth_neighbour: false,
                        max_x: 15,
                        max_y: 31,
                        bit_depth,
                    };
                    let mut out = [0u16; 16 * 32];
                    smooth_or_paeth::<16, u16>(&mut out, 16, &above, &left, &b);
                    out
                });
                assert_eq!(narrow, wide);
            }
        }
    }
}

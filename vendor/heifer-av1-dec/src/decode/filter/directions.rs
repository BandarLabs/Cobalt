//! The CDEF direction process (§7.15.2) on 8 blocks at a time, with the samples of the 8 blocks
//! side by side. Each step is a function of its own on arrays of a known size: in a larger one,
//! its loops are not all vectorized.

use crate::chunks::InChunks;
use super::CDEF_PATCH;
use crate::predict::Sample;

/// The rows of an 8×8 block in a patch.
pub(super) type Block<S> = [S; 7 * CDEF_PATCH + 8];

/// A value of each of the 8 blocks. The samples are not centered around 0 as in the specification,
/// which adds the same number to the costs of all the directions: at most 64 × 840 × 255², which
/// 32 bits hold.
type OfBlocks = [u16; 8];

/// The samples of 8 blocks, on their way from one block after the other to side by side.
#[derive(Default)]
pub(super) struct Directions {
    blocks: [[[u8; 8]; 8]; 8],
    by_2: [[[[u8; 2]; 8]; 8]; 4],
    rows: [[[u8; 8]; 8]; 8],
    /// The sums of 2 columns, per row, and those of 2 rows, per column.
    column_pairs: [[OfBlocks; 4]; 8],
    row_pairs: [[OfBlocks; 4]; 8],
}

impl Directions {
    /// `yDir` and `var` of `blocks`.
    pub(super) fn search<S: Sample>(
        &mut self,
        blocks: [&Block<S>; 8],
        coeff_shift: u32,
        dirs: &mut [(usize, i32); 8],
    ) {
        for (to, block) in self.blocks.iter_mut().zip(blocks) {
            load(block, coeff_shift, to);
        }
        for (to, [a, b]) in self.by_2.iter_mut().zip(self.blocks.in_chunks().0) {
            interleave_2(a, b, to);
        }
        interleave_4(&self.by_2, &mut self.rows);
        add_columns(&self.rows, &mut self.column_pairs);
        add_rows(&self.rows, &mut self.row_pairs);

        let mut costs = [[0; 8]; 8];
        let [c0, c1, c2, c3, c4, c5, c6, c7] = &mut costs;
        diagonal::<false>(&self.rows, c0);
        slanted::<false>(&self.column_pairs, c1);
        straight(&self.column_pairs, c2);
        slanted::<true>(&self.column_pairs, c3);
        diagonal::<true>(&self.rows, c4);
        slanted::<true>(&self.row_pairs, c5);
        straight(&self.row_pairs, c6);
        slanted::<false>(&self.row_pairs, c7);
        let (mut dir, mut var) = ([0; 8], [0; 8]);
        keep_best(&costs, &mut dir, &mut var);
        for (to, (dir, var)) in dirs.iter_mut().zip(dir.iter().zip(&var)) {
            *to = (*dir as usize & 7, *var);
        }
    }
}

/// The 8 most significant bits of the samples of a block.
#[inline(never)]
fn load<S: Sample>(block: &Block<S>, coeff_shift: u32, to: &mut [[u8; 8]; 8]) {
    for (i, to) in to.iter_mut().enumerate() {
        let row: &[S; 8] = block[i * CDEF_PATCH..].first_chunk().expect("8 samples");
        for j in 0..8 {
            // The mask spares the check of the shift in the loop.
            to[j] = (row[j].to_u16() >> (coeff_shift & 15)) as u8;
        }
    }
}

#[inline(never)]
fn interleave_2(a: &[[u8; 8]; 8], b: &[[u8; 8]; 8], to: &mut [[[u8; 2]; 8]; 8]) {
    let samples = a.as_flattened().iter().zip(b.as_flattened());
    for (to, (a, b)) in to.as_flattened_mut().iter_mut().zip(samples) {
        *to = [*a, *b];
    }
}

#[inline(never)]
fn interleave_4(from: &[[[[u8; 2]; 8]; 8]; 4], to: &mut [[[u8; 8]; 8]; 8]) {
    let from: [&[[u8; 2]; 64]; 4] =
        std::array::from_fn(|k| from[k].as_flattened().first_chunk().expect("64 samples"));
    let to: &mut [[u8; 8]; 64] = to.as_flattened_mut().first_chunk_mut().expect("64 samples");
    for i in 0..64 {
        let to = to[i].in_chunks_mut().0;
        for k in 0..4 {
            to[k] = from[k][i];
        }
    }
}

#[inline(never)]
fn add_columns(rows: &[[[u8; 8]; 8]; 8], to: &mut [[OfBlocks; 4]; 8]) {
    for (to, row) in to.iter_mut().zip(rows) {
        for (to, [a, b]) in to.iter_mut().zip(row.in_chunks().0) {
            for k in 0..8 {
                to[k] = u16::from(a[k]) + u16::from(b[k]);
            }
        }
    }
}

#[inline(never)]
fn add_rows(rows: &[[[u8; 8]; 8]; 8], to: &mut [[OfBlocks; 4]; 8]) {
    for (i, [a, b]) in rows.in_chunks().0.iter().enumerate() {
        for x in 0..8 {
            for k in 0..8 {
                to[x][i & 3][k] = u16::from(a[x][k]) + u16::from(b[x][k]);
            }
        }
    }
}

/// The cost of the direction whose lines have the samples `(i, j)` of a same `i + j`, the rows
/// numbered from the last one if `UP`.
#[inline(never)]
fn diagonal<const UP: bool>(v: &[[[u8; 8]; 8]; 8], cost: &mut [u32; 8]) {
    const FACTORS: [u32; 15] = [
        840, 420, 280, 210, 168, 140, 120, 105, 120, 140, 168, 210, 280, 420, 840,
    ];
    let mut sums = [[0; 8]; 15];
    for i in 0..8 {
        for j in 0..8 {
            for b in 0..8 {
                sums[i + j][b] += u16::from(v[if UP { 7 - i } else { i }][j][b]);
            }
        }
    }
    let mut total = [0; 8];
    for (sums, factor) in sums.iter().zip(FACTORS) {
        for b in 0..8 {
            let sum = u32::from(sums[b]);
            total[b] += sum * sum * factor;
        }
    }
    *cost = total;
}

/// The square of the sum of the samples `$i, $j` of block `$b`, the last row first if `$up`.
macro_rules! square {
    ($from:ident, $up:tt, $b:ident: $($i:literal $j:literal),*) => {{
        let sum = u32::from(0 $(+ $from[if $up { 7 - $i } else { $i }][$j][$b])*);
        sum * sum
    }};
}

/// [`diagonal`] on pairs of samples. This loop and that of the next function have all their sums in
/// one body: each value stays in a register, where a loop on the lines reads and writes them all
/// for each row.
#[inline(never)]
fn slanted<const UP: bool>(v: &[[OfBlocks; 4]; 8], cost: &mut [u32; 8]) {
    for b in 0..8 {
        cost[b] = 420 * (square!(v, UP, b: 0 0) + square!(v, UP, b: 7 3))
            + 210 * (square!(v, UP, b: 0 1, 1 0) + square!(v, UP, b: 6 3, 7 2))
            + 140 * (square!(v, UP, b: 0 2, 1 1, 2 0) + square!(v, UP, b: 5 3, 6 2, 7 1))
            + 105
                * (square!(v, UP, b: 0 3, 1 2, 2 1, 3 0)
                    + square!(v, UP, b: 1 3, 2 2, 3 1, 4 0)
                    + square!(v, UP, b: 2 3, 3 2, 4 1, 5 0)
                    + square!(v, UP, b: 3 3, 4 2, 5 1, 6 0)
                    + square!(v, UP, b: 4 3, 5 2, 6 1, 7 0));
    }
}

/// The cost of the direction whose lines are the rows of `v`.
#[inline(never)]
fn straight(v: &[[OfBlocks; 4]; 8], cost: &mut [u32; 8]) {
    for b in 0..8 {
        cost[b] = 105
            * (square!(v, false, b: 0 0, 0 1, 0 2, 0 3)
                + square!(v, false, b: 1 0, 1 1, 1 2, 1 3)
                + square!(v, false, b: 2 0, 2 1, 2 2, 2 3)
                + square!(v, false, b: 3 0, 3 1, 3 2, 3 3)
                + square!(v, false, b: 4 0, 4 1, 4 2, 4 3)
                + square!(v, false, b: 5 0, 5 1, 5 2, 5 3)
                + square!(v, false, b: 6 0, 6 1, 6 2, 6 3)
                + square!(v, false, b: 7 0, 7 1, 7 2, 7 3));
    }
}

/// The first direction of the highest cost, and `var` from that of the opposite one.
#[inline(never)]
fn keep_best(costs: &[[u32; 8]; 8], dir: &mut [u32; 8], var: &mut [i32; 8]) {
    for b in 0..8 {
        let (mut best, mut opposite, mut best_dir) = (0, costs[4][b], 0);
        for d in 0..8 {
            // With a mask rather than an `if`, which becomes a branch per block.
            let higher = u32::from(costs[d][b] > best).wrapping_neg();
            best_dir = (best_dir & !higher) | (d as u32 & higher);
            opposite = (opposite & !higher) | (costs[(d + 4) & 7][b] & higher);
            best = best.max(costs[d][b]);
        }
        dir[b] = best_dir;
        var[b] = ((best - opposite) >> 10) as i32;
    }
}

#[cfg(test)]
mod tests {
    use super::super::cdef_direction;
    use super::*;

    /// `search()` against `cdef_direction()`, itself checked against the specification.
    #[test]
    fn search_matches_the_search_of_one_block() {
        let mut seed = 1u32;
        let mut directions = Directions::default();
        for case in 0..3_000 {
            let shift = [0, 2, 4][case % 3];
            let max = (256 << shift) - 1;
            let blocks: [Block<u16>; 8] = std::array::from_fn(|b| {
                std::array::from_fn(|i| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    match (case + b) % 4 {
                        0 => max * (seed >> 30 & 1) as u16,
                        1 => max * ((i / CDEF_PATCH + i % CDEF_PATCH) / 3 % 2) as u16,
                        2 => max,
                        _ => (seed >> 8) as u16 & max,
                    }
                })
            });
            let mut dirs = [(0, 0); 8];
            directions.search(blocks.each_ref(), shift, &mut dirs);
            let expected = blocks
                .each_ref()
                .map(|block| cdef_direction(block, CDEF_PATCH, shift));
            assert_eq!(dirs, expected);
            if shift == 0 {
                let bytes = blocks.map(|block| block.map(|v| v as u8));
                directions.search(bytes.each_ref(), 0, &mut dirs);
                assert_eq!(dirs, expected);
            }
        }
    }
}

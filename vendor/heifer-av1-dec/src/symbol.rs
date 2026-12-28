//! Symbol decoder (AV1 §8.2): the multi-symbol arithmetic decoder that reads every tile.
//!
//! Each symbol is read with a cumulative distribution function (CDF): `N` increasing 15-bit
//! values ending with 32768, then an adaptation counter. Unless `disable_cdf_update` is set, the
//! CDF moves towards each decoded symbol.

use crate::Error;

const EC_PROB_SHIFT: u32 = 6;
const EC_MIN_PROB: u32 = 4;

/// Reads symbols from the data of one tile.
///
/// The spec's `SymbolValue` is the top 16 bits of `window`, above data bits that are already
/// inverted: renormalizing shifts `n` inverted data bits into `SymbolValue` (zeros past the end of
/// the tile, so ones once inverted).
#[derive(Debug, Clone)]
pub struct SymbolDecoder<'a> {
    data: &'a [u8],
    /// Bytes of `data` counted in `lookahead`.
    pos: usize,
    window: u64,
    /// Counted data bits below `SymbolValue`; negative only before a refill.
    lookahead: i32,
    /// `SymbolRange` in the 16 high bits, the others being 0.
    range: u32,
    disable_update: bool,
    /// For [`Cdf4`]: steps of 0 when `disable_update` is set.
    rates: &'static [Rate; 4],
}

impl<'a> SymbolDecoder<'a> {
    /// `init_symbol()` on a tile's data.
    pub fn new(data: &'a [u8], disable_cdf_update: bool) -> Result<Self, Error> {
        if data.is_empty() {
            return Err(Error::Invalid("empty tile"));
        }
        let mut decoder = Self {
            data,
            pos: 0,
            window: 0,
            // SymbolValue starts as the first 15 bits, inverted.
            lookahead: -15,
            range: 1 << 31,
            disable_update: disable_cdf_update,
            rates: &RATES[usize::from(disable_cdf_update)],
        };
        decoder.refill();
        Ok(decoder)
    }

    /// Loads inverted bytes below the lookahead, which is from -15 to -1.
    #[inline]
    fn refill(&mut self) {
        let bytes = match self.data.get(self.pos..self.pos + 8) {
            Some(bytes) => bytes.try_into().unwrap_or_default(),
            None => last_bytes(self.data, self.pos),
        };
        // The bits of a last, partial byte are not counted: the next refill sets them again.
        self.window |= !u64::from_be_bytes(bytes) >> (16 + self.lookahead);
        let count = (48 - self.lookahead) as u32 / 8;
        self.pos += count as usize;
        self.lookahead += 8 * count as i32;
    }

    #[inline(always)]
    fn value(&self) -> u32 {
        (self.window >> 48) as u32
    }

    /// Where `SymbolValue` is split before the last `left` symbols, `inverse` being 32768 minus
    /// the CDF there, over 64: `EC_MIN_PROB * left` more than their scaled probability.
    #[inline(always)]
    fn split(&self, inverse: u32, left: u32) -> u32 {
        // One multiply-add then one shift: this is on the longest chain of dependencies.
        ((self.range >> 24) * inverse + 2 * EC_MIN_PROB * left) >> (7 - EC_PROB_SHIFT)
    }

    /// `read_symbol()`: a symbol below `N = cdf.len() - 1`, adapting `cdf`.
    #[inline(always)]
    pub fn read_symbol(&mut self, cdf: &mut [u16]) -> Result<usize, Error> {
        // One copy per CDF size, so that the loops have a fixed length.
        macro_rules! sized {
            ($($few:literal)*; $($len:literal)*) => {
                match cdf.len() {
                    $($len => {
                        let cdf: &mut [u16; $len] = cdf.first_chunk_mut().expect("its length");
                        self.symbol_of_many(cdf)
                    })*
                    $($few => {
                        let cdf: &mut [u16; $few] = cdf.first_chunk_mut().expect("its length");
                        self.symbol(cdf)
                    })*
                    _ => return Err(Error::Invalid("CDF size")),
                }
            };
        }
        Ok(sized!(3 4 5; 6 7 8 9 10 11 12 13 14 15 16 17))
    }

    /// [`SymbolDecoder::symbol`] for the CDFs that are read less often, whose copies would make
    /// large functions slower.
    #[inline(never)]
    fn symbol_of_many<const L: usize>(&mut self, cdf: &mut [u16; L]) -> usize {
        self.symbol_likely_first(cdf)
    }

    /// `read_symbol()` with a CDF of a known size.
    #[inline(always)]
    pub(crate) fn symbol<const L: usize>(&mut self, cdf: &mut [u16; L]) -> usize {
        let n = L - 1;
        debug_assert!(n >= 2 && cdf[n - 1] == 1 << 15);
        if L == 3 {
            let mut pair = [cdf[0], cdf[2]];
            let symbol = self.symbol2(&mut pair);
            [cdf[0], cdf[2]] = pair;
            return usize::from(symbol);
        }
        let (value, range) = (self.value(), self.range >> 16);
        let split = |s: usize| {
            let inverse = ((1 << 15) - u32::from(cdf[s])) >> EC_PROB_SHIFT;
            self.split(inverse, (n - 1 - s) as u32)
        };
        let (mut symbol, mut prev, mut cur) = (n - 1, range, 0);
        // Few symbols: without a branch, which would often be mispredicted. The last values of
        // the loop win, so it goes from the last symbol to the first.
        if L == 5 {
            let (v1, v2, v3) = (split(0), split(1), split(2));
            let (mut symbol, mut prev, mut cur) = (3, v3, 0);
            if value >= v3 {
                (symbol, prev, cur) = (2, v2, v3);
            }
            if value >= v2 {
                (symbol, prev, cur) = (1, v1, v2);
            }
            if value >= v1 {
                (symbol, prev, cur) = (0, range, v1);
            }
            return self.finish_symbol(cdf, symbol, prev, cur);
        }
        if L <= 5 {
            let mut v = [range; 5];
            for s in 0..n - 1 {
                v[s + 1] = split(s);
            }
            prev = v[n - 1];
            for s in (0..n - 1).rev() {
                if value >= v[s + 1] {
                    (symbol, prev, cur) = (s, v[s], v[s + 1]);
                }
            }
            return self.finish_symbol(cdf, symbol, prev, cur);
        }
        for s in 0..n - 1 {
            let v = split(s);
            if value >= v {
                (symbol, cur) = (s, v);
                break;
            }
            prev = v;
        }
        self.finish_symbol(cdf, symbol, prev, cur)
    }

    /// [`SymbolDecoder::symbol`] where the first symbol is much more likely than the others.
    #[inline(always)]
    pub(crate) fn symbol_likely_first<const L: usize>(&mut self, cdf: &mut [u16; L]) -> usize {
        if L == 3 {
            return self.symbol(cdf);
        }
        let n = L - 1;
        let f = ((1 << 15) - u32::from(cdf[0])) >> EC_PROB_SHIFT;
        let v = self.split(f, (n - 1) as u32);
        if self.value() < v {
            return self.symbol(cdf);
        }
        self.window -= u64::from(v) << 48;
        self.renormalize((self.range >> 16) - v);
        if !self.disable_update {
            adapt(cdf, 0);
        }
        0
    }

    /// `read_symbol()` with a CDF of 2 symbols: its first value and its counter.
    #[inline(always)]
    pub(crate) fn symbol2(&mut self, [first, count]: &mut [u16; 2]) -> bool {
        let p = u32::from(*first);
        let v = self.split(((1 << 15) - p) >> EC_PROB_SHIFT, 1);
        let symbol = self.value() < v;
        let (cur, range) = if symbol {
            (0, v)
        } else {
            (v, (self.range >> 16) - v)
        };
        self.window -= u64::from(cur) << 48;
        self.renormalize(range);
        if !self.disable_update {
            let rate = (4 + (*count >> 4)) & 15;
            let (fallen, risen) = (p - (p >> rate), p + (((1 << 15) - p) >> rate));
            *first = if symbol { fallen } else { risen } as u16;
            *count += u16::from(*count < 32);
        }
        symbol
    }

    /// `read_symbol()` with a CDF of 4 symbols in one word.
    #[inline(always)]
    pub(crate) fn symbol4(&mut self, cdf: &mut Cdf4) -> usize {
        let x = cdf.0;
        let value = self.value();
        let v = |lane: u32| {
            let inverse = (x >> (16 * lane + EC_PROB_SHIFT)) & 0x3FF;
            self.split(inverse as u32, 3 - lane)
        };
        let (v1, v2, v3) = (v(0), v(1), v(2));
        // The new range, what leaves the window, the lanes that rise, and the symbol in the bits of
        // the counter: one choice for all four.
        let low = if value >= v1 {
            ((self.range >> 16).wrapping_sub(v1), v1, 0)
        } else {
            (v1.wrapping_sub(v2), v2, 0x0001_0000_0000_FFFF)
        };
        let high = if value >= v3 {
            (v2.wrapping_sub(v3), v3, 0x0002_0000_FFFF_FFFF)
        } else {
            (v3, 0, 0x0003_FFFF_FFFF_FFFF)
        };
        let (range, cur, rising) = if value >= v2 { low } else { high };
        self.window -= u64::from(cur) << 48;
        self.renormalize(range);
        cdf.adapt(rising, self.rates);
        (rising >> 48) as usize
    }

    /// The end of `read_symbol()`: `symbol` takes the values from `cur` to `prev`.
    #[inline(always)]
    fn finish_symbol<const L: usize>(
        &mut self,
        cdf: &mut [u16; L],
        symbol: usize,
        prev: u32,
        cur: u32,
    ) -> usize {
        self.window -= u64::from(cur) << 48;
        self.renormalize(prev - cur);
        if !self.disable_update {
            adapt(cdf, symbol);
        }
        symbol
    }

    /// `read_bool()`: one bit with even odds.
    #[inline]
    pub fn read_bool(&mut self) -> Result<bool, Error> {
        Ok(self.bit())
    }

    /// `read_bool()`, which cannot fail.
    #[inline(always)]
    pub(crate) fn bit(&mut self) -> bool {
        let cur = ((self.range >> 24) << 7) + EC_MIN_PROB;
        let bit = self.value() < cur;
        let (sub, range) = if bit {
            (0, cur)
        } else {
            (cur, (self.range >> 16) - cur)
        };
        self.window -= u64::from(sub) << 48;
        self.renormalize(range);
        bit
    }

    /// `read_literal(n)`: an `n`-bit unsigned value, most significant bit first.
    #[inline]
    pub fn read_literal(&mut self, n: u32) -> Result<u32, Error> {
        let mut x = 0;
        for _ in 0..n {
            x = x << 1 | u32::from(self.bit());
        }
        Ok(x)
    }

    /// Bytes that are not read yet, but for a few.
    pub fn left(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// `exit_symbol()`: checks that the tile was not read past its end.
    pub fn finish(self) -> Result<(), Error> {
        // Bits shifted into SymbolValue after the first 15.
        let consumed = 8 * self.pos as i64 - 15 - i64::from(self.lookahead);
        // SymbolMaxBits = 8 * size - 15 - consumed, which must not go below -14.
        if consumed + 1 > 8 * self.data.len() as i64 {
            return Err(Error::Invalid("tile data read past its end"));
        }
        Ok(())
    }

    /// The renormalization of `read_symbol()`, with the new `SymbolRange`.
    #[inline(always)]
    fn renormalize(&mut self, range: u32) {
        let zeros = range.leading_zeros();
        self.range = range << zeros;
        // 15 - FloorLog2(range), range being below 2^16.
        let bits = zeros - 16;
        self.window <<= bits;
        self.lookahead -= bits as i32;
        if self.lookahead < 0 {
            self.refill();
        }
    }
}

/// The bytes from `pos`, fewer than 8, then zeros. Out of line: a call inlined in every symbol
/// read costs registers.
#[cold]
#[inline(never)]
fn last_bytes(data: &[u8], pos: usize) -> [u8; 8] {
    let mut bytes = [0; 8];
    for (byte, &b) in bytes.iter_mut().zip(data.get(pos..).unwrap_or_default()) {
        *byte = b;
    }
    bytes
}

/// 16 zeros then 16 ones: from `16 - symbol`, a mask of the values that rise in `adapt()`.
static RISING: [u16; 32] = {
    let mut mask = [0; 32];
    let mut i = 16;
    while i < 32 {
        mask[i] = u16::MAX;
        i += 1;
    }
    mask
};

/// What [`adapt`] adds to CDFs that fill a vector with their counter.
struct Whole<const L: usize>;

impl<const L: usize> Whole<L> {
    /// For each symbol, a mask of the values that rise.
    const RISING: [[u16; L]; L] = {
        let mut masks = [[0; L]; L];
        let mut symbol = 0;
        while symbol < L {
            let mut i = symbol;
            while i < L - 1 {
                masks[symbol][i] = u16::MAX;
                i += 1;
            }
            symbol += 1;
        }
        masks
    };
    /// What is added when the counter is below 32, then when it is 32.
    const COUNT: [[u16; L]; 2] = {
        let mut steps = [[0; L]; 2];
        steps[0][L - 1] = 1;
        steps
    };
}

/// The CDF update of `read_symbol()`. The masks come from memory because the compiler turns a
/// comparison with `symbol` into unpredictable branches.
#[inline(always)]
pub fn adapt<const L: usize>(cdf: &mut [u16; L], symbol: usize) {
    let n = L - 1;
    let count = cdf[n];
    // The counter is at most 32.
    let rate = (3 + (n.ilog2().min(2) as u16) + (count >> 4)) & 15;
    if L == 4 || L == 8 {
        // The counter as one more lane, which only `count` changes.
        let rising: &'static [u16; L] = &const { &Whole::<L>::RISING }[symbol % L];
        let count: &'static [u16; L] = &const { &Whole::<L>::COUNT }[usize::from(count >> 5 & 1)];
        for ((p, &up), &one) in cdf.iter_mut().zip(rising).zip(count) {
            let moved =
                (*p - ((*p >> rate) & !up)) + (((1u16 << 15).wrapping_sub(*p) >> rate) & up);
            *p = moved + one;
        }
        return;
    }
    let rising = &RISING[16 - (symbol & 15)..][..16];
    // The last value stays at 32768; with it, the loop has a number of steps that vectorizes.
    for (p, &up) in cdf[..n].iter_mut().zip(rising) {
        *p = (*p - ((*p >> rate) & !up)) + ((((1 << 15) - *p) >> rate) & up);
    }
    cdf[n] += u16::from(count < 32);
}

/// A CDF of 4 symbols: 32768 minus each of its 3 first values, then its counter, from the low bits.
#[derive(Debug, Clone, Copy)]
pub struct Cdf4(u64);

impl Cdf4 {
    /// Packs `cdf`, whose 4th value is 32768.
    pub const fn new(cdf: [u16; 5]) -> Self {
        const fn inverse(v: u16, i: usize) -> u64 {
            ((1 << 15) - v as u64) << (16 * i)
        }
        Self(inverse(cdf[0], 0) | inverse(cdf[1], 1) | inverse(cdf[2], 2) | (cdf[4] as u64) << 48)
    }

    /// The reverse of [`Cdf4::new`].
    pub fn unpacked(self) -> [u16; 5] {
        let value = |i: usize| (1 << 15) - (self.0 >> (16 * i)) as u16;
        [value(0), value(1), value(2), 1 << 15, (self.0 >> 48) as u16]
    }

    /// Sets the counter to 0.
    pub fn clear_counter(&mut self) {
        self.0 &= 0x0000_FFFF_FFFF_FFFF;
    }

    /// `adapt()`: the lanes of `rising` go towards 32768 and the others towards 0. The bits of the
    /// counter in `rising` do nothing. No lane carries into the next one: they all stay from 0 to
    /// 32767, as no CDF starts at 0.
    #[inline(always)]
    fn adapt(&mut self, rising: u64, rates: &[Rate; 4]) {
        let x = self.0;
        // The counter, at most 32, over 16.
        let class = (x >> 52) as usize & 3;
        let rate = &rates[class];
        // Both ways before the symbol is known: the next one may wait for this CDF.
        let to = |target: u64| {
            let moved = (target.wrapping_sub(x) >> (5 + class)) & rate.kept;
            x.wrapping_add(rate.step).wrapping_add(moved)
        };
        let (fallen, risen) = (to(rate.falling), to(rate.rising));
        self.0 = fallen ^ ((fallen ^ risen) & rising);
    }
}

/// How [`Cdf4::adapt`] moves the lanes for a range of counters. With `n` the bits of the rate,
/// `v - (v >> n)` is `v + ((2^15 - 1 - v) >> n) - c` and `v + ((2^15 - v) >> n)` is
/// `v + ((2^16 - 2^n - v) >> n) - c`, where `c = 2^(15 - n) - 1` keeps what is shifted positive.
#[derive(Debug)]
#[repr(align(32))]
struct Rate {
    /// What the lanes that fall and rise are subtracted from.
    falling: u64,
    rising: u64,
    /// The bits of each lane that hold its own shifted value.
    kept: u64,
    /// `-c` in each lane, and 1 in the counter until it is 32.
    step: u64,
}

/// By counter over 16, for CDFs that adapt, then for those that do not.
static RATES: [[Rate; 4]; 2] = {
    const LANES: u64 = 0x0000_0001_0001_0001;
    const fn rate(class: u32) -> Rate {
        let n = 5 + class;
        let count = if class < 2 { 1 << 48 } else { 0u64 };
        Rate {
            falling: ((1 << 15) - 1) * (LANES | 1 << 48),
            rising: (((1 << 16) - (1 << n)) * LANES) | (0xFFFF << 48),
            kept: ((1 << (16 - n)) - 1) * LANES,
            step: count.wrapping_sub(((1 << (15 - n)) - 1) * LANES),
        }
    }
    const FIXED: Rate = Rate {
        falling: 0,
        rising: 0,
        kept: 0,
        step: 0,
    };
    // The counter never gives the last class.
    [
        [rate(0), rate(1), rate(2), rate(2)],
        [FIXED, FIXED, FIXED, FIXED],
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    /// `read_symbol()` as the spec writes it: the first symbol whose scaled value is not above
    /// `SymbolValue`, then the update value by value. The reference for [`SymbolDecoder::symbol`].
    fn spec_symbol<const L: usize>(d: &mut SymbolDecoder, cdf: &mut [u16; L]) -> usize {
        let n = L - 1;
        let (value, r8) = (d.value(), d.range >> 24);
        let (mut symbol, mut prev, mut cur) = (n - 1, d.range >> 16, 0);
        for (s, &c) in cdf[..n - 1].iter().enumerate() {
            let v = ((r8 * ((32768 - u32::from(c)) >> EC_PROB_SHIFT)) >> (7 - EC_PROB_SHIFT))
                + EC_MIN_PROB * (n - 1 - s) as u32;
            if value >= v {
                (symbol, cur) = (s, v);
                break;
            }
            prev = v;
        }
        d.window -= u64::from(cur) << 48;
        d.renormalize(prev - cur);
        if !d.disable_update {
            let count = cdf[n];
            let rate = 3 + u32::from(count > 15) + u32::from(count > 31) + n.ilog2().min(2);
            for (i, p) in cdf[..n - 1].iter_mut().enumerate() {
                if i < symbol {
                    *p -= *p >> rate;
                } else {
                    *p += (32768 - *p) >> rate;
                }
            }
            cdf[n] += u16::from(count < 32);
        }
        symbol
    }

    /// Random CDFs of `L - 1` symbols, with equal neighbours and the extreme values, read from
    /// random data by both readers.
    fn symbol_matches_the_spec<const L: usize>() {
        let mut seed = L as u32;
        let data: Vec<u8> = (0..20_000).map(|_| lcg(&mut seed) as u8).collect();
        for round in 0..40 {
            let mut values: Vec<u16> = (0..L - 2)
                .map(|_| match lcg(&mut seed) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 32767,
                    3 => 32768,
                    _ => (lcg(&mut seed) % 32769) as u16,
                })
                .collect();
            values.sort_unstable();
            let mut cdf = [0; L];
            cdf[..L - 2].copy_from_slice(&values);
            cdf[L - 2] = 32768;
            cdf[L - 1] = [0, 15, 16, 31, 32][round % 5];
            let mut expected = cdf;
            let mut a = SymbolDecoder::new(&data, round % 7 == 3).unwrap();
            let mut b = a.clone();
            for i in 0..3_000 {
                let symbol = b.symbol(&mut cdf);
                assert_eq!(
                    symbol,
                    spec_symbol(&mut a, &mut expected),
                    "L {L}, read {i}"
                );
                assert_eq!(cdf, expected, "L {L}, read {i}");
                assert_eq!(
                    (a.window, a.range, a.lookahead),
                    (b.window, b.range, b.lookahead)
                );
            }
        }
    }

    #[test]
    fn every_cdf_size_reads_as_the_spec() {
        symbol_matches_the_spec::<3>();
        symbol_matches_the_spec::<4>();
        symbol_matches_the_spec::<5>();
        symbol_matches_the_spec::<6>();
        symbol_matches_the_spec::<7>();
        symbol_matches_the_spec::<8>();
        symbol_matches_the_spec::<9>();
        symbol_matches_the_spec::<10>();
        symbol_matches_the_spec::<11>();
        symbol_matches_the_spec::<12>();
        symbol_matches_the_spec::<13>();
        symbol_matches_the_spec::<14>();
        symbol_matches_the_spec::<15>();
        symbol_matches_the_spec::<16>();
        symbol_matches_the_spec::<17>();
    }

    #[test]
    fn packed_cdf_reads_as_the_unpacked_one() {
        let mut seed = 1u32;
        let data: Vec<u8> = std::iter::repeat_with(|| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as u8
        })
        .take(50_000)
        .collect();
        for start in [
            [8192, 16384, 24576],
            [1, 2, 3],
            [32000, 32700, 32767],
            [4, 32000, 32764],
        ] {
            for no_update in [false, true] {
                let mut cdf = [start[0], start[1], start[2], 32768, 0];
                let mut packed = Cdf4::new(cdf);
                let mut a = SymbolDecoder::new(&data, no_update).unwrap();
                let mut b = a.clone();
                for _ in 0..100_000 {
                    assert_eq!(a.symbol(&mut cdf), b.symbol4(&mut packed));
                    assert_eq!(packed.unpacked(), cdf);
                    assert_eq!((a.window, a.range), (b.window, b.range));
                }
            }
        }
    }

    /// A reference encoder (the inverse of §8.2, as in libaom's `od_ec_encode_q15`), to check
    /// that decoding gives back what was encoded.
    struct Encoder {
        low: u64,
        rng: u32,
        cnt: i32,
        precarry: Vec<u16>,
    }

    impl Encoder {
        fn new() -> Self {
            Self {
                low: 0,
                rng: 0x8000,
                cnt: -9,
                precarry: Vec::new(),
            }
        }

        /// Encodes `symbol` with the decoder's CDF convention (increasing, ending at 32768).
        fn encode(&mut self, cdf: &mut [u16], symbol: usize, adapt_cdf: bool) {
            let n = cdf.len() - 1;
            // libaom stores 32768 - cdf.
            let icdf = |i: usize| -> u32 { 32768 - u32::from(cdf[i]) };
            let fl = if symbol > 0 { icdf(symbol - 1) } else { 32768 };
            let fh = icdf(symbol);
            let r = self.rng;
            let nsyms = n as u32;
            let s = symbol as u32;
            let mut l = self.low;
            let scaled = |f: u32, k: u32| {
                (((r >> 8) * (f >> EC_PROB_SHIFT)) >> (7 - EC_PROB_SHIFT))
                    + EC_MIN_PROB * (nsyms - k)
            };
            let new_r = if fl < 32768 {
                let u = scaled(fl, s);
                let v = scaled(fh, s + 1);
                l += u64::from(r - u);
                u - v
            } else {
                r - scaled(fh, s + 1)
            };
            self.normalize(l, new_r);
            if adapt_cdf {
                adapt_slice(cdf, symbol);
            }
        }

        fn normalize(&mut self, mut low: u64, rng: u32) {
            let d = 16 - (32 - rng.leading_zeros()) as i32;
            let mut c = self.cnt;
            let mut s = c + d;
            if s >= 0 {
                c += 16;
                let mut m = (1u64 << c) - 1;
                if s >= 8 {
                    self.precarry.push((low >> c) as u16);
                    low &= m;
                    c -= 8;
                    m >>= 8;
                }
                self.precarry.push((low >> c) as u16);
                s = c + d - 24;
                low &= m;
            }
            self.low = low << d;
            self.rng = rng << d;
            self.cnt = s;
        }

        fn finish(mut self) -> Vec<u8> {
            let l = self.low;
            let mut c = self.cnt;
            let mut s = 10;
            let m = 0x3FFFu64;
            let mut e = ((l + m) & !m) | (m + 1);
            s += c;
            if s > 0 {
                let mut n = (1u64 << (c + 16)) - 1;
                loop {
                    self.precarry.push((e >> (c + 16)) as u16);
                    e &= n;
                    s -= 8;
                    c -= 8;
                    n >>= 8;
                    if s <= 0 {
                        break;
                    }
                }
            }
            let mut out = vec![0u8; self.precarry.len()];
            let mut carry = 0u16;
            for i in (0..self.precarry.len()).rev() {
                let v = self.precarry[i] + carry;
                out[i] = v as u8;
                carry = v >> 8;
            }
            out
        }
    }

    /// A small deterministic generator.
    /// `adapt()` on the CDF sizes of these tests.
    fn adapt_slice(cdf: &mut [u16], symbol: usize) {
        match cdf.len() {
            3 => adapt(<&mut [u16; 3]>::try_from(cdf).unwrap(), symbol),
            4 => adapt(<&mut [u16; 4]>::try_from(cdf).unwrap(), symbol),
            5 => adapt(<&mut [u16; 5]>::try_from(cdf).unwrap(), symbol),
            9 => adapt(<&mut [u16; 9]>::try_from(cdf).unwrap(), symbol),
            len => panic!("no test CDF of {len} values"),
        }
    }

    fn lcg(state: &mut u32) -> u32 {
        *state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        *state >> 16
    }

    fn round_trip(disable_update: bool) {
        let initial: Vec<Vec<u16>> = vec![
            vec![16384, 32768, 0],
            vec![4000, 12000, 30000, 32768, 0],
            vec![1000, 2000, 3000, 4000, 5000, 6000, 7000, 32768, 0],
            vec![32000, 32700, 32768, 0],
        ];
        let mut seed = 7;
        let script: Vec<(usize, usize)> = (0..5000)
            .map(|_| {
                let which = lcg(&mut seed) as usize % initial.len();
                let n = initial[which].len() - 1;
                // Favour the likely symbols, as real data does.
                let symbol = (lcg(&mut seed) as usize % (n + 2)).min(n - 1);
                (which, symbol)
            })
            .collect();
        let mut enc_cdfs = initial.clone();
        let mut enc = Encoder::new();
        for &(which, symbol) in &script {
            enc.encode(&mut enc_cdfs[which], symbol, !disable_update);
        }
        let data = enc.finish();
        let mut dec_cdfs = initial.clone();
        let mut dec = SymbolDecoder::new(&data, disable_update).unwrap();
        for (i, &(which, symbol)) in script.iter().enumerate() {
            assert_eq!(
                dec.read_symbol(&mut dec_cdfs[which]).unwrap(),
                symbol,
                "symbol {i}"
            );
        }
        assert_eq!(enc_cdfs, dec_cdfs);
        if disable_update {
            assert_eq!(dec_cdfs, initial);
        }
        dec.finish().unwrap();
    }

    #[test]
    fn decodes_what_the_reference_encoder_wrote() {
        round_trip(false);
        round_trip(true);
    }

    #[test]
    fn bools_and_literals() {
        let mut enc = Encoder::new();
        let values = [0x2Au32, 0x3, 0xFFFF, 0];
        for (&v, n) in values.iter().zip([6, 2, 16, 5]) {
            for i in (0..n).rev() {
                enc.encode(&mut [1 << 14, 1 << 15, 0], (v >> i & 1) as usize, false);
            }
        }
        let data = enc.finish();
        let mut dec = SymbolDecoder::new(&data, false).unwrap();
        for (&v, n) in values.iter().zip([6, 2, 16, 5]) {
            assert_eq!(dec.read_literal(n).unwrap(), v);
        }
        dec.finish().unwrap();
    }

    #[test]
    fn adaptation_moves_towards_the_symbol() {
        let mut cdf = [8192, 16384, 24576, 32768, 0];
        adapt(&mut cdf, 0);
        // rate = 3 + 0 + 0 + min(log2(4), 2) = 5: each value moves 1/32 of the way to 32768.
        assert_eq!(
            cdf,
            [
                8192 + (24576 >> 5),
                16384 + (16384 >> 5),
                24576 + (8192 >> 5),
                32768,
                1
            ]
        );
        // Eight symbols or more: the size term of the rate stops at 2.
        let mut cdf = [4096, 8192, 12288, 16384, 20480, 24576, 28672, 32768, 0];
        adapt(&mut cdf, 7);
        assert_eq!(
            cdf[..3],
            [4096 - (4096 >> 5), 8192 - (8192 >> 5), 12288 - (12288 >> 5)]
        );
        let mut cdf = [8192, 16384, 24576, 32768, 40];
        adapt(&mut cdf, 3);
        // A counter above 31 gives rate 3 + 1 + 1 + 2 = 7 and is not incremented; values move to 0.
        assert_eq!(
            cdf,
            [
                8192 - (8192 >> 7),
                16384 - (16384 >> 7),
                24576 - (24576 >> 7),
                32768,
                40
            ]
        );
    }

    #[test]
    fn reading_far_past_the_end_is_an_error() {
        let mut dec = SymbolDecoder::new(&[0x00], false).unwrap();
        for _ in 0..64 {
            dec.read_bool().unwrap();
        }
        assert!(dec.finish().is_err());
        assert!(SymbolDecoder::new(&[], false).is_err());
    }

    #[test]
    fn default_cdfs_are_valid() {
        let tables = crate::cdf_tables::all();
        assert_eq!(tables.len(), 96);
        let mut rows = 0;
        for (name, values, n) in tables {
            assert!(n >= 3 && values.len() % n == 0, "{name}");
            for cdf in values.chunks(n) {
                assert_eq!(cdf[n - 1], 0, "{name}: counter");
                assert_eq!(cdf[n - 2], 1 << 15, "{name}: last value");
                // As `Cdf4` needs it.
                assert!(cdf[0] > 0, "{name}: {cdf:?}");
                assert!(
                    cdf.windows(2).take(n - 2).all(|w| w[0] <= w[1]),
                    "{name}: {cdf:?}"
                );
                rows += 1;
            }
        }
        assert_eq!(rows, 4_011, "CDFs");
        // A few values checked against the specification text by hand.
        assert_eq!(crate::cdf_tables::DEFAULT_INTRABC_CDF, [30531, 32768, 0]);
        assert_eq!(
            crate::cdf_tables::DEFAULT_FILTER_INTRA_MODE_CDF,
            [8949, 12776, 17211, 29558, 32768, 0]
        );
        assert_eq!(
            crate::cdf_tables::DEFAULT_SEGMENT_ID_PREDICTED_CDF[2],
            [16384, 32768, 0]
        );
    }
}

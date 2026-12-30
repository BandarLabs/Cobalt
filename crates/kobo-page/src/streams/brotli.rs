//! Packing in the format that servers call `br`, for a page's own data.
//!
//! What packs whole sites once and for all tries many ways and keeps the
//! smallest. A page packs what it is about to send, on the reader's processor,
//! so this takes one way that is quick: it looks for the longest repetition
//! among a few earlier places that begin alike, and writes each part with three
//! codes made for it. That is as small as gzip makes it and takes as long.
//! Every reader of the format can unpack it.

/// How far back something may be repeated from. A larger distance needs more
/// memory in whoever unpacks it.
const WINDOW: usize = (1 << 18) - 16;
/// How much is written with the same codes.
const PART: usize = 1 << 17;
/// How many earlier places are remembered by how they begin.
const PLACES: usize = 1 << 14;
/// Earlier places looked at for each beginning.
const TRIES: usize = 4;
const LONGEST: usize = 2118 + (1 << 20);

/// First lengths of the codes for how much is taken as it is, and the bits
/// after them that say how much more.
const TAKEN: [(u32, u32); 24] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 1),
    (8, 1),
    (10, 2),
    (14, 2),
    (18, 3),
    (26, 3),
    (34, 4),
    (50, 4),
    (66, 5),
    (98, 5),
    (130, 6),
    (194, 7),
    (322, 8),
    (578, 9),
    (1090, 10),
    (2114, 12),
    (6210, 14),
    (22594, 24),
];
/// The same for how much is repeated.
const REPEATED: [(u32, u32); 24] = [
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 1),
    (12, 1),
    (14, 2),
    (18, 2),
    (22, 3),
    (30, 3),
    (38, 4),
    (54, 4),
    (70, 5),
    (102, 5),
    (134, 6),
    (198, 7),
    (326, 8),
    (582, 9),
    (1094, 10),
    (2118, 24),
];
/// Where the codes for both lengths together begin, by eights of either.
const TOGETHER: [[u32; 3]; 3] = [[128, 192, 384], [256, 320, 512], [448, 576, 640]];

/// Takes bytes in pieces and gives them packed.
pub struct Packer {
    /// What was packed last, as far as it can be repeated, and what is to come.
    data: Vec<u8>,
    /// Up to where of that is packed.
    done: usize,
    places: Vec<[u32; TRIES]>,
    /// The distance of the last repetition, which is short to say again.
    last: usize,
    bits: Bits,
}
impl Packer {
    pub fn new() -> Packer {
        let mut bits = Bits::default();
        // The size of the window.
        bits.put(1 | (18 - 17) << 1, 4);
        Packer {
            data: Vec::new(),
            done: 0,
            places: Vec::new(),
            last: 4,
            bits,
        }
    }
    pub fn push(&mut self, mut data: &[u8], out: &mut Vec<u8>) {
        while !data.is_empty() {
            let room = PART - (self.data.len() - self.done);
            let (now, later) = data.split_at(room.min(data.len()));
            self.data.extend_from_slice(now);
            data = later;
            if self.data.len() - self.done == PART {
                self.part();
            }
        }
        out.append(&mut self.bits.out);
    }
    pub fn end(&mut self, out: &mut Vec<u8>) {
        if self.done < self.data.len() {
            self.part();
        }
        // An empty part that is the last.
        self.bits.put(3, 2);
        self.bits.fill();
        out.append(&mut self.bits.out);
    }

    /// Writes all that has come so far.
    fn part(&mut self) {
        let (from, to) = (self.done, self.data.len());
        let before = self.last;
        let steps = self.steps(from, to);
        let mut codes = [vec![0; 256], vec![0; 704], vec![0; 64]];
        let mut at = from;
        for s in &steps {
            for &b in &self.data[at..at + s.taken] {
                codes[0][usize::from(b)] += 1;
            }
            at += s.taken + s.repeated;
            codes[1][s.lengths().0 as usize] += 1;
            if s.repeated > 0 {
                codes[2][s.distance().0 as usize] += 1;
            }
        }
        let codes = codes.map(|counts| Code::new(&counts));
        let bits = &mut self.bits;
        let start = (bits.out.len(), bits.held, bits.count);
        bits.begin(to - from);
        // One kind of each code, distances as they are, and nothing that goes
        // by what comes before.
        bits.put(0, 1 + 3 + 6 + 2 + 2);
        for (code, width) in codes.iter().zip([8, 10, 6]) {
            code.write(bits, width);
        }
        let mut at = from;
        for s in &steps {
            let (code, taken, repeated) = s.lengths();
            codes[1].put(bits, code);
            bits.put(taken.0, taken.1);
            bits.put(repeated.0, repeated.1);
            for &b in &self.data[at..at + s.taken] {
                codes[0].put(bits, u32::from(b));
            }
            at += s.taken + s.repeated;
            if s.repeated > 0 {
                let (code, more, width) = s.distance();
                codes[2].put(bits, code);
                bits.put(more, width);
            }
        }
        if bits.out.len() - start.0 > to - from + 8 {
            // It is packed already, or was never going to be smaller.
            bits.out.truncate(start.0);
            (bits.held, bits.count) = (start.1, start.2);
            self.last = before;
            bits.begin(to - from);
            bits.put(1, 1);
            bits.fill();
            bits.out.extend_from_slice(&self.data[from..to]);
        }
        self.done = to;
        if self.done > 2 * WINDOW {
            let gone = self.done - WINDOW;
            self.data.drain(..gone);
            self.done = WINDOW;
            for p in self.places.iter_mut().flatten() {
                *p = (*p as usize).saturating_sub(gone) as u32;
            }
        }
    }
    /// What to take as it is and what to repeat. Places are counted from one,
    /// so that zero is none.
    fn steps(&mut self, from: usize, to: usize) -> Vec<Step> {
        if self.places.is_empty() {
            self.places = vec![[0; TRIES]; PLACES];
        }
        let data = &self.data[..to];
        let mut steps = Vec::new();
        let (mut at, mut taken) = (from, from);
        while at + 4 <= to {
            let word = u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
            let key = (word.wrapping_mul(0x9e37_79b1) >> 18) as usize % PLACES;
            let row = &mut self.places[key];
            let mut best = (0, 0);
            for &p in row.iter().filter(|&&p| p > 0) {
                let p = p as usize - 1;
                if p >= at || at - p > WINDOW {
                    continue;
                }
                let most = (to - at).min(LONGEST);
                let same = (0..most).take_while(|&i| data[p + i] == data[at + i]);
                let n = same.count();
                if n > best.0 {
                    best = (n, at - p);
                }
                if n == most {
                    break;
                }
            }
            row.rotate_right(1);
            row[0] = at as u32 + 1;
            // What is far away takes more to say than a few letters do.
            let least = if best.1 > 1 << 12 { 5 } else { 4 };
            if best.0 < least {
                // In what does not repeat at all the steps grow longer.
                at += 1 + ((at - taken) >> 8);
                continue;
            }
            steps.push(Step {
                taken: at - taken,
                repeated: best.0,
                back: best.1,
                again: best.1 == self.last,
            });
            self.last = best.1;
            at += best.0;
            taken = at;
        }
        if taken < to {
            steps.push(Step {
                taken: to - taken,
                repeated: 0,
                back: 0,
                again: false,
            });
        }
        steps
    }
}

/// So many bytes as they are, and then so many again from further back.
struct Step {
    taken: usize,
    /// None at the end of a part.
    repeated: usize,
    back: usize,
    /// From as far back as the time before.
    again: bool,
}
impl Step {
    /// The code for both lengths, and for either what is more than its code
    /// says, with how many bits that is written in.
    fn lengths(&self) -> (u32, (u32, u32), (u32, u32)) {
        let find = |of: &[(u32, u32); 24], n: u32| {
            let i = of.partition_point(|x| x.0 <= n) - 1;
            (i, (n - of[i].0, of[i].1))
        };
        let (a, taken) = find(&TAKEN, self.taken as u32);
        let (b, repeated) = find(&REPEATED, self.repeated.max(2) as u32);
        let code = TOGETHER[a / 8][b / 8] + ((a & 7) << 3 | (b & 7)) as u32;
        (code, taken, repeated)
    }
    /// The code for the distance, and the bits after it.
    fn distance(&self) -> (u32, u32, u32) {
        if self.again {
            return (0, 0, 0);
        }
        let v = self.back as u32 + 3;
        let width = v.ilog2() - 1;
        let half = v >> width & 1;
        (14 + 2 * width + half, v & ((1 << width) - 1), width)
    }
}

/// Bits on their way into bytes, the lowest first.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    held: u64,
    count: u32,
}
impl Bits {
    fn put(&mut self, bits: u32, count: u32) {
        self.held |= u64::from(bits) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }
    /// The beginning of a part that is not the last, with its length in as few
    /// fours of bits as it needs.
    fn begin(&mut self, len: usize) {
        let len = len as u32 - 1;
        let more = u32::from(len >> 16 > 0);
        self.put(more << 1, 3);
        self.put(len, 16 + 4 * more);
    }
    /// Zeros up to the next whole byte.
    fn fill(&mut self) {
        self.put(0, (8 - self.count) % 8);
    }
}

/// How each symbol is written: often seen ones shorter.
struct Code {
    lengths: Vec<u8>,
    words: Vec<u16>,
    /// The only one there is, which then takes no bits at all.
    only: Option<u32>,
}
impl Code {
    fn new(counts: &[u32]) -> Code {
        let mut used = (0..counts.len()).filter(|&i| counts[i] > 0);
        let first = used.next().unwrap_or(0);
        if used.next().is_none() {
            return Code {
                lengths: Vec::new(),
                words: Vec::new(),
                only: Some(first as u32),
            };
        }
        let lengths = lengths(counts, 15);
        Code {
            words: words(&lengths),
            lengths,
            only: None,
        }
    }
    fn put(&self, bits: &mut Bits, symbol: u32) {
        if self.only.is_none() {
            let i = symbol as usize;
            bits.put(self.words[i].into(), self.lengths[i].into());
        }
    }
    /// Writes the lengths, from which whoever reads them makes the same code.
    fn write(&self, bits: &mut Bits, width: u32) {
        if let Some(only) = self.only {
            bits.put(1, 4);
            bits.put(only, width);
            return;
        }
        let used = self.lengths.iter().rposition(|&l| l > 0).unwrap_or(0) + 1;
        let mut all = Vec::new();
        for run in self.lengths[..used].chunk_by(|a, b| a == b) {
            say_run(run[0], run.len(), &mut all);
        }
        let mut counts = [0; 18];
        for &(symbol, _) in &all {
            counts[usize::from(symbol)] += 1;
        }
        // These lengths are written with a code of their own, whose lengths
        // are written in a fixed way and order.
        const ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        const FIXED: [(u32, u32); 6] = [(0, 2), (7, 4), (3, 3), (2, 2), (1, 2), (15, 4)];
        let single = counts.iter().filter(|&&n| n > 0).count() == 1;
        let own = lengths(&counts, 5);
        bits.put(0, 2);
        let mut room = 32;
        for i in ORDER {
            let (word, width) = FIXED[usize::from(own[i])];
            bits.put(word, width);
            if own[i] > 0 {
                room -= 32 >> own[i];
            }
            if room == 0 {
                break;
            }
        }
        let words = words(&own);
        for (symbol, more) in all {
            let i = usize::from(symbol);
            if !single {
                bits.put(words[i].into(), own[i].into());
            }
            match symbol {
                16 => bits.put(more, 2),
                17 => bits.put(more, 3),
                _ => {}
            }
        }
    }
}
/// Says the same length so many times over.
fn say_run(length: u8, times: usize, all: &mut Vec<(u8, u32)>) {
    let (sign, width, mut left) = match length {
        0 => (17, 3, times),
        _ => {
            all.push((length, 0));
            (16, 2, times - 1)
        }
    };
    if left < 3 {
        all.extend(std::iter::repeat_n((length, 0), left));
        return;
    }
    // Each sign after another counts for as many times more, so they are found
    // from the last to the first.
    left -= 3;
    let from = all.len();
    loop {
        all.push((sign, left as u32 & ((1 << width) - 1)));
        left >>= width;
        if left == 0 {
            break;
        }
        left -= 1;
    }
    all[from..].reverse();
}
/// How long the word for each symbol is, none longer than `most`.
fn lengths(counts: &[u32], most: u8) -> Vec<u8> {
    let mut counts = counts.to_vec();
    loop {
        // Pairs of what is seen least are put together until one is left. The
        // leaves are in order, and so are the pairs as they are made.
        let mut leaves: Vec<(u32, usize)> = Vec::new();
        for (i, &n) in counts.iter().enumerate().filter(|c| *c.1 > 0) {
            leaves.push((n, i));
        }
        leaves.sort_unstable();
        let n = leaves.len();
        let mut lengths = vec![0; counts.len()];
        if n < 2 {
            leaves.iter().for_each(|l| lengths[l.1] = 1);
            return lengths;
        }
        let mut weights: Vec<u32> = leaves.iter().map(|l| l.0).collect();
        let mut above = vec![0; 2 * n - 1];
        let (mut leaf, mut pair) = (0, n);
        for made in n..2 * n - 1 {
            let mut least = || {
                let is_leaf = leaf < n && (pair == made || weights[leaf] <= weights[pair]);
                let next = if is_leaf { &mut leaf } else { &mut pair };
                *next += 1;
                *next - 1
            };
            let (a, b) = (least(), least());
            (above[a], above[b]) = (made, made);
            weights.push(weights[a] + weights[b]);
        }
        let mut deep = vec![0u32; 2 * n - 1];
        for i in (0..2 * n - 2).rev() {
            deep[i] = deep[above[i]] + 1;
        }
        if deep[..n].iter().all(|&d| d <= most.into()) {
            for (l, d) in leaves.iter().zip(deep) {
                lengths[l.1] = d as u8;
            }
            return lengths;
        }
        // Flatter counts make a flatter tree.
        for c in counts.iter_mut().filter(|c| **c > 0) {
            *c = (*c >> 1).max(1);
        }
    }
}
/// The words that belong to such lengths, their first bit lowest.
fn words(lengths: &[u8]) -> Vec<u16> {
    let mut next = [0u32; 17];
    for &l in lengths.iter().filter(|&&l| l > 0) {
        next[usize::from(l) + 1] += 1;
    }
    for l in 1..17 {
        next[l] = (next[l] + next[l - 1]) << usize::from(l > 1);
    }
    let word = |&l: &u8| {
        if l == 0 {
            return 0;
        }
        let w = next[usize::from(l)];
        next[usize::from(l)] += 1;
        (w as u16).reverse_bits() >> (16 - l)
    };
    lengths.iter().map(word).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::streams::compress::{Decompressor, Format};

    fn packed(data: &[u8], step: usize) -> Vec<u8> {
        let (mut p, mut out) = (Packer::new(), Vec::new());
        data.chunks(step).for_each(|d| p.push(d, &mut out));
        p.end(&mut out);
        out
    }
    fn unpacked(data: &[u8]) -> Vec<u8> {
        let (mut d, mut all) = (Decompressor::new(Format::Brotli), Vec::new());
        let mut rest = data;
        loop {
            let mut out = Vec::new();
            let more = d.push(&mut rest, &mut out).expect("what was packed here");
            all.extend(out);
            if !more {
                break;
            }
        }
        assert!(d.is_done(), "the end was found");
        all
    }

    #[test]
    fn whatever_is_packed_comes_back_as_it_was() {
        let text: String = (0..60_000)
            .map(|i| format!("{} words, ", i % 997))
            .collect();
        let mut x = 1u32;
        let mut noise = || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        };
        let noise: Vec<u8> = (0..300_000).map(|_| noise()).collect();
        let skewed: Vec<u8> = noise.iter().map(|b| b.leading_zeros() as u8).collect();
        let mixed = [text.as_bytes(), &noise, &[0; 400_000], text.as_bytes()].concat();
        let all: [&[u8]; 9] = [
            b"",
            b"a",
            b"ab",
            b"aaaaaaaaaaaaaaaaaaaaaaaa",
            b"\0\x01\x02\xff",
            text.as_bytes(),
            &noise,
            &skewed,
            &mixed,
        ];
        for data in all {
            for step in [997, 1 << 20] {
                assert!(
                    unpacked(&packed(data, step)) == data,
                    "{} bytes",
                    data.len()
                );
            }
        }
    }

    #[test]
    fn what_repeats_gets_much_smaller_and_noise_hardly_larger() {
        let text: String = (0..20_000).map(|i| format!("{} words, ", i % 97)).collect();
        assert!(packed(text.as_bytes(), text.len()).len() < text.len() / 20);
        let noise: Vec<u8> = (0..200_000u64)
            .map(|i| (i.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(17) >> 40) as u8)
            .collect();
        assert!(packed(&noise, 1000).len() < noise.len() + 32);
    }

    #[test]
    fn a_code_never_has_a_word_that_is_too_long() {
        // Counts like these make the deepest tree there can be.
        let mut counts = vec![1, 1];
        while counts.len() < 30 {
            counts.push(counts[counts.len() - 1] + counts[counts.len() - 2]);
        }
        let l = lengths(&counts, 15);
        assert!(l.iter().all(|&l| (1..=15).contains(&l)));
        let whole: u32 = l.iter().map(|&l| 1 << (15 - l)).sum();
        assert_eq!(whole, 1 << 15, "no word is left over");
    }
}

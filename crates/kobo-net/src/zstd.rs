//! Reading a body the server packed with Zstandard.
//!
//! It is not asked for, because Brotli makes text smaller and nearly every host
//! that has this has that too. But some send it whatever they were offered, and
//! a page that cannot be read is worse than one that takes a little longer.
//!
//! What has been unpacked is itself the history that later parts refer back to,
//! so nothing is held beside it but the tables of one block, and those are at
//! most a few kilobytes each. Every number comes from the server: none is used
//! for a place or a length before it has been compared with what is there.

/// What keeps a body from being read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wrong {
    /// It is longer than whoever asked wants to have.
    TooLarge,
    /// It is not a whole stream of this kind.
    Broken,
}
type Found<T> = Result<T, Wrong>;

/// The most that one block unpacks to.
const BLOCK: usize = 128 << 10;
/// How far back a stream may refer on the web. One that wants more is not meant
/// for browsers.
const WINDOW: u64 = 8 << 20;
const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

/// Whether a header names this encoding.
#[must_use]
pub fn is_zstd(encoding: &str) -> bool {
    encoding.trim().eq_ignore_ascii_case("zstd")
}

/// Expands all frames of a body, refusing to produce more than `limit` bytes.
///
/// The sum that a frame may end with is passed over: the line that it came over
/// has looked after that already.
///
/// # Errors
///
/// [`Wrong::TooLarge`] when it expands past `limit`, and [`Wrong::Broken`] when
/// it is not a whole stream.
pub fn expand(body: &[u8], limit: usize) -> Found<Vec<u8>> {
    let mut from = Bytes(body);
    let mut out = Vec::new();
    while !from.0.is_empty() {
        let magic = from.take(4)?;
        if magic == MAGIC {
            frame(&mut from, &mut out, limit)?;
        } else if magic[1..] == [0x2a, 0x4d, 0x18] && magic[0] >> 4 == 5 {
            // A part that says of itself that it is to be passed over.
            let size = from.number(4)?;
            from.take(size)?;
        } else {
            return Err(Wrong::Broken);
        }
    }
    Ok(out)
}
fn sound(is: bool) -> Found<()> {
    if is {
        Ok(())
    } else {
        Err(Wrong::Broken)
    }
}

/// What is left to read of some bytes.
struct Bytes<'a>(&'a [u8]);
impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Found<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(n).ok_or(Wrong::Broken)?;
        self.0 = rest;
        Ok(part)
    }
    fn byte(&mut self) -> Found<u8> {
        self.take(1).map(|b| b[0])
    }
    /// A number of so many bytes, the smallest part first.
    fn number(&mut self, n: usize) -> Found<usize> {
        let part = self.take(n)?;
        let all = part.iter().rev();
        Ok(all.fold(0, |sum, &b| sum << 8 | usize::from(b)))
    }
}

/// How many bits a number has, which is not 0.
fn bits_of(n: usize) -> u32 {
    usize::BITS - n.leading_zeros()
}
fn mask(bits: u32) -> u64 {
    (1_u64 << bits.min(63)) - 1
}
/// Up to 32 bits that begin at a bit of some bytes. Past their end are zeros.
fn bits_at(bytes: &[u8], at: usize, n: u32) -> u64 {
    let from = at / 8;
    let whole: Option<[u8; 8]> = bytes.get(from..from + 8).and_then(|b| b.try_into().ok());
    let word = whole.map_or_else(
        || {
            let rest = bytes.get(from..).unwrap_or_default();
            let all = rest.iter().take(8).rev();
            all.fold(0, |sum, &b| sum << 8 | u64::from(b))
        },
        u64::from_le_bytes,
    );
    word >> (at % 8) & mask(n)
}

/// Bits that are read from their end to their beginning, which is how most of a
/// block is written.
struct Back<'a> {
    bytes: &'a [u8],
    left: usize,
    /// More were asked for than there were.
    is_over: bool,
}
impl<'a> Back<'a> {
    fn new(bytes: &'a [u8]) -> Found<Self> {
        // The highest bit that is set only shows where the others end.
        let last = bytes.last().filter(|&&b| b != 0).ok_or(Wrong::Broken)?;
        let left = (bytes.len() - 1) * 8 + bits_of(usize::from(*last)) as usize - 1;
        Ok(Self {
            bytes,
            left,
            is_over: false,
        })
    }
    /// The next bits, with zeros for what is missing.
    fn peek(&self, n: u32) -> u64 {
        let wanted = n as usize;
        if self.left >= wanted {
            return bits_at(self.bytes, self.left - wanted, n);
        }
        let there = bits_at(self.bytes, 0, self.left as u32);
        there << (wanted - self.left) & mask(n)
    }
    fn skip(&mut self, n: u32) {
        self.is_over |= self.left < n as usize;
        self.left = self.left.saturating_sub(n as usize);
    }
    fn take(&mut self, n: u32) -> usize {
        let bits = self.peek(n);
        self.skip(n);
        bits as usize
    }
    fn is_done(&self) -> bool {
        self.left == 0 && !self.is_over
    }
}

/// One entry of a table of states: what it stands for, and how the next is
/// found.
#[derive(Clone, Copy, Default)]
struct State {
    sign: u8,
    bits: u8,
    base: u16,
}
/// The states for signs that are not equally likely.
struct Table {
    accuracy: u32,
    states: Vec<State>,
}
impl Table {
    /// A table for one sign alone.
    fn of_one(sign: u8) -> Self {
        let state = State {
            sign,
            ..State::default()
        };
        Self {
            accuracy: 0,
            states: vec![state],
        }
    }
    /// Gives each sign as many states as it is likely, and one to those that
    /// are named with -1.
    fn new(likely: &[i16], accuracy: u32) -> Found<Self> {
        let size = 1_usize << accuracy;
        let mut states = vec![State::default(); size];
        let mut next = vec![0_usize; likely.len()];
        let mut high = size;
        for (sign, _) in likely.iter().enumerate().filter(|x| *x.1 == -1) {
            high = high.checked_sub(1).ok_or(Wrong::Broken)?;
            states[high].sign = sign as u8;
            next[sign] = 1;
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mut at = 0;
        for (sign, &n) in likely.iter().enumerate().filter(|x| *x.1 > 0) {
            next[sign] = n.unsigned_abs().into();
            for _ in 0..n {
                sound(at < high)?;
                states[at].sign = sign as u8;
                loop {
                    at = (at + step) & (size - 1);
                    if at < high || at == 0 {
                        break;
                    }
                }
            }
        }
        sound(at == 0)?;
        for state in &mut states {
            let n = &mut next[usize::from(state.sign)];
            sound(*n != 0)?;
            let bits = (accuracy + 1).saturating_sub(bits_of(*n));
            let base = (*n << bits).checked_sub(size).ok_or(Wrong::Broken)?;
            (state.bits, state.base) = (bits as u8, base as u16);
            *n += 1;
        }
        Ok(Self { accuracy, states })
    }
    /// Reads how likely each sign is. `most` is the greatest accuracy that is
    /// allowed there and `last` the greatest sign.
    fn read(from: &mut Bytes, most: u32, last: usize) -> Found<Self> {
        let bytes = from.0;
        let accuracy = bits_at(bytes, 0, 4) as u32 + 5;
        sound(accuracy <= most)?;
        let mut at = 4;
        let mut left = 1_usize << accuracy;
        let mut likely = Vec::new();
        while left > 0 {
            sound(likely.len() <= last)?;
            // The smaller numbers of those that could still come take one bit
            // less than the others.
            let bits = bits_of(left + 1);
            let low = (1_usize << (bits - 1)) - 1;
            let short = (1_usize << bits) - 1 - (left + 1);
            let mut n = bits_at(bytes, at, bits) as usize;
            at += bits as usize;
            if n & low < short {
                at -= 1;
                n &= low;
            } else if n > low {
                n -= short;
            }
            // What is written is one more than what is meant, which can be -1.
            left = match n {
                0 => left - 1,
                n => left.checked_sub(n - 1).ok_or(Wrong::Broken)?,
            };
            likely.push(n as i16 - 1);
            // After one that is never met it is told how many more are not.
            let mut more = if n == 1 { 3 } else { 0 };
            while more == 3 {
                more = bits_at(bytes, at, 2) as usize;
                at += 2;
                likely.resize(likely.len() + more, 0);
                sound(likely.len() <= last + 1)?;
            }
        }
        from.take(at.div_ceil(8))?;
        Self::new(&likely, accuracy)
    }
    fn at(&self, state: usize) -> Found<State> {
        self.states.get(state).copied().ok_or(Wrong::Broken)
    }
}

/// The codes of the literals: for every run of bits what it stands for and how
/// many of the bits belong to that.
struct Codes {
    longest: u32,
    of: Vec<(u8, u8)>,
}
impl Codes {
    fn read(from: &mut Bytes) -> Found<Self> {
        let head = usize::from(from.byte()?);
        let mut weights: Vec<u8> = Vec::new();
        if head >= 128 {
            let n = head - 127;
            for pair in from.take(n.div_ceil(2))? {
                weights.extend([pair >> 4, pair & 15]);
            }
            weights.truncate(n);
        } else {
            let mut from = Bytes(from.take(head)?);
            let table = Table::read(&mut from, 6, 255)?;
            let mut bits = Back::new(from.0)?;
            let mut now = bits.take(table.accuracy);
            let mut other = bits.take(table.accuracy);
            // Two states take turns until there are no more bits.
            loop {
                sound(weights.len() < 255)?;
                let state = table.at(now)?;
                weights.push(state.sign);
                now = usize::from(state.base) + bits.take(state.bits.into());
                if bits.is_over {
                    weights.push(table.at(other)?.sign);
                    break;
                }
                std::mem::swap(&mut now, &mut other);
            }
        }
        sound(weights.len() < 256 && weights.iter().all(|&w| w <= 11))?;
        // The last weight is not written: it is what is left to a power of two.
        let sum = |all: &[u8]| -> usize { all.iter().map(|&w| (1 << w) >> 1).sum() };
        let written = sum(&weights);
        sound(written != 0)?;
        let longest = bits_of(written);
        let left = (1 << longest) - written;
        sound(longest <= 11 && left.is_power_of_two())?;
        weights.push(bits_of(left) as u8);
        let mut of = Vec::with_capacity(1 << longest);
        for weight in 1..=longest as u8 {
            for (sign, _) in weights.iter().enumerate().filter(|x| *x.1 == weight) {
                let bits = longest as u8 + 1 - weight;
                let size = of.len() + (1 << (weight - 1));
                of.resize(size, (sign as u8, bits));
            }
        }
        sound(of.len() == 1 << longest)?;
        Ok(Self { longest, of })
    }
    /// Reads `n` literals of one stream, which has to end with them.
    fn unpack(&self, stream: &[u8], n: usize, out: &mut Vec<u8>) -> Found<()> {
        let mut bits = Back::new(stream)?;
        for _ in 0..n {
            let at = bits.peek(self.longest) as usize;
            let &(sign, length) = self.of.get(at).ok_or(Wrong::Broken)?;
            bits.skip(length.into());
            sound(!bits.is_over)?;
            out.push(sign);
        }
        sound(bits.is_done())
    }
}

/// What the blocks of a frame leave to the ones after them.
struct Kept {
    codes: Option<Codes>,
    /// For how many literals go before a copy, for how far back it is from, and
    /// for how long it is.
    tables: [Option<Table>; 3],
    /// How far back the last ones were from.
    offsets: [usize; 3],
}

fn frame(from: &mut Bytes, out: &mut Vec<u8>, limit: usize) -> Found<()> {
    let says = from.byte()?;
    sound(says & 8 == 0)?;
    let is_single = says & 32 != 0;
    let mut window = 0;
    if !is_single {
        let form = usize::from(from.byte()?);
        let least = 1_u64 << (10 + (form >> 3));
        window = least + least / 8 * (form as u64 & 7);
    }
    // Nobody has been given a dictionary.
    let name = from.number([0, 1, 2, 4][usize::from(says & 3)])?;
    sound(name == 0)?;
    // An absent size lets the frame end at any length. A written zero
    // promises an empty frame. Only the two-byte field counts from 256
    // (RFC 8878, section 3.1.1.1.4).
    let length = match says >> 6 {
        0 if is_single => Some(from.number(1)?),
        0 => None,
        1 => Some(from.number(2)? + 256),
        2 => Some(from.number(4)?),
        _ => {
            let low = from.number(4)?;
            sound(from.number(4)? == 0).map_err(|_| Wrong::TooLarge)?;
            Some(low)
        }
    };
    if let Some(n) = length {
        has_room(out, n, limit)?;
        if is_single {
            window = n as u64;
        }
    }
    sound(window <= WINDOW)?;
    let start = out.len();
    let mut kept = Kept {
        codes: None,
        tables: [None, None, None],
        offsets: [1, 4, 8],
    };
    loop {
        let head = from.number(3)?;
        let size = head >> 3;
        match head >> 1 & 3 {
            0 => {
                let plain = from.take(size)?;
                has_room(out, size, limit)?;
                out.extend_from_slice(plain);
            }
            1 => {
                let sign = from.byte()?;
                sound(size <= BLOCK)?;
                has_room(out, size, limit)?;
                out.resize(out.len() + size, sign);
            }
            2 => {
                let packed = from.take(size)?;
                block(packed, &mut kept, out, (start, limit))?;
            }
            _ => return Err(Wrong::Broken),
        }
        if head & 1 != 0 {
            break;
        }
    }
    if says & 4 != 0 {
        from.take(4)?;
    }
    sound(length.is_none_or(|n| out.len() - start == n))
}
fn has_room(out: &[u8], more: usize, limit: usize) -> Found<()> {
    if more > limit.saturating_sub(out.len()) {
        Err(Wrong::TooLarge)
    } else {
        Ok(())
    }
}

/// The bytes that a block brings itself, before it is told where they go.
fn literals(from: &mut Bytes, kept: &mut Kept) -> Found<Vec<u8>> {
    let first = usize::from(*from.0.first().ok_or(Wrong::Broken)?);
    let (kind, form) = (first & 3, first >> 2 & 3);
    if kind < 2 {
        let size = match form {
            1 => from.number(2)? >> 4,
            3 => from.number(3)? >> 4,
            _ => from.number(1)? >> 3,
        };
        sound(size <= BLOCK)?;
        return Ok(match kind {
            0 => from.take(size)?.to_vec(),
            _ => vec![from.byte()?; size],
        });
    }
    let (head, bits) = [(3, 10), (3, 10), (4, 14), (5, 18)][form];
    // Five bytes do not fit into a number of this size on every device.
    let head = from.take(head)?;
    let size = bits_at(head, 4, bits) as usize;
    let packed = bits_at(head, 4 + bits as usize, bits) as usize;
    sound(size <= BLOCK)?;
    let mut from = Bytes(from.take(packed)?);
    if kind == 2 {
        kept.codes = Some(Codes::read(&mut from)?);
    }
    let codes = kept.codes.as_ref().ok_or(Wrong::Broken)?;
    let mut out = Vec::with_capacity(size);
    if form == 0 {
        codes.unpack(from.0, size, &mut out)?;
        return Ok(out);
    }
    let sizes = [from.number(2)?, from.number(2)?, from.number(2)?];
    let each = size.div_ceil(4);
    let last = size.checked_sub(3 * each).ok_or(Wrong::Broken)?;
    for size in sizes {
        codes.unpack(from.take(size)?, each, &mut out)?;
    }
    codes.unpack(from.0, last, &mut out)?;
    Ok(out)
}

/// What the codes from 16 on mean for the number of literals before a copy: the
/// least of it, and how many bits say what is to be added.
const LITERALS: [(usize, u32); 20] = [
    (16, 1),
    (18, 1),
    (20, 1),
    (22, 1),
    (24, 2),
    (28, 2),
    (32, 3),
    (40, 3),
    (48, 4),
    (64, 6),
    (128, 7),
    (256, 8),
    (512, 9),
    (1024, 10),
    (2048, 11),
    (4096, 12),
    (8192, 13),
    (16384, 14),
    (32768, 15),
    (65536, 16),
];
/// The same for the length of a copy, from code 32 on.
const COPIES: [(usize, u32); 21] = [
    (35, 1),
    (37, 1),
    (39, 1),
    (41, 1),
    (43, 2),
    (47, 2),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 5),
    (131, 7),
    (259, 8),
    (515, 9),
    (1027, 10),
    (2051, 11),
    (4099, 12),
    (8195, 13),
    (16387, 14),
    (32771, 15),
    (65539, 16),
];
/// How likely the codes are where a block does not say: of literals, of how far
/// back a copy is from, and of its length. The accuracy stands before them.
const USUAL: [(u32, &[i16]); 3] = [
    (
        6,
        &[
            4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1,
            1, 1, 1, -1, -1, -1, -1,
        ],
    ),
    (
        5,
        &[
            1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1,
            -1,
        ],
    ),
    (
        6,
        &[
            1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
        ],
    ),
];
/// The greatest accuracy and the greatest code of each.
const MOST: [(u32, u8); 3] = [(9, 35), (8, 31), (9, 52)];

/// Unpacks one block behind what `out` has. `start` is where its frame begins,
/// which is as far back as it may go.
fn block(
    packed: &[u8],
    kept: &mut Kept,
    out: &mut Vec<u8>,
    (start, limit): (usize, usize),
) -> Found<()> {
    let mut from = Bytes(packed);
    let literals = literals(&mut from, kept)?;
    let mut literals = Bytes(&literals);
    let copies = match usize::from(from.byte()?) {
        n if n < 128 => n,
        n if n < 255 => ((n - 128) << 8) + usize::from(from.byte()?),
        _ => from.number(2)? + 0x7f00,
    };
    if copies == 0 {
        sound(from.0.is_empty())?;
        has_room(out, literals.0.len(), limit)?;
        out.extend_from_slice(literals.0);
        return Ok(());
    }
    let ways = from.byte()?;
    sound(ways.trailing_zeros() >= 2)?;
    for (i, table) in kept.tables.iter_mut().enumerate() {
        let (most, last) = MOST[i];
        match ways >> (6 - 2 * i) & 3 {
            0 => *table = Some(Table::new(USUAL[i].1, USUAL[i].0)?),
            1 => {
                let sign = from.byte()?;
                sound(sign <= last)?;
                *table = Some(Table::of_one(sign));
            }
            2 => *table = Some(Table::read(&mut from, most, last.into())?),
            _ => {}
        }
    }
    let [Some(before), Some(back), Some(long)] = &kept.tables else {
        return Err(Wrong::Broken);
    };
    let mut bits = Back::new(from.0)?;
    let mut now = [before, back, long].map(|t| bits.take(t.accuracy));
    let end = out.len() + BLOCK;
    for i in 0..copies {
        let (b, o, l) = (before.at(now[0])?, back.at(now[1])?, long.at(now[2])?);
        let far = (1_usize << o.sign.min(31)) + bits.take(o.sign.min(31).into());
        let length = match COPIES.get(usize::from(l.sign).wrapping_sub(32)) {
            Some(&(least, more)) => least + bits.take(more),
            None => usize::from(l.sign) + 3,
        };
        let own = match LITERALS.get(usize::from(b.sign).wrapping_sub(16)) {
            Some(&(least, more)) => least + bits.take(more),
            None => usize::from(b.sign),
        };
        let far = distance(&mut kept.offsets, far, own == 0)?;
        if i + 1 < copies {
            now[0] = usize::from(b.base) + bits.take(b.bits.into());
            now[2] = usize::from(l.base) + bits.take(l.bits.into());
            now[1] = usize::from(o.base) + bits.take(o.bits.into());
        }
        sound(!bits.is_over)?;
        let own = literals.take(own)?;
        sound(length <= BLOCK && out.len() + own.len() + length <= end)?;
        has_room(out, own.len() + length, limit)?;
        out.extend_from_slice(own);
        copy(out, start, far, length)?;
    }
    sound(bits.is_done())?;
    has_room(out, literals.0.len(), limit)?;
    out.extend_from_slice(literals.0);
    Ok(())
}
/// How far back a copy is from. The smallest numbers mean the last few again,
/// moved by one where no literals go before it.
fn distance(last: &mut [usize; 3], written: usize, is_bare: bool) -> Found<usize> {
    let [a, b, c] = *last;
    let far = match written + usize::from(is_bare && written <= 3) {
        1 => return Ok(a),
        2 => {
            *last = [b, a, c];
            return Ok(b);
        }
        3 => c,
        4 if written == 3 => a - 1,
        _ => written - 3,
    };
    sound(far != 0)?;
    *last = [far, a, b];
    Ok(far)
}
/// Writes once more what stands `far` back. That may reach into what is being
/// written, which is how a run of the same is packed.
fn copy(out: &mut Vec<u8>, start: usize, far: usize, length: usize) -> Found<()> {
    let from = out.len().checked_sub(far).filter(|&from| from >= start);
    let from = from.ok_or(Wrong::Broken)?;
    let mut left = length;
    while left > 0 {
        let part = left.min(out.len() - from);
        out.extend_from_within(from..from + part);
        left -= part;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{expand, is_zstd, Wrong};
    /// Sixty lines, packed by the tool of those who made the format.
    const PROSE: &[u8] = &[
        0x28, 0xb5, 0x2f, 0xfd, 0x04, 0x68, 0x1d, 0x07, 0x00, 0x52, 0xcd, 0x21, 0x16, 0x90, 0x2d,
        0x74, 0x1c, 0xa5, 0x21, 0xf8, 0x4b, 0xdc, 0x5d, 0x51, 0xb6, 0x94, 0x5b, 0xa6, 0x94, 0x14,
        0x58, 0xbe, 0x4b, 0x81, 0x0b, 0xa7, 0x7c, 0x57, 0x63, 0xcd, 0x59, 0x76, 0xb2, 0x79, 0x8f,
        0x59, 0x53, 0x55, 0xcf, 0xf1, 0x48, 0xbb, 0xa1, 0x2a, 0xff, 0xc6, 0x3e, 0x6d, 0xcb, 0x22,
        0xfd, 0x0e, 0xcf, 0x6e, 0x74, 0x63, 0x97, 0xe9, 0x0f, 0x5d, 0xb6, 0xc8, 0x22, 0xff, 0xc7,
        0x7c, 0x64, 0x73, 0x8d, 0x61, 0x9d, 0xd7, 0xf7, 0xf2, 0xbc, 0xa9, 0xd6, 0x43, 0x3d, 0xd3,
        0x8c, 0x69, 0x55, 0xfd, 0x67, 0xd3, 0x7d, 0x69, 0x24, 0x12, 0x8f, 0xef, 0xdc, 0x7a, 0x53,
        0xae, 0xeb, 0x59, 0x9f, 0x35, 0x02, 0x04, 0x54, 0x0c, 0x88, 0xc1, 0xa3, 0x44, 0x1a, 0x90,
        0x89, 0xa4, 0x40, 0x0c, 0x85, 0x81, 0x01, 0x52, 0x68, 0x0c, 0x4a, 0x60, 0xe1, 0x70, 0x10,
        0x8a, 0x21, 0x21, 0x29, 0x07, 0x47, 0xa1, 0x62, 0x68, 0x28, 0x18, 0x01, 0x77, 0xa8, 0x11,
        0x30, 0xf6, 0xfe, 0x75, 0xa0, 0x5b, 0xda, 0x0d, 0x12, 0x68, 0x10, 0xc0, 0x11, 0x0b, 0xfe,
        0xff, 0xc7, 0x1f, 0x03, 0x15, 0x2a, 0xd5, 0x6f, 0xd1, 0x3b, 0xe5, 0xad, 0x6a, 0x14, 0xce,
        0x67, 0x6a, 0x5c, 0x19, 0xf2, 0xbc, 0xbc, 0xba, 0x62, 0x6b, 0x31, 0xf4, 0xdb, 0x7e, 0xd7,
        0x2f, 0xaf, 0x64, 0xf9, 0x12, 0xad, 0x5e, 0x5d, 0x6f, 0x99, 0x43, 0x60, 0x39, 0xa3, 0x12,
        0xa9, 0xa2, 0xcd, 0xf7, 0x35, 0xb6, 0xea, 0x50, 0xee, 0xe8, 0xf9, 0x8e, 0xbf, 0x8b, 0x1d,
        0x54, 0xf4, 0x27, 0x3e, 0xa7, 0x12, 0x50, 0x07, 0x60, 0x57, 0x01, 0xad, 0x08, 0xcd, 0xa8,
    ];

    fn prose() -> Vec<u8> {
        let line = |i| {
            format!(
                "line {i} of the book, and the reader turns page {}.\n",
                i * 7 % 53
            )
        };
        (0..60).map(line).collect::<String>().into_bytes()
    }

    #[test]
    fn a_body_comes_back_as_it_was_before_it_was_packed() {
        let hello = [
            0x28, 0xb5, 0x2f, 0xfd, 0x24, 0x0b, 0x59, 0x00, 0x00, 0x48, 0x65, 0x6c, 0x6c, 0x6f,
            0x20, 0x77, 0x6f, 0x72, 0x6c, 0x64, 0xd8, 0x76, 0xb3, 0x12,
        ];
        assert_eq!(expand(&hello, 11), Ok(b"Hello world".to_vec()));
        assert_eq!(expand(PROSE, 1 << 20), Ok(prose()));
        let same = &[
            0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x58, 0x55, 0x00, 0x00, 0x10, 0x61, 0x61, 0x01, 0x00,
            0x9b, 0x86, 0x39, 0xc0, 0x02,
        ];
        assert_eq!(expand(same, 1 << 20), Ok(vec![b'a'; 100_000]));
        assert_eq!(
            expand(&[&hello[..], PROSE].concat(), 1 << 20)
                .unwrap()
                .len(),
            11 + prose().len()
        );
        assert_eq!(expand(b"", 0), Ok(Vec::new()));
    }

    #[test]
    fn a_written_size_must_fit_just_its_own_frame() {
        // A final block of repeated bytes, at both ends of the two-byte
        // content size range. The block header gives the actual run length.
        let small = [0x28, 0xb5, 0x2f, 0xfd, 0x60, 0, 0, 3, 8, 0, b'a'];
        let large = [0x28, 0xb5, 0x2f, 0xfd, 0x60, 255, 255, 251, 7, 8, b'b'];
        assert_eq!(expand(&small, 256), Ok(vec![b'a'; 256]));
        assert_eq!(expand(&large, 65_791), Ok(vec![b'b'; 65_791]));
        let both = [small, large].concat();
        let total = 256 + 65_791;
        assert_eq!(
            expand(&both, total),
            Ok([vec![b'a'; 256], vec![b'b'; 65_791]].concat())
        );
        assert_eq!(expand(&both, total - 1), Err(Wrong::TooLarge));
        let mut longer = small;
        longer[5] = 1;
        assert_eq!(expand(&longer, 257), Err(Wrong::Broken));
        let mut shorter = large;
        shorter[5] = 254;
        assert_eq!(expand(&shorter, 65_791), Err(Wrong::Broken));
    }

    #[test]
    fn an_omitted_size_is_different_from_zero() {
        let empty = [0x28, 0xb5, 0x2f, 0xfd, 0x20, 0, 1, 0, 0];
        assert_eq!(expand(&empty, 0), Ok(Vec::new()));
        // Without the single-segment flag the next byte describes the
        // window instead, and the same one-byte block is allowed.
        let mut one = [0x28, 0xb5, 0x2f, 0xfd, 0x20, 0, 9, 0, 0, b'x'];
        assert_eq!(expand(&one, 1), Err(Wrong::Broken));
        one[4] = 0;
        assert_eq!(expand(&one, 1), Ok(vec![b'x']));
        assert_eq!(expand(&one, 0), Err(Wrong::TooLarge));
    }

    #[test]
    fn a_body_that_is_too_long_or_not_whole_is_refused() {
        assert_eq!(expand(PROSE, prose().len() - 1), Err(Wrong::TooLarge));
        for end in 1..PROSE.len() {
            assert_eq!(expand(&PROSE[..end], 1 << 20), Err(Wrong::Broken), "{end}");
        }
        assert!(is_zstd(" ZSTD") && !is_zstd("br"));
    }

    #[test]
    fn whatever_a_server_sends_comes_to_an_end() {
        for at in 4..PROSE.len() {
            for bit in 0..8 {
                let mut broken = PROSE.to_vec();
                broken[at] ^= 1 << bit;
                if let Ok(out) = expand(&broken, 1 << 16) {
                    assert!(out.len() <= 1 << 16);
                }
            }
        }
    }
}

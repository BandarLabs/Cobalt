//! Room for the values of objects. An object says in four bytes where its own
//! are, so one with a single name takes a single value's room, and none has
//! room for names it does not have.
//!
//! The room comes in blocks of a few sizes, cut from one table. A block that
//! is given back is the next one of its size to be handed out. Nobody but the
//! object it belongs to knows of a block, and it can be left for a larger one.

use crate::value::Value;

/// How many bits of a [`Block`] say which size it has.
const SIZE_BITS: u32 = 6;
/// The one of them that says that each place has two values in it, see
/// [`Blocks::halve`].
const THIN: u32 = 1 << 5;
/// The size of a block by its number. The first is no block at all.
const SMALL: [u16; 31] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 128, 160,
    192, 256, 384, 512, 768, 1024,
];
/// The number of those that are larger. How large is in the place before.
const LARGE: usize = SMALL.len();
/// The room by all the bits. A thin block has none for whoever asks this way,
/// so that nothing is added to it without further ado.
const SIZES: [u16; 64] = {
    let mut sizes = [0; 64];
    let mut n = 0;
    while n < SMALL.len() {
        sizes[n] = SMALL[n];
        n += 1;
    }
    sizes[LARGE] = u16::MAX;
    sizes
};
/// The number of the smallest size with room for so many, for the small ones.
const FITS: [u8; 65] = {
    let mut fits = [0; 65];
    let mut n = 0;
    while n < fits.len() {
        while (SMALL[fits[n] as usize] as usize) < n {
            fits[n] += 1;
        }
        n += 1;
    }
    fits
};
/// The end of a chain of free blocks.
const END: i32 = -1;

/// Where the values of an object are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Block(u32);
impl Block {
    pub const NONE: Block = Block(0);
    #[inline(always)]
    pub fn start(self) -> usize {
        (self.0 >> SIZE_BITS) as usize
    }
    #[inline(always)]
    fn size(self) -> usize {
        (self.0 & (THIN - 1)) as usize
    }
    #[inline(always)]
    pub fn is_thin(self) -> bool {
        self.0 & THIN != 0
    }
}

pub struct Blocks {
    pub values: Vec<Value>,
    /// The first free block of each size, which holds where the next one is.
    free: [i32; LARGE],
    /// The free ones among the large, and how large they are.
    large: Vec<(u32, u32)>,
}

impl Blocks {
    pub fn new() -> Blocks {
        Blocks {
            values: Vec::with_capacity(1024),
            free: [END; LARGE],
            large: Vec::new(),
        }
    }

    /// Writes value `i` of a block where there is room for sure.
    #[inline(always)]
    pub fn put_with_room(&mut self, b: Block, i: usize, v: Value) -> bool {
        let room = SIZES[(b.0 & ((1 << SIZE_BITS) - 1)) as usize];
        if i >= room as usize || room == u16::MAX {
            return false;
        }
        match self.values.get_mut(b.start() + i) {
            Some(place) => *place = v,
            None => return false,
        }
        true
    }

    /// For how many values a block has room, if each gets a place.
    #[inline(always)]
    pub fn room(&self, b: Block) -> usize {
        match SIZES[(b.0 & ((1 << SIZE_BITS) - 1)) as usize] {
            u16::MAX => self.large_room(b),
            n => n as usize,
        }
    }
    /// How many places it takes.
    #[inline(always)]
    pub fn places(&self, b: Block) -> usize {
        match SMALL.get(b.size()) {
            Some(&n) => n as usize,
            None => self.large_room(b),
        }
    }
    #[cold]
    fn large_room(&self, b: Block) -> usize {
        let before = b.start().checked_sub(1).and_then(|at| self.values.get(at));
        before.and_then(|v| v.as_int()).unwrap_or(0) as usize
    }

    /// Value `i` of any block.
    #[inline(always)]
    pub fn get(&self, b: Block, i: usize) -> Value {
        if b.is_thin() {
            return self.get_thin(b, i);
        }
        let v = self.values.get(b.start() + i);
        v.copied().unwrap_or(Value::UNDEFINED)
    }
    #[inline(always)]
    pub fn get_thin(&self, b: Block, i: usize) -> Value {
        let pair = self.values.get(b.start() + i / 2);
        pair.map_or(Value::UNDEFINED, |v| Value::from_half(v.half(i % 2 == 1)))
    }
    /// Writes to a thin block, if the value fits.
    pub fn put_thin(&mut self, b: Block, i: usize, v: Value) -> bool {
        let (Some(half), Some(pair)) = (v.halved(), self.values.get_mut(b.start() + i / 2)) else {
            return false;
        };
        *pair = if i % 2 == 1 {
            Value::pair(pair.half(false), half)
        } else {
            Value::pair(half, pair.half(true))
        };
        true
    }
    /// Puts the first `n` values two to a place, if all of them fit, and the
    /// rest of the block is free for others. What is read from it costs a
    /// little more then, so this is for pages that have more objects than
    /// there is memory for. It takes none itself.
    pub fn halve(&mut self, b: Block, n: usize) -> Option<Block> {
        let all = SMALL.get(b.size()).map_or(0, |&s| s as usize);
        let size = SMALL.partition_point(|&s| (s as usize) < n.div_ceil(2));
        let kept = SMALL.get(size).map_or(all, |&s| s as usize);
        let from = b.start();
        let values = self.values.get_mut(from..from + all)?;
        if n > all || kept >= all || !values[..n].iter().all(|v| v.halved().is_some()) {
            return None;
        }
        let none = Value::UNDEFINED.halved().unwrap_or(0);
        for i in 0..kept {
            let half = |i: usize| {
                let v = values.get(i).filter(|_| i < n);
                v.and_then(|v| v.halved()).unwrap_or(none)
            };
            values[i] = Value::pair(half(i * 2), half(i * 2 + 1));
        }
        self.give_part(from + kept, all - kept);
        Some(Block((from as u32) << SIZE_BITS | THIN | size as u32))
    }
    /// Takes back so many places as blocks of the sizes there are.
    fn give_part(&mut self, mut at: usize, mut n: usize) {
        while n > 0 {
            let size = SMALL.partition_point(|&s| s as usize <= n) - 1;
            self.give(Block((at as u32) << SIZE_BITS | size as u32));
            at += SMALL[size] as usize;
            n -= SMALL[size] as usize;
        }
    }
    /// A block with the same values, each of which has a place of its own,
    /// and room for `n`.
    pub fn widen(&mut self, b: Block, n: usize) -> Block {
        let count = self.places(b) * 2;
        let new = self.take(n.max(count));
        for i in 0..count {
            self.values[new.start() + i] = self.get_thin(b, i);
        }
        self.give(b);
        new
    }

    /// All the room of a block, used or not.
    #[inline(always)]
    pub fn all(&self, b: Block) -> &[Value] {
        self.values
            .get(b.start()..b.start() + self.places(b))
            .unwrap_or(&[])
    }

    /// A block with these values and room for `n` at least. What is in the
    /// rest of it is left from others: whoever reads a block knows how many
    /// values of its own it has.
    #[inline(always)]
    pub fn take_with(&mut self, n: usize, all: impl Iterator<Item = Value>) -> Block {
        let new = self.take(n);
        let at = new.start();
        let places = self.values.get_mut(at..at + n);
        for (place, v) in places.unwrap_or_default().iter_mut().zip(all) {
            *place = v;
        }
        new
    }
    /// The same without a value.
    #[inline(always)]
    pub fn take(&mut self, n: usize) -> Block {
        let size = match FITS.get(n) {
            Some(&size) => size as usize,
            None => return self.take_far(n),
        };
        if size == 0 {
            return Block::NONE;
        }
        let at = self.free[size];
        if at == END {
            return self.take_new(size);
        }
        if let Some(place) = self.values.get(at as usize) {
            self.free[size] = place.as_int().unwrap_or(END);
        }
        Block((at as u32) << SIZE_BITS | size as u32)
    }
    #[inline(never)]
    fn take_far(&mut self, n: usize) -> Block {
        let size = SMALL.partition_point(|&s| (s as usize) < n);
        if size == LARGE {
            return self.take_large(n);
        }
        let at = self.free[size];
        if at == END {
            return self.take_new(size);
        }
        self.free[size] = self.values[at as usize].as_int().unwrap_or(END);
        Block((at as u32) << SIZE_BITS | size as u32)
    }
    #[inline(never)]
    fn take_new(&mut self, size: usize) -> Block {
        let room = SMALL[size] as usize;
        Block((self.lengthen(room) as u32) << SIZE_BITS | size as u32)
    }
    /// More room at the end of the table, which is the largest piece of memory
    /// there is: once it is large it grows by a quarter.
    fn lengthen(&mut self, by: usize) -> usize {
        let at = self.values.len();
        if at + by > self.values.capacity() {
            let part = if at < 1 << 17 { 1 } else { 4 };
            self.values.reserve_exact((at / part).max(by));
        }
        self.values.resize(at + by, Value::UNDEFINED);
        // More than a gigabyte of values, which no limit allows.
        assert!(at + by < 1 << (32 - SIZE_BITS), "too many values");
        at
    }
    #[cold]
    fn take_large(&mut self, n: usize) -> Block {
        // The smallest that will do. What is left of it stays free.
        let fits = |&(_, &(_, room)): &(usize, &(u32, u32))| room as usize > n;
        let best = self.large.iter().enumerate().filter(fits);
        let at = match best.min_by_key(|(_, free)| free.1).map(|(i, _)| i) {
            Some(i) => {
                let (at, room) = self.large.swap_remove(i);
                let rest = room as usize - n - 1;
                if rest > 0 {
                    self.large.push((at + n as u32 + 1, rest as u32));
                }
                at as usize
            }
            None => self.lengthen(n + 1),
        };
        self.values[at] = Value::int(n as i32);
        Block((at as u32 + 1) << SIZE_BITS | LARGE as u32)
    }

    /// Takes a block back.
    #[inline]
    pub fn give(&mut self, b: Block) {
        let size = b.size();
        if size == 0 {
            return;
        }
        let Some(free) = self.free.get_mut(size) else {
            let room = self.large_room(b) as u32 + 1;
            return self.large.push((b.start() as u32 - 1, room));
        };
        if let Some(place) = self.values.get_mut(b.start()) {
            *place = Value::int(*free);
            *free = b.start() as i32;
        }
    }

    /// A larger block with the same values in it.
    pub fn grow(&mut self, b: Block, n: usize) -> Block {
        self.copy(b, b, n, self.room(b))
    }
    /// A block with room for `n` and the first `count` values of another one,
    /// in place of this.
    pub fn copy(&mut self, old: Block, from: Block, n: usize, count: usize) -> Block {
        let new = self.take(n);
        // One by one: mostly there are few.
        for i in 0..count.min(self.places(new)) {
            let v = self.get(from, i);
            if let Some(place) = self.values.get_mut(new.start() + i) {
                *place = v;
            }
        }
        self.give(old);
        new
    }

    /// Gives back the end of the table, behind the last block in use, when
    /// that is worth moving the rest.
    pub fn shorten(&mut self, last: Block) {
        let end = last.start() + self.places(last);
        if self.values.len() - end < (self.values.len() / 4).max(4096) {
            return;
        }
        for size in 1..LARGE {
            let (mut next, mut kept) = (self.free[size], END);
            while next != END {
                let at = next as usize;
                next = self.values[at].as_int().unwrap_or(END);
                if at < end {
                    self.values[at] = Value::int(kept);
                    kept = at as i32;
                }
            }
            self.free[size] = kept;
        }
        self.large.retain(|&(at, _)| (at as usize) < end);
        for free in &mut self.large {
            free.1 = free.1.min(end as u32 - free.0);
        }
        self.values.truncate(end);
        self.values.shrink_to(end + end / 4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_has_the_room_that_was_asked_for_and_little_more() {
        let mut b = Blocks::new();
        for n in 0..5000 {
            let place = b.take(n);
            let room = b.room(place);
            assert!(room >= n && room <= n + n / 2, "{n}: {room}");
            assert_eq!(b.all(place).len(), room);
        }
    }

    #[test]
    fn blocks_never_lie_on_each_other_and_keep_what_is_in_them() {
        let mut b = Blocks::new();
        let mut used: Vec<(Block, usize, i32)> = Vec::new();
        let mut random = 7_u32;
        let mut next = |n: usize| {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (random >> 8) as usize % n
        };
        for round in 0..20_000 {
            let small = next(10) > 0;
            let n = 1 + next(if small { 12 } else { 3000 });
            if used.len() > 200 || (round > 15_000 && used.len() > 3) {
                let (place, ..) = used.swap_remove(next(used.len()));
                b.give(place);
            } else if next(4) == 0 && !used.is_empty() {
                let i = next(used.len());
                let (place, len, mark) = used[i];
                let n = len + n;
                let place = b.grow(place, n);
                b.values[place.start()..][..n].fill(Value::int(mark));
                used[i] = (place, n, mark);
            } else {
                let place = b.take(n);
                b.values[place.start()..][..n].fill(Value::int(round));
                used.push((place, n, round));
            }
            if round % 500 == 0 {
                let last = used.iter().map(|u| u.0).max_by_key(|p| p.start());
                b.shorten(last.unwrap_or(Block::NONE));
            }
            for &(place, n, mark) in used.iter().skip(round as usize % 7).step_by(7) {
                assert!(b.all(place)[..n].iter().all(|v| v.as_int() == Some(mark)));
            }
        }
        assert!(b.values.len() < 400_000, "{}", b.values.len());
        let last = used.iter().map(|u| u.0).max_by_key(|p| p.start());
        b.shorten(last.unwrap_or(Block::NONE));
    }
    #[test]
    fn values_that_fit_in_half_a_place_come_back_as_they_were() {
        let mut b = Blocks::new();
        let mut values = vec![
            Value::UNDEFINED,
            Value::NULL,
            Value::TRUE,
            Value::FALSE,
            Value::EMPTY,
            Value::ZERO,
            Value::int(-1),
            Value::int((1 << 28) - 1),
            Value::int(-(1 << 28)),
            Value::object(crate::value::Obj(77)),
            Value::string(crate::value::Str((1 << 29) - 1)),
            Value::env(crate::value::Env(5)),
        ];
        let block = b.take(values.len());
        b.values[block.start()..][..values.len()].copy_from_slice(&values);
        let long = b.values.len();
        let thin = b.halve(block, values.len()).expect("all of them fit");
        // The other half is free, and nothing new was taken for this.
        assert!(b.take(6).start() == block.start() + 6 && b.values.len() == long);
        assert!(thin.is_thin() && b.places(thin) == 6 && b.room(thin) == 0);
        assert!(b.put_thin(thin, 3, Value::int(9)) && !b.put_thin(thin, 4, Value::int(1 << 28)));
        values[3] = Value::int(9);
        for (i, v) in values.iter().enumerate() {
            assert_eq!(b.get(thin, i), *v);
        }
        let wide = b.widen(thin, 13);
        assert_eq!(b.all(wide)[..values.len()], values);
        assert!(b.room(wide) >= 13);
        for v in [
            Value::double(1.5),
            Value::int(1 << 28),
            Value::int(i32::MIN),
        ] {
            b.values[wide.start() + 1] = v;
            assert!(b.halve(wide, 12).is_none());
        }
    }
}

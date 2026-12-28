//! Photos, read no finer than they are shown.
//!
//! A camera's picture has ten times the pixels of the panel. Each of its
//! squares of eight by eight is stored as waves, so that leaving out the short
//! ones gives the same square with four, two or one pixels to a side. What is
//! left out is never kept, and no more than one row of squares is there at
//! once, except where a file sends its waves one after the other for the whole
//! picture. On a grey panel nothing is kept of the colors, as the brightness
//! is stored by itself.

use super::shrink::Shrink;
use super::{Order, PIXELS};

/// In which order the waves of a square are stored, by row and column.
const ZIGZAG: [u8; 64] = zigzag();
const fn zigzag() -> [u8; 64] {
    let mut out = [0; 64];
    let (mut x, mut y, mut i) = (0, 0, 0);
    while i < 64 {
        out[i] = y * 8 + x;
        // Up along one diagonal and down along the next.
        if (x + y) % 2 == 0 {
            if x == 7 {
                y += 1;
            } else if y == 0 {
                x += 1;
            } else {
                x += 1;
                y -= 1;
            }
        } else if y == 7 {
            x += 1;
        } else if x == 0 {
            y += 1;
        } else {
            x -= 1;
            y += 1;
        }
        i += 1;
    }
    out
}

/// A file has no more parts that go over the whole picture than this.
const SCANS: usize = 100;

fn be16(b: &[u8], i: usize) -> Option<usize> {
    Some((usize::from(*b.get(i)?) << 8) | usize::from(*b.get(i + 1)?))
}

/// How many bits a value has is told by the first bits of its code. The codes
/// of up to nine bits are looked up at once.
struct Codes {
    /// The length and the value, by the next nine bits.
    quick: Vec<(u8, u8)>,
    /// For each length the first code that is longer, and what to add to a
    /// code to find its value.
    ends: [i32; 18],
    adds: [i32; 17],
    values: Vec<u8>,
}
impl Codes {
    fn new(counts: &[u8], values: &[u8]) -> Option<Codes> {
        let mut c = Codes {
            quick: vec![(0, 0); 512],
            ends: [-1; 18],
            adds: [0; 17],
            values: values.to_vec(),
        };
        let (mut code, mut at) = (0i32, 0i32);
        for (length, &n) in (1..).zip(counts) {
            let n = i32::from(n);
            c.adds[length] = at - code;
            if code + n > 1 << length {
                return None;
            }
            for k in 0..n {
                if length <= 9 {
                    let value = values[(at + k) as usize];
                    let from = ((code + k) as usize) << (9 - length);
                    c.quick[from..from + (1 << (9 - length))].fill((length as u8, value));
                }
            }
            code += n;
            at += n;
            c.ends[length] = code;
            code <<= 1;
        }
        Some(c)
    }
}

/// The bits of one scan. After the end there are zeros.
struct Bits<'a> {
    file: &'a [u8],
    at: usize,
    have: u64,
    count: u32,
    /// So many bits were made up.
    beyond: u32,
}
impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 56 {
            let b = match self.file.get(self.at) {
                // Such a byte is followed by a zero, or it is a marker.
                Some(0xFF) => match self.file.get(self.at + 1) {
                    Some(0) => {
                        self.at += 2;
                        0xFF
                    }
                    _ => self.nothing(),
                },
                Some(b) => {
                    self.at += 1;
                    *b
                }
                None => self.nothing(),
            };
            self.have |= u64::from(b) << (56 - self.count);
            self.count += 8;
        }
    }
    fn nothing(&mut self) -> u8 {
        self.beyond = self.beyond.saturating_add(8);
        0
    }
    /// Whether what was read last was not in the file, and nothing more can
    /// come after a new beginning.
    fn is_at_end(&self, restart: usize) -> bool {
        self.beyond > self.count && (restart == 0 || self.at + 2 >= self.file.len())
    }
    fn skip(&mut self, n: u32) {
        self.have <<= n;
        self.count -= n;
    }
    /// Up to sixteen bits as a number.
    fn number(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        if self.count < n {
            self.fill();
        }
        let v = (self.have >> (64 - n)) as i32;
        self.skip(n);
        v
    }
    /// The same with a sign: the lower half stands for what is below zero.
    fn signed(&mut self, n: u32) -> i32 {
        let v = self.number(n);
        if n > 0 && v < 1 << (n - 1) {
            v - (1 << n) + 1
        } else {
            v
        }
    }
    fn value(&mut self, codes: &Codes) -> u8 {
        if self.count < 16 {
            self.fill();
        }
        let (length, value) = codes.quick[(self.have >> 55) as usize];
        if length > 0 {
            self.skip(u32::from(length));
            return value;
        }
        for length in 10..=16u32 {
            let code = (self.have >> (64 - length)) as i32;
            if code < codes.ends[length as usize] {
                self.skip(length);
                let i = code + codes.adds[length as usize];
                return codes.values.get(i as usize).copied().unwrap_or(0);
            }
        }
        self.skip(16);
        0
    }
    /// Goes on after the next marker for a new beginning, if there is one.
    fn restart(&mut self) {
        (self.have, self.count, self.beyond) = (0, 0, 0);
        let mut at = self.at;
        while let (Some(a), Some(b)) = (self.file.get(at), self.file.get(at + 1)) {
            match (a, b) {
                (0xFF, 0xD0..=0xD7) => {
                    self.at = at + 2;
                    return;
                }
                (0xFF, 0 | 0xFF) | (0..=0xFE, _) => at += 1,
                _ => return,
            }
        }
    }
}

/// The brightness, or one of the two colors.
#[derive(Clone, Default)]
struct Plane {
    id: u8,
    /// Squares of it to one unit, across and down.
    each: [usize; 2],
    table: usize,
    /// Squares that have a part in the picture, and those that are stored.
    seen: [usize; 2],
    all: [usize; 2],
    /// Pixels to the side of a square that are made of it. None for one that
    /// nobody looks at.
    side: usize,
    /// The waves of the whole picture, `side` by `side` to a square, and which
    /// of all of them are more than nothing so far.
    waves: Vec<i16>,
    some: Vec<u64>,
    last: i32,
    /// The pixels of one row of units.
    strip: Vec<u8>,
}
impl Plane {
    fn wide(&self) -> usize {
        self.all[0] * self.side
    }
}

struct Photo<'a> {
    file: &'a [u8],
    size: [usize; 2],
    planes: Vec<Plane>,
    /// The most squares of any plane to a unit.
    most: [usize; 2],
    is_gradual: bool,
    tables: [[f32; 64]; 4],
    /// For the first wave and for the others.
    codes: [[Option<Codes>; 4]; 2],
    restart: usize,
    /// How the colors are stored, if the file says so in this way.
    adobe: Option<u8>,
    greys: bool,
    /// What it may take beside the picture that is made of it.
    room: usize,
    /// Whether the planes are a brightness and two colors.
    is_mixed: bool,
    /// Pixels to eight of the picture.
    side: usize,
}

/// A scan tells some waves of some planes.
struct Scan {
    planes: Vec<(usize, usize, usize)>,
    first: usize,
    last: usize,
    high: u32,
    low: u32,
}

/// The picture at `order`'s size, as it is stored.
pub fn read(file: &[u8], order: Order) -> Option<Shrink> {
    let mut p = Photo::new(file, order);
    let mut out = None;
    let mut at = 2;
    let mut scans = 0;
    while let Some(&mark) = file.get(at + 1) {
        if file[at] != 0xFF {
            at += 1;
            continue;
        }
        if matches!(mark, 0xFF) {
            at += 1;
            continue;
        }
        if matches!(mark, 0 | 1 | 0xD0..=0xD8) {
            at += 2;
            continue;
        }
        if mark == 0xD9 {
            break;
        }
        let Some(length) = be16(file, at + 2).filter(|n| *n >= 2) else {
            break;
        };
        let Some(body) = file.get(at + 4..at + 2 + length) else {
            break;
        };
        at += 2 + length;
        match mark {
            0xC0..=0xC2 if out.is_none() => {
                p.begin(body)?;
                p.is_gradual = mark == 0xC2;
                p.plan(order.need)?;
                let size = p.size.map(|n| (n * p.side).div_ceil(8));
                out = Some(Shrink::new(size, order)?);
            }
            // Ways to store it that no page has.
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
            0xC4 => p.take_codes(body)?,
            0xDB => p.take_tables(body)?,
            0xDD => p.restart = be16(body, 0)?,
            0xEE if body.starts_with(b"Adobe") => p.adobe = body.get(11).copied(),
            0xDA => {
                let Some(scan) = p.scan(body) else {
                    break;
                };
                let whole = scan.planes.len() == p.planes.len();
                if !p.is_gradual && whole && scans == 0 {
                    let mut bits = p.bits(at);
                    let mut out = out?;
                    p.straight(&scan, &mut bits, &mut out);
                    return Some(out);
                }
                out.as_ref()?;
                p.make_room()?;
                at = p.gather(&scan, at);
                scans += 1;
                // Each goes over the whole picture, and a real file has ten.
                if scans == SCANS {
                    break;
                }
            }
            _ => {}
        }
    }
    let mut out = out.filter(|_| scans > 0)?;
    p.paint_all(&mut out);
    Some(out)
}

/// What a gradual photo with this head is going to take.
#[cfg(all(test, feature = "compare"))]
pub fn took(head: &[u8], need: [usize; 2], greys: bool, room: usize) -> Option<usize> {
    let order = Order {
        need,
        greys,
        paper: true,
        room,
        avif: 0,
    };
    let mut p = Photo::new(&[], order);
    p.begin(head)?;
    p.is_gradual = true;
    p.plan(need)?;
    let side = p.side;
    Some(p.with_side(side))
}

impl<'a> Photo<'a> {
    fn new(file: &'a [u8], order: Order) -> Photo<'a> {
        Photo {
            file,
            size: [0; 2],
            planes: Vec::new(),
            most: [1; 2],
            is_gradual: false,
            tables: [[1.0; 64]; 4],
            codes: Default::default(),
            restart: 0,
            adobe: None,
            greys: order.is_bright(),
            room: order.room,
            is_mixed: false,
            side: 8,
        }
    }
    fn begin(&mut self, body: &[u8]) -> Option<()> {
        if *body.first()? != 8 {
            return None;
        }
        self.size = [be16(body, 3)?, be16(body, 1)?];
        if self.size.contains(&0) || self.size[0] * self.size[1] > PIXELS {
            return None;
        }
        let count = usize::from(*body.get(5)?);
        if !matches!(count, 1 | 3 | 4) {
            return None;
        }
        for k in 0..count {
            let own = body.get(6 + k * 3..9 + k * 3)?;
            let each = [own[1] >> 4, own[1] & 15].map(usize::from);
            if each.iter().any(|n| !(1..=4).contains(n)) || own[2] > 3 {
                return None;
            }
            self.planes.push(Plane {
                id: own[0],
                each,
                table: usize::from(own[2]),
                ..Plane::default()
            });
        }
        if count == 1 {
            // One plane has nothing to be put together with.
            self.planes[0].each = [1; 2];
        }
        for i in 0..2 {
            let most = self.planes.iter().map(|p| p.each[i]).max()?;
            self.most[i] = most;
            let units = self.size[i].div_ceil(8 * most);
            for p in &mut self.planes {
                p.seen[i] = (self.size[i] * p.each[i]).div_ceil(8 * most);
                p.all[i] = units * p.each[i];
            }
        }
        Some(())
    }
    /// How fine it is read: no coarser than it is needed, if there is room.
    fn plan(&mut self, need: [usize; 2]) -> Option<()> {
        // Red, green and blue as they are, or four colors for paper, have no
        // brightness of their own.
        self.is_mixed = match self.planes.len() {
            3 => !self.is_plain(),
            4 => self.adobe == Some(2),
            _ => false,
        };
        for side in [1, 2, 4, 8] {
            let is_enough = (0..2).all(|i| (self.size[i] * side).div_ceil(8) >= need[i]);
            let more = self.with_side(side);
            if side > 1 && more > self.room {
                // The last one was not enough, but it is what there is.
                self.with_side(side / 2);
                return Some(());
            }
            if side == 1 && more > self.room {
                return None;
            }
            if is_enough {
                break;
            }
        }
        Some(())
    }
    /// Reads it with so many pixels to a square, and says how much that takes.
    fn with_side(&mut self, side: usize) -> usize {
        self.side = side;
        let alone = self.greys && self.is_mixed && self.planes.len() == 3;
        let mut bytes = 0;
        for (i, p) in self.planes.iter_mut().enumerate() {
            // A color that has half as many squares is read twice as fine.
            p.side = side;
            while p.side < 8 && (0..2).all(|k| p.each[k] * p.side * 2 <= self.most[k] * side) {
                p.side *= 2;
            }
            if i > 0 && alone {
                p.side = 0;
            }
            let squares = p.all[0] * p.all[1];
            bytes += p.wide() * p.each[1] * p.side;
            if self.is_gradual && p.side > 0 {
                bytes += squares * (p.side * p.side * 2 + 8);
            }
        }
        bytes
    }
    /// Whether the three planes are red, green and blue.
    fn is_plain(&self) -> bool {
        match self.adobe {
            Some(how) => how == 0,
            None => self.planes.iter().map(|p| p.id).eq(*b"RGB"),
        }
    }
    fn take_codes(&mut self, mut body: &[u8]) -> Option<()> {
        while let Some((&kind, rest)) = body.split_first() {
            let counts = rest.get(..16)?;
            let n = counts.iter().map(|n| usize::from(*n)).sum::<usize>();
            let values = rest.get(16..16 + n)?;
            let of = self.codes.get_mut(usize::from(kind >> 4))?;
            *of.get_mut(usize::from(kind & 15))? = Some(Codes::new(counts, values)?);
            body = &rest[16 + n..];
        }
        Some(())
    }
    fn take_tables(&mut self, mut body: &[u8]) -> Option<()> {
        while let Some((&kind, rest)) = body.split_first() {
            let wide = usize::from(kind >> 4) + 1;
            let own = rest.get(..64 * wide)?;
            let table = self.tables.get_mut(usize::from(kind & 15))?;
            for (i, v) in own.chunks_exact(wide).enumerate() {
                let v = v.iter().fold(0u32, |a, b| (a << 8) | u32::from(*b));
                table[usize::from(ZIGZAG[i])] = v as f32;
            }
            body = &rest[64 * wide..];
        }
        Some(())
    }
    fn scan(&self, body: &[u8]) -> Option<Scan> {
        let n = usize::from(*body.first()?);
        let mut planes = Vec::new();
        for k in 0..n {
            let (id, own) = (*body.get(1 + k * 2)?, *body.get(2 + k * 2)?);
            let i = self.planes.iter().position(|p| p.id == id)?;
            let (dc, ac) = (usize::from(own >> 4), usize::from(own & 15));
            if dc > 3 || ac > 3 || planes.iter().any(|p: &(usize, _, _)| p.0 == i) {
                return None;
            }
            planes.push((i, dc, ac));
        }
        let end = body.get(1 + n * 2..4 + n * 2)?;
        let mut s = Scan {
            planes,
            first: usize::from(end[0]),
            last: usize::from(end[1]),
            high: u32::from(end[2] >> 4),
            low: u32::from(end[2] & 15),
        };
        if !self.is_gradual {
            (s.first, s.last, s.high, s.low) = (0, 63, 0, 0);
        }
        let good = s.first <= s.last && s.last < 64 && s.low < 14 && s.high < 15;
        // The first wave comes by itself in a gradual one.
        let apart = !self.is_gradual || (s.first == 0) == (s.last == 0);
        let alone = s.first == 0 || s.planes.len() == 1;
        (good && apart && alone && !s.planes.is_empty()).then_some(s)
    }
    fn bits(&self, at: usize) -> Bits<'a> {
        Bits {
            file: self.file,
            at,
            have: 0,
            count: 0,
            beyond: 0,
        }
    }
    /// One square after the other, painted as soon as a row of them is there.
    fn straight(&mut self, scan: &Scan, bits: &mut Bits, out: &mut Shrink) {
        self.make_strips();
        let units = self.size[0].div_ceil(8 * self.most[0]);
        let rows = self.size[1].div_ceil(8 * self.most[1]);
        let mut left = self.restart;
        for row in 0..rows {
            for unit in 0..units {
                if self.restart > 0 {
                    if left == 0 {
                        bits.restart();
                        self.planes.iter_mut().for_each(|p| p.last = 0);
                        left = self.restart;
                    }
                    left -= 1;
                }
                for &(i, dc, ac) in &scan.planes {
                    let p = &mut self.planes[i];
                    let (Some(dc), Some(ac)) = (&self.codes[0][dc], &self.codes[1][ac]) else {
                        return;
                    };
                    for k in 0..p.each[0] * p.each[1] {
                        let mut waves = [0f32; 64];
                        let table = &self.tables[p.table];
                        let some = square(bits, dc, ac, &mut p.last, p.side, table, &mut waves);
                        if p.side == 0 {
                            continue;
                        }
                        let (x, y) = (unit * p.each[0] + k % p.each[0], k / p.each[0]);
                        let wide = p.wide();
                        let at = y * p.side * wide + x * p.side;
                        paint(&waves, some, p.side, &mut p.strip[at..], wide);
                    }
                }
            }
            self.put_out(row, out);
            // The rest of a file that was cut off stays empty, as nobody waits
            // for a thousand rows of nothing.
            if bits.is_at_end(self.restart) {
                return;
            }
        }
    }
    fn make_strips(&mut self) {
        for p in &mut self.planes {
            p.strip = vec![128; p.wide() * p.side * p.each[1]];
        }
    }
    /// Room for the waves of the whole picture.
    fn make_room(&mut self) -> Option<()> {
        if !self.is_gradual {
            // Planes that come one after the other in a file that is not
            // gradual were not expected when it was looked at.
            let was = self.side;
            self.is_gradual = true;
            if self.with_side(was) > self.room {
                return None;
            }
            self.is_gradual = false;
        }
        for p in &mut self.planes {
            let squares = p.all[0] * p.all[1];
            if p.side > 0 && p.some.is_empty() {
                p.waves = vec![0; squares * p.side * p.side];
                p.some = vec![0; squares];
            }
        }
        Some(())
    }
    /// Reads what a scan adds to the waves, and says where the next marker is.
    fn gather(&mut self, scan: &Scan, at: usize) -> usize {
        let mut bits = self.bits(at);
        self.planes.iter_mut().for_each(|p| p.last = 0);
        let hidden = |p: &Plane| p.side == 0;
        if scan.planes.iter().all(|s| hidden(&self.planes[s.0])) {
            return next_marker(self.file, at);
        }
        let alone = scan.planes.len() == 1;
        let first = &self.planes[scan.planes[0].0];
        let units = match alone {
            true => first.seen,
            false => std::array::from_fn(|i| self.size[i].div_ceil(8 * self.most[i])),
        };
        let mut left = self.restart;
        let mut run = 0u32;
        'all: for y in 0..units[1] {
            for x in 0..units[0] {
                if self.restart > 0 {
                    if left == 0 {
                        bits.restart();
                        self.planes.iter_mut().for_each(|p| p.last = 0);
                        run = 0;
                        left = self.restart;
                    }
                    left -= 1;
                }
                for &(i, dc, ac) in &scan.planes {
                    let p = &mut self.planes[i];
                    let each = if alone { [1; 2] } else { p.each };
                    for k in 0..each[0] * each[1] {
                        let at = [x * each[0] + k % each[0], y * each[1] + k / each[0]];
                        let n = at[1] * p.all[0] + at[0];
                        let codes = [&self.codes[0][dc], &self.codes[1][ac]];
                        if square_part(&mut bits, scan, codes, p, n, &mut run).is_none() {
                            break 'all;
                        }
                    }
                }
            }
            if bits.is_at_end(self.restart) {
                break;
            }
        }
        next_marker(
            self.file,
            bits.at.saturating_sub(bits.count as usize / 8).max(at),
        )
    }
    fn paint_all(&mut self, out: &mut Shrink) {
        self.make_strips();
        for row in 0..self.size[1].div_ceil(8 * self.most[1]) {
            for p in &mut self.planes {
                let (side, wide) = (p.side, p.wide());
                if side == 0 {
                    continue;
                }
                let table = &self.tables[p.table];
                for y in 0..p.each[1] {
                    for x in 0..p.all[0] {
                        let n = (row * p.each[1] + y) * p.all[0] + x;
                        let own = &p.waves[n * side * side..][..side * side];
                        let mut waves = [0f32; 64];
                        let mut some = 0u64;
                        for (i, v) in own.iter().enumerate().filter(|v| *v.1 != 0) {
                            let at = i / side * 8 + i % side;
                            waves[at] = f32::from(*v) * table[at];
                            some |= 1 << at;
                        }
                        let at = y * side * wide + x * side;
                        paint(&waves, some, side, &mut p.strip[at..], wide);
                    }
                }
            }
            self.put_out(row, out);
        }
    }
    /// Hands the pixels of one row of units on.
    fn put_out(&self, row: usize, out: &mut Shrink) {
        let size = self.size.map(|n| (n * self.side).div_ceil(8));
        let high = self.most[1] * self.side;
        let four = self.planes.len() == 4;
        // Who makes colors for paper in this way stores how much is left white.
        let turned = self.adobe.is_some();
        let mut line = vec![0u8; size[0] * 3];
        let mut own: [Vec<u8>; 4] = Default::default();
        for y in 0..high.min(size[1].saturating_sub(row * high)) {
            if self.planes.len() == 1 || self.greys && self.is_mixed && !four {
                self.stretch(&self.planes[0], y, size[0], &mut own[0]);
                out.row::<1>(&own[0]);
                continue;
            }
            for (p, own) in self.planes.iter().zip(&mut own) {
                self.stretch(p, y, size[0], own);
            }
            let [a, b, c, k] = &own;
            for (x, to) in line.chunks_exact_mut(3).enumerate() {
                let rgb = match self.is_mixed {
                    true => color(a[x], b[x], c[x]),
                    false => [a[x], b[x], c[x]],
                };
                let rgb = match four {
                    false => rgb,
                    true => {
                        // Of white paper, what each ink leaves.
                        let free = |v: u8| u32::from(if turned { v } else { 255 - v });
                        let k = free(k[x]);
                        let ink = |v: u8| ((free(v) * k + 127) / 255) as u8;
                        match self.is_mixed {
                            true => rgb.map(|v| ink(255 - v)),
                            false => rgb.map(ink),
                        }
                    }
                };
                to.copy_from_slice(&rgb);
            }
            out.row::<3>(&line);
        }
    }
    /// A row of one plane, as wide as the picture.
    fn stretch(&self, p: &Plane, y: usize, wide: usize, to: &mut Vec<u8>) {
        to.clear();
        let own = p.each[1] * p.side;
        let row = &p.strip[y * own / (self.most[1] * self.side) * p.wide()..][..p.wide()];
        let (have, all) = (p.each[0] * p.side, self.most[0] * self.side);
        if have == all {
            return to.extend_from_slice(&row[..wide]);
        }
        if have * 2 == all {
            // Each stands in the middle between two, and gives a quarter to
            // the one beside it.
            let last = (wide.div_ceil(2) - 1).min(row.len() - 1);
            to.extend((0..wide).map(|x| {
                let i = (x / 2).min(last);
                let beside = match x % 2 {
                    0 => i.saturating_sub(1),
                    _ => (i + 1).min(last),
                };
                ((u32::from(row[i]) * 3 + u32::from(row[beside]) + 2) / 4) as u8
            }));
            return;
        }
        to.extend((0..wide).map(|x| row[(x * have / all).min(row.len() - 1)]));
    }
}

/// Red, green and blue from a brightness and how far two colors are off it.
fn color(y: u8, b: u8, r: u8) -> [u8; 3] {
    let y = i32::from(y) * 65536 + 32768;
    let (b, r) = (i32::from(b) - 128, i32::from(r) - 128);
    [y + 91881 * r, y - 22554 * b - 46802 * r, y + 116_130 * b]
        .map(|v| (v >> 16).clamp(0, 255) as u8)
}

fn next_marker(file: &[u8], mut at: usize) -> usize {
    while let (Some(a), Some(b)) = (file.get(at), file.get(at + 1)) {
        if *a == 0xFF && !matches!(b, 0 | 0xFF | 0xD0..=0xD7) {
            return at;
        }
        at += 1;
    }
    file.len()
}

/// One whole square. Says which waves there are.
fn square(
    bits: &mut Bits,
    dc: &Codes,
    ac: &Codes,
    last: &mut i32,
    side: usize,
    table: &[f32; 64],
    waves: &mut [f32; 64],
) -> u64 {
    let n = u32::from(bits.value(dc)).min(15);
    *last = last.wrapping_add(bits.signed(n));
    waves[0] = *last as f32 * table[0];
    let mut some = 1;
    let mut i = 1;
    while i < 64 {
        let v = bits.value(ac);
        let (zeros, n) = (usize::from(v >> 4), u32::from(v & 15));
        if n == 0 {
            if zeros < 15 {
                break;
            }
            i += 16;
            continue;
        }
        i += zeros;
        let v = bits.signed(n);
        if i > 63 {
            break;
        }
        let at = usize::from(ZIGZAG[i]);
        if at % 8 < side && at / 8 < side {
            waves[at] = v as f32 * table[at];
            some |= 1 << at;
        }
        i += 1;
    }
    some
}

/// What a scan of a gradual picture adds to one square.
fn square_part(
    bits: &mut Bits,
    scan: &Scan,
    codes: [&Option<Codes>; 2],
    p: &mut Plane,
    n: usize,
    run: &mut u32,
) -> Option<()> {
    let side = p.side;
    let low = scan.low;
    if scan.first == 0 {
        let add = match scan.high {
            0 => {
                let n = u32::from(bits.value(codes[0].as_ref()?)).min(15);
                p.last = p.last.wrapping_add(bits.signed(n));
                p.last.wrapping_shl(low)
            }
            // One more bit of what is known.
            _ => bits.number(1) << low,
        };
        if side > 0 {
            let w = &mut p.waves[n * side * side];
            *w = match scan.high {
                0 => add as i16,
                _ => *w | add as i16,
            };
        }
        if scan.last == 0 {
            return Some(());
        }
    }
    let ac = codes[1].as_ref()?;
    let waves = &mut p.waves[n * side * side..][..side * side];
    let mut unseen = 0;
    let some = p.some.get_mut(n).unwrap_or(&mut unseen);
    let place = |i: usize| {
        let at = usize::from(ZIGZAG[i]);
        (at % 8 < side && at / 8 < side).then_some(at / 8 * side + at % 8)
    };
    let mut i = scan.first.max(1);
    if scan.high == 0 {
        if *run > 0 {
            *run -= 1;
            return Some(());
        }
        while i <= scan.last {
            let v = bits.value(ac);
            let (zeros, n) = (u32::from(v >> 4), u32::from(v & 15));
            if n == 0 {
                if zeros == 15 {
                    i += 16;
                    continue;
                }
                // So many squares have no more of these.
                *run = (1 << zeros) - 1 + bits.number(zeros) as u32;
                break;
            }
            i += zeros as usize;
            let v = bits.signed(n) << low;
            if i > 63 {
                break;
            }
            *some |= 1 << i;
            if let Some(at) = place(i) {
                waves[at] = v as i16;
            }
            i += 1;
        }
        return Some(());
    }
    // One more bit for each that is more than nothing, and new ones between.
    let mut more = |i: usize, bits: &mut Bits| {
        if bits.number(1) == 1 {
            if let Some(at) = place(i) {
                let w = &mut waves[at];
                *w = w.wrapping_add(w.signum() << low);
            }
        }
    };
    let mut new = Vec::new();
    if *run == 0 {
        while i <= scan.last {
            let v = bits.value(ac);
            let (mut zeros, n) = (u32::from(v >> 4), v & 15);
            let mut own = 0;
            if n == 0 {
                if zeros < 15 {
                    *run = (1 << zeros) + bits.number(zeros) as u32;
                    break;
                }
            } else {
                own = if bits.number(1) == 1 { 1 } else { -1 };
            }
            while i <= scan.last {
                if (*some >> i) & 1 == 1 {
                    more(i, bits);
                } else if zeros == 0 {
                    if own != 0 {
                        new.push((i, own));
                    }
                    i += 1;
                    break;
                } else {
                    zeros -= 1;
                }
                i += 1;
            }
        }
    }
    if *run > 0 {
        *run -= 1;
        while i <= scan.last {
            if (*some >> i) & 1 == 1 {
                more(i, bits);
            }
            i += 1;
        }
    }
    for (i, own) in new {
        *some |= 1 << i;
        if let Some(at) = place(i) {
            waves[at] = own << low;
        }
    }
    Some(())
}

/// How much of each wave is in each pixel, for squares of one, two, four and
/// eight to a side. With fewer than eight a pixel has the middle of all that
/// it stands for.
const fn parts(side: usize) -> [[f32; 8]; 8] {
    // The cosine of so many parts of sixteen of a half turn.
    const COS: [f64; 9] = [
        1.0,
        0.980_785_280_403_230_4,
        0.923_879_532_511_286_7,
        0.831_469_612_302_545_2,
        std::f64::consts::FRAC_1_SQRT_2,
        0.555_570_233_019_602_2,
        0.382_683_432_365_089_8,
        0.195_090_322_016_128_28,
        0.0,
    ];
    let mut out = [[0.0; 8]; 8];
    let step = 8 / side;
    let mut u = 0;
    while u < side {
        let mut x = 0;
        while x < 8 {
            let k = (2 * x + 1) * u % 32;
            let k = if k > 16 { 32 - k } else { k };
            let c = if k > 8 { -COS[16 - k] } else { COS[k] };
            let c = if u == 0 {
                0.353_553_390_593_273_8
            } else {
                c / 2.0
            };
            out[x / step][u] += (c / step as f64) as f32;
            x += 1;
        }
        u += 1;
    }
    out
}
const PARTS: [[[f32; 8]; 8]; 4] = [parts(1), parts(2), parts(4), parts(8)];

/// Adds the waves of a square up.
fn paint(waves: &[f32; 64], some: u64, side: usize, to: &mut [u8], wide: usize) {
    let level = |v: f32| (v + 128.5) as u8;
    if some & !1 == 0 {
        let v = level(waves[0] / 8.0);
        for y in 0..side {
            to[y * wide..][..side].fill(v);
        }
        return;
    }
    let parts = &PARTS[side.trailing_zeros() as usize];
    // Along each row of waves first, where most have nothing.
    let mut rows = [[0f32; 8]; 8];
    for (v, row) in rows.iter_mut().enumerate().take(side) {
        if (some >> (v * 8)) & 0xFF == 0 {
            continue;
        }
        let own = &waves[v * 8..v * 8 + 8];
        for (u, w) in own.iter().enumerate().take(side) {
            if (some >> (v * 8 + u)) & 1 == 1 {
                for (r, p) in row.iter_mut().zip(parts) {
                    *r += w * p[u];
                }
            }
        }
    }
    let used = 64 - some.leading_zeros() as usize;
    let used = used.div_ceil(8);
    for (y, part) in parts.iter().enumerate().take(side) {
        let mut sums = [0f32; 8];
        for (row, p) in rows.iter().zip(part).take(used) {
            for (s, r) in sums.iter_mut().zip(row) {
                *s += r * p;
            }
        }
        for (t, s) in to[y * wide..][..side].iter_mut().zip(sums) {
            *t = level(s);
        }
    }
}

//! Turns the font files of the web into plain ones: WOFF and WOFF2, whose
//! tables are packed, and in the second also written in another way.

use super::brotli;

/// Tables that nothing here looks at: programs for coarse screens, pictures
/// in color and signatures. They would only take memory.
const UNUSED: [&[u8; 4]; 12] = [
    b"fpgm", b"prep", b"cvt ", b"hdmx", b"VDMX", b"LTSH", b"DSIG", b"CBDT", b"CBLC", b"sbix",
    b"EBDT", b"SVG ",
];

/// The bytes of a plain font file, if this is a font of any kind that is
/// known. It may be no longer than `most` bytes.
pub fn open(bytes: &[u8], most: usize) -> Option<Vec<u8>> {
    match bytes.get(..4)? {
        b"wOFF" => woff(bytes, most),
        b"wOF2" => woff2(bytes, most),
        [0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf" => (bytes.len() <= most).then(|| bytes.to_vec()),
        _ => None,
    }
}

/// Reads numbers one after the other. Everything is `None` past the end.
#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    #[inline]
    fn u8(&mut self) -> Option<u8> {
        let (&a, b) = self.0.split_first()?;
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn size(&mut self) -> Option<usize> {
        self.u32().map(|n| n as usize)
    }
    /// A number in groups of seven bits.
    fn grouped(&mut self) -> Option<usize> {
        let mut n = 0_u32;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 0 && b == 0x80 || n >> 25 != 0 {
                return None;
            }
            n = (n << 7) | u32::from(b & 127);
            if b < 128 {
                return Some(n as usize);
            }
        }
        None
    }
    /// A number that is mostly small, in one to three bytes.
    fn short(&mut self) -> Option<u16> {
        Some(match self.u8()? {
            253 => self.u16()?,
            254 => 506 + u16::from(self.u8()?),
            255 => 253 + u16::from(self.u8()?),
            n => u16::from(n),
        })
    }
}

type Table = ([u8; 4], Vec<u8>);
/// Puts tables together to a plain file.
fn join(flavor: u32, mut tables: Vec<Table>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let mut out = flavor.to_be_bytes().to_vec();
    let log = n.max(1).ilog2() as u16;
    for v in [n, 16 << log, log, 16 * (n - (1 << log).min(n))] {
        out.extend(v.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, t) in &tables {
        out.extend(tag);
        // Nobody checks the sum.
        for v in [0, at as u32, t.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        at += t.len().next_multiple_of(4);
    }
    out.reserve_exact(at - out.len());
    for (_, t) in tables {
        out.extend(t);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

fn woff(bytes: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut r = Reader(bytes.get(4..)?);
    let flavor = r.u32()?;
    r.u32()?;
    let count = r.u16().filter(|n| (1..256).contains(n))?;
    r.take(30)?;
    let (mut tables, mut room) = (Vec::new(), most);
    for _ in 0..count {
        let tag: [u8; 4] = r.take(4)?.try_into().ok()?;
        let (at, packed, size) = (r.size()?, r.size()?, r.size()?);
        r.u32()?;
        if UNUSED.contains(&&tag) {
            continue;
        }
        room = room.checked_sub(size)?;
        let from = bytes.get(at..at.checked_add(packed)?)?;
        let table = if packed < size {
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(from, size).ok()?
        } else {
            from.to_vec()
        };
        if table.len() != size {
            return None;
        }
        tables.push((tag, table));
    }
    Some(join(flavor, tables))
}

/// The tables that are named by a number, four letters each.
static NAMES: &[u8; 63 * 4] = b"cmapheadhheahmtxmaxpnameOS/2postcvt fpgmglyflocaprepCFF VORGEBDT\
EBLCgasphdmxkernLTSHPCLTVDMXvheavmtxBASEGDEFGPOSGSUBEBSCJSTFMATHCBDTCBLCCOLRCPALSVG sbixacntavar\
bdatblocbslncvarfdscfeatfmtxfvargvarhstyjustlcarmortmorxopbdproptrakZapfSilfGlatGlocFeatSill";

fn woff2(bytes: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut r = Reader(bytes.get(4..)?);
    let flavor = r.u32()?;
    r.u32()?;
    let count = r.u16().filter(|n| (1..256).contains(n))?;
    r.take(6)?;
    let packed = r.size()?;
    r.take(24)?;
    if flavor.to_be_bytes() == *b"ttcf" {
        return None;
    }
    let mut list = Vec::new();
    let mut sum = 0_usize;
    for _ in 0..count {
        let flags = r.u8()?;
        let known = 4 * usize::from(flags & 63);
        let tag: [u8; 4] = match NAMES.get(known..known + 4) {
            Some(t) => t.try_into().ok()?,
            None => r.take(4)?.try_into().ok()?,
        };
        let size = r.grouped()?;
        let is_outline = matches!(&tag, b"glyf" | b"loca");
        let is_changed = (flags >> 6 == 0) == is_outline || flags >> 6 != 0 && flags >> 6 != 3;
        let held = if is_changed { r.grouped()? } else { size };
        sum = sum.checked_add(held)?;
        list.push((tag, is_changed, held));
    }
    if sum > most {
        return None;
    }
    let all = brotli::unpack(r.take(packed)?, sum)?;
    let mut all = Reader(&all);
    let mut parts = Vec::new();
    for (tag, is_changed, held) in list {
        parts.push((tag, is_changed, all.take(held)?));
    }
    let find = |tag: &[u8; 4]| parts.iter().find(|p| p.0 == *tag);
    let mut lefts = Vec::new();
    let mut tables: Vec<Table> = Vec::new();
    let mut is_rewritten = false;
    for (tag, _, from) in parts.iter().filter(|p| p.1 && &p.0 == b"glyf") {
        let outlines = Outlines::read(from, most)?;
        tables.push((*tag, outlines.glyphs));
        tables.push((*b"loca", outlines.places));
        lefts = outlines.lefts;
        is_rewritten = true;
    }
    for (tag, is_changed, from) in &parts {
        let table = match (tag, is_changed) {
            (b"glyf" | b"loca", true) => continue,
            (b"hmtx", true) => {
                let hhea = find(b"hhea")?.2;
                widths(from, Reader(hhea.get(34..)?).u16()?.into(), &lefts)?
            }
            (_, true) => return None,
            _ if UNUSED.contains(&tag) => continue,
            _ => from.to_vec(),
        };
        tables.push((*tag, table));
    }
    if is_rewritten {
        // The places of outlines are written long.
        let head = &mut tables.iter_mut().find(|t| &t.0 == b"head")?.1;
        head.get_mut(50..52)?.copy_from_slice(&[0, 1]);
    }
    Some(join(flavor, tables))
}

/// The widths of glyphs without what the outlines tell already, which is
/// where each begins on the left.
fn widths(from: &[u8], wide: usize, lefts: &[i16]) -> Option<Vec<u8>> {
    let mut r = Reader(from);
    let flags = r.u8()?;
    let mut advances = Reader(r.take(2 * wide)?);
    let mut out = Vec::with_capacity(2 * (wide + lefts.len()));
    for (i, left) in lefts.iter().enumerate() {
        let is_told = if i < wide {
            out.extend(advances.take(2)?);
            flags & 1 != 0
        } else {
            flags & 2 != 0
        };
        out.extend(if is_told {
            left.to_be_bytes()
        } else {
            r.u16()?.to_be_bytes()
        });
    }
    Some(out)
}

struct Outlines {
    glyphs: Vec<u8>,
    places: Vec<u8>,
    /// The least x of each glyph.
    lefts: Vec<i16>,
}
/// Points of one glyph: x, y and whether it is on the curve.
type Points = Vec<(i16, i16, bool)>;

impl Outlines {
    /// In the packed form the counts, flags, numbers and boxes of all glyphs
    /// are kept in streams of their own.
    fn read(from: &[u8], most: usize) -> Option<Outlines> {
        let mut r = Reader(from);
        r.u16()?;
        let has_overlaps = r.u16()? & 1 != 0;
        let count = usize::from(r.u16()?);
        r.u16()?;
        let mut sizes = [0; 7];
        for s in &mut sizes {
            *s = r.size()?;
        }
        let mut streams = [Reader(&[]); 7];
        for (stream, size) in streams.iter_mut().zip(sizes) {
            stream.0 = r.take(size)?;
        }
        let [mut contours, mut counts, mut flags, mut numbers, mut composites, mut boxes, _] =
            streams;
        let bitmap = boxes.take(count.div_ceil(32) * 4)?;
        let overlaps = if has_overlaps {
            r.take(count.div_ceil(8))?
        } else {
            &[]
        };
        let bit =
            |map: &[u8], i: usize| map.get(i / 8).is_some_and(|b| (b >> (7 - i % 8)) & 1 != 0);
        let mut out = Outlines {
            glyphs: Vec::with_capacity(from.len() * 5 / 4),
            places: Vec::with_capacity(4 * count + 4),
            lefts: Vec::with_capacity(count),
        };
        let (mut points, mut ends) = (Points::new(), Vec::new());
        for i in 0..count {
            out.places.extend((out.glyphs.len() as u32).to_be_bytes());
            let n = contours.u16()?;
            let given = if bit(bitmap, i) {
                Some(boxes.take(8)?)
            } else {
                None
            };
            if n == 0 {
                out.lefts.push(0);
                continue;
            }
            let start = out.glyphs.len();
            out.glyphs.extend(n.to_be_bytes());
            if n == u16::MAX {
                out.glyphs.extend(given?);
                if composite(&mut composites, &mut out.glyphs)? {
                    numbers.short()?;
                }
            } else {
                points.clear();
                ends.clear();
                let mut sum = 0_usize;
                for _ in 0..n {
                    sum += usize::from(counts.short()?);
                    ends.extend((sum.checked_sub(1)? as u16).to_be_bytes());
                }
                if sum > 1 << 16 {
                    return None;
                }
                let (mut x, mut y) = (0_i16, 0_i16);
                for &flag in flags.take(sum)? {
                    let (dx, dy) = step(flag & 127, &mut numbers)?;
                    (x, y) = (x.wrapping_add(dx), y.wrapping_add(dy));
                    points.push((x, y, flag < 128));
                }
                numbers.short()?;
                match given {
                    Some(b) => out.glyphs.extend(b),
                    None => out.glyphs.extend(bounds(&points)),
                }
                out.glyphs.extend(&ends);
                out.glyphs.extend([0, 0]);
                simple(&points, bit(overlaps, i), &mut out.glyphs);
            }
            let left = [out.glyphs[start + 2], out.glyphs[start + 3]];
            out.lefts.push(i16::from_be_bytes(left));
            out.glyphs.resize(out.glyphs.len().next_multiple_of(4), 0);
            if out.glyphs.len() > most {
                return None;
            }
        }
        out.places.extend((out.glyphs.len() as u32).to_be_bytes());
        Some(out)
    }
}

/// Copies the parts of a glyph that is put together from others, and says
/// whether a program follows, which is left out.
fn composite(from: &mut Reader, out: &mut Vec<u8>) -> Option<bool> {
    const HAS_PROGRAM: u16 = 0x100;
    let mut has_program = false;
    loop {
        let flags = from.u16()?;
        has_program |= flags & HAS_PROGRAM != 0;
        out.extend((flags & !HAS_PROGRAM).to_be_bytes());
        let mut size = if flags & 1 != 0 { 6 } else { 4 };
        size += match flags {
            f if f & 8 != 0 => 2,
            f if f & 0x40 != 0 => 4,
            f if f & 0x80 != 0 => 8,
            _ => 0,
        };
        out.extend(from.take(size)?);
        if flags & 0x20 == 0 {
            return Some(has_program);
        }
    }
}

/// How far a point is from the one before it. The flag says how many bytes
/// there are and how the bits are shared out.
#[inline]
fn step(flag: u8, from: &mut Reader) -> Option<(i16, i16)> {
    let signed = |plus: u8, v: i32| (if plus & 1 != 0 { v } else { -v }) as i16;
    let f = i32::from(flag);
    let mut next = || from.u8().map(i32::from);
    let a = next()?;
    Some(match flag {
        0..=9 => (0, signed(flag, ((f & 14) << 7) + a)),
        10..=19 => (signed(flag, (((f - 10) & 14) << 7) + a), 0),
        20..=83 => {
            let b = f - 20;
            (
                signed(flag, 1 + (b & 0x30) + (a >> 4)),
                signed(flag >> 1, 1 + ((b & 0xc) << 2) + (a & 15)),
            )
        }
        84..=119 => {
            let b = f - 84;
            (
                signed(flag, 1 + ((b / 12) << 8) + a),
                signed(flag >> 1, 1 + (((b % 12) >> 2) << 8) + next()?),
            )
        }
        120..=123 => {
            let b = next()?;
            (
                signed(flag, (a << 4) + (b >> 4)),
                signed(flag >> 1, ((b & 15) << 8) + next()?),
            )
        }
        _ => (
            signed(flag, (a << 8) + next()?),
            signed(flag >> 1, (next()? << 8) + next()?),
        ),
    })
}

fn bounds(points: &Points) -> [u8; 8] {
    let first = points.first().map_or((0, 0), |p| (p.0, p.1));
    let mut b = [first.0, first.1, first.0, first.1];
    for &(x, y, _) in points {
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    let mut out = [0; 8];
    for (o, v) in out.chunks_exact_mut(2).zip(b) {
        o.copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// Writes the points of a glyph as plain files have them.
fn simple(points: &Points, overlaps: bool, out: &mut Vec<u8>) {
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    let mut put = |v: i32, to: usize| {
        // Two flags for each direction: one byte, and its sign, or else
        // whether it is the same as before.
        let to = if to == 0 { &mut xs } else { &mut ys };
        match v {
            0 => 0x10,
            -255..=255 => {
                to.push(v.unsigned_abs() as u8);
                if v > 0 {
                    0x12
                } else {
                    2
                }
            }
            _ => {
                to.extend((v as i16).to_be_bytes());
                0
            }
        }
    };
    let (mut x, mut y) = (0, 0);
    for (i, p) in points.iter().enumerate() {
        let dx = put(i32::from(p.0) - x, 0);
        let dy = put(i32::from(p.1) - y, 1);
        (x, y) = (p.0.into(), p.1.into());
        let mut flag = u8::from(p.2) | dx | (dy << 1);
        if i == 0 && overlaps {
            flag |= 0x40;
        }
        out.push(flag);
    }
    out.extend(xs);
    out.extend(ys);
}

//! What goes into buffers and textures, and what is read from the canvas.

use super::ops::{more as say, point};
use super::{asks, fails, this, writes, INVALID_ENUM, INVALID_OPERATION, INVALID_VALUE};
use crate::canvas::{self, Source};
use crate::error::dom_error;
use crate::idl::{need, op, Method};
use crate::page::page;
use crate::scene::pictures;
use kobo_js::{Call, Res, Value, Vm};
use std::borrow::Cow;

/// How a script says that its bytes lie, and what is to be done with them.
pub struct Store {
    /// The alignment of lines, the length of one, the lines and points that
    /// are left out, the height of a layer and the layers that are left out.
    pub unpack: [i32; 6],
    /// The first four of them for reading.
    pub pack: [i32; 4],
    pub flips: bool,
    pub multiplies: bool,
    pub conversion: i32,
}
impl Default for Store {
    fn default() -> Self {
        Store {
            unpack: [4, 0, 0, 0, 0, 0],
            pack: [4, 0, 0, 0],
            flips: false,
            multiplies: false,
            conversion: 0x9244,
        }
    }
}
pub const UNPACK: [u32; 6] = [0x0CF5, 0x0CF2, 0x0CF3, 0x0CF4, 0x806E, 0x806D];
pub const PACK: [u32; 4] = [0x0D05, 0x0D02, 0x0D03, 0x0D04];

/// Where the lines of a picture begin and how far apart they and the layers
/// are, in bytes.
fn lines(size: [usize; 3], each: usize, how: &[i32]) -> Option<(usize, usize, usize)> {
    let at = |n: usize| how.get(n).map_or(0, |n| *n as usize);
    let long = if at(1) > 0 { at(1) } else { size[0] };
    let high = if at(4) > 0 { at(4) } else { size[1] };
    let row = long.checked_mul(each)?;
    let row = row.checked_next_multiple_of(at(0).max(1))?;
    let layer = row.checked_mul(high)?;
    let first = layer.checked_mul(at(5))?;
    let first = first.checked_add(row.checked_mul(at(2))?)?;
    Some((first.checked_add(at(3).checked_mul(each)?)?, row, layer))
}
/// The points of a picture one after the other. `None` if there are fewer than
/// the script says.
fn tight<'a>(b: &'a [u8], size: [usize; 3], each: usize, s: &Store) -> Option<Cow<'a, [u8]>> {
    let line = size[0].checked_mul(each)?;
    let all = line.checked_mul(size[1])?.checked_mul(size[2])?;
    if all == 0 {
        return Some(Cow::Borrowed(&[]));
    }
    let (first, row, layer) = lines(size, each, &s.unpack)?;
    if row == line && layer == row * size[1] && !s.flips {
        return Some(Cow::Borrowed(b.get(first..first.checked_add(all)?)?));
    }
    let mut out = Vec::new();
    // Before anything is made that large.
    let last = (size[2] - 1).checked_mul(layer)?;
    let last = last.checked_add((size[1] - 1).checked_mul(row)?)?;
    b.get(first.checked_add(last)?.checked_add(line)?.checked_sub(1)?)?;
    out.reserve_exact(all);
    for z in 0..size[2] {
        for y in 0..size[1] {
            let y = if s.flips { size[1] - 1 - y } else { y };
            let at = first + z * layer + y * row;
            out.extend_from_slice(&b[at..at + line]);
        }
    }
    Some(Cow::Owned(out))
}
/// Multiplies the colors with how much of them is seen, where one point is so
/// many bytes and the last of them says that.
fn multiply(b: &mut [u8], each: usize) {
    for p in b.chunks_exact_mut(each) {
        let a = u32::from(p[each - 1]);
        if a < 255 {
            for part in &mut p[..each - 1] {
                *part = ((u32::from(*part) * a + 127) / 255) as u8;
            }
        }
    }
}

/// A fraction in half as many bits.
fn half(f: f32) -> u16 {
    let b = f.to_bits();
    let sign = (b >> 16 & 0x8000) as u16;
    let e = (b >> 23 & 0xFF) as i32 - 112;
    let m = b & 0x7F_FFFF;
    match e {
        // Only what lies between 0 and 1 comes here.
        ..=0 if e < -10 => sign,
        ..=0 => sign | ((m | 0x80_0000) >> (14 - e)) as u16,
        31.. => sign | 0x7C00,
        _ => sign | ((e as u32) << 10 | m >> 13) as u16,
    }
}
/// A picture in another format. `None` for one that no picture has.
fn converted(rgba: Vec<u8>, format: u32, ty: u32) -> Option<Vec<u8>> {
    let which: &[usize] = match format {
        0x1908 | 0x8C42 | 0x8D99 => &[0, 1, 2, 3],
        0x1907 | 0x8C40 | 0x8D98 => &[0, 1, 2],
        0x190A => &[0, 3],
        0x8227 | 0x8228 => &[0, 1],
        0x1909 | 0x1903 | 0x8D94 => &[0],
        0x1906 => &[3],
        _ => return None,
    };
    if ty == 0x1401 && which.len() == 4 {
        return Some(rgba);
    }
    let mut out = Vec::with_capacity(rgba.len() / 4 * point(format, ty)?);
    for p in rgba.chunks_exact(4) {
        let bits = |n: usize, many: u32| (u32::from(p[n]) * ((1 << many) - 1) + 127) / 255;
        match ty {
            0x1401 => out.extend(which.iter().map(|n| p[*n])),
            0x1406 => out.extend({
                let of = |n: &usize| (f32::from(p[*n]) / 255.0).to_le_bytes();
                which.iter().flat_map(of)
            }),
            0x140B | 0x8D61 => out.extend({
                let of = |n: &usize| half(f32::from(p[*n]) / 255.0).to_le_bytes();
                which.iter().flat_map(of)
            }),
            0x8363 => {
                let n = bits(0, 5) << 11 | bits(1, 6) << 5 | bits(2, 5);
                out.extend((n as u16).to_le_bytes());
            }
            0x8033 => {
                let n = bits(0, 4) << 12 | bits(1, 4) << 8 | bits(2, 4) << 4 | bits(3, 4);
                out.extend((n as u16).to_le_bytes());
            }
            0x8034 => {
                let n = bits(0, 5) << 11 | bits(1, 5) << 6 | bits(2, 5) << 1 | bits(3, 1);
                out.extend((n as u16).to_le_bytes());
            }
            0x8368 => {
                let n = bits(3, 2) << 30 | bits(2, 10) << 20 | bits(1, 10) << 10 | bits(0, 10);
                out.extend(n.to_le_bytes());
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Four bytes for each point. Grey ones have fewer.
fn colors(i: &kobo_paint::scene::Image) -> Vec<u8> {
    match i.each() {
        Some(4) => i.rgba.to_vec(),
        _ => i.colors().flatten().collect(),
    }
}
fn of_size(size: [u32; 2]) -> [usize; 2] {
    size.map(|n| n as usize)
}
/// A picture that had to be read smaller than it is has its own size again. A
/// script counts on that, and a part of its texture would stay empty else.
fn as_large(size: [u32; 2], has: [u32; 2], b: Vec<u8>) -> Vec<u8> {
    /// No texture is larger along both sides.
    const MOST: usize = 8192 * 8192;
    let ([w, h], [own_w, own_h]) = (of_size(size), of_size(has));
    if size == has || w * h > MOST || b.len() < own_w * own_h * 4 || own_w * own_h == 0 {
        return b;
    }
    // The two points that each one lies between, and how far it is from the
    // first of them.
    let between = |n: usize, all: usize, own: usize| {
        let at = ((n as f32 + 0.5) * own as f32 / all as f32 - 0.5).clamp(0.0, (own - 1) as f32);
        (at as usize, (at as usize + 1).min(own - 1), at.fract())
    };
    let across: Vec<_> = (0..w).map(|x| between(x, w, own_w)).collect();
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let (up, down, much) = between(y, h, own_h);
        let line = |y: usize| &b[y * own_w * 4..(y + 1) * own_w * 4];
        let (up, down) = (line(up), line(down));
        for (l, r, far) in &across {
            for k in 0..4 {
                let of = |line: &[u8]| {
                    let (a, b) = (f32::from(line[l * 4 + k]), f32::from(line[r * 4 + k]));
                    a + (b - a) * far
                };
                out.push((of(up) + (of(down) - of(up)) * much + 0.5) as u8);
            }
        }
    }
    out
}
/// The points of something that shows a picture, and whether the colors are
/// multiplied already. `None` for one that has nothing to show.
fn picture(vm: &mut Vm, v: Value) -> Res<Option<([usize; 2], Vec<u8>, bool)>> {
    let of = of_size;
    if let Some(points) = crate::canvas::points_of(vm, v) {
        return Ok(points.map(|(size, b)| (of(size), b, false)));
    }
    let foreign = "The picture is of another site, which did not allow this.";
    match canvas::source(vm, v)? {
        Source::Bits(b) => {
            if b.foreign {
                return Err(dom_error(vm, "SecurityError", foreign));
            }
            if let Some(i) = &b.plain {
                return Ok(Some((of(i.size), i.rgba.to_vec(), true)));
            }
            let held = b.held.as_ref().map(|h| h.stamp().pixels());
            Ok(held.map(|(size, own)| (of(b.size), as_large(b.size, size, own.to_vec()), true)))
        }
        Source::Node(n) if page(vm).dom.is_html(n, &kobo_dom::local_name!("canvas")) => {
            canvas::may_be_read(vm, n)?;
            let size = crate::canvas::pixels::size(page(vm), n);
            let image = match super::is_here(vm, n) {
                true => super::read(vm, n),
                false => crate::canvas::pixels::shown(vm, n),
            };
            // One that nobody drew on is clear.
            Ok(Some(image.map_or_else(
                || {
                    (
                        of(size),
                        vec![0; size[0] as usize * size[1] as usize * 4],
                        false,
                    )
                },
                |i| (of(i.size), colors(&i), false),
            )))
        }
        Source::Node(n) => {
            let p = page(vm);
            let Some(address) = crate::image::address(p, n).map(|a| a.to_string()) else {
                return Ok(None);
            };
            let Some((size, _)) = crate::image::natural_size(p, n) else {
                return Ok(None);
            };
            if !crate::image::can_be_read(p, n) {
                return Err(dom_error(vm, "SecurityError", foreign));
            }
            let image = pictures::drawn(vm, &address, size);
            Ok(image.map(|i| (of(size), as_large(size, i.size, colors(&i)), false)))
        }
    }
}

fn whole(vm: &mut Vm, c: &Call, n: usize) -> Res<i32> {
    let v = c.arg(vm, n);
    vm.to_int32(v)
}
/// The bytes of a buffer or a view, from an element of it on and at most so
/// many of them.
fn bytes(vm: &mut Vm, c: &Call, n: usize, from: usize) -> Res<Option<Vec<u8>>> {
    let o = c.arg(vm, n).as_object();
    let Some(o) = o.filter(|o| vm.buffer_bytes(*o).is_some()) else {
        return Ok(None);
    };
    let each = vm.typed_data(o).map_or(1, |t| t.kind.size());
    let (mut at, mut long) = (0, None);
    if c.argc > from {
        at = whole(vm, c, from)?.max(0) as usize * each;
    }
    if c.argc > from + 1 {
        long = Some(whole(vm, c, from + 1)?.max(0) as usize * each).filter(|n| *n > 0);
    }
    let b = vm.buffer_bytes(o).unwrap_or_default();
    let b = b.get(at..).and_then(|b| b.get(..long.unwrap_or(b.len())));
    Ok(b.map(<[u8]>::to_vec))
}

/// `texImage2D`, `texSubImage2D` and both for three dimensions. The bits of
/// `data` say which.
fn texture(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (is_part, deep) = (c.data & 1 != 0, c.data & 2 != 0);
    need(vm, c, if is_part { 7 } else { 6 })?;
    let (target, level) = (whole(vm, c, 0)?, whole(vm, c, 1)?);
    let mut next = 2;
    let mut take = |vm: &mut Vm| {
        next += 1;
        whole(vm, c, next - 1)
    };
    let inner = if is_part { 0 } else { take(vm)? };
    let mut at = [0; 3];
    if is_part {
        for n in at.iter_mut().take(if deep { 3 } else { 2 }) {
            *n = take(vm)?;
        }
    }
    // The short form takes the size of its picture.
    let is_short = !deep && c.argc <= if is_part { 7 } else { 6 };
    let mut size = [0, 0, 1];
    if !is_short {
        for n in size.iter_mut().take(if deep { 3 } else { 2 }) {
            *n = take(vm)?;
        }
        if !is_part {
            take(vm)?;
        }
    }
    let (format, ty) = (take(vm)? as u32, take(vm)? as u32);
    if size.iter().any(|n| *n < 0) {
        return fails(vm, c, INVALID_VALUE);
    }
    let from = next;
    let v = c.arg(vm, from);
    let (mut mode, mut place, mut out) = (0, 0, Vec::new());
    if v.is_nullish() {
        if is_short || is_part {
            return Err(vm.type_error("There is no picture in this."));
        }
    } else if v.as_object().is_none() {
        if this(vm, c)?.is_bound(0x88EF).is_none() {
            return fails(vm, c, INVALID_OPERATION);
        }
        (mode, place) = (2, whole(vm, c, from)?);
    } else if v.as_object().is_some_and(|o| vm.buffer_bytes(o).is_some()) {
        mode = 1;
        let Some(each) = point(format, ty) else {
            return fails(vm, c, INVALID_ENUM);
        };
        let b = bytes(vm, c, from, from + 1)?.unwrap_or_default();
        let s = &this(vm, c)?.store;
        let points = tight(&b, size.map(|n| n as usize), each, s);
        let multiplies = s.multiplies && ty == 0x1401 && [0x1908, 0x190A].contains(&format);
        let Some(points) = points else {
            return fails(vm, c, INVALID_OPERATION);
        };
        out = points.into_owned();
        if multiplies {
            multiply(&mut out, each);
        }
    } else {
        mode = 1;
        let Some((has, mut rgba, is_multiplied)) = picture(vm, v)? else {
            return fails(vm, c, INVALID_VALUE);
        };
        let s = &this(vm, c)?.store;
        let (flips, multiplies, unpack) = (s.flips, s.multiplies, s.unpack);
        if is_short {
            size = [has[0] as i32, has[1] as i32, 1];
        }
        let line = has[0] * 4;
        let want = size.map(|n| n as usize);
        if want != [has[0], has[1], 1] || (!is_short && unpack[2..4] != [0, 0]) {
            // A part of it, or layers that stand below each other in it.
            let (left, top) = (unpack[3] as usize, unpack[2] as usize);
            if left + want[0] > has[0] || top + want[1] * want[2] > has[1] {
                return fails(vm, c, INVALID_OPERATION);
            }
            let lines = rgba.chunks_exact(line).skip(top).take(want[1] * want[2]);
            rgba = lines
                .flat_map(|l| &l[left * 4..(left + want[0]) * 4])
                .copied()
                .collect();
        }
        let line = want[0] * 4;
        // Whatever comes out of here has its lines turned as a whole. Bitmaps
        // were turned when they were made, if at all.
        if flips && !is_multiplied && line > 0 {
            for layer in rgba.chunks_exact_mut(line * want[1].max(1)) {
                let (mut a, mut b) = (0, want[1].saturating_sub(1));
                while a < b {
                    let (up, down) = layer.split_at_mut(b * line);
                    up[a * line..(a + 1) * line].swap_with_slice(&mut down[..line]);
                    (a, b) = (a + 1, b - 1);
                }
            }
        }
        if multiplies && !is_multiplied {
            multiply(&mut rgba, 4);
        }
        let Some(b) = converted(rgba, format, ty) else {
            return fails(vm, c, INVALID_OPERATION);
        };
        out = b;
    }
    let id = this(vm, c)?.id;
    let w = writes(vm, id).op(say::TEX_IMAGE);
    w.u(is_part.into()).u(deep.into());
    w.i(target).i(level).i(inner);
    at.iter().chain(&size).for_each(|n| _ = w.i(*n));
    w.u(format).u(ty).u(mode).i(place).bytes(&out);
    Ok(Value::UNDEFINED)
}
/// `compressedTexImage2D` and `compressedTexSubImage2D`
fn compressed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let is_part = c.data != 0;
    let many = if is_part { 7 } else { 6 };
    need(vm, c, many + 1)?;
    let mut n = [0; 7];
    for (i, n) in n.iter_mut().enumerate().take(many) {
        *n = whole(vm, c, i)?;
    }
    let (format, [x, y, w, h]) = match is_part {
        true => (n[6], [n[2], n[3], n[4], n[5]]),
        false => (n[2], [0, 0, n[3], n[4]]),
    };
    let Some(b) = bytes(vm, c, many, many + 1)? else {
        return fails(vm, c, INVALID_VALUE);
    };
    let id = this(vm, c)?.id;
    let out = writes(vm, id).op(say::TEX_COMPRESSED);
    out.u(is_part.into()).i(n[0]).i(n[1]).i(format);
    out.i(x).i(y).i(w).i(h).bytes(&b);
    Ok(Value::UNDEFINED)
}

/// `readPixels`
fn read(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 7)?;
    let mut n = [0; 6];
    for (i, n) in n.iter_mut().enumerate() {
        *n = whole(vm, c, i)?;
    }
    let [x, y, w, h, format, ty] = n;
    let v = c.arg(vm, 6);
    let into = v.is_number();
    let to = v.as_object().filter(|o| vm.buffer_bytes(*o).is_some());
    if into != this(vm, c)?.is_bound(0x88ED).is_some() || w < 0 || h < 0 {
        return fails(
            vm,
            c,
            if w < 0 || h < 0 {
                INVALID_VALUE
            } else {
                INVALID_OPERATION
            },
        );
    }
    if !into && to.is_none() {
        return fails(vm, c, INVALID_VALUE);
    }
    let at = if into { whole(vm, c, 6)? } else { 0 };
    let Some(each) = point(format as u32, ty as u32) else {
        return fails(vm, c, INVALID_ENUM);
    };
    // Before it is read: there has to be room for all of it.
    let how = this(vm, c)?.store.pack;
    let size = [w as usize, h as usize, 1];
    let line = size[0] * each;
    let Some((first, row, _)) = lines(size, each, &how) else {
        return fails(vm, c, INVALID_VALUE);
    };
    let mut skip = 0;
    if let Some(o) = to {
        if c.argc > 7 {
            let each = vm.typed_data(o).map_or(1, |t| t.kind.size());
            skip = whole(vm, c, 7)?.max(0) as usize * each;
        }
        let has = vm.buffer_bytes(o).map_or(0, <[u8]>::len);
        if h > 0 && skip + first + row * (size[1] - 1) + line > has {
            return fails(vm, c, INVALID_OPERATION);
        }
    }
    let answer = asks(vm, c, |out| {
        out.op(say::PIXELS).i(x).i(y).i(w).i(h);
        out.i(format).i(ty).u(into.into()).i(at);
    })?;
    let got = super::Reader(&answer).bytes();
    let Some(o) = to.filter(|_| line > 0 && got.len() == line * size[1]) else {
        return Ok(Value::UNDEFINED);
    };
    if skip + first == 0 && row == line {
        vm.write_bytes(o, got);
        return Ok(Value::UNDEFINED);
    }
    let mut b = vm.buffer_bytes(o).unwrap_or_default().to_vec();
    for (y, l) in got.chunks_exact(line).enumerate() {
        let at = skip + first + y * row;
        b[at..at + line].copy_from_slice(l);
    }
    vm.write_bytes(o, &b);
    Ok(Value::UNDEFINED)
}

pub static ONE: &[Method] = &[
    op("texImage2D", 6, texture).with(0),
    op("texSubImage2D", 7, texture).with(1),
    op("compressedTexImage2D", 7, compressed).with(0),
    op("compressedTexSubImage2D", 8, compressed).with(1),
    op("readPixels", 7, read),
    op("bufferData", 3, |vm, c| {
        need(vm, c, 3)?;
        let (target, how) = (whole(vm, c, 0)?, whole(vm, c, 2)?);
        let v = c.arg(vm, 1);
        let is_size = v.as_object().is_none();
        if v.is_nullish() {
            return fails(vm, c, INVALID_VALUE);
        }
        let size = if is_size { vm.to_number(v)? } else { 0.0 };
        if !(0.0..=1e9).contains(&size) {
            return fails(vm, c, INVALID_VALUE);
        }
        let b = if is_size { None } else { bytes(vm, c, 1, 3)? };
        if b.is_none() && !is_size {
            return fails(vm, c, INVALID_VALUE);
        }
        let id = this(vm, c)?.id;
        let w = writes(vm, id).op(say::BUFFER_DATA);
        w.i(target).i(how).u(size as u32).u((!is_size).into());
        w.bytes(&b.unwrap_or_default());
        Ok(Value::UNDEFINED)
    }),
    op("bufferSubData", 3, |vm, c| {
        need(vm, c, 3)?;
        let (target, at) = (whole(vm, c, 0)?, whole(vm, c, 1)?);
        let Some(b) = bytes(vm, c, 2, 3)?.filter(|_| at >= 0) else {
            return fails(vm, c, INVALID_VALUE);
        };
        let id = this(vm, c)?.id;
        let w = writes(vm, id).op(say::BUFFER_SUB_DATA);
        w.i(target).i(at).bytes(&b);
        Ok(Value::UNDEFINED)
    }),
    op("pixelStorei", 2, |vm, c| {
        need(vm, c, 2)?;
        let (what, n) = (whole(vm, c, 0)? as u32, whole(vm, c, 1)?);
        let x = this(vm, c)?;
        let id = x.id;
        match what {
            0x9240 => x.store.flips = n != 0,
            0x9241 => x.store.multiplies = n != 0,
            0x9243 => x.store.conversion = n,
            0x0CF5 | 0x0D05 if ![1, 2, 4, 8].contains(&n) => x.fails(INVALID_VALUE),
            _ if n < 0 => x.fails(INVALID_VALUE),
            _ => {
                if let Some(i) = PACK.iter().position(|p| *p == what) {
                    x.store.pack[i] = n;
                } else if let Some(i) = UNPACK.iter().position(|p| *p == what) {
                    x.store.unpack[i] = n;
                    writes(vm, id).op(say::UNPACK).u(i as u32).i(n);
                } else {
                    x.fails(INVALID_ENUM);
                }
            }
        }
        Ok(Value::UNDEFINED)
    }),
];
pub static TWO: &[Method] = &[
    op("texImage3D", 10, texture).with(2),
    op("texSubImage3D", 11, texture).with(3),
    op("getBufferSubData", 3, |vm, c| {
        need(vm, c, 3)?;
        let (target, from) = (whole(vm, c, 0)?, whole(vm, c, 1)?);
        let o = c.arg(vm, 2).as_object();
        let Some(o) = o.filter(|o| from >= 0 && vm.buffer_bytes(*o).is_some()) else {
            return fails(vm, c, INVALID_VALUE);
        };
        let each = vm.typed_data(o).map_or(1, |t| t.kind.size());
        let at = whole(vm, c, 3)?.max(0) as usize * each;
        let long = whole(vm, c, 4)?.max(0) as usize * each;
        let has = vm.buffer_bytes(o).map_or(0, <[u8]>::len);
        let Some(room) = has.checked_sub(at).filter(|r| long <= *r) else {
            return fails(vm, c, INVALID_VALUE);
        };
        let n = if long > 0 { long } else { room };
        let answer = asks(vm, c, |w| {
            w.op(say::BUFFER_READ).i(target).i(from).u(n as u32);
        })?;
        let got = super::Reader(&answer).bytes();
        if got.len() < n {
            return fails(vm, c, INVALID_VALUE);
        }
        if at == 0 {
            vm.write_bytes(o, got);
            return Ok(Value::UNDEFINED);
        }
        let mut b = vm.buffer_bytes(o).unwrap_or_default().to_vec();
        b[at..at + n].copy_from_slice(got);
        vm.write_bytes(o, &b);
        Ok(Value::UNDEFINED)
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_brought_together_from_wherever_the_script_has_them() {
        let mut s = Store::default();
        // Two lines of three bytes, each filled up to four.
        let b = [1, 2, 3, 0, 4, 5, 6];
        assert_eq!(*tight(&b, [3, 2, 1], 1, &s).unwrap(), [1, 2, 3, 4, 5, 6]);
        assert!(tight(&b[..6], [3, 2, 1], 1, &s).is_none());
        s.flips = true;
        assert_eq!(*tight(&b, [3, 2, 1], 1, &s).unwrap(), [4, 5, 6, 1, 2, 3]);
        // The point in the middle of three by three.
        s = Store {
            unpack: [1, 3, 1, 1, 0, 0],
            ..Store::default()
        };
        let b = [0, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(*tight(&b, [1, 1, 1], 1, &s).unwrap(), [4]);
        // Sizes that no memory has are refused and do not end the program.
        s.unpack[5] = i32::MAX;
        assert!(tight(&b, [1 << 31, 1 << 31, 1 << 31], 16, &s).is_none());
    }
    #[test]
    fn one_that_was_read_smaller_fills_all_of_its_texture() {
        let two = vec![0, 0, 0, 255, 200, 100, 0, 255];
        let four = as_large([4, 2], [2, 1], two.clone());
        assert_eq!(four.len(), 32);
        assert_eq!(
            four[..16],
            [0, 0, 0, 255, 50, 25, 0, 255, 150, 75, 0, 255, 200, 100, 0, 255]
        );
        assert_eq!(four[..16], four[16..]);
        assert_eq!(as_large([2, 1], [2, 1], two.clone()), two);
    }
    #[test]
    fn a_picture_is_given_in_the_format_that_the_script_wants() {
        let p = vec![255, 0, 128, 255];
        let to = |format, ty| converted(p.clone(), format, ty).unwrap();
        assert_eq!(to(0x1907, 0x1401), [255, 0, 128]);
        assert_eq!(to(0x190A, 0x1401), [255, 255]);
        assert_eq!(to(0x1907, 0x8363), (31u16 << 11 | 16).to_le_bytes());
        assert_eq!(to(0x1903, 0x1406), 1f32.to_le_bytes());
        assert_eq!(to(0x1903, 0x140B), 0x3C00u16.to_le_bytes());
        assert!(converted(p.clone(), 0x1902, 0x1405).is_none());
        assert_eq!(
            [half(0.5), half(0.0), half(1.0 / 255.0)],
            [0x3800, 0, 0x1C04]
        );
    }
}

//! `CompressionStream` and `DecompressionStream`.

use super::transform::{self, Transformer};
use super::{brotli, buffer, hold, host_data, is, of};
use crate::idl::{illegal_this, need, ro, Interface, INTERFACE};
use crate::page::page;
use brotli_decompressor::{
    BrotliDecoderTakeOutput, BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc,
};
use kobo_js::data::Kind;
use kobo_js::vm::NativeFn;
use kobo_js::{Call, Obj, Res, Value, Vm};
use miniz_oxide::deflate::core::{CompressorOxide, TDEFLFlush, TDEFLStatus};
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

/// The two interfaces are a transform stream seen from outside.
struct Ends(Obj);
host_data!(Ends, |s, m| {
    m.object(s.0);
});
const READABLE: NativeFn = |vm, c| end(vm, c, true);
const WRITABLE: NativeFn = |vm, c| end(vm, c, false);
static COMPRESSION: Interface = Interface {
    name: "CompressionStream",
    make: Some((1, |vm, c| make(vm, c, &COMPRESSION))),
    attrs: &[ro("readable", READABLE), ro("writable", WRITABLE)],
    ..INTERFACE
};
static DECOMPRESSION: Interface = Interface {
    name: "DecompressionStream",
    make: Some((1, |vm, c| make(vm, c, &DECOMPRESSION))),
    attrs: &[ro("readable", READABLE), ro("writable", WRITABLE)],
    ..INTERFACE
};
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &COMPRESSION);
    crate::idl::install(vm, &DECOMPRESSION);
}
fn end(vm: &mut Vm, c: &Call, readable: bool) -> Res<Value> {
    let Some(o) = is::<Ends>(vm, c.this) else {
        return illegal_this(vm);
    };
    let t = of::<Ends>(vm, o).0;
    let (r, w) = transform::sides(vm, t);
    Ok(if readable { r } else { w }.into())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Deflate,
    Raw,
    Gzip,
    Brotli,
}
fn make(vm: &mut Vm, c: &Call, i: &'static Interface) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("This constructor requires 'new'"));
    }
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let name = vm.to_text(v)?;
    let format = match &*name {
        "deflate" => Format::Deflate,
        "deflate-raw" => Format::Raw,
        "gzip" => Format::Gzip,
        "brotli" => Format::Brotli,
        _ => return Err(vm.type_error(&format!("'{name}' is not a format that is known here."))),
    };
    let proto = page(vm).proto_for(c, i).resolve(vm)?;
    let by = if std::ptr::eq(i, &COMPRESSION) {
        let state = hold(vm, Packer(Compressor::new(format)));
        Transformer::Native {
            state: state.into(),
            transform: |vm, state, chunk, controller| {
                let input = input(vm, chunk)?;
                let o = state.as_object().expect("made above");
                let mut out = Vec::new();
                of::<Packer>(vm, o).0.push(&input, &mut out);
                give(vm, controller, out)
            },
            flush: |vm, state, controller| {
                let o = state.as_object().expect("made above");
                let mut out = Vec::new();
                of::<Packer>(vm, o).0.end(&mut out);
                give(vm, controller, out)
            },
        }
    } else {
        let state = hold(vm, Unpacker(Decompressor::new(format)));
        Transformer::Native {
            state: state.into(),
            transform: |vm, state, chunk, controller| {
                let input = input(vm, chunk)?;
                let o = state.as_object().expect("made above");
                let mut rest = &input[..];
                // In parts, so that a small file cannot ask for all of memory
                // at once.
                loop {
                    let mut out = Vec::new();
                    let r = of::<Unpacker>(vm, o).0.push(&mut rest, &mut out);
                    give(vm, controller, out)?;
                    match r {
                        Ok(true) => vm.tick()?,
                        Ok(false) => return Ok(()),
                        Err(why) => return Err(vm.type_error(why)),
                    }
                }
            },
            flush: |vm, state, _| {
                let o = state.as_object().expect("made above");
                if of::<Unpacker>(vm, o).0.is_done() {
                    return Ok(());
                }
                Err(vm.type_error("The compressed data ended too early."))
            },
        }
    };
    let t = transform::native(vm, by)?;
    Ok(vm.new_with(proto, Kind::host(Ends(t))).into())
}
fn input(vm: &mut Vm, chunk: Value) -> Res<Vec<u8>> {
    match buffer::source(vm, chunk)? {
        Some(b) => Ok(b),
        None => Err(vm.type_error("The chunk is not a buffer or a view of one.")),
    }
}
fn give(vm: &mut Vm, controller: Obj, out: Vec<u8>) -> Res<()> {
    if out.is_empty() {
        return Ok(());
    }
    vm.reserve(out.len())?;
    let chunk = vm.new_bytes(out);
    vm.root(chunk.into());
    transform::enqueue(vm, controller, chunk.into())
}
struct Packer(Compressor);
host_data!(Packer, |_s, _m| {});
struct Unpacker(Decompressor);
host_data!(Unpacker, |_s, _m| {});

/// The checksum of gzip, a byte at a time through a small table.
struct Crc(u32);
const CRC: [u32; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut x = i as u32;
        let mut k = 0;
        while k < 8 {
            x = if x & 1 == 1 {
                x >> 1 ^ 0xedb8_8320
            } else {
                x >> 1
            };
            k += 1;
        }
        t[i] = x;
        i += 1;
    }
    t
};
impl Crc {
    fn add(&mut self, data: &[u8]) {
        let mut x = !self.0;
        for &b in data {
            x = CRC[(x as u8 ^ b) as usize] ^ x >> 8;
        }
        self.0 = !x;
    }
}
/// The checksum of zlib.
struct Adler(u32, u32);
impl Adler {
    fn add(&mut self, data: &[u8]) {
        // As many as fit before the sums could overflow.
        for part in data.chunks(5552) {
            for &b in part {
                self.0 += u32::from(b);
                self.1 += self.0;
            }
            self.0 %= 65521;
            self.1 %= 65521;
        }
    }
    fn get(&self) -> u32 {
        self.1 << 16 | self.0
    }
}
/// The checksum and length a format ends with.
struct Sum {
    format: Format,
    crc: Crc,
    adler: Adler,
    len: u32,
}
impl Sum {
    fn new(format: Format) -> Sum {
        Sum {
            format,
            crc: Crc(0),
            adler: Adler(1, 0),
            len: 0,
        }
    }
    fn add(&mut self, data: &[u8]) {
        match self.format {
            Format::Raw | Format::Brotli => {}
            Format::Deflate => self.adler.add(data),
            Format::Gzip => {
                self.crc.add(data);
                self.len = self.len.wrapping_add(data.len() as u32);
            }
        }
    }
    fn trailer(&self) -> Vec<u8> {
        match self.format {
            Format::Raw | Format::Brotli => Vec::new(),
            Format::Deflate => self.adler.get().to_be_bytes().to_vec(),
            Format::Gzip => [self.crc.0.to_le_bytes(), self.len.to_le_bytes()].concat(),
        }
    }
}

enum With {
    Oxide(Box<CompressorOxide>),
    Brotli(Box<brotli::Packer>),
}
pub struct Compressor {
    with: With,
    sum: Sum,
    begun: bool,
}
impl Compressor {
    pub fn new(format: Format) -> Compressor {
        let with = if format == Format::Brotli {
            With::Brotli(Box::new(brotli::Packer::new()))
        } else {
            let mut with = Box::<CompressorOxide>::default();
            with.set_format_and_level(DataFormat::Raw, 6);
            With::Oxide(with)
        };
        Compressor {
            with,
            sum: Sum::new(format),
            begun: false,
        }
    }
    pub fn push(&mut self, data: &[u8], out: &mut Vec<u8>) {
        self.sum.add(data);
        self.run(data, out, TDEFLFlush::None);
    }
    pub fn end(&mut self, out: &mut Vec<u8>) {
        self.run(&[], out, TDEFLFlush::Finish);
        out.extend(self.sum.trailer());
    }
    fn run(&mut self, mut data: &[u8], out: &mut Vec<u8>, flush: TDEFLFlush) {
        let with = match &mut self.with {
            With::Oxide(with) => with,
            With::Brotli(with) if flush == TDEFLFlush::Finish => return with.end(out),
            With::Brotli(with) => return with.push(data, out),
        };
        if !std::mem::replace(&mut self.begun, true) {
            match self.sum.format {
                Format::Raw | Format::Brotli => {}
                Format::Deflate => out.extend([0x78, 0x9c]),
                Format::Gzip => out.extend([0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff]),
            }
        }
        let mut part = vec![0; 16 << 10];
        loop {
            let (status, read, written) =
                miniz_oxide::deflate::core::compress(with, data, &mut part, flush);
            out.extend_from_slice(&part[..written]);
            data = &data[read..];
            if status != TDEFLStatus::Okay || (data.is_empty() && written < part.len()) {
                return;
            }
        }
    }
}

enum Stage {
    /// Collecting the header.
    Head(Vec<u8>),
    Body,
    Trailer(Vec<u8>),
    Done,
}
enum From {
    Inflate(Box<InflateState>),
    Brotli(Box<BrotliState<Room, Room, Room>>),
}
type Room = StandardAlloc;
/// The most that is kept of what was unpacked, to repeat things from. More
/// than servers may use, and still little enough for a reader.
const KEPT: i32 = 32 << 20;
/// Unpacks a part. True when that was the last.
fn unpack(
    with: &mut BrotliState<Room, Room, Room>,
    data: &mut &[u8],
    out: &mut Vec<u8>,
) -> Result<bool, &'static str> {
    let (mut left, mut at) = (data.len(), 0);
    let mut size = 0;
    let got = BrotliDecompressStream(
        &mut left,
        &mut at,
        data,
        &mut 0,
        &mut 0,
        &mut [],
        &mut 0,
        with,
    );
    *data = &data[at..];
    out.extend_from_slice(BrotliDecoderTakeOutput(with, &mut size));
    match got {
        BrotliResult::ResultFailure => Err(DAMAGED),
        _ if with.ringbuffer_size > KEPT => Err("The compressed data needs too much memory."),
        BrotliResult::NeedsMoreInput => Ok(false),
        BrotliResult::NeedsMoreOutput => Ok(false),
        BrotliResult::ResultSuccess => Ok(true),
    }
}
const DAMAGED: &str = "The compressed data is damaged.";
pub struct Decompressor {
    with: From,
    sum: Sum,
    stage: Stage,
}
/// The most that is given out in one chunk.
const PART: usize = 64 << 10;
impl Decompressor {
    pub fn new(format: Format) -> Decompressor {
        Decompressor {
            with: match format {
                Format::Brotli => From::Brotli(Box::new(BrotliState::new(
                    Room::default(),
                    Room::default(),
                    Room::default(),
                ))),
                _ => From::Inflate(InflateState::new_boxed(DataFormat::Raw)),
            },
            sum: Sum::new(format),
            stage: Stage::Head(Vec::new()),
        }
    }
    pub fn is_done(&self) -> bool {
        matches!(self.stage, Stage::Done)
    }
    /// Takes from the front of `data`. True when there is more to give.
    pub fn push(&mut self, data: &mut &[u8], out: &mut Vec<u8>) -> Result<bool, &'static str> {
        loop {
            match &mut self.stage {
                Stage::Head(head) => {
                    let had = head.len();
                    head.extend_from_slice(data);
                    let Some(n) = header(self.sum.format, head)? else {
                        *data = &[];
                        return Ok(false);
                    };
                    *data = &data[n - had..];
                    self.stage = Stage::Body;
                }
                Stage::Body => {
                    let with = match &mut self.with {
                        From::Inflate(with) => with,
                        From::Brotli(with) => {
                            if unpack(with, data, out)? {
                                self.stage = Stage::Done;
                            } else if out.is_empty() {
                                return Ok(false);
                            }
                            return Ok(true);
                        }
                    };
                    let mut part = vec![0; PART];
                    let r = inflate(with, data, &mut part, MZFlush::None);
                    *data = &data[r.bytes_consumed..];
                    part.truncate(r.bytes_written);
                    self.sum.add(&part);
                    *out = part;
                    match r.status {
                        Ok(MZStatus::StreamEnd) => self.stage = Stage::Trailer(Vec::new()),
                        Ok(_) if out.len() == PART => return Ok(true),
                        Ok(_) if data.is_empty() => return Ok(false),
                        Ok(_) if !out.is_empty() => return Ok(true),
                        Err(MZError::Buf) if data.is_empty() => return Ok(false),
                        _ => return Err(DAMAGED),
                    }
                }
                Stage::Trailer(tail) => {
                    let want = self.sum.trailer();
                    let n = (want.len() - tail.len()).min(data.len());
                    tail.extend_from_slice(&data[..n]);
                    *data = &data[n..];
                    if tail.len() < want.len() {
                        return Ok(false);
                    }
                    if *tail != want {
                        return Err("The checksum of the compressed data is wrong.");
                    }
                    self.stage = Stage::Done;
                }
                Stage::Done if data.is_empty() => return Ok(false),
                Stage::Done => return Err("There is more after the end of the compressed data."),
            }
        }
    }
}
/// The length of the header, or `None` while more of it is to come.
fn header(format: Format, h: &[u8]) -> Result<Option<usize>, &'static str> {
    const BAD: &str = "The compressed data does not begin as it should.";
    match format {
        Format::Raw | Format::Brotli => Ok(Some(0)),
        Format::Deflate => {
            if h.first().is_some_and(|&b| b & 15 != 8 || b >> 4 > 7) {
                return Err(BAD);
            }
            let Some(&[a, b]) = h.get(..2) else {
                return Ok(None);
            };
            let whole = u16::from_be_bytes([a, b]) % 31 == 0;
            // A dictionary agreed on beforehand is of no use here.
            if !whole || b & 0x20 != 0 {
                return Err(BAD);
            }
            Ok(Some(2))
        }
        Format::Gzip => {
            let known = [0x1f, 0x8b, 8];
            if h.iter().zip(known).any(|(&a, b)| a != b) {
                return Err(BAD);
            }
            let Some(&flags) = h.get(3) else {
                return Ok(None);
            };
            if flags & 0xe0 != 0 {
                return Err(BAD);
            }
            let mut at = 10;
            if flags & 4 != 0 {
                let Some(&[a, b]) = h.get(at..at + 2) else {
                    return Ok(None);
                };
                at += 2 + usize::from(u16::from_le_bytes([a, b]));
            }
            // A name and a comment, each ending with a zero.
            for flag in [8, 16] {
                if flags & flag != 0 {
                    let Some(n) = h.get(at..).and_then(|h| h.iter().position(|&b| b == 0)) else {
                        return Ok(None);
                    };
                    at += n + 1;
                }
            }
            if flags & 2 != 0 {
                let Some(&[a, b]) = h.get(at..at + 2) else {
                    return Ok(None);
                };
                let mut crc = Crc(0);
                crc.add(&h[..at]);
                if crc.0 as u16 != u16::from_le_bytes([a, b]) {
                    return Err(BAD);
                }
                at += 2;
            }
            Ok((h.len() >= at).then_some(at))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there_and_back(format: Format, data: &[u8], step: usize) -> Vec<u8> {
        let mut packed = Vec::new();
        let mut c = Compressor::new(format);
        for part in data.chunks(step) {
            c.push(part, &mut packed);
        }
        c.end(&mut packed);
        let mut d = Decompressor::new(format);
        let mut all = Vec::new();
        for mut part in packed.chunks(step) {
            loop {
                let mut out = Vec::new();
                let more = d.push(&mut part, &mut out).expect("what was packed here");
                all.extend(out);
                if !more {
                    break;
                }
            }
        }
        assert!(d.is_done(), "the end was found");
        all
    }

    #[test]
    fn what_is_compressed_in_pieces_comes_back_whole() {
        let data: Vec<u8> = (0..200_000u32)
            .map(|i| (i.wrapping_mul(i) >> 7) as u8)
            .collect();
        for format in [Format::Deflate, Format::Raw, Format::Gzip] {
            for step in [7, 1000, 1 << 20] {
                assert!(there_and_back(format, &data, step) == data, "{format:?}");
            }
        }
    }

    #[test]
    fn a_gzip_header_may_carry_a_name_and_a_comment() {
        let h = b"\x1f\x8b\x08\x18\0\0\0\0\0\x03name\0words\0rest";
        assert_eq!(header(Format::Gzip, h), Ok(Some(21)));
        assert_eq!(header(Format::Gzip, &h[..16]), Ok(None));
    }
}

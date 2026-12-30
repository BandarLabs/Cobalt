//! `TextEncoder`, `TextDecoder`, their streams, and base 64.

use crate::conv;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, plain_data, ro, Interface, Method, INTERFACE};
use crate::streams::{hold, transform};
use encoding_rs::{CoderResult, Decoder, DecoderResult, Encoding, UTF_8};
use kobo_dom::Text;
use kobo_js::data::{ElemKind, HostData, Kind};
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

struct Encoder;
/// How bytes become text, and where in them the decoder stands.
struct TextDecoder {
    encoding: &'static Encoding,
    fatal: bool,
    ignore_bom: bool,
    /// Kept while more of the same text is announced.
    at: Option<Decoder>,
}
struct DecoderStream {
    ends: Obj,
    with: Obj,
}
struct EncoderStream(Obj);
plain_data!(Encoder, TextDecoder);
/// The first half of a pair that the next chunk completes.
struct Half(Option<u16>);
plain_data!(Half);
impl HostData for DecoderStream {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.object(self.ends);
        m.object(self.with);
    }
}
impl HostData for EncoderStream {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.object(self.0);
    }
}

pub static TEXT_ENCODER: Interface = Interface {
    name: "TextEncoder",
    make: Some((0, |vm, c| {
        crate::idl::construct(vm, c, &TEXT_ENCODER, Encoder)
    })),
    attrs: &[ro("encoding", |vm, c| {
        this_encoder(vm, c)?;
        Ok(vm.new_str("utf-8"))
    })],
    methods: &[op("encode", 0, encode), op("encodeInto", 2, encode_into)],
    ..INTERFACE
};
pub static TEXT_DECODER: Interface = Interface {
    name: "TextDecoder",
    make: Some((0, |vm, c| {
        let d = new_decoder(vm, c)?;
        crate::idl::construct(vm, c, &TEXT_DECODER, d)
    })),
    attrs: &[
        ro("encoding", about).with(0),
        ro("fatal", about).with(1),
        ro("ignoreBOM", about).with(2),
    ],
    methods: &[op("decode", 0, decode)],
    ..INTERFACE
};
pub static TEXT_DECODER_STREAM: Interface = Interface {
    name: "TextDecoderStream",
    make: Some((0, make_decoder_stream)),
    attrs: &[
        ro("encoding", about).with(0),
        ro("fatal", about).with(1),
        ro("ignoreBOM", about).with(2),
        ro("readable", end).with(0),
        ro("writable", end).with(1),
    ],
    ..INTERFACE
};
pub static TEXT_ENCODER_STREAM: Interface = Interface {
    name: "TextEncoderStream",
    make: Some((0, make_encoder_stream)),
    attrs: &[
        ro("encoding", |vm, c| {
            if vm.host_data::<EncoderStream>(c.this).is_none() {
                return illegal_this(vm);
            }
            Ok(vm.new_str("utf-8"))
        }),
        ro("readable", end).with(0),
        ro("writable", end).with(1),
    ],
    ..INTERFACE
};

// ---- Text to bytes ----

fn this_encoder(vm: &mut Vm, c: &Call) -> Res<()> {
    match vm.host_data::<Encoder>(c.this) {
        Some(_) => Ok(()),
        None => illegal_this(vm),
    }
}
fn encode(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_encoder(vm, c)?;
    let v = c.arg(vm, 0);
    let bytes = if v.is_undefined() {
        Vec::new()
    } else {
        conv::text(vm, v)?.to_str().into_bytes()
    };
    vm.reserve(bytes.len())?;
    Ok(vm.new_bytes(bytes).into())
}
fn encode_into(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_encoder(vm, c)?;
    need(vm, c, 2)?;
    let s = c.arg(vm, 0);
    let s = conv::text(vm, s)?;
    let to = c.arg(vm, 1).as_object();
    let to =
        to.filter(|&o| matches!(&vm.heap.head(o).kind, Kind::Typed(t) if t.kind == ElemKind::U8));
    let Some(to) = to else {
        return Err(vm.type_error("The second argument is not a Uint8Array."));
    };
    let room = vm.buffer_bytes(to).map_or(0, <[u8]>::len);
    let mut out = Vec::new();
    let mut read = 0;
    for ch in char::decode_utf16(s.units()) {
        let ch = ch.unwrap_or(char::REPLACEMENT_CHARACTER);
        if out.len() + ch.len_utf8() > room {
            break;
        }
        let mut part = [0; 4];
        out.extend_from_slice(ch.encode_utf8(&mut part).as_bytes());
        read += ch.len_utf16();
    }
    vm.write_bytes(to, &out);
    let read = Value::from_usize(read);
    let written = Value::from_usize(out.len());
    Ok(conv::dict(vm, &[("read", read), ("written", written)]).into())
}

// ---- Bytes to text ----

fn new_decoder(vm: &mut Vm, c: &Call) -> Res<TextDecoder> {
    let label = c.arg(vm, 0);
    let encoding = if label.is_undefined() {
        UTF_8
    } else {
        let label = conv::text(vm, label)?.to_str();
        match Encoding::for_label_no_replacement(label.as_bytes()) {
            Some(e) => e,
            None => return Err(vm.range_error(&format!("'{label}' is not an encoding."))),
        }
    };
    let options = c.arg(vm, 1);
    Ok(TextDecoder {
        encoding,
        fatal: conv::member_bool(vm, options, "fatal", false)?,
        ignore_bom: conv::member_bool(vm, options, "ignoreBOM", false)?,
        at: None,
    })
}
/// The decoder behind either of the two interfaces.
fn decoder<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a mut TextDecoder> {
    let v = match vm.host_data::<DecoderStream>(c.this) {
        Some(s) => s.with.into(),
        None => c.this,
    };
    if vm.host_data::<TextDecoder>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn about(vm: &mut Vm, c: &Call) -> Res<Value> {
    let d = decoder(vm, c)?;
    Ok(match c.data {
        0 => {
            let name = d.encoding.name().to_ascii_lowercase();
            vm.new_str(&name)
        }
        1 => Value::bool(d.fatal),
        _ => Value::bool(d.ignore_bom),
    })
}
impl TextDecoder {
    /// `None` when the bytes are wrong and that matters.
    fn decode(&mut self, mut bytes: &[u8], last: bool) -> Option<Text> {
        let mut d = self.at.take().unwrap_or_else(|| {
            if self.ignore_bom {
                self.encoding.new_decoder_without_bom_handling()
            } else {
                self.encoding.new_decoder_with_bom_removal()
            }
        });
        let mut out: Vec<u16> = Vec::new();
        let mut part = vec![0u16; (bytes.len() + 8).min(16 << 10)];
        loop {
            let (full, read, written) = if self.fatal {
                let (r, read, written) =
                    d.decode_to_utf16_without_replacement(bytes, &mut part, last);
                match r {
                    DecoderResult::InputEmpty => (false, read, written),
                    DecoderResult::OutputFull => (true, read, written),
                    DecoderResult::Malformed(..) => return None,
                }
            } else {
                let (r, read, written, _) = d.decode_to_utf16(bytes, &mut part, last);
                (r == CoderResult::OutputFull, read, written)
            };
            out.extend_from_slice(&part[..written]);
            bytes = &bytes[read..];
            if !full {
                break;
            }
        }
        if !last {
            self.at = Some(d);
        }
        Some(Text::from_units(out))
    }
}
fn decode_with(vm: &mut Vm, d: Value, bytes: &[u8], last: bool) -> Res<Text> {
    let Some(d) = vm.host_data_mut::<TextDecoder>(d) else {
        return illegal_this(vm);
    };
    if bytes.is_empty() && !last {
        // The decoder would take the end of these for the end of a character.
        return Ok(Text::from(""));
    }
    match d.decode(bytes, last) {
        Some(t) => Ok(t),
        None => Err(vm.type_error("The bytes are not text in this encoding.")),
    }
}
/// The bytes in a buffer or a view of one.
pub fn source(vm: &mut Vm, v: Value) -> Res<Vec<u8>> {
    let bytes = v
        .as_object()
        .and_then(|o| vm.buffer_bytes(o))
        .map(<[u8]>::to_vec);
    bytes.ok_or_else(|| vm.type_error("The value is not a buffer or a view of one."))
}
fn decode(vm: &mut Vm, c: &Call) -> Res<Value> {
    if vm.host_data::<TextDecoder>(c.this).is_none() {
        return illegal_this(vm);
    }
    let v = c.arg(vm, 0);
    // The bytes are looked at only after the options, which may be a script's.
    if !v.is_undefined() && v.as_object().and_then(|o| vm.buffer_bytes(o)).is_none() {
        source(vm, v)?;
    }
    let options = c.arg(vm, 1);
    let more = conv::member_bool(vm, options, "stream", false)?;
    let bytes = if v.is_undefined() {
        Vec::new()
    } else {
        source(vm, v)?
    };
    let t = decode_with(vm, c.this, &bytes, !more)?;
    Ok(conv::value(vm, &t))
}

// ---- Streams ----

fn end(vm: &mut Vm, c: &Call) -> Res<Value> {
    let ends = match (
        vm.host_data::<DecoderStream>(c.this),
        vm.host_data::<EncoderStream>(c.this),
    ) {
        (Some(s), _) => s.ends,
        (_, Some(s)) => s.0,
        _ => return illegal_this(vm),
    };
    let (readable, writable) = transform::sides(vm, ends);
    Ok(if c.data == 0 { readable } else { writable }.into())
}
fn give_text(vm: &mut Vm, controller: Obj, t: &Text) -> Res<()> {
    if t.is_empty() {
        return Ok(());
    }
    let v = conv::value(vm, t);
    vm.root(v);
    transform::enqueue(vm, controller, v)
}
fn make_decoder_stream(vm: &mut Vm, c: &Call) -> Res<Value> {
    let d = new_decoder(vm, c)?;
    let with = hold(vm, d);
    vm.root(with.into());
    let ends = transform::native(
        vm,
        transform::Transformer::Native {
            state: with.into(),
            transform: |vm, d, chunk, controller| {
                let bytes = source(vm, chunk)?;
                let t = decode_with(vm, d, &bytes, false)?;
                give_text(vm, controller, &t)
            },
            flush: |vm, d, controller| {
                let t = decode_with(vm, d, &[], true)?;
                give_text(vm, controller, &t)
            },
        },
    )?;
    vm.root(ends.into());
    crate::idl::construct(vm, c, &TEXT_DECODER_STREAM, DecoderStream { ends, with })
}
fn give_bytes(vm: &mut Vm, controller: Obj, bytes: Vec<u8>) -> Res<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let chunk = vm.new_bytes(bytes);
    vm.root(chunk.into());
    transform::enqueue(vm, controller, chunk.into())
}
fn make_encoder_stream(vm: &mut Vm, c: &Call) -> Res<Value> {
    let state = hold(vm, Half(None));
    vm.root(state.into());
    let ends = transform::native(
        vm,
        transform::Transformer::Native {
            state: state.into(),
            transform: |vm, state, chunk, controller| {
                let t = conv::text(vm, chunk)?;
                let Some(half) = vm.host_data_mut::<Half>(state) else {
                    return Ok(());
                };
                let mut units: Vec<u16> = half.0.take().into_iter().chain(t.units()).collect();
                if let Some(&u @ 0xd800..=0xdbff) = units.last() {
                    half.0 = Some(u);
                    units.pop();
                }
                give_bytes(
                    vm,
                    controller,
                    String::from_utf16_lossy(&units).into_bytes(),
                )
            },
            flush: |vm, state, controller| {
                let left = vm.host_data_mut::<Half>(state).and_then(|h| h.0.take());
                if left.is_some() {
                    let bytes = char::REPLACEMENT_CHARACTER.to_string().into_bytes();
                    give_bytes(vm, controller, bytes)?;
                }
                Ok(())
            },
        },
    )?;
    vm.root(ends.into());
    crate::idl::construct(vm, c, &TEXT_ENCODER_STREAM, EncoderStream(ends))
}

// ---- Base 64 ----

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let at = |i: usize| u32::from(part.get(i).copied().unwrap_or(0));
        let n = at(0) << 16 | at(1) << 8 | at(2);
        for i in 0..4 {
            out.push(if i <= part.len() {
                DIGITS[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}
/// Reads base 64 as the web does: spaces do not matter and padding need not
/// be there.
pub fn from_base64(units: impl Iterator<Item = u16>) -> Option<Vec<u8>> {
    let mut digits = Vec::new();
    let mut pads = 0;
    for u in units {
        let d = match u8::try_from(u).ok()? {
            b'\t' | b'\n' | 0x0c | b'\r' | b' ' => continue,
            b'=' => {
                pads += 1;
                continue;
            }
            b @ b'A'..=b'Z' => b - b'A',
            b @ b'a'..=b'z' => b - b'a' + 26,
            b @ b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        if pads > 0 {
            return None;
        }
        digits.push(d);
    }
    let odd = digits.len() % 4;
    if odd == 1 || pads > 2 || (pads > 0 && odd + pads != 4) {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() / 4 * 3 + 2);
    for part in digits.chunks(4) {
        let n = (0..4).fold(0u32, |n, i| {
            n << 6 | u32::from(part.get(i).copied().unwrap_or(0))
        });
        out.extend_from_slice(&n.to_be_bytes()[1..part.len()]);
    }
    Some(out)
}
static METHODS: &[Method] = &[
    op("atob", 1, |vm, c| {
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let t = conv::text(vm, v)?;
        match from_base64(t.units()) {
            Some(b) => {
                let t = Text::from_latin1(&b);
                Ok(conv::value(vm, &t))
            }
            None => Err(dom_error(
                vm,
                "InvalidCharacterError",
                "The text is not base 64.",
            )),
        }
    }),
    op("btoa", 1, |vm, c| {
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let t = conv::text(vm, v)?;
        let bytes: Option<Vec<u8>> = t.units().map(|u| u8::try_from(u).ok()).collect();
        match bytes {
            Some(b) => Ok(vm.new_str(&base64(&b))),
            None => Err(dom_error(
                vm,
                "InvalidCharacterError",
                "The text has characters that do not fit into a byte.",
            )),
        }
    }),
];

pub fn install(vm: &mut Vm) {
    for i in [
        &TEXT_ENCODER,
        &TEXT_DECODER,
        &TEXT_ENCODER_STREAM,
        &TEXT_DECODER_STREAM,
    ] {
        crate::idl::install(vm, i);
    }
    let g = vm.global;
    crate::idl::members(vm, g, &[], METHODS);
}

#[cfg(test)]
mod tests {
    use super::{base64, from_base64};
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    #[test]
    fn a_piece_with_nothing_in_it_does_not_cut_a_letter_in_two() {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        let script = "const d = new TextDecoder('big5'), go = (...b) => \
             d.decode(Uint8Array.of(...b), { stream: true }); go(0xfe) + go() + go(0x40)";
        assert_eq!(p.eval(script).as_deref(), Ok("\u{9442}"));
    }

    #[test]
    fn what_is_written_in_base_64_is_read_back() {
        for n in 0..10u8 {
            let bytes: Vec<u8> = (0..n).map(|b| b.wrapping_mul(97)).collect();
            let s = base64(&bytes);
            assert_eq!(s.len() % 4, 0);
            assert_eq!(from_base64(s.encode_utf16()), Some(bytes));
        }
    }
    #[test]
    fn padding_may_be_missing_but_not_wrong() {
        assert_eq!(from_base64("YQ".encode_utf16()), Some(b"a".to_vec()));
        assert_eq!(from_base64(" Y Q = = ".encode_utf16()), Some(b"a".to_vec()));
        assert_eq!(from_base64("YQ=".encode_utf16()), None);
        assert_eq!(from_base64("Y".encode_utf16()), None);
    }
}

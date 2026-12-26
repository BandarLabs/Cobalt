//! The messages of a WebSocket as they travel, seen from the client
//! (RFC 6455, and RFC 7692 for what a server compresses).
//!
//! This is written here and not taken from a crate. What a client needs of
//! the standard is below, and the crate that is commonly used for it brings a
//! random number generator, a logger and a digest that the runtime has already
//! got from elsewhere, does its own handshake, which here has to go through
//! the same checks as every other request, and does not unpack what a server
//! has compressed. Servers that send many small messages of the same shape
//! compress them to a fraction, and a radio is paid by the byte.
//!
//! Nothing is compressed on the way out. A client may always send a message
//! as it is, and what a page says is short.

use kobo_protocol::sockets::MAX_HEARD;
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZFlush, MZStatus};

/// What each side ends a connection with that the other has misused.
pub(crate) const MISUSED: u16 = 1002;
const NOT_TEXT: u16 = 1007;
const TOO_LONG: u16 = 1009;
/// What an end is taken for that gives no code.
pub(crate) const NO_CODE: u16 = 1005;

const CONTINUED: u8 = 0;
pub(crate) const TEXT: u8 = 1;
pub(crate) const BYTES: u8 = 2;
pub(crate) const CLOSE: u8 = 8;
const PING: u8 = 9;
pub(crate) const PONG: u8 = 10;

/// The most that a frame may hold which is not part of a message.
const MAX_CONTROL: usize = 125;

/// What a server has said.
#[derive(Clone, Eq, PartialEq)]
pub(crate) enum Part {
    Text(String),
    Bytes(Vec<u8>),
    /// To be sent back.
    Ping(Vec<u8>),
    Pong,
    Close {
        code: Option<u16>,
        reason: String,
    },
}

/// The frame whose content is arriving.
struct Coming {
    is_last: bool,
    left: usize,
}

/// The message whose frames are arriving.
struct Message {
    is_text: bool,
    is_packed: bool,
    body: Vec<u8>,
}

/// Puts messages together from whatever pieces the connection delivers.
pub(crate) struct Reader {
    wire: Vec<u8>,
    used: usize,
    coming: Option<Coming>,
    message: Option<Message>,
    /// There when the server may compress. What it has sent before is what it
    /// refers back to, so this lives as long as the connection.
    unpacker: Option<Box<InflateState>>,
}

impl Reader {
    /// `may_pack` when the server has been told that it may compress and has
    /// said that it will.
    pub(crate) fn new(may_pack: bool) -> Self {
        Self {
            wire: Vec::new(),
            used: 0,
            coming: None,
            message: None,
            unpacker: may_pack.then(|| InflateState::new_boxed(DataFormat::Raw)),
        }
    }

    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        self.wire.drain(..self.used);
        self.used = 0;
        self.wire.extend_from_slice(bytes);
    }

    fn ready(&self) -> &[u8] {
        &self.wire[self.used..]
    }

    /// The next thing the server has said, or `None` until more has arrived.
    ///
    /// # Errors
    ///
    /// The code to end the connection with, for one that says what it must not.
    pub(crate) fn next(&mut self) -> Result<Option<Part>, u16> {
        loop {
            let Some(coming) = &mut self.coming else {
                match self.begin()? {
                    Some(Begun::Said(part)) => return Ok(Some(part)),
                    Some(Begun::Frame) => continue,
                    None => return Ok(None),
                }
            };
            let message = self.message.as_mut().ok_or(MISUSED)?;
            let there = self.wire.len() - self.used;
            let taken = there.min(coming.left);
            message
                .body
                .extend_from_slice(&self.wire[self.used..self.used + taken]);
            self.used += taken;
            coming.left -= taken;
            if coming.left > 0 {
                return Ok(None);
            }
            let is_last = coming.is_last;
            self.coming = None;
            if is_last {
                return self.finish().map(Some);
            }
        }
    }

    /// Reads the head of a frame, and all of one that is no part of a message.
    fn begin(&mut self) -> Result<Option<Begun>, u16> {
        let ready = self.ready();
        let [first, second, rest @ ..] = ready else {
            return Ok(None);
        };
        let (is_last, is_packed, opcode) = (first & 0x80 != 0, first & 0x40 != 0, first & 0x0f);
        // Nobody has agreed on what the other two bits mean, and only what a
        // client sends is masked.
        if first & 0x30 != 0 || second & 0x80 != 0 {
            return Err(MISUSED);
        }
        let short = usize::from(second & 0x7f);
        let (length, head) = match short {
            126 => match rest.first_chunk::<2>() {
                Some(length) => (usize::from(u16::from_be_bytes(*length)), 4),
                None => return Ok(None),
            },
            127 => match rest.first_chunk::<8>() {
                Some(length) => {
                    let length = u64::from_be_bytes(*length);
                    (usize::try_from(length).map_err(|_| TOO_LONG)?, 10)
                }
                None => return Ok(None),
            },
            short => (short, 2),
        };
        // A length has one way of being written, so that everybody between the
        // two sides sees the frame end in the same place.
        if (head == 4 && length < 126) || (head == 10 && u16::try_from(length).is_ok()) {
            return Err(MISUSED);
        }
        if opcode >= CLOSE {
            if !is_last || is_packed || length > MAX_CONTROL {
                return Err(MISUSED);
            }
            let Some(content) = ready.get(head..head + length) else {
                return Ok(None);
            };
            let part = control(opcode, content)?;
            self.used += head + length;
            return Ok(Some(Begun::Said(part)));
        }
        let before = match (opcode, &self.message) {
            (CONTINUED, Some(message)) if !is_packed => message.body.len(),
            (TEXT | BYTES, None) if !is_packed || self.unpacker.is_some() => 0,
            _ => return Err(MISUSED),
        };
        // Known before it is sent, so nobody waits for what is refused.
        if length > MAX_HEARD - before {
            return Err(TOO_LONG);
        }
        if opcode != CONTINUED {
            self.message = Some(Message {
                is_text: opcode == TEXT,
                is_packed,
                body: Vec::new(),
            });
        }
        self.used += head;
        self.coming = Some(Coming {
            is_last,
            left: length,
        });
        Ok(Some(Begun::Frame))
    }

    fn finish(&mut self) -> Result<Part, u16> {
        let message = self.message.take().ok_or(MISUSED)?;
        let mut body = message.body;
        if message.is_packed {
            body = unpacked(self.unpacker.as_mut().ok_or(MISUSED)?, body)?;
        }
        body.shrink_to_fit();
        if message.is_text {
            String::from_utf8(body).map(Part::Text).or(Err(NOT_TEXT))
        } else {
            Ok(Part::Bytes(body))
        }
    }
}

enum Begun {
    /// The content of a message follows.
    Frame,
    Said(Part),
}

/// Reads a frame that is no part of a message.
fn control(opcode: u8, content: &[u8]) -> Result<Part, u16> {
    match opcode {
        PING => Ok(Part::Ping(content.to_vec())),
        PONG => Ok(Part::Pong),
        CLOSE => {
            let Some((code, reason)) = content.split_first_chunk::<2>() else {
                return if content.is_empty() {
                    Ok(Part::Close {
                        code: None,
                        reason: String::new(),
                    })
                } else {
                    Err(MISUSED)
                };
            };
            let code = u16::from_be_bytes(*code);
            // Those in between are for saying what was missing, and never sent.
            if !matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999) {
                return Err(MISUSED);
            }
            let reason = std::str::from_utf8(reason).map_err(|_| NOT_TEXT)?;
            Ok(Part::Close {
                code: Some(code),
                reason: reason.to_owned(),
            })
        }
        _ => Err(MISUSED),
    }
}

/// Unpacks one message, and never to more than a message may hold.
fn unpacked(unpacker: &mut InflateState, mut packed: Vec<u8>) -> Result<Vec<u8>, u16> {
    // Every message ends with these four bytes, which are therefore not sent.
    packed.extend_from_slice(&[0, 0, 0xff, 0xff]);
    let mut rest = packed.as_slice();
    let mut out = Vec::new();
    let mut piece = vec![0; 16 * 1024];
    loop {
        let step = inflate(unpacker, rest, &mut piece, MZFlush::None);
        rest = &rest[step.bytes_consumed..];
        if step.bytes_written > MAX_HEARD - out.len() {
            return Err(TOO_LONG);
        }
        out.extend_from_slice(&piece[..step.bytes_written]);
        match step.status {
            // The sender has started over, and so does this.
            Ok(MZStatus::StreamEnd) => {
                unpacker.reset(DataFormat::Raw);
                return Ok(out);
            }
            _ if rest.is_empty() && step.bytes_written < piece.len() => return Ok(out),
            Ok(_) if step.bytes_consumed > 0 || step.bytes_written > 0 => {}
            _ => return Err(NOT_TEXT),
        }
    }
}

/// Writes one whole frame. `mask` has to be one that nobody can guess: it
/// keeps a page from choosing what goes over the wire, where something in
/// between could take it for a request.
pub(crate) fn write_frame(out: &mut Vec<u8>, opcode: u8, content: &[u8], mask: [u8; 4]) {
    out.reserve(content.len() + 14);
    out.push(0x80 | opcode);
    match (u8::try_from(content.len()), u16::try_from(content.len())) {
        (Ok(short @ 0..=125), _) => out.push(0x80 | short),
        (_, Ok(length)) => {
            out.push(0x80 | 126);
            out.extend_from_slice(&length.to_be_bytes());
        }
        _ => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(content.len() as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&mask);
    let start = out.len();
    out.extend_from_slice(content);
    for (at, byte) in out[start..].iter_mut().enumerate() {
        *byte ^= mask[at % 4];
    }
}

#[cfg(test)]
mod tests {
    use super::{
        unpacked, write_frame, Part, Reader, BYTES, CLOSE, MISUSED, NOT_TEXT, TEXT, TOO_LONG,
    };
    use kobo_protocol::sockets::MAX_HEARD;
    use miniz_oxide::inflate::stream::InflateState;
    use miniz_oxide::DataFormat;

    fn frame(first: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![first];
        match content.len() {
            length @ 0..=125 => out.push(u8::try_from(length).unwrap()),
            length => {
                out.push(126);
                out.extend_from_slice(&u16::try_from(length).unwrap().to_be_bytes());
            }
        }
        out.extend_from_slice(content);
        out
    }

    fn read(may_pack: bool, bytes: &[u8]) -> Result<Vec<Part>, u16> {
        let mut reader = Reader::new(may_pack);
        reader.feed(bytes);
        let mut parts = Vec::new();
        while let Some(part) = reader.next()? {
            parts.push(part);
        }
        Ok(parts)
    }

    fn is(read: Result<Vec<Part>, u16>, wanted: &[Part]) -> bool {
        read.is_ok_and(|read| read == wanted)
    }

    fn fails(read: &Result<Vec<Part>, u16>, code: u16) -> bool {
        read.as_ref().err() == Some(&code)
    }

    #[test]
    fn a_message_is_the_same_however_it_is_cut_up() {
        let mut bytes = frame(0x01, "Gr\u{fc}".as_bytes());
        // Something else may be said between two parts of a message, and a
        // letter may be cut in two.
        let sharp = "\u{df}".as_bytes();
        bytes.extend(frame(0x00, &sharp[..1]));
        bytes.extend(frame(0x89, b"there?"));
        bytes.extend(frame(0x80, &sharp[1..]));
        bytes.extend(frame(0x82, &[7; 300]));
        bytes.extend(frame(0x8a, b""));
        bytes.extend(frame(0x88, b"\x03\xe8bye"));
        let wanted = [
            Part::Ping(b"there?".to_vec()),
            Part::Text("Gr\u{fc}\u{df}".into()),
            Part::Bytes(vec![7; 300]),
            Part::Pong,
            Part::Close {
                code: Some(1000),
                reason: "bye".into(),
            },
        ];
        assert!(is(read(false, &bytes), &wanted));
        let mut reader = Reader::new(false);
        let mut parts = Vec::new();
        for byte in &bytes {
            reader.feed(&[*byte]);
            while let Some(part) = reader.next().ok().flatten() {
                parts.push(part);
            }
        }
        assert!(parts == wanted);
    }

    #[test]
    fn what_a_server_must_not_send_ends_the_connection() {
        let long = |first: u8, length: u64| {
            let mut out = vec![first, 127];
            out.extend_from_slice(&length.to_be_bytes());
            out
        };
        for (what, code) in [
            (vec![0x91, 0], MISUSED),
            (vec![0xa1, 0], MISUSED),
            // Compressed, though nobody has agreed on it.
            (vec![0xc1, 0], MISUSED),
            (vec![0x83, 0], MISUSED),
            (vec![0x8b, 0], MISUSED),
            // Masked.
            (vec![0x81, 0x80, 0, 0, 0, 0], MISUSED),
            // A continuation of nothing, and a beginning inside a message.
            (frame(0x80, b"x"), MISUSED),
            ([frame(0x01, b"x"), frame(0x81, b"y")].concat(), MISUSED),
            // Cut up, or longer than it may be.
            (vec![0x09, 0], MISUSED),
            (frame(0x89, &[0; 126]), MISUSED),
            // A length written longer than it needs to be.
            (vec![0x82, 126, 0, 5], MISUSED),
            (long(0x82, 65535), MISUSED),
            (vec![0x81, 1, 0xff], NOT_TEXT),
            (frame(0x88, b"\x03"), MISUSED),
            (frame(0x88, b"\x03\xed"), MISUSED),
            (frame(0x88, b"\x03\xe8\xff"), NOT_TEXT),
            (long(0x82, MAX_HEARD as u64 + 1), TOO_LONG),
            (long(0x82, u64::MAX), TOO_LONG),
        ] {
            assert!(fails(&read(false, &what), code), "{what:?}");
        }
    }

    #[test]
    fn a_message_in_many_parts_is_held_to_the_same_length() {
        let mut reader = Reader::new(false);
        reader.feed(&frame(0x02, &vec![0; 60_000]));
        let mut said = 60_000;
        let ended = loop {
            match reader.next() {
                Ok(part) => assert!(part.is_none()),
                Err(code) => break code,
            }
            reader.feed(&frame(0x00, &vec![0; 60_000]));
            said += 60_000;
        };
        assert_eq!(ended, TOO_LONG);
        assert!(said > MAX_HEARD && said < MAX_HEARD + 120_000);
    }

    #[test]
    fn a_compressed_message_may_refer_to_the_one_before() {
        // The two examples of RFC 7692, sections 7.2.3.1 and 7.2.3.2.
        let first = [0xc1, 7, 0xf2, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00];
        let second = [0xc1, 5, 0xf2, 0x00, 0x11, 0x00, 0x00];
        let hello = || Part::Text("Hello".into());
        assert!(is(
            read(true, &[&first[..], &second].concat()),
            &[hello(), hello()]
        ));
        // Cut in two, where only the first part says that it is compressed.
        let parts = [
            &[0x41, 3, 0xf2, 0x48, 0xcd][..],
            &[0x80, 4, 0xc9, 0xc9, 0x07, 0x00],
        ];
        assert!(is(read(true, &parts.concat()), &[hello()]));
        // Not compressed at all, one with nothing in it, and one that ends its
        // stream, after which the next begins anew.
        assert!(is(read(true, &frame(0x81, b"Hello")), &[hello()]));
        assert!(is(read(true, &[0xc1, 1, 0]), &[Part::Text(String::new())]));
        let ending = [0xc1, 8, 0xf3, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x00];
        assert!(is(
            read(true, &[&ending[..], &first].concat()),
            &[hello(), hello()]
        ));
        assert!(read(true, &[0xc1, 2, 0xff, 0xff]).is_err());
    }

    #[test]
    fn a_small_message_that_unpacks_to_an_enormous_one_is_refused() {
        let packed = miniz_oxide::deflate::compress_to_vec(&vec![0; 40 << 20], 9);
        assert!(packed.len() < 100_000);
        let mut unpacker = InflateState::new_boxed(DataFormat::Raw);
        assert_eq!(unpacked(&mut unpacker, packed).err(), Some(TOO_LONG));
        let packed = miniz_oxide::deflate::compress_to_vec(&vec![0; MAX_HEARD], 9);
        let mut unpacker = InflateState::new_boxed(DataFormat::Raw);
        assert_eq!(
            unpacked(&mut unpacker, packed).unwrap().len(),
            MAX_HEARD
        );
    }

    #[test]
    fn noise_is_refused_or_read_but_never_stops_the_reader() {
        let mut seed = 0x1234_5678_u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            u8::try_from(seed & 0xff).unwrap()
        };
        for round in 0..20_000 {
            let mut bytes: Vec<u8> = (0..40).map(|_| noise()).collect();
            // Most of it would end at the first byte otherwise.
            if round % 2 == 0 {
                bytes[0] = [0x81, 0x82, 0xc1, 0x01, 0x88][round / 2 % 5];
                bytes[1] &= 0x1f;
            }
            let _ = read(round % 3 == 0, &bytes);
        }
    }

    #[test]
    fn what_is_sent_is_masked_and_gives_its_length_the_shortest_way() {
        let mask = [1, 2, 3, 4];
        for (length, head) in [(0, 2), (125, 2), (126, 4), (65_535, 4), (65_536, 10)] {
            let mut out = Vec::new();
            write_frame(&mut out, BYTES, &vec![9; length], mask);
            assert_eq!(out.len(), head + 4 + length);
            assert_eq!((out[0], out[1] & 0x80), (0x82, 0x80));
            assert_eq!(out[head..head + 4], mask);
            assert!(out[head + 4..]
                .iter()
                .enumerate()
                .all(|(at, byte)| byte ^ mask[at % 4] == 9));
        }
        let mut out = Vec::new();
        write_frame(&mut out, TEXT, b"ab", [0; 4]);
        write_frame(&mut out, CLOSE, b"", [0; 4]);
        assert_eq!(out, [0x81, 0x82, 0, 0, 0, 0, b'a', b'b', 0x88, 0x80, 0, 0, 0, 0]);
    }
}

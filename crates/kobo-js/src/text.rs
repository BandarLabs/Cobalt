//! The text of a script, which stays for as long as any of its functions.
//!
//! Functions are compiled when they are called first, and any may be asked for
//! its text, so no part of it can go. A large page brings 20 MB of scripts
//! though, most of which nobody looks at again. The text of a script that has
//! not been read for a while is therefore packed, in pieces, so that reading
//! one function again unpacks no more than what is around it.
//!
//! The packing is of the plain kind that replaces what was there before by how
//! far back and how long it was. It leaves scripts at 40 to 50 percent, and a
//! slow machine has it done in little time.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;

/// How much is packed as one.
const PIECE: usize = 32 << 10;
/// A text shorter than this is not worth it.
pub(crate) const LARGE: usize = 2 * PIECE;

pub struct Text {
    len: usize,
    state: RefCell<State>,
    /// The number of collections there had been when it was read last.
    pub(crate) read_at: Cell<u32>,
}

enum State {
    /// With the pieces that have been packed so far.
    Whole(Rc<Box<[u8]>>, Vec<Box<[u8]>>),
    Packed(Vec<Box<[u8]>>),
}

/// The bytes of a text up to some place, at the places they have in the whole.
/// What comes before the part that was asked for may be missing.
pub enum Part {
    Whole(Rc<Box<[u8]>>, usize),
    Made(Vec<u8>),
}
impl Deref for Part {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Part::Whole(text, to) => text.get(..*to).unwrap_or(text),
            Part::Made(text) => text,
        }
    }
}

impl Text {
    pub fn new(text: impl Into<Box<[u8]>>) -> Text {
        let text = text.into();
        Text {
            len: text.len(),
            state: RefCell::new(State::Whole(Rc::new(text), Vec::new())),
            read_at: Cell::new(0),
        }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    /// All of it.
    pub fn whole(&self) -> Part {
        self.part(0, self.len)
    }
    /// What lies between two places.
    pub fn part(&self, from: usize, to: usize) -> Part {
        let to = to.min(self.len);
        match &*self.state.borrow() {
            State::Whole(text, _) => Part::Whole(Rc::clone(text), to),
            State::Packed(pieces) => {
                // The system hands out memory that is all zeros without any
                // cost for the parts that are never looked at.
                let mut text = vec![0; to];
                let first = from.min(to) / PIECE;
                let mut last = Vec::new();
                for (i, piece) in pieces.iter().enumerate().skip(first) {
                    let at = i * PIECE;
                    if at >= to {
                        break;
                    }
                    let size = PIECE.min(self.len - at);
                    if let Some(out) = text.get_mut(at..at + size) {
                        unpack(piece, out);
                    } else if let Some(out) = text.get_mut(at..) {
                        last.resize(size, 0);
                        unpack(piece, &mut last);
                        out.copy_from_slice(&last[..out.len()]);
                    }
                }
                Part::Made(text)
            }
        }
    }
    /// The bytes it takes now.
    pub fn weight(&self) -> usize {
        match &*self.state.borrow() {
            State::Whole(..) => self.len,
            State::Packed(pieces) => pieces.iter().map(|p| p.len() + 16).sum(),
        }
    }
    /// Packs some more of it. True once all of it is.
    pub(crate) fn pack(&self, pieces: usize) -> bool {
        let state = &mut *self.state.borrow_mut();
        let State::Whole(text, done) = state else {
            return true;
        };
        let rest = text.get(done.len() * PIECE..).unwrap_or(&[]);
        for piece in rest.chunks(PIECE).take(pieces) {
            done.push(pack(piece));
        }
        if done.len() * PIECE < self.len {
            return false;
        }
        *state = State::Packed(std::mem::take(done));
        true
    }
    /// Where the lines after the first begin.
    pub fn lines(&self) -> Vec<u32> {
        let text = self.whole();
        let ends = text.iter().enumerate().filter(|t| *t.1 == b'\n');
        ends.map(|(i, _)| i as u32 + 1).collect()
    }
}

/// The shortest repetition that is worth its place.
const SHORTEST: usize = 4;
/// Counts of 15 and more go on in bytes of their own.
const LONG: usize = 15;

/// Each step is a byte with two counts, some bytes as they are, and how far
/// back the bytes after them have been before. The last step has only the
/// first half. A piece that does not get smaller stays as it is.
fn pack(text: &[u8]) -> Box<[u8]> {
    let mut out = Vec::with_capacity(text.len() / 2);
    let mut seen = [0_u16; 4096];
    let four = |at: usize| match text.get(at..at + SHORTEST) {
        Some(&[a, b, c, d]) => Some(u32::from_le_bytes([a, b, c, d])),
        _ => None,
    };
    let (mut at, mut kept) = (0, 0);
    while let Some(word) = four(at) {
        let slot = &mut seen[(word.wrapping_mul(0x9E37_79B1) >> 20) as usize];
        let before = usize::from(std::mem::replace(slot, at as u16));
        if before >= at || four(before) != Some(word) {
            at += 1;
            continue;
        }
        let same = text[before..].iter().zip(&text[at..]);
        let long = same.take_while(|(a, b)| a == b).count();
        step(&mut out, &text[kept..at], long - SHORTEST);
        out.extend_from_slice(&((at - before) as u16).to_le_bytes());
        count(&mut out, long - SHORTEST);
        at += long;
        kept = at;
    }
    step(&mut out, &text[kept..], 0);
    if out.len() >= text.len() {
        return text.into();
    }
    out.into()
}
fn step(out: &mut Vec<u8>, bytes: &[u8], long: usize) {
    out.push((bytes.len().min(LONG) << 4 | long.min(LONG)) as u8);
    count(out, bytes.len());
    out.extend_from_slice(bytes);
}
fn count(out: &mut Vec<u8>, n: usize) {
    if let Some(mut more) = n.checked_sub(LONG) {
        while more >= 255 {
            out.push(255);
            more -= 255;
        }
        out.push(more as u8);
    }
}

/// Undoes [`pack`]. `out` is as long as the piece was.
fn unpack(mut from: &[u8], out: &mut [u8]) {
    if from.len() == out.len() {
        out.copy_from_slice(from);
        return;
    }
    let mut at = 0;
    while let Some((&counts, rest)) = from.split_first() {
        from = rest;
        let bytes = whole_count(usize::from(counts >> 4), &mut from);
        let Some((bytes, rest)) = from.split_at_checked(bytes) else {
            return;
        };
        let Some(place) = out.get_mut(at..at + bytes.len()) else {
            return;
        };
        place.copy_from_slice(bytes);
        at += bytes.len();
        let Some((&[low, high], rest)) = rest.split_first_chunk() else {
            return;
        };
        from = rest;
        let back = usize::from(u16::from_le_bytes([low, high]));
        let long = whole_count(usize::from(counts) & LONG, &mut from) + SHORTEST;
        let Some(before) = at.checked_sub(back) else {
            return;
        };
        if at + long > out.len() || back == 0 {
            return;
        }
        if back >= long {
            out.copy_within(before..before + long, at);
        } else {
            // It repeats what it is about to write.
            for i in 0..long {
                out[at + i] = out[before + i];
            }
        }
        at += long;
    }
}
#[inline(always)]
fn whole_count(n: usize, from: &mut &[u8]) -> usize {
    let mut n = n;
    if n == LONG {
        while let Some((&more, rest)) = from.split_first() {
            *from = rest;
            n += usize::from(more);
            if more != 255 {
                break;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(text: &[u8]) {
        let packed = pack(text);
        assert!(packed.len() <= text.len());
        let mut out = vec![0; text.len()];
        unpack(&packed, &mut out);
        assert!(out == text, "{} bytes", text.len());
    }

    #[test]
    fn what_was_packed_comes_out_as_it_was() {
        let code = include_bytes!("text.rs");
        for n in (0..70).chain([300, 1000, code.len()]) {
            same(&code[..n]);
        }
        for n in [1, 4, 5, 18, 19, 20, 273, 274, 275, 529, 5000, PIECE] {
            same(&vec![b'a'; n]);
            same(&b"abc".repeat(n)[..n]);
        }
        // Bytes without any order, with repetitions of all lengths between.
        let mut x = 1_u32;
        let mut mixed = Vec::new();
        while mixed.len() < PIECE {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (x >> 24) as usize;
            if x & 1 << 20 == 0 || mixed.len() < 600 {
                mixed.extend((0..n).map(|i| (x >> (i % 24)) as u8));
            } else {
                let from = mixed.len() - 300 - n;
                mixed.extend_from_within(from..from + n);
            }
        }
        same(&mixed[..PIECE]);
    }

    #[test]
    fn any_part_of_a_packed_text_can_be_read() {
        let code = include_bytes!("text.rs").repeat(12);
        let text = Text::new(code.clone());
        assert!(!text.pack(1));
        assert_eq!(text.weight(), code.len());
        while !text.pack(1) {}
        assert!(text.weight() < code.len() * 2 / 3);
        assert!(*text.whole() == *code);
        let ends = [
            0,
            1,
            500,
            PIECE - 1,
            PIECE,
            PIECE + 1,
            2 * PIECE + 7,
            code.len(),
        ];
        for (i, &from) in ends.iter().enumerate() {
            for &to in &ends[i..] {
                let part = text.part(from, to);
                assert_eq!(part.len(), to);
                assert!(part[from..] == code[from..to], "{from} to {to}");
            }
        }
        assert_eq!(text.lines(), Text::new(code).lines());
    }

    #[test]
    fn scripts_go_on_as_before_when_their_text_is_packed_while_the_page_rests() {
        use crate::{Limits, Script, Vm};
        let mut script = String::new();
        for i in 0..5000 {
            script += &format!("function f{i}(a) {{ return a + {i}; }} // \u{e9}\n");
        }
        script += "function bad() {\n  null.x; }";
        let mut vm = Vm::new(Limits::default());
        assert!(vm.eval_part(Script::new(script.as_str(), "a")).is_ok());
        assert!(!vm.pack_scripts(), "it has only just been read");
        vm.collect_garbage();
        vm.set_pulse(Some(Rc::new(|| true)));
        assert!(!vm.pack_scripts(), "the program wants something else");
        vm.set_pulse(None);
        let before = vm.heap.code;
        let mut times = 0;
        while vm.pack_scripts() {
            times += 1;
        }
        assert_eq!(times, script.len().div_ceil(PIECE));
        assert!(vm.heap.code + script.len() / 2 < before);
        let mut eval = |text: &str| match vm.eval_script(text, "b") {
            Ok(v) => vm.describe(v),
            Err(t) => vm.describe(t.value()),
        };
        assert_eq!(eval("f0(1) + f2500(1) + f4999(1)"), "7502");
        let text = eval("String(f3000)");
        assert!(
            text.contains("function f3000(a) { return a + 3000; }"),
            "{text}"
        );
        let stack = eval("try { bad() } catch (e) { e.stack }");
        assert!(stack.contains("a:5002"), "{stack}");
    }
}

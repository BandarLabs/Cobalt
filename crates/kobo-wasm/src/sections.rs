//! Changes a module in its own format, section by section.

/// What the memories of the module itself are asked for as.
pub const OWN: &str = "\0own";
/// The name that its first function has among its exports.
pub const START: &str = "\0start";

/// A module that is ready to be compiled.
#[derive(Debug, Default, PartialEq)]
pub struct Module {
    pub bytes: Vec<u8>,
    pub starts: bool,
    /// The names of what it gives, in their order. The interpreter has them in
    /// an order of its own.
    pub exports: Vec<String>,
    /// Function indices in export order, excluding other kinds of export.
    pub function_indices: Vec<u32>,
}

const CUSTOM: u8 = 0;
const TYPE: u8 = 1;
const IMPORT: u8 = 2;
const MEMORY: u8 = 5;
const EXPORT: u8 = 7;
const START_AT: u8 = 8;
const TAG: u8 = 13;

pub(crate) struct Reader<'a>(pub(crate) &'a [u8]);
impl<'a> Reader<'a> {
    pub(crate) fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }
    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = (self.0.get(..n)?, self.0.get(n..)?);
        self.0 = b;
        Some(a)
    }
    fn number(&mut self) -> Option<u64> {
        let mut n = 0;
        for i in 0..10 {
            let b = self.byte()?;
            n |= u64::from(b & 0x7f) << (i * 7).min(63);
            if b < 0x80 {
                return Some(n);
            }
        }
        None
    }
    pub(crate) fn count(&mut self) -> Option<usize> {
        usize::try_from(self.number()?).ok()
    }
    fn name(&mut self) -> Option<&'a str> {
        let n = self.count()?;
        std::str::from_utf8(self.take(n)?).ok()
    }
}
fn number(out: &mut Vec<u8>, mut n: usize) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}
fn name(out: &mut Vec<u8>, s: &str) {
    number(out, s.len());
    out.extend(s.as_bytes());
}
/// A section with some entries after those that it has.
fn longer(id: u8, old: Option<&[u8]>, more: &[Vec<u8>]) -> Option<Vec<u8>> {
    let mut old = Reader(old.unwrap_or(&[0]));
    let mut own = Vec::new();
    number(&mut own, old.count()? + more.len());
    own.extend(old.0);
    more.iter().for_each(|m| own.extend(m));
    let mut out = vec![id];
    number(&mut out, own.len());
    out.extend(own);
    Some(out)
}

impl Module {
    /// Reads the bytes of a module. `None` if they are none, which is for the
    /// interpreter to say with reasons.
    pub fn read(bytes: &[u8]) -> Option<Module> {
        let mut r = Reader(bytes);
        let head = r.take(8)?;
        let mut all: Vec<(u8, &[u8], &[u8])> = Vec::new();
        while !r.0.is_empty() {
            let from = r.0;
            let id = r.byte()?;
            let n = r.count()?;
            let own = r.take(n)?;
            all.push((id, own, &from[..from.len() - r.0.len()]));
        }
        let find = |id: u8| all.iter().find(|s| s.0 == id).map(|s| s.1);
        let mut asked = Vec::new();
        if let Some(own) = find(MEMORY) {
            let mut r = Reader(own);
            for n in 0..r.count()? {
                let from = r.0;
                let flags = r.byte()?;
                r.number()?;
                if flags & 1 != 0 {
                    r.number()?;
                }
                if flags & 8 != 0 {
                    r.number()?;
                }
                let mut one = Vec::new();
                name(&mut one, OWN);
                name(&mut one, &n.to_string());
                one.push(2);
                one.extend(&from[..from.len() - r.0.len()]);
                asked.push(one);
            }
        }
        let mut exports = Vec::new();
        let mut function_indices = Vec::new();
        if let Some(own) = find(EXPORT) {
            let mut r = Reader(own);
            for _ in 0..r.count()? {
                exports.push(r.name()?.to_owned());
                let kind = r.byte()?;
                let index = r.number()?;
                if kind == 0 {
                    function_indices.push(u32::try_from(index).ok()?);
                }
            }
        }
        let mut given = Vec::new();
        if let Some(own) = find(START_AT) {
            let mut one = Vec::new();
            name(&mut one, START);
            one.push(0);
            one.extend(own);
            given.push(one);
        }
        let mut out = head.to_vec();
        let mut is_asked = asked.is_empty();
        let mut is_given = given.is_empty();
        for (id, own, whole) in &all {
            // They stand in this order, and one that is missing comes before
            // the first that would follow it.
            if !is_asked && ![CUSTOM, TYPE].contains(id) {
                let old = (*id == IMPORT).then_some(*own);
                out.extend(longer(IMPORT, old, &asked)?);
                is_asked = true;
                if old.is_some() {
                    continue;
                }
            }
            if !is_given && ![CUSTOM, TYPE, IMPORT, 3, 4, MEMORY, 6, TAG].contains(id) {
                let old = (*id == EXPORT).then_some(*own);
                out.extend(longer(EXPORT, old, &given)?);
                is_given = true;
                if old.is_some() {
                    continue;
                }
            }
            if ![MEMORY, START_AT].contains(id) {
                out.extend(*whole);
            }
        }
        Some(Module {
            bytes: out,
            starts: !given.is_empty(),
            exports,
            function_indices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Room;
    use std::rc::Rc;
    use wasmi::{Engine, Extern, Instance, Store, Val};

    /// `(module (memory (export "m") 1 3) (start $s)
    ///   (func $s (i32.store (i32.const 8) (i32.const 77)))
    ///   (func (export "g") (result i32) (memory.grow (i32.const 1))))`
    const BYTES: &[u8] = &[
        0, 97, 115, 109, 1, 0, 0, 0, 1, 8, 2, 96, 0, 0, 96, 0, 1, 127, 3, 3, 2, 0, 1, 5, 4, 1, 1,
        1, 3, 7, 9, 2, 1, 109, 2, 0, 1, 103, 0, 1, 8, 1, 0, 10, 19, 2, 10, 0, 65, 8, 65, 205, 0,
        54, 2, 0, 11, 6, 0, 65, 1, 64, 0, 11,
    ];
    #[derive(Default)]
    struct Kept(Vec<Rc<Room>>);
    impl AsMut<Vec<Rc<Room>>> for Kept {
        fn as_mut(&mut self) -> &mut Vec<Rc<Room>> {
            &mut self.0
        }
    }

    #[test]
    fn a_module_works_on_memory_that_is_given_to_it() {
        let m = Module::read(BYTES).expect("a module");
        assert!(m.starts);
        assert_eq!(m.exports, ["m", "g"]);
        assert_eq!(m.function_indices, [1]);
        let engine = Engine::default();
        let compiled = wasmi::Module::new(&engine, &m.bytes).expect("still a module");
        let ask = compiled.imports().next().expect("its memory");
        assert_eq!((ask.module(), ask.name()), (OWN, "0"));
        let ty = *ask.ty().memory().expect("a memory");
        let mut store = Store::new(&engine, Kept::default());
        let (memory, room) = Room::memory(&mut store, ty, 1 << 30).expect("there is room");
        let i = Instance::new(&mut store, &compiled, &[Extern::Memory(memory)]).expect("it fits");
        // Nothing has run by itself.
        assert_eq!((room.len(), room.bytes()[8]), (1 << 16, 0));
        let start = i.get_func(&store, START).expect("the first function");
        start.call(&mut store, &[], &mut []).expect("it runs");
        assert_eq!(room.bytes()[8], 77);
        let grow = i.get_func(&store, "g").expect("a function");
        let mut out = [Val::I32(0)];
        for expected in [1, 2, -1] {
            grow.call(&mut store, &[], &mut out).expect("it runs");
            assert_eq!(out[0].i32(), Some(expected));
        }
        assert!(room.is_now(memory.data_size(&store)));
        assert_eq!(room.len(), 3 << 16);
        room.bytes_mut()[9] = 1;
        assert_eq!(memory.data(&store)[8..10], [77, 1]);
        // The bytes outlive the store if somebody still has them.
        drop(store);
        assert_eq!(room.bytes()[8..10], [77, 1]);
    }
    #[test]
    fn what_is_no_module_or_is_cut_off_is_none() {
        assert!(Module::read(b"").is_none());
        for n in 9..BYTES.len() {
            // Between two sections it is a shorter module.
            if let Some(m) = Module::read(&BYTES[..n]) {
                assert!(!m.starts || n >= 43, "{n}");
            }
        }
    }
}

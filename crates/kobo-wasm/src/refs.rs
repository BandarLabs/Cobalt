//! References of the newer kinds, carried as one that the interpreter knows.
//!
//! `anyref` holds anything that `externref` does, and `eqref` what of that two
//! can be told apart by: numbers that fit in 31 bits, and objects that modules
//! make themselves. The interpreter knows neither. A module that only takes
//! such references, keeps them and hands them on does nothing with them that it
//! could not do with an `externref`, so there they can go by that name.
//!
//! What they really are is not lost. The module is checked as it was written,
//! so that one which mixes them up is still no module, and a [`Sign`] says what
//! each function takes and gives, for whoever hands it values from outside.
//!
//! All else of that proposal is left to the interpreter to refuse: objects with
//! fields, arrays, and the instructions for them. So are tables and variables
//! with such references, as nothing would say what they hold.

use crate::sections::Reader;
use std::rc::Rc;
use wasmparser::{
    AbstractHeapType, BlockType, HeapType, Operator, Parser, Payload, RefType, TypeRef, ValType,
    Validator, WasmFeatures,
};

/// A kind of reference that the interpreter has under another name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ref {
    Any,
    Eq,
}
/// What a function takes and gives, where that is not as the interpreter says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sign {
    pub params: Box<[Option<Ref>]>,
    pub results: Box<[Option<Ref>]>,
}
impl Sign {
    fn is_plain(&self) -> bool {
        !self.params.iter().chain(&self.results).any(Option::is_some)
    }
}
/// A module that the interpreter can read.
#[derive(Debug, PartialEq)]
pub struct Carried {
    pub bytes: Vec<u8>,
    /// By the numbers of the functions, those that it asks for first. `None`
    /// for one that is as the interpreter says.
    pub signs: Vec<Option<Rc<Sign>>>,
}

const FUNC: u8 = 0x60;
const ANY: u8 = 0x6e;
const EQ: u8 = 0x6d;
const EXTERN: u8 = 0x6f;
/// These begin a type that is longer than one byte.
const LONG: [u8; 2] = [0x63, 0x64];

fn named(byte: u8) -> Option<Ref> {
    match byte {
        ANY => Some(Ref::Any),
        EQ => Some(Ref::Eq),
        _ => None,
    }
}

/// What the interpreter knows, and the references that it does not.
fn language() -> WasmFeatures {
    WasmFeatures::WASM2
        | WasmFeatures::RELAXED_SIMD
        | WasmFeatures::MULTI_MEMORY
        | WasmFeatures::TAIL_CALL
        | WasmFeatures::EXTENDED_CONST
        | WasmFeatures::FUNCTION_REFERENCES
        | WasmFeatures::GC
}

/// Names such references as the interpreter does. `None` if a module has none
/// of them, or something else that stands in the way.
pub fn carried(bytes: &[u8]) -> Option<Carried> {
    Validator::new_with_features(language())
        .validate_all(bytes)
        .ok()?;
    let mut out = bytes.to_vec();
    let mut types = Vec::new();
    let mut signs = Vec::new();
    for part in Parser::new(0).parse_all(bytes) {
        match part.ok()? {
            Payload::TypeSection(s) => {
                let at = s.original_position()..s.range().end;
                types = signs_of(out.get_mut(at)?, s.count())?;
            }
            Payload::ImportSection(s) => {
                for one in s {
                    match one.ok()?.ty {
                        TypeRef::Func(n) => signs.push(types.get(n as usize)?.clone()),
                        TypeRef::Memory(_) => {}
                        _ => return None,
                    }
                }
            }
            Payload::FunctionSection(s) => {
                for n in s {
                    signs.push(types.get(n.ok()? as usize)?.clone());
                }
            }
            Payload::CodeSectionEntry(body) => {
                let mut locals = body.get_locals_reader().ok()?;
                for _ in 0..locals.get_count() {
                    let (_, ty) = locals.read().ok()?;
                    rename(&mut out, ty, locals.original_position() - 1)?;
                }
                for one in body.get_operators_reader().ok()?.into_iter_with_offsets() {
                    let (o, at) = one.ok()?;
                    match o {
                        Operator::Block { blockty: b }
                        | Operator::Loop { blockty: b }
                        | Operator::If { blockty: b } => {
                            if let BlockType::Type(ty) = b {
                                rename(&mut out, ty, at + 1)?;
                            }
                        }
                        Operator::RefNull {
                            hty:
                                HeapType::Abstract {
                                    shared: false,
                                    ty: AbstractHeapType::Any | AbstractHeapType::Eq,
                                },
                        } => put(&mut out, at + 1)?,
                        Operator::TypedSelect { ty } => {
                            // There is a number before it. It is always one,
                            // but may be written with more bytes than it needs.
                            let more = bytes.get(at + 1..)?.iter().position(|b| b & 0x80 == 0)?;
                            rename(&mut out, ty, at + 2 + more)?;
                        }
                        _ => {}
                    }
                }
            }
            // What is in these, and the functions that they let out of the
            // module, would be seen elsewhere without a sign.
            Payload::TableSection(_)
            | Payload::GlobalSection(_)
            | Payload::ElementSection(_)
            | Payload::TagSection(_) => return None,
            _ => {}
        }
    }
    (out != bytes).then_some(Carried { bytes: out, signs })
}
/// Names a type at some place as the interpreter does.
fn rename(out: &mut [u8], ty: ValType, at: usize) -> Option<()> {
    match ty {
        ValType::Ref(RefType::ANYREF | RefType::EQREF) => put(out, at),
        _ => Some(()),
    }
}
fn put(out: &mut [u8], at: usize) -> Option<()> {
    let byte = out.get_mut(at)?;
    // One that was written in a longer way has something else there.
    named(*byte)?;
    *byte = EXTERN;
    Some(())
}
/// Renames what functions take and give. Two kinds of function may be the same
/// after that. Only a call through a table would tell them apart, and a module
/// with one of those is not taken.
fn signs_of(own: &mut [u8], count: u32) -> Option<Vec<Option<Rc<Sign>>>> {
    let before = own.to_vec();
    let mut r = Reader(&before);
    let mut all = Vec::new();
    for _ in 0..count {
        if r.byte()? != FUNC {
            return None;
        }
        let mut list = || {
            let n = r.count()?;
            let at = before.len() - r.0.len();
            let types = r.take(n)?;
            if types.iter().any(|t| LONG.contains(t)) {
                return None;
            }
            for (i, _) in types.iter().enumerate().filter(|t| named(*t.1).is_some()) {
                own[at + i] = EXTERN;
            }
            Some(types.iter().map(|t| named(*t)).collect())
        };
        let (params, results) = (list()?, list()?);
        let sign = Sign { params, results };
        all.push((!sign.is_plain()).then(|| Rc::new(sign)));
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmi::{Engine, Module};

    /// A module of sections, each with its number.
    fn module(sections: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = b"\0asm\x01\0\0\0".to_vec();
        for (id, own) in sections {
            out.extend([*id, own.len() as u8]);
            out.extend(*own);
        }
        out
    }
    /// One function of the first type, with this in it.
    fn function(types: &[u8], body: &[u8]) -> Vec<u8> {
        let mut code = vec![1, body.len() as u8 + 1];
        code.extend(body);
        code.push(0x0b);
        module(&[(1, types), (3, &[1, 0]), (10, &code)])
    }

    #[test]
    fn references_in_every_place_of_a_function_go_by_the_name_that_is_known() {
        // (func (param anyref eqref) (result anyref) (local eqref)
        //   (block (result anyref) (ref.null eq))
        //   (select (result anyref) (local.get 0) (local.get 1) (i32.const 1))
        //   drop)
        let types = [1, FUNC, 2, ANY, EQ, 1, ANY];
        let body = [
            1, 1, EQ, 0x02, ANY, 0xd0, EQ, 0x0b, 0x20, 0, 0x20, 1, 0x41, 1, 0x1c, 1, ANY, 0x1a,
        ];
        let bytes = function(&types, &body);
        let engine = Engine::default();
        assert!(Module::new(&engine, &bytes).is_err(), "it knows them now");
        let c = carried(&bytes).expect("it can be carried");
        Module::new(&engine, &c.bytes).expect("a module that it knows");
        assert_eq!(c.bytes.len(), bytes.len());
        let sign = Sign {
            params: [Some(Ref::Any), Some(Ref::Eq)].into(),
            results: [Some(Ref::Any)].into(),
        };
        assert_eq!(c.signs, [Some(Rc::new(sign))]);
    }
    #[test]
    fn a_choice_between_references_may_be_written_with_more_bytes_than_it_needs() {
        // (select (result anyref) (local.get 0) (local.get 0) (i32.const 1)),
        // with the one before the type written as 81 00 and as 81 80 00.
        for one in [&[1][..], &[0x81, 0], &[0x81, 0x80, 0]] {
            let mut body = vec![0, 0x20, 0, 0x20, 0, 0x41, 1, 0x1c];
            body.extend(one);
            body.push(ANY);
            let bytes = function(&[1, FUNC, 1, ANY, 1, ANY], &body);
            let c = carried(&bytes).expect("it can be carried");
            Module::new(&Engine::default(), &c.bytes).expect("a module that it knows");
        }
    }
    #[test]
    fn numbers_that_look_like_a_reference_stay_as_they_are() {
        // (func (param i32 anyref) (result i32)
        //   (i32.add (i32.const 0x6e - 0x80) (i32.const 0x6d - 0x80)))
        let types = [1, FUNC, 2, 0x7f, ANY, 1, 0x7f];
        let bytes = function(&types, &[0, 0x41, ANY, 0x41, EQ, 0x6a]);
        let c = carried(&bytes).expect("it can be carried");
        let changed: Vec<_> = (0..bytes.len())
            .filter(|i| bytes[*i] != c.bytes[*i])
            .collect();
        assert_eq!(changed, [14], "only the type is another");
    }
    #[test]
    fn what_mixes_them_up_or_needs_more_than_their_names_is_left_alone() {
        const WIDE: u8 = EXTERN;
        let none = |bytes: Vec<u8>, why: &str| assert_eq!(carried(&bytes), None, "{why}");
        none(function(&[1, FUNC, 0, 0], &[0]), "nothing to rename");
        none(Vec::new(), "no module");
        none(
            function(&[1, FUNC, 1, WIDE, 1, ANY], &[0, 0x20, 0]),
            "an externref is no anyref",
        );
        none(
            function(&[1, FUNC, 1, ANY, 1, EQ], &[0, 0x20, 0]),
            "not every anyref is an eqref",
        );
        // The other way around it is.
        assert!(carried(&function(&[1, FUNC, 1, EQ, 1, ANY], &[0, 0x20, 0])).is_some());
        // A call through a table asks what kind of function is there.
        let types = [2, FUNC, 1, ANY, 0, FUNC, 1, WIDE, 0];
        let code = [1, 2, 0, 0x0b];
        let bare: &[(u8, &[u8])] = &[(1, &types), (3, &[1, 0]), (10, &code)];
        assert!(carried(&module(bare)).is_some());
        let held: &[(u8, &[u8])] = &[bare[0], bare[1], (4, &[1, 0x70, 0, 1]), bare[2]];
        none(module(held), "one that has a table");
        // To compare two of them is not known, and the interpreter says so.
        let c = carried(&function(
            &[1, FUNC, 2, EQ, EQ, 1, 0x7f],
            &[0, 0x20, 0, 0x20, 1, 0xd3],
        ));
        assert!(Module::new(&Engine::default(), c.expect("only names").bytes).is_err());
    }
}

//! Values with `var()` in them, as the pieces they are made of: text, and
//! what is to be put in between.

use super::lists::{self, List};
use super::{Style, STYLE_VALUE};
use crate::conv;
use crate::css::fill::Built;
use crate::css::grammar::DEEPEST;
use crate::css::value::close_of;
use crate::idl::{illegal_this, new_object, ro, rw, Interface, INTERFACE};
use kobo_dom::token::Token;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Res, Value, Vm};
use std::any::Any;

pub static UNPARSED: Interface = Interface {
    name: "CSSUnparsedValue",
    parent: Some(&STYLE_VALUE),
    make: Some((1, |vm, c| {
        let v = c.arg(vm, 0);
        let mut all = Vec::new();
        conv::each(vm, v, |vm, v| {
            let piece = piece(vm, v)?;
            all.push(vm.root(piece));
            Ok(())
        })?;
        lists::construct(vm, c, &UNPARSED, List::Pieces, all)
    })),
    attrs: &[ro("length", |vm, c| lists::length(vm, c, List::Pieces))],
    setup: Some(crate::lists::iterable),
    ..INTERFACE
};
pub static VARIABLE: Interface = Interface {
    name: "CSSVariableReferenceValue",
    make: Some((1, |vm, c| {
        let v = c.arg(vm, 0);
        let name = variable_name(vm, v)?;
        let fallback = match c.arg(vm, 1) {
            v if v.is_nullish() => Value::NULL,
            v if lists::items(vm, v, List::Pieces).is_some() => v,
            _ => return Err(vm.type_error("The fallback is not of type 'CSSUnparsedValue'.")),
        };
        crate::idl::construct(vm, c, &VARIABLE, Variable { name, fallback })
    })),
    attrs: &[
        rw(
            "variable",
            |vm, c| {
                let name = this(vm, c)?.name.clone();
                Ok(vm.new_str(&name))
            },
            |vm, c| {
                this(vm, c)?;
                let v = c.arg(vm, 0);
                let name = variable_name(vm, v)?;
                if let Some(v) = vm.host_data_mut::<Variable>(c.this) {
                    v.name = name;
                }
                Ok(Value::UNDEFINED)
            },
        ),
        ro("fallback", |vm, c| Ok(this(vm, c)?.fallback)),
    ],
    ..INTERFACE
};
struct Variable {
    name: String,
    /// A `CSSUnparsedValue`, or null.
    fallback: Value,
}
impl HostData for Variable {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.fallback);
    }
}
fn this<'v>(vm: &'v mut Vm, c: &Call) -> Res<&'v Variable> {
    if vm.host_data::<Variable>(c.this).is_none() {
        return illegal_this(vm);
    }
    // Looked up twice, for the borrow of the first look would last too long.
    Ok(vm.host_data::<Variable>(c.this).expect("it was there"))
}
fn variable_name(vm: &mut Vm, v: Value) -> Res<String> {
    let name = conv::usv(vm, v)?.to_str();
    if name.starts_with("--") && name.len() > 2 {
        return Ok(name);
    }
    Err(vm.type_error("The name of a custom property begins with two dashes."))
}
/// What a script puts among the pieces: a reference, or anything as text.
pub fn piece(vm: &mut Vm, v: Value) -> Res<Value> {
    if vm.host_data::<Variable>(v).is_some() {
        return Ok(v);
    }
    let text = conv::usv(vm, v)?;
    Ok(conv::value(vm, &text))
}

/// Pieces longer than this together are not written out.
const LONGEST: usize = 1 << 20;

/// The pieces as one text again. A value may have been put into itself.
pub fn text(vm: &mut Vm, items: &[Value]) -> Res<String> {
    let mut left = LONGEST;
    write(vm, items, 0, &mut left)
}
fn write(vm: &mut Vm, items: &[Value], depth: usize, left: &mut usize) -> Res<String> {
    let mut out = Built::default();
    for &v in items {
        let part = match vm.host_data::<Variable>(v) {
            None => conv::text(vm, v)?.to_str(),
            Some(r) => {
                let (name, fallback) = (r.name.clone(), r.fallback);
                match lists::items(vm, fallback, List::Pieces) {
                    None => format!("var({name})"),
                    Some(_) if depth > DEEPEST => {
                        return Err(vm.type_error("The value goes too deep."));
                    }
                    Some(rest) => {
                        let rest = write(vm, &rest, depth + 1, left)?;
                        format!("var({name},{rest})")
                    }
                }
            }
        };
        match left.checked_sub(part.len() + 1) {
            Some(n) => *left = n,
            None => return Err(vm.range_error("The value is too long.")),
        }
        out.add(&part, &kobo_dom::token::all(&part));
    }
    Ok(out.text)
}

/// A piece of a value before any script has it.
#[derive(Clone, PartialEq, Debug)]
pub enum Piece {
    Text(String),
    Var(String, Option<Vec<Piece>>),
}
/// Takes a value apart at its `var()`.
pub fn apart(text: &str) -> Vec<Piece> {
    apart_at(text, 0)
}
fn apart_at(text: &str, depth: usize) -> Vec<Piece> {
    let toks = kobo_dom::token::all(text);
    let mut out = Vec::new();
    let (mut done, mut i) = (0, 0);
    while i < toks.len() {
        let at = i;
        i += 1;
        let is_var = matches!(&toks[at].t, Token::Function(f) if f.eq_ignore_ascii_case("var"));
        if !is_var || depth > DEEPEST {
            continue;
        }
        let end = close_of(&toks, at);
        let inner = &toks[i..end.max(i)];
        let mut rest = inner.iter().filter(|t| t.t != Token::White);
        let Some(Token::Ident(name)) = rest.next().map(|t| &t.t) else {
            continue;
        };
        let to = toks.get(end).map_or(text.len(), |t| t.from);
        let fallback = match rest.next() {
            None => None,
            Some(t) if t.t == Token::Comma => Some(apart_at(&text[t.to..to], depth + 1)),
            Some(_) => continue,
        };
        if !name.starts_with("--") {
            continue;
        }
        if done < toks[at].from {
            out.push(Piece::Text(text[done..toks[at].from].into()));
        }
        out.push(Piece::Var(name.to_string(), fallback));
        done = toks.get(end).map_or(text.len(), |t| t.to);
        i = end + 1;
    }
    if done < text.len() {
        out.push(Piece::Text(text[done..].into()));
    }
    out
}
/// The objects for the pieces of a value.
pub fn object(vm: &mut Vm, pieces: Vec<Piece>) -> Value {
    let mut all = Vec::new();
    for p in pieces {
        let v = match p {
            Piece::Text(t) => vm.new_str(&t),
            Piece::Var(name, fallback) => {
                let fallback = match fallback {
                    Some(f) => object(vm, f),
                    None => Value::NULL,
                };
                new_object(vm, &VARIABLE, Variable { name, fallback }).into()
            }
        };
        all.push(vm.root(v));
    }
    lists::make(vm, &UNPARSED, List::Pieces, all).into()
}
/// The text of a value that is one of these.
pub fn text_of(vm: &mut Vm, v: Value) -> Option<Res<Style>> {
    let items = lists::items(vm, v, List::Pieces)?;
    Some(text(vm, &items).map(Style::unparsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_comes_apart_at_what_is_put_in_later() {
        let var = |n: &str, f| Piece::Var(n.into(), f);
        let text = |t: &str| Piece::Text(t.into());
        assert_eq!(apart("auto"), [text("auto")]);
        assert_eq!(apart(""), []);
        assert_eq!(
            apart("calc(1px + var(--a, 2em) )"),
            [
                text("calc(1px + "),
                var("--a", Some(vec![text(" 2em")])),
                text(" )")
            ]
        );
        assert_eq!(
            apart("var(--a,var( --b ))"),
            [var("--a", Some(vec![var("--b", None)]))]
        );
        assert_eq!(apart("var(--a"), [var("--a", None)]);
        assert_eq!(
            apart("var(var(--a))"),
            [text("var("), var("--a", None), text(")")]
        );
        assert_eq!(apart("var()"), [text("var()")]);
    }
}

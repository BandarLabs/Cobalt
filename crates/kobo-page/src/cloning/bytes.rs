//! A message as bytes, for what outlives the page and to keep many of them in
//! little room: a [`Message`] itself writes down every name anew in a place of
//! its own.

use super::{Item, Message, Packed, Val, ERRORS};
use crate::blob::{Blob, Bytes};
use crate::files::Sent;
use crate::matrix::Shape;
use kobo_dom::Text;
use kobo_js::atom::View;
use kobo_js::bigint::BigInt;
use kobo_js::data::{ElemKind, ErrorData};
use std::rc::Rc;

/// Writes numbers, texts and lists of bytes one after another.
#[derive(Default)]
pub struct Out(pub Vec<u8>);
impl Out {
    pub fn byte(&mut self, b: u8) {
        self.0.push(b);
    }
    /// Small numbers take one byte.
    pub fn count(&mut self, mut n: usize) {
        while n > 127 {
            self.0.push(n as u8 | 128);
            n >>= 7;
        }
        self.0.push(n as u8);
    }
    pub fn number(&mut self, x: f64) {
        self.0.extend_from_slice(&x.to_bits().to_le_bytes());
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.count(b.len());
        self.0.extend_from_slice(b);
    }
    pub fn text(&mut self, t: &Text) {
        match t {
            Text::Latin1(s) => {
                self.count(s.len() * 2);
                self.0.extend_from_slice(s);
            }
            Text::Wide(s) => {
                self.count(s.len() * 2 + 1);
                s.iter()
                    .for_each(|u| self.0.extend_from_slice(&u.to_le_bytes()));
            }
        }
    }
}
/// Reads the same back. Everything is `None` when it is not what was written,
/// as it may come from a file that something has gone wrong with.
pub struct In<'a>(pub &'a [u8]);
impl<'a> In<'a> {
    pub fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    pub fn count(&mut self) -> Option<usize> {
        let mut n = 0;
        for at in 0..9 {
            let b = self.byte()?;
            n |= usize::from(b & 127) << (at * 7);
            if b < 128 {
                return Some(n);
            }
        }
        None
    }
    pub fn number(&mut self) -> Option<f64> {
        let b = self.take(8)?.try_into().ok()?;
        Some(f64::from_bits(u64::from_le_bytes(b)))
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.count()?;
        self.take(n)
    }
    pub fn text(&mut self) -> Option<Text> {
        let n = self.count()?;
        if n % 2 == 0 {
            return Some(Text::from_latin1(self.take(n / 2)?));
        }
        let b = self.take((n / 2).checked_mul(2)?)?;
        let units = b.chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]]));
        Some(Text::from_units(units.collect()))
    }
    /// So many things. What is left bounds how many there can be.
    pub fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.count()?;
        let mut all = Vec::with_capacity(n.min(self.0.len()));
        for _ in 0..n {
            all.push(one(self)?);
        }
        Some(all)
    }
}

fn write_val(o: &mut Out, v: &Val) {
    match v {
        Val::Undefined => o.byte(0),
        Val::Null => o.byte(1),
        Val::Bool(false) => o.byte(2),
        Val::Bool(true) => o.byte(3),
        Val::Num(n) if *n >= 0.0 && *n < 1e9 && n.fract() == 0.0 && n.is_sign_positive() => {
            o.byte(4);
            o.count(*n as usize);
        }
        Val::Num(n) => {
            o.byte(5);
            o.number(*n);
        }
        Val::Big(b) => {
            o.byte(6);
            write_big(o, b);
        }
        Val::Text(t) => {
            o.byte(7);
            o.text(t);
        }
        Val::Item(i) => {
            o.byte(8);
            o.count(*i as usize);
        }
    }
}
fn read_val(i: &mut In) -> Option<Val> {
    Some(match i.byte()? {
        0 => Val::Undefined,
        1 => Val::Null,
        2 => Val::Bool(false),
        3 => Val::Bool(true),
        4 => Val::Num(i.count()? as f64),
        5 => Val::Num(i.number()?),
        6 => Val::Big(read_big(i)?),
        7 => Val::Text(i.text()?),
        8 => Val::Item(i.count()? as u32),
        _ => return None,
    })
}
fn write_big(o: &mut Out, b: &BigInt) {
    o.bytes(b.to_string_radix(16).as_bytes());
}
fn read_big(i: &mut In) -> Option<BigInt> {
    let s = i.bytes()?;
    match s.strip_prefix(b"-") {
        Some(s) => Some(BigInt::parse(View::Latin1(s), 16)?.neg()),
        None => BigInt::parse(View::Latin1(s), 16),
    }
}
fn write_props(o: &mut Out, props: &[(Text, Val)]) {
    o.count(props.len());
    for (name, v) in props {
        o.text(name);
        write_val(o, v);
    }
}
fn read_props(i: &mut In) -> Option<Vec<(Text, Val)>> {
    i.list(|i| Some((i.text()?, read_val(i)?)))
}
fn write_blob(o: &mut Out, b: &Blob) {
    o.text(&Text::from(&*b.kind));
    o.byte(u8::from(b.file.is_some()));
    if let Some((name, time)) = &b.file {
        o.text(name);
        o.number(*time);
    }
    o.bytes(b.data.get());
}
fn read_blob(i: &mut In) -> Option<Blob> {
    let kind = i.text()?.to_str();
    let file = match i.byte()? {
        0 => None,
        _ => Some((i.text()?, i.number()?)),
    };
    let data = Bytes::new(i.bytes()?.to_vec());
    Some(Blob { data, kind, file })
}
fn write_size(o: &mut Out, n: Option<usize>) {
    o.count(n.map_or(0, |n| n + 1));
}
fn read_size(i: &mut In) -> Option<Option<usize>> {
    Some(i.count()?.checked_sub(1))
}

impl Message {
    /// Writes it down. What cannot be written goes into `others`, where only
    /// this page finds it.
    pub fn to_bytes(&self, others: &mut Vec<Packed>) -> Vec<u8> {
        let mut o = Out::default();
        write_val(&mut o, &self.root);
        o.count(self.items.len());
        for item in &self.items {
            write_item(&mut o, item, others);
        }
        o.0
    }
    pub fn from_bytes(bytes: &[u8], others: &[Packed]) -> Option<Message> {
        let mut i = In(bytes);
        let root = read_val(&mut i)?;
        let items = i.list(|i| read_item(i, others))?;
        let count = items.len() as u32;
        let whole = |v: &Val| !matches!(v, Val::Item(i) if *i >= count);
        let sound = whole(&root)
            && items.iter().all(|x| match x {
                Item::Map(v) | Item::Set(v) => v.iter().all(whole),
                Item::Array(_, v) | Item::Object(v) => v.iter().all(|p| whole(&p.1)),
                Item::Error { cause, .. } => cause.as_ref().is_none_or(whole),
                Item::View(b, ..) => *b < count,
                _ => true,
            });
        sound.then_some(Message {
            root,
            items,
            moved: Vec::new(),
        })
    }
}
fn write_item(o: &mut Out, item: &Item, others: &mut Vec<Packed>) {
    match item {
        Item::BoolObject(b) => {
            o.byte(0);
            o.byte(u8::from(*b));
        }
        Item::NumObject(n) => {
            o.byte(1);
            o.number(*n);
        }
        Item::BigObject(b) => {
            o.byte(2);
            write_big(o, b);
        }
        Item::TextObject(t) => {
            o.byte(3);
            o.text(t);
        }
        Item::Date(t) => {
            o.byte(4);
            o.number(*t);
        }
        Item::RegExp(source, flags) => {
            o.byte(5);
            o.text(source);
            o.text(flags);
        }
        Item::Buffer(b, max) => {
            o.byte(6);
            write_size(o, *max);
            o.bytes(b);
        }
        Item::View(buffer, kind, offset, len) => {
            o.byte(7);
            o.count(*buffer as usize);
            write_size(o, kind.map(|k| k as usize));
            o.count(*offset);
            write_size(o, *len);
        }
        Item::Map(all) | Item::Set(all) => {
            o.byte(if matches!(item, Item::Map(_)) { 8 } else { 9 });
            o.count(all.len());
            all.iter().for_each(|v| write_val(o, v));
        }
        Item::Error {
            name,
            message,
            cause,
            ..
        } => {
            o.byte(10);
            o.count(ERRORS.iter().position(|e| e == name).unwrap_or(0));
            o.byte(u8::from(message.is_some()) + 2 * u8::from(cause.is_some()));
            message.iter().for_each(|t| o.text(t));
            cause.iter().for_each(|v| write_val(o, v));
        }
        Item::Array(n, props) => {
            o.byte(11);
            o.count(*n as usize);
            write_props(o, props);
        }
        Item::Object(props) => {
            o.byte(12);
            write_props(o, props);
        }
        Item::Packed(p) => {
            if let Some(b) = p.downcast_ref::<Blob>() {
                o.byte(13);
                write_blob(o, b);
            } else if let Some(all) = p.downcast_ref::<Vec<Blob>>() {
                o.byte(14);
                o.count(all.len());
                all.iter().for_each(|b| write_blob(o, b));
            } else if let Some(Shape(which, n)) = p.downcast_ref::<Shape>() {
                o.byte(17);
                o.byte(*which);
                o.count(n.len());
                n.iter().for_each(|&n| o.number(n));
            } else if let Some(f) = p.downcast_ref::<Sent>() {
                o.byte(18);
                o.bytes(&f.path);
            } else {
                o.byte(15);
                o.count(others.len());
                others.push(p.clone());
            }
        }
        // Nothing is handed over to what lasts.
        // Neither is ever in what is kept.
        Item::Moved(_) | Item::Shared(_) => o.byte(16),
    }
}
fn read_item(i: &mut In, others: &[Packed]) -> Option<Item> {
    Some(match i.byte()? {
        0 => Item::BoolObject(i.byte()? != 0),
        1 => Item::NumObject(i.number()?),
        2 => Item::BigObject(read_big(i)?),
        3 => Item::TextObject(i.text()?),
        4 => Item::Date(i.number()?),
        5 => Item::RegExp(i.text()?, i.text()?),
        6 => {
            let max = read_size(i)?;
            Item::Buffer(i.bytes()?.to_vec(), max)
        }
        7 => {
            let buffer = i.count()? as u32;
            let kind = match read_size(i)? {
                Some(k) => Some(*ElemKind::ALL.get(k)?),
                None => None,
            };
            Item::View(buffer, kind, i.count()?, read_size(i)?)
        }
        8 => Item::Map(i.list(read_val)?),
        9 => Item::Set(i.list(read_val)?),
        10 => {
            let name = *ERRORS.get(i.count()?)?;
            let has = i.byte()?;
            Item::Error {
                name,
                message: if has & 1 != 0 { Some(i.text()?) } else { None },
                cause: if has & 2 != 0 {
                    Some(read_val(i)?)
                } else {
                    None
                },
                made: Rc::new(ErrorData::default()),
            }
        }
        11 => Item::Array(i.count()? as u32, read_props(i)?),
        12 => Item::Object(read_props(i)?),
        13 => Item::Packed(Rc::new(read_blob(i)?)),
        14 => Item::Packed(Rc::new(i.list(read_blob)?)),
        15 => match others.get(i.count()?) {
            Some(p) => Item::Packed(p.clone()),
            // The page that knew it is gone.
            None => Item::Packed(Rc::new(())),
        },
        16 => Item::Moved(u32::MAX),
        17 => {
            let which = i.byte()?;
            Item::Packed(Rc::new(Shape(which, i.list(|i| i.number())?)))
        }
        18 => Item::Packed(Rc::new(Sent::kept(i.bytes()?.to_vec()))),
        _ => return None,
    })
}

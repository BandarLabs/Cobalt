//! `Intl.ListFormat`: `one, two, and three`.

use super::data::Locale;
use super::{
    alloc, instance, join, pieces_to_array, proto_for_new, put, read_locales, resolve,
    strict_options, words, Pieces, Report,
};
use crate::value::{Res, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

pub struct ListFormat {
    locale: String,
    data: &'static Locale,
    kind: &'static str,
    style: &'static str,
}

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = proto_for_new(vm, c, "ListFormat", |i| i.intl_list_proto)?;
    let requested = read_locales(vm, c.arg(vm, 0))?;
    let options = strict_options(vm, c.arg(vm, 1))?;
    options.matcher(vm)?;
    let kinds = ["conjunction", "disjunction", "unit"];
    let kind = options.choice(vm, "type", &kinds, "conjunction")?;
    let style = options.choice(vm, "style", &["long", "short", "narrow"], "long")?;
    let found = resolve(vm, &requested, &[]);
    let format = ListFormat {
        locale: found.locale,
        data: found.data,
        kind,
        style,
    };
    Ok(alloc(vm, proto, Rc::new(format)))
}

impl ListFormat {
    /// For the parts of a length of time.
    pub fn of_units(data: &'static Locale, style: &'static str) -> ListFormat {
        ListFormat {
            locale: String::new(),
            data,
            kind: "unit",
            style,
        }
    }

    /// What stands between two items, between the last two of more, and
    /// between all the others.
    #[inline(never)]
    fn marks(&self, last: &str) -> [String; 3] {
        let kind = ["conjunction", "disjunction", "unit"]
            .iter()
            .position(|k| *k == self.kind);
        let mut marks = words::list(self.data, kind.unwrap_or(0), self.style);
        let next = last.trim_start().to_lowercase();
        // `y` and `o` give way before their own sound, and the Hebrew letter
        // for "and" is not put right before letters of other scripts.
        let i = next.starts_with(['i', 'í']) || next.starts_with("hi");
        let i = i && !next.starts_with("hie") && !next.starts_with("hia");
        let o = next.starts_with(['o', 'ó', '8']) || next.starts_with("ho");
        let hebrew = next.starts_with(|c| matches!(c, 'א'..='ת'));
        for mark in &mut marks[..2] {
            match (self.data.language, mark.as_str()) {
                ("es", " y ") if i => " e ".clone_into(mark),
                ("es", " o ") if o => " u ".clone_into(mark),
                ("he", " ו") if !hebrew => mark.push('-'),
                _ => {}
            }
        }
        marks
    }

    #[inline(never)]
    pub fn pieces(&self, items: Vec<String>) -> Pieces {
        let marks = self.marks(items.last().map_or("", String::as_str));
        let count = items.len();
        let mut out = Pieces::with_capacity(count * 2);
        for (i, item) in items.into_iter().enumerate() {
            if i > 0 {
                let mark = match i + 1 == count {
                    true if count == 2 => &marks[0],
                    true => &marks[1],
                    false => &marks[2],
                };
                put(&mut out, "literal", mark.clone());
            }
            put(&mut out, "element", item);
        }
        out
    }
}

/// `StringListFromIterable`
#[inline(never)]
fn read_items(vm: &mut Vm, v: Value) -> Res<Vec<String>> {
    if v.is_undefined() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    vm.iterate(v, |vm, item| {
        let Some(s) = item.as_string() else {
            let shown = vm.show(item);
            return Err(vm.type_error(&format!("A list can only hold strings, not {shown}")));
        };
        out.push(vm.heap.text(s));
        // Each word gets its own text more than once on the way.
        if out.len().is_power_of_two() {
            vm.reserve(out.len() * 200)?;
        }
        Ok(())
    })?;
    Ok(out)
}

#[inline(never)]
pub fn format(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<ListFormat>(vm, c, "ListFormat.prototype.format")?;
    let items = read_items(vm, c.arg(vm, 0))?;
    let text = join(&f.pieces(items));
    Ok(vm.new_str(&text))
}
#[inline(never)]
pub fn format_to_parts(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<ListFormat>(vm, c, "ListFormat.prototype.formatToParts")?;
    let items = read_items(vm, c.arg(vm, 0))?;
    Ok(pieces_to_array(vm, &f.pieces(items), &|_| None))
}
#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<ListFormat>(vm, c, "ListFormat.prototype.resolvedOptions")?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "type", f.kind);
    out.text(vm, "style", f.style);
    Ok(out.done())
}

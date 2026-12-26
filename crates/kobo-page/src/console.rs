//! `console`: lines for whoever looks after the page.

use crate::conv;
use crate::idl::{op, Method};
use crate::page::{page, Part};
use kobo_dom::Data;
use kobo_js::atom::{sym, Atom};
use kobo_js::data::Kind;
use kobo_js::shape::attr;
use kobo_js::value::V;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

#[derive(Default)]
struct Console {
    counts: HashMap<String, u32>,
    timers: HashMap<String, f64>,
    depth: usize,
}
impl Part for Console {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// A page that writes without end must not use up the memory.
const MOST_LINES: usize = 1000;
const LONGEST: usize = 8 << 10;

/// Writes a line, moved in as far as the groups that are open say.
pub fn line(vm: &mut Vm, text: &str) {
    let depth = page(vm).part::<Console>().depth.min(20);
    let mut out = "  ".repeat(depth);
    match text.char_indices().nth(LONGEST) {
        Some((i, _)) => {
            out.push_str(&text[..i]);
            out.push_str("...");
        }
        None => out.push_str(text),
    }
    let lines = &mut page(vm).console;
    if lines.len() >= MOST_LINES {
        lines.drain(..MOST_LINES / 2);
    }
    lines.push(out);
}

static METHODS: &[Method] = &[
    op("assert", 0, |vm, c| {
        let v = c.arg(vm, 0);
        if vm.truthy(v) {
            return Ok(Value::UNDEFINED);
        }
        let mut args = rest(vm, c, 1);
        let failed = vm.new_str("Assertion failed");
        vm.root(failed);
        match args.first() {
            Some(&v) if v.is_string() => {
                let s = vm.to_text(v)?;
                args[0] = vm.new_str(&format!("Assertion failed: {s}"));
                vm.root(args[0]);
            }
            _ => args.insert(0, failed),
        }
        write(vm, "error: ", &args)
    }),
    op("clear", 0, |vm, _| {
        page(vm).part::<Console>().depth = 0;
        Ok(Value::UNDEFINED)
    }),
    op("debug", 0, log),
    op("error", 0, log).with(1),
    op("info", 0, log),
    op("log", 0, log),
    op("table", 0, table),
    op("trace", 0, |vm, c| {
        let args = rest(vm, c, 0);
        let text = format(vm, &args)?;
        let trace = vm.trace_here();
        let trace = vm.trace_text(&trace);
        line(vm, format!("Trace: {text}{trace}").trim_end());
        Ok(Value::UNDEFINED)
    }),
    op("warn", 0, log).with(2),
    op("dir", 0, |vm, c| {
        let v = c.arg(vm, 0);
        let s = inspect(vm, v);
        line(vm, &s);
        Ok(Value::UNDEFINED)
    }),
    op("dirxml", 0, log),
    op("count", 0, |vm, c| {
        let label = label(vm, c)?;
        let n = page(vm)
            .part::<Console>()
            .counts
            .entry(label.clone())
            .or_default();
        *n += 1;
        let text = format!("{label}: {n}");
        line(vm, &text);
        Ok(Value::UNDEFINED)
    }),
    op("countReset", 0, |vm, c| {
        let label = label(vm, c)?;
        match page(vm).part::<Console>().counts.get_mut(&label) {
            Some(n) => *n = 0,
            None => line(vm, &format!("warning: nothing was counted as '{label}'.")),
        }
        Ok(Value::UNDEFINED)
    }),
    op("group", 0, group),
    op("groupCollapsed", 0, group),
    op("groupEnd", 0, |vm, _| {
        let c = page(vm).part::<Console>();
        c.depth = c.depth.saturating_sub(1);
        Ok(Value::UNDEFINED)
    }),
    op("time", 0, |vm, c| {
        let label = label(vm, c)?;
        let now = page(vm).time();
        let timers = &mut page(vm).part::<Console>().timers;
        if timers.contains_key(&label) {
            line(vm, &format!("warning: the timer '{label}' runs already."));
        } else {
            timers.insert(label, now);
        }
        Ok(Value::UNDEFINED)
    }),
    op("timeLog", 0, timed).with(0),
    op("timeEnd", 0, timed).with(1),
];

fn rest(vm: &mut Vm, c: &Call, from: usize) -> Vec<Value> {
    (from..c.argc).map(|i| c.arg(vm, i)).collect()
}
fn write(vm: &mut Vm, level: &str, args: &[Value]) -> Res<Value> {
    let text = format(vm, args)?;
    line(vm, &format!("{level}{text}"));
    Ok(Value::UNDEFINED)
}
fn log(vm: &mut Vm, c: &Call) -> Res<Value> {
    let args = rest(vm, c, 0);
    if args.is_empty() {
        return Ok(Value::UNDEFINED);
    }
    let level = ["", "error: ", "warning: "][c.data as usize];
    write(vm, level, &args)
}
fn group(vm: &mut Vm, c: &Call) -> Res<Value> {
    let args = rest(vm, c, 0);
    if !args.is_empty() {
        write(vm, "", &args)?;
    }
    page(vm).part::<Console>().depth += 1;
    Ok(Value::UNDEFINED)
}
fn label(vm: &mut Vm, c: &Call) -> Res<String> {
    let v = c.arg(vm, 0);
    if v.is_undefined() {
        return Ok("default".into());
    }
    Ok(conv::text(vm, v)?.to_str())
}
fn timed(vm: &mut Vm, c: &Call) -> Res<Value> {
    let label = label(vm, c)?;
    let now = page(vm).time();
    let timers = &mut page(vm).part::<Console>().timers;
    let start = if c.data == 1 {
        timers.remove(&label)
    } else {
        timers.get(&label).copied()
    };
    let Some(start) = start else {
        line(vm, &format!("warning: there is no timer '{label}'."));
        return Ok(Value::UNDEFINED);
    };
    let mut text = format!("{label}: {:.1} ms", now - start);
    for v in rest(vm, c, 1) {
        text.push(' ');
        text.push_str(&shown(vm, v));
    }
    line(vm, &text);
    Ok(Value::UNDEFINED)
}

/// The arguments as one text. The first may say with `%s` and the like where
/// the others go.
pub fn format(vm: &mut Vm, args: &[Value]) -> Res<String> {
    let Some((&first, mut rest)) = args.split_first() else {
        return Ok(String::new());
    };
    let mut out = String::new();
    if !first.is_string() || rest.is_empty() {
        out = shown(vm, first);
    } else {
        let pattern = vm.to_text(first)?;
        let mut chars = pattern.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '%' {
                out.push(ch);
                continue;
            }
            if chars.peek() == Some(&'%') {
                chars.next();
                out.push('%');
                continue;
            }
            let kind = chars.peek().copied().unwrap_or(' ');
            let (true, Some((&v, left))) = ("sdifoOc".contains(kind), rest.split_first()) else {
                out.push('%');
                continue;
            };
            chars.next();
            rest = left;
            match kind {
                's' if !v.is_object() => out.push_str(&shown(vm, v)),
                's' => {
                    let s = vm.describe(v);
                    out.push_str(&s);
                }
                'd' | 'i' | 'f' => out.push_str(&number(vm, v, kind != 'f')),
                // Styles mean nothing here.
                'c' => {}
                _ => out.push_str(&inspect(vm, v)),
            }
        }
    }
    for &v in rest {
        out.push(' ');
        out.push_str(&shown(vm, v));
    }
    Ok(out)
}
fn number(vm: &mut Vm, v: Value, whole: bool) -> String {
    if matches!(v.unpack(), V::Symbol(_)) {
        return "NaN".into();
    }
    let s = vm.describe(v);
    let s = s.trim();
    // As much of the start as reads as a number.
    let mut end = 0;
    let (mut point, mut digits) = (whole, false);
    for (i, ch) in s.char_indices() {
        match ch {
            '+' | '-' if i == 0 => {}
            '0'..='9' => {
                digits = true;
                end = i + 1;
            }
            '.' if !point => point = true,
            _ => break,
        }
    }
    match (digits, s[..end].parse::<f64>()) {
        (true, Ok(n)) => kobo_js::number::to_string(n),
        _ => "NaN".into(),
    }
}
/// A value as an argument of its own: texts without quotation marks.
fn shown(vm: &mut Vm, v: Value) -> String {
    if v.is_string() {
        return vm.describe(v);
    }
    inspect(vm, v)
}

/// An error for a line of the console, with where it came from.
pub fn blame(vm: &mut Vm, error: Value) -> String {
    match vm.stack_text(error) {
        Some(text) => text,
        None => vm.describe(error),
    }
}

/// What a value looks like, without running any script of the page.
pub fn inspect(vm: &mut Vm, v: Value) -> String {
    let mut out = String::new();
    look(vm, v, 2, &mut out);
    out
}
/// Of longer lists and objects only this many entries are shown.
const MOST: usize = 50;

fn look(vm: &mut Vm, v: Value, depth: usize, out: &mut String) {
    let Some(o) = v.as_object() else {
        let s = vm.show(v);
        out.push_str(&s);
        return;
    };
    if vm.is_callable(v) || out.len() > LONGEST {
        let s = vm.show(v);
        out.push_str(&s);
        return;
    }
    match &vm.heap.head(o).kind {
        Kind::Proxy(_) => return out.push_str("Proxy"),
        Kind::Error(_) => {
            let text = vm.stack_text(v).unwrap_or_default();
            return out.push_str(&text);
        }
        Kind::Date(_) | Kind::RegExp(_) => {
            let s = vm.describe(v);
            return out.push_str(&s);
        }
        Kind::Map(m) | Kind::Set(m) => {
            let map = matches!(vm.heap.obj(o).kind, Kind::Map(_));
            let entries: Vec<_> = m
                .entries
                .iter()
                .filter(|e| e.0 != Value::EMPTY)
                .copied()
                .collect();
            let name = if map { "Map" } else { "Set" };
            out.push_str(&format!("{name}({}) {{", entries.len()));
            if depth > 0 {
                for (i, (k, v)) in entries.iter().take(MOST).enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    look(vm, *k, depth - 1, out);
                    if map {
                        out.push_str(" => ");
                        look(vm, *v, depth - 1, out);
                    }
                }
            }
            return out.push('}');
        }
        Kind::Array(n) => {
            let n = *n;
            if depth == 0 {
                return out.push_str(&format!("Array({n})"));
            }
            out.push('[');
            for i in 0..n.min(MOST as u32) {
                out.push_str(if i > 0 { ", " } else { "" });
                property(vm, o, Atom::from_index(i), depth, out);
            }
            if n > MOST as u32 {
                out.push_str(&format!(", {} more", n - MOST as u32));
            }
            return out.push(']');
        }
        _ => {}
    }
    if let Some(n) = conv::as_node(vm, v) {
        return node(vm, n, out);
    }
    let name = class_of(vm, o);
    if name != "Object" {
        out.push_str(&name);
        out.push(' ');
    }
    if depth == 0 {
        return out.push_str("{...}");
    }
    out.push('{');
    let keys = vm.own_enumerable_keys(o).unwrap_or_default();
    for (i, &key) in keys.iter().take(MOST).enumerate() {
        out.push_str(if i > 0 { ", " } else { "" });
        out.push_str(&crate::lists::atom_text(vm, key).to_str());
        out.push_str(": ");
        property(vm, o, key, depth, out);
    }
    if keys.len() > MOST {
        out.push_str(&format!(", {} more", keys.len() - MOST));
    }
    out.push('}');
}
fn property(vm: &mut Vm, o: Obj, key: Atom, depth: usize, out: &mut String) {
    match vm.get_own(o, key) {
        Ok(Some(p)) if p.is_accessor() => out.push_str("(getter)"),
        Ok(Some(p)) => look(vm, p.value, depth - 1, out),
        _ => out.push_str("(nothing)"),
    }
}
fn node(vm: &mut Vm, n: kobo_dom::NodeId, out: &mut String) {
    let dom = &page(vm).dom;
    let text = match &dom.node(n).data {
        Data::Element(e) => {
            let mut s = format!("<{}", e.name.local);
            for a in ["id", "class"] {
                let found = e.attrs.iter().find(|x| &*x.name.local == a);
                if let Some(x) = found {
                    s.push_str(&format!(" {a}=\"{}\"", x.value.to_str()));
                }
            }
            s + ">"
        }
        Data::Text(t) => format!("#text \"{}\"", t.to_str()),
        Data::Document(_) => "#document".into(),
        _ => "a node".into(),
    };
    out.push_str(&text);
}
/// The name of the constructor an object was made with, if it can be read
/// without running a script.
fn class_of(vm: &mut Vm, o: Obj) -> String {
    let plain = |vm: &mut Vm, o: Obj, key: Atom| match vm.get_own(o, key) {
        Ok(Some(p)) if !p.is_accessor() => Some(p.value),
        _ => None,
    };
    let mut at = Some(o);
    for _ in 0..100 {
        let Some(o) = at.filter(|&o| !matches!(vm.heap.obj(o).kind, Kind::Proxy(_))) else {
            break;
        };
        if let Some(c) = plain(vm, o, Atom::CONSTRUCTOR).and_then(|v| v.as_object()) {
            return match plain(vm, c, Atom::NAME) {
                Some(v) if v.is_string() => vm.describe(v),
                _ => "Object".into(),
            };
        }
        at = vm.proto_of(o).ok().flatten();
    }
    "Object".into()
}

/// One row for each entry, with a column for each property.
fn table(vm: &mut Vm, c: &Call) -> Res<Value> {
    let v = c.arg(vm, 0);
    let only = c.arg(vm, 1);
    let only = if only.is_undefined() {
        None
    } else {
        let mut names = Vec::new();
        conv::each(vm, only, |vm, v| {
            names.push(conv::text(vm, v)?.to_str());
            Ok(())
        })?;
        Some(names)
    };
    let Some(o) = v.as_object() else {
        return log(vm, c);
    };
    if matches!(vm.heap.obj(o).kind, Kind::Proxy(_)) {
        return log(vm, c);
    }
    let mut columns: Vec<String> = only.clone().unwrap_or_default();
    let mut rows: Vec<(String, HashMap<String, String>, String)> = Vec::new();
    for key in vm.own_enumerable_keys(o)?.into_iter().take(MOST) {
        let name = crate::lists::atom_text(vm, key).to_str();
        let v = match vm.get_own(o, key)? {
            Some(p) if !p.is_accessor() => p.value,
            _ => Value::UNDEFINED,
        };
        let row = v
            .as_object()
            .filter(|&o| !vm.is_callable(v) && !matches!(vm.heap.obj(o).kind, Kind::Proxy(_)));
        let Some(row) = row else {
            rows.push((name, HashMap::new(), inspect(vm, v)));
            continue;
        };
        let mut cells = HashMap::new();
        for key in vm.own_enumerable_keys(row)?.into_iter().take(MOST) {
            let column = crate::lists::atom_text(vm, key).to_str();
            if only.is_some() && !columns.contains(&column) {
                continue;
            }
            let mut cell = String::new();
            property(vm, row, key, 1, &mut cell);
            if !columns.contains(&column) {
                columns.push(column.clone());
            }
            cells.insert(column, cell);
        }
        rows.push((name, cells, String::new()));
    }
    let values = rows.iter().any(|r| !r.2.is_empty());
    let mut head = vec!["(index)".to_string()];
    head.extend(columns.iter().cloned());
    if values {
        head.push("Values".into());
    }
    let mut lines = vec![head];
    for (name, mut cells, value) in rows {
        let mut l = vec![name];
        l.extend(columns.iter().map(|c| cells.remove(c).unwrap_or_default()));
        if values {
            l.push(value);
        }
        lines.push(l);
    }
    let widths: Vec<usize> = (0..lines[0].len())
        .map(|i| {
            lines
                .iter()
                .map(|l| l[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for l in lines {
        let cells: Vec<String> = l
            .iter()
            .zip(&widths)
            .map(|(cell, &w)| format!("{cell:w$}"))
            .collect();
        line(vm, cells.join(" | ").trim_end());
    }
    Ok(Value::UNDEFINED)
}

pub fn install(vm: &mut Vm) {
    // Between the methods and what every object has there is an empty one.
    let proto = vm.new_object();
    let o = vm.new_with(proto, Kind::PLAIN);
    vm.root(o.into());
    crate::idl::members(vm, o, &[], METHODS);
    let name = vm.new_str("console");
    vm.put_new(o, sym::TO_STRING_TAG, name, attr::C);
    let g = vm.global;
    vm.def_value(g, "console", o.into(), attr::HIDDEN);
}

//! Values of styles as objects rather than text: `element.attributeStyleMap`,
//! `CSS.px(3)`, and the classes they are made of.
//!
//! Everything a page can hold here is made when a script asks for it. The
//! styles themselves stay as text, and an object is made from that text.

mod amount;
mod lists;
mod maps;
mod numbers;
mod pieces;
mod transforms;

use super::decl::{commas, parse};
use super::grammar::{escaped, is_wide};
use super::props::{self, Prop};
use super::registry::Is;
use super::value;
use super::{color, fill};
use crate::conv;
use crate::idl::{construct, illegal_this, new_object, op, plain_data, rw, Interface, INTERFACE};
use amount::Num;
use kobo_dom::token::Token;
use kobo_js::{Call, Res, Value, Vm};

pub use maps::{of_rule, STYLE_MAP};
pub use numbers::factories;

pub static STYLE_VALUE: Interface = Interface {
    name: "CSSStyleValue",
    methods: &[op("toString", 0, |vm, c| match text_of(vm, c.this) {
        Some(s) => {
            let s = s?.text;
            Ok(vm.new_str(&s))
        }
        None => illegal_this(vm),
    })],
    statics: &[
        op("parse", 2, |vm, c| {
            let all = parsed(vm, c)?;
            Ok(all[0])
        }),
        op("parseAll", 2, |vm, c| {
            let all = parsed(vm, c)?;
            Ok(vm.new_array(all).into())
        }),
    ],
    ..INTERFACE
};
static KEYWORD: Interface = Interface {
    name: "CSSKeywordValue",
    parent: Some(&STYLE_VALUE),
    make: Some((1, |vm, c| {
        let v = c.arg(vm, 0);
        let word = word(vm, v)?;
        construct(vm, c, &KEYWORD, Keyword(word))
    })),
    attrs: &[rw(
        "value",
        |vm, c| match vm.host_data::<Keyword>(c.this) {
            Some(k) => {
                let word = k.0.clone();
                Ok(vm.new_str(&word))
            }
            None => illegal_this(vm),
        },
        |vm, c| {
            if vm.host_data::<Keyword>(c.this).is_none() {
                return illegal_this(vm);
            }
            let v = c.arg(vm, 0);
            let word = word(vm, v)?;
            if let Some(k) = vm.host_data_mut::<Keyword>(c.this) {
                k.0 = word;
            }
            Ok(Value::UNDEFINED)
        },
    )],
    ..INTERFACE
};
static IMAGE: Interface = Interface {
    name: "CSSImageValue",
    parent: Some(&STYLE_VALUE),
    ..INTERFACE
};
struct Keyword(String);
/// A value that no other class is there for: its text, and the property it is
/// good for. A picture is good for any that takes pictures.
struct Raw {
    property: Option<String>,
    text: String,
}
plain_data!(Keyword, Raw);

/// Puts all the classes on the global object of a window or a worker.
pub fn install(vm: &mut Vm) {
    for i in [&KEYWORD, &IMAGE, &pieces::VARIABLE, &STYLE_MAP] {
        crate::idl::install(vm, i);
    }
    for i in lists::LISTS {
        crate::idl::install(vm, i);
    }
    for i in numbers::ALL.into_iter().chain(transforms::ALL) {
        crate::idl::install(vm, i);
    }
}
/// What elements have of this.
pub fn install_on_elements(vm: &mut Vm) {
    maps::install(vm);
}

fn word(vm: &mut Vm, v: Value) -> Res<String> {
    let word = conv::usv(vm, v)?.to_str();
    if word.is_empty() {
        return Err(vm.type_error("A keyword has at least one letter."));
    }
    Ok(word)
}
fn keyword(vm: &mut Vm, word: &str) -> Value {
    new_object(vm, &KEYWORD, Keyword(word.into())).into()
}
/// The word of a `CSSKeywordValue`, or of a string where a script may give one
/// instead.
fn keyword_text(vm: &mut Vm, v: Value) -> Res<String> {
    match vm.host_data::<Keyword>(v) {
        Some(k) => Ok(k.0.clone()),
        None => word(vm, v),
    }
}

// ---- For others that speak of lengths ----

pub fn percent(vm: &mut Vm, n: f64) -> Value {
    numbers::unit_object(vm, n, "percent")
}
pub fn pixels(vm: &mut Vm, n: f64) -> Value {
    numbers::unit_object(vm, n, "px")
}
/// The object for a length or a share of one.
pub fn length(vm: &mut Vm, text: &str) -> Res<Value> {
    match Num::read(text) {
        Some(n) => match n.to("percent") {
            Some(n) => Ok(percent(vm, n)),
            None => numbers::object(vm, &n),
        },
        None => Ok(raw(vm, "", text)),
    }
}
/// The hundredths that a percentage says, or, where it may, a plain number.
pub fn share(text: &str, or_number: bool) -> Option<f64> {
    let n = Num::read(text)?;
    let plain = || n.to("number").filter(|_| or_number).map(|n| n * 100.0);
    n.to("percent").or_else(plain)
}
/// What a number or a word says that is given as an object, `None` for
/// anything else.
pub fn said(vm: &mut Vm, v: Value) -> Option<String> {
    if let Some(k) = vm.host_data::<Keyword>(v) {
        return Some(escaped(&k.0));
    }
    numbers::num(vm, v).map(|n| n.write())
}
/// The hundredths or the milliseconds of such a number.
pub fn time(vm: &mut Vm, v: Value, is_share: bool) -> Option<Option<f64>> {
    let n = numbers::num(vm, v)?;
    // A number without a unit counts the milliseconds, too.
    Some(match is_share {
        true => n.to("percent"),
        false => n.to("ms").or_else(|| n.to("number")),
    })
}

// ---- From objects to text ----

/// What an object says, on its way into a style.
struct Style {
    text: String,
    /// Only for this property.
    property: Option<String>,
    number: Option<Num>,
    /// Whether it may hold `var()`, and then says nothing about its parts.
    is_open: bool,
}
impl Style {
    fn of(text: String) -> Style {
        Style {
            text,
            property: None,
            number: None,
            is_open: false,
        }
    }
    fn unparsed(text: String) -> Style {
        Style {
            is_open: true,
            ..Style::of(text)
        }
    }
}
fn text_of(vm: &mut Vm, v: Value) -> Option<Res<Style>> {
    if let Some(k) = vm.host_data::<Keyword>(v) {
        return Some(Ok(Style::of(escaped(&k.0))));
    }
    if let Some(r) = vm.host_data::<Raw>(v) {
        let property = r.property.clone();
        return Some(Ok(Style {
            property,
            ..Style::of(r.text.clone())
        }));
    }
    if let Some(n) = numbers::num(vm, v) {
        return Some(Ok(Style {
            number: Some(n.clone()),
            ..Style::of(n.write())
        }));
    }
    if let Some(steps) = lists::items(vm, v, lists::List::Steps) {
        let all: Option<Vec<String>> = { steps.into_iter() }
            .map(|s| transforms::text(vm, s))
            .collect();
        return Some(Ok(Style::of(all?.join(" "))));
    }
    pieces::text_of(vm, v)
}

// ---- From text to objects ----

/// Properties whose value is a list, each part of which is a value.
fn is_list(p: Prop) -> bool {
    let Prop::Long(i) = p else { return false };
    let long = props::long(i);
    let of = ["animation-", "background-", "mask-", "transition-"];
    long.grammar.ends_with('#') && of.iter().any(|o| long.name.starts_with(o))
        || long.name == "transition-property"
}
/// Properties in which a word, and in some a number, is a name that the page
/// has chosen.
fn is_named(name: &str) -> bool {
    matches!(
        name,
        "font-family" | "font-palette" | "transition-property" | "will-change"
    ) || name.starts_with("counter-")
        || name.starts_with("grid-") && (name.ends_with("-start") || name.ends_with("-end"))
}
/// The name of a property as a script gives it, with what it stands for;
/// `None` for one the page has made up.
fn property(vm: &mut Vm, v: Value) -> Res<(String, Option<Prop>)> {
    let name = conv::usv(vm, v)?.to_str();
    if name.starts_with("--") && name.len() > 2 {
        return Ok((name, None));
    }
    match props::find(&name) {
        Some(p) => Ok((props::name(p).into(), Some(p))),
        None => Err(vm.type_error(&format!("There is no property '{name}'."))),
    }
}
/// `CSSStyleValue.parse(property, text)`
fn parsed(vm: &mut Vm, c: &Call) -> Res<Vec<Value>> {
    crate::idl::need(vm, c, 2)?;
    let name = c.arg(vm, 0);
    let (name, p) = property(vm, name)?;
    let text = c.arg(vm, 1);
    let text = conv::usv(vm, text)?.to_str();
    match read(p, &name, &text) {
        Some(text) => Ok(objects(vm, p, &name, &text)?),
        None => Err(vm.type_error(&format!("The property '{name}' does not take '{text}'."))),
    }
}
/// The text of a value as a style would keep it, `None` if the property does
/// not take it.
fn read(p: Option<Prop>, name: &str, text: &str) -> Option<String> {
    let text = kobo_dom::token::preprocess(text);
    if text.is_empty() {
        return None;
    }
    if let Some(p) = p {
        parse(p, &text)?;
    }
    let mut block = super::decl::Block::default();
    block.set(name, &text, false);
    (!block.list.is_empty()).then(|| block.value(name))
}
/// The objects for a value that is known to be one of this property.
fn objects(vm: &mut Vm, p: Option<Prop>, name: &str, text: &str) -> Res<Vec<Value>> {
    let parts = match p {
        Some(p) if is_list(p) && !is_open(text) => commas(text),
        _ => vec![text],
    };
    let mut out = Vec::new();
    for part in parts {
        let v = object(vm, p, name, part)?;
        out.push(vm.root(v));
    }
    Ok(out)
}
fn is_open(text: &str) -> bool {
    text.contains('(') && {
        let all = kobo_dom::token::all(text);
        all.iter()
            .any(|t| matches!(&t.t, Token::Function(f) if fill::is_later(f)))
    }
}
fn object(vm: &mut Vm, p: Option<Prop>, name: &str, text: &str) -> Res<Value> {
    let Some(p) = p else {
        return Ok(pieces::object(vm, pieces::apart(text)));
    };
    if is_open(text) {
        return Ok(pieces::object(vm, pieces::apart(text)));
    }
    let toks = value::tokens(text);
    let word = match &toks[..] {
        [t] => match &t.t {
            Token::Ident(s) => Some(s.to_string()),
            _ => None,
        },
        _ => None,
    };
    if let Some(w) = word.filter(|w| is_word(p, name, w)) {
        return Ok(keyword(vm, &w));
    }
    if let Prop::Long(i) = p {
        if !is_named(name) {
            if let Some(n) = Num::read(text) {
                return numbers::object(vm, &n);
            }
        }
        if name == "transform" {
            if let Some(steps) = transforms::read(text) {
                return transforms::object(vm, steps);
            }
        }
        if props::long(i).grammar.contains("<image>") && is_picture(&toks) {
            let text = text.into();
            let property = None;
            return Ok(new_object(vm, &IMAGE, Raw { property, text }).into());
        }
    }
    Ok(raw(vm, name, text))
}
/// One value of a custom property that was given a type.
fn typed_object(vm: &mut Vm, name: &str, text: &str, is: Is) -> Res<Value> {
    if is == Is::Word {
        let word = match value::tokens(text).first().map(|t| &t.t) {
            Some(Token::Ident(s)) => s.to_string(),
            _ => text.into(),
        };
        return Ok(keyword(vm, &word));
    }
    if is == Is::Picture {
        let text = text.into();
        let property = None;
        return Ok(new_object(vm, &IMAGE, Raw { property, text }).into());
    }
    match Num::read(text).filter(|_| is != Is::Text) {
        Some(n) => numbers::object(vm, &n),
        None => Ok(raw(vm, name, text)),
    }
}
/// A value that is good for its property and tells nothing about itself.
fn raw(vm: &mut Vm, name: &str, text: &str) -> Value {
    let raw = Raw {
        property: Some(name.into()),
        text: text.into(),
    };
    new_object(vm, &STYLE_VALUE, raw).into()
}
/// Whether a word is one that the property itself knows.
fn is_word(p: Prop, name: &str, word: &str) -> bool {
    if is_wide(word) {
        return true;
    }
    let Prop::Long(i) = p else { return false };
    if is_named(name) {
        let known = ["none", "auto", "normal", "light", "dark"];
        return name != "font-family" && known.contains(&word);
    }
    let g = props::long(i).grammar;
    let takes_colors = g.contains("<color>") || g.contains("<paint>");
    !takes_colors || word.eq_ignore_ascii_case("currentcolor") || color::parse(word).is_none()
}
/// Whether the whole value is one address or one drawing.
fn is_picture(toks: &[kobo_dom::token::Tok]) -> bool {
    match toks.first().map(|t| &t.t) {
        Some(Token::Url(_)) => toks.len() == 1,
        Some(Token::Function(f)) => {
            let f = f.to_ascii_lowercase();
            let known = f.ends_with("gradient") || matches!(&*f, "url" | "src" | "image-set");
            known && value::close_of(toks, 0) + 1 >= toks.len()
        }
        _ => false,
    }
}

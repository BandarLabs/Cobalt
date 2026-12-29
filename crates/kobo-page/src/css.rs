//! Style sheets, `element.style` and `getComputedStyle`.

pub mod areas;
pub mod asking;
pub mod based;
pub mod between;
pub mod cascade;
pub mod color;
pub mod compute;
pub mod containers;
pub mod cssom;
pub mod customs;
pub mod decl;
pub mod easing;
pub mod fill;
mod followed;
pub mod grammar;
pub mod hints;
pub mod index;
pub mod lays;
pub mod matching;
pub mod matrix;
pub mod media;
pub mod motion;
pub mod moving;
pub mod objects;
pub mod props;
pub mod registry;
pub mod rules;
pub mod scheme;
pub mod sheets;
mod shorter;
pub mod sized;
pub mod speaks;
pub mod steers;
pub mod style;
#[cfg(test)]
mod tests;
pub mod typed;
pub mod value;
pub mod views;
pub mod watch;
pub mod whence;
pub mod will;

use crate::conv;
use crate::error::dom_error;
use crate::idl::{need, op, Interface, INTERFACE};
use crate::page::page;
use kobo_dom::select::Names;
use kobo_dom::{NodeId, Text};
use kobo_js::shape::attr;
use kobo_js::{Call, Res, Value, Vm};

pub fn install(vm: &mut Vm) {
    style::install(vm);
    watch::install(vm);
    cssom::install(vm);
    typed::install(vm);
    typed::install_on_elements(vm);
    let global = vm.global;
    let get = op("getComputedStyle", 1, style::get_computed);
    crate::idl::members(vm, global, &[], &[get]);
    let css = crate::idl::namespace(vm, &CSS);
    crate::highlights::install(vm, css);
    vm.def_value(global, "CSS", css.into(), attr::HIDDEN);
}

/// The functions of the `CSS` object.
static CSS: Interface = Interface {
    name: "CSS",
    methods: &[
        op("supports", 1, supports),
        op("escape", 1, escape),
        op("registerProperty", 1, register),
    ],
    later: Some(|vm, _, css| typed::factories(vm, css)),
    ..INTERFACE
};

/// `CSS.registerProperty({name, syntax, inherits, initialValue})`
fn register(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let dict = c.arg(vm, 0);
    let text = |vm: &mut Vm, name: &str| -> Res<Option<String>> {
        match conv::member(vm, dict, name)? {
            Some(v) => Ok(Some(conv::text(vm, v)?.to_str().to_string())),
            None => Ok(None),
        }
    };
    if conv::member(vm, dict, "inherits")?.is_none() {
        return Err(vm.type_error("It must be said whether the property inherits."));
    }
    let inherits = conv::member_bool(vm, dict, "inherits", false)?;
    let initial = text(vm, "initialValue")?;
    let Some(name) = text(vm, "name")? else {
        return Err(vm.type_error("The property needs a name."));
    };
    let syntax = text(vm, "syntax")?.unwrap_or_else(|| "*".into());
    if !name.starts_with("--") || name.len() < 3 {
        let m = "The name of the property must begin with two dashes.";
        return Err(dom_error(vm, "SyntaxError", m));
    }
    let all = &cascade::styles(vm).registered;
    if all.iter().any(|r| r.name == name) {
        let m = "This property is registered already.";
        return Err(dom_error(vm, "InvalidModificationError", m));
    }
    if registry::check(&syntax, initial.as_deref()).is_err() {
        let m = "The syntax and the initial value of the property do not fit.";
        return Err(dom_error(vm, "SyntaxError", m));
    }
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc).into();
    cascade::styles(vm).registered.push(registry::Registered {
        name,
        syntax,
        inherits,
        initial,
        base,
    });
    sheets::changed(vm);
    Ok(Value::UNDEFINED)
}

fn supports(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let a = c.arg(vm, 0);
    let a = conv::text(vm, a)?.to_str();
    if c.argc > 1 {
        let v = c.arg(vm, 1);
        let v = conv::text(vm, v)?.to_str();
        return Ok(media::declaration(&a, &v).into());
    }
    let names = Names::default();
    let yes = media::supports(&a, &names, decl::Holds::Properties)
        // A declaration or a function may also stand without its brackets.
        .or_else(|| media::supports(&format!("({a})"), &names, decl::Holds::Properties))
        .unwrap_or(false);
    Ok(yes.into())
}
fn escape(vm: &mut Vm, c: &Call) -> Res<Value> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    // By code units, for a half of a pair has to come through as it is.
    let units: Vec<u16> = t.units().collect();
    let mut out: Vec<u16> = Vec::with_capacity(units.len());
    for (i, &u) in units.iter().enumerate() {
        let c = char::from_u32(u32::from(u)).filter(char::is_ascii);
        let digit_first = c.is_some_and(|c| c.is_ascii_digit())
            && (i == 0 || (i == 1 && units[0] == u16::from(b'-')));
        match c {
            Some('\0') => out.push(0xFFFD),
            Some(c) if c.is_ascii_control() || digit_first => {
                out.extend(format!("\\{:x} ", c as u32).encode_utf16());
            }
            Some('-') if units.len() == 1 => out.extend("\\-".encode_utf16()),
            Some(c) if !(c.is_ascii_alphanumeric() || c == '-' || c == '_') => {
                out.extend([u16::from(b'\\'), u]);
            }
            _ => out.push(u),
        }
    }
    let t = Text::from_units(out);
    Ok(conv::value(vm, &t))
}

/// The window has another size.
pub fn resized(vm: &mut Vm) -> Res<()> {
    // Whoever hears of it finds that images have chosen by the new size.
    crate::image::room_changed(vm)?;
    watch::look(vm)
}

/// The text of a `style` element's or linked sheet's rules, if a script has
/// changed them since they were read. What the element says itself holds
/// otherwise.
pub fn changed_sheet_text(vm: &mut Vm, owner: NodeId) -> Option<String> {
    let s = sheets::of(vm, owner)?;
    if s.disabled.get() && s.title.borrow().is_empty() {
        return Some(String::new());
    }
    s.changed.get().then(|| with_media(&s))
}
/// The texts of the sheets a script gave a document or shadow root.
pub fn adopted_sheet_texts(vm: &mut Vm, root: NodeId) -> Vec<String> {
    let all = sheets::adopted(vm, root);
    let used = all.iter().filter(|s| !s.disabled.get());
    used.map(with_media).collect()
}
/// A sheet's text on its own, with the media it is for around it when they
/// are not said elsewhere.
fn with_media(s: &std::rc::Rc<rules::Sheet>) -> String {
    let media = media::text(&s.media.borrow());
    if s.made_in.is_none() || media.is_empty() {
        return s.text();
    }
    format!("@media {media} {{\n{}\n}}", s.text())
}

/// The element whose styles a node is shown with.
fn styled(vm: &mut Vm, n: NodeId) -> Option<cascade::Key> {
    if page(vm).dom.is_element(n) {
        return Some((n, 0));
    }
    cascade::above(vm, (n, 0))
}
/// Whether a node takes part in the page as it is shown: nothing it is in has
/// `display: none`. What is there but invisible, [`value`] tells of.
pub fn is_shown(vm: &mut Vm, n: NodeId) -> bool {
    cascade::is_shown(vm, n)
}
/// Whether the pointer would look like a hand over a node, by which many
/// pages tell that something can be clicked.
pub fn has_pointer_cursor(vm: &mut Vm, n: NodeId) -> bool {
    let Some(k) = styled(vm, n) else {
        return false;
    };
    let v = cascade::named(vm, k, "cursor");
    v.rsplit(' ').next() == Some("pointer")
}
/// The computed value of a property on an element, in the spelling a script
/// gets from `getComputedStyle`: a longhand, or a custom property with its two
/// dashes. No script runs for this.
pub fn value(vm: &mut Vm, n: NodeId, name: &str) -> String {
    let Some(k) = styled(vm, n) else {
        return String::new();
    };
    if name.starts_with("--") {
        return cascade::custom_shown(vm, k, name);
    }
    match props::find(name) {
        Some(props::Prop::Long(i)) => cascade::value(vm, k, i).to_string(),
        _ => String::new(),
    }
}
/// The same as a number of pixels, for a value that is a length.
pub fn pixels(vm: &mut Vm, n: NodeId, name: &str) -> Option<f64> {
    compute::pixels(&value(vm, n, name))
}

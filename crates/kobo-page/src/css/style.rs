//! `element.style` and the other objects that hold declarations.

use super::cascade;
use super::decl::{block_of, put_together, Block, Decl, Holds, Name, Val};
use super::objects::{css, make, thing, this, SharedBlock, Thing};
use super::props::{self, Prop as Property};
use super::sized;
use super::value::number;
use crate::conv;
use crate::error::dom_error;
use crate::idl::{illegal_this, op, ro, rw, same, Interface, INTERFACE};
use crate::layout::{wait_for, What};
use crate::page::page;
use kobo_dom::select::PseudoElement;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::atom::Atom;
use kobo_js::data::Kind;
use kobo_js::heap::flag;
use kobo_js::shape::attr;
use kobo_js::vm::HostClass;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::cell::RefCell;
use std::rc::Rc;

pub static STYLE_DECLARATION: Interface = Interface {
    name: "CSSStyleDeclaration",
    attrs: &[
        rw("cssText", text, set_text),
        ro("length", length),
        ro("parentRule", parent_rule),
    ],
    methods: &[
        op("item", 1, item),
        op("getPropertyValue", 1, value),
        op("getPropertyPriority", 1, priority),
        op("setProperty", 2, set_property),
        op("removeProperty", 1, remove_property),
    ],
    later: Some(|vm, i, proto| {
        crate::lists::iterable_values(vm, i, proto);
    }),
    ..INTERFACE
};
pub static STYLE_PROPERTIES: Interface = Interface {
    name: "CSSStyleProperties",
    parent: Some(&STYLE_DECLARATION),
    setup: Some(|vm, _, proto, _| accessors(vm, proto)),
    ..INTERFACE
};

/// The declarations of other rules have a fixed list of names.
macro_rules! descriptors {
    ($($id:ident $name:literal $list:literal $holds:expr;)*) => {
        $(pub static $id: Interface = Interface {
            name: $name,
            parent: Some(&STYLE_DECLARATION),
            later: Some(|vm, _, proto| few_accessors(vm, proto, $list, $holds)),
            ..INTERFACE
        };)*
    };
}
descriptors! {
    PAGE_DESCRIPTORS "CSSPageDescriptors" 0 PAGE_NAMES;
    FONT_FACE_DESCRIPTORS "CSSFontFaceDescriptors" 1 FONT_FACE_NAMES;
    POSITION_DESCRIPTORS "CSSPositionTryDescriptors" 2 POSITION_NAMES;
    FUNCTION_DESCRIPTORS "CSSFunctionDescriptors" 3 FUNCTION_NAMES;
}
const FUNCTION_NAMES: &[&str] = &[super::decl::RESULT];
const PAGE_NAMES: &[&str] = &[
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "size",
    "page-orientation",
    "marks",
    "bleed",
];
const FONT_FACE_NAMES: &[&str] = &[
    "src",
    "font-family",
    "font-style",
    "font-weight",
    "font-stretch",
    "font-width",
    "font-size",
    "size-adjust",
    "unicode-range",
    "font-feature-settings",
    "font-variation-settings",
    "font-named-instance",
    "font-display",
    "font-language-override",
    "ascent-override",
    "descent-override",
    "line-gap-override",
];
const POSITION_NAMES: &[&str] = &[
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-block",
    "margin-block-start",
    "margin-block-end",
    "margin-inline",
    "margin-inline-start",
    "margin-inline-end",
    "inset",
    "inset-block",
    "inset-block-start",
    "inset-block-end",
    "inset-inline",
    "inset-inline-start",
    "inset-inline-end",
    "top",
    "left",
    "right",
    "bottom",
    "width",
    "min-width",
    "max-width",
    "height",
    "min-height",
    "max-height",
    "block-size",
    "min-block-size",
    "max-block-size",
    "inline-size",
    "min-inline-size",
    "max-inline-size",
    "place-self",
    "align-self",
    "justify-self",
    "position-anchor",
    "position-area",
];
const FEW: u32 = 1 << 17;
fn few_accessors(vm: &mut Vm, proto: Obj, list: u32, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        let data = FEW | list << 8 | i as u32;
        pair(vm, proto, name, data);
        if name.contains('-') {
            pair(vm, proto, &camel(name), data);
        }
    }
}

pub fn install(vm: &mut Vm) {
    for i in [
        &STYLE_PROPERTIES,
        &PAGE_DESCRIPTORS,
        &FONT_FACE_DESCRIPTORS,
        &POSITION_DESCRIPTORS,
        &FUNCTION_DESCRIPTORS,
    ] {
        crate::idl::install(vm, i);
    }
    for name in ["HTMLElement", "SVGElement", "MathMLElement"] {
        if let Some(proto) = page(vm).proto_named(name) {
            crate::idl::members(vm, proto, &[rw("style", inline, set_inline)], &[]);
        }
    }
}

// ---- A property for every property ----

/// Hundreds of names, each with a getter and a setter: a pair is made when a
/// script first asks for it.
fn accessors(vm: &mut Vm, proto: Obj) {
    let class = page(vm).claim_class("style");
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: false,
            item: None,
            get: |vm, proto, _, key| {
                let of = vm.realm_of(proto);
                vm.in_realm(of, |vm| accessor(vm, proto, key));
                Ok(None)
            },
            set: None,
            delete: None,
            keys: Some(|vm, proto, _| {
                let of = vm.realm_of(proto);
                vm.in_realm(of, |vm| {
                    for name in all_names() {
                        let key = vm.intern(&name);
                        accessor(vm, proto, key);
                    }
                });
                vec![]
            }),
        },
    );
    let o = vm.heap.obj_mut(proto);
    o.kind = Kind::Page { class, id: 0 };
    o.flags |= flag::EXOTIC;
}
fn accessor(vm: &mut Vm, proto: Obj, key: Atom) {
    if key.is_symbol() || key.index().is_some() {
        return;
    }
    let name = crate::lists::atom_text(vm, key).to_str();
    let Some(p) = by_script_name(&name) else {
        return;
    };
    if !page(vm).part::<super::objects::Made>().0.insert(key) {
        return;
    }
    // Breaks have old names, with words of their own for the same thing.
    let is_break = matches!(p, Property::Long(i) if props::long(i).name.starts_with("break-"));
    let is_it = |old: &&str| name == *old || name.eq_ignore_ascii_case(&camel(old));
    let old = props::OLD_BREAKS.iter().position(|o| is_break && is_it(o));
    let data = match (old, p) {
        (Some(i), _) => OLD | i as u32,
        (_, Property::Long(i)) => u32::from(i),
        (_, Property::Short(i)) => SHORT | u32::from(i),
    };
    pair(vm, proto, &name, data);
}
fn pair(vm: &mut Vm, proto: Obj, name: &str, data: u32) {
    let key = vm.intern(name);
    let get = vm.intern(&format!("get {name}"));
    let get = vm.new_native_data(get, 0, get_one, data);
    vm.root(get.into());
    let set = vm.intern(&format!("set {name}"));
    let set = vm.new_native_data(set, 1, set_one, data);
    vm.root(set.into());
    let pair = vm.heap.pair(get.into(), set.into());
    vm.put_new(proto, key, pair, attr::E | attr::C | attr::ACCESSOR);
}
const SHORT: u32 = 1 << 16;
const OLD: u32 = 1 << 18;
/// `background-color`, `backgroundColor`, `WebkitTransform`, and the rest.
/// A property as style sheets name it, from the name scripts have for it.
pub fn sheet_name(name: &str) -> Option<String> {
    if name.starts_with("--") {
        return Some(name.into());
    }
    if name.contains('-') {
        return None;
    }
    Some(match by_script_name(name)? {
        Property::Long(p) => props::long(p).name.into(),
        Property::Short(s) => props::short(s).name.into(),
    })
}
fn by_script_name(name: &str) -> Option<Property> {
    if name == "cssFloat" {
        return props::find("float");
    }
    if !name.bytes().any(|b| b.is_ascii_uppercase()) {
        return props::find(name);
    }
    if name.contains('-') {
        return None;
    }
    let mut out = String::with_capacity(name.len() + 4);
    if name.starts_with("webkit") {
        out.push('-');
    }
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    let p = props::find(&out)?;
    // A capital at the start is only for names that begin with a dash.
    (out.starts_with('-') == (name.starts_with("webkit") || name.starts_with("Webkit")))
        .then_some(p)
}
/// The name that scripts have for a property.
pub fn name_in_script(name: &Name) -> String {
    match name {
        Name::Custom(name) => name.to_string(),
        Name::Long(p) => match props::long(*p).name {
            "float" => "cssFloat".into(),
            x => camel(x),
        },
    }
}
pub(super) fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in name.trim_start_matches('-').chars() {
        if c == '-' {
            up = true;
        } else if std::mem::take(&mut up) {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}
fn all_names() -> Vec<String> {
    let mut out = vec!["cssFloat".to_string()];
    for name in props::all_names() {
        let camel = camel(name);
        if name.starts_with('-') {
            let mut c = camel.chars();
            if let Some(first) = c.next() {
                out.push(first.to_ascii_uppercase().to_string() + c.as_str());
            }
        }
        out.push(camel);
        if name.contains('-') {
            out.push(name.to_string());
        }
    }
    out
}
fn named(data: u32) -> &'static str {
    if data & FEW != 0 {
        let list = [PAGE_NAMES, FONT_FACE_NAMES, POSITION_NAMES, FUNCTION_NAMES];
        let list = list[data as usize >> 8 & 3];
        return list[data as usize & 0xFF];
    }
    let i = data as u16;
    if data & OLD != 0 {
        return props::OLD_BREAKS[usize::from(i)];
    }
    props::name(if data & SHORT == 0 {
        Property::Long(i)
    } else {
        Property::Short(i)
    })
}
fn get_one(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    wait_to_read(vm, &t, named(c.data))?;
    let s = text_of(vm, &t, named(c.data));
    Ok(vm.new_str(&s))
}
fn set_one(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    let v = c.arg(vm, 0);
    let v = conv::text_null_empty(vm, v)?.to_str();
    let name = named(c.data);
    change(vm, &t, |b| {
        if v.is_empty() {
            b.remove(name)
        } else {
            b.set(name, &v, false)
        }
    })?;
    Ok(Value::UNDEFINED)
}

// ---- The block behind an object ----

fn this_style(vm: &mut Vm, c: &Call) -> Res<Thing> {
    match this(vm, c)? {
        t @ (Thing::Inline(_) | Thing::Style(_) | Thing::Computed(..)) => Ok(t),
        _ => illegal_this(vm),
    }
}
/// Reads the `style` attribute of an element whose page has rules for them, so
/// that it hears at once of one that they do not allow.
pub fn ask_about_inline(vm: &mut Vm, n: NodeId) {
    // One that says what is remembered between frames is read before the first.
    let dom = &page(vm).dom;
    if let Some(t) = dom.attr(n, &local_name!("style")) {
        super::decl::look_ahead(&t.to_str());
    }
    if crate::csp::has_rules(vm, n) {
        inline_block(vm, n);
    }
}
/// Reads all `style` attributes of a document there are so far: a rule that
/// comes in with the page goes only for what stands after it.
pub fn read_all_inline(vm: &mut Vm, doc: NodeId) {
    let dom = &page(vm).dom;
    let all: Vec<NodeId> = dom
        .descendants(doc)
        .filter(|&n| dom.is_element(n) && dom.has_attr(n, &local_name!("style")))
        .collect();
    for n in all {
        inline_block(vm, n);
    }
}
/// The declarations of an element's `style` attribute. They are read once for
/// each text it has.
pub fn inline_block(vm: &mut Vm, n: NodeId) -> Option<SharedBlock> {
    let p = page(vm);
    let text = p.dom.attr(n, &local_name!("style"))?.clone();
    if let Some((t, b)) = css(vm).inline.get(&n) {
        if *t == text {
            return Some(b.clone());
        }
    }
    // What a script has set one by one has its block already and is not asked
    // about, as the page's rules want it.
    let what = crate::csp::What::StyleHere;
    if crate::csp::has_rules(vm, n) && !crate::csp::may_run(vm, Some(n), what, &text.to_str()) {
        let none = SharedBlock::default();
        css(vm).inline.insert(n, (text, none.clone()));
        return Some(none);
    }
    let holds = Holds::of_page(crate::document::is_old(&page(vm).dom, n));
    let block = match css(vm).alike.get(&text) {
        Some(b) if b.borrow().holds == holds => b,
        _ => {
            let source = text.to_str();
            let source = kobo_dom::token::preprocess(&source);
            let mut block = block_of(&source, holds);
            block.list.shrink_to_fit();
            let block = Rc::new(RefCell::new(block));
            css(vm).alike.keep(&text, &block);
            block
        }
    };
    css(vm).inline.insert(n, (text, block.clone()));
    Some(block)
}
fn read<R>(vm: &mut Vm, t: &Thing, f: impl FnOnce(&Block) -> R) -> R {
    match t {
        Thing::Inline(n) => match inline_block(vm, *n) {
            Some(b) => f(&b.borrow()),
            None => f(&Block::default()),
        },
        Thing::Style(r) => match r.what.body() {
            Some(b) => f(&b.get()),
            None => f(&Block::default()),
        },
        _ => f(&Block::default()),
    }
}
/// Has done what a value hangs on. A script may be put aside for that.
fn wait_to_read(vm: &mut Vm, t: &Thing, name: &str) -> Res<()> {
    let Thing::Computed(n, Some(which)) = *t else {
        return Ok(());
    };
    if cascade::hangs_on_a_frame(vm, n) {
        wait_for(vm, What::Boxes)?;
        crate::layout::refresh_for_script(vm);
    }
    wait_for(vm, What::Styles)?;
    super::moving::heed(vm);
    let edge = name.starts_with("padding-") || name.starts_with("margin-");
    let is_placed = is_inset(name) && &*cascade::named(vm, (n, which), "position") != "static";
    let is_share = |vm: &mut Vm, name: &str| {
        let all = match props::find(name) {
            Some(Property::Long(i)) => vec![i],
            Some(Property::Short(i)) => props::longs_of(i).to_vec(),
            None => Vec::new(),
        };
        all.into_iter().any(|p| {
            let v = cascade::value(vm, (n, which), p);
            v.contains('%') || v.contains("calc(")
        })
    };
    let size = matches!(name, "width" | "height" | "inline-size" | "block-size");
    let size = size || name == "grid" || name.starts_with("grid-template");
    match size || is_placed || edge && is_share(vm, name) || cascade::hangs_on_boxes(vm, n) {
        true => {
            wait_for(vm, What::Boxes)?;
            match crate::boxes::unseen::ask(vm, n) {
                true => wait_for(vm, What::Boxes),
                false => Ok(()),
            }
        }
        false => Ok(()),
    }
}
/// The value of any property, a computed one if that is what was asked for.
pub(super) fn text_of(vm: &mut Vm, t: &Thing, name: &str) -> String {
    let Thing::Computed(n, which) = t else {
        return read(vm, t, |b| {
            let v = b.value(name);
            let there = v.is_empty() && name.starts_with("--");
            // One that holds nothing is not one that is not there.
            match there && b.find(&Name::Custom(name.into())).is_some() {
                true => " ".into(),
                false => v,
            }
        });
    };
    let Some(which) = which.filter(|_| cascade::is_styled(vm, *n)) else {
        return String::new();
    };
    super::moving::asked(vm, (*n, which));
    if super::motion::is_on(page(vm)) {
        // Whoever asks for a style has seen the element as it is.
        cascade::held(vm, (*n, which));
        super::motion::remember(vm);
    }
    // Styles that ask how large a box is are known once it is laid out.
    if cascade::hangs_on_boxes(vm, *n) && crate::layout::is_there(page(vm)) {
        crate::layout::refresh_for_script(vm);
    }
    let k = (*n, which);
    if name.starts_with("--") {
        let now = match super::moving::is_any(vm) {
            true => super::moving::read(vm, k, &Name::Custom(name.into())),
            false => None,
        };
        return match now {
            Some(v) => v.to_string(),
            None => cascade::custom_shown(vm, k, name),
        };
    }
    let knew = super::value::has_shares_of_containers();
    if let (0, Some(Property::Long(i))) = (which, props::find(name)) {
        if let Some(v) = crate::svg::moves::style(vm, *n, props::long(i).name) {
            return v;
        }
    }
    let v = computed(vm, k, name).unwrap_or_default();
    if !knew && super::value::has_shares_of_containers() {
        // The first share of a container there is, which nobody has measured
        // yet.
        return text_of(vm, t, name);
    }
    let by = cascade::zoom(vm, k);
    let plain = |name: &str, v: String| match by == 1.0 {
        true => v,
        false => super::compute::unzoomed(name, &v, by),
    };
    match props::find(name) {
        Some(Property::Long(i)) if !super::moving::is_any(vm) => {
            if let Some(old) = props::to_old(name, &v) {
                return old.into();
            }
            let name = props::long(i).name;
            let v = used(vm, k, name, &v).unwrap_or(v);
            plain(name, v)
        }
        Some(Property::Long(i)) => {
            let i = physical_of(vm, k, i);
            let old = name;
            let name = props::long(i).name;
            let v = match super::moving::read(vm, k, &Name::Long(i)) {
                // The layout has only seen where it ends, but knows best what
                // a word comes to.
                Some(v) if hangs_on_contents(name, &v) => {
                    let laid = size_as_if(vm, k, name, &v);
                    laid.or_else(|| share_of_around(vm, k, name, &v))
                        .unwrap_or(v.to_string())
                }
                // How far a side is from its place only tells something of a
                // box that is moved, and is worked out as at any other time.
                Some(v)
                    if is_size(name)
                        && !is_inset(name)
                        && v.contains(|c: char| c.is_ascii_digit()) =>
                {
                    share_of_around(vm, k, name, &v).unwrap_or(v.to_string())
                }
                now => {
                    let v = now.map_or(v, |v| v.to_string());
                    used(vm, k, name, &v).unwrap_or(v)
                }
            };
            match props::to_old(old, &v) {
                Some(old) => old.into(),
                None => plain(name, v),
            }
        }
        _ => v,
    }
}
/// The longhand for a side of the box that a logical one is about.
pub fn physical_of(vm: &mut Vm, k: cascade::Key, p: u16) -> u16 {
    let m = cascade::base(vm, k).mode;
    let from_far = m.right_to_left != m.upward;
    props::physical(p, m.vertical, m.block_from_far, from_far)
}
/// What the styles come to, whatever the layout made of it.
pub(super) fn computed(vm: &mut Vm, k: cascade::Key, name: &str) -> Option<String> {
    if name.starts_with("--") {
        return cascade::custom(vm, k, name).map(|v| v.to_string());
    }
    Some(match props::find(name)? {
        Property::Long(i) => cascade::value(vm, k, i).to_string(),
        Property::Short(i) => {
            let longs = props::longs_of(i).iter();
            let moves = super::moving::is_any(vm);
            let is_edge = ["margin", "padding"].iter().any(|e| name.starts_with(e))
                || matches!(name, "grid" | "grid-template");
            let by = cascade::zoom(vm, k);
            let mut one = |l: u16| {
                let l = if moves { physical_of(vm, k, l) } else { l };
                let now = match moves {
                    true => super::moving::read(vm, k, &Name::Long(l)),
                    false => None,
                };
                let v = now.unwrap_or_else(|| cascade::value(vm, k, l));
                let name = props::long(l).name;
                if name == "text-decoration-color" {
                    // The color of the letters goes without saying.
                    let said = cascade::given(vm, k, l);
                    if said.eq_ignore_ascii_case("currentcolor") {
                        return said;
                    }
                }
                let as_laid = is_edge.then(|| used(vm, k, name, &v)).flatten();
                let v = as_laid.map_or(v, |v| v.into());
                match by == 1.0 {
                    true => v,
                    false => super::compute::unzoomed(name, &v, by).into(),
                }
            };
            let vals: Vec<Val> = longs.map(|l| Val::Text(one(*l))).collect();
            let vals: Vec<&Val> = vals.iter().collect();
            put_together(i, &vals)
        }
    })
}
fn is_size(name: &str) -> bool {
    matches!(
        name,
        "width" | "height" | "left" | "right" | "top" | "bottom"
    ) || name.starts_with("margin-")
        || name.starts_with("padding-")
}
/// Whether a size is told as the layout finds it, and by what is in the box.
fn hangs_on_contents(name: &str, v: &str) -> bool {
    // What a share of a height is of may hang on what is in the box around.
    let is_open = name == "height" && v.contains('%');
    let is_named = v.starts_with(sized::OPENS) || sized::is_word(v);
    matches!(name, "width" | "height") && (is_open || is_named)
}
/// What the layout would make of a size that it has not seen, as the box is
/// only on its way to another one.
fn size_as_if(vm: &mut Vm, k: cascade::Key, name: &str, v: &str) -> Option<String> {
    if k.1 != 0 || !crate::layout::is_there(page(vm)) || !has_size(vm, k) {
        return None;
    }
    crate::layout::refresh_for_script(vm);
    let axis = usize::from(name == "height");
    let b = crate::boxes::resized::as_if(vm, k.0, axis, v)?;
    Some(size_told(vm, k, name, &b))
}
/// Whether its style says how large the box of an element is.
fn has_size(vm: &mut Vm, k: cascade::Key) -> bool {
    match &*cascade::named(vm, k, "display") {
        "none" | "contents" => false,
        "inline" => is_replaced(vm, k.0),
        _ => true,
    }
}
fn size_told(vm: &mut Vm, k: cascade::Key, name: &str, b: &crate::layout::ElementBox) -> String {
    let whole = &*cascade::named(vm, k, "box-sizing") == "border-box";
    let r = if whole { b.border } else { b.content };
    // Logical names follow the lines.
    let across = matches!(name, "width" | "inline-size");
    let across = across != (b.vertical && name.ends_with("-size"));
    let n = if across { r.width } else { r.height };
    number(n) + "px"
}
/// A size with percentages in pixels, by the box around it.
fn share_of_around(vm: &mut Vm, k: cascade::Key, name: &str, v: &str) -> Option<String> {
    let is_size = matches!(
        name,
        "width" | "height" | "left" | "right" | "top" | "bottom"
    ) || name.starts_with("margin-")
        || name.starts_with("padding-");
    if k.1 != 0 || !is_size || !v.contains('%') || !crate::layout::is_there(page(vm)) {
        return None;
    }
    if is_inset(name) && &*cascade::named(vm, k, "position") == "static" {
        // What stays in its place is not put anywhere by it.
        return None;
    }
    crate::layout::refresh_for_script(vm);
    let b = crate::layout::element(page(vm), k.0)?;
    let around = match b.container {
        Some(c) => crate::layout::element(page(vm), c)?.content,
        None => crate::layout::viewport(page(vm)),
    };
    let whole = match name {
        "height" | "top" | "bottom" => around.height,
        _ => around.width,
    };
    let env = cascade::base(vm, k).env;
    let n = super::compute::share(v, &env, whole)?;
    // These are told in the steps that the layout has for them.
    let is_edge = name == "width" || name.starts_with("margin-") || name.starts_with("padding-");
    let n = if is_edge {
        (n * 64.0).round() / 64.0
    } else {
        n
    };
    Some(number(n) + "px")
}
/// What the layout made of a size: scripts have always been told that instead
/// of what the styles ask for, where there is a box.
fn used(vm: &mut Vm, k: cascade::Key, name: &str, v: &str) -> Option<String> {
    if let Some(v) = placed(vm, k, name, v) {
        return Some(v);
    }
    if is_inset(name) {
        return used_inset(vm, k, name, v);
    }
    if k.1 == 0 && matches!(name, "width" | "height") && !v.ends_with("px") {
        if let Some(n) = crate::svg::shape::used_side(vm, k.0, name, v) {
            return Some(number(n) + "px");
        }
    }
    if name == "caret-color" && v == "auto" {
        return Some(cascade::named(vm, k, "color").to_string());
    }
    if name == "animation-duration" && v.contains("auto") {
        // One that goes by the clock is over at once if nobody says how long it
        // is, and that is what scripts were told before there were others.
        let by_clock = &*cascade::named(vm, k, "animation-timeline") == "auto";
        return by_clock.then(|| v.replace("auto", "0s"));
    }
    let size = matches!(name, "width" | "inline-size" | "height" | "block-size");
    let edge = name.starts_with("padding-") || name.starts_with("margin-");
    let is_auto = v == "auto" && name.starts_with("margin-");
    let open = edge && (is_auto || v.contains('%') || v.contains("calc("));
    let tracks = matches!(name, "grid-template-columns" | "grid-template-rows");
    let is_spot = matches!(name, "transform-origin" | "perspective-origin");
    let is_shared = name == "transform" && v.contains('%');
    let is_asked = size || open || tracks || is_spot || is_shared;
    if k.1 != 0 && size && crate::layout::is_there(page(vm)) {
        // One made before or after what is in an element has a box as well.
        crate::layout::refresh_for_script(vm);
        let whole = &*cascade::named(vm, k, "box-sizing") == "border-box";
        let (size, vertical) = crate::boxes::query::size_beside(vm, k, whole)?;
        let across = matches!(name, "width" | "inline-size");
        let across = across != (vertical && name.ends_with("-size"));
        return Some(number(size[usize::from(!across)]) + "px");
    }
    if k.1 != 0 || !is_asked || !crate::layout::is_there(page(vm)) {
        return None;
    }
    let display = cascade::named(vm, k, "display");
    if matches!(&*display, "none" | "contents") {
        return None;
    }
    if tracks {
        if !display.contains("grid") {
            return None;
        }
        crate::layout::refresh_for_script(vm);
        let i = usize::from(name.ends_with("rows"));
        let p = page(vm);
        return p.part_ref::<crate::boxes::Boxes>()?.tracks_of(p, k.0, i);
    }
    crate::layout::refresh_for_script(vm);
    if is_spot || is_shared {
        let env = cascade::base(vm, k).env;
        let room = room_of(vm, k.0)?;
        if is_shared {
            let whole = |t: &str, i: usize| super::compute::share(t, &env, room[i]);
            return super::matrix::of(&crate::boxes::look::with_shares(v, &whole));
        }
        // Parts of a drawing turn about its corner if no style says otherwise.
        let of_drawing = page(vm)
            .dom
            .element(k.0)
            .is_some_and(|e| e.name.ns == kobo_dom::ns!(svg) && &*e.name.local != "svg");
        let is_said = cascade::names(vm, k).has(props::id(name));
        if of_drawing && name == "transform-origin" && !is_said {
            return Some("0px 0px".into());
        }
        let mut all = super::decl::words(v);
        for (w, whole) in all.iter_mut().zip(room) {
            *w = number(super::compute::share(w, &env, whole)?) + "px";
        }
        if all.get(2).is_some_and(|w| w == "0px") {
            all.pop();
        }
        return Some(all.join(" "));
    }
    let b = crate::layout::element(page(vm), k.0)?;
    if open {
        let m = cascade::base(vm, k).mode;
        let far = m.right_to_left != m.upward;
        let side = props::physical(props::id(name), m.vertical, m.block_from_far, far);
        let p = page(vm);
        let boxes = p.part_ref::<crate::boxes::Boxes>();
        if let Some(n) = boxes.and_then(|b| b.edge(p, k.0, props::long(side).name)) {
            return Some(number(n) + "px");
        }
        if is_auto {
            return None;
        }
        // Shares of the width of what is around it.
        let whole = match b.container {
            Some(c) => crate::layout::element(page(vm), c)?.content.width,
            None => crate::layout::viewport(page(vm)).width,
        };
        let env = cascade::base(vm, k).env;
        return super::compute::share(v, &env, whole).map(|n| number(n) + "px");
    }
    // What goes along in lines has no size of its own.
    let in_lines = &*display == "inline" || display.starts_with("ruby");
    if in_lines && !is_replaced(vm, k.0) {
        // A fieldset lays its title out as a block without changing the
        // computed display. Other legends can still be ordinary inlines.
        let p = page(vm);
        if !p.dom.is_html(k.0, &local_name!("legend"))
            || !p
                .part_ref::<crate::boxes::Boxes>()
                .is_some_and(|boxes| boxes.is_rendered_legend(p, k.0))
        {
            return None;
        }
    }
    Some(size_told(vm, k, name, &b))
}
/// The same for a box that is placed by another one.
pub(super) fn placed(vm: &mut Vm, k: cascade::Key, name: &str, v: &str) -> Option<String> {
    use crate::boxes::anchors;
    if !anchors::is_about(name) || !crate::layout::is_there(page(vm)) {
        return None;
    }
    let tries = cascade::named(vm, k, "position-try-fallbacks");
    let area = cascade::named(vm, k, "position-area");
    let is_plain = (&*tries, &*area) == ("none", "none") && !v.contains("anchor");
    if is_plain && !(v == "auto" && anchors::is_centered(vm, k)) {
        return None;
    }
    crate::layout::refresh_for_script(vm);
    let m = cascade::base(vm, k).mode;
    let far = m.right_to_left != m.upward;
    let p = props::physical(props::id(name), m.vertical, m.block_from_far, far);
    anchors::told(vm, k, props::long(p).name)
}
fn is_inset(name: &str) -> bool {
    matches!(name, "top" | "right" | "bottom" | "left") || name.starts_with("inset-")
}
/// How far something that is not where it would be by itself is from a side of
/// what is around it, in pixels.
fn used_inset(vm: &mut Vm, k: cascade::Key, name: &str, v: &str) -> Option<String> {
    let position = cascade::named(vm, k, "position");
    if &*position == "static" || k.1 != 0 || !crate::layout::is_there(page(vm)) {
        return None;
    }
    crate::layout::refresh_for_script(vm);
    let m = cascade::base(vm, k).mode;
    let far = m.right_to_left != m.upward;
    let side = props::physical(props::id(name), m.vertical, m.block_from_far, far);
    let sides = ["top", "right", "bottom", "left"];
    let i = sides.iter().position(|s| *s == props::long(side).name)?;
    let p = page(vm);
    let boxes = p.part_ref::<crate::boxes::Boxes>()?;
    let (from, room) = boxes.insets(p, k.0)?;
    let env = cascade::base(vm, k).env;
    let px = |v: &str| super::compute::share(v, &env, room[1 - i % 2]);
    let n = match (&*position, v) {
        ("sticky", "auto") => return None,
        ("relative", "auto") => {
            let other = cascade::named(vm, k, sides[(i + 2) % 4]);
            0.0 - px(&other).unwrap_or(0.0)
        }
        (_, "auto") => from[i],
        _ => px(v)?,
    };
    Some(number(n) + "px")
}
/// The room that shares in a transform are of: that within the border of a
/// box, and for a part of a drawing the box around it or the drawing.
fn room_of(vm: &mut Vm, n: NodeId) -> Option<[f64; 2]> {
    let own = crate::geometry::ask(vm, |b, p| b.has_box(n).then(|| b.offset_size(p, n)));
    if let Some(Some(size)) = own {
        return Some(size);
    }
    crate::svg::shape::moving_room(vm, n)
}
fn is_replaced(vm: &mut Vm, n: NodeId) -> bool {
    let tag = page(vm).dom.local(n);
    let all = ["img", "iframe", "video", "canvas", "svg", "object", "embed"];
    tag.is_some_and(|t| all.contains(&&**t))
}

/// `window.getComputedStyle(element, pseudo)`
/// The pseudo-element that a selector names and nothing else.
pub fn part_named(t: &str) -> Option<Rc<PseudoElement>> {
    let list = kobo_dom::select::parse(t, &Default::default()).ok()?;
    let [s] = &list.all[..] else { return None };
    let is_part = |p: &&kobo_dom::select::Part| !matches!(p, kobo_dom::select::Part::Any(_));
    let is_alone = s.parts.iter().filter(is_part).count() == 1;
    // A selector may be about all names at once, while this asks for one.
    let is_one = |e: &&Rc<PseudoElement>| {
        let of_all = e.arg.as_deref().is_some_and(|a| a.starts_with('*'));
        !(of_all && e.name.starts_with("view-transition-"))
    };
    is_alone.then(|| s.element().filter(is_one).cloned())?
}
pub fn get_computed(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let n = conv::element(vm, v)?;
    let which = c.arg(vm, 1);
    let mut number = Some(0);
    if !which.is_nullish() {
        let t = conv::text(vm, which)?.to_str();
        if t.starts_with(':') {
            number = part_named(&t).map(|e| {
                let e = match e.steers() {
                    true => super::steers::physical(&e, &cascade::base(vm, (n, 0)).mode),
                    false => e,
                };
                cascade::pseudo(vm, &e)
            });
        }
    }
    let owner = c.arg(vm, 0);
    Ok(make(vm, &STYLE_PROPERTIES, Thing::Computed(n, number), owner).into())
}

/// Changes a block. `f` says whether it did, and only then does anybody hear
/// of it.
pub(super) fn change(vm: &mut Vm, t: &Thing, f: impl FnOnce(&mut Block) -> bool) -> Res<()> {
    if let Thing::Style(r) = t {
        if r.what.body().is_some_and(|b| f(&mut b.change())) {
            r.touched();
            super::sheets::changed(vm);
        }
        return Ok(());
    }
    let Thing::Inline(n) = t else {
        return Err(dom_error(
            vm,
            "NoModificationAllowedError",
            "Computed styles cannot be written",
        ));
    };
    let n = *n;
    // A copy, for `cloneNode` and others may still use the old one.
    let mut block = match inline_block(vm, n) {
        Some(b) => b.borrow().clone(),
        None => Block::new(Holds::of_page(crate::document::is_old(&page(vm).dom, n))),
    };
    if !f(&mut block) {
        return Ok(());
    }
    let text = Text::from(&*block.text());
    let block = Rc::new(RefCell::new(block));
    css(vm).inline.insert(n, (text.clone(), block));
    page(vm).dom.set_attr(n, local_name!("style"), text);
    crate::changes::settle(vm)
}
/// Has the `style` attribute of an element say these values. It is written once
/// for all of them.
pub fn say(vm: &mut Vm, n: NodeId, all: &[(Name, Rc<str>)]) -> Res<()> {
    change(vm, &Thing::Inline(n), |b| {
        for (name, v) in all {
            b.set(&name.text(), v, false);
        }
        // The attribute is written even if it says the same as before.
        !all.is_empty()
    })
}
/// The names in a block, as its numbered properties give them.
pub fn count_names(vm: &mut Vm, t: &Thing) -> usize {
    if let Thing::Computed(n, which) = t {
        let Some(which) = which.filter(|_| cascade::is_styled(vm, *n)) else {
            return 0;
        };
        return props::sorted().len() + cascade::custom_names(vm, (*n, which)).len();
    }
    read(vm, t, |b| b.list.len())
}
/// One of [`names`], for scripts that ask for one after the other.
pub fn nth_name(vm: &mut Vm, t: &Thing, i: usize) -> Option<Rc<str>> {
    if let Thing::Computed(n, which) = t {
        let which = which.filter(|_| cascade::is_styled(vm, *n))?;
        let known = props::sorted();
        return match known.get(i) {
            Some(p) => Some(props::long(*p).name.into()),
            None => { cascade::custom_names(vm, (*n, which)).into_iter() }.nth(i - known.len()),
        };
    }
    read(vm, t, |b| b.list.get(i).map(name_of))
}
fn name_of(d: &Decl) -> Rc<str> {
    match &d.name {
        Name::Long(i) => props::long(*i).name.into(),
        Name::Custom(n) => n.clone(),
    }
}
pub fn names(vm: &mut Vm, t: &Thing) -> Vec<Rc<str>> {
    if let Thing::Computed(n, which) = t {
        let Some(which) = which.filter(|_| cascade::is_styled(vm, *n)) else {
            return Vec::new();
        };
        return computed_names(vm, (*n, which));
    }
    read(vm, t, |b| b.list.iter().map(name_of).collect())
}
pub(super) fn computed_names(vm: &mut Vm, k: cascade::Key) -> Vec<Rc<str>> {
    let known = props::sorted().iter().map(|i| props::long(*i).name.into());
    let mut all: Vec<Rc<str>> = known.collect();
    all.extend(cascade::custom_names(vm, k));
    all
}

fn inline(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let slot = page(vm).slots.style;
    let owner = c.this;
    same(vm, o, slot, |vm| {
        Ok(make(vm, &STYLE_PROPERTIES, Thing::Inline(n), owner).into())
    })
}
fn set_inline(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::forward(vm, c, "style", "cssText")
}

// ---- CSSStyleDeclaration ----

fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    let s = read(vm, &t, Block::text);
    Ok(vm.new_str(&s))
}
fn set_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    let v = c.arg(vm, 0);
    let v = conv::text(vm, v)?.to_str();
    change(vm, &t, |b| {
        let new = block_of(&kobo_dom::token::preprocess(&v), b.holds);
        b.list = new.list;
        true
    })?;
    Ok(Value::UNDEFINED)
}
fn length(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    let n = names(vm, &t).len();
    Ok(Value::from_u32(n as u32))
}
fn parent_rule(vm: &mut Vm, c: &Call) -> Res<Value> {
    match thing(vm, c.this) {
        Some(Thing::Inline(_) | Thing::Computed(..)) => Ok(Value::NULL),
        Some(Thing::Style(r)) => Ok(super::cssom::rule_object(vm, &r)),
        _ => illegal_this(vm),
    }
}
fn item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    crate::idl::need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = conv::unsigned_long(vm, i)?;
    let names = names(vm, &t);
    let s = names.get(i as usize).map_or("", |s| s);
    Ok(vm.new_str(s))
}
/// A property's name from a script. Only custom ones care about case.
fn name_arg(vm: &mut Vm, c: &Call) -> Res<String> {
    crate::idl::need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let s = conv::text(vm, v)?.to_str();
    Ok(if s.starts_with("--") {
        s
    } else {
        s.to_ascii_lowercase()
    })
}
fn value(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    let name = name_arg(vm, c)?;
    wait_to_read(vm, &t, &name)?;
    let s = text_of(vm, &t, &name);
    Ok(vm.new_str(&s))
}
fn priority(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    let name = name_arg(vm, c)?;
    let yes = read(vm, &t, |b| b.important(&name));
    Ok(vm.new_str(if yes { "important" } else { "" }))
}
fn set_property(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    crate::idl::need(vm, c, 2)?;
    let name = name_arg(vm, c)?;
    let v = c.arg(vm, 1);
    let v = conv::text_null_empty(vm, v)?.to_str();
    let p = c.arg(vm, 2);
    let p = if p.is_undefined() {
        String::new()
    } else {
        conv::text_null_empty(vm, p)?.to_str()
    };
    let important = p.eq_ignore_ascii_case("important");
    let empty = v.trim_matches([' ', '\t', '\n', '\r', '\x0c']).is_empty();
    change(vm, &t, |b| {
        if v.is_empty() || (empty && !name.starts_with("--")) {
            return b.remove(&name);
        }
        (important || p.is_empty()) && b.set(&name, &v, important)
    })?;
    Ok(Value::UNDEFINED)
}
fn remove_property(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this_style(vm, c)?;
    let name = name_arg(vm, c)?;
    let was = text_of(vm, &t, &name);
    change(vm, &t, |b| b.remove(&name))?;
    Ok(vm.new_str(&was))
}

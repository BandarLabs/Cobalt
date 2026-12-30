//! `document.styleSheets` and all that is in it, as objects.

use super::decl::Holds;
use super::media;
use super::objects::{in_rules, item, make, thing, this, Thing};
use super::rules::{self, Place, Refused, Rule, Sheet, What};
use super::sheets::{self, changed, sheets};
use super::style;
use crate::conv;
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, ro, rw, same, Interface, INTERFACE};
use crate::page::page;
use kobo_dom::NodeId;
use kobo_js::data::Kind;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::rc::{Rc, Weak};

static STYLE_SHEET: Interface = Interface {
    name: "StyleSheet",
    attrs: &[
        ro("type", |vm, c| {
            this_sheet(vm, c)?;
            Ok(vm.new_str("text/css"))
        }),
        ro("href", href),
        ro("ownerNode", owner_node),
        ro("parentStyleSheet", parent_sheet),
        ro("title", title),
        rw("media", sheet_media, set_sheet_media),
        rw("disabled", disabled, set_disabled),
    ],
    ..INTERFACE
};
pub static CSS_STYLE_SHEET: Interface = Interface {
    name: "CSSStyleSheet",
    parent: Some(&STYLE_SHEET),
    make: Some((0, construct)),
    attrs: &[
        ro("ownerRule", owner_rule),
        ro("cssRules", sheet_rules),
        ro("rules", sheet_rules),
    ],
    methods: &[
        op("insertRule", 1, insert_rule),
        op("deleteRule", 1, delete_rule),
        op("replace", 1, replace),
        op("replaceSync", 1, replace_sync),
        op("addRule", 0, add_rule),
        op("removeRule", 0, delete_rule).with(1),
    ],
    ..INTERFACE
};
static STYLE_SHEET_LIST: Interface = Interface {
    name: "StyleSheetList",
    attrs: &[ro("length", count)],
    methods: &[op("item", 1, get_item)],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static MEDIA_LIST: Interface = Interface {
    name: "MediaList",
    attrs: &[
        rw("mediaText", media_text, set_media_text),
        ro("length", count),
    ],
    methods: &[
        op("item", 1, get_item),
        op("appendMedium", 1, append_medium),
        op("deleteMedium", 1, delete_medium),
        op("toString", 0, media_text),
    ],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static CSS_RULE_LIST: Interface = Interface {
    name: "CSSRuleList",
    attrs: &[ro("length", count)],
    methods: &[op("item", 1, get_item)],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static CSS_RULE: Interface = Interface {
    name: "CSSRule",
    attrs: &[
        rw("cssText", rule_text, |vm, c| {
            this_rule(vm, c)?;
            Ok(Value::UNDEFINED)
        }),
        ro("parentRule", parent_rule),
        ro("parentStyleSheet", rule_sheet),
        ro("type", rule_type),
    ],
    consts: &[
        ("STYLE_RULE", 1),
        ("CHARSET_RULE", 2),
        ("IMPORT_RULE", 3),
        ("MEDIA_RULE", 4),
        ("FONT_FACE_RULE", 5),
        ("PAGE_RULE", 6),
        ("MARGIN_RULE", 9),
        ("NAMESPACE_RULE", 10),
        ("KEYFRAMES_RULE", 7),
        ("KEYFRAME_RULE", 8),
        ("COUNTER_STYLE_RULE", 11),
        ("SUPPORTS_RULE", 12),
        ("FONT_FEATURE_VALUES_RULE", 14),
    ],
    ..INTERFACE
};
static GROUPING: Interface = Interface {
    name: "CSSGroupingRule",
    parent: Some(&CSS_RULE),
    attrs: &[ro("cssRules", rule_rules)],
    methods: &[
        op("insertRule", 1, insert_rule),
        op("deleteRule", 1, delete_rule),
    ],
    ..INTERFACE
};
static CONDITION: Interface = Interface {
    name: "CSSConditionRule",
    parent: Some(&GROUPING),
    attrs: &[ro("conditionText", fact).with(CONDITION_TEXT)],
    ..INTERFACE
};

/// Interfaces that have a parent, attributes and nothing more.
macro_rules! rules {
    ($($id:ident $name:literal: $parent:expr, [$($attr:expr),* $(,)?])*) => {
        $(static $id: Interface = Interface {
            name: $name,
            parent: Some(&$parent),
            attrs: &[$($attr),*],
            ..INTERFACE
        };)*
        const SIMPLE: &[&Interface] = &[$(&$id),*];
    };
}
rules! {
    STYLE_RULE "CSSStyleRule": GROUPING, [
        rw("selectorText", fact, set_name).with(SELECTOR),
        rw("style", rule_style, set_rule_style),
        ro("styleMap", |vm, c| {
            let r = this_rule(vm, c)?;
            super::typed::of_rule(vm, c, r)
        }),
    ]
    NESTED "CSSNestedDeclarations": CSS_RULE, [rw("style", rule_style, set_rule_style)]
    IMPORT "CSSImportRule": CSS_RULE, [
        ro("href", fact).with(HREF), rw("media", rule_media, set_rule_media),
        ro("styleSheet", imported), ro("layerName", fact).with(LAYER_NAME),
        ro("supportsText", fact).with(SUPPORTS_TEXT),
    ]
    MEDIA "CSSMediaRule": CONDITION, [
        rw("media", rule_media, set_rule_media), ro("matches", fact).with(MATCHES),
    ]
    SUPPORTS "CSSSupportsRule": CONDITION, [ro("matches", fact).with(MATCHES)]
    CONTAINER "CSSContainerRule": CONDITION, [
        ro("containerName", fact).with(CONTAINER_NAME),
        ro("containerQuery", fact).with(CONTAINER_QUERY),
        ro("conditions", conditions),
    ]
    LAYER "CSSLayerBlockRule": GROUPING, [ro("name", fact).with(NAME)]
    LAYERS "CSSLayerStatementRule": CSS_RULE, [ro("nameList", name_list)]
    SCOPE "CSSScopeRule": GROUPING, [ro("start", fact).with(START), ro("end", fact).with(END)]
    STARTING "CSSStartingStyleRule": GROUPING, []
    PAGE "CSSPageRule": GROUPING, [
        rw("selectorText", fact, set_name).with(SELECTOR),
        rw("style", rule_style, set_rule_style),
    ]
    MARGIN "CSSMarginRule": CSS_RULE, [
        ro("name", fact).with(NAME), rw("style", rule_style, set_rule_style),
    ]
    KEYFRAME "CSSKeyframeRule": CSS_RULE, [
        rw("keyText", fact, set_name).with(KEYS), rw("style", rule_style, set_rule_style),
    ]
    FONT_FACE "CSSFontFaceRule": CSS_RULE, [rw("style", rule_style, set_rule_style)]
    COUNTER_STYLE "CSSCounterStyleRule": CSS_RULE, [
        rw("name", fact, set_name).with(NAME),
        rw("system", descriptor, set_descriptor).with(0),
        rw("symbols", descriptor, set_descriptor).with(1),
        rw("additiveSymbols", descriptor, set_descriptor).with(2),
        rw("negative", descriptor, set_descriptor).with(3),
        rw("prefix", descriptor, set_descriptor).with(4),
        rw("suffix", descriptor, set_descriptor).with(5),
        rw("range", descriptor, set_descriptor).with(6),
        rw("pad", descriptor, set_descriptor).with(7),
        rw("speakAs", descriptor, set_descriptor).with(8),
        rw("fallback", descriptor, set_descriptor).with(9),
    ]
    FONT_PALETTE "CSSFontPaletteValuesRule": CSS_RULE, [
        ro("name", fact).with(NAME), ro("fontFamily", descriptor).with(10),
        ro("basePalette", descriptor).with(11), ro("overrideColors", descriptor).with(12),
    ]
    POSITION_TRY "CSSPositionTryRule": CSS_RULE, [
        ro("name", fact).with(NAME), rw("style", rule_style, set_rule_style),
    ]
    FUNCTION_SAYS "CSSFunctionDeclarations": CSS_RULE, [ro("style", rule_style)]
    VIEW_TRANSITION "CSSViewTransitionRule": CSS_RULE, [
        ro("navigation", descriptor).with(13), ro("types", types),
    ]
    FONT_FEATURES "CSSFontFeatureValuesRule": CSS_RULE, [
        rw("fontFamily", fact, set_name).with(FAMILY),
        ro("annotation", feature_block).with(0), ro("ornaments", feature_block).with(1),
        ro("stylistic", feature_block).with(2), ro("swash", feature_block).with(3),
        ro("characterVariant", feature_block).with(4), ro("styleset", feature_block).with(5),
        ro("historicalForms", feature_block).with(6),
    ]
    NAMESPACE "CSSNamespaceRule": CSS_RULE, [
        ro("namespaceURI", fact).with(NAMESPACE_URI), ro("prefix", fact).with(PREFIX),
    ]
    PROPERTY "CSSPropertyRule": CSS_RULE, [
        ro("name", fact).with(NAME), ro("syntax", fact).with(SYNTAX),
        ro("inherits", fact).with(INHERITS), ro("initialValue", fact).with(INITIAL),
    ]
    CUSTOM_MEDIA "CSSCustomMediaRule": CSS_RULE, [
        ro("name", fact).with(NAME), ro("query", custom_query),
    ]
}
static KEYFRAMES: Interface = Interface {
    name: "CSSKeyframesRule",
    parent: Some(&CSS_RULE),
    attrs: &[
        rw("name", fact, set_name).with(NAME),
        ro("cssRules", rule_rules),
        ro("length", count),
    ],
    methods: &[
        op("appendRule", 1, append_key),
        op("deleteRule", 1, delete_key),
        op("findRule", 1, find_key),
    ],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};
static FUNCTION: Interface = Interface {
    name: "CSSFunctionRule",
    parent: Some(&GROUPING),
    attrs: &[
        ro("name", fact).with(NAME),
        ro("returnType", fact).with(RETURNS),
    ],
    methods: &[op("getParameters", 0, parameters)],
    ..INTERFACE
};
static FEATURE_MAP: Interface = Interface {
    name: "CSSFontFeatureValuesMap",
    attrs: &[ro("size", feature_map).with(0)],
    later: Some(|vm, i, proto| {
        crate::pairs::install(vm, i, proto, |vm, over, at| {
            let Some(Thing::Features(r, block)) = super::objects::thing(vm, over) else {
                return illegal_this(vm);
            };
            let What::FontFeatures { blocks, .. } = &r.what else {
                return illegal_this(vm);
            };
            let one = {
                let all = blocks.borrow();
                let map = all.iter().find(|b| b.0 == block);
                map.and_then(|m| m.1.get(at).cloned())
            };
            let Some((name, all)) = one else {
                return Ok(None);
            };
            let all = all.into_iter().map(Value::from_u32).collect();
            let all = vm.new_array(all).into();
            Ok(Some((vm.new_str(&name), all)))
        });
    }),
    methods: &[
        op("get", 1, feature_map).with(1),
        op("has", 1, feature_map).with(2),
        op("set", 2, feature_map).with(3),
        op("delete", 1, feature_map).with(4),
        op("clear", 0, feature_map).with(5),
    ],
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [
        &CSS_STYLE_SHEET,
        &STYLE_SHEET_LIST,
        &MEDIA_LIST,
        &CSS_RULE_LIST,
        &KEYFRAMES,
        &FEATURE_MAP,
        &FUNCTION,
    ] {
        crate::idl::install(vm, i);
    }
    for i in SIMPLE {
        crate::idl::install(vm, i);
    }
    for name in ["Document", "ShadowRoot"] {
        if let Some(proto) = page(vm).proto_named(name) {
            let adopted = rw("adoptedStyleSheets", adopted, set_adopted);
            crate::idl::members(vm, proto, &[ro("styleSheets", sheet_list), adopted], &[]);
        }
    }
    for name in ["HTMLStyleElement", "SVGStyleElement", "HTMLLinkElement"] {
        let Some(proto) = page(vm).proto_named(name) else {
            continue;
        };
        crate::idl::members(vm, proto, &[ro("sheet", element_sheet)], &[]);
        if name != "HTMLLinkElement" {
            let disabled = rw("disabled", style_disabled, set_style_disabled);
            crate::idl::members(vm, proto, &[disabled], &[]);
        }
    }
}

// ---- Objects ----

pub fn sheet_object(vm: &mut Vm, s: &Rc<Sheet>) -> Value {
    make(
        vm,
        &CSS_STYLE_SHEET,
        Thing::Sheet(s.clone()),
        Value::UNDEFINED,
    )
    .into()
}
pub fn rule_object(vm: &mut Vm, r: &Rc<Rule>) -> Value {
    let i = match &r.what {
        What::Style { .. } => &STYLE_RULE,
        What::Nested(b) if b.get().holds == Holds::Function => &FUNCTION_SAYS,
        What::Nested(_) => &NESTED,
        What::Import { .. } => &IMPORT,
        What::Media { .. } => &MEDIA,
        What::Supports { .. } => &SUPPORTS,
        What::Layer { .. } => &LAYER,
        What::Layers(_) => &LAYERS,
        What::Container { .. } => &CONTAINER,
        What::Scope { .. } => &SCOPE,
        What::Starting { .. } => &STARTING,
        What::Page { .. } => &PAGE,
        What::Margin { .. } => &MARGIN,
        What::Keyframes { .. } => &KEYFRAMES,
        What::Keyframe { .. } => &KEYFRAME,
        What::FontFace(_) => &FONT_FACE,
        What::CounterStyle { .. } => &COUNTER_STYLE,
        What::FontPalette { .. } => &FONT_PALETTE,
        What::PositionTry { .. } => &POSITION_TRY,
        What::Function { .. } => &FUNCTION,
        What::ViewTransition(_) => &VIEW_TRANSITION,
        What::FontFeatures { .. } => &FONT_FEATURES,
        What::Namespace { .. } => &NAMESPACE,
        What::Property { .. } => &PROPERTY,
        What::CustomMedia { .. } => &CUSTOM_MEDIA,
    };
    // A rule keeps the sheet it was found in, whatever becomes of that.
    let home = match r.home() {
        Some(s) => sheet_object(vm, &s),
        None => Value::UNDEFINED,
    };
    vm.root(home);
    make(vm, i, Thing::Rule(r.clone()), home).into()
}
fn count(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = match this(vm, c)? {
        Thing::SheetList(n) => sheets::listed(vm, n).len(),
        Thing::Media(m, _) => m.borrow().len(),
        t => match in_rules(&t, Vec::len) {
            Some(n) => n,
            None => return illegal_this(vm),
        },
    };
    Ok(Value::from_u32(n as u32))
}
fn get_item(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    need(vm, c, 1)?;
    let i = c.arg(vm, 0);
    let i = conv::unsigned_long(vm, i)?;
    Ok(item(vm, &t, i as usize).unwrap_or(Value::NULL))
}

fn sheet_list(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_node(vm, c)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let slot = page(vm).slots.style_sheets;
    let owner = c.this;
    same(vm, o, slot, |vm| {
        Ok(make(vm, &STYLE_SHEET_LIST, Thing::SheetList(n), owner).into())
    })
}
fn element_sheet(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    Ok(sheets::sheet_of(vm, n))
}
fn style_disabled(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    Ok(sheets::of(vm, n).is_some_and(|s| s.disabled.get()).into())
}
fn set_style_disabled(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_element(vm, c)?;
    let v = c.arg(vm, 0);
    let yes = vm.truthy(v);
    if let Some(s) = sheets::of(vm, n) {
        s.disabled.set(yes);
        changed(vm);
    }
    Ok(Value::UNDEFINED)
}

// ---- Adopted sheets ----

/// `adoptedStyleSheets` is an array that looks at what is put into it: a
/// proxy around a plain one.
fn adopted(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = conv::this_node(vm, c)?;
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    adopted_of(vm, n, o)
}
fn adopted_of(vm: &mut Vm, n: NodeId, o: Obj) -> Res<Value> {
    sheets::forget_adopted(vm, n);
    let slot = page(vm).slots.slot_c;
    same(vm, o, slot, |vm| {
        let target = vm.new_array(Vec::new());
        vm.root(target.into());
        let handler = vm.new_with(Obj::NONE, Kind::PLAIN);
        vm.root(handler.into());
        vm.def_fn_data(handler, "defineProperty", 3, adopted_define, n.raw());
        vm.def_fn_data(handler, "deleteProperty", 2, adopted_delete, n.raw());
        vm.def_fn_data(handler, "preventExtensions", 1, |_, _| Ok(Value::FALSE), 0);
        let doc = page(vm).dom.node(n).doc;
        sheets(vm).adopted.insert(n, target);
        sheets(vm).adopted_in.insert(n, doc);
        let name = vm.intern("Proxy");
        let ctor = vm.get(vm.global, name)?;
        let Some(ctor) = ctor.as_object() else {
            return Err(vm.type_error("Proxy is gone"));
        };
        vm.construct(ctor, &[target.into(), handler.into()], ctor)
    })
}
/// Whether a sheet may be put there.
fn check_adoptable(vm: &mut Vm, root: NodeId, v: Value) -> Res<()> {
    let Some(Thing::Sheet(s)) = thing(vm, v) else {
        return Err(vm.type_error("Only a CSSStyleSheet can be adopted"));
    };
    let doc = page(vm).dom.node(root).doc;
    if s.made_in != Some(doc) {
        return Err(dom_error(
            vm,
            "NotAllowedError",
            "Only sheets made by new CSSStyleSheet() in this document can be adopted",
        ));
    }
    Ok(())
}
fn adopted_define(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (target, key, d) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let (Some(o), Some(root)) = (target.as_object(), NodeId::from_raw(c.data)) else {
        return Ok(Value::FALSE);
    };
    let k = vm.to_key(key)?;
    let value = match d.as_object() {
        Some(d) => vm.get(d, kobo_js::atom::Atom::VALUE)?,
        None => Value::UNDEFINED,
    };
    if let Some(i) = vm.array_index(k) {
        check_adoptable(vm, root, value)?;
        let elems = vm.heap.obj(o).elems();
        // Only the next place is free: there are no holes in it.
        if i as usize > elems.len() {
            return Ok(Value::FALSE);
        }
        vm.create_data_or_throw(o, k, value)?;
        changed(vm);
        return Ok(Value::TRUE);
    }
    if k == kobo_js::atom::Atom::LENGTH {
        let n = vm.to_uint32(value)?;
        if n as usize > vm.heap.obj(o).elems().len() {
            return Ok(Value::FALSE);
        }
        vm.set(o, k, Value::from_u32(n))?;
        changed(vm);
        return Ok(Value::TRUE);
    }
    vm.create_data_or_throw(o, k, value)?;
    Ok(Value::TRUE)
}
fn adopted_delete(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (target, key) = (c.arg(vm, 0), c.arg(vm, 1));
    let Some(o) = target.as_object() else {
        return Ok(Value::FALSE);
    };
    let k = vm.to_key(key)?;
    if let Some(i) = vm.array_index(k) {
        let n = vm.heap.obj(o).elems().len();
        if i as usize + 1 != n {
            return Ok(Value::FALSE);
        }
        vm.set(o, kobo_js::atom::Atom::LENGTH, Value::from_u32(i))?;
        changed(vm);
        return Ok(Value::TRUE);
    }
    Ok(vm.delete(o, k)?.into())
}
fn set_adopted(vm: &mut Vm, c: &Call) -> Res<Value> {
    let root = conv::this_node(vm, c)?;
    let v = c.arg(vm, 0);
    let list = conv::sequence(vm, v)?;
    for &v in &list {
        vm.root(v);
        check_adoptable(vm, root, v)?;
    }
    adopt(vm, root, list)?;
    Ok(Value::UNDEFINED)
}
/// Gives a document or shadow tree these sheets in place of those it has.
pub fn adopt(vm: &mut Vm, root: NodeId, list: Vec<Value>) -> Res<()> {
    let Some(o) = crate::page::wrap(vm, root).as_object() else {
        return Ok(());
    };
    // Made now if it was never asked for.
    adopted_of(vm, root, o)?;
    let Some(&target) = sheets(vm).adopted.get(&root) else {
        return Ok(());
    };
    vm.set(target, kobo_js::atom::Atom::LENGTH, Value::from_u32(0))?;
    for (i, v) in list.into_iter().enumerate() {
        let key = kobo_js::atom::Atom::from_index(i as u32);
        vm.create_data_or_throw(target, key, v)?;
    }
    changed(vm);
    Ok(())
}
/// Puts one sheet in every place that another has in such a list.
pub fn replace_adopted(vm: &mut Vm, root: NodeId, old: Value, new: Value) {
    let Some(Thing::Sheet(old)) = thing(vm, old) else {
        return;
    };
    let Some(&target) = sheets(vm).adopted.get(&root) else {
        return;
    };
    let all = vm.heap.obj(target).elems().to_vec();
    let mut any = false;
    for (i, v) in all.into_iter().enumerate() {
        if matches!(thing(vm, v), Some(Thing::Sheet(s)) if Rc::ptr_eq(&s, &old)) {
            let key = kobo_js::atom::Atom::from_index(i as u32);
            any |= vm.create_data_or_throw(target, key, new).is_ok();
        }
    }
    if any {
        changed(vm);
    }
}

// ---- StyleSheet and CSSStyleSheet ----

fn this_sheet(vm: &mut Vm, c: &Call) -> Res<Rc<Sheet>> {
    match this(vm, c)? {
        Thing::Sheet(s) => Ok(s),
        _ => illegal_this(vm),
    }
}
fn string(vm: &mut Vm, s: &str) -> Res<Value> {
    Ok(vm.new_str(s))
}
fn href(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_sheet(vm, c)?;
    Ok(s.href.as_deref().map_or(Value::NULL, |h| vm.new_str(h)))
}
fn owner_node(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_sheet(vm, c)?.owner.get();
    Ok(crate::page::wrap_or_null(vm, n))
}
fn parent_sheet(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_sheet(vm, c)?;
    let above = s.owner_rule.borrow().upgrade().and_then(|r| r.home());
    Ok(above.map_or(Value::NULL, |s| sheet_object(vm, &s)))
}
fn owner_rule(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_sheet(vm, c)?;
    let r = s.owner_rule.borrow().upgrade();
    Ok(r.map_or(Value::NULL, |r| rule_object(vm, &r)))
}
fn title(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_sheet(vm, c)?;
    let title = s.title.borrow().clone();
    if title.is_empty() {
        return Ok(Value::NULL);
    }
    string(vm, &title)
}
fn media_object(vm: &mut Vm, m: &rules::Media, home: Weak<Sheet>) -> Value {
    make(
        vm,
        &MEDIA_LIST,
        Thing::Media(m.clone(), home),
        Value::UNDEFINED,
    )
    .into()
}
fn sheet_media(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_sheet(vm, c)?;
    Ok(media_object(vm, &s.media, Rc::downgrade(&s)))
}
fn set_sheet_media(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::forward(vm, c, "media", "mediaText")
}
fn disabled(vm: &mut Vm, c: &Call) -> Res<Value> {
    Ok(this_sheet(vm, c)?.disabled.get().into())
}
fn set_disabled(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_sheet(vm, c)?;
    let v = c.arg(vm, 0);
    s.disabled.set(vm.truthy(v));
    changed(vm);
    Ok(Value::UNDEFINED)
}
fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let init = c.arg(vm, 0);
    let doc = page(vm).doc();
    let mut base = crate::document::base_url(vm, doc);
    if let Some(b) = conv::member(vm, init, "baseURL")? {
        let b = conv::text(vm, b)?.to_str();
        match crate::url::resolve(&base, &b) {
            Some(u) => base = u,
            None => {
                return Err(dom_error(
                    vm,
                    "NotAllowedError",
                    "The baseURL is no address",
                ));
            }
        }
    }
    let disabled = conv::member_bool(vm, init, "disabled", false)?;
    let list = match conv::member(vm, init, "media")? {
        Some(v) => match thing(vm, v) {
            Some(Thing::Media(m, _)) => m.borrow().clone(),
            _ => media::parse(&conv::text(vm, v)?.to_str()),
        },
        None => vec![],
    };
    let mut s = Sheet::new("", &base);
    s.made_in = Some(doc);
    *s.media.borrow_mut() = list;
    s.disabled.set(disabled);
    let o = make(
        vm,
        &CSS_STYLE_SHEET,
        Thing::Sheet(Rc::new(s)),
        Value::UNDEFINED,
    );
    // A class that extends it has a prototype of its own.
    if let Some(t) = c.new_target.as_object() {
        let proto = vm.get(t, kobo_js::atom::Atom::PROTOTYPE)?;
        if let Some(p) = proto.as_object() {
            vm.set_proto(o, Some(p))?;
        }
    }
    Ok(o.into())
}
/// Rules of a sheet from elsewhere are not shown to scripts.
fn open_sheet(vm: &mut Vm, c: &Call) -> Res<Rc<Sheet>> {
    let s = this_sheet(vm, c)?;
    if s.closed {
        return Err(dom_error(
            vm,
            "SecurityError",
            "The style sheet is from elsewhere",
        ));
    }
    Ok(s)
}
fn sheet_rules(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = open_sheet(vm, c)?;
    Ok(make(vm, &CSS_RULE_LIST, Thing::SheetRules(s), c.this).into())
}
fn refused(vm: &mut Vm, why: Refused) -> kobo_js::Throw {
    match why {
        Refused::Syntax => dom_error(vm, "SyntaxError", "The text is not one rule"),
        Refused::Place => dom_error(
            vm,
            "HierarchyRequestError",
            "This kind of rule cannot stand here",
        ),
        Refused::State => dom_error(
            vm,
            "InvalidStateError",
            "Namespaces cannot change once there are other rules",
        ),
    }
}
/// `insertRule` of sheets and of rules that hold others.
fn insert_rule(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    let sheet = match &t {
        Thing::Sheet(_) => Some(open_sheet(vm, c)?),
        _ => None,
    };
    if t.is_sheetless_leaf() {
        return illegal_this(vm);
    }
    need(vm, c, 1)?;
    let text = c.arg(vm, 0);
    let text = conv::text(vm, text)?.to_str();
    let i = c.arg(vm, 1);
    let i = conv::unsigned_long(vm, i)? as usize;
    let out = match (sheet, t) {
        (Some(s), _) => insert_into_sheet(vm, &s, &text, i)?,
        (None, Thing::Rule(r)) => insert_into_rule(vm, &r, &text, i)?,
        _ => return illegal_this(vm),
    };
    changed(vm);
    Ok(Value::from_u32(out as u32))
}
fn past_end(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(
        vm,
        "IndexSizeError",
        "The index is past the end of the rules",
    )
}
fn check_free(vm: &mut Vm, s: &Sheet) -> Res<()> {
    if s.busy.get() {
        return Err(dom_error(
            vm,
            "NotAllowedError",
            "The sheet is being replaced",
        ));
    }
    Ok(())
}
fn insert_into_sheet(vm: &mut Vm, s: &Rc<Sheet>, text: &str, i: usize) -> Res<usize> {
    check_free(vm, s)?;
    if i > s.rules().len() {
        return Err(past_end(vm));
    }
    drop(s.rules());
    page(vm).charge(400 + text.len() * 4);
    let holds = Holds::of_page(s.is_old);
    let r = rules::single_in(text, &s.names, holds, Place::Top, 0);
    let r = r.map_err(|e| refused(vm, e))?;
    let is_import = matches!(r.what, What::Import { .. });
    if is_import && s.made_in.is_some() {
        return Err(refused(vm, Refused::Syntax));
    }
    s.insert(i, r.clone()).map_err(|e| refused(vm, e))?;
    if is_import {
        sheets::import_inserted(vm, s, &r);
    }
    Ok(i)
}
fn insert_into_rule(vm: &mut Vm, r: &Rc<Rule>, text: &str, i: usize) -> Res<usize> {
    let Some(rules) = r.what.rules() else {
        return illegal_this(vm);
    };
    if i > rules.borrow().len() {
        return Err(past_end(vm));
    }
    page(vm).charge(400 + text.len() * 4);
    let home = r.home();
    let holds = Holds::of_page(home.as_ref().is_some_and(|s| s.is_old));
    let names = home.map(|s| s.names.borrow().clone());
    let names = std::cell::RefCell::new(names.unwrap_or_default());
    let place = r.place();
    let around = std::iter::successors(r.above(), |r| r.above()).count() + 1;
    let new = match rules::single_in(text, &names, holds, place, around) {
        Ok(new) => new,
        // Declarations alone may stand between nested rules.
        Err(Refused::Syntax) if matches!(place, Place::InStyle | Place::InScope) => {
            match rules::loose(text, holds) {
                Some(new) => new,
                None => return Err(refused(vm, Refused::Syntax)),
            }
        }
        Err(e) => return Err(refused(vm, e)),
    };
    r.insert(i, new);
    Ok(i)
}
fn delete_rule(vm: &mut Vm, c: &Call) -> Res<Value> {
    let t = this(vm, c)?;
    if c.data == 0 {
        need(vm, c, 1)?;
    }
    let i = c.arg(vm, 0);
    let i = conv::unsigned_long(vm, i)? as usize;
    match t {
        Thing::Sheet(_) => {
            let s = open_sheet(vm, c)?;
            check_free(vm, &s)?;
            if i >= s.rules().len() {
                return Err(past_end(vm));
            }
            s.remove(i).map_err(|e| refused(vm, e))?;
        }
        Thing::Rule(r) => {
            let Some(rules) = r.what.rules() else {
                return illegal_this(vm);
            };
            if i >= rules.borrow().len() {
                return Err(past_end(vm));
            }
            r.remove(i);
        }
        _ => return illegal_this(vm),
    }
    changed(vm);
    Ok(Value::UNDEFINED)
}
/// The older way to put a rule in, by its parts.
fn add_rule(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = open_sheet(vm, c)?;
    let mut parts = [String::from("undefined"), String::from("undefined")];
    for (i, p) in parts.iter_mut().enumerate() {
        if c.argc > i {
            let v = c.arg(vm, i);
            *p = conv::text(vm, v)?.to_str();
        }
    }
    let i = c.arg(vm, 2);
    let i = if i.is_undefined() {
        s.rules().len()
    } else {
        conv::unsigned_long(vm, i)? as usize
    };
    let text = format!("{} {{ {} }}", parts[0], parts[1]);
    insert_into_sheet(vm, &s, &text, i)?;
    changed(vm);
    Ok(Value::num(-1.0))
}
fn check_made(vm: &mut Vm, s: &Sheet) -> Res<()> {
    if s.made_in.is_none() {
        return Err(dom_error(
            vm,
            "NotAllowedError",
            "Only a sheet made by new CSSStyleSheet() can be replaced",
        ));
    }
    check_free(vm, s)
}
fn replace_sync(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this_sheet(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let text = conv::usv(vm, v)?.to_str();
    check_made(vm, &s)?;
    s.replace(&text);
    page(vm).charge(s.weigh());
    changed(vm);
    Ok(Value::UNDEFINED)
}
fn replace(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::promised(vm, |vm| {
        let s = this_sheet(vm, c)?;
        need(vm, c, 1)?;
        let v = c.arg(vm, 0);
        let text = conv::usv(vm, v)?;
        check_made(vm, &s)?;
        s.busy.set(true);
        let p = vm.new_promise();
        vm.root(p.into());
        let text = conv::value(vm, &text);
        vm.root(text);
        let job = vm.new_array(vec![c.this, text, p.into()]);
        crate::task::queue(vm, finish_replace, job.into());
        Ok(p.into())
    })
}
fn finish_replace(vm: &mut Vm, job: Value) -> Res<()> {
    let Some(o) = job.as_object() else {
        return Ok(());
    };
    let parts = vm.heap.obj(o).elems().to_vec();
    let Some(Thing::Sheet(s)) = thing(vm, parts[0]) else {
        return Ok(());
    };
    let text = conv::text(vm, parts[1])?.to_str();
    s.busy.set(false);
    s.replace(&text);
    page(vm).charge(s.weigh());
    changed(vm);
    if let Some(p) = parts[2].as_object() {
        // A script may have given sheets a `then`, which is asked like that of
        // anything else.
        vm.resolve_promise(p, parts[0]);
    }
    Ok(())
}

// ---- MediaList ----

fn this_media(vm: &mut Vm, c: &Call) -> Res<(rules::Media, Weak<Sheet>)> {
    match this(vm, c)? {
        Thing::Media(m, s) => Ok((m, s)),
        _ => illegal_this(vm),
    }
}
fn media_changed(vm: &mut Vm, home: &Weak<Sheet>) {
    match home.upgrade() {
        Some(s) => {
            s.touched();
            changed(vm);
        }
        None => sheets::changed_all(vm),
    }
}
fn media_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (m, _) = this_media(vm, c)?;
    let s = media::text(&m.borrow());
    string(vm, &s)
}
fn set_media_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (m, home) = this_media(vm, c)?;
    let v = c.arg(vm, 0);
    let text = conv::text_null_empty(vm, v)?.to_str();
    *m.borrow_mut() = media::parse(&text);
    media_changed(vm, &home);
    Ok(Value::UNDEFINED)
}
fn medium(vm: &mut Vm, c: &Call) -> Res<Option<media::Query>> {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let text = conv::text(vm, v)?.to_str();
    let mut list = media::parse(&text);
    let one = if list.len() == 1 { list.pop() } else { None };
    Ok(one)
}
fn append_medium(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (m, home) = this_media(vm, c)?;
    let Some(q) = medium(vm, c)? else {
        return Ok(Value::UNDEFINED);
    };
    if m.borrow().iter().any(|x| x.text() == q.text()) {
        return Ok(Value::UNDEFINED);
    }
    m.borrow_mut().push(q);
    media_changed(vm, &home);
    Ok(Value::UNDEFINED)
}
fn delete_medium(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (m, home) = this_media(vm, c)?;
    let q = medium(vm, c)?.map(|q| q.text());
    let before = m.borrow().len();
    m.borrow_mut().retain(|x| Some(x.text()) != q);
    if m.borrow().len() == before {
        return Err(dom_error(
            vm,
            "NotFoundError",
            "The medium is not in the list",
        ));
    }
    media_changed(vm, &home);
    Ok(Value::UNDEFINED)
}

// ---- Rules ----

fn this_rule(vm: &mut Vm, c: &Call) -> Res<Rc<Rule>> {
    match this(vm, c)? {
        Thing::Rule(r) => Ok(r),
        _ => illegal_this(vm),
    }
}
fn rule_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let s = r.text();
    string(vm, &s)
}
fn parent_rule(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    Ok(r.above().map_or(Value::NULL, |r| rule_object(vm, &r)))
}
fn rule_sheet(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    Ok(r.home().map_or(Value::NULL, |s| sheet_object(vm, &s)))
}
fn rule_type(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let n = match r.what {
        What::Style { .. } => 1,
        What::Import { .. } => 3,
        What::Media { .. } => 4,
        What::FontFace(_) => 5,
        What::Page { .. } => 6,
        What::Keyframes { .. } => 7,
        What::Keyframe { .. } => 8,
        What::Margin { .. } => 9,
        What::Namespace { .. } => 10,
        What::CounterStyle { .. } => 11,
        What::Supports { .. } => 12,
        What::FontFeatures { .. } => 14,
        _ => 0,
    };
    Ok(Value::from_u32(n))
}
fn rule_rules(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    if r.what.rules().is_none() {
        return illegal_this(vm);
    }
    Ok(make(vm, &CSS_RULE_LIST, Thing::RuleRules(r), c.this).into())
}
fn rule_style(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let i = match r.what {
        What::FontFace(_) => &style::FONT_FACE_DESCRIPTORS,
        What::Page { .. } => &style::PAGE_DESCRIPTORS,
        What::PositionTry { .. } => &style::POSITION_DESCRIPTORS,
        What::Nested(ref b) if b.get().holds == Holds::Function => &style::FUNCTION_DESCRIPTORS,
        _ if r.what.body().is_some() => &style::STYLE_PROPERTIES,
        _ => return illegal_this(vm),
    };
    Ok(make(vm, i, Thing::Style(r), c.this).into())
}
fn set_rule_style(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::forward(vm, c, "style", "cssText")
}
fn rule_media(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    match &r.what {
        What::Media { media, .. } | What::Import { media, .. } => {
            let home = r.sheet.borrow().clone();
            Ok(media_object(vm, media, home))
        }
        _ => illegal_this(vm),
    }
}
fn set_rule_media(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::forward(vm, c, "media", "mediaText")
}
fn imported(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let What::Import { sheet, .. } = &r.what else {
        return illegal_this(vm);
    };
    let s = sheet.borrow().clone();
    Ok(s.map_or(Value::NULL, |s| sheet_object(vm, &s)))
}

const NAME: u32 = 0;
const SELECTOR: u32 = 1;
const HREF: u32 = 2;
const LAYER_NAME: u32 = 3;
const SUPPORTS_TEXT: u32 = 4;
const CONDITION_TEXT: u32 = 5;
const MATCHES: u32 = 6;
const CONTAINER_NAME: u32 = 7;
const CONTAINER_QUERY: u32 = 8;
const START: u32 = 9;
const END: u32 = 10;
const KEYS: u32 = 11;
const NAMESPACE_URI: u32 = 12;
const PREFIX: u32 = 13;
const SYNTAX: u32 = 14;
const INHERITS: u32 = 15;
const INITIAL: u32 = 16;
const FAMILY: u32 = 17;
const RETURNS: u32 = 18;

/// `CSSFunctionRule.getParameters()`
fn parameters(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let What::Function { takes, .. } = &r.what else {
        return illegal_this(vm);
    };
    let mut out = Vec::with_capacity(takes.len());
    for t in takes {
        let mut fields = Vec::new();
        let texts = [
            ("name", Some(&*t.name)),
            ("type", Some(&*t.syntax)),
            ("defaultValue", t.instead.as_deref()),
        ];
        for (key, text) in texts {
            if let Some(text) = text {
                let v = vm.new_str(text);
                vm.root(v);
                fields.push((key, v));
            }
        }
        let o: Value = conv::dict(vm, &fields).into();
        vm.root(o);
        out.push(o);
    }
    Ok(vm.new_array(out).into())
}
/// Something a rule says about itself, as text for most.
fn fact(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let text: Option<String> = match (c.data, &r.what) {
        (NAME, What::Keyframes { name, .. } | What::CounterStyle { name, .. }) => {
            Some(name.borrow().clone())
        }
        (
            NAME,
            What::Layer { name, .. }
            | What::FontPalette { name, .. }
            | What::Function { name, .. }
            | What::Property { name, .. }
            | What::CustomMedia { name, .. },
        ) => Some(name.clone()),
        (NAME, What::PositionTry { name, .. }) => Some(super::grammar::escaped(name)),
        (NAME, What::Margin { name, .. }) => Some(name.to_string()),
        (SELECTOR, What::Style { selectors, .. }) => {
            let default = r.home().and_then(|s| s.names.borrow().default.clone());
            Some(selectors.borrow().write(default.as_ref()))
        }
        (SELECTOR, What::Page { selector, .. }) => Some(selector.borrow().clone()),
        (HREF, What::Import { url, .. }) => Some(url.clone()),
        (LAYER_NAME, What::Import { layer, .. }) => layer.clone(),
        (SUPPORTS_TEXT, What::Import { supports, .. }) => supports.clone(),
        (CONDITION_TEXT, w) => Some(w.condition()),
        (MATCHES, What::Supports { holds, .. }) => return Ok((*holds).into()),
        (MATCHES, What::Media { media, .. }) => {
            // The page around a frame says how large that is.
            let doc = page(vm).doc();
            if crate::frame::frame_of(page(vm), doc).is_some() {
                crate::boxes::steps::wait_for(vm, crate::boxes::steps::What::Boxes)?;
            }
            let s = super::watch::screen_of(vm, doc);
            return Ok(media::matches(&media.borrow(), &s, &|_| None).into());
        }
        (CONTAINER_NAME, What::Container { conditions, .. }) => Some(match &conditions[..] {
            [one] => one.0.clone(),
            _ => String::new(),
        }),
        (CONTAINER_QUERY, What::Container { conditions, .. }) => Some(match &conditions[..] {
            [one] => one.1.clone(),
            _ => String::new(),
        }),
        (START, What::Scope { start, .. }) => start.as_ref().map(|s| s.write(None)),
        (END, What::Scope { end, .. }) => end.as_ref().map(|s| s.write(None)),
        (KEYS, What::Keyframe { keys, .. }) => Some(rules::key_text(&keys.borrow())),
        (NAMESPACE_URI, What::Namespace { uri, .. }) => Some(uri.clone()),
        (PREFIX, What::Namespace { prefix, .. }) => Some(prefix.clone().unwrap_or_default()),
        (RETURNS, What::Function { returns, .. }) => Some(returns.clone()),
        (SYNTAX, What::Property { syntax, .. }) => Some(syntax.clone()),
        (INHERITS, What::Property { inherits, .. }) => return Ok((*inherits).into()),
        (INITIAL, What::Property { initial, .. }) => initial.clone(),
        (FAMILY, What::FontFeatures { family, .. }) => Some(family.borrow().clone()),
        _ => return illegal_this(vm),
    };
    Ok(text.map_or(Value::NULL, |t| vm.new_str(&t)))
}
/// Those of them that can be written. What does not fit is ignored, but for
/// the places of a keyframe.
fn set_name(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let v = c.arg(vm, 0);
    let text = conv::text(vm, v)?.to_str();
    match (c.data, &r.what) {
        (NAME, What::Keyframes { name, .. }) => *name.borrow_mut() = text,
        (NAME, What::CounterStyle { name, .. }) => {
            let try_it = format!("@counter-style {text} {{}}");
            let fits = rules::single(&try_it, &Default::default(), Place::Top);
            if let Ok(What::CounterStyle { name: new, .. }) = fits.as_ref().map(|r| &r.what) {
                *name.borrow_mut() = new.borrow().clone();
            }
        }
        (SELECTOR, What::Style { .. }) => {
            r.set_selectors(&text);
        }
        (SELECTOR, What::Page { selector, .. }) => {
            if let Some(s) = rules::page_selector_of(&text) {
                *selector.borrow_mut() = s;
            }
        }
        (KEYS, What::Keyframe { keys, .. }) => match rules::keys_of(&text) {
            Some(k) => *keys.borrow_mut() = k,
            None => {
                return Err(dom_error(
                    vm,
                    "SyntaxError",
                    "A keyframe needs from, to or percentages",
                ));
            }
        },
        (FAMILY, What::FontFeatures { family, .. }) => *family.borrow_mut() = text,
        _ => return illegal_this(vm),
    }
    r.touched();
    changed(vm);
    Ok(Value::UNDEFINED)
}
fn name_list(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let What::Layers(names) = &r.what else {
        return illegal_this(vm);
    };
    same_list(vm, c, names)
}
/// A frozen array of strings that stays the same object.
fn same_list(vm: &mut Vm, c: &Call, names: &[String]) -> Res<Value> {
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let slot = page(vm).slots.slot_b;
    same(vm, o, slot, |vm| {
        let list = names.iter().map(|n| {
            let v = vm.new_str(n);
            vm.root(v)
        });
        let list = list.collect();
        conv::frozen(vm, list)
    })
}
fn types(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let What::ViewTransition(b) = &r.what else {
        return illegal_this(vm);
    };
    let list = super::views::types_of(b);
    same_list(vm, c, &list)
}
fn conditions(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let What::Container { conditions, .. } = &r.what else {
        return illegal_this(vm);
    };
    let Some(o) = c.this.as_object() else {
        return illegal_this(vm);
    };
    let slot = page(vm).slots.slot_b;
    same(vm, o, slot, |vm| {
        let mut list = Vec::new();
        for (name, query) in conditions {
            let name = vm.new_str(name);
            vm.root(name);
            let query = vm.new_str(query);
            vm.root(query);
            let d = conv::dict(vm, &[("name", name), ("query", query)]);
            list.push(vm.root(d.into()));
        }
        conv::frozen(vm, list)
    })
}
fn custom_query(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let What::CustomMedia { fixed, media, .. } = &r.what else {
        return illegal_this(vm);
    };
    if let Some(b) = fixed {
        return Ok((*b).into());
    }
    let home = r.sheet.borrow().clone();
    Ok(media_object(vm, media, home))
}

const DESCRIPTORS: &[&str] = &[
    "system",
    "symbols",
    "additive-symbols",
    "negative",
    "prefix",
    "suffix",
    "range",
    "pad",
    "speak-as",
    "fallback",
    "font-family",
    "base-palette",
    "override-colors",
    "navigation",
];
fn descriptor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let Some(b) = r.what.body() else {
        return illegal_this(vm);
    };
    let s = b.get().value(DESCRIPTORS[c.data as usize]);
    string(vm, &s)
}
fn set_descriptor(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    let v = c.arg(vm, 0);
    let text = conv::text(vm, v)?.to_str();
    let Some(b) = r.what.body() else {
        return illegal_this(vm);
    };
    let name = DESCRIPTORS[c.data as usize];
    if matches!(r.what, What::CounterStyle { .. }) && !fits_system(&b.get(), name, &text) {
        return Ok(Value::UNDEFINED);
    }
    b.change().set(name, &text, false);
    r.touched();
    changed(vm);
    Ok(Value::UNDEFINED)
}

/// How a counter works stays as it is, and it needs signs enough for that.
fn fits_system(b: &super::decl::Block, name: &str, text: &str) -> bool {
    let system = b.value("system");
    let of = |t: &str| {
        t.split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    match (name, &*of(&system)) {
        ("system", "") => of(text) == "symbolic",
        ("system", now) => of(text) == now,
        ("symbols" | "additive-symbols", "extends") => false,
        ("symbols", "alphabetic" | "numeric") => super::value::tokens(text).len() >= 2,
        _ => true,
    }
}

// ---- Keyframes ----

fn find(vm: &mut Vm, c: &Call) -> Res<(Rc<Rule>, Option<usize>)> {
    let r = this_rule(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let want = rules::keys_of(&conv::text(vm, v)?.to_str());
    let Some(list) = r.what.rules() else {
        return illegal_this(vm);
    };
    let at = list.borrow().iter().rposition(
        |k| matches!(&k.what, What::Keyframe { keys, .. } if Some(&*keys.borrow()) == want.as_ref()),
    );
    Ok((r, at))
}
fn append_key(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let text = conv::text(vm, v)?.to_str();
    if let Ok(k) = rules::single(&text, &Default::default(), Place::InKeyframes) {
        let n = r.what.rules().map_or(0, |l| l.borrow().len());
        r.insert(n, k);
        changed(vm);
    }
    Ok(Value::UNDEFINED)
}
fn delete_key(vm: &mut Vm, c: &Call) -> Res<Value> {
    if let (r, Some(i)) = find(vm, c)? {
        r.remove(i);
        changed(vm);
    }
    Ok(Value::UNDEFINED)
}
fn find_key(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (r, at) = find(vm, c)?;
    let k = at.and_then(|i| r.what.rules().map(|l| l.borrow()[i].clone()));
    Ok(k.map_or(Value::NULL, |k| rule_object(vm, &k)))
}

// ---- Font features ----

fn feature_block(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_rule(vm, c)?;
    if !matches!(r.what, What::FontFeatures { .. }) {
        return illegal_this(vm);
    }
    let name = [
        "annotation",
        "ornaments",
        "stylistic",
        "swash",
        "character-variant",
        "styleset",
        "historical-forms",
    ][c.data as usize];
    Ok(make(vm, &FEATURE_MAP, Thing::Features(r, name), c.this).into())
}
fn feature_map(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Thing::Features(r, block) = this(vm, c)? else {
        return illegal_this(vm);
    };
    let What::FontFeatures { blocks, .. } = &r.what else {
        return illegal_this(vm);
    };
    let mut name = String::new();
    if (1..=4).contains(&c.data) {
        need(vm, c, if c.data == 3 { 2 } else { 1 })?;
        let v = c.arg(vm, 0);
        name = conv::text(vm, v)?.to_str();
    }
    let mut new = Vec::new();
    if c.data == 3 {
        let v = c.arg(vm, 1);
        if v.as_object().is_some() {
            for v in conv::sequence(vm, v)? {
                new.push(conv::unsigned_long(vm, v)?);
            }
        } else {
            new.push(conv::unsigned_long(vm, v)?);
        }
    }
    let mut all = blocks.borrow_mut();
    let at = match all.iter().position(|b| b.0 == block) {
        Some(i) => i,
        None if c.data == 3 => {
            all.push((block, Vec::new()));
            all.len() - 1
        }
        None => {
            return Ok(match c.data {
                0 => Value::from_u32(0),
                2 | 4 => Value::FALSE,
                _ => Value::UNDEFINED,
            });
        }
    };
    let map = &mut all[at].1;
    let found = map.iter().position(|f| f.0 == name);
    let out = match c.data {
        0 => Value::from_u32(map.len() as u32),
        1 => {
            let Some(i) = found else {
                return Ok(Value::UNDEFINED);
            };
            let list = map[i].1.iter().map(|n| Value::from_u32(*n)).collect();
            vm.new_array(list).into()
        }
        2 => found.is_some().into(),
        3 => {
            match found {
                Some(i) => map[i].1 = new,
                None => map.push((name, new)),
            }
            c.this
        }
        4 => {
            if let Some(i) = found {
                map.remove(i);
            }
            found.is_some().into()
        }
        _ => {
            map.clear();
            Value::UNDEFINED
        }
    };
    drop(all);
    if c.data > 2 {
        r.touched();
    }
    Ok(out)
}
impl Thing {
    /// Neither a sheet nor a rule, so nothing can be put into it.
    fn is_sheetless_leaf(&self) -> bool {
        !matches!(self, Thing::Sheet(_) | Thing::Rule(_))
    }
}

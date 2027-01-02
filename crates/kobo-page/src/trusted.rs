//! Trusted types: text that a page has looked at before it becomes HTML or a
//! script. A policy is a page's own function for that, and what comes out says
//! of which kind it is. Whoever takes HTML or a script here takes text and
//! these alike, so a page that uses them works.
//!
//! A page can also ask, by its `Content-Security-Policy`, that nothing else is
//! taken. Then what becomes markup goes through [`comply`], and what becomes a
//! script or the address of one through [`comply_as`]: a text goes to the
//! policy named `default` first, and is refused if there is none. That policy
//! can also give the parser its options, and so leave out what a sanitizer
//! leaves out.
//!
//! The text of a script element can be changed in many ways that go past all of
//! that. So the text that somebody has vouched for is kept beside the element,
//! and one that has become another by the time it would run is looked at then.

use crate::conv;
use crate::idl::{
    illegal_this, members, need, new_object, op, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::page::{page, Part};
use crate::sanitizer::Options;
use kobo_dom::{local_name, ns, Namespace, NodeId, Text};
use kobo_js::data::HostData;
use kobo_js::{Call, Making, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

/// What a text becomes, by its place in [`KINDS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Html,
    Script,
    Address,
}

/// What has been looked at.
struct Seen(u32, Text);
crate::idl::plain_data!(Seen);
/// Options for the parser that a policy has looked at. Scripts cannot see what
/// is in them.
struct SeenOptions(Options);
crate::idl::plain_data!(SeenOptions);
static PARSER_OPTIONS: Interface = Interface {
    name: "TrustedHTMLParserOptions",
    ..INTERFACE
};
/// The name of a policy and its functions, as [`MAKERS`] has them.
struct Policy(Text, [Option<Value>; 4]);
impl HostData for Policy {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        self.1.iter().flatten().for_each(|v| m.value(*v));
    }
}
/// The policy that is asked about texts which no other has looked at, and the
/// names of all that there are.
#[derive(Default)]
struct Usual(Option<Obj>, HashSet<Text>);
impl Part for Usual {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        if let Some(o) = self.0 {
            m.object(o);
        }
    }
}

/// The texts of script elements that somebody has vouched for, on pages that
/// want to know.
#[derive(Default)]
struct Vouched(HashMap<NodeId, Text>);
impl Part for Vouched {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&n, _| !gone(n));
    }
}

macro_rules! seen {
    ($($id:ident $name:literal $n:literal)*) => {$(
        static $id: Interface = Interface {
            name: $name,
            methods: &[op("toString", 0, text).with($n), op("toJSON", 0, text).with($n)],
            ..INTERFACE
        };
    )*};
}
seen! {
    TRUSTED_HTML "TrustedHTML" 0
    TRUSTED_SCRIPT "TrustedScript" 1
    TRUSTED_SCRIPT_URL "TrustedScriptURL" 2
}
static KINDS: [&Interface; 3] = [&TRUSTED_HTML, &TRUSTED_SCRIPT, &TRUSTED_SCRIPT_URL];
fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    match vm.host_data::<Seen>(c.this) {
        Some(s) if s.0 == c.data => {
            let t = s.1.clone();
            Ok(conv::value(vm, &t))
        }
        _ => illegal_this(vm),
    }
}

static POLICY: Interface = Interface {
    name: "TrustedTypePolicy",
    attrs: &[ro("name", |vm, c| match vm.host_data::<Policy>(c.this) {
        Some(p) => {
            let t = p.0.clone();
            Ok(conv::value(vm, &t))
        }
        None => illegal_this(vm),
    })],
    methods: &[
        op("createHTML", 1, create).with(0),
        op("createScript", 1, create).with(1),
        op("createScriptURL", 1, create).with(2),
        op("createParserOptions", 0, create_options),
    ],
    ..INTERFACE
};
const MAKERS: [&str; 4] = [
    "createHTML",
    "createScript",
    "createScriptURL",
    "createParserOptions",
];
const OPTIONS: usize = 3;
fn create_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(p) = vm.host_data::<Policy>(c.this) else {
        return illegal_this(vm);
    };
    let make = p.1[OPTIONS];
    let options = c.arg(vm, 0);
    let options = Options::read(vm, options, true)?;
    let Some(make) = make else {
        return Err(vm.type_error("The policy has no function createParserOptions."));
    };
    let more = c.args_from(vm, 1);
    match ask_for_options(vm, make, &options, more)? {
        Some(o) => Ok(new_object(vm, &PARSER_OPTIONS, SeenOptions(o)).into()),
        None => Err(vm.type_error("The policy has given no options.")),
    }
}
/// Has a function of the page look at options. It gets a copy, with a
/// `Sanitizer` that it may change, and what it gives back is copied too.
fn ask_for_options(
    vm: &mut Vm,
    make: Value,
    options: &Options,
    more: Vec<Value>,
) -> Res<Option<Options>> {
    let mut members = vec![("runScripts", Value::bool(options.run))];
    if let Some(s) = options.sanitizer.clone() {
        let config = s.config(vm, true)?;
        members.push(("sanitizer", crate::sanitizer::new_sanitizer(vm, config)));
    }
    let copy = conv::dict(vm, &members).into();
    let mut args = vec![vm.root(copy)];
    args.extend(more);
    let made = vm.call(make, Value::UNDEFINED, &args)?;
    if made.is_nullish() {
        return Ok(None);
    }
    vm.root(made);
    Options::read(vm, made, true)?.settled(vm).map(Some)
}

// ---- What becomes markup ----

/// Markup as a script gave it, and whether a policy has looked at it.
pub struct Markup {
    pub text: Text,
    seen: bool,
}
impl Markup {
    pub fn read(vm: &mut Vm, v: Value) -> Res<Markup> {
        Markup::read_as(vm, v, Kind::Html)
    }
    /// The same for what becomes something else than markup.
    pub fn read_as(vm: &mut Vm, v: Value, kind: Kind) -> Res<Markup> {
        if let Some(s) = vm.host_data::<Seen>(v) {
            let (text, seen) = (s.1.clone(), s.0 == kind as u32);
            return Ok(Markup { text, seen });
        }
        conv::text(vm, v).map(Markup::plain)
    }
    /// The same for the old attributes, where `null` is an empty text.
    pub fn read_or_null(vm: &mut Vm, v: Value) -> Res<Markup> {
        match v.is_null() {
            true => Ok(Markup::plain(Text::new())),
            false => Markup::read(vm, v),
        }
    }
    pub fn plain(text: Text) -> Markup {
        Markup { text, seen: false }
    }
    /// Several that are put together. All of them have to have been looked at.
    pub fn join(all: impl IntoIterator<Item = Markup>) -> Markup {
        let mut whole = Markup {
            text: Text::new(),
            seen: true,
        };
        for m in all {
            whole.text.push(&m.text);
            whole.seen &= m.seen;
        }
        whole
    }
}
/// Options as a script gave them, for a method that takes both kinds.
pub struct Asked {
    options: Options,
    seen: bool,
    /// They are the script's own, and not those that a method always has.
    given: bool,
}
impl Asked {
    pub fn read(vm: &mut Vm, v: Value, may_run: bool) -> Res<Asked> {
        if let Some(o) = vm.host_data::<SeenOptions>(v) {
            let mut options = o.0.clone();
            options.run &= may_run;
            return Ok(Asked {
                options,
                seen: true,
                given: true,
            });
        }
        Ok(Asked {
            options: Options::read(vm, v, may_run)?,
            seen: false,
            given: true,
        })
    }
    /// What a method does that has no options.
    pub fn always(run: bool) -> Asked {
        Asked {
            options: Options {
                run,
                ..Options::default()
            },
            seen: false,
            given: false,
        }
    }
}
fn usual_policy(vm: &mut Vm, which: usize) -> Option<Value> {
    let p = page(vm).part::<Usual>().0?;
    vm.host_data::<Policy>(p.into())?.1[which]
}
/// The window that made the object which something is being given to. What is
/// thrown comes from there, though the rules are those of the page it is in.
#[derive(Default)]
struct Maker(Option<kobo_js::RealmId>);
impl Part for Maker {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
/// Tells of what no policy has looked at, and throws if it may not be used.
fn refuse(vm: &mut Vm, sink: &str, text: &Text) -> Res<()> {
    if crate::csp::refuses_text(vm, sink, text) {
        let text =
            format!("The page allows only what one of its policies has looked at for {sink}.");
        let maker = page(vm).part::<Maker>().0;
        let maker = maker.filter(|&r| vm.has_realm(r)).unwrap_or(vm.realm());
        return Err(vm.in_realm(maker, |vm| vm.type_error(&text)));
    }
    Ok(())
}
/// Runs in the window that an object belongs to, whose policies hold for it.
fn as_window_of<T>(vm: &mut Vm, of: Value, run: impl FnOnce(&mut Vm) -> T) -> T {
    // An element may have moved to another page than the one it was made in.
    if let Some(n) = conv::as_node(vm, of) {
        let r = page(vm).realm_of_node(n);
        if r != crate::frame::NO_WINDOW {
            let own = of.as_object().map(|o| vm.realm_of(o));
            let before = std::mem::replace(&mut page(vm).part::<Maker>().0, own);
            let out = vm.in_realm(r, run);
            page(vm).part::<Maker>().0 = before;
            return out;
        }
    }
    let r = of.as_object().map_or(vm.realm(), |o| vm.realm_of(o));
    vm.in_realm(r, run)
}
/// What may be read as markup for `of`, by the rules of its page. Options that
/// a policy has looked at vouch for the text too, as whoever gives them decides
/// what is left out of it. `sink` is how policies are told where it goes.
pub fn comply(
    vm: &mut Vm,
    of: Value,
    html: Markup,
    asked: Asked,
    sink: &str,
) -> Res<(Text, Options)> {
    as_window_of(vm, of, |vm| {
        let options = match options_for(vm, asked, sink, false)? {
            Ok(seen) => return Ok((html.text, seen)),
            Err(options) => options,
        };
        Ok((text_for(vm, html, Kind::Html, sink)?, options))
    })
}
/// The same for markup that comes later, through a stream.
pub fn comply_streamed(vm: &mut Vm, of: Value, asked: Asked, sink: &str) -> Res<Options> {
    as_window_of(vm, of, |vm| {
        options_for(vm, asked, sink, true).map(|o| o.unwrap_or_else(|same| same))
    })
}
/// The same for markup that no options are for, such as XML.
pub fn comply_text(vm: &mut Vm, of: Value, html: Markup, sink: &str) -> Res<Text> {
    as_window_of(vm, of, |vm| text_for(vm, html, Kind::Html, sink))
}
/// Options that a policy has looked at, or else those that were given.
/// `always` says that somebody has to look even at those that ask for nothing.
fn options_for(
    vm: &mut Vm,
    asked: Asked,
    sink: &str,
    always: bool,
) -> Res<Result<Options, Options>> {
    let options = asked.options;
    if asked.seen {
        return Ok(Ok(options));
    }
    if !crate::csp::wants_looked(vm) {
        return Ok(Err(options));
    }
    let Some(make) = usual_policy(vm, OPTIONS) else {
        if always || (asked.given && !options.say_nothing()) {
            refuse(vm, sink, &Text::new())?;
        }
        return Ok(Err(options));
    };
    let more = [PARSER_OPTIONS.name, sink].map(|t| vm.new_str(t)).to_vec();
    match ask_for_options(vm, make, &options, more)? {
        Some(seen) => Ok(Ok(seen)),
        None => refuse(vm, sink, &Text::new()).map(|()| Err(options)),
    }
}
/// What a text that `of` was given becomes a script or its address by, by the
/// rules of its page.
pub fn comply_as(vm: &mut Vm, of: Value, v: Value, kind: Kind, sink: &str) -> Res<Text> {
    let given = Markup::read_as(vm, v, kind)?;
    as_window_of(vm, of, |vm| text_for(vm, given, kind, sink))
}
fn text_for(vm: &mut Vm, html: Markup, kind: Kind, sink: &str) -> Res<Text> {
    if html.seen || !crate::csp::wants_looked(vm) {
        return Ok(html.text);
    }
    if let Some(make) = usual_policy(vm, kind as usize) {
        let text = conv::value(vm, &html.text);
        let name = KINDS[kind as usize].name;
        let args = [text, vm.new_str(name), vm.new_str(sink)];
        args.iter().for_each(|v| _ = vm.root(*v));
        let made = vm.call(make, Value::UNDEFINED, &args)?;
        if !made.is_nullish() {
            vm.root(made);
            return conv::text(vm, made);
        }
    }
    refuse(vm, sink, &html.text)?;
    Ok(html.text)
}

// ---- What becomes a script ----

/// What an attribute is, if a script or a page is made of what it says: the
/// kind of it, and how policies are told where it goes.
fn attribute_kind(
    (ns, tag): (&Namespace, &str),
    (attr_ns, name): (&Namespace, &str),
) -> Option<(Kind, String)> {
    let is_plain = attr_ns.is_empty();
    let has_handlers = matches!(*ns, ns!(html) | ns!(svg) | ns!(mathml));
    let sink = match (ns, tag, name) {
        _ if is_plain && has_handlers && (crate::handler::is_one(name) || is_whole(name)) => {
            return Some((Kind::Script, format!("Element {name}")));
        }
        (&ns!(html), "iframe", "srcdoc") if is_plain => {
            return Some((Kind::Html, "HTMLIFrameElement srcdoc".into()));
        }
        (&ns!(html), "script", "src") if is_plain => "HTMLScriptElement src",
        (&ns!(svg), "script", "href") if is_plain || *attr_ns == ns!(xlink) => {
            "SVGScriptElement href"
        }
        _ => return None,
    };
    Some((Kind::Address, sink.into()))
}
/// Handlers that only elements and documents have, for what fills the screen.
fn is_whole(name: &str) -> bool {
    matches!(name, "onfullscreenchange" | "onfullscreenerror")
}
/// What an attribute of an element is to say, by the rules of its page.
pub fn comply_attribute(
    vm: &mut Vm,
    n: NodeId,
    (ns, name): (&Namespace, &str),
    value: Value,
) -> Res<Text> {
    let known = |vm: &mut Vm| {
        let p = page(vm);
        let own = &p.dom.element(n)?.name;
        attribute_kind((&own.ns, &own.local), (ns, name))
    };
    // Most pages do not want to know, and set very many attributes.
    if !crate::csp::is_ruled(vm, n) {
        return conv::text(vm, value);
    }
    let Some((kind, sink)) = known(vm) else {
        return conv::text(vm, value);
    };
    let of = crate::page::wrap(vm, n);
    vm.root(of);
    comply_as(vm, of, value, kind, &sink)
}
/// The interface that policies know a script element by.
fn script_name(vm: &mut Vm, n: NodeId) -> &'static str {
    match page(vm).dom.is_html(n, &local_name!("script")) {
        true => "HTMLScriptElement",
        false => "SVGScriptElement",
    }
}
/// The text that a script element is given by its property `by`. Whoever sets
/// it has to say so afterwards, with [`vouch`].
pub fn comply_script(vm: &mut Vm, n: NodeId, v: Value, by: &str) -> Res<Text> {
    if !crate::csp::is_ruled(vm, n) {
        return conv::text(vm, v);
    }
    let of = crate::page::wrap(vm, n);
    vm.root(of);
    let sink = format!("{} {by}", script_name(vm, n));
    comply_as(vm, of, v, Kind::Script, &sink)
}
/// The text that a script element has now is one that its page has looked at,
/// or that came with the page.
pub fn vouch(vm: &mut Vm, n: NodeId) {
    if crate::csp::is_ruled(vm, n) {
        let p = page(vm);
        let text = p.dom.child_text(n);
        p.part::<Vouched>().0.insert(n, text);
    }
}
/// The text of a script element that is about to run, by the rules of the page.
/// `None` when it may not.
pub fn comply_running(vm: &mut Vm, n: NodeId, text: Text) -> Res<Option<Text>> {
    if !crate::csp::is_ruled(vm, n) || !crate::csp::wants_looked(vm) {
        return Ok(Some(text));
    }
    let known = page(vm).part::<Vouched>().0.get(&n);
    if known.map_or(text.is_empty(), |t| *t == text) {
        return Ok(Some(text));
    }
    let sink = format!("{} text", script_name(vm, n));
    match text_for(vm, Markup::plain(text), Kind::Script, &sink) {
        Ok(text) => Ok(Some(text)),
        Err(t) if t.is_stopped() => Err(t),
        Err(_) => Ok(None),
    }
}
/// Whether a script may make another of a text, with `eval` and the like. This
/// is what the engine asks. A policy may look at the text, but not change it:
/// it has been put together already.
pub fn may_make(vm: &mut Vm, what: &Making) -> Res<bool> {
    if crate::csp::is_asked(vm) || !crate::csp::has_rules_here(vm) {
        return Ok(true);
    }
    let text = Text::from(what.whole(vm));
    if !what.is_vouched && crate::csp::wants_looked(vm) {
        let sink = match what.params {
            Some(_) => "Function",
            None => "eval",
        };
        match text_for(vm, Markup::plain(text.clone()), Kind::Script, sink) {
            Ok(same) if same == text => {}
            Err(t) if t.is_stopped() => return Err(t),
            _ => return Ok(false),
        }
    }
    Ok(crate::csp::may_make(vm, &text.to_str()))
}
/// The text of a `TrustedScript`, which `eval` takes like a text.
pub fn script_of(vm: &mut Vm, v: Value) -> Option<Value> {
    let s = vm.host_data::<Seen>(v)?;
    let text = (s.0 == Kind::Script as u32).then(|| s.1.clone())?;
    Some(conv::value(vm, &text))
}
/// A `javascript:` address that the running window wants to send somebody to,
/// by the rules of its page. `None` when it may not.
pub fn comply_address(vm: &mut Vm, address: &str) -> Res<Option<String>> {
    let code = address.split_once(':').map_or("", |x| x.1);
    if !crate::csp::wants_looked(vm) {
        return Ok(Some(address.into()));
    }
    let code = Markup::plain(code.into());
    match text_for(vm, code, Kind::Script, "Location href") {
        Ok(code) => {
            let made = format!("javascript:{}", code.to_str());
            Ok(crate::url::Url::parse(&made, None).map(|u| u.href()))
        }
        Err(t) if t.is_stopped() => Err(t),
        Err(_) => Ok(None),
    }
}

fn create(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(p) = vm.host_data::<Policy>(c.this) else {
        return illegal_this(vm);
    };
    let make = p.1[c.data as usize];
    need(vm, c, 1)?;
    let Some(make) = make else {
        let name = MAKERS[c.data as usize];
        return Err(vm.type_error(&format!("The policy has no function {name}.")));
    };
    let mut args = c.args(vm);
    let first = conv::text(vm, args[0])?;
    args[0] = conv::value(vm, &first);
    vm.root(args[0]);
    let made = vm.call(make, Value::UNDEFINED, &args)?;
    vm.root(made);
    let t = match made.is_nullish() {
        true => Text::new(),
        false => conv::text(vm, made)?,
    };
    let kind = KINDS[c.data as usize];
    Ok(new_object(vm, kind, Seen(c.data, t)).into())
}

static FACTORY: Interface = Interface {
    name: "TrustedTypePolicyFactory",
    attrs: &[
        ro("emptyHTML", |vm, c| {
            this_single(vm, c, &FACTORY)?;
            Ok(new_object(vm, &TRUSTED_HTML, Seen(0, Text::new())).into())
        }),
        ro("emptyScript", |vm, c| {
            this_single(vm, c, &FACTORY)?;
            Ok(new_object(vm, &TRUSTED_SCRIPT, Seen(1, Text::new())).into())
        }),
        ro("defaultPolicy", |vm, c| {
            this_single(vm, c, &FACTORY)?;
            Ok(page(vm).part::<Usual>().0.map_or(Value::NULL, Into::into))
        }),
    ],
    methods: &[
        op("createPolicy", 1, |vm, c| {
            this_single(vm, c, &FACTORY)?;
            need(vm, c, 1)?;
            let (name, options) = (c.arg(vm, 0), c.arg(vm, 1));
            let name = conv::text(vm, name)?;
            let mut all = [None; 4];
            // Members of a dictionary are read in the order of the alphabet.
            for i in [0, OPTIONS, 1, 2] {
                if let Some(v) = conv::member(vm, options, MAKERS[i])? {
                    let f = conv::callback(vm, v)?;
                    all[i] = Some(vm.root(f));
                }
            }
            let is_usual = name.to_str() == "default";
            let is_new = !page(vm).part::<Usual>().1.contains(&name);
            if !crate::csp::may_have_policy(vm, &name.to_str(), is_new) {
                return Err(vm.type_error("The page does not allow a policy of this name."));
            }
            if is_usual && page(vm).part::<Usual>().0.is_some() {
                return Err(vm.type_error("There is a default policy already."));
            }
            if is_new {
                page(vm).part::<Usual>().1.insert(name.clone());
            }
            let p = new_object(vm, &POLICY, Policy(name, all));
            if is_usual {
                page(vm).part::<Usual>().0 = Some(p);
            }
            Ok(p.into())
        }),
        op("isHTML", 1, is_seen).with(0),
        op("isScript", 1, is_seen).with(1),
        op("isScriptURL", 1, is_seen).with(2),
        op("getAttributeType", 2, |vm, c| {
            let (tag, name) = names(vm, c)?;
            let mut space = |i: usize| -> Res<Namespace> {
                let v = c.arg(vm, i);
                let ns = match v.is_undefined() {
                    true => None,
                    false => conv::text_or_null(vm, v)?,
                };
                Ok(Namespace::from(ns.unwrap_or_default().to_str()))
            };
            let (own, attr) = (space(2)?, space(3)?);
            let own = if own.is_empty() { ns!(html) } else { own };
            Ok(match attribute_kind((&own, &tag), (&attr, &name)) {
                Some((kind, _)) => vm.new_str(KINDS[kind as usize].name),
                None => Value::NULL,
            })
        }),
        op("getPropertyType", 2, |vm, c| {
            let (tag, name) = names(vm, c)?;
            Ok(match (&*tag, &*name) {
                (_, "innerhtml" | "outerhtml") | ("iframe", "srcdoc") => vm.new_str("TrustedHTML"),
                ("script", "src") => vm.new_str("TrustedScriptURL"),
                ("script", "text" | "textcontent" | "innertext") => vm.new_str("TrustedScript"),
                _ => Value::NULL,
            })
        }),
    ],
    ..INTERFACE
};
fn names(vm: &mut Vm, c: &Call) -> Res<(String, String)> {
    this_single(vm, c, &FACTORY)?;
    need(vm, c, 2)?;
    let (tag, name) = (c.arg(vm, 0), c.arg(vm, 1));
    let tag = conv::text(vm, tag)?.to_str().to_ascii_lowercase();
    let name = conv::text(vm, name)?.to_str().to_ascii_lowercase();
    Ok((tag, name))
}
fn is_seen(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &FACTORY)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let is = vm.host_data::<Seen>(v).is_some_and(|s| s.0 == c.data);
    Ok(Value::bool(is))
}

pub fn install(vm: &mut Vm) {
    for i in KINDS
        .into_iter()
        .chain([&POLICY, &FACTORY, &PARSER_OPTIONS])
    {
        crate::idl::install(vm, i);
    }
    let g = vm.global;
    let types = ro("trustedTypes", |vm, _| Ok(the_one(vm, &FACTORY).into()));
    members(vm, g, &[types], &[]);
}

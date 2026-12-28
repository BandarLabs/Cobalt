//! Trusted types: text that a page has looked at before it becomes HTML or a
//! script. A policy is a page's own function for that, and what comes out says
//! of which kind it is. Whoever takes HTML or a script here takes text and
//! these alike, so a page that uses them works.
//!
//! A page can also ask, by its `Content-Security-Policy`, that nothing else is
//! taken. Then what becomes markup goes through [`comply`]: a text goes to the
//! policy named `default` first, and is refused if there is none. That policy
//! can also give the parser its options, and so leave out what a sanitizer
//! leaves out. Texts that become scripts, their addresses, and `srcdoc` are not
//! held to it.

use crate::conv;
use crate::idl::{
    illegal_this, members, need, new_object, op, ro, this_single, Interface, INTERFACE,
};
use crate::kept::the_one;
use crate::page::{page, Part};
use crate::sanitizer::Options;
use kobo_dom::Text;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;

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
#[derive(Default)]
struct Usual(Option<Obj>);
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
    let made = vm.call(make, Value::NULL, &args)?;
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
        if let Some(s) = vm.host_data::<Seen>(v).filter(|s| s.0 == 0) {
            let text = s.1.clone();
            return Ok(Markup { text, seen: true });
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
/// Tells of what no policy has looked at, and throws if it may not be used.
fn refuse(vm: &mut Vm, sink: &str, text: &Text) -> Res<()> {
    if crate::csp::refuses_text(vm, sink, text) {
        return Err(vm.type_error(&format!(
            "The page allows only what one of its policies has looked at for {sink}."
        )));
    }
    Ok(())
}
/// Runs in the window that an object belongs to, whose policies hold for it.
fn as_window_of<T>(vm: &mut Vm, of: Value, run: impl FnOnce(&mut Vm) -> T) -> T {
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
        Ok((text_for(vm, html, sink)?, options))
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
    as_window_of(vm, of, |vm| text_for(vm, html, sink))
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
fn text_for(vm: &mut Vm, html: Markup, sink: &str) -> Res<Text> {
    if html.seen || !crate::csp::wants_looked(vm) {
        return Ok(html.text);
    }
    if let Some(make) = usual_policy(vm, 0) {
        let text = conv::value(vm, &html.text);
        let args = [text, vm.new_str(TRUSTED_HTML.name), vm.new_str(sink)];
        args.iter().for_each(|v| _ = vm.root(*v));
        let made = vm.call(make, Value::NULL, &args)?;
        if !made.is_nullish() {
            vm.root(made);
            return conv::text(vm, made);
        }
    }
    refuse(vm, sink, &html.text)?;
    Ok(html.text)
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
    let made = vm.call(make, Value::NULL, &args)?;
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
            if is_usual && page(vm).part::<Usual>().0.is_some() {
                return Err(vm.type_error("There is a default policy already."));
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
            Ok(match (&*tag, &*name) {
                ("iframe", "srcdoc") => vm.new_str("TrustedHTML"),
                ("script", "src") => vm.new_str("TrustedScriptURL"),
                (_, n) if n.starts_with("on") && n.len() > 2 => vm.new_str("TrustedScript"),
                _ => Value::NULL,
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

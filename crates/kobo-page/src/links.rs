//! The address of an `a` or `area`, in one piece and in parts.

use crate::conv;
use crate::global::this_is;
use crate::html::{address, ANCHOR, AREA, TITLE};
use crate::idl::{ro, rw, Attr};
use crate::page::page;
use crate::reflect::put;
use crate::url::Url;
use encoding_rs::UTF_8;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Call, Res, Value, Vm};

const HREF: u32 = 0;
const ORIGIN: u32 = 1;
const PROTOCOL: u32 = 2;
const USERNAME: u32 = 3;
const PASSWORD: u32 = 4;
const HOST: u32 = 5;
const HOSTNAME: u32 = 6;
const PORT: u32 = 7;
const PATHNAME: u32 = 8;
const SEARCH: u32 = 9;
const HASH: u32 = 10;
/// Set on the ones for `area`.
const OF_AREA: u32 = 16;

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &ANCHOR);
    crate::idl::members(vm, proto, &[rw("text", text, set_text)], &[]);
    let proto = crate::idl::install(vm, &TITLE);
    crate::idl::members(vm, proto, &[rw("text", title, set_title)], &[]);
    for (i, area) in [(&ANCHOR, 0), (&AREA, OF_AREA)] {
        let proto = crate::idl::install(vm, i);
        let part = |name, which| -> Attr { rw(name, get, set).with(which | area) };
        crate::idl::members(
            vm,
            proto,
            &[
                part("href", HREF),
                ro("origin", get).with(ORIGIN | area),
                part("protocol", PROTOCOL),
                part("username", USERNAME),
                part("password", PASSWORD),
                part("host", HOST),
                part("hostname", HOSTNAME),
                part("port", PORT),
                part("pathname", PATHNAME),
                part("search", SEARCH),
                part("hash", HASH),
            ],
            &[],
        );
        // Written as text, a link is its address.
        let key = vm.intern("href");
        if let Ok(Some(p)) = vm.get_own(proto, key) {
            let name = vm.intern("toString");
            let f = vm.new_native_data(name, 0, get, HREF | area);
            vm.put_new(proto, name, f.into(), kobo_js::shape::attr::ALL);
            let _ = p;
        }
    }
}
/// `text` of a link, which is all there is in it.
fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &ANCHOR)?;
    let t = page(vm).dom.text_of(n);
    Ok(conv::value(vm, &t))
}
fn set_text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &ANCHOR)?;
    fill(vm, c, n)
}
/// `text` of a title, which does not look into elements.
fn title(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &TITLE)?;
    let t = page(vm).dom.child_text(n);
    Ok(conv::value(vm, &t))
}
fn set_title(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this_is(vm, c, &TITLE)?;
    fill(vm, c, n)
}
fn fill(vm: &mut Vm, c: &Call, n: NodeId) -> Res<Value> {
    let v = c.arg(vm, 0);
    let t = conv::text(vm, v)?;
    let dom = &mut page(vm).dom;
    let doc = dom.node(n).doc;
    let t = (!t.is_empty()).then(|| dom.make_text(doc, t));
    dom.replace_all(n, t);
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn this(vm: &mut Vm, c: &Call) -> Res<NodeId> {
    this_is(
        vm,
        c,
        if c.data & OF_AREA != 0 {
            &AREA
        } else {
            &ANCHOR
        },
    )
}
fn url_of(vm: &mut Vm, n: NodeId) -> Option<Url> {
    let t = page(vm).dom.attr(n, &local_name!("href")).cloned()?;
    let full = address(vm, n, &t)?;
    Url::parse(&full, None)
}
fn get(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let which = c.data & 15;
    if which == HREF {
        // What most scripts ask for, and it is written out already.
        let Some(t) = page(vm).dom.attr(n, &local_name!("href")).cloned() else {
            return Ok(vm.new_str(""));
        };
        return Ok(match address(vm, n, &t) {
            Some(full) => vm.new_str(&full),
            None => conv::value(vm, &t.well_formed()),
        });
    }
    let url = url_of(vm, n);
    let s = match (url, which) {
        (None, PROTOCOL) => ":".into(),
        (None, _) => String::new(),
        (Some(u), ORIGIN) => u.origin(),
        (Some(u), PROTOCOL) => format!("{}:", u.scheme),
        (Some(u), USERNAME) => u.username,
        (Some(u), PASSWORD) => u.password,
        (Some(u), HOST) => u.host_text(),
        (Some(u), HOSTNAME) => u.hostname(),
        (Some(u), PORT) => u.port_text(),
        (Some(u), PATHNAME) => u.pathname(),
        (Some(u), SEARCH) => u.search(),
        (Some(u), _) => u.hash(),
    };
    Ok(vm.new_str(&s))
}
fn set(vm: &mut Vm, c: &Call) -> Res<Value> {
    let n = this(vm, c)?;
    let v = c.arg(vm, 0);
    let t = conv::usv(vm, v)?;
    let which = c.data & 15;
    if which == HREF {
        put(vm, n, &local_name!("href"), Some(t))?;
        return Ok(Value::UNDEFINED);
    }
    let Some(mut u) = url_of(vm, n) else {
        return Ok(Value::UNDEFINED);
    };
    let s = t.to_str();
    match which {
        PROTOCOL => u.set_protocol(&s),
        USERNAME => u.set_username(&s),
        PASSWORD => u.set_password(&s),
        HOST => u.set_host(&s),
        HOSTNAME => u.set_hostname(&s),
        PORT => u.set_port(&s),
        PATHNAME => u.set_pathname(&s),
        SEARCH => u.set_search(&s, UTF_8),
        _ => u.set_hash(&s),
    }
    put(vm, n, &local_name!("href"), Some(Text::from(u.href())))?;
    Ok(Value::UNDEFINED)
}

//! `cookieStore`: the cookies of a page by name, with promises. It says no more
//! than `document.cookie` does and keeps them in the same place.

use crate::conv;
use crate::error::dom_error;
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, QUIET};
use crate::handler::on;
use crate::idl::{members, need, op, promised, ro, this_single, Interface, INTERFACE};
use crate::kept::{asked_for, the_one};
use crate::location::cookies_at;
use crate::page::page;
use crate::shell::shell;
use crate::streams::resolved;
use kobo_js::{Call, Obj, Res, Value, Vm};

static COOKIE_STORE: Interface = Interface {
    name: "CookieStore",
    parent: Some(&EVENT_TARGET),
    attrs: &[on("onchange")],
    methods: &[
        op("get", 0, |vm, c| {
            with_all(vm, c, |vm, all| match all.into_iter().next() {
                Some((n, v)) => item(vm, &n, Some(&v)).into(),
                None => Value::NULL,
            })
        }),
        op("getAll", 0, |vm, c| {
            with_all(vm, c, |vm, all| {
                let list = all.iter().map(|(n, v)| item(vm, n, Some(v)).into());
                let list = list.collect();
                vm.new_array(list).into()
            })
        }),
        op("set", 1, |vm, c| {
            promised(vm, |vm| {
                let line = line_of(vm, c)?;
                write(vm, &line)?;
                Ok(resolved(vm, Value::UNDEFINED).into())
            })
        }),
        op("delete", 1, |vm, c| {
            promised(vm, |vm| {
                this_single(vm, c, &COOKIE_STORE)?;
                need(vm, c, 1)?;
                let v = c.arg(vm, 0);
                let mut line = match v.is_object() {
                    true => must(vm, v, "name")?,
                    false => conv::usv(vm, v)?.to_str().to_string(),
                };
                good(vm, &line, true)?;
                line.push('=');
                if v.is_object() {
                    line += &places(vm, v)?;
                }
                line += "; Max-Age=0; Secure";
                write(vm, &line)?;
                Ok(resolved(vm, Value::UNDEFINED).into())
            })
        }),
    ],
    ..INTERFACE
};

fn item(vm: &mut Vm, name: &str, value: Option<&str>) -> Obj {
    let name = vm.new_str(name);
    vm.root(name);
    let value = value.map_or(Value::UNDEFINED, |v| vm.new_str(v));
    vm.root(value);
    let o = conv::dict(vm, &[("name", name), ("value", value)]);
    vm.root(o.into());
    o
}
fn all_at(vm: &mut Vm, url: &str) -> Vec<(String, String)> {
    let all = shell(vm).cookies(url);
    let parts = all.split("; ").filter(|p| !p.is_empty());
    let pair = |p: &str| {
        let (n, v) = p.split_once('=').unwrap_or(("", p));
        (n.to_string(), v.to_string())
    };
    parts.map(pair).collect()
}
fn address(vm: &mut Vm) -> Res<Option<String>> {
    let doc = page(vm).doc();
    cookies_at(vm, doc)
}
fn with_all(
    vm: &mut Vm,
    c: &Call,
    give: impl FnOnce(&mut Vm, Vec<(String, String)>) -> Value,
) -> Res<Value> {
    promised(vm, |vm| {
        this_single(vm, c, &COOKIE_STORE)?;
        let v = c.arg(vm, 0);
        let name = if v.is_object() {
            match conv::member(vm, v, "name")? {
                Some(n) => Some(conv::usv(vm, n)?),
                None => None,
            }
        } else if v.is_undefined() {
            None
        } else {
            Some(conv::usv(vm, v)?)
        };
        let all = match address(vm)? {
            Some(url) => all_at(vm, &url),
            None => Vec::new(),
        };
        let all = all.into_iter();
        let all = all.filter(|(n, _)| name.as_ref().is_none_or(|x| x.to_str() == **n));
        let v = give(vm, all.collect());
        Ok(resolved(vm, v).into())
    })
}
fn must(vm: &mut Vm, v: Value, name: &str) -> Res<String> {
    match conv::member(vm, v, name)? {
        Some(v) => Ok(conv::usv(vm, v)?.to_str().to_string()),
        None => Err(vm.type_error(&format!("The cookie has no {name}."))),
    }
}
/// Nothing in a name or a value may begin another part of the line.
fn good(vm: &mut Vm, t: &str, is_name: bool) -> Res<()> {
    let bad = |c: char| c == ';' || c < ' ' || c == '\u{7f}' || is_name && c == '=';
    match t.contains(bad) {
        true => Err(vm.type_error("The cookie has signs in it that no cookie may have.")),
        false => Ok(()),
    }
}
/// The host and the path it is for.
fn places(vm: &mut Vm, v: Value) -> Res<String> {
    let mut out = String::new();
    let domain = conv::member(vm, v, "domain")?.filter(|d| !d.is_nullish());
    if let Some(d) = domain {
        let d = conv::usv(vm, d)?.to_str().to_string();
        good(vm, &d, true)?;
        out += &format!("; Domain={d}");
    }
    let path = match conv::member(vm, v, "path")? {
        Some(p) => conv::usv(vm, p)?.to_str().to_string(),
        None => "/".into(),
    };
    good(vm, &path, false)?;
    out += &format!("; Path={path}");
    Ok(out)
}
fn line_of(vm: &mut Vm, c: &Call) -> Res<String> {
    this_single(vm, c, &COOKIE_STORE)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    if !v.is_object() {
        need(vm, c, 2)?;
        let value = c.arg(vm, 1);
        let name = conv::usv(vm, v)?.to_str().to_string();
        let value = conv::usv(vm, value)?.to_str().to_string();
        good(vm, &name, true)?;
        good(vm, &value, false)?;
        return Ok(format!("{name}={value}; Path=/; SameSite=Strict; Secure"));
    }
    let (name, value) = (must(vm, v, "name")?, must(vm, v, "value")?);
    good(vm, &name, true)?;
    good(vm, &value, false)?;
    let mut line = format!("{name}={value}");
    line += &places(vm, v)?;
    if let Some(at) = conv::member(vm, v, "expires")?.filter(|e| !e.is_nullish()) {
        let at = conv::double(vm, at)?;
        let left = at / 1000.0 - crate::cookies::now() as f64;
        line += &format!("; Max-Age={}", left.ceil().clamp(-1.0, 1e12) as i64);
    }
    let site = match conv::member(vm, v, "sameSite")? {
        Some(s) => conv::usv(vm, s)?.to_str().to_ascii_lowercase(),
        None => "strict".into(),
    };
    line += match &*site {
        "strict" => "; SameSite=Strict",
        "lax" => "; SameSite=Lax",
        "none" => "; SameSite=None",
        _ => return Err(vm.type_error("There is no such value of sameSite.")),
    };
    line += "; Secure";
    Ok(line)
}
fn write(vm: &mut Vm, line: &str) -> Res<()> {
    let Some(url) = address(vm)? else {
        return Err(dom_error(vm, "SecurityError", "This page has no cookies."));
    };
    set(vm, &url, line);
    Ok(())
}
/// Sets a cookie for a script, whichever way it asked for that, and lets those
/// know who listen for it.
pub fn set(vm: &mut Vm, url: &str, line: &str) {
    if asked_for(vm, &COOKIE_STORE).is_none() {
        shell(vm).set_cookie(url, line);
        return;
    }
    let was = all_at(vm, url);
    shell(vm).set_cookie(url, line);
    let is = all_at(vm, url);
    let new: Vec<_> = is.iter().filter(|c| !was.contains(c)).collect();
    let gone = was.iter().filter(|c| !is.iter().any(|x| x.0 == c.0));
    let gone: Vec<_> = gone.collect();
    if new.is_empty() && gone.is_empty() {
        return;
    }
    let new: Vec<_> = new
        .iter()
        .map(|c| item(vm, &c.0, Some(&c.1)).into())
        .collect();
    let gone: Vec<_> = gone.iter().map(|c| item(vm, &c.0, None).into()).collect();
    let both = vm.new_array(new);
    vm.root(both.into());
    let gone = vm.new_array(gone);
    vm.root(gone.into());
    let both = vm.new_array(vec![both.into(), gone.into()]);
    crate::task::queue(vm, tell, both.into());
}
fn tell(vm: &mut Vm, both: Value) -> Res<()> {
    let Some(store) = asked_for(vm, &COOKIE_STORE) else {
        return Ok(());
    };
    let mut lists = Vec::new();
    for list in vm.list_from(both)? {
        let list = vm.list_from(list)?;
        lists.push(conv::frozen(vm, list)?);
        vm.root(lists[lists.len() - 1]);
    }
    let fields = [("changed", lists[0]), ("deleted", lists[1])];
    let e = trusted(
        vm,
        &crate::event::COOKIE_CHANGE_EVENT,
        "change",
        QUIET,
        &fields,
    );
    dispatch(vm, Target::Obj(store), e).map(|_| ())
}

pub fn install(vm: &mut Vm) {
    if !crate::window::is_secure(vm) {
        return;
    }
    crate::idl::install(vm, &COOKIE_STORE);
    crate::idl::install(vm, &crate::event::COOKIE_CHANGE_EVENT);
    let g = vm.global;
    let store = ro("cookieStore", |vm, _| Ok(the_one(vm, &COOKIE_STORE).into()));
    members(vm, g, &[store.replaceable()], &[]);
}

//! `cookieStore`: the cookies of a page by name, with promises. It says no more
//! than `document.cookie` does and keeps them in the same place.

use crate::conv;
use crate::error::dom_error;
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, QUIET};
use crate::handler::on;
use crate::idl::{members, need, op, promised, ro, this_single, Interface, INTERFACE};
use crate::kept::{asked_for, the_one};
use crate::location::cookies_at;
use crate::page::{page, Part};
use crate::shell::shell;
use crate::streams::resolved;
use crate::url::Url;
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::any::Any;
use std::collections::HashMap;

static COOKIE_STORE: Interface = Interface {
    name: "CookieStore",
    parent: Some(&EVENT_TARGET),
    methods: &[
        op("get", 0, |vm, c| {
            with_all(vm, c, true, |vm, all| match all.into_iter().next() {
                Some((n, v)) => item(vm, &n, Some(&v)).into(),
                None => Value::NULL,
            })
        }),
        op("getAll", 0, |vm, c| {
            with_all(vm, c, false, |vm, all| {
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
                let name = match v.is_object() {
                    true => must(vm, v, "name")?,
                    false => text(vm, v)?,
                };
                // One without a name has to have something else.
                let value = if name.is_empty() { "gone" } else { "" };
                let mut line = pair(vm, &name, value)?;
                line += &match v.is_object() {
                    true => places(vm, v)?,
                    false => "; Path=/".into(),
                };
                line += "; Max-Age=0; Secure";
                write(vm, &line)?;
                Ok(resolved(vm, Value::UNDEFINED).into())
            })
        }),
    ],
    ..INTERFACE
};

/// The longest path or host that a cookie may be for.
const LONGEST_PLACE: usize = 1024;

/// What a window's scripts have last seen of its cookies, so that they are
/// told of a change whoever made it.
#[derive(Default)]
struct Seen {
    all: Vec<(String, String)>,
    /// How each was last written here, by its name. One that is to last longer
    /// has changed too, which its value does not show.
    lines: HashMap<String, String>,
    /// The address the window had before its scripts gave it others.
    first: Option<String>,
}
impl Part for Seen {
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
/// Told before a script gives the window another address: its cookies stay
/// those of the address it came from.
pub fn moves(vm: &mut Vm, from: &str) {
    let first = &mut page(vm).part::<Seen>().first;
    first.get_or_insert_with(|| from.into());
}

pub fn item(vm: &mut Vm, name: &str, value: Option<&str>) -> Obj {
    let name = vm.new_str(name);
    vm.root(name);
    let value = value.map_or(Value::UNDEFINED, |v| vm.new_str(v));
    vm.root(value);
    let o = conv::dict(vm, &[("name", name), ("value", value)]);
    vm.root(o.into());
    o
}
/// What a script gives of a cookie for an event.
pub fn copied(vm: &mut Vm, v: Value) -> Res<Value> {
    let mut of = |name| -> Res<Option<String>> {
        let v = conv::member(vm, v, name)?;
        v.map(|v| Ok(conv::usv(vm, v)?.to_str().to_string()))
            .transpose()
    };
    let (name, value) = (of("name")?.unwrap_or_default(), of("value")?);
    Ok(item(vm, &name, value.as_deref()).into())
}
/// What a script of a page at an address can see of its cookies.
pub fn all_at(vm: &mut Vm, url: &str) -> Vec<(String, String)> {
    let all = shell(vm).cookies(url);
    let parts = all.split("; ").filter(|p| !p.is_empty());
    let pair = |p: &str| {
        let (n, v) = p.split_once('=').unwrap_or(("", p));
        (n.to_string(), v.to_string())
    };
    parts.map(pair).collect()
}
fn address(vm: &mut Vm) -> Res<Option<String>> {
    if crate::workers::is_worker(vm) {
        return of_worker(vm);
    }
    let doc = page(vm).doc();
    let now = cookies_at(vm, doc)?;
    let first = page(vm).part_ref::<Seen>().and_then(|s| s.first.clone());
    Ok(now.map(|now| first.unwrap_or(now)))
}
/// The address of a service worker, whose cookies are those of the pages that
/// it is for. What serves a frame in the page of another site has none, as that
/// frame has none either.
fn of_worker(vm: &mut Vm) -> Res<Option<String>> {
    let r = vm.realm();
    if crate::asker::is_stranger(page(vm), r) {
        return Ok(None);
    }
    let mut url = crate::location::here(vm);
    url.fragment = None;
    let is_kept = matches!(&*url.scheme, "http" | "https");
    Ok(is_kept.then(|| url.href()))
}
fn with_all(
    vm: &mut Vm,
    c: &Call,
    needs: bool,
    give: impl FnOnce(&mut Vm, Vec<(String, String)>) -> Value,
) -> Res<Value> {
    promised(vm, |vm| {
        this_single(vm, c, &COOKIE_STORE)?;
        let v = c.arg(vm, 0);
        let (mut name, mut at) = (None, None);
        if v.is_object() {
            name = conv::member(vm, v, "name")?;
            at = conv::member(vm, v, "url")?;
        } else if !v.is_undefined() {
            name = Some(v);
        }
        if needs && name.is_none() && at.is_none() {
            return Err(vm.type_error("A cookie is looked for by its name."));
        }
        let name = name.map(|n| text(vm, n)).transpose()?;
        let mut url = address(vm)?;
        if let Some(at) = at {
            let at = conv::usv(vm, at)?.to_str().to_string();
            url = other_address(vm, url, &at)?;
        }
        let all = match url {
            Some(url) => all_at(vm, &url),
            None => Vec::new(),
        };
        let all = all.into_iter();
        let all = all.filter(|(n, _)| name.as_ref().is_none_or(|x| x == n));
        let v = give(vm, all.collect());
        Ok(resolved(vm, v).into())
    })
}
/// The address that a script names to see its cookies. For a window that is
/// only its own, and for a worker any of its site.
fn other_address(vm: &mut Vm, own: Option<String>, at: &str) -> Res<Option<String>> {
    let Some(own) = own else {
        return Ok(None);
    };
    let base = Url::parse(&own, None);
    let mut to = Url::parse(at, base.as_ref());
    if let Some(to) = &mut to {
        to.fragment = None;
    }
    let is_worker = crate::workers::is_worker(vm);
    let fits = match (&base, &to) {
        (Some(own), Some(to)) if is_worker => own.origin() == to.origin(),
        (Some(own), Some(to)) => {
            let own = own.href();
            own.split('#').next() == Some(&*to.href())
        }
        _ => false,
    };
    match to {
        Some(to) if fits => Ok(Some(to.href())),
        _ => Err(vm.type_error("The cookies of that address are not for this page.")),
    }
}
/// A name or a value as it is kept, without the space around it.
fn text(vm: &mut Vm, v: Value) -> Res<String> {
    let t = conv::usv(vm, v)?.to_str();
    Ok(t.trim_matches([' ', '\t']).to_string())
}
fn must(vm: &mut Vm, v: Value, name: &str) -> Res<String> {
    match conv::member(vm, v, name)? {
        Some(v) => text(vm, v),
        None => Err(vm.type_error(&format!("The cookie has no {name}."))),
    }
}
/// Nothing in a name or a value may begin another part of the line.
fn good(vm: &mut Vm, t: &str) -> Res<()> {
    let bad = |c: char| c == ';' || c < ' ' && c != '\t' || c == '\u{7f}';
    match t.contains(bad) {
        true => Err(vm.type_error("The cookie has signs in it that no cookie may have.")),
        false => Ok(()),
    }
}
/// The start of the line. What has no name may not look as if it had one.
fn pair(vm: &mut Vm, name: &str, value: &str) -> Res<String> {
    good(vm, name)?;
    good(vm, value)?;
    if name.contains('=') || name.is_empty() && value.contains('=') {
        return Err(vm.type_error("The name of a cookie may not have a '=' in it."));
    }
    Ok(format!("{name}={value}"))
}
/// The host and the path it is for.
fn places(vm: &mut Vm, v: Value) -> Res<String> {
    let mut out = String::new();
    let domain = conv::member(vm, v, "domain")?.filter(|d| !d.is_nullish());
    if let Some(d) = domain {
        let d = conv::usv(vm, d)?.to_str().to_string();
        good(vm, &d)?;
        if d.starts_with('.') || d.len() > LONGEST_PLACE {
            return Err(vm.type_error("The cookie is for no such host."));
        }
        out += &format!("; Domain={d}");
    }
    let path = match conv::member(vm, v, "path")? {
        Some(p) => conv::usv(vm, p)?.to_str().to_string(),
        None => "/".into(),
    };
    good(vm, &path)?;
    if path.is_empty() {
        // Without one it is for the folder of the page.
        return Ok(out);
    }
    if !path.starts_with('/') || path.len() > LONGEST_PLACE {
        return Err(vm.type_error("The cookie is for no such path."));
    }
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
        let (name, value) = (text(vm, v)?, text(vm, value)?);
        let line = pair(vm, &name, &value)?;
        return Ok(line + "; Path=/; SameSite=Strict; Secure");
    }
    let (name, value) = (must(vm, v, "name")?, must(vm, v, "value")?);
    let mut line = pair(vm, &name, &value)?;
    line += &places(vm, v)?;
    let expires = conv::member(vm, v, "expires")?.filter(|e| !e.is_nullish());
    let max_age = conv::member(vm, v, "maxAge")?.filter(|e| !e.is_nullish());
    if expires.is_some() && max_age.is_some() {
        return Err(vm.type_error("Either expires or maxAge can be given, not both."));
    }
    let mut left = None;
    if let Some(at) = expires {
        let at = conv::double(vm, at)?;
        left = Some(at / 1000.0 - crate::cookies::now() as f64);
    }
    if let Some(n) = max_age {
        left = Some(conv::double(vm, n)?);
    }
    if let Some(left) = left {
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
    // A line of a page is let go without a word, but here somebody waits.
    if !crate::cookies::is_kept(&url, line) {
        return Err(vm.type_error("No cookie can be like that on this page."));
    }
    set(vm, &url, line);
    Ok(())
}
/// Sets a cookie for a script, whichever way it asked for that, and lets those
/// know who listen for it.
pub fn set(vm: &mut Vm, url: &str, line: &str) {
    shell(vm).set_cookie(url, line);
    #[cfg(feature = "offline")]
    crate::offline::cookies::look(vm);
    if crate::workers::is_worker(vm) {
        // Only windows are told by their store of what changes.
        let tell = |vm: &mut Vm, _: Value| {
            look(vm);
            Ok(())
        };
        return crate::task::queue_in(vm, crate::windows::MAIN, tell, Value::UNDEFINED);
    }
    if asked_for(vm, &COOKIE_STORE).is_none() {
        return;
    }
    let name = line.split(['=', ';']).next().unwrap_or("").trim();
    let old = page(vm).part::<Seen>().lines.get(name).cloned();
    let again = old.filter(|old| old != line).map(|_| name.to_string());
    look_for(vm, again.as_deref());
    let seen = page(vm).part::<Seen>();
    if seen.all.iter().any(|c| c.0 == name) {
        seen.lines.insert(name.into(), line.into());
    } else {
        seen.lines.remove(name);
    }
}
/// Tells those who listen what has changed since the last look, which a server
/// may have done with an answer.
pub fn look(vm: &mut Vm) {
    #[cfg(feature = "offline")]
    crate::offline::cookies::look(vm);
    if asked_for(vm, &COOKIE_STORE).is_some() {
        look_for(vm, None);
    }
}
fn look_for(vm: &mut Vm, again: Option<&str>) {
    let Ok(Some(url)) = address(vm) else {
        return;
    };
    let is = all_at(vm, &url);
    let was = std::mem::replace(&mut page(vm).part::<Seen>().all, is.clone());
    let new = is.iter();
    let new = new.filter(|c| !was.contains(c) || again.is_some_and(|n| n == c.0));
    let new: Vec<_> = new.collect();
    let gone = was.iter().filter(|c| !is.iter().any(|x| x.0 == c.0));
    let gone: Vec<_> = gone.collect();
    if new.is_empty() && gone.is_empty() {
        return;
    }
    let new = new.iter().map(|c| item(vm, &c.0, Some(&c.1)).into());
    let new = new.collect();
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
    let proto = crate::idl::install(vm, &COOKIE_STORE);
    // A worker is told in another way, for which see its registration.
    if !crate::workers::is_worker(vm) {
        members(vm, proto, &[on("onchange")], &[]);
        crate::idl::install(vm, &crate::event::COOKIE_CHANGE_EVENT);
    }
    let g = vm.global;
    let store = ro("cookieStore", |vm, _| {
        if asked_for(vm, &COOKIE_STORE).is_none() {
            if let Ok(Some(url)) = address(vm) {
                page(vm).part::<Seen>().all = all_at(vm, &url);
            }
        }
        Ok(the_one(vm, &COOKIE_STORE).into())
    });
    members(vm, g, &[store.replaceable()], &[]);
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::Offline;
    use std::time::Duration;

    /// What a script on a page says in the end.
    fn told(script: &str) -> String {
        let mut p = LivePage::new(
            "https://a.test/shop/cart",
            Options::default(),
            Box::new(Offline::new()),
        );
        p.read(&format!(
            "<script>const all = [], say = t => all.push('' + t), s = cookieStore; \
             const no = p => p.then(() => say('taken'), e => say(e.name)); \
             const wait = () => new Promise(f => setTimeout(f)); \
             (async () => {{ {script} }})().catch(e => say('!' + e))</script>"
        ));
        p.end();
        p.run(Duration::from_secs(1));
        p.eval("all.join(' ')").unwrap_or_default()
    }

    #[test]
    fn a_cookie_that_no_page_could_have_is_refused_aloud() {
        let all = told(
            "for (const c of [{ name: '', value: ' ' }, { name: '', value: 'a=b' },
                { name: 'a', value: 'b', domain: '.a.test' },
                { name: 'a', value: 'b', domain: 'b.test' },
                { name: 'a', value: 'b', path: 'shop' },
                { name: '__Host-a', value: 'b', domain: 'a.test' },
                { name: '__Http-a', value: 'b' },
                { name: 'a', value: 'b', expires: 1, maxAge: 1 }]) await no(s.set(c));
             await no(s.get()); await no(s.get({ url: '/other' }));
             say((await s.getAll()).length);",
        );
        assert_eq!(all, "TypeError ".repeat(10) + "0");
    }
    #[test]
    fn a_cookie_is_found_and_taken_away_by_its_name_alone() {
        let all = told(
            "await s.set(' id ', '1\\t'); say(JSON.stringify(await s.get('id')));
             await s.set({ name: 'here', value: 2, path: '' });
             history.pushState(0, '', '/elsewhere');
             say(document.cookie); say((await s.getAll()).length);
             await s.delete('id'); say(await s.get('id'));
             await s.set({ name: 'short', value: 3, maxAge: 0 }); say(await s.get('short'));",
        );
        assert_eq!(all, r#"{"name":"id","value":"1"} id=1 2 null null"#);
    }
    #[test]
    fn those_who_listen_hear_of_each_change_once() {
        let all = told(
            "s.onchange = e => say([...e.changed.map(c => c.name + '=' + c.value),
                ...e.deleted.map(c => '-' + c.name)]);
             await s.set('a', 1); await s.set('a', 1); await wait();
             await s.set({ name: 'a', value: 1, maxAge: 100 }); await wait();
             document.cookie = 'a=2; Path=/'; await wait();
             await s.delete('none'); await s.delete('a'); await wait();
             const e = new CookieChangeEvent('change', { changed: [{ name: 'x', value: 5 }] });
             say(e.changed[0].name + e.deleted.length);",
        );
        assert_eq!(all, "a=1 a=1 a=2 -a x0");
    }
}

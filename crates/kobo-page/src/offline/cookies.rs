//! `registration.cookies`: the cookies that a site wants its worker to hear of
//! when they change, whether or not a page of it is there to tell it.
//!
//! What has changed is found by looking at them again, as for the pages
//! themselves in [`crate::cookie_store`], so a cookie that no script may see is
//! not told of either. What happens while no page is open that knows of the
//! worker is not told later.

use super::events::{self, What};
use super::objects;
use super::registry::{self, registry, Registration};
use crate::conv;
use crate::cookie_store::{all_at, item};
use crate::error::dom_error;
use crate::idl::{illegal_this, need, op, promised, Interface, INTERFACE};
use crate::page::page;
use crate::streams::resolved;
use crate::task;
use crate::windows::MAIN;
use kobo_js::{Call, Res, Value, Vm};

/// How many wishes a worker can have.
const MOST: usize = 100;
/// How many changes may wait to be told, and how often a worker is told of what
/// it has changed itself. One that answers each change with another one would
/// never rest.
const MOST_NEWS: usize = 100;

pub type Pair = (String, String);
/// A cookie by its name, or all of them, as a page at an address has them.
pub type Wish = (Option<String>, String);
/// What a worker is told: cookies that are new or have another value, and those
/// that are no more.
#[derive(Default)]
pub struct Change {
    pub changed: Vec<Pair>,
    pub deleted: Vec<Pair>,
}
/// What a registration has of this.
#[derive(Default)]
pub struct Wishes {
    pub all: Vec<Wish>,
    /// What there was at each of the addresses when it was last looked.
    seen: Vec<(String, Vec<Pair>)>,
    news: Vec<Change>,
    /// How many of the last changes were its worker's own.
    own: usize,
}
impl Wishes {
    /// Whether somebody waits for a cookie at an address.
    fn wants(&self, name: &str, url: &str) -> bool {
        let is_it = |w: &Wish| w.1 == url && w.0.as_deref().is_none_or(|n| n == name);
        self.all.iter().any(is_it)
    }
    /// Takes what there is now and gives what is new about it. The same cookie
    /// may be wished for in several ways and is told of once.
    fn compare(&mut self, now: Vec<(String, Vec<Pair>)>) -> Change {
        let mut out = Change::default();
        for (url, is) in now {
            let Some(at) = self.seen.iter().position(|s| s.0 == url) else {
                continue;
            };
            let was = std::mem::replace(&mut self.seen[at].1, is.clone());
            for c in &is {
                let is_new = !was.contains(c) && !out.changed.contains(c);
                if is_new && self.wants(&c.0, &url) {
                    out.changed.push(c.clone());
                }
            }
            for c in was {
                let is_gone = !is.iter().any(|x| x.0 == c.0);
                let is_told = out.deleted.iter().any(|x| x.0 == c.0);
                if is_gone && !is_told && self.wants(&c.0, &url) {
                    out.deleted.push(c);
                }
            }
        }
        out
    }
}
/// A worker of a frame in the page of another site has no cookies, as that
/// frame has none either.
fn has_cookies(r: &Registration) -> bool {
    r.key == crate::url::origin(&r.scope)
}

/// Looks at the cookies of the addresses that a registration has not seen any
/// of yet, and forgets those it does not ask for any more.
pub fn begin(vm: &mut Vm, of: u32) {
    let Some(r) = registry(page(vm)).get(of).filter(|r| has_cookies(r)) else {
        return;
    };
    let Wishes { all, seen, .. } = &mut r.cookies;
    seen.retain(|s| all.iter().any(|w| w.1 == s.0));
    let mut urls: Vec<String> = Vec::new();
    for (_, url) in all.iter() {
        if !urls.contains(url) && !seen.iter().any(|s| s.0 == *url) {
            urls.push(url.clone());
        }
    }
    for url in urls {
        let now = all_at(vm, &url);
        if let Some(r) = registry(page(vm)).get(of) {
            r.cookies.seen.push((url, now));
        }
    }
}
/// Cookies may have changed: finds out for whom that is something new.
pub fn look(vm: &mut Vm) {
    let p = page(vm);
    let by = super::version_at(p, p.realm);
    let Some(all) = registry::known(p) else {
        return;
    };
    let by = by.and_then(|v| all.see(v)).map(|v| v.of);
    let due = all.all.iter().filter(|r| !r.cookies.seen.is_empty());
    let urls =
        |r: &Registration| -> Vec<String> { r.cookies.seen.iter().map(|s| s.0.clone()).collect() };
    let due: Vec<(u32, Vec<String>)> = due.map(|r| (r.id, urls(r))).collect();
    for (of, urls) in due {
        let mut now = Vec::new();
        for url in urls {
            let all = all_at(vm, &url);
            now.push((url, all));
        }
        let Some(r) = registry(page(vm)).get(of) else {
            continue;
        };
        let change = r.cookies.compare(now);
        if change.changed.is_empty() && change.deleted.is_empty() {
            continue;
        }
        r.cookies.own = if by == Some(of) { r.cookies.own + 1 } else { 0 };
        if r.cookies.own > MOST_NEWS || r.cookies.news.len() >= MOST_NEWS {
            continue;
        }
        r.cookies.news.push(change);
        // Whoever looks may be in the middle of something, and a worker that
        // rests has to be started for this.
        task::queue_in(vm, MAIN, tell, Value::from_u32(of));
    }
}
fn tell(vm: &mut Vm, of: Value) -> Res<()> {
    let of = vm.to_uint32(of)?;
    let Some(r) = registry(page(vm)).get(of) else {
        return Ok(());
    };
    let news = std::mem::take(&mut r.cookies.news);
    let Some(version) = r.active.filter(|_| !r.gone) else {
        return Ok(());
    };
    for change in news {
        events::send(vm, version, What::Cookies(change));
    }
    Ok(())
}
/// The list of an event.
pub fn list(vm: &mut Vm, all: &[Pair], with_values: bool) -> Res<Value> {
    let items = all.iter().map(|c| {
        let value = with_values.then_some(&*c.1);
        item(vm, &c.0, value).into()
    });
    let items = items.collect();
    let list = conv::frozen(vm, items)?;
    vm.root(list);
    Ok(list)
}

// ---- What a script sees ----

/// `CookieStoreManager`, with the number of its registration.
pub struct Manager(pub u32);
crate::idl::plain_data!(Manager);

pub static MANAGER: Interface = Interface {
    name: "CookieStoreManager",
    methods: &[
        op("subscribe", 1, |vm, c| {
            promised(vm, |vm| {
                let (of, wishes) = given(vm, c)?;
                change(vm, of, |all| {
                    for w in wishes {
                        if !all.contains(&w) {
                            all.push(w);
                        }
                    }
                })
            })
        }),
        op("getSubscriptions", 0, |vm, c| {
            promised(vm, |vm| {
                let of = this(vm, c)?;
                let r = registry(page(vm)).get(of);
                let all = r.map_or(Vec::new(), |r| r.cookies.all.clone());
                let mut list = Vec::new();
                for (name, url) in all {
                    let url = vm.new_str(&url);
                    vm.root(url);
                    let mut members = vec![("url", url)];
                    if let Some(name) = name {
                        let name = vm.new_str(&name);
                        vm.root(name);
                        members.insert(0, ("name", name));
                    }
                    let o = conv::dict(vm, &members);
                    vm.root(o.into());
                    list.push(o.into());
                }
                let list = vm.new_array(list);
                vm.root(list.into());
                Ok(resolved(vm, list.into()).into())
            })
        }),
        op("unsubscribe", 1, |vm, c| {
            promised(vm, |vm| {
                let (of, wishes) = given(vm, c)?;
                change(vm, of, |all| all.retain(|w| !wishes.contains(w)))
            })
        }),
    ],
    ..INTERFACE
};
fn this(vm: &mut Vm, c: &Call) -> Res<u32> {
    match vm.host_data::<Manager>(c.this) {
        Some(m) => Ok(m.0),
        None => illegal_this(vm),
    }
}
/// The registration, and what a script gives of wishes. What one does not say
/// is any name, and the scope of the worker.
fn given(vm: &mut Vm, c: &Call) -> Res<(u32, Vec<Wish>)> {
    let of = this(vm, c)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let mut out = Vec::new();
    let Some(scope) = { registry(page(vm)).get(of) }.map(|r| r.scope.clone()) else {
        return Err(ended(vm));
    };
    for v in conv::sequence(vm, v)? {
        let mut text = |name| -> Res<Option<String>> {
            let v = conv::member(vm, v, name)?;
            v.map(|v| Ok(conv::usv(vm, v)?.to_str().to_string()))
                .transpose()
        };
        let (name, url) = (text("name")?, text("url")?);
        let url = match url {
            Some(url) => objects::resolve(vm, &url, None).map(|u| u.href()),
            None => Some(scope.clone()),
        };
        let Some(url) = url.filter(|u| u.starts_with(&*scope)) else {
            return Err(vm.type_error("The worker is not for that address."));
        };
        out.push((name, url));
    }
    Ok((of, out))
}
fn ended(vm: &mut Vm) -> kobo_js::Throw {
    dom_error(vm, "InvalidStateError", "The registration is no more.")
}
fn change(vm: &mut Vm, of: u32, run: impl FnOnce(&mut Vec<Wish>)) -> Res<Value> {
    let Some(r) = registry(page(vm)).get(of) else {
        return Err(ended(vm));
    };
    let mut all = r.cookies.all.clone();
    run(&mut all);
    if all.len() > MOST {
        let message = "The worker asks for too many cookies.";
        return Err(dom_error(vm, "QuotaExceededError", message));
    }
    let key = r.key.clone();
    r.cookies.all = all;
    begin(vm, of);
    registry::save(vm, &key);
    Ok(resolved(vm, Value::UNDEFINED).into())
}

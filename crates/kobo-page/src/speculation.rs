//! Fetching a page before the reader goes to it, where the page that is open
//! has said that they probably will.
//!
//! The rules for that come from the page itself; see [`rules`]. Those that name
//! links are looked at again whenever the page changes. What is fetched lies
//! here, and whoever goes to that address from this page is given it in
//! `frame/ahead.rs` instead of asking the server once more.
//!
//! All of this costs data and battery for pages that may never be read, so it
//! is only done where the program says so with
//! [`speculation`](crate::live::Options::speculation). Elsewhere scripts hear
//! that there is no such thing.

mod rules;
pub mod varies;

use crate::net::{Arrival, Head, Rank, Request, Site};
use crate::page::{page, Page, Part};
use crate::structured::Member;
use crate::url::Url;
use crate::windows::realm_around;
use kobo_dom::{local_name, Change, NodeId};
use kobo_js::{Res, Value, Vm};
use rules::{Eagerness, Rule, Source};
use std::any::Any;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use varies::Varies;

struct RuleSet {
    /// Where it stands. The rules go when that does.
    script: Option<NodeId>,
    rules: Vec<Rule>,
}
/// A file with rules that is on its way.
struct File {
    url: String,
    body: Vec<u8>,
}
/// A page that was asked for before anybody went there.
struct Early {
    /// Its number on the wire. `None` once there is nothing more to be had of
    /// it: somebody has gone there, or it was no good.
    id: Option<u64>,
    url: Url,
    /// What the rule says.
    policy: &'static str,
    /// What the request says.
    said: &'static str,
    referrer: String,
    /// The server was told who the reader is.
    is_known: bool,
    hint: Option<Varies>,
    began: Instant,
    got: Vec<Arrival>,
    bytes: usize,
}
#[derive(Default)]
struct Speculations {
    sets: Vec<RuleSet>,
    files: HashMap<u64, File>,
    early: Vec<Early>,
    /// The rules are about to be looked at.
    is_due: bool,
    /// The same for a while from now.
    is_planned: bool,
}
impl Part for Speculations {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn nodes(&self) -> Vec<NodeId> {
        self.sets.iter().filter_map(|s| s.script).collect()
    }
    fn weigh(&self) -> usize {
        self.early.iter().map(|e| e.bytes).sum()
    }
}
fn part(vm: &mut Vm) -> &mut Speculations {
    page(vm).part()
}

/// So many pages of one window are known at a time, with those that were used.
const MOST: usize = 50;
/// A page that takes more room than that is fetched when it is needed.
const LARGEST: usize = 4 << 20;
/// All of them together.
const MOST_BYTES: usize = 16 << 20;
/// Afterwards it may no longer be what the server would say.
const LASTS: Duration = Duration::from_secs(300);
/// So many links of a page are looked at.
const MOST_LINKS: usize = 4000;
/// A file with rules that is larger than that is left alone.
const LARGEST_FILE: usize = 1 << 20;
/// The mouse has to rest on a link for so many milliseconds, as it passes over
/// many on its way.
const RESTS: f64 = 80.0;
/// While a page changes in every frame its links are looked at after so many
/// milliseconds.
const BETWEEN: f64 = 100.0;

/// Whether this program wants any of it.
pub fn is_on(p: &Page) -> bool {
    p.options.speculation
}
/// Whether the running window is one that somebody goes from page to page in.
/// The frames of a page are not.
fn is_front(p: &Page) -> bool {
    match crate::frame::frame_at(p, p.realm) {
        Some(n) => crate::frame::popup::of(p, n).is_some(),
        None => p.realm == crate::windows::MAIN,
    }
}

// ---- Where rules come from ----

/// The rules in a script element. What makes no sense is thrown.
pub fn add(vm: &mut Vm, script: NodeId, text: &str) -> Res<()> {
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let rules = rules::parse(vm, text, &base, None)?;
    keep(vm, Some(script), rules);
    Ok(())
}
fn keep(vm: &mut Vm, script: Option<NodeId>, rules: Vec<Rule>) {
    if rules.is_empty() || !is_front(page(vm)) {
        return;
    }
    part(vm).sets.push(RuleSet { script, rules });
    page(vm).speculates = true;
    stir(vm, 0.0);
}
/// Fetches the rules that the server names for a page that has just come. To be
/// called in its window.
pub fn of_headers(vm: &mut Vm, url: &str, headers: &[(String, String)]) {
    let p = page(vm);
    if !is_on(p) || !is_front(p) {
        return;
    }
    let Some(all) = crate::structured::joined(headers, "speculation-rules") else {
        return;
    };
    for m in crate::structured::list(&all).unwrap_or_default() {
        // One that stands in brackets is no address.
        let name = match &m {
            Member::One(i) => i.bare.text(),
            Member::Many(..) => None,
        };
        let Some(name) = name else { continue };
        let to = crate::url::resolve(url, name);
        let Some(to) = to.filter(|to| to.starts_with("http")) else {
            continue;
        };
        if part(vm).files.len() >= MOST {
            return;
        }
        let mut request = Request::get(&to);
        request.rank = Rank::Later;
        request.dest = "speculationrules";
        request.across("");
        let request = page(vm).sign(request);
        let id = page(vm).wire.borrow_mut().start(request);
        page(vm).wire.borrow_mut().stands_apart(id);
        let body = Vec::new();
        part(vm).files.insert(id, File { url: to, body });
        page(vm).speculates = true;
    }
}
fn file_came(vm: &mut Vm, id: u64, what: &Arrival) {
    match what {
        Arrival::Sent(_) | Arrival::Picture(..) => {}
        Arrival::Head(h) => {
            let kind = crate::script::essence(&h.kind().unwrap_or_default());
            let is_good =
                (200..300).contains(&h.status) && kind == "application/speculationrules+json";
            if !is_good {
                part(vm).files.remove(&id);
                page(vm).wire.borrow_mut().cancel(id);
            } else if let Some(f) = part(vm).files.get_mut(&id) {
                if !h.url.is_empty() {
                    f.url.clone_from(&h.url);
                }
            }
        }
        Arrival::Data(d) => {
            let Some(f) = part(vm).files.get_mut(&id) else {
                return;
            };
            f.body.extend_from_slice(d);
            if f.body.len() > LARGEST_FILE {
                part(vm).files.remove(&id);
                page(vm).wire.borrow_mut().cancel(id);
            }
        }
        Arrival::Failed(_) => {
            part(vm).files.remove(&id);
        }
        Arrival::Done => {
            let Some(f) = part(vm).files.remove(&id) else {
                return;
            };
            let doc = page(vm).doc();
            let base = crate::document::base_url(vm, doc);
            let (text, _) = encoding_rs::UTF_8.decode_with_bom_removal(&f.body);
            match rules::parse(vm, &text, &base, Some(&f.url)) {
                Ok(rules) => keep(vm, None, rules),
                Err(t) => {
                    let why = vm.describe(t.value());
                    let what = format!("The rules at {} make no sense: {why}", f.url);
                    page(vm).console.push(what);
                }
            }
        }
    }
}

// ---- When they are looked at ----

/// Has the rules of the running window looked at once the script is done, or a
/// while after that.
fn stir(vm: &mut Vm, ms: f64) {
    let part = part(vm);
    // A look that is planned for later does not hold up one that is due now.
    let (is_due, is_planned) = (part.is_due, part.is_planned);
    if is_due || is_planned && ms > 0.0 {
        return;
    }
    match ms > 0.0 {
        true => part.is_planned = true,
        false => part.is_due = true,
    }
    match ms > 0.0 {
        true => _ = crate::task::after(vm, ms, look_as_planned, Value::UNDEFINED),
        false => crate::task::queue(vm, look, Value::UNDEFINED),
    }
}
/// Follows the page, whose links and rules may be others now.
pub fn changed(vm: &mut Vm, change: &Change) -> Res<()> {
    if !page(vm).speculates {
        return Ok(());
    }
    if page(vm)
        .part_ref::<Speculations>()
        .is_none_or(|s| s.sets.is_empty())
    {
        return Ok(());
    }
    if let Change::Disconnected(..) = change {
        let sets = std::mem::take(&mut part(vm).sets);
        let dom = &page(vm).dom;
        let is_there = |s: &RuleSet| s.script.is_none_or(|n| dom.node(n).connected);
        let sets = sets.into_iter().filter(is_there).collect();
        part(vm).sets = sets;
    }
    stir(vm, 0.0);
    Ok(())
}
/// A frame is being made, so links may have come into sight, or gone, without
/// a change of the page itself.
pub fn before_frame(vm: &mut Vm) {
    for r in crate::frame::windows(page(vm)) {
        let own = page(vm).part_of::<Speculations>(r);
        if own.is_some_and(|s| s.sets.iter().any(names_links)) {
            vm.in_realm(r, |vm| stir(vm, BETWEEN));
        }
    }
}
fn names_links(s: &RuleSet) -> bool {
    let mut all = s.rules.iter();
    all.any(|r| matches!(r.source, Source::Links(_)))
}
/// The mouse is on something, or it was pressed.
pub fn touched(vm: &mut Vm, n: NodeId, is_pressed: bool) -> Res<()> {
    let p = page(vm);
    if !p.speculates {
        return Ok(());
    }
    let mut around = crate::focus::flat_ancestors(p, n);
    let Some(link) = around.find(|&a| is_link(p, a)) else {
        return Ok(());
    };
    drop(around);
    let realm = realm_around(p, link);
    vm.in_realm(realm, |vm| {
        let own = page(vm).part_ref::<Speculations>();
        if own.is_none_or(|s| s.sets.is_empty()) {
            return Ok(());
        }
        if is_pressed {
            return go_for(vm, link, Eagerness::Conservative);
        }
        let v = crate::page::wrap(vm, link);
        crate::task::after(vm, RESTS, rested, v);
        Ok(())
    })
}
fn rested(vm: &mut Vm, link: Value) -> Res<()> {
    let link = crate::conv::node(vm, link)?;
    let p = page(vm);
    let on = crate::ui::hovered(p);
    let is_there = on.is_some_and(|n| crate::focus::flat_ancestors(p, n).any(|a| a == link));
    match is_there {
        true => go_for(vm, link, Eagerness::Moderate),
        false => Ok(()),
    }
}
/// Fetches what a link leads to if some rule wants that by now.
fn go_for(vm: &mut Vm, link: NodeId, how: Eagerness) -> Res<()> {
    let Some(to) = address(vm, link) else {
        return Ok(());
    };
    let mut wishes = wishes(vm)?;
    wishes.retain(|w| w.eagerness >= how && is_same_page(&w.url, &to));
    fetch_all(vm, wishes);
    Ok(())
}

/// A page that some rule wants to have.
struct Wish {
    url: Url,
    eagerness: Eagerness,
    policy: &'static str,
    tags: Vec<Option<String>>,
    is_veiled: bool,
    hint: Option<Varies>,
}
fn is_same_page(a: &Url, b: &Url) -> bool {
    a.without_fragment() == b.without_fragment()
}
fn is_link(p: &Page, n: NodeId) -> bool {
    (p.dom.is_html(n, &local_name!("a")) || p.dom.is_html(n, &local_name!("area")))
        && p.dom.has_attr(n, &local_name!("href"))
}
fn address(vm: &mut Vm, link: NodeId) -> Option<Url> {
    let text = page(vm).dom.attr(link, &local_name!("href"))?.clone();
    let url = crate::html::address(vm, link, &text)?;
    Url::parse(&url, None).filter(rules::is_page)
}
fn look_as_planned(vm: &mut Vm, v: Value) -> Res<()> {
    part(vm).is_planned = false;
    look(vm, v)
}
/// Goes over the rules, and has what they want at once fetched.
fn look(vm: &mut Vm, _: Value) -> Res<()> {
    part(vm).is_due = false;
    if part(vm).sets.iter().any(names_links) && page(vm).scripts.sheets > 0 {
        // Which links are there to be seen is not known yet.
        stir(vm, BETWEEN);
        return Ok(());
    }
    let mut wishes = wishes(vm)?;
    // What nobody wants any more is not kept, nor waited for.
    let mut gone = Vec::new();
    part(vm).early.retain(|e| {
        let mut wants = wishes.iter();
        let stays = wants.any(|w| w.policy == e.policy && is_same_page(&w.url, &e.url));
        gone.extend(e.id.filter(|_| !stays));
        stays
    });
    for id in gone {
        page(vm).wire.borrow_mut().cancel(id);
    }
    wishes.retain(|w| w.eagerness == Eagerness::Immediate);
    fetch_all(vm, wishes);
    Ok(())
}
fn wishes(vm: &mut Vm) -> Res<Vec<Wish>> {
    let doc = page(vm).doc();
    let base = crate::document::base_url(vm, doc);
    let mut links = Vec::new();
    if part(vm).sets.iter().any(names_links) {
        let here = crate::handler::page_url(vm);
        let here = Url::parse(&here, None);
        let p = page(vm);
        let all = p.dom.composed_subtree(doc).filter(|&n| is_link(p, n));
        for n in all.take(MOST_LINKS).collect::<Vec<_>>() {
            let Some(url) = address(vm, n) else { continue };
            // A place on this very page is there already.
            let is_here = here.as_ref().is_some_and(|h| is_same_page(h, &url));
            if url.fragment.is_none() || !is_here {
                links.push((n, url));
            }
        }
    }
    let mut out = Vec::new();
    // They change what they remember of their patterns as they are asked.
    let mut sets = std::mem::take(&mut part(vm).sets);
    let mut done = Ok(());
    for rule in sets.iter_mut().flat_map(|s| &mut s.rules) {
        done = done.and_then(|()| gather(vm, rule, &links, &base, &mut out));
    }
    let own = part(vm);
    sets.append(&mut own.sets);
    own.sets = sets;
    done.map(|()| out)
}
fn gather(
    vm: &mut Vm,
    rule: &mut Rule,
    links: &[(NodeId, Url)],
    base: &str,
    out: &mut Vec<Wish>,
) -> Res<()> {
    let mut all: Vec<(Url, &'static str)> = Vec::new();
    match &mut rule.source {
        Source::List(urls) => {
            let policy = rule.policy.unwrap_or("");
            all.extend(urls.iter().map(|u| (u.clone(), policy)));
        }
        Source::Links(test) => {
            for (n, url) in links {
                if test.is_met(vm, *n, url, base)? && crate::css::is_shown(vm, *n) {
                    let own = crate::fetch::policy::of_element(page(vm), *n);
                    all.push((url.clone(), rule.policy.unwrap_or(own)));
                }
            }
        }
    }
    out.extend(all.into_iter().map(|(url, policy)| Wish {
        url,
        eagerness: rule.eagerness,
        policy,
        tags: rule.tags.clone(),
        is_veiled: rule.is_veiled,
        hint: rule.hint.clone(),
    }));
    Ok(())
}

// ---- Fetching ----

/// Asks for all of these that were not asked for yet. Those for one page go
/// together, with the names of all their rules.
fn fetch_all(vm: &mut Vm, wishes: Vec<Wish>) {
    let mut places: HashMap<(String, &'static str), usize> = HashMap::new();
    let mut all: Vec<Wish> = Vec::new();
    for w in wishes {
        let key = (w.url.without_fragment(), w.policy);
        match places.get(&key).and_then(|&i| all.get_mut(i)) {
            Some(first) => {
                first.tags.extend(w.tags);
                first.is_veiled |= w.is_veiled;
                first.hint = first.hint.take().or(w.hint);
            }
            None => {
                places.insert(key, all.len());
                all.push(w);
            }
        }
    }
    for w in all {
        fetch(vm, w);
    }
}
/// Whether a policy tells other sites no more of the reader's way than the
/// usual one does.
fn is_strict(policy: &str) -> bool {
    matches!(
        policy,
        "" | "strict-origin-when-cross-origin" | "strict-origin" | "same-origin" | "no-referrer"
    )
}
/// Whether an address is of another site that knows the reader. It is told
/// nothing before they go there, and what it says to a stranger is not what
/// they are to see.
fn knows_reader(vm: &mut Vm, url: &Url) -> bool {
    let from = own_origin(vm);
    Site::between(&from, url) == Site::Foreign
        && !crate::shell::shell(vm).cookies(&url.href()).is_empty()
}
fn own_origin(vm: &mut Vm) -> String {
    let p = page(vm);
    crate::asker::origin(p, p.realm)
}
fn fetch(vm: &mut Vm, w: Wish) {
    if !crate::fetch::load::is_trustworthy(&w.url) || knows_reader(vm, &w.url) {
        return;
    }
    let from = own_origin(vm);
    let site = Site::between(&from, &w.url);
    // Nobody here can hide the way that a request comes.
    if w.is_veiled && site != Site::Own {
        return;
    }
    let p = page(vm);
    // Whoever serves the pages of a site here is only asked for those that the
    // reader goes to.
    #[cfg(feature = "offline")]
    if crate::offline::registry::has_any(p) {
        return;
    }
    let realm = p.realm;
    let said = match w.policy {
        "" => crate::fetch::policy::of_page(vm),
        own => own,
    };
    if site == Site::Foreign && !is_strict(said) {
        return;
    }
    let all = &part(vm).early;
    let is_known = all.iter().any(|e| is_same_page(&e.url, &w.url));
    let bytes: usize = all.iter().map(|e| e.bytes).sum();
    if is_known || all.len() >= MOST || bytes >= MOST_BYTES {
        return;
    }
    let mut request = crate::preload::ahead(&w.url.without_fragment());
    if site != Site::Foreign {
        let tags = ("Sec-Speculation-Tags".into(), tags(w.tags));
        request.headers.push(tags);
    }
    request.policy = said;
    if site == Site::Foreign {
        (request.credentials, request.includes) = (false, false);
    }
    let p = page(vm);
    p.tell_from(realm, &mut request);
    let referrer = request.referrer().unwrap_or_default().to_string();
    let said = request.policy;
    let request = p.sign_ahead(realm, request);
    let id = p.wire.borrow_mut().start(request);
    p.wire.borrow_mut().stands_apart(id);
    part(vm).early.push(Early {
        id: Some(id),
        url: w.url,
        policy: w.policy,
        said,
        referrer,
        is_known: site != Site::Foreign,
        hint: w.hint,
        began: kobo_js::clock::now(),
        got: Vec::new(),
        bytes: 0,
    });
}
/// Whether all of a page has been fetched for the running window, and nobody
/// has gone there yet.
pub fn has(vm: &mut Vm, url: &str) -> bool {
    let Some(own) = page(vm).part_ref::<Speculations>() else {
        return false;
    };
    let Some(url) = Url::parse(url, None) else {
        return false;
    };
    let now = kobo_js::clock::now();
    own.early.iter().any(|e| {
        let is_whole = e.id.is_some() && matches!(e.got.last(), Some(Arrival::Done));
        let is_new = now.saturating_duration_since(e.began) < LASTS;
        is_whole && is_new && is_same_page(&e.url, &url)
    })
}
/// The names of rules as a server gets them: each once and in order, those
/// without one first.
fn tags(mut all: Vec<Option<String>>) -> String {
    all.sort();
    all.dedup();
    let write = |t: Option<String>| match t {
        Some(t) => format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")),
        None => "null".into(),
    };
    let all: Vec<String> = all.into_iter().map(write).collect();
    all.join(", ")
}
/// Something came from the network for the running window. False when it was for
/// nothing that is asked for here.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> bool {
    let p = page(vm);
    if !p.speculates || p.part_ref::<Speculations>().is_none() {
        return false;
    }
    let own = part(vm);
    if own.files.contains_key(&id) {
        file_came(vm, id, what);
        return true;
    }
    let Some(e) = own.early.iter_mut().find(|e| e.id == Some(id)) else {
        return false;
    };
    let is_good = match what {
        Arrival::Sent(_) | Arrival::Picture(..) => return true,
        // The reader may see another answer when they come, or what is wrong.
        Arrival::Head(h) => is_page_there(h),
        Arrival::Data(d) => {
            e.bytes += d.len();
            e.bytes <= LARGEST
        }
        Arrival::Done => true,
        Arrival::Failed(_) => false,
    };
    if is_good {
        let mut what = what.clone();
        if let Arrival::Head(h) = &mut what {
            // A server that knew who asked has been obeyed just now. What its
            // site keeps from here on is not what was meant.
            if e.is_known {
                let is_done = |name: &str| name.eq_ignore_ascii_case("clear-site-data");
                h.headers.retain(|x| !is_done(&x.0));
            }
        }
        e.got.push(what);
        return true;
    }
    (e.id, e.bytes) = (None, 0);
    e.got.clear();
    page(vm).wire.borrow_mut().cancel(id);
    true
}
/// Lets go of all that the pages of a site have had fetched, as its server has
/// asked for. `key` is the name that things are kept under for them. They may
/// ask for it anew.
pub fn forget_site(vm: &mut Vm, key: &str) {
    if !page(vm).speculates {
        return;
    }
    for r in crate::frame::windows(page(vm)) {
        let p = page(vm);
        let own = crate::asker::origin(p, r);
        if own.is_empty() || crate::asker::kept_for(p, r, own) != key {
            continue;
        }
        let Some(own) = p.part_of::<Speculations>(r) else {
            continue;
        };
        let ids: Vec<u64> = own.early.iter().filter_map(|e| e.id).collect();
        vm.in_realm(r, |vm| part(vm).early.clear());
        for id in ids {
            page(vm).wire.borrow_mut().cancel(id);
        }
    }
}
/// Whether an answer is one that a reader can be shown later.
pub fn is_page_there(h: &Head) -> bool {
    (200..300).contains(&h.status)
}

// ---- Going there ----

/// A page that was fetched, for the window that shows it now.
pub struct Found {
    pub id: u64,
    /// The address that was asked for.
    pub url: Url,
    /// What has come so far, beginning with the head.
    pub got: Vec<Arrival>,
    pub referrer: String,
    pub policy: &'static str,
}
/// What was fetched for whoever goes to an address from the running window. It
/// is theirs now and not here any more. If the head has yet to come, it may
/// turn out to be of no use.
pub fn take(vm: &mut Vm, url: &Url) -> Option<Found> {
    page(vm).part_ref::<Speculations>()?;
    if knows_reader(vm, url) {
        return None;
    }
    let now = kobo_js::clock::now();
    let all = &mut part(vm).early;
    let is_usable = |e: &Early| e.id.is_some() && now.saturating_duration_since(e.began) < LASTS;
    let head = |e: &Early| match e.got.first() {
        Some(Arrival::Head(h)) => Some(Varies::of_headers(&h.headers)),
        _ => None,
    };
    let is_it = |e: &Early| is_same_page(&e.url, url);
    let says_so = |e: &Early| head(e).is_some_and(|v| v.are_same(&e.url, url));
    let may_say_so = |e: &Early| {
        let hint = e.hint.as_ref().filter(|_| e.got.is_empty());
        hint.is_some_and(|v| v.are_same(&e.url, url))
    };
    let find = |fits: &dyn Fn(&Early) -> bool| all.iter().position(|e| is_usable(e) && fits(e));
    let at = find(&is_it)
        .or_else(|| find(&says_so))
        .or_else(|| find(&may_say_so))?;
    let e = all.get_mut(at)?;
    let id = e.id.take()?;
    e.bytes = 0;
    Some(Found {
        id,
        url: e.url.clone(),
        got: std::mem::take(&mut e.got),
        referrer: std::mem::take(&mut e.referrer),
        policy: e.said,
    })
}

#[cfg(test)]
mod tests;

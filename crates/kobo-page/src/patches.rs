//! `<template for="x" src="…">`: markup that is fetched for a place the page
//! keeps, and goes there while it is still coming.
//!
//! The parser only says which templates it has read. The page goes on meanwhile,
//! and the template stays where it is until its markup has come. Taking it out
//! before that means that nobody wants the markup any more. Unless the template
//! asks for more, nothing in the markup can run a script; and it never gets
//! more than the markup around the template had.

use crate::fetch::load::{self, Answer, Ask, Credentials, News};
use crate::fetch::{policy, sha};
use crate::page::{page, Part};
use crate::sanitizer::Rules;
use crate::streams::react;
use crate::url::Url;
use encoding_rs::{Decoder, Encoding, UTF_8};
use kobo_dom::{local_name, ns, Data, LocalName, NodeId, Text};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;

/// What the markup around a template may do.
#[derive(Clone)]
pub struct Around {
    pub rules: Option<Rules>,
    pub run: bool,
}

struct Patch {
    id: u32,
    template: NodeId,
    around: Around,
    load: u64,
    integrity: String,
    /// All that has come, while there is a digest to compare first.
    held: Vec<u8>,
    decoder: Decoder,
    /// What reads the markup, once the place is open.
    reader: Option<Obj>,
    /// What marks the place, which goes when all is there.
    marks: Vec<NodeId>,
}
#[derive(Default)]
struct Patches {
    list: Vec<Patch>,
    last: u32,
}
impl Part for Patches {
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
        for p in &self.list {
            p.reader.iter().for_each(|&o| m.object(o));
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        let all = self.list.iter();
        all.flat_map(|p| p.marks.iter().copied().chain([p.template]))
            .collect()
    }
    fn weigh(&self) -> usize {
        self.list.iter().map(|p| 300 + p.held.capacity()).sum()
    }
}
fn at(vm: &mut Vm, id: u32) -> Option<&mut Patch> {
    let all = &mut page(vm).part::<Patches>().list;
    all.iter_mut().find(|p| p.id == id)
}

/// Fetches what the templates ask for that a parser has just read.
pub fn begin(vm: &mut Vm, around: &Around) {
    for n in std::mem::take(&mut page(vm).dom.fetched) {
        let p = page(vm);
        let node = p.dom.node(n);
        let has_window = p.dom.document(node.doc).is_some_and(|d| d.has_window);
        if node.connected && has_window {
            let r = p.realm_of_node(n);
            vm.in_realm(r, |vm| begin_one(vm, n, around));
        }
    }
}
fn begin_one(vm: &mut Vm, n: NodeId, around: &Around) {
    let dom = &page(vm).dom;
    // Without a place for it nobody would see the markup.
    if dom.place_for(n).and_then(|p| context_of(vm, p)).is_none() {
        return;
    }
    let dom = &page(vm).dom;
    let text = |name: &LocalName| dom.attr(n, name).cloned();
    let src = text(&local_name!("src")).unwrap_or_default();
    let sanitize = text(&LocalName::from("sanitize"));
    let integrity = text(&local_name!("integrity"));
    let across = text(&local_name!("crossorigin"));
    let doc = dom.node(n).doc;
    if src.is_empty() {
        return;
    }
    let base = crate::document::base_url(vm, doc);
    let src = src.trimmed().to_str();
    let url = crate::url::resolve(&base, &src).and_then(|u| Url::parse(&u, None));
    let Some(url) = url else { return };
    // The markup may hold scripts, so it is brought by the rules for them.
    if !crate::csp::may_bring(vm, n, (&url.href(), None), true) {
        return;
    }
    let around = match sanitize.is_some_and(|t| t.eq_ignore_case("unsafe")) {
        true => around.clone(),
        false => Around {
            rules: Some(Rules::safe_within(around.rules.as_ref())),
            run: false,
        },
    };
    let mut ask = Ask::get(url);
    if crate::reflect::CROSS_ORIGIN.say(across.as_ref()) == Some("use-credentials") {
        ask.credentials = Credentials::Include;
    }
    ask.policy = policy::of_element(page(vm), n);
    ask.initiator = "other";
    let realm = vm.realm();
    let all = page(vm).part::<Patches>();
    all.last = all.last.wrapping_add(1);
    let id = all.last;
    // It is told by number, so that nothing has to be kept for a window that
    // has gone.
    let owner = Value::num((u64::from(realm) << 32 | u64::from(id)) as f64);
    let load = load::start(vm, ask, tell, owner);
    let integrity = integrity.unwrap_or_default().to_str();
    page(vm).part::<Patches>().list.push(Patch {
        id,
        template: n,
        around,
        load,
        integrity,
        held: Vec::new(),
        decoder: UTF_8.new_decoder_with_bom_removal(),
        reader: None,
        marks: Vec::new(),
    });
}
/// What markup at a place is read as if it stood in. Drawings and formulas are
/// not patched in this way.
fn context_of(vm: &mut Vm, parent: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let context = match &p.dom.node(parent).data {
        Data::Fragment(Some(_)) => Some(parent),
        Data::Fragment(None) => p.dom.template_of(parent),
        Data::Element(e) if e.name.ns == ns!(html) => Some(parent),
        _ => None,
    };
    context.filter(|&n| !crate::script::is_script(p, n))
}
/// Forgets a patch. What has come of it stays where it is.
fn forget(vm: &mut Vm, id: u32) -> Res<()> {
    let all = &mut page(vm).part::<Patches>().list;
    let Some(i) = all.iter().position(|p| p.id == id) else {
        return Ok(());
    };
    let p = all.remove(i);
    load::cancel(vm, p.load);
    match p.reader {
        Some(o) => crate::streaming::stop(vm, o),
        None => Ok(()),
    }
}

fn tell(vm: &mut Vm, owner: Value, news: News) -> Res<()> {
    let number = vm.to_number(owner)? as u64;
    let (realm, id) = ((number >> 32) as RealmId, number as u32);
    if !crate::frame::is_live(page(vm), realm) {
        return Ok(());
    }
    vm.in_realm(realm, |vm| hear(vm, id, news))
}
fn hear(vm: &mut Vm, id: u32, news: News) -> Res<()> {
    let Some(p) = at(vm, id) else { return Ok(()) };
    let template = p.template;
    if !page(vm).dom.node(template).connected {
        return forget(vm, id);
    }
    match news {
        News::Sent(_) => Ok(()),
        News::Failed(_) | News::Stopped => forget(vm, id),
        News::Head(answer, _) => match encoding_of(vm, template, &answer) {
            None => forget(vm, id),
            Some(encoding) => {
                let Some(p) = at(vm, id) else { return Ok(()) };
                p.decoder = encoding.new_decoder_with_bom_removal();
                match p.integrity.is_empty() {
                    true => open(vm, id),
                    false => Ok(()),
                }
            }
        },
        News::Data(d) => {
            let Some(p) = at(vm, id) else { return Ok(()) };
            if !p.integrity.is_empty() {
                p.held.extend_from_slice(d);
                return Ok(());
            }
            feed(vm, id, d, false)
        }
        News::Done => {
            let Some(p) = at(vm, id) else { return Ok(()) };
            let held = std::mem::take(&mut p.held);
            if !p.integrity.is_empty() {
                if !sha::matches(&held, &p.integrity) {
                    return forget(vm, id);
                }
                open(vm, id)?;
            }
            feed(vm, id, &held, true)?;
            let Some(reader) = at(vm, id).and_then(|p| p.reader) else {
                return Ok(());
            };
            vm.root(reader.into());
            let p = crate::streaming::close(vm, reader.into(), Value::UNDEFINED)?;
            react(vm, p, Some(done), Some(lost), Value::num(f64::from(id)));
            Ok(())
        }
    }
}
/// The encoding of an answer that may be used, which has to say that it is a
/// piece of a page.
fn encoding_of(vm: &mut Vm, template: NodeId, a: &Answer) -> Option<&'static Encoding> {
    if !(200..300).contains(&a.status) {
        return None;
    }
    if let [first, .., last] = &a.urls[..] {
        let (first, last): (&str, &str) = (first, last);
        if !crate::csp::may_bring(vm, template, (last, Some(first)), true) {
            return None;
        }
    }
    let kind = a.header("content-type");
    let kind = crate::fetch::mime::of_header(kind.as_deref())?;
    if kind.essence() != "text/fragment" {
        return None;
    }
    let named = kind.param("charset").map(str::as_bytes);
    Some(named.and_then(Encoding::for_label).unwrap_or(UTF_8))
}
/// Empties the place, and has a parser fill it with what comes.
fn open(vm: &mut Vm, id: u32) -> Res<()> {
    let Some(template) = at(vm, id).map(|p| p.template) else {
        return Ok(());
    };
    let parent = page(vm).dom.place_for(template);
    let context = parent.and_then(|p| context_of(vm, p));
    let place = context.and_then(|_| page(vm).dom.open_place_for(template));
    let (Some(context), Some((place, marks))) = (context, place) else {
        return forget(vm, id);
    };
    let Some(p) = at(vm, id) else { return Ok(()) };
    p.marks = marks;
    let around = p.around.clone();
    let reader = crate::streaming::begin(vm, context, place, (true, around));
    vm.root(reader.into());
    if let Some(p) = at(vm, id) {
        p.reader = Some(reader);
    }
    crate::changes::settle(vm)
}
fn feed(vm: &mut Vm, id: u32, bytes: &[u8], last: bool) -> Res<()> {
    let Some(p) = at(vm, id) else { return Ok(()) };
    let Some(reader) = p.reader else {
        return Ok(());
    };
    let mut text = String::new();
    let most = p.decoder.max_utf8_buffer_length(bytes.len());
    text.reserve(most.unwrap_or(bytes.len() * 3 + 16));
    let _ = p.decoder.decode_to_string(bytes, &mut text, last);
    vm.root(reader.into());
    if text.is_empty() || crate::streaming::feed(vm, reader.into(), text)? {
        return Ok(());
    }
    forget(vm, id)
}
/// All of it is there, so what kept the place for it goes.
fn done(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = vm.captured(c, 0);
    let id = vm.to_number(id)? as u32;
    let all = &mut page(vm).part::<Patches>().list;
    let Some(i) = all.iter().position(|p| p.id == id) else {
        return Ok(Value::UNDEFINED);
    };
    let p = all.remove(i);
    let dom = &mut page(vm).dom;
    for n in p.marks.into_iter().chain([p.template]) {
        if dom.parent(n).is_some() {
            dom.remove(n);
        }
    }
    crate::changes::settle(vm)?;
    Ok(Value::UNDEFINED)
}
fn lost(vm: &mut Vm, c: &Call) -> Res<Value> {
    let id = vm.captured(c, 0);
    let id = vm.to_number(id)? as u32;
    forget(vm, id)?;
    Ok(Value::UNDEFINED)
}

#[cfg(test)]
mod tests {
    use crate::{LivePage, Options};
    use std::time::Duration;

    fn read(html: &str) -> LivePage {
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", Options::default(), net);
        p.read(html);
        p.end();
        for _ in 0..50 {
            p.step(Duration::ZERO);
        }
        p
    }

    #[test]
    fn fetched_markup_fills_the_place_kept_for_it_and_brings_no_scripts() {
        let mut p = read(
            "<div id=a><?start name=\"x\">old<?end></div>
             <template for=x src=\"data:text/fragment,<b onclick=1>new</b><script></script>\">
             </template>",
        );
        let html = p.eval("document.getElementById('a').innerHTML");
        assert_eq!(html.as_deref(), Ok("<b>new</b>"));
        let left = p.eval("document.querySelectorAll('template').length");
        assert_eq!(left.as_deref(), Ok("0"));
    }

    #[test]
    fn what_does_not_say_that_it_is_a_piece_of_a_page_changes_nothing() {
        let mut p = read(
            "<div id=a><?start name=\"x\">old<?end></div>
             <template for=x src=\"data:text/html,new\"></template>",
        );
        let text = p.eval("document.getElementById('a').textContent");
        assert_eq!(text.as_deref(), Ok("old"));
    }
}

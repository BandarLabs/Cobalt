//! What a page says of the pages that its reader may go to next: the rules in
//! a `<script type=speculationrules>`, or in a file that a header names.
//!
//! A rule either lists addresses or says which links of the page it is for. One
//! that has something in it that is not known here counts for nothing, as it
//! could be a condition. The others in the same text still count.

use super::varies::Varies;
use crate::page::page;
use crate::url::Url;
use crate::url_pattern::{self, Shape, Written};
use kobo_dom::select::{Matcher, SelectorList};
use kobo_dom::NodeId;
use kobo_js::{Obj, Res, Value, Vm};
use std::rc::Rc;

/// What the reader has to do before a page is fetched, the most first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Eagerness {
    /// Press on a link to it.
    Conservative,
    /// Rest the mouse on one.
    Moderate,
    /// Nothing.
    Immediate,
}
pub enum Source {
    /// Addresses in full.
    List(Vec<Url>),
    Links(Test),
}
/// What a link has to be like.
pub enum Test {
    All(Vec<Test>),
    Any(Vec<Test>),
    Not(Box<Test>),
    Href(Vec<Href>),
    Selector(Vec<Rc<SelectorList>>),
}
/// A pattern for addresses. One that goes by the page's own base address is made
/// anew when that changes.
pub struct Href {
    written: Written,
    /// `None` for that of the page.
    base: Option<String>,
    made: Option<(String, Option<Shape>)>,
}
pub struct Rule {
    pub source: Source,
    pub eagerness: Eagerness,
    /// What the sites are told of this one. It counts for more than what a link
    /// says.
    pub policy: Option<&'static str>,
    /// Names by which servers can tell the rules of a page from each other.
    /// `None` stands for a rule without any.
    pub tags: Vec<Option<String>>,
    /// Other sites must not learn where the reader is.
    pub is_veiled: bool,
    /// What the page expects a server to say of which parts of the address
    /// matter.
    pub hint: Option<Varies>,
}

const KEYS: [&str; 10] = [
    "source",
    "urls",
    "where",
    "requires",
    "target_hint",
    "referrer_policy",
    "relative_to",
    "eagerness",
    "expects_no_vary_search",
    "tag",
];
/// So many rules of one text count, and so many addresses of one rule.
const MOST: usize = 1000;
/// Conditions in conditions go no deeper than that.
const DEEPEST: usize = 32;

/// Reads the text of a rule set. `base` is the page's base address, and `own`
/// that of the file which the text stands in, if it is one. What makes no sense
/// at all is thrown.
pub fn parse(vm: &mut Vm, text: &str, base: &str, own: Option<&str>) -> Res<Vec<Rule>> {
    let mark = vm.mark();
    let done = read(vm, text, base, own);
    if done.is_ok() {
        vm.release(mark);
    }
    done
}
fn read(vm: &mut Vm, text: &str, base: &str, own: Option<&str>) -> Res<Vec<Rule>> {
    let v = vm.parse_json(text)?;
    vm.root(v);
    let Some(top) = object(vm, v)? else {
        return Err(vm.type_error("Speculation rules have to be an object"));
    };
    let mut tag = None;
    if let Some(v) = member(vm, top, "tag")? {
        tag = tag_of(vm, v)?;
        if tag.is_none() {
            return Err(vm.type_error("The \"tag\" of speculation rules has to be a plain text"));
        }
    }
    let mut out = Vec::new();
    // To show a page before anybody goes to it takes as much as the page that
    // is shown. It is fetched early, which is the greater part of the wait.
    for kind in ["prefetch", "prerender"] {
        let Some(all) = member(vm, top, kind)? else {
            continue;
        };
        if !vm.is_array(all)? {
            let what = format!("\"{kind}\" in speculation rules has to be a list");
            page(vm).console.push(what);
            continue;
        }
        for v in vm.collect(all)?.into_iter().take(MOST) {
            match rule(vm, v, base, own)? {
                Some(mut rule) => {
                    rule.tags.extend(tag.clone().map(Some));
                    if rule.tags.is_empty() {
                        rule.tags.push(None);
                    }
                    out.push(rule);
                }
                None => {
                    let what = format!("A \"{kind}\" rule was left out as it makes no sense");
                    page(vm).console.push(what);
                }
            }
        }
    }
    Ok(out)
}
fn object(vm: &mut Vm, v: Value) -> Res<Option<Obj>> {
    Ok(match v.as_object() {
        Some(o) if !vm.is_array(v)? => Some(o),
        _ => None,
    })
}
/// A member that is the object's own, as nothing else is written in the text.
fn member(vm: &mut Vm, o: Obj, name: &str) -> Res<Option<Value>> {
    for key in vm.own_enumerable_keys(o)? {
        let v = vm.atom_str(key);
        if vm.to_text(v)? == name {
            return vm.get(o, key).map(Some);
        }
    }
    Ok(None)
}
fn names(vm: &mut Vm, o: Obj) -> Res<Vec<String>> {
    let mut all = Vec::new();
    for key in vm.own_enumerable_keys(o)? {
        let v = vm.atom_str(key);
        all.push(vm.to_text(v)?);
    }
    Ok(all)
}
fn text(vm: &mut Vm, v: Value) -> Res<Option<String>> {
    match v.is_string() {
        true => vm.to_text(v).map(Some),
        false => Ok(None),
    }
}
/// Several texts, all of which have to be some.
fn texts(vm: &mut Vm, v: Value) -> Res<Option<Vec<String>>> {
    if !vm.is_array(v)? {
        return Ok(None);
    }
    let mut out = Vec::new();
    for v in vm.collect(v)?.into_iter().take(MOST) {
        match text(vm, v)? {
            Some(t) => out.push(t),
            None => return Ok(None),
        }
    }
    Ok(Some(out))
}
/// It goes into a header, where only plain letters can stand.
fn tag_of(vm: &mut Vm, v: Value) -> Res<Option<String>> {
    let is_plain = |t: &String| t.bytes().all(|b| (0x20..=0x7e).contains(&b));
    Ok(text(vm, v)?.filter(is_plain))
}
/// Whether a window could have this name, or it is one of the words that stand
/// for windows.
fn is_target(t: &str) -> bool {
    if t.starts_with('_') {
        let words = ["_blank", "_self", "_parent", "_top"];
        return words.iter().any(|w| t.eq_ignore_ascii_case(w));
    }
    let is_cut = t.contains(['\t', '\n', '\r']) && t.contains('<');
    !t.is_empty() && !is_cut
}
/// `None` when it is none that is understood here.
fn rule(vm: &mut Vm, v: Value, base: &str, own: Option<&str>) -> Res<Option<Rule>> {
    let Some(o) = object(vm, v)? else {
        return Ok(None);
    };
    if !names(vm, o)?.iter().all(|n| KEYS.contains(&&**n)) {
        return Ok(None);
    }
    let (urls, tests) = (member(vm, o, "urls")?, member(vm, o, "where")?);
    let is_list = match member(vm, o, "source")? {
        Some(v) => match text(vm, v)?.as_deref() {
            Some("list") => true,
            Some("document") => false,
            _ => return Ok(None),
        },
        None => match (urls, tests) {
            (Some(_), None) => true,
            (None, Some(_)) => false,
            _ => return Ok(None),
        },
    };
    let relative = member(vm, o, "relative_to")?;
    let source = if is_list {
        let (Some(urls), None) = (urls, tests) else {
            return Ok(None);
        };
        let mut from = own.unwrap_or(base);
        if let Some(v) = relative {
            match text(vm, v)?.as_deref() {
                Some("ruleset") => {}
                Some("document") => from = base,
                _ => return Ok(None),
            }
        }
        let Some(urls) = texts(vm, urls)? else {
            return Ok(None);
        };
        let from = Url::parse(from, None);
        let full = urls.iter().filter_map(|u| Url::parse(u, from.as_ref()));
        Source::List(full.filter(is_page).collect())
    } else {
        if urls.is_some() || relative.is_some() {
            return Ok(None);
        }
        let test = match tests {
            Some(v) => test(vm, v, base, own, 0)?,
            None => Some(Test::All(Vec::new())),
        };
        let Some(test) = test else { return Ok(None) };
        Source::Links(test)
    };
    let mut is_veiled = false;
    if let Some(v) = member(vm, o, "requires")? {
        let Some(all) = texts(vm, v)? else {
            return Ok(None);
        };
        if all
            .iter()
            .any(|x| x != "anonymous-client-ip-when-cross-origin")
        {
            return Ok(None);
        }
        is_veiled = !all.is_empty();
    }
    if let Some(v) = member(vm, o, "target_hint")? {
        if !text(vm, v)?.is_some_and(|t| is_target(&t)) {
            return Ok(None);
        }
    }
    let mut policy = None;
    if let Some(v) = member(vm, o, "referrer_policy")? {
        policy = text(vm, v)?.and_then(|t| crate::fetch::policy::known(&t));
        if policy.is_none() {
            return Ok(None);
        }
    }
    let mut eagerness = match is_list {
        true => Eagerness::Immediate,
        false => Eagerness::Conservative,
    };
    if let Some(v) = member(vm, o, "eagerness")? {
        eagerness = match text(vm, v)?.as_deref() {
            Some("immediate" | "eager") => Eagerness::Immediate,
            Some("moderate") => Eagerness::Moderate,
            Some("conservative") => Eagerness::Conservative,
            _ => return Ok(None),
        };
    }
    let mut hint = None;
    if let Some(v) = member(vm, o, "expects_no_vary_search")? {
        let Some(t) = text(vm, v)? else {
            return Ok(None);
        };
        hint = Some(Varies::read(&t));
    }
    let mut tags = Vec::new();
    if let Some(v) = member(vm, o, "tag")? {
        let Some(tag) = tag_of(vm, v)? else {
            return Ok(None);
        };
        tags.push(Some(tag));
    }
    Ok(Some(Rule {
        source,
        eagerness,
        policy,
        tags,
        is_veiled,
        hint,
    }))
}
/// Whether there can be a page at an address that somebody sends.
pub fn is_page(u: &Url) -> bool {
    matches!(&*u.scheme, "http" | "https")
}
fn test(vm: &mut Vm, v: Value, base: &str, own: Option<&str>, depth: usize) -> Res<Option<Test>> {
    let Some(o) = object(vm, v)?.filter(|_| depth < DEEPEST) else {
        return Ok(None);
    };
    let kinds = ["and", "or", "not", "href_matches", "selector_matches"];
    let mut kind = None;
    let mut is_relative = false;
    for name in names(vm, o)? {
        match kinds.iter().find(|k| **k == name) {
            Some(k) if kind.is_none() => kind = Some(*k),
            None if name == "relative_to" => is_relative = true,
            // Two conditions side by side could mean either of two things.
            _ => return Ok(None),
        }
    }
    let Some(kind) = kind.filter(|k| !is_relative || *k == "href_matches") else {
        return Ok(None);
    };
    let Some(v) = member(vm, o, kind)? else {
        return Ok(None);
    };
    Ok(match kind {
        "not" => test(vm, v, base, own, depth + 1)?.map(|t| Test::Not(Box::new(t))),
        "and" | "or" => {
            if !vm.is_array(v)? {
                return Ok(None);
            }
            let mut all = Vec::new();
            for v in vm.collect(v)?.into_iter().take(MOST) {
                match test(vm, v, base, own, depth + 1)? {
                    Some(t) => all.push(t),
                    None => return Ok(None),
                }
            }
            Some(match kind {
                "and" => Test::All(all),
                _ => Test::Any(all),
            })
        }
        "href_matches" => {
            let mut from = own;
            if let Some(v) = member(vm, o, "relative_to")? {
                match text(vm, v)?.as_deref() {
                    Some("ruleset") => {}
                    Some("document") => from = None,
                    _ => return Ok(None),
                }
            }
            hrefs(vm, v, base, from)?.map(Test::Href)
        }
        _ => {
            let mut all = Vec::new();
            for v in one_or_more(vm, v)? {
                let Some(t) = text(vm, v)? else {
                    return Ok(None);
                };
                match crate::select::selectors(vm, &t.as_str().into()) {
                    Ok(list) => all.push(list),
                    Err(t) if t.is_stopped() => return Err(t),
                    Err(_) => return Ok(None),
                }
            }
            Some(Test::Selector(all))
        }
    })
}
fn one_or_more(vm: &mut Vm, v: Value) -> Res<Vec<Value>> {
    if !vm.is_array(v)? {
        return Ok(vec![v]);
    }
    let mut all = vm.collect(v)?;
    all.truncate(MOST);
    Ok(all)
}
fn hrefs(vm: &mut Vm, v: Value, base: &str, from: Option<&str>) -> Res<Option<Vec<Href>>> {
    let mut all = Vec::new();
    for v in one_or_more(vm, v)? {
        if !v.is_string() && object(vm, v)?.is_none() {
            return Ok(None);
        }
        let written = url_pattern::written(vm, v)?;
        let at = from.unwrap_or(base);
        let shape = url_pattern::shape(vm, &written, at)?;
        if shape.is_none() {
            return Ok(None);
        }
        all.push(Href {
            written,
            base: from.map(String::from),
            made: Some((at.into(), shape)),
        });
    }
    Ok(Some(all))
}
impl Test {
    /// Whether a link that leads to `url` is like that. `base` is the page's
    /// base address.
    pub fn is_met(&mut self, vm: &mut Vm, link: NodeId, url: &Url, base: &str) -> Res<bool> {
        match self {
            Test::All(all) => {
                for t in all {
                    if !t.is_met(vm, link, url, base)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Test::Any(all) => {
                for t in all {
                    if t.is_met(vm, link, url, base)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Test::Not(t) => t.is_met(vm, link, url, base).map(|yes| !yes),
            Test::Href(all) => {
                for h in all {
                    if h.has(vm, url, base)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Test::Selector(all) => {
                let p = &*page(vm);
                let m = Matcher::query(&p.dom, p, p.dom.root(link));
                Ok(all.iter().any(|list| m.matches(list, link)))
            }
        }
    }
}
impl Href {
    fn has(&mut self, vm: &mut Vm, url: &Url, base: &str) -> Res<bool> {
        let base = self.base.as_deref().unwrap_or(base);
        if self.made.as_ref().is_none_or(|m| m.0 != base) {
            let shape = url_pattern::shape(vm, &self.written, base)?;
            self.made = Some((base.into(), shape));
        }
        match &self.made {
            Some((_, Some(shape))) => url_pattern::has(vm, shape, url),
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    const BASE: &str = "https://a.example/dir/page.html";

    fn read(text: &str, own: Option<&str>) -> Result<Vec<Rule>, String> {
        let net = Box::new(Offline::new());
        let mut p = LivePage::new(BASE, Options::default(), net);
        match parse(&mut p.vm, text, BASE, own) {
            Ok(all) => Ok(all),
            Err(t) => Err(p.vm.describe(t.value())),
        }
    }
    fn urls(rule: &Rule) -> Vec<String> {
        match &rule.source {
            Source::List(all) => all.iter().map(Url::href).collect(),
            Source::Links(_) => Vec::new(),
        }
    }

    #[test]
    fn a_rule_can_leave_out_what_kind_it_is() {
        let text = r#"{"prefetch": [
            {"urls": ["next.html", "mailto:x@a.example"]},
            {"where": {"href_matches": "/a/*"}},
            {"urls": ["b"], "where": {"and": []}},
            {}
        ]}"#;
        let all = read(text, None).expect("rules");
        assert_eq!(all.len(), 2);
        assert_eq!(urls(&all[0]), ["https://a.example/dir/next.html"]);
        assert_eq!(all[0].eagerness, Eagerness::Immediate);
        assert_eq!(all[1].eagerness, Eagerness::Conservative);
        assert_eq!(all[1].tags, [None]);
    }
    #[test]
    fn a_rule_with_something_unknown_in_it_counts_for_nothing() {
        for wrong in [
            r#"{"urls": ["a"], "colour": "red"}"#,
            r#"{"urls": ["a", 1]}"#,
            r#"{"urls": ["a"], "eagerness": "very"}"#,
            r#"{"urls": ["a"], "referrer_policy": "nobody"}"#,
            r#"{"urls": ["a"], "requires": ["a-pony"]}"#,
            r#"{"urls": ["a"], "tag": "\n"}"#,
            r#"{"urls": ["a"], "target_hint": "_other"}"#,
            r#"{"where": {"href_matches": "/a", "selector_matches": "b"}}"#,
            r#"{"where": {"not": {"selector_matches": "b["}}}"#,
            r#"{"where": {"selector_matches": "b", "relative_to": "document"}}"#,
        ] {
            let text = format!(r#"{{"prefetch": [{wrong}, {{"urls": ["b"]}}]}}"#);
            let all = read(&text, None).expect("rules");
            assert_eq!(all.len(), 1, "{wrong}");
        }
    }
    #[test]
    fn addresses_in_a_file_go_by_the_file_unless_it_says_otherwise() {
        let text = r#"{"prefetch": [
            {"urls": ["x"]}, {"urls": ["x"], "relative_to": "document"}
        ]}"#;
        let own = Some("https://b.example/rules.json");
        let all = read(text, own).expect("rules");
        assert_eq!(urls(&all[0]), ["https://b.example/x"]);
        assert_eq!(urls(&all[1]), ["https://a.example/dir/x"]);
    }
    #[test]
    fn a_text_that_is_no_object_is_an_error() {
        for wrong in ["[]", "1", "{", r#"{"tag": 1}"#] {
            assert!(read(wrong, None).is_err(), "{wrong}");
        }
    }
}

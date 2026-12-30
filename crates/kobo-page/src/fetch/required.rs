//! `Integrity-Policy`: a page that brings no script or sheet unless it has said
//! which file it means.
//!
//! A site writes this so that a digest that somebody forgot is found, instead
//! of the file being trusted. The header that only tells is there to try that
//! out first.

use super::sha;
use crate::page::{page, Page, Part};
use crate::reporting::{self, Report, Says};
use crate::structured::{self, Member};
use crate::url::Url;
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
struct Rule {
    scripts: bool,
    sheets: bool,
    /// The names of the addresses that are told.
    to: Vec<String>,
}
#[derive(Default)]
struct Rules {
    holds: Rule,
    tells: Rule,
}
#[derive(Default)]
struct Required {
    of: HashMap<NodeId, Rc<Rules>>,
    /// The headers of the page itself have been read.
    read: bool,
}
impl Part for Required {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.of.retain(|&n, _| !gone(n));
    }
}
impl Rule {
    fn read(headers: &[(String, String)], name: &str) -> Rule {
        let all = structured::joined(headers, name).and_then(|t| structured::dictionary(&t));
        let all = all.unwrap_or_default();
        // Only a list in brackets counts, and in it only words.
        let words = |name: &str| -> Option<Vec<String>> {
            let (_, member) = all.iter().find(|m| m.0 == name)?;
            let Member::Many(items, _) = member else {
                return Some(Vec::new());
            };
            let words = items.iter().filter_map(|i| i.bare.word());
            Some(words.map(str::to_string).collect())
        };
        let has = |all: &[String], word: &str| all.iter().any(|w| w == word);
        if words("sources").is_some_and(|all| !has(&all, "inline")) {
            return Rule::default();
        }
        let kinds = words("blocked-destinations").unwrap_or_default();
        Rule {
            scripts: has(&kinds, "script"),
            sheets: has(&kinds, "style"),
            to: words("endpoints").unwrap_or_default(),
        }
    }
    fn is_for(&self, dest: &str) -> bool {
        match dest {
            "script" => self.scripts,
            _ => self.sheets,
        }
    }
}
fn of_answer(headers: &[(String, String)]) -> Option<Rc<Rules>> {
    let begins = |h: &(String, String)| {
        let start = h.0.get(.."integrity-policy".len());
        start.is_some_and(|s| s.eq_ignore_ascii_case("integrity-policy"))
    };
    headers.iter().any(begins).then(|| {
        Rc::new(Rules {
            holds: Rule::read(headers, "integrity-policy"),
            tells: Rule::read(headers, "integrity-policy-report-only"),
        })
    })
}
fn required(p: &mut Page) -> &mut Required {
    if !p.part::<Required>().read {
        let own = of_answer(&p.options.headers);
        let doc = p.main_doc();
        let part = p.part::<Required>();
        part.read = true;
        if let Some(own) = own {
            part.of.insert(doc, own);
        }
    }
    p.part::<Required>()
}
/// What came with the document of a frame or worker.
pub fn given(p: &mut Page, doc: NodeId, headers: &[(String, String)]) {
    if let Some(own) = of_answer(headers) {
        required(p).of.insert(doc, own);
    }
}
/// A document that was made here goes by what holds for its maker.
pub fn inherit(p: &mut Page, doc: NodeId, from: NodeId) {
    let all = required(p);
    if let Some(own) = all.of.get(&from).cloned() {
        all.of.insert(doc, own);
    }
}
/// Takes back what a document has from another one.
pub fn forget(p: &mut Page, doc: NodeId) {
    required(p).of.remove(&doc);
}
/// Whether anything is asked of what a document brings.
pub fn asks_of(p: &mut Page, doc: NodeId) -> bool {
    required(p).of.contains_key(&doc)
}
/// Whether a document may bring a script (`dest` is `script`) or a sheet
/// (`style`) with this `integrity`. A digest can only be looked at when the site
/// that has the file lends it, which `is_lent` says that it is asked for.
pub fn may_bring(
    vm: &mut Vm,
    doc: NodeId,
    dest: &'static str,
    url: &str,
    (integrity, is_lent): (&str, bool),
) -> bool {
    let Some(rules) = required(page(vm)).of.get(&doc).cloned() else {
        return true;
    };
    let is_here =
        Url::parse(url, None).is_none_or(|u| matches!(&*u.scheme, "about" | "blob" | "data"));
    if is_here || is_lent && sha::names_any(integrity) {
        return true;
    }
    for (rule, tells_only) in [(&rules.holds, false), (&rules.tells, true)] {
        if rule.is_for(dest) {
            tell(vm, doc, dest, url, &rule.to, tells_only);
        }
    }
    let good = !rules.holds.is_for(dest);
    if !good {
        let line = format!("The page takes no {dest} without a digest, and {url} has none.");
        page(vm).console.push(line);
    }
    good
}
fn tell(vm: &mut Vm, doc: NodeId, dest: &str, url: &str, to: &[String], tells_only: bool) {
    let own = reporting::address(page(vm), doc);
    let body = vec![
        ("documentURL", Says::Text(own.clone())),
        ("blockedURL", Says::Text(reporting::bare(url))),
        ("destination", Says::Text(dest.into())),
        ("reportOnly", Says::Truth(tells_only)),
    ];
    let report = Report::new("integrity-violation", own, body);
    if to.is_empty() {
        reporting::file(vm, doc, None, report);
        return;
    }
    // Whoever listens on the page hears of it once, however many are written to.
    for (i, to) in to.iter().take(8).enumerate() {
        match i {
            0 => reporting::file(vm, doc, Some(to), report.clone()),
            _ => reporting::file_away(vm, doc, to, report.clone()),
        }
    }
}

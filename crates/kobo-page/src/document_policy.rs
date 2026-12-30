//! `Document-Policy`: how a site wants one of its documents to behave, whoever
//! shows it.
//!
//! Of all that can be said there, this engine goes by the one thing that a page
//! can be kept from without looking any different: a script that stands still
//! until a server answers. The rest is read past, so that nothing here says that
//! it is kept to.

use crate::page::{page, Page, Part};
use crate::reporting::{self, Report, Says};
use crate::structured::{self, Bare};
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::any::Any;
use std::collections::HashMap;

const WAITS: &str = "sync-xhr";

/// What a header says of scripts that wait.
#[derive(Clone, Debug, Default, PartialEq)]
struct Word {
    refuses: bool,
    /// The name of the address that is told of it.
    to: Option<String>,
}
impl Word {
    fn read(headers: &[(String, String)], name: &str) -> Word {
        let all = structured::joined(headers, name);
        let all = all.and_then(|all| structured::dictionary(&all));
        let mut out = Word::default();
        let mut general = None;
        for (name, member) in all.unwrap_or_default() {
            let to = structured::param(member.params(), "report-to");
            let to = to.and_then(|to| to.word().or(to.text()));
            let to = to.map(str::to_string);
            if name == "*" {
                general = to;
            } else if name == WAITS {
                let said = member.items().first().map(|i| &i.bare);
                out.refuses = said == Some(&Bare::Truth(false));
                out.to = to;
            }
        }
        out.to = out.to.or(general);
        out
    }
}
/// What one document has: what holds, and what only tells.
#[derive(Clone, Default)]
struct Held {
    holds: Word,
    tells: Word,
}
impl Held {
    fn of(headers: &[(String, String)]) -> Held {
        Held {
            holds: Word::read(headers, "document-policy"),
            tells: Word::read(headers, "document-policy-report-only"),
        }
    }
    fn says_any(&self) -> bool {
        self.holds.refuses || self.tells.refuses
    }
}
#[derive(Default)]
struct Policies {
    of: HashMap<NodeId, Held>,
    /// The headers of the page itself have been read.
    read: bool,
}
impl Part for Policies {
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
fn held(p: &mut Page, doc: NodeId) -> Option<Held> {
    let main = p.main_doc();
    if doc == main && !p.part::<Policies>().read {
        p.part::<Policies>().read = true;
        let own = Held::of(&p.options.headers);
        if own.says_any() {
            p.part::<Policies>().of.insert(main, own);
        }
    }
    p.part::<Policies>().of.get(&doc).cloned()
}
/// What came with the document of a frame.
pub fn given(p: &mut Page, doc: NodeId, headers: &[(String, String)]) {
    let own = Held::of(headers);
    if own.says_any() {
        p.part::<Policies>().of.insert(doc, own);
    }
}
/// A document that was made here behaves as the one that made it, or it would
/// be a way around.
pub fn inherit(p: &mut Page, doc: NodeId, from: NodeId) {
    if let Some(own) = held(p, from) {
        p.part::<Policies>().of.insert(doc, own);
    }
}
/// Takes back what a document has from another one.
pub fn forget(p: &mut Page, doc: NodeId) {
    p.part::<Policies>().of.remove(&doc);
}
/// Whether a script of a document may stand still for an answer. Its site is
/// told if it may not, or if it would not by the rules that only tell.
pub fn may_wait(vm: &mut Vm, doc: NodeId) -> bool {
    let Some(own) = held(page(vm), doc) else {
        return true;
    };
    let is_held = own.holds.refuses;
    let (how, to) = match is_held {
        true => ("enforce", own.holds.to),
        false => ("report", own.tells.to),
    };
    let mut body = vec![
        ("featureId", Says::Text(WAITS.into())),
        ("disposition", Says::Text(how.into())),
    ];
    body.extend(reporting::place(vm));
    let url = reporting::address(page(vm), doc);
    let to = to.unwrap_or_else(|| "default".into());
    let report = Report::new("document-policy-violation", url, body);
    reporting::file(vm, doc, Some(&to), report);
    !is_held
}

#[cfg(test)]
mod tests {
    use super::Word;
    use crate::frame_tests::shown_with;
    use crate::Options;

    fn word(text: &str) -> Word {
        Word::read(
            &[("Document-Policy".into(), text.into())],
            "document-policy",
        )
    }

    #[test]
    fn only_a_plain_no_keeps_scripts_from_waiting() {
        assert!(word("sync-xhr=?0").refuses);
        assert!(!word("sync-xhr").refuses);
        assert!(!word("sync-xhr=0").refuses);
        assert!(!word("sync-xhr=?0, =").refuses);
        let to = |text| word(text).to;
        assert_eq!(
            to("sync-xhr=?0;report-to=a, *;report-to=b").as_deref(),
            Some("a")
        );
        assert_eq!(to("*;report-to=b, sync-xhr=?0").as_deref(), Some("b"));
    }

    /// The names of what a waiting request ends with, and what is told of it.
    fn tried(header: &str) -> String {
        let options = Options {
            headers: vec![(header.into(), "sync-xhr=?0".into())],
            ..Options::default()
        };
        let body = "<script>told = [];
            new ReportingObserver(all => told.push(...all.map(r => r.type + ' ' + r.body.disposition)))
                .observe();
            x = new XMLHttpRequest; x.open('GET', '/a', false);
            try { x.send(); told.push('sent') } catch (e) { told.push(e.name) }</script>";
        let mut p = shown_with(options, body, "").0;
        p.eval("told.join()").unwrap_or_else(|e| format!("{e:?}"))
    }

    #[test]
    fn a_document_that_keeps_itself_from_waiting_is_told_when_it_tries() {
        assert_eq!(
            tried("Document-Policy"),
            "NetworkError,document-policy-violation enforce"
        );
        assert_eq!(
            tried("Document-Policy-Report-Only"),
            "sent,document-policy-violation report"
        );
    }
}

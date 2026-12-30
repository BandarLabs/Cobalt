//! Drawings that move by themselves, as they are once they have come to rest.
//!
//! A page on this screen shows how things end, and parts that fade in or grow
//! would never be there if they were shown as they begin.

use crate::page::page;
use kobo_dom::tree::Data;
use kobo_dom::{ns, Dom, NodeId};
use kobo_js::Vm;

/// The movements that say by a name which element they are about, and that name.
pub type Named = Vec<(String, NodeId)>;

/// Those in a drawing that do not stand in what they move.
pub fn named(dom: &Dom, root: NodeId) -> Named {
    let mut out = Vec::new();
    let mut at = dom.following(root, root);
    while let Some(n) = at {
        at = dom.following(n, root);
        if let Some(name) = target(dom, n) {
            out.push((name, n));
        }
    }
    out
}
fn target(dom: &Dom, n: NodeId) -> Option<String> {
    let e = dom.element(n)?;
    let tag = &*e.name.local;
    if !(tag.starts_with("animate") || tag == "set") {
        return None;
    }
    let a = e.attrs.iter().find(|a| &*a.name.local == "href")?;
    Some(a.value.to_str().trim().strip_prefix('#')?.to_string())
}
/// What the attributes of an element are in the end, those that are changed.
pub fn of(vm: &mut Vm, n: NodeId, named: &Named) -> Vec<(String, String)> {
    if let Some(all) = crate::svg::moves::led(vm, n) {
        return all;
    }
    let dom = &page(vm).dom;
    let mut out: Vec<(String, String)> = Vec::new();
    let mut all: Vec<NodeId> = Vec::new();
    if !named.is_empty() {
        let id = dom.element(n).and_then(|e| {
            let a = e.attrs.iter().find(|a| &*a.name.local == "id")?;
            Some(a.value.to_str().to_string())
        });
        all.extend(
            named
                .iter()
                .filter(|x| Some(&x.0) == id.as_ref())
                .map(|x| x.1),
        );
    }
    let own = dom.children(n);
    all.extend(own.filter(|c| named.is_empty() || target(dom, *c).is_none()));
    for c in all {
        let Data::Element(e) = &dom.node(c).data else {
            continue;
        };
        let tag = &*e.name.local;
        if e.name.ns != ns!(svg) || !matches!(tag, "animate" | "set" | "animateTransform") {
            continue;
        }
        let get = |name: &str| {
            let a = e.attrs.iter().find(|a| &*a.name.local == name);
            a.map(|a| a.value.to_str().trim().to_string())
                .filter(|v| !v.is_empty())
        };
        // One that waits for somebody to press something has not begun.
        const WAITS: [&str; 7] = [
            "click",
            "mouse",
            "indefinite",
            "focus",
            "key",
            "touch",
            "over",
        ];
        let begins = get("begin").unwrap_or_default();
        let mut starts = begins.split(';');
        if !begins.is_empty() && starts.all(|s| WAITS.iter().any(|w| s.contains(w))) {
            continue;
        }
        let Some(name) = get("attributeName") else {
            continue;
        };
        let name = name.rsplit(':').next().unwrap_or_default().to_string();
        let was = || {
            let own = dom.element(n)?.attrs.iter();
            let mut own = own.filter(|a| *a.name.local == *name);
            own.next().map(|a| a.value.to_str().trim().to_string())
        };
        let steps: Vec<String> = match get("values") {
            Some(v) => v.split(';').map(|v| v.trim().to_string()).collect(),
            None => [get("from"), get("to")].into_iter().flatten().collect(),
        };
        let steps: Vec<&String> = steps.iter().filter(|s| !s.is_empty()).collect();
        let last = match get("values").is_some() || get("to").is_some() {
            true => steps.last().map(|s| s.to_string()),
            false => None,
        };
        let on = |k: &str| get(k).is_some_and(|v| v == "indefinite");
        let forever =
            on("repeatCount") || on("repeatDur") || (tag == "set" && get("dur").is_none());
        let stays = get("fill").is_some_and(|f| f == "freeze") || (tag == "set" && forever);
        let value = match (stays, forever) {
            (true, _) => last,
            // It goes on and on, so any moment is as good as another in which
            // there is something to be seen.
            (false, true) if tag != "animateTransform" => {
                let now = was();
                match now.as_deref().is_none_or(|v| is_hidden(&name, v)) {
                    true => steps
                        .iter()
                        .rfind(|v| !is_hidden(&name, v))
                        .filter(|_| now.is_some())
                        .map(|v| v.to_string()),
                    false => None,
                }
            }
            _ => None,
        };
        let Some(mut value) = value else { continue };
        if tag == "animateTransform" {
            let kind = get("type").unwrap_or_else(|| "translate".into());
            value = format!("{kind}({value})");
            if get("additive").is_some_and(|a| a == "sum") {
                let before = out.iter().find(|o| o.0 == name).map(|o| o.1.clone());
                value = format!("{} {value}", before.or_else(was).unwrap_or_default());
            }
        }
        out.retain(|o| o.0 != name);
        out.push((name, value));
    }
    out
}
/// Whether nothing is to be seen of what has such a value.
fn is_hidden(name: &str, v: &str) -> bool {
    match name {
        "opacity" | "fill-opacity" | "stroke-opacity" | "width" | "height" | "r" | "rx" | "ry"
        | "stroke-width" => v
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
            .parse::<f32>()
            .is_ok_and(|v| v <= 0.05),
        "visibility" => v != "visible",
        "display" => v == "none",
        _ => false,
    }
}

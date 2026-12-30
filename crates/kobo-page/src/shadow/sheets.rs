//! The style sheets that a shadow tree is given by its markup.
//!
//! `shadowrootadoptedstylesheets` names CSS modules in the way `import` does.
//! One that is there already is put into `adoptedStyleSheets` at once. For one
//! that has to be fetched an empty sheet keeps the place, so that a script can
//! see and move it, and the real one takes that place wherever it is by then.

use crate::css::cssom;
use crate::modules::{self, Asker, For, Type};
use crate::page::{page, Part};
use kobo_dom::{NodeId, Text};
use kobo_js::{Marker, Res, Value, Vm};
use std::any::Any;

/// How many sheets one tree may name. A page can write as much as it likes.
const MOST: usize = 256;

/// The places that are kept for sheets on their way.
#[derive(Default)]
struct Places {
    last: u32,
    /// The number of the job, the tree and the sheet that is there until then.
    kept: Vec<(u32, NodeId, Value)>,
}
impl Part for Places {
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
        for x in &self.kept {
            m.value(x.2);
        }
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.kept.retain(|x| !gone(x.1));
    }
}

/// Gives the new shadow trees what their markup asked for.
pub fn give(vm: &mut Vm) -> Res<()> {
    let mut done = Ok(());
    for root in std::mem::take(&mut page(vm).dom.unstyled) {
        let p = page(vm);
        let Some(names) = p.dom.shadow(root).and_then(|s| s.sheets.clone()) else {
            continue;
        };
        // Only a document in a window has modules. Elsewhere the names stay
        // where they are, for a copy that goes into one.
        let doc = p.dom.node(root).doc;
        if !p.is_shown(doc) {
            continue;
        }
        let r = p.realm_of_doc(doc);
        done = done.and(vm.in_realm(r, |vm| dress(vm, root, doc, &names)));
    }
    done
}
fn dress(vm: &mut Vm, root: NodeId, doc: NodeId, names: &Text) -> Res<()> {
    let base = crate::document::base_url(vm, doc);
    let mut all: Vec<Value> = Vec::new();
    let mut to_fetch: Vec<(String, Value)> = Vec::new();
    let mut met: Vec<Text> = Vec::new();
    for name in names.words() {
        if met.len() == MOST {
            break;
        }
        // Two names of one sheet are two entries, the same name twice is one.
        if met.contains(&name) {
            continue;
        }
        let found = modules::resolve(vm, &base, &name.to_str());
        met.push(name);
        // One that leads nowhere has no place in the list.
        let url = match found {
            Ok(url) => url,
            Err(t) if t.is_stopped() => return Err(t),
            Err(_) => continue,
        };
        let sheet = match modules::sheet_at(vm, &url)? {
            Some(sheet) => sheet,
            None => {
                let empty = modules::new_sheet(vm, "", &base)?;
                to_fetch.push((url, empty));
                empty
            }
        };
        vm.root(sheet);
        all.push(sheet);
    }
    if all.is_empty() {
        return Ok(());
    }
    cssom::adopt(vm, root, all)?;
    for (url, empty) in to_fetch {
        let places = page(vm).part::<Places>();
        places.last += 1;
        let job = places.last;
        places.kept.push((job, root, empty));
        // The markup of the page asks for it, with no word on how.
        let by = Asker::default();
        modules::fetch(vm, (&url, Type::Css), "", &by, For::Sheet(job));
    }
    Ok(())
}
/// A sheet has come, or will not: then the empty one stays.
pub fn came(vm: &mut Vm, job: u32, sheet: Option<Value>) {
    let kept = &mut page(vm).part::<Places>().kept;
    let Some(at) = kept.iter().position(|x| x.0 == job) else {
        return;
    };
    let (_, root, empty) = kept.swap_remove(at);
    vm.root(empty);
    if let Some(sheet) = sheet {
        cssom::replace_adopted(vm, root, empty, sheet);
    }
}

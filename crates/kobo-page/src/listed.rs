//! What stands in a list to choose from that the program draws itself: its
//! options, the names of their groups and the lines between them, one below
//! the other. They have no boxes, so where they are is reckoned here, for the
//! one who draws them, for scripts that ask and for whoever presses on one.

use crate::choice;
use crate::css::{cascade, props};
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, Dom, NodeId};
use kobo_js::Vm;
use std::any::Any;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Option,
    Group,
    /// An `hr`.
    Rule,
}
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub node: NodeId,
    pub what: What,
    /// It is in a group and stands a little further in.
    pub within: bool,
    pub top: f32,
    pub size: f32,
}
/// How far further that is.
pub const INDENT: f32 = 15.0;

/// How high a line is in each list that was laid out, and which of its options
/// and groups the page does not show.
#[derive(Default)]
struct Lines(HashMap<NodeId, (f32, HashSet<NodeId>)>);
impl Part for Lines {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&n, _| !gone(n));
    }
}
pub fn measured(p: &mut Page, select: NodeId, line: f32, hidden: HashSet<NodeId>) {
    p.part::<Lines>().0.insert(select, (line, hidden));
}
/// The options and groups that the styles of the page take out of a list.
pub fn hidden(vm: &mut Vm, select: NodeId) -> HashSet<NodeId> {
    let dom = &page(vm).dom;
    let mut all = choice::options_of(dom, select);
    let group = local_name!("optgroup");
    let up = |&o: &NodeId| dom.parent(o).filter(|&u| dom.is_html(u, &group));
    let mut groups: Vec<NodeId> = all.iter().filter_map(up).collect();
    groups.dedup();
    let empty = |&g: &NodeId| dom.is_html(g, &group) && dom.child_elements(g).next().is_none();
    groups.extend(dom.child_elements(select).filter(empty));
    let display = props::id("display");
    let mut is_out = |n: NodeId| {
        cascade::names(vm, (n, 0)).has(display) && &*cascade::value(vm, (n, 0), display) == "none"
    };
    let mut out: HashSet<NodeId> = groups.into_iter().filter(|&g| is_out(g)).collect();
    all.retain(|&o| is_out(o));
    out.extend(all);
    if out.is_empty() {
        return out;
    }
    // With a group goes all that is in it.
    let dom = &page(vm).dom;
    let within = |&o: &NodeId| dom.parent(o).is_some_and(|u| out.contains(&u));
    let more: Vec<NodeId> = choice::options_of(dom, select)
        .into_iter()
        .filter(within)
        .collect();
    out.extend(more);
    out
}
/// How high a line is in a list that the program draws now.
fn line_of(p: &Page, select: NodeId) -> Option<f32> {
    let line = p.part_ref::<Lines>()?.0.get(&select)?.0;
    let is_drawn = choice::is_list(&p.dom, select) && !crate::picker::is_drawn_by_page(p, select);
    is_drawn.then_some(line)
}
pub fn is_list(p: &Page, select: NodeId) -> bool {
    line_of(p, select).is_some()
}
/// Whether there has been any such list yet.
pub fn is_any(p: &Page) -> bool {
    p.part_ref::<Lines>().is_some_and(|l| !l.0.is_empty())
}

/// The rows of a list whose lines are so high, but for those that are hidden.
pub fn rows(dom: &Dom, select: NodeId, line: f32, hidden: &HashSet<NodeId>) -> Vec<Row> {
    let mut out = Vec::new();
    let mut top = 0.0;
    let mut work: Vec<(NodeId, bool)> = Vec::new();
    let kids = |work: &mut Vec<(NodeId, bool)>, n: NodeId, within: bool| {
        let from = work.len();
        let shown = dom.child_elements(n).filter(|c| !hidden.contains(c));
        work.extend(shown.map(|c| (c, within)));
        work[from..].reverse();
    };
    kids(&mut work, select, false);
    while let Some((node, within)) = work.pop() {
        let is = |name| dom.is_html(node, &name);
        let what = if is(local_name!("option")) {
            What::Option
        } else if is(local_name!("optgroup")) {
            // One in another counts for nothing, and neither does what is in it.
            if within {
                continue;
            }
            kids(&mut work, node, true);
            What::Group
        } else if is(local_name!("hr")) {
            What::Rule
        } else {
            if !choice::closes(dom, node) {
                kids(&mut work, node, within);
            }
            continue;
        };
        let size = match what {
            What::Rule => (line / 2.0).round(),
            _ => line,
        };
        out.push(Row {
            node,
            what,
            within,
            top,
            size,
        });
        top += size;
    }
    out
}
fn rows_of(p: &Page, select: NodeId) -> Vec<Row> {
    let lines = p.part_ref::<Lines>().and_then(|l| l.0.get(&select));
    match (line_of(p, select), lines) {
        (Some(line), Some((_, hidden))) => rows(&p.dom, select, line, hidden),
        _ => Vec::new(),
    }
}
/// How high all rows are together, whatever is seen of them.
pub fn height(p: &Page, select: NodeId) -> f32 {
    rows_of(p, select).last().map_or(0.0, |r| r.top + r.size)
}
/// The list that an option or a group is in, and from where to where it goes
/// there, from the top of what the list scrolls over.
pub fn place(p: &Page, n: NodeId) -> Option<(NodeId, [f32; 2])> {
    if !is_any(p) {
        return None;
    }
    let is_group = p.dom.is_html(n, &local_name!("optgroup"));
    if !is_group && !p.dom.is_html(n, &local_name!("option")) {
        return None;
    }
    let mut up = p.dom.ancestors(n);
    let select = up.find(|&a| choice::is_select(&p.dom, a))?;
    let all = rows_of(p, select);
    let i = all.iter().position(|r| r.node == n)?;
    let mut end = all[i].top + all[i].size;
    if is_group {
        // With all that is in it.
        let inner = all[i + 1..].iter().take_while(|r| r.within);
        end = inner.last().map_or(end, |r| r.top + r.size);
    }
    Some((select, [all[i].top, end]))
}
/// The option at this height of what the list scrolls over.
pub fn option_at(p: &Page, select: NodeId, y: f32) -> Option<NodeId> {
    let all = rows_of(p, select);
    let row = all.iter().find(|r| (r.top..r.top + r.size).contains(&y))?;
    (row.what == What::Option).then_some(row.node)
}
/// What is written in a row.
pub fn text(dom: &Dom, r: &Row) -> String {
    let t = match r.what {
        What::Option => choice::label_of(dom, r.node).to_str(),
        What::Group => {
            let label = dom.attr(r.node, &local_name!("label"));
            label
                .map(|t| choice::collapse(t).to_str())
                .unwrap_or_default()
        }
        What::Rule => return String::new(),
    };
    t.trim().to_string()
}

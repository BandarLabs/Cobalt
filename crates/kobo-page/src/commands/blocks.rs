//! Commands for whole lines: lists, how far in they stand, how they are set,
//! and what kind of paragraph they are.

use super::work::{Work, DEEP};
use crate::css::decl::Name;
use crate::css::props;
use kobo_dom::range::Point;
use kobo_dom::{local_name, LocalName, NodeId};

/// Which lists marked lines are in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lists {
    None,
    /// All of them in lists of this name.
    All(&'static str),
    /// Some of them.
    Some(&'static str),
    Both,
}

const KINDS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "dd",
    "div",
    "dt",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "main",
    "nav",
    "p",
    "pre",
    "section",
];

/// The style a block is moved in by.
fn is_spacing(name: &str) -> bool {
    ["margin", "border", "padding"]
        .iter()
        .any(|p| name.starts_with(p))
}

impl Work<'_> {
    /// The names of the properties an element's `style` attribute sets.
    fn styles_set(&mut self, n: NodeId) -> Vec<String> {
        let Some(b) = crate::css::style::inline_block(self.vm, n) else {
            return Vec::new();
        };
        let b = b.borrow();
        b.list()
            .iter()
            .map(|d| match &d.name {
                Name::Long(i) => props::long(*i).name.to_string(),
                Name::Custom(n) => n.to_string(),
            })
            .collect()
    }
    /// Moves what is in it in.
    fn is_indent(&mut self, n: NodeId) -> bool {
        self.is(n, &["blockquote"])
            || (self.is(n, &["div"]) && self.styles_set(n).iter().any(|s| s.starts_with("margin")))
    }
    /// Does nothing else than that.
    fn is_only_indent(&mut self, n: NodeId) -> bool {
        if !self.is_indent(n) {
            return false;
        }
        let e = self.dom().element(n);
        let known = e.is_some_and(|e| {
            e.attrs
                .iter()
                .all(|a| matches!(&*a.name.local, "style" | "dir"))
        });
        known && self.styles_set(n).iter().all(|s| is_spacing(s))
    }

    // ---- Items within items ----

    /// Lists within an item come to stand beside it.
    pub fn lift_lists(&mut self, item: NodeId) {
        let Some(up) = self.dom().parent(item) else {
            return;
        };
        if !self.is(item, &["li"]) || !self.editable(item) || !self.editable(up) {
            return;
        }
        let mut new: Option<NodeId> = None;
        while self.children(item).into_iter().any(|c| self.is_list(c)) {
            let Some(child) = self.dom().node(item).last else {
                return;
            };
            let next = self.dom().next(item);
            let blank = matches!(self.kid(child), Some(super::work::Kid::Text(true)));
            if self.is_list(child) || (new.is_none() && blank) {
                new = None;
                self.put(child, up, next);
            } else {
                let li = match new {
                    Some(li) => li,
                    None => {
                        let li = self.make("li");
                        self.dom().insert(li, up, next);
                        new = Some(li);
                        li
                    }
                };
                let first = self.dom().first(li);
                self.put(child, li, first);
            }
        }
    }
    fn lift_marked_lists(&mut self) {
        let (a, b) = self.range.get();
        let mut items: Vec<NodeId> = Vec::new();
        for (n, _) in [a, b] {
            let dom = self.dom();
            for x in std::iter::once(n).chain(dom.ancestors(n)) {
                if dom.is_html(x, &local_name!("li")) && !items.contains(&x) {
                    items.push(x);
                }
            }
        }
        self.dom().sort(&mut items, |n| *n);
        for i in items {
            self.lift_lists(i);
        }
    }

    // ---- What there is ----

    /// The marked lines as nodes that can go into a list or are in one.
    fn list_nodes(&mut self) -> Vec<NodeId> {
        let range = self.range.get();
        let range = self.whole_lines(range);
        self.contained(range, true, &mut |w, n| {
            if !w.editable(n) || w.is_indent(n) {
                return false;
            }
            let up = w.dom().parent(n);
            w.is_list(n) || up.is_some_and(|p| w.is_list(p)) || w.goes_into(n, "li")
        })
    }
    /// The list a node is, is in, or is in an item of.
    fn list_around(&mut self, n: NodeId) -> Option<NodeId> {
        if self.is_list(n) {
            return Some(n);
        }
        let p = self.dom().parent(n)?;
        if self.is_list(p) {
            return Some(p);
        }
        let q = self.dom().parent(p)?;
        (self.is(p, &["li"]) && self.is_list(q)).then_some(q)
    }
    pub fn lists(&mut self) -> Lists {
        let nodes = self.list_nodes();
        if nodes.is_empty() {
            return Lists::None;
        }
        let (mut ol, mut ul, mut all_ol, mut all_ul) = (false, false, true, true);
        for n in nodes {
            let around = self.list_around(n);
            let (is_ol, is_ul) = match around {
                Some(l) => (self.is(l, &["ol"]), self.is(l, &["ul"])),
                None => (false, false),
            };
            let inside: Vec<NodeId> = self.dom().descendants(n).collect();
            let has_ol = inside.iter().any(|&d| self.is(d, &["ol"]));
            let has_ul = inside.iter().any(|&d| self.is(d, &["ul"]));
            all_ol &= is_ol && !has_ul;
            all_ul &= is_ul && !has_ol;
            ol |= is_ol || has_ol;
            ul |= is_ul || has_ul;
        }
        match (ol, ul) {
            _ if all_ol => Lists::All("ol"),
            _ if all_ul => Lists::All("ul"),
            (true, true) => Lists::Both,
            (true, false) => Lists::Some("ol"),
            (false, true) => Lists::Some("ul"),
            _ => Lists::None,
        }
    }

    // ---- Further in and out ----

    fn indent_nodes(&mut self, nodes: &[NodeId]) {
        let Some(up) = nodes.first().and_then(|&n| self.dom().parent(n)) else {
            return;
        };
        if self.is_list(up) {
            let tag: &'static str = if self.is(up, &["ol"]) { "ol" } else { "ul" };
            self.wrap(nodes, &mut |w, s| w.is(s, &[tag]), &mut |w| {
                Some(w.make(tag))
            });
            return;
        }
        let new = self.wrap(nodes, &mut |w, s| w.is_only_indent(s), &mut |w| {
            Some(w.make("blockquote"))
        });
        if let Some(n) = new {
            self.fix_place(n);
        }
    }
    pub fn indent(&mut self) {
        self.lift_marked_lists();
        let range = self.range.get();
        let range = self.whole_lines(range);
        let mut nodes = self.contained(range, true, &mut |w, n| {
            w.editable(n) && (w.goes_into(n, "div") || w.goes_into(n, "ol"))
        });
        if let Some(first) = self.first_seen(&nodes) {
            let up = self.dom().parent(first);
            if self.is(first, &["li"]) && up.is_some_and(|p| self.is_list(p)) {
                let mut near = self.dom().prev(first);
                while let Some(n) = near.filter(|&n| self.is_unseen(n)) {
                    near = self.dom().prev(n);
                }
                if let Some(n) = near {
                    self.lift_lists(n);
                }
            }
        }
        while !nodes.is_empty() {
            let run = self.take_run(&mut nodes, &mut |_, _| true);
            self.indent_nodes(&run);
        }
    }
    /// The first nodes of a list that stand right behind one another.
    fn take_run(
        &mut self,
        nodes: &mut Vec<NodeId>,
        goes_on: &mut dyn FnMut(&mut Self, NodeId) -> bool,
    ) -> Vec<NodeId> {
        let mut n = 1;
        while n < nodes.len()
            && self.dom().next(nodes[n - 1]) == Some(nodes[n])
            && goes_on(self, nodes[n])
        {
            n += 1;
        }
        nodes.drain(..n.min(nodes.len())).collect()
    }
    pub fn outdent_node(&mut self, n: NodeId) {
        self.outdent_within(n, 0);
    }
    fn outdent_within(&mut self, n: NodeId, deep: u32) {
        if deep > DEEP || !self.editable(n) {
            return;
        }
        if self.is_only_indent(n) {
            self.unwrap(n);
            return;
        }
        if self.is_indent(n) {
            self.dom().remove_attr(n, &local_name!("dir"));
            for s in ["margin", "padding", "border"] {
                self.set_style(n, s, None);
            }
            self.rename(n, "div");
            return;
        }
        // The nearest element that moves the node in, and what is in between.
        let find = |w: &mut Self, only: bool| {
            let mut between = Vec::new();
            let mut at = w.dom().parent_element(n);
            while let Some(a) = at {
                let is_it = if only {
                    w.is_only_indent(a)
                } else {
                    w.is_indent(a)
                };
                if !w.editable(a) || is_it || w.is_list(a) {
                    break;
                }
                between.push(a);
                at = w.dom().parent_element(a);
            }
            (at, between)
        };
        let (mut top, mut between) = find(self, true);
        if !top.is_some_and(|t| self.editable(t) && self.is_only_indent(t)) {
            (top, between) = find(self, false);
        }
        let top = top.filter(|&t| self.editable(t) && self.is_indent(t));
        if self.is_list(n) && top.is_none() {
            for name in ["reversed", "start", "type"] {
                self.dom().remove_attr(n, &LocalName::from(name));
            }
            let children = self.children(n);
            let up = self.dom().parent(n);
            if self.has_attributes(n) && !up.is_some_and(|p| self.is_list(p)) {
                self.rename(n, "div");
            } else {
                let values = self.record(&children);
                self.unwrap(n);
                self.restore(&values);
            }
            for c in children {
                self.fix_place(c);
            }
            return;
        }
        let Some(top) = top else { return };
        between.push(top);
        while let Some(a) = between.pop() {
            let target = between.last().copied().unwrap_or(n);
            if self.is_inline(target) && !self.is_br(target) {
                if let Some(br) = self.dom().next(target) {
                    if self.is_br(br) {
                        self.remove(br);
                    }
                }
            }
            let all = self.children(a);
            let Some(i) = all.iter().position(|&c| c == target) else {
                return;
            };
            self.indent_nodes(&all[..i]);
            self.indent_nodes(&all[i + 1..]);
        }
        self.outdent_within(top, deep + 1);
    }
    pub fn outdent(&mut self) {
        self.lift_marked_lists();
        let range = self.range.get();
        let range = self.whole_lines(range);
        let mut nodes = self.contained(range, true, &mut |w, n| {
            if !w.editable(n) {
                return false;
            }
            let up = w.dom().parent(n);
            w.is_list(n)
                || (w.is(n, &["li"]) && up.is_some_and(|p| w.is_list(p)))
                || !w.has_editable_within(n)
        });
        while !nodes.is_empty() {
            while let Some(&n) = nodes.first() {
                let up = self.dom().parent(n);
                if !self.is_list(n) && up.is_some_and(|p| self.is_list(p)) {
                    break;
                }
                self.outdent_node(n);
                nodes.remove(0);
            }
            if nodes.is_empty() {
                return;
            }
            let run = self.take_run(&mut nodes, &mut |w, n| !w.is_list(n));
            self.lift_run(&run);
        }
    }
    /// Takes lines out of what they are in, looking as before.
    fn lift_run(&mut self, run: &[NodeId]) {
        let values = self.record(run);
        self.split_parent(run);
        for &n in run {
            self.fix_place(n);
        }
        self.restore(&values);
    }
    pub fn has_editable_within(&mut self, n: NodeId) -> bool {
        let mut at = self.dom().first(n);
        while let Some(x) = at {
            if self.editable(x) {
                return true;
            }
            at = self.dom().following(x, n);
        }
        false
    }

    // ---- Lists ----

    pub fn toggle_list(&mut self, tag: &'static str) {
        let off = self.lists() == Lists::All(tag);
        let other: &'static str = if tag == "ol" { "ul" } else { "ol" };
        self.lift_marked_lists();
        let range = self.range.get();
        let range = self.whole_lines(range);
        let ends = self.dom().new_range(range.0, range.1);
        if !off {
            let lists =
                self.contained(range, false, &mut |w, n| w.is(n, &[other]) && w.editable(n));
            for l in lists {
                let near = [self.dom().prev(l), self.dom().next(l)];
                let joins = near
                    .into_iter()
                    .flatten()
                    .any(|n| self.is(n, &[tag]) && self.editable(n));
                if joins {
                    let children = self.children(l);
                    let values = self.record(&children);
                    self.split_parent(&children);
                    self.wrap(&children, &mut |w, s| w.is(s, &[tag]), &mut |_| None);
                    self.restore(&values);
                } else {
                    self.rename(l, tag);
                }
            }
        }
        let mut nodes = self.contained(ends.get(), true, &mut |w, n| {
            if !w.editable(n) || w.is_indent(n) {
                return false;
            }
            let up = w.dom().parent(n);
            w.is_list(n) || up.is_some_and(|p| w.is_list(p)) || w.goes_into(n, "li")
        });
        if off {
            while let Some(&n) = nodes.first() {
                if self.is(n, &[tag]) {
                    nodes.remove(0);
                    self.outdent_node(n);
                    continue;
                }
                let run = self.take_run(&mut nodes, &mut |w, n| !w.is(n, &[tag]));
                self.lift_run(&run);
            }
            return;
        }
        nodes.retain(|&n| {
            let up = self.dom().parent(n);
            !self.is_list(n) || up.is_some_and(|p| self.is_list(p))
        });
        while !nodes.is_empty() {
            self.list_run(&mut nodes, tag, other);
        }
    }
    /// Puts the first lines that stand together into a list.
    fn list_run(&mut self, nodes: &mut Vec<NodeId>, tag: &'static str, other: &'static str) {
        let mut run: Vec<NodeId> = Vec::new();
        while let Some(&n) = nodes.first() {
            if run.last().is_some_and(|&l| self.dom().next(l) != Some(n)) {
                break;
            }
            if self.is(n, &["p", "div"]) {
                nodes.remove(0);
                run.push(self.rename(n, "li"));
            } else if self.is_list(n) || self.is(n, &["li"]) {
                run.push(nodes.remove(0));
            } else {
                let mut last = n;
                let line = self.take_run(nodes, &mut |w, n| {
                    let goes_on = w.is_inline(n) && w.is_inline(last) && !w.is_br(last);
                    last = n;
                    goes_on
                });
                let li = self.wrap(&line, &mut |_, _| false, &mut |w| Some(w.make("li")));
                match li {
                    Some(li) => run.push(li),
                    None if run.is_empty() => return,
                    None => {}
                }
            }
        }
        let Some(&first) = run.first() else { return };
        let up = self.dom().parent(first);
        let only_lists = run.iter().all(|&n| self.is_list(n));
        if only_lists || up.is_some_and(|p| self.is(p, &[tag])) {
            return;
        }
        if up.is_some_and(|p| self.is(p, &[other])) {
            let values = self.record(&run);
            self.split_parent(&run);
            self.wrap(&run, &mut |w, s| w.is(s, &[tag]), &mut |w| {
                Some(w.make(tag))
            });
            self.restore(&values);
            return;
        }
        let list = self.wrap(&run, &mut |w, s| w.is(s, &[tag]), &mut |w| {
            let up = w.dom().parent(first)?;
            let near = w.dom().prev(up);
            let near = near.filter(|&l| w.is(l, &[tag]) && w.editable(l));
            let (Some(list), true) = (near, w.editable(up) && w.is_only_indent(up)) else {
                return Some(w.make(tag));
            };
            // A line that stood in as far as a list within this one.
            if let Some(l) = w.dom().node(list).last {
                w.lift_lists(l);
            }
            let last = w.dom().node(list).last;
            match last.filter(|&l| w.is(l, &[tag]) && w.editable(l)) {
                Some(l) => Some(l),
                None => {
                    let new = w.make(tag);
                    w.dom().append(new, list);
                    Some(new)
                }
            }
        });
        if let Some(l) = list {
            self.fix_place(l);
        }
    }

    // ---- How lines are set ----

    /// Whether the text in an element runs from the right.
    fn runs_left(&mut self, n: NodeId) -> bool {
        self.css(n, "direction") == "rtl"
    }
    pub fn alignment(&mut self, n: NodeId) -> &'static str {
        let mut at = Some(n);
        while let Some(a) = at {
            let is_it =
                self.dom().is_element(a) && !matches!(&*self.css(a, "display"), "inline" | "none");
            if is_it {
                let v = self.css(a, "text-align");
                let rtl = self.runs_left(a);
                return match v.trim_start_matches("-webkit-") {
                    "center" => "center",
                    "justify" => "justify",
                    "right" => "right",
                    "start" if rtl => "right",
                    "end" if !rtl => "right",
                    _ => "left",
                };
            }
            at = self.dom().parent(a);
        }
        "left"
    }
    /// The marked nodes that are seen and have nothing in them.
    fn leaves(&mut self) -> Vec<NodeId> {
        let range = self.range.get();
        let range = self.whole_lines(range);
        self.contained(range, false, &mut |w, n| {
            w.dom().first(n).is_none() && w.editable(n) && w.is_seen(n)
        })
    }
    /// Whether some and whether all marked lines are set in a way.
    pub fn is_aligned(&mut self, how: &str) -> (bool, bool) {
        let all = self.leaves();
        let on = all.iter().filter(|&&n| self.alignment(n) == how).count();
        (on > 0, on > 0 && on == all.len())
    }
    pub fn first_alignment(&mut self) -> &'static str {
        match self.leaves().first() {
            Some(&n) => self.alignment(n),
            None => "left",
        }
    }
    pub fn align(&mut self, how: &'static str) {
        let align = LocalName::from("align");
        let range = self.range.get();
        let range = self.whole_lines(range);
        let old = self.contained(range, false, &mut |w, n| {
            w.dom().is_element(n)
                && w.editable(n)
                && (w.dom().has_attr(n, &LocalName::from("align"))
                    || w.is(n, &["center"])
                    || w.styles_set(n).iter().any(|s| s == "text-align"))
        });
        for n in old {
            self.dom().remove_attr(n, &align);
            self.set_style(n, "text-align", None);
            if !self.has_attributes(n) && self.is(n, &["div", "span", "center"]) {
                self.unwrap(n);
            } else if self.is(n, &["center"]) {
                self.rename(n, "div");
            }
        }
        let range = self.range.get();
        let range = self.whole_lines(range);
        let mut nodes = self.contained(range, true, &mut |w, n| {
            w.editable(n) && w.goes_into(n, "div") && w.alignment(n) != how
        });
        while !nodes.is_empty() {
            let run = self.take_run(&mut nodes, &mut |_, _| true);
            self.wrap(&run, &mut |w, s| w.is_only_aligned(s, how), &mut |w| {
                let new = w.make("div");
                w.set_style(new, "text-align", Some(how));
                Some(new)
            });
        }
    }
    /// A `div` that is there only to set lines in a way.
    fn is_only_aligned(&mut self, n: NodeId, how: &str) -> bool {
        if !self.is(n, &["div"]) || !self.has_attributes(n) {
            return false;
        }
        let e = self.dom().element(n);
        let known = e.is_some_and(|e| {
            e.attrs.iter().all(|a| match &*a.name.local {
                "align" => a.value.eq_ignore_case(how),
                "style" => true,
                _ => false,
            })
        });
        let set = self.styles_set(n);
        known
            && set.iter().all(|s| s == "text-align")
            && (set.is_empty() || self.alignment(n) == how)
    }

    // ---- Kinds of paragraph ----

    fn is_kind(&mut self, n: NodeId) -> bool {
        if !self.is(n, KINDS) || !self.editable(n) {
            return false;
        }
        let mut at = self.dom().first(n);
        while let Some(x) = at {
            if self.is_big(x) {
                return false;
            }
            at = self.dom().following(x, n);
        }
        true
    }
    /// The kind of paragraph a node is in, or nothing.
    fn kind_around(&mut self, n: NodeId) -> String {
        let mut n = n;
        while let Some(p) = self.dom().parent(n) {
            if self.is(n, KINDS) || !self.editable(p) || !self.same_host(p, n) {
                break;
            }
            n = p;
        }
        if !self.is_kind(n) {
            return String::new();
        }
        let name = self.dom().local(n).map(ToString::to_string);
        name.unwrap_or_default()
    }
    pub fn first_kind(&mut self) -> String {
        match self.leaves().first() {
            Some(&n) => self.kind_around(n),
            None => String::new(),
        }
    }
    pub fn is_kind_mixed(&mut self) -> bool {
        let all = self.leaves();
        let kinds: Vec<String> = all.into_iter().map(|n| self.kind_around(n)).collect();
        kinds.windows(2).any(|w| w[0] != w[1])
    }
    pub fn make_kind(&mut self, name: &str) -> bool {
        let name = name
            .strip_prefix('<')
            .and_then(|n| n.strip_suffix('>'))
            .unwrap_or(name)
            .to_ascii_lowercase();
        let Some(&name) = KINDS.iter().find(|k| **k == name) else {
            return false;
        };
        let range = self.range.get();
        let range = self.whole_lines(range);
        let mut nodes = self.contained(range, true, &mut |w, n| {
            if !w.editable(n) {
                return false;
            }
            let fits = w.is_line_holder(n) || w.goes_into(n, "p") || w.is(n, &["dd", "dt"]);
            fits && !w.holds_big(n)
        });
        let values = self.record(&nodes);
        for &n in &nodes {
            for _ in 0..DEEP {
                let mut at = self.dom().parent(n);
                while let Some(a) = at.filter(|&a| self.editable(a)) {
                    if self.is_kind(a) {
                        break;
                    }
                    at = self.dom().parent(a);
                }
                if !at.is_some_and(|a| self.is_kind(a) && self.same_host(a, n)) {
                    break;
                }
                self.split_parent(&[n]);
            }
        }
        self.restore(&values);
        while let Some(&n) = nodes.first() {
            let run = if self.is_holder(n) {
                let children = self.children(n);
                let values = self.record(&children);
                self.unwrap(n);
                self.restore(&values);
                nodes.remove(0);
                children
            } else {
                let mut last = n;
                self.take_run(&mut nodes, &mut |w, n| {
                    let goes_on = !w.is_holder(n) && !w.is_br(last);
                    last = n;
                    goes_on
                })
            };
            let alone = matches!(name, "div" | "p");
            let new = self.wrap(
                &run,
                &mut |w, s| !alone && w.is(s, &[name]) && !w.has_attributes(s),
                &mut |w| Some(w.make(name)),
            );
            if let Some(new) = new {
                self.fix_place(new);
            }
        }
        true
    }
    fn holds_big(&mut self, n: NodeId) -> bool {
        let mut at = self.dom().first(n);
        while let Some(x) = at {
            if self.is_big(x) {
                return true;
            }
            at = self.dom().following(x, n);
        }
        false
    }

    /// Moves a line out that stands in, when a person takes away what is
    /// before its first letter.
    pub fn outdent_line(&mut self, p: Point) {
        let range = self.whole_lines((p, p));
        let nodes = self.contained(range, true, &mut |w, n| {
            w.editable(n) && !w.has_editable_within(n)
        });
        for n in nodes {
            self.outdent_node(n);
        }
    }
    /// Whether something moves in the line a node is in.
    pub fn stands_in(&mut self, n: NodeId) -> bool {
        let mut at = Some(n);
        while let Some(a) = at.filter(|&a| self.editable(a) && self.same_host(a, n)) {
            if self.is_indent(a) {
                return true;
            }
            at = self.dom().parent(a);
        }
        false
    }
}

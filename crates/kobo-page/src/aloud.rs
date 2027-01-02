//! What an element is and what it is called, for whoever has a page read aloud.
//!
//! Pages say both in many ways: with the element itself, with a label or a
//! caption, with a tip, or with attributes made for this. The standards lay
//! down which of them counts first, and that is followed here. Nothing is kept,
//! as it is only worked out for the element that somebody has come to.

use crate::choice;
use crate::css::cascade;
use crate::focus;
use crate::forms::{self, Type};
use crate::page::{page, Page};
use kobo_dom::{local_name, ns, Data, LocalName, NodeId, Text};
use kobo_js::Vm;
use std::collections::HashMap;

/// How far elements in elements are followed, and lists of names to others.
const DEEPEST: usize = 200;
/// What a name may take to work out. One that leads through more of the page is
/// cut off, as nobody would listen to it to its end.
const MOST: u32 = 20_000;

// ---- What it is ----

/// The words that `role` may have, without those that only group others.
const ROLES: &str = " alert alertdialog application article banner blockquote button caption cell \
    checkbox code columnheader combobox comment complementary contentinfo definition deletion \
    dialog directory document emphasis feed figure form generic grid gridcell group heading image \
    img insertion link list listbox listitem log main mark marquee math menu menubar menuitem \
    menuitemcheckbox menuitemradio meter navigation none note option paragraph presentation \
    progressbar radio radiogroup region row rowgroup rowheader scrollbar search searchbox \
    sectionfooter sectionheader separator slider spinbutton status strong subscript suggestion \
    superscript switch tab table tablist tabpanel term textbox time timer toolbar tooltip tree \
    treegrid treeitem graphics-document graphics-object graphics-symbol doc-abstract \
    doc-acknowledgments doc-afterword doc-appendix doc-backlink doc-biblioentry doc-bibliography \
    doc-biblioref doc-chapter doc-colophon doc-conclusion doc-cover doc-credit doc-credits \
    doc-dedication doc-endnote doc-endnotes doc-epigraph doc-epilogue doc-errata doc-example \
    doc-footnote doc-foreword doc-glossary doc-glossref doc-index doc-introduction doc-noteref \
    doc-notice doc-pagebreak doc-pagefooter doc-pageheader doc-pagelist doc-part doc-preface \
    doc-prologue doc-pullquote doc-qna doc-subtitle doc-tip doc-toc ";
/// Those whose name is what they hold, where nothing else names them.
const NAMED_BY_CONTENT: &str = " button cell checkbox columnheader comment gridcell heading link \
    menuitem menuitemcheckbox menuitemradio option radio row rowheader switch tab tooltip treeitem \
    doc-backlink doc-biblioref doc-glossref doc-noteref ";
/// What each of these is, wherever it stands.
const ELEMENTS: &[(&str, &str)] = &[
    ("address", "group"),
    ("article", "article"),
    ("blockquote", "blockquote"),
    ("button", "button"),
    ("caption", "caption"),
    ("code", "code"),
    ("dd", "definition"),
    ("del", "deletion"),
    ("details", "group"),
    ("dfn", "term"),
    ("dialog", "dialog"),
    ("dir", "list"),
    ("dt", "term"),
    ("em", "emphasis"),
    ("fieldset", "group"),
    ("figcaption", "caption"),
    ("figure", "figure"),
    ("h1", "heading"),
    ("h2", "heading"),
    ("h3", "heading"),
    ("h4", "heading"),
    ("h5", "heading"),
    ("h6", "heading"),
    ("hgroup", "group"),
    ("hr", "separator"),
    ("html", "document"),
    ("ins", "insertion"),
    ("main", "main"),
    ("mark", "mark"),
    ("menu", "list"),
    ("meter", "meter"),
    ("nav", "navigation"),
    ("ol", "list"),
    ("optgroup", "group"),
    ("option", "option"),
    ("output", "status"),
    ("p", "paragraph"),
    ("progress", "progressbar"),
    ("s", "deletion"),
    ("search", "search"),
    ("strong", "strong"),
    ("sub", "subscript"),
    ("sup", "superscript"),
    ("table", "table"),
    ("tbody", "rowgroup"),
    ("textarea", "textbox"),
    ("tfoot", "rowgroup"),
    ("thead", "rowgroup"),
    ("time", "time"),
    ("tr", "row"),
    ("ul", "list"),
];

/// Whether a list of words, which begins and ends with a space, has this one.
fn has(list: &str, word: &str) -> bool {
    let mut at = list.match_indices(word);
    let is_space = |i: usize| list.as_bytes().get(i) == Some(&b' ');
    !word.is_empty() && at.any(|(i, _)| i > 0 && is_space(i - 1) && is_space(i + word.len()))
}
/// An attribute that says something.
fn said(p: &Page, n: NodeId, name: &str) -> Option<String> {
    let own = p.dom.attr(n, &LocalName::from(name));
    let t = own.or_else(|| crate::internals::says(p, n, name))?;
    Some(choice::collapse(t).to_str()).filter(|t| !t.is_empty())
}

/// What an element is, by the words that `role` has. An element that is there
/// for its looks alone is `generic`.
pub fn role(vm: &mut Vm, n: NodeId) -> &'static str {
    let p = page(vm);
    let own = p.dom.attr(n, &local_name!("role"));
    let own = own.or_else(|| crate::internals::says(p, n, "role"));
    let words = own.map(|t| t.to_str().to_ascii_lowercase());
    for word in words.iter().flat_map(|t| t.split_ascii_whitespace()) {
        let Some(role) = known(word) else {
            continue;
        };
        match role {
            // What somebody can get to has to be something.
            "none" if is_of_use(page(vm), n) => break,
            "form" | "region" if author_name(vm, n).is_empty() => {}
            _ => return role,
        }
    }
    let own = by_element(vm, n);
    let is_button = own == "button" && page(vm).dom.is_html(n, &local_name!("button"));
    if !is_button && own != "generic" {
        return own;
    }
    if let Some(role) = focus::group::role(vm, n, is_button) {
        return role;
    }
    if is_button || !page(vm).dom.has_attr(n, &local_name!("popover")) {
        return own;
    }
    // What comes up over the page is at least something that belongs together,
    // and until then it is not there for anybody.
    match cascade::is_shown(vm, n) {
        true => "group",
        false => "none",
    }
}
fn known(word: &str) -> Option<&'static str> {
    has(ROLES, word).then_some(())?;
    Some(match word {
        "img" => "image",
        "presentation" => "none",
        "directory" => "list",
        _ => ROLES.split(' ').find(|r| *r == word)?,
    })
}
/// Whether an element can have the focus or says more of itself, so that it
/// cannot be left out.
fn is_of_use(p: &Page, n: NodeId) -> bool {
    const SAYS: [&str; 9] = [
        "aria-label",
        "aria-labelledby",
        "aria-describedby",
        "aria-description",
        "aria-live",
        "aria-controls",
        "aria-owns",
        "aria-details",
        "aria-atomic",
    ];
    focus::is_focusable(p, n) || SAYS.iter().any(|a| said(p, n, a).is_some())
}
fn by_element(vm: &mut Vm, n: NodeId) -> &'static str {
    let p = page(vm);
    let dom = &p.dom;
    let Some(name) = dom.local(n).cloned() else {
        return "generic";
    };
    let is_svg = dom.element(n).is_some_and(|e| e.name.ns == ns!(svg));
    let has_attr = |name: &str| dom.has_attr(n, &LocalName::from(name));
    if is_svg {
        return match &*name {
            "a" if is_link(p, n) => "link",
            "svg" => "graphics-document",
            "image" => "image",
            _ if author_name(vm, n).is_empty() => "generic",
            "g" => "group",
            _ => "graphics-symbol",
        };
    }
    if dom.element(n).is_some_and(|e| e.name.ns == ns!(mathml)) {
        return if &*name == "math" { "math" } else { "generic" };
    }
    if !dom.is_html(n, &name) {
        return "generic";
    }
    let is_place = matches!(&*name, "form" | "section");
    if is_place {
        // Without a name nobody could tell it from others.
        return match author_name(vm, n).is_empty() {
            true => "generic",
            false if &*name == "form" => "form",
            false => "region",
        };
    }
    match &*name {
        "a" | "area" if is_link(p, n) => "link",
        "aside" => {
            let inside = is_inside(p, n, &["article", "aside", "nav", "section"]);
            match inside && author_name(vm, n).is_empty() {
                true => "generic",
                false => "complementary",
            }
        }
        "footer" | "header" => {
            let inside = is_inside(p, n, &["article", "aside", "main", "nav", "section"]);
            match (&*name, inside) {
                ("footer", true) => "sectionfooter",
                ("footer", false) => "contentinfo",
                (_, true) => "sectionheader",
                (_, false) => "banner",
            }
        }
        "img" => {
            let is_bare = dom.attr(n, &local_name!("alt")).is_some_and(Text::is_empty);
            let named = ["aria-label", "aria-labelledby"];
            match is_bare && !named.iter().any(|a| said(p, n, a).is_some()) {
                true => "none",
                false => "image",
            }
        }
        "input" => match forms::input_type(dom, n) {
            Type::Checkbox if has_attr("switch") => "switch",
            Type::Checkbox => "checkbox",
            Type::Radio => "radio",
            Type::Range => "slider",
            Type::Number => "spinbutton",
            Type::Button | Type::Submit | Type::Reset | Type::Image => "button",
            Type::Text | Type::Search | Type::Tel | Type::Url | Type::Email
                if forms::list_of(dom, n).is_some() =>
            {
                "combobox"
            }
            Type::Search => "searchbox",
            Type::Text | Type::Tel | Type::Url | Type::Email | Type::Password => "textbox",
            _ => "generic",
        },
        "li" => {
            let list = dom.parent_element(n).and_then(|p| dom.local(p));
            match list.map(|l| &**l) {
                Some("ul" | "ol" | "menu" | "dir") => "listitem",
                _ => "generic",
            }
        }
        // Only the first one of its details opens and closes them.
        "summary" => {
            let details = dom.parent_element(n);
            let details = details.filter(|&d| dom.is_html(d, &local_name!("details")));
            let first = details.and_then(|d| {
                dom.children(d)
                    .find(|&c| dom.is_html(c, &local_name!("summary")))
            });
            match first == Some(n) {
                true => "button",
                false => "generic",
            }
        }
        "select" if choice::is_list(dom, n) => "listbox",
        "select" => "combobox",
        "td" => match is_in_grid(p, n) {
            true => "gridcell",
            false => "cell",
        },
        "th" => {
            let scope = said(p, n, "scope").map(|s| s.to_ascii_lowercase());
            let is_data = |c: NodeId| dom.is_html(c, &local_name!("td"));
            let mut beside = std::iter::successors(dom.next(n), |c| dom.next(*c));
            match scope.as_deref() {
                Some("row" | "rowgroup") => "rowheader",
                Some("col" | "colgroup") => "columnheader",
                _ if beside.any(is_data) => "rowheader",
                _ => "columnheader",
            }
        }
        name => {
            let found = ELEMENTS.binary_search_by(|e| e.0.cmp(name));
            found.map_or("generic", |i| ELEMENTS[i].1)
        }
    }
}
fn is_link(p: &Page, n: NodeId) -> bool {
    let e = p.dom.element(n);
    e.is_some_and(|e| e.attrs.iter().any(|a| &*a.name.local == "href"))
}
fn is_inside(p: &Page, n: NodeId, names: &[&str]) -> bool {
    let is = |a: NodeId| {
        let local = p.dom.local(a).filter(|l| p.dom.is_html(a, l));
        local.is_some_and(|l| names.contains(&&**l))
    };
    std::iter::successors(p.dom.parent_element(n), |&a| p.dom.parent_element(a)).any(is)
}
fn is_in_grid(p: &Page, n: NodeId) -> bool {
    let table = std::iter::successors(p.dom.parent_element(n), |&a| p.dom.parent_element(a))
        .find(|&a| p.dom.is_html(a, &local_name!("table")));
    let role = table.and_then(|t| said(p, t, "role"));
    role.is_some_and(|r| matches!(&*r, "grid" | "treegrid"))
}

// ---- What it is called ----

/// What an element is called. Empty when nothing on the page names it.
pub fn name(vm: &mut Vm, n: NodeId) -> String {
    let mut w = Walk::new(vm);
    let is_there = cascade::is_shown(w.vm, n);
    let how = How {
        way: Way::Own,
        unseen: !is_there,
        by_list: false,
    };
    choice::collapse(&Text::from(w.name(n, how).as_str())).to_str()
}
/// The same without what it holds.
fn author_name(vm: &mut Vm, n: NodeId) -> String {
    let mut w = Walk::new(vm);
    w.path.push(n);
    let of_others = w.of_others(n);
    let own = of_others.or_else(|| said(page(w.vm), n, "aria-label"));
    let own = own.or_else(|| w.native(n, false));
    own.or_else(|| said(page(vm), n, "title"))
        .unwrap_or_default()
}

/// Why an element is asked for its name.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// Somebody has come to it.
    Own,
    /// Another one names it as its label.
    Named,
    /// It stands inside of something whose words are wanted.
    Inside,
}
#[derive(Clone, Copy)]
struct How {
    way: Way,
    /// What nobody can see counts too, as a label was named that is hidden.
    unseen: bool,
    /// Whether the way here has led through a list of names, which none after
    /// it is followed from.
    by_list: bool,
}
struct Walk<'v> {
    vm: &'v mut Vm,
    left: u32,
    /// The elements that are being named, one for the sake of the other.
    path: Vec<NodeId>,
    /// Those that another element has said are its own, with that one, once
    /// somebody had to know.
    moved: Option<HashMap<NodeId, NodeId>>,
}
impl Walk<'_> {
    fn new(vm: &mut Vm) -> Walk<'_> {
        Walk {
            vm,
            left: MOST,
            path: Vec::new(),
            moved: None,
        }
    }
    /// The element that has taken this one from where it stands. One that is
    /// hidden takes none.
    fn owner(&mut self, n: NodeId) -> Option<NodeId> {
        let name = LocalName::from("aria-owns");
        if self.moved.is_none() {
            let p = page(self.vm);
            let mut all = HashMap::new();
            let owners: Vec<_> = { p.dom.descendants(p.dom.root(n)) }
                .filter(|&o| p.dom.has_attr(o, &name))
                .collect();
            for o in owners {
                let hidden = |p: &Page, a| said(p, a, "aria-hidden").as_deref() == Some("true");
                let p = page(self.vm);
                let mut up = std::iter::successors(Some(o), |&a| p.dom.composed_parent(a));
                if up.any(|a| hidden(p, a)) || !cascade::is_shown(self.vm, o) {
                    continue;
                }
                let of = crate::reflect::referred(page(self.vm), o, &name);
                for t in of.into_iter().flatten() {
                    all.entry(t).or_insert(o);
                }
            }
            self.moved = Some(all);
        }
        self.moved.as_ref()?.get(&n).copied()
    }
    fn name(&mut self, n: NodeId, how: How) -> String {
        if self.left == 0 || self.path.len() >= DEEPEST {
            return String::new();
        }
        self.left -= 1;
        self.path.push(n);
        let name = self.name_of(n, how);
        self.path.pop();
        name
    }
    fn name_of(&mut self, n: NodeId, how: How) -> String {
        let is_seen = how.unseen || self.is_seen(n);
        // What a list of names has led to is not asked for a list of its own.
        if !how.by_list && is_seen {
            if let Some(t) = self.of_others(n) {
                return t;
            }
        }
        let role = role(self.vm, n);
        if how.way != Way::Own {
            if let Some(value) = self.value(n, role, how) {
                return value;
            }
        }
        if is_seen {
            let p = page(self.vm);
            // A place for others has nothing to say itself.
            let own = (!p.dom.is_slot(n)).then(|| said(p, n, "aria-label"));
            if let Some(t) = own.flatten().or_else(|| self.native(n, how.by_list)) {
                return t;
            }
        }
        let mut spaces = String::new();
        let holds = how.way != Way::Own || has(NAMED_BY_CONTENT, role);
        if holds {
            let t = self.content(n, how);
            if !t.trim().is_empty() {
                return t;
            }
            spaces = t;
        }
        let p = page(self.vm);
        // A picture that says that it is nothing means that.
        let is_nothing = role == "none" && p.dom.is_html(n, &local_name!("img"));
        let tip = ["title", "placeholder", "aria-placeholder"];
        let tip = tip.iter().find_map(|a| said(p, n, a));
        tip.filter(|_| is_seen && !is_nothing).unwrap_or(spaces)
    }
    /// The names of those that `aria-labelledby` leads to.
    fn of_others(&mut self, n: NodeId) -> Option<String> {
        let p = page(self.vm);
        let all = crate::reflect::referred(p, n, &"aria-labelledby".into());
        let all = all.or_else(|| crate::internals::labelled_by(p, n))?;
        let all: Vec<_> = all.into_iter().filter_map(|l| p.dom.meant_by(l)).collect();
        let mut out = Vec::new();
        for l in all {
            let unseen = !cascade::is_shown(self.vm, l) || !self.is_seen(l);
            let how = How {
                way: Way::Named,
                unseen,
                by_list: true,
            };
            out.push(self.name(l, how));
        }
        Some(out.join(" ")).filter(|t| !t.trim().is_empty())
    }
    /// Whether an element that is come to by way of those around it is there for
    /// everybody. Its words may still be hidden, and those inside of it not.
    fn is_there(&mut self, n: NodeId) -> bool {
        let is_left = &*cascade::named(self.vm, (n, 0), "display") == "none"
            || cascade::is_left_out(self.vm, n)
            || &*cascade::named(self.vm, (n, 0), "content-visibility") == "hidden";
        !is_left && said(page(self.vm), n, "aria-hidden").as_deref() != Some("true")
    }
    fn is_seen(&mut self, n: NodeId) -> bool {
        &*cascade::named(self.vm, (n, 0), "visibility") == "visible"
    }
    /// What stands in a control that is a part of another's label: the label is
    /// read with what has been filled in.
    fn value(&mut self, n: NodeId, role: &str, how: How) -> Option<String> {
        let p = page(self.vm);
        let is_select = choice::is_select(&p.dom, n);
        let is_field = forms::is_input(&p.dom, n) || forms::is_text_area(&p.dom, n);
        match role {
            "textbox" | "searchbox" | "combobox" | "listbox" if is_select => {
                let all = choice::chosen(p, n);
                let texts = all.iter().map(|&o| choice::label_of(&p.dom, o).to_str());
                Some(texts.collect::<Vec<_>>().join(" "))
            }
            "textbox" | "searchbox" | "combobox" if is_field => {
                // Nobody has a secret read aloud.
                let is_secret =
                    forms::is_input(&p.dom, n) && forms::input_type(&p.dom, n) == Type::Password;
                Some(match is_secret {
                    true => String::new(),
                    false => forms::value_of(p, n).to_str(),
                })
            }
            "combobox" | "listbox" => {
                let selected = LocalName::from("aria-selected");
                let is = |&c: &NodeId| p.dom.attr(c, &selected).is_some_and(|t| t.eq_str("true"));
                let all: Vec<_> = p.dom.descendants(n).filter(is).collect();
                if all.is_empty() {
                    return (role == "combobox").then(|| self.content(n, how));
                }
                let all = all.into_iter().map(|o| self.name(o, how));
                Some(all.collect::<Vec<_>>().join(" "))
            }
            "textbox" | "searchbox" => Some(self.content(n, how)),
            "slider" | "spinbutton" | "scrollbar" | "progressbar" | "meter" => {
                let told = ["aria-valuetext", "aria-valuenow"];
                let told = told.iter().find_map(|a| said(p, n, a));
                told.or_else(|| is_field.then(|| forms::value_of(p, n).to_str()))
            }
            _ => None,
        }
    }
    /// What the elements of the language have for a name.
    fn native(&mut self, n: NodeId, by_list: bool) -> Option<String> {
        let p = page(self.vm);
        let name = p.dom.local(n)?.clone();
        if p.dom.element(n).is_some_and(|e| e.name.ns == ns!(svg)) {
            let mut all = p.dom.children(n);
            let title = all.find(|&c| p.dom.local(c).is_some_and(|l| &**l == "title"));
            let title = title.map(|t| p.dom.text_of(t).to_str());
            let mut attrs = p.dom.element(n)?.attrs.iter();
            let mut of_link =
                || attrs.find(|a| &*a.name.local == "title" && a.name.ns == ns!(xlink));
            return { title.or_else(|| of_link().map(|a| a.value.to_str())) }
                .filter(|t| !t.trim().is_empty());
        }
        p.dom.is_html(n, &name).then_some(())?;
        if forms::is_labelable(&p.dom, n) {
            let mut all = Vec::new();
            for l in forms::labels_of(p, n) {
                if self.path.contains(&l) || !cascade::is_shown(self.vm, l) {
                    continue;
                }
                let how = How {
                    way: Way::Named,
                    unseen: false,
                    by_list,
                };
                all.push(self.name(l, how));
            }
            let all = all.join(" ");
            if !all.trim().is_empty() {
                return Some(all);
            }
        }
        let p = page(self.vm);
        match &*name {
            "img" | "area" => said(p, n, "alt"),
            "input" => {
                let usual = |t: &str| Some(t.to_string());
                match forms::input_type(&p.dom, n) {
                    Type::Image => { said(p, n, "alt") }
                        .or_else(|| said(p, n, "title"))
                        .or_else(|| usual("Submit")),
                    Type::Button => said(p, n, "value"),
                    Type::Submit => said(p, n, "value").or_else(|| usual("Submit")),
                    Type::Reset => said(p, n, "value").or_else(|| usual("Reset")),
                    _ => None,
                }
            }
            "optgroup" => {
                { self.of_child(n, "legend", by_list) }.or_else(|| said(page(self.vm), n, "label"))
            }
            "option" => said(p, n, "label"),
            "fieldset" => self.of_child(n, "legend", by_list),
            "table" => self.of_child(n, "caption", by_list),
            "figure" => self.of_child(n, "figcaption", by_list),
            _ => None,
        }
    }
    /// The words of the first child of a kind that is there to be seen.
    fn of_child(&mut self, n: NodeId, kind: &str, by_list: bool) -> Option<String> {
        let p = page(self.vm);
        let is = |&c: &NodeId| p.dom.is_html(c, &LocalName::from(kind));
        let all: Vec<_> = p.dom.children(n).filter(is).collect();
        let child = all.into_iter().find(|&c| self.is_there(c))?;
        let how = How {
            way: Way::Named,
            unseen: false,
            by_list,
        };
        Some(self.name(child, how)).filter(|t| !t.trim().is_empty())
    }
    /// The words inside of an element as they are shown, with those that its
    /// styles put before and behind them.
    fn content(&mut self, n: NodeId, how: How) -> String {
        let mut out = self.made(n, "before");
        let p = page(self.vm);
        let mut inside: Vec<NodeId> = match p.dom.element(n).and_then(|e| e.shadow) {
            Some(root) => p.dom.children(root).collect(),
            None if p.dom.is_slot(n) => p.dom.flattened_nodes(n),
            None => p.dom.children(n).collect(),
        };
        // Only what has a name can be moved, which most of a page has not.
        let named = inside.iter().copied();
        let named: Vec<_> = named
            .filter(|&c| p.dom.has_attr(c, &local_name!("id")))
            .collect();
        let own = crate::reflect::referred(p, n, &"aria-owns".into());
        for c in named {
            if self
                .owner(c)
                .is_some_and(|o| o != n && !self.path.contains(&c))
            {
                inside.retain(|&x| x != c);
            }
        }
        for c in own.into_iter().flatten() {
            if cascade::is_shown(self.vm, c) {
                inside.push(c);
            }
        }
        let says = how.unseen || self.is_seen(n);
        for c in inside {
            if self.left == 0 {
                break;
            }
            self.left -= 1;
            match &page(self.vm).dom.node(c).data {
                Data::Text(t) | Data::CData(t) => {
                    if says {
                        out.push_str(&t.to_str());
                    }
                    continue;
                }
                Data::Element(_) => {}
                _ => continue,
            }
            if self.path.contains(&c) || is_unread(page(self.vm), c) {
                continue;
            }
            if !how.unseen && !self.is_there(c) {
                continue;
            }
            let how = How {
                way: Way::Inside,
                ..how
            };
            let name = self.name(c, how);
            let display = cascade::named(self.vm, (c, 0), "display");
            // What has a line of its own is a word of its own.
            match &*display {
                "inline" | "contents" => out.push_str(&name),
                _ => out.extend([" ", &name, " "]),
            }
        }
        out + &self.made(n, "after")
    }
    /// What the styles put into a page beside its own words. Where they say how
    /// it is to be read, that counts.
    fn made(&mut self, n: NodeId, part: &str) -> String {
        let Some(k) = cascade::styled_part(self.vm, n, part) else {
            return String::new();
        };
        if &*cascade::named(self.vm, k, "display") == "none" {
            return String::new();
        }
        let content = cascade::named(self.vm, k, "content");
        let text = words_of(&content, |name| said(page(self.vm), n, name));
        match &*cascade::named(self.vm, k, "display") {
            "inline" => text,
            _ => format!(" {text} "),
        }
    }
}
/// Elements whose text is no part of the page.
fn is_unread(p: &Page, n: NodeId) -> bool {
    let local = p.dom.local(n).map(|l| &**l);
    matches!(
        local,
        Some("script" | "style" | "template" | "noscript" | "head")
    )
}
/// The texts in a value of `content`: those behind its slash, if it has one.
fn words_of(content: &str, mut attr: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = content.chars();
    while let Some(c) = rest.next() {
        match c {
            '"' | '\'' => {
                while let Some(x) = rest.next().filter(|x| *x != c) {
                    match x {
                        '\\' => out.extend(rest.next()),
                        x => out.push(x),
                    }
                }
            }
            '/' => out.clear(),
            'a' if rest.as_str().starts_with("ttr(") => {
                let inside: String = rest.by_ref().skip(4).take_while(|x| *x != ')').collect();
                out.extend(attr(inside.trim()));
            }
            // A picture has nothing to say here.
            '(' => rest.by_ref().take_while(|x| *x != ')').for_each(drop),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LivePage, Options};
    use crate::net::Offline;

    fn asked(html: &str) -> Vec<(String, String)> {
        let mut p = LivePage::new(
            "https://example.org/",
            Options::default(),
            Box::new(Offline::new()),
        );
        p.read(html);
        p.end();
        let vm = &mut p.vm;
        let doc = page(vm).doc();
        let class = LocalName::from("ask");
        let dom = &page(vm).dom;
        let all: Vec<_> = { dom.descendants(doc) }
            .filter(|&n| dom.has_attr(n, &class))
            .collect();
        all.into_iter()
            .map(|n| (role(vm, n).to_string(), name(vm, n)))
            .collect()
    }
    fn is(html: &str, role: &str, name: &str) {
        let all = asked(html);
        assert_eq!(all, [(role.to_string(), name.to_string())], "{html}");
    }

    #[test]
    fn a_popover_belongs_together_once_it_is_seen_and_is_nothing_before() {
        is("<div popover ask>a</div>", "none", "");
        is(
            "<div popover ask style='display: block'>a</div>",
            "group",
            "",
        );
        is(
            "<nav popover ask style='display: block'>a</nav>",
            "navigation",
            "",
        );
    }
    #[test]
    fn the_elements_are_in_the_order_in_which_they_are_looked_for() {
        assert!(ELEMENTS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(ELEMENTS.iter().all(|e| has(ROLES, e.1)));
    }
    #[test]
    fn a_control_is_called_what_its_label_says_with_what_is_filled_in() {
        is(
            "<label><input ask type=checkbox> Wake me in <input value=3> hours \
             <span hidden>or not</span></label>",
            "checkbox",
            "Wake me in 3 hours",
        );
        let secret = "<label><input ask type=checkbox> Keep <input type=password value=x></label>";
        is(secret, "checkbox", "Keep");
        is("<input ask placeholder=Name>", "textbox", "Name");
        is("<input ask type=submit>", "button", "Submit");
    }
    #[test]
    fn a_hidden_label_counts_where_it_is_named_and_nowhere_else() {
        is(
            "<a ask href=# aria-labelledby='b c'>x</a><p id=b hidden>More <b>of it</b></p>\
             <p id=c>and<i style='display:none'> no</i> on</p>",
            "link",
            "More of it and on",
        );
        is(
            "<button ask>Go <b aria-hidden=true>away</b><p>now</p></button>",
            "button",
            "Go now",
        );
    }
    #[test]
    fn a_word_for_what_it_is_counts_where_it_can_be_true() {
        is("<p ask role='nothing tab'>x", "tab", "x");
        is("<button ask role=none>x</button>", "button", "x");
        is("<section ask>x</section>", "generic", "");
        is("<section ask title=y>x</section>", "region", "y");
        is("<img ask alt=''>", "none", "");
        is("<table><tr><th ask>x<td>y</table>", "rowheader", "x");
    }
    #[test]
    fn what_styles_add_is_read_as_they_say() {
        is(
            "<style>a::before { content: '\\2605' / 'New ' } a::after { content: '!' }</style>\
             <a ask href=#>book</a>",
            "link",
            "New book!",
        );
    }
    #[test]
    fn what_another_element_owns_is_named_there_and_no_longer_where_it_stands() {
        is(
            "<p role=heading ask>Slow <b id=x>car</b></p><p aria-owns=x>The</p>",
            "heading",
            "Slow",
        );
        is(
            "<p role=heading ask>Slow <b id=x>car</b></p><p hidden aria-owns=x>The</p>",
            "heading",
            "Slow car",
        );
        is(
            "<a href=# ask aria-owns=x>Home</a><div hidden><b id=x>away</b></div>",
            "link",
            "Home",
        );
    }
    #[test]
    fn a_custom_element_says_what_it_is_unless_an_attribute_does() {
        let made = "<script>customElements.define('x-y', class extends HTMLElement { \
            constructor() { super(); const i = this.attachInternals(); \
            i.role = 'switch'; i.ariaLabel = 'Light' } })</script>";
        is(&format!("{made}<x-y ask></x-y>"), "switch", "Light");
        let told = format!("{made}<x-y ask role=button aria-label=Lamp></x-y>");
        is(&told, "button", "Lamp");
    }
    #[test]
    fn a_label_that_names_a_host_is_that_of_the_element_inside() {
        is(
            "<span id=h><template shadowrootmode=open shadowrootreferencetarget=x>no \
             <i id=x>yes</i></template></span><button ask aria-labelledby=h>Go</button>",
            "button",
            "yes",
        );
    }
    #[test]
    fn names_that_lead_in_circles_come_to_an_end() {
        is(
            "<div ask id=a role=button aria-owns=b aria-labelledby='a b'>one\
             <div id=b role=button aria-owns=a aria-labelledby='b a'>two</div></div>",
            "button",
            "one two two two",
        );
        let deep = "<b>".repeat(3000) + "x";
        assert_eq!(asked(&format!("<button ask>{deep}")).len(), 1);
    }
}

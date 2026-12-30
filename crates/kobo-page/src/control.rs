//! What a control of the page is, for a program that lets its owner fill it in
//! with a keyboard, a calendar or a list of its own.
//!
//! The program asks by the number of the element that was tapped. What comes
//! back says all it needs to draw something of its own; what was entered there
//! goes back with [`crate::fill`].

use crate::choice;
use crate::focus;
use crate::forms::{self, Limits, Type};
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, Data, LocalName, NodeId, Text};
use kobo_js::Vm;
use std::any::Any;
use std::collections::HashSet;
use std::fmt;

/// What may be entered in a control, and with what it is best entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One line of text.
    Line(Keys),
    /// One line that nobody else is to read.
    Secret(Keys),
    /// Lines of text in a field.
    Lines,
    /// A part of the page that is written in itself.
    Editor,
    Date,
    Month,
    Week,
    Time,
    DateTime,
    /// A number somewhere between two others.
    Range,
    Color,
    /// One of several options, or some of them.
    Choice {
        several: bool,
    },
    File,
}
/// The keys that a page wants for a line of text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keys {
    #[default]
    Text,
    /// Digits, and what else is part of a number.
    Number,
    Phone,
    Email,
    Address,
    Search,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The number of the option, for [`crate::fill::Entry::Checked`].
    pub node: u32,
    pub label: String,
    /// The heading that a page has put above it and others.
    pub group: Option<String>,
    pub chosen: bool,
    pub disabled: bool,
}
/// Something that a page thinks may be meant for a field. It goes there with
/// [`crate::fill::Entry::Suggested`], and anything else may be typed as well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub value: String,
    /// What is said of it, when that is something else.
    pub label: Option<String>,
}
impl Suggestion {
    /// Whether it is still meant once this much has been typed.
    pub fn goes_with(&self, typed: &str) -> bool {
        let typed = typed.trim().to_lowercase();
        let has = |t: &str| t.to_lowercase().contains(&typed);
        typed.is_empty() || has(&self.value) || self.label.as_deref().is_some_and(has)
    }
}
#[derive(Clone, PartialEq)]
pub struct Control {
    pub node: u32,
    pub kind: Kind,
    /// What it says now, in the words that the page is sent.
    pub value: String,
    /// What the page calls it. Empty when it does not say.
    pub label: String,
    /// What the page writes in it while it is empty.
    pub hint: String,
    /// In milliseconds for a day or a time, months for a month.
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    /// How many UTF-16 units it takes at most.
    pub longest: Option<usize>,
    /// Whether a file field takes more than one, and which kinds it asks for, as
    /// in `image/*` and `.pdf`. None are named when it takes any.
    pub several: bool,
    pub accepts: Vec<String>,
    pub options: Vec<Choice>,
    /// What the page suggests for it, in the order of the page.
    pub suggestions: Vec<Suggestion>,
    /// Shown, but not to be changed by hand.
    pub read_only: bool,
    /// The field of the same form that is filled in after it.
    pub next: Option<u32>,
    /// What the page wants the Return key to say: `next`, `send`, `search`...
    pub enter: Option<String>,
}
// What somebody has filled in is not for a line that is written down.
impl fmt::Debug for Control {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Control")
            .field("node", &self.node)
            .field("kind", &self.kind)
            .field("label", &self.label)
            .field("read_only", &self.read_only)
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}
// A password is not to lie about in memory that others get next.
impl Drop for Control {
    fn drop(&mut self) {
        if matches!(self.kind, Kind::Secret(_)) {
            wipe(&mut self.value);
        }
    }
}
/// Writes over a text before it is given back. Whether a compiler leaves out
/// what nobody reads any more is not in our hands, so this is an effort and
/// not a promise.
pub fn wipe(text: &mut String) {
    let mut bytes = std::mem::take(text).into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

/// The control with this node, or `None` when it is none that takes anything
/// but a tap. A label stands for the control that it is for.
pub fn describe(vm: &mut Vm, n: NodeId) -> Option<Control> {
    let p = page(vm);
    let n = match p.dom.is_html(n, &local_name!("label")) {
        true => forms::controlled(&p.dom, n)?,
        false => n,
    };
    if forms::is_disabled(&p.dom, n) {
        return None;
    }
    let mut kind = kind(p, n)?;
    if let Kind::Line(keys) = kind {
        // Dots are shown in place of what is typed there.
        let hides = crate::css::cascade::named(vm, (n, 0), "-webkit-text-security");
        if !matches!(&*hides, "" | "none") {
            kind = Kind::Secret(keys);
        }
    }
    let p = page(vm);
    let dom = &p.dom;
    let attr = |name: &str| {
        let t = dom.attr(n, &LocalName::from(name))?;
        Some(choice::collapse(t).to_str())
    };
    let is_input = forms::is_input(dom, n);
    let ty = forms::input_type(dom, n);
    let limits = (is_input && ty.is_numeric()).then(|| Limits::of(dom, n, ty));
    let read_only = match kind {
        Kind::Editor => false,
        Kind::Lines => dom.has_attr(n, &local_name!("readonly")),
        _ => is_input && ty.can_be_read_only() && dom.has_attr(n, &local_name!("readonly")),
    };
    let longest = attr("maxlength").and_then(|m| m.parse().ok());
    let several = dom.has_attr(n, &local_name!("multiple"));
    let accepts = attr("accept").unwrap_or_default().to_ascii_lowercase();
    let accepts = accepts.split(',').map(|a| a.trim().to_owned());
    let accepts = accepts.filter(|a| !a.is_empty()).collect();
    let enter = enter_hint(p, n);
    let value = match kind {
        Kind::Editor => written(p, n),
        Kind::Choice { .. } => String::new(),
        Kind::File => String::new(),
        _ => crate::field::shown(p, n).to_str(),
    };
    let hint = attr("placeholder").unwrap_or_default();
    let label = label(p, n);
    let suggestions = suggestions(&p.dom, n);
    let options = options(vm, n);
    let value = match kind {
        Kind::File => file_names(vm, n).join(", "),
        _ => value,
    };
    Some(Control {
        node: n.raw(),
        kind,
        value,
        label,
        hint,
        min: limits.and_then(|l| l.min),
        max: limits.and_then(|l| l.max),
        step: limits.and_then(|l| l.step),
        longest,
        several,
        accepts,
        options,
        suggestions,
        read_only,
        next: next(vm, n).map(NodeId::raw),
        enter,
    })
}
/// The on-screen keyboard can offer Search for a multi-line query box.
/// Ordinary Return in a textarea still starts a new line. A field named q
/// on its own is not enough to turn an answer into a form submission.
pub(crate) fn enter_hint(p: &Page, n: NodeId) -> Option<String> {
    let attr = |id, name: &str| {
        let value = p.dom.attr(id, &LocalName::from(name))?;
        Some(choice::collapse(value).to_str().to_ascii_lowercase())
    };
    if let Some(hint) = attr(n, "enterkeyhint").filter(|hint| !hint.is_empty()) {
        return Some(hint);
    }
    if !p.dom.is_html(n, &local_name!("textarea"))
        && !(forms::is_input(&p.dom, n)
            && matches!(forms::input_type(&p.dom, n), Type::Search | Type::Text))
    {
        return None;
    }
    let search = attr(n, "role").as_deref() == Some("searchbox")
        || attr(n, "inputmode").as_deref() == Some("search")
        || (attr(n, "name").as_deref() == Some("q")
            && forms::owner(p, n).is_some_and(|form| {
                attr(form, "role").as_deref() == Some("search")
                    || (matches!(attr(form, "method").as_deref(), None | Some("get"))
                        && attr(form, "action").is_some_and(|a| {
                            let path = a.split(['?', '#']).next().unwrap_or_default();
                            path.trim_end_matches('/').rsplit('/').next() == Some("search")
                        }))
            }));
    search.then(|| "search".to_owned())
}

/// What the files of a field are called.
fn file_names(vm: &mut Vm, n: NodeId) -> Vec<String> {
    let files = forms::files_of(vm, n).and_then(|v| crate::blob::files_in(vm, v));
    let names = files.unwrap_or_default().into_iter().filter_map(|f| {
        let (name, _) = crate::blob::contents(vm, f)?.file?;
        Some(name.to_str().to_string())
    });
    names.collect()
}
/// Fields that have held a password. A page that lets its reader see what they
/// have typed makes a field for text of one, and it is as secret as before.
#[derive(Default)]
struct Secrets(HashSet<NodeId>);
impl Part for Secrets {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.0.retain(|&n| !gone(n));
    }
}
/// Remembers that a password was typed into this field, if it is one for that.
pub(crate) fn note_secret(p: &mut Page, n: NodeId) {
    if matches!(kind(p, n), Some(Kind::Secret(_))) {
        p.part::<Secrets>().0.insert(n);
    }
}
/// Whether what is in a field must not leave the page, not even for a copy of
/// it that Browse keeps.
pub fn is_secret(p: &Page, n: NodeId) -> bool {
    let says = p.dom.attr(n, &LocalName::from("autocomplete"));
    matches!(kind(p, n), Some(Kind::Secret(_)))
        || p.part_ref::<Secrets>().is_some_and(|s| s.0.contains(&n))
        || says.is_some_and(|t| {
            let words = t.to_str().to_ascii_lowercase();
            words.split_whitespace().any(|w| w.ends_with("-password"))
        })
}
pub fn kind(p: &Page, n: NodeId) -> Option<Kind> {
    if choice::is_select(&p.dom, n) {
        let several = p.dom.has_attr(n, &local_name!("multiple"));
        return Some(Kind::Choice { several });
    }
    if crate::field::is_area(p, n) {
        return Some(Kind::Lines);
    }
    if !forms::is_input(&p.dom, n) {
        return (focus::editing_host(p, n) == Some(n)).then_some(Kind::Editor);
    }
    let ty = forms::input_type(&p.dom, n);
    Some(match ty {
        Type::Password => Kind::Secret(keys(p, n, Keys::Text)),
        Type::Text => Kind::Line(keys(p, n, Keys::Text)),
        Type::Search => Kind::Line(keys(p, n, Keys::Search)),
        Type::Email => Kind::Line(keys(p, n, Keys::Email)),
        Type::Url => Kind::Line(keys(p, n, Keys::Address)),
        Type::Tel => Kind::Line(keys(p, n, Keys::Phone)),
        Type::Number => Kind::Line(keys(p, n, Keys::Number)),
        Type::Date => Kind::Date,
        Type::Month => Kind::Month,
        Type::Week => Kind::Week,
        Type::Time => Kind::Time,
        Type::DateTime => Kind::DateTime,
        Type::Range => Kind::Range,
        Type::Color => Kind::Color,
        Type::File => Kind::File,
        _ => return None,
    })
}
/// The keys that `inputmode` asks for, or those that go with the kind.
fn keys(p: &Page, n: NodeId, usual: Keys) -> Keys {
    let mode = p.dom.attr(n, &LocalName::from("inputmode"));
    match mode
        .map(|m| m.to_str().trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("numeric" | "decimal") => Keys::Number,
        Some("tel") => Keys::Phone,
        Some("email") => Keys::Email,
        Some("url") => Keys::Address,
        Some("search") => Keys::Search,
        Some("text") => Keys::Text,
        _ => usual,
    }
}
/// What somebody who sees the page would call a control.
fn label(p: &Page, n: NodeId) -> String {
    let dom = &p.dom;
    let attr = |name: &str| {
        let t = dom.attr(n, &LocalName::from(name))?;
        Some(choice::collapse(t).to_str()).filter(|t| !t.is_empty())
    };
    let by = attr("aria-labelledby").map(|ids| {
        let root = dom.root(n);
        let found = ids.split(' ').filter_map(|id| dom.by_id(root, &id.into()));
        let texts: Vec<String> = found.map(|l| words(p, l)).collect();
        texts.join(" ")
    });
    let of_labels = || {
        let texts = forms::labels_of(p, n).into_iter().map(|l| words(p, l));
        { texts }.find(|t| !t.is_empty())
    };
    by.filter(|t| !t.is_empty())
        .or_else(|| attr("aria-label"))
        .or_else(of_labels)
        .or_else(|| attr("placeholder"))
        .or_else(|| attr("title"))
        .unwrap_or_default()
}
/// The text of a label without that of the controls inside it.
fn words(p: &Page, label: NodeId) -> String {
    let dom = &p.dom;
    let mut all = Text::new();
    let mut at = dom.first(label);
    while let Some(n) = at {
        let unread = dom.is_element(n)
            && (forms::is_labelable(dom, n)
                || dom.is_html(n, &local_name!("script"))
                || dom.is_html(n, &local_name!("style")));
        if unread {
            at = dom.after(n, label);
            continue;
        }
        if let Data::Text(text) = &dom.node(n).data {
            all.push(text);
            all.push_str(" ");
        }
        at = dom.following(n, label);
    }
    choice::collapse(&all).to_str()
}
fn suggestions(dom: &kobo_dom::Dom, n: NodeId) -> Vec<Suggestion> {
    /// Nobody looks through more of them, and pages have lists of all towns.
    const MOST: usize = 1000;
    let Some(list) = forms::list_of(dom, n) else {
        return Vec::new();
    };
    let all = dom.descendants(list);
    let all = all.filter(|&o| dom.is_html(o, &local_name!("option")));
    let all = all.filter(|&o| !dom.has_attr(o, &local_name!("disabled")));
    let one = |o: NodeId| {
        let label = choice::label_of(dom, o).to_str();
        let value = match dom.attr(o, &local_name!("value")) {
            Some(v) => v.to_str(),
            None => label.clone(),
        };
        let label = Some(label).filter(|l| !l.is_empty() && *l != value);
        (!value.is_empty()).then_some(Suggestion { value, label })
    };
    all.filter_map(one).take(MOST).collect()
}
fn options(vm: &mut Vm, n: NodeId) -> Vec<Choice> {
    if !choice::is_select(&page(vm).dom, n) {
        return Vec::new();
    }
    let hidden = crate::listed::hidden(vm, n);
    let p = page(vm);
    let all = choice::options_of(&p.dom, n);
    all.into_iter()
        .filter(|o| !hidden.contains(o))
        .map(|o| {
            let dom = &p.dom;
            let above = dom
                .ancestors(o)
                .take_while(|&a| a != n)
                .find(|&a| dom.is_html(a, &local_name!("optgroup")));
            let group = above.and_then(|g| dom.attr(g, &local_name!("label")));
            Choice {
                node: o.raw(),
                label: choice::label_of(dom, o).to_str(),
                group: group.map(|t| choice::collapse(t).to_str()),
                chosen: choice::is_selected(p, o),
                disabled: choice::is_disabled(&p.dom, o),
            }
        })
        .collect()
}
/// The field after this one in its form that somebody would fill in next. One
/// that Tab does not reach is left out: pages put such fields where nobody sees
/// them, for those who fill in everything.
fn next(vm: &mut Vm, n: NodeId) -> Option<NodeId> {
    let p = page(vm);
    let form = forms::owner(p, n)?;
    let all = forms::controls_of(p, form);
    let after = all.iter().position(|&c| c == n)? + 1;
    let after: Vec<NodeId> = all[after..].to_vec();
    after.into_iter().find(|&c| {
        let p = page(vm);
        let typed = matches!(
            kind(p, c),
            Some(Kind::Line(_) | Kind::Secret(_) | Kind::Lines)
        );
        typed
            && !forms::is_disabled(&p.dom, c)
            && !p.dom.has_attr(c, &local_name!("readonly"))
            && focus::tab_index(p, c).is_none_or(|i| i >= 0)
            && focus::is_shown(p, c)
            && focus::is_styled_to_show(vm, c)
    })
}
/// The field that typing goes into now, whichever frame it is in. A script may
/// have moved there when something else was tapped.
pub fn typed_in(vm: &mut Vm) -> Option<NodeId> {
    let r = match focus::windows::current(page(vm)) {
        Some(frame) => crate::frame::ensure(vm, frame)?,
        None => crate::windows::MAIN,
    };
    let p = page(vm);
    let n = focus::in_realm(p, r)?;
    crate::ui::takes_text(p, n).then_some(n)
}

// ---- Parts of the page that are written in ----

/// The text of such a part, a line for each of its paragraphs.
pub fn written(p: &Page, host: NodeId) -> String {
    let dom = &p.dom;
    let mut out = String::new();
    // Whether the next text begins a new line.
    let mut due = false;
    let mut block = host;
    let mut at = dom.first(host);
    while let Some(n) = at {
        if dom.is_html(n, &local_name!("br")) {
            // The last one of a paragraph only gives it its height.
            let last = dom.following(n, crate::editing::block_of(dom, n, host));
            if last.is_some() {
                out.push('\n');
            }
        } else if let Data::Text(text) = &dom.node(n).data {
            let text = text.to_str();
            let own = crate::editing::block_of(dom, n, host);
            if own != block {
                due |= !out.is_empty();
                block = own;
            }
            if !text.trim_matches(['\n', '\u{feff}', '\u{200b}']).is_empty() {
                if std::mem::take(&mut due) {
                    out.push('\n');
                }
                out.push_str(&text.replace('\u{a0}', " "));
            }
        }
        at = dom.following(n, host);
    }
    out
}

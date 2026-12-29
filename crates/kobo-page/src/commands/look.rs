//! What marked text looks like: bold, a color, a link. A command says what it
//! is to look like, and the elements around the text are parted, changed or
//! added until it does, while the text beside it stays as it was.

use super::work::{Kid, Want, Work, DEEP};
use crate::css::color::{parse, Around, Color, Rgba, BLACK};
use crate::css::decl::{Block, Holds};
use kobo_dom::range::Point;
use kobo_dom::{local_name, LocalName, NodeId, Text};

/// Something about the look of a text that has a command of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Bold,
    Italic,
    Underline,
    Strike,
    Sub,
    Sup,
    Font,
    Size,
    Color,
    Back,
    Link,
}
use Look::{Back, Bold, Color as Ink, Font, Italic, Link, Size, Strike, Sub, Sup, Underline};

/// What nodes looked like by the elements around them.
pub type Values = Vec<(NodeId, Look, Option<String>)>;

/// The sizes `<font size>` knows, 1 to 7, and what they are in pixels.
const SIZES: [(&str, f64); 7] = [
    ("x-small", 10.0),
    ("small", 13.0),
    ("medium", 16.0),
    ("large", 18.0),
    ("x-large", 24.0),
    ("xx-large", 32.0),
    ("xxx-large", 48.0),
];
/// The size a person means by `4`, `+1` or `-2`.
pub fn size_word(v: &str) -> Option<&'static str> {
    let v = v.trim();
    let (mode, digits) = match v.as_bytes().first()? {
        b'+' => (1, &v[1..]),
        b'-' => (-1, &v[1..]),
        _ => (0, v),
    };
    digits.parse::<f64>().ok().filter(|n| n.is_finite())?;
    let whole: String = digits.chars().take_while(char::is_ascii_digit).collect();
    // So many digits are more than seven in any case.
    let n: i64 = whole
        .parse()
        .unwrap_or(if whole.is_empty() { 0 } else { 99 });
    let n = match mode {
        1 => n + 3,
        -1 => 3 - n,
        _ => n,
    };
    SIZES.get(n.clamp(1, 7) as usize - 1).map(|s| s.0)
}
/// The number `<font size>` has for a size in pixels, or for one of its words.
pub fn size_number(v: &str) -> Option<usize> {
    if let Some(i) = SIZES.iter().position(|s| s.0 == v) {
        return Some(i + 1);
    }
    let px = crate::css::compute::pixels(v)?;
    let above = |i: usize| (SIZES[i].1 + SIZES[i + 1].1) / 2.0;
    Some((0..6).find(|&i| px.floor() < above(i)).unwrap_or(6) + 1)
}

fn color(v: &str) -> Option<Rgba> {
    let around = Around {
        current: BLACK,
        dark: false,
    };
    match parse(v)? {
        Color::Word("currentcolor") => None,
        c => c.resolve(&around),
    }
}
/// A color as a command takes it, or `None` when it is not one. Old pages
/// leave out the `#`.
pub fn color_of(v: &str) -> Option<String> {
    let v = v.trim();
    if color(v).is_some() {
        return Some(v.into());
    }
    let v = format!("#{v}");
    color(&v).is_some().then_some(v)
}
/// The same in the spelling a page is told it in.
pub fn shown_color(v: &str) -> String {
    color(v).map_or(v.into(), |c| c.write())
}
fn is_clear(v: &str) -> bool {
    color(v).is_some_and(|c| c.write() == "transparent" || c.write().ends_with(", 0)"))
}
/// `#rrggbb`, for a color that needs nothing more.
fn hex(v: &str) -> Option<String> {
    let c = color(v)?.write();
    let inner = c.strip_prefix("rgb(")?.strip_suffix(')')?;
    let n: Vec<u8> = inner
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    let &[r, g, b] = n.as_slice() else {
        return None;
    };
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

impl Look {
    /// In the order in which the standard goes through them.
    pub const RECORDED: [Look; 9] = [Sub, Bold, Font, Size, Ink, Back, Italic, Strike, Underline];
    pub const STATES: [Look; 6] = [Bold, Italic, Strike, Sub, Sup, Underline];

    fn property(self) -> Option<&'static str> {
        Some(match self {
            Bold => "font-weight",
            Italic => "font-style",
            Font => "font-family",
            Size => "font-size",
            Ink => "color",
            Back => "background-color",
            Underline | Strike | Sub | Sup | Link => return None,
        })
    }
    /// Whether text with this value has the look that the command switches on.
    pub fn is_on(self, v: Option<&str>) -> bool {
        let Some(v) = v else { return false };
        match self {
            Bold => match v.parse::<f64>() {
                Ok(n) => n >= 600.0,
                Err(_) => matches!(v, "bold" | "bolder"),
            },
            Italic => v.starts_with("italic") || v.starts_with("oblique"),
            Underline => v == "underline",
            Strike => v == "line-through",
            Sub => v == "subscript",
            Sup => v == "superscript",
            _ => false,
        }
    }
    /// The value that switches it on, for the ones that are on or off.
    fn on(self) -> Option<&'static str> {
        Some(match self {
            Bold => "bold",
            Italic => "italic",
            Underline => "underline",
            Strike => "line-through",
            Sub => "subscript",
            Sup => "superscript",
            _ => return None,
        })
    }
    pub fn same(self, a: Option<&str>, b: Option<&str>) -> bool {
        let (Some(a), Some(b)) = (a, b) else {
            return a == b;
        };
        if a == b {
            return true;
        }
        match self {
            Bold => {
                let number = |v: &str| match v {
                    "bold" => "700".to_string(),
                    "normal" => "400".to_string(),
                    v => v.to_string(),
                };
                number(a) == number(b)
            }
            Ink | Back => match (color(a), color(b)) {
                (Some(a), Some(b)) => a.write() == b.write(),
                (None, None) => true,
                _ => false,
            },
            Font => {
                let bare = |v: &str| v.replace(['"', '\''], "").replace(", ", ",");
                bare(a) == bare(b)
            }
            _ => false,
        }
    }
    /// The same, and a size by its word is the same as that size in pixels.
    pub fn alike(self, a: Option<&str>, b: Option<&str>) -> bool {
        if self.same(a, b) {
            return true;
        }
        let px = |v: &str| {
            let word = SIZES.iter().find(|s| s.0 == v).map(|s| s.1);
            word.or_else(|| crate::css::compute::pixels(v))
        };
        self == Size && a.and_then(px).is_some() && a.and_then(px) == b.and_then(px)
    }
}

impl Work<'_> {
    // ---- Styles written on an element ----

    fn style(&mut self, n: NodeId) -> Option<Block> {
        let b = crate::css::style::inline_block(self.vm, n)?;
        let b = b.borrow().clone();
        Some(b)
    }
    fn styled(&mut self, n: NodeId, name: &str) -> Option<String> {
        self.style(n)
            .map(|b| b.value(name))
            .filter(|v| !v.is_empty())
    }
    /// Sets a property on an element, or takes it away. An attribute that says
    /// nothing any more goes too.
    pub fn set_style(&mut self, n: NodeId, name: &str, value: Option<&str>) {
        let old = self.style(n);
        let mut b = old.clone().unwrap_or_else(|| Block::new(Holds::Properties));
        let changed = match value {
            Some(v) => b.set(name, v, false),
            None => b.remove(name),
        };
        let style = local_name!("style");
        if b.list().is_empty() {
            if old.is_some() && changed {
                self.dom().remove_attr(n, &style);
            }
        } else if changed {
            let text = Text::from(&*b.text());
            self.dom().set_attr(n, style, text);
        }
    }
    fn attribute(&mut self, n: NodeId, name: &str) -> Option<String> {
        let name = LocalName::from(name);
        self.dom().attr(n, &name).map(Text::to_str)
    }
    /// The names of the attributes an element has.
    fn attributes(&mut self, n: NodeId) -> Vec<String> {
        let e = self.dom().element(n);
        e.map(|e| e.attrs.iter().map(|a| a.name.local.to_string()).collect())
            .unwrap_or_default()
    }

    // ---- What there is ----

    /// The value of the line through or under a text, with what else it says.
    fn drawn(&mut self, n: NodeId) -> Option<String> {
        let b = self.style(n)?;
        let v = b.value("text-decoration-line");
        (!v.is_empty()).then_some(v)
    }
    /// What an element says of a look by itself.
    pub fn said(&mut self, n: NodeId, look: Look) -> Option<String> {
        match look {
            Link => {
                return if self.is(n, &["a"]) {
                    self.attribute(n, "href")
                } else {
                    None
                }
            }
            Sub | Sup => {
                return if self.is(n, &["sup"]) {
                    Some("superscript".into())
                } else if self.is(n, &["sub"]) {
                    Some("subscript".into())
                } else {
                    None
                }
            }
            Strike | Underline => {
                let on = look.on()?;
                if let Some(v) = self.drawn(n) {
                    return v.contains(on).then(|| on.into());
                }
                let tags: &[&str] = if look == Strike {
                    &["s", "strike", "del"]
                } else {
                    &["u"]
                };
                return self.is(n, tags).then(|| on.into());
            }
            Back if &*self.css(n, "display") != "inline" => return None,
            _ => {}
        }
        let property = look.property()?;
        if let Some(v) = self.styled(n, property) {
            return Some(v);
        }
        if self.is(n, &["font"]) {
            let hints = crate::css::hints::of(crate::page::page(self.vm), n);
            let v = hints.map(|h| h.borrow().value(property));
            if let Some(v) = v.filter(|v| !v.is_empty()) {
                return Some(v);
            }
        }
        match look {
            Bold if self.is(n, &["b", "strong"]) => Some("bold".into()),
            Italic if self.is(n, &["i", "em"]) => Some("italic".into()),
            _ => None,
        }
    }
    /// What a node looks like, with all that is around it.
    pub fn shown(&mut self, n: NodeId, look: Look) -> Option<String> {
        let mut n = n;
        if !self.dom().is_element(n) {
            n = self.dom().parent_element(n)?;
        }
        match look {
            Link => {
                let mut at = Some(n);
                while let Some(a) = at {
                    if let Some(v) = self.said(a, Link) {
                        return Some(v);
                    }
                    at = self.dom().parent_element(a);
                }
                None
            }
            Back => loop {
                let v = self.css(n, "background-color");
                match self.dom().parent_element(n).filter(|_| is_clear(&v)) {
                    Some(p) => n = p,
                    None => return Some(v),
                }
            },
            Sub | Sup => {
                let (mut below, mut above) = (false, false);
                while self.is_inline(n) {
                    below |= self.is(n, &["sub"]);
                    above |= self.is(n, &["sup"]);
                    match self.dom().parent(n) {
                        Some(p) => n = p,
                        None => break,
                    }
                }
                let v = match (below, above) {
                    (true, true) => "mixed",
                    (true, _) => "subscript",
                    (_, true) => "superscript",
                    _ => return None,
                };
                Some(v.into())
            }
            Strike | Underline => {
                let on = look.on()?;
                let mut at = Some(n);
                while let Some(a) = at {
                    if self.css(a, "text-decoration-line").contains(on) {
                        return Some(on.into());
                    }
                    at = self.dom().parent_element(a);
                }
                None
            }
            _ => Some(self.css(n, look.property()?)),
        }
    }

    // ---- What is marked ----

    /// Whether a node lies in the range, with texts at its ends that are cut
    /// by it, and elements all of whose children do.
    fn covers(&mut self, inside: &std::collections::HashSet<NodeId>, n: NodeId) -> bool {
        if inside.contains(&n) {
            return true;
        }
        let (a, b) = self.range.get();
        if self.dom().is_text(n) {
            return a != b
                && ((n == a.0 && a.1 != self.dom().length(n) && (b.0 != n || b.1 > a.1))
                    || (n == b.0 && b.1 != 0 && a.0 != n));
        }
        false
    }
    /// All nodes the range covers, in the order of the page.
    fn covered(&mut self) -> Vec<NodeId> {
        if self.is_caret() {
            return Vec::new();
        }
        let range = self.range.get();
        let whole = self.contained(range, false, &mut |_, _| true);
        let mut inside: std::collections::HashSet<NodeId> = whole.into_iter().collect();
        // From the ends outwards: what is around them may be covered as well.
        for (n, i) in [range.0, range.1] {
            if self.covers(&inside, n) {
                inside.insert(n);
            }
            let cut = self.dom().is_text(n);
            let len = self.dom().length(n);
            let is_start = (n, i) == range.0;
            // Only part of the text is marked, so no element around it is.
            if cut && i != if is_start { 0 } else { len } {
                continue;
            }
            let mut at = if cut { self.dom().parent(n) } else { Some(n) };
            while let Some(e) = at.filter(|e| !inside.contains(e)) {
                let children = self.children(e);
                if children.is_empty() || !children.iter().all(|c| inside.contains(c)) {
                    break;
                }
                // An end within a text further in than its edge cuts this.
                let (a, b) = range;
                let dom = self.dom();
                let holds = |p: Point| dom.is_text(p.0) && dom.contains(e, p.0);
                if (holds(a) && a.1 != 0) || (holds(b) && b.1 != dom.length(b.0)) {
                    break;
                }
                inside.insert(e);
                at = self.dom().parent(e);
            }
        }
        let mut all: Vec<NodeId> = inside.into_iter().collect();
        self.dom().sort(&mut all, |n| *n);
        all
    }
    /// The texts, pictures and breaks that are marked and seen.
    pub fn marked_things(&mut self, texts_only: bool) -> Vec<NodeId> {
        let mut all = self.covered();
        all.retain(|&n| self.is_thing_to_format(n, texts_only));
        all
    }
    fn is_thing_to_format(&mut self, n: NodeId, texts_only: bool) -> bool {
        (self.dom().is_text(n) || (!texts_only && self.is(n, &["img", "br"])))
            && self.editable(n)
            && self.is_seen(n)
    }
    fn first_thing(&mut self) -> Option<NodeId> {
        self.marked_things(false).first().copied()
    }

    // ---- What a page asks ----

    pub fn is_look_on(&mut self, look: Look) -> bool {
        if let Some(on) = self.wanted_state(look) {
            return on;
        }
        let all = self.marked_things(false);
        let all = if all.is_empty() {
            vec![self.start().0]
        } else {
            all
        };
        all.into_iter().all(|n| {
            let v = self.shown(n, look);
            look.is_on(v.as_deref())
        })
    }
    pub fn is_look_mixed(&mut self, look: Look) -> bool {
        let texts_only = look == Back;
        let all = self.marked_things(texts_only);
        let values: Vec<_> = all.into_iter().map(|n| self.shown(n, look)).collect();
        if matches!(look, Sub | Sup) && values.iter().any(|v| v.as_deref() == Some("mixed")) {
            return true;
        }
        if look.on().is_some() {
            let on = values.iter().filter(|v| look.is_on(v.as_deref())).count();
            return on > 0 && on < values.len();
        }
        values.windows(2).any(|w| w[0] != w[1])
    }
    pub fn look_value(&mut self, look: Look) -> String {
        let v = match self.wanted_value(look) {
            Some(v) => Some(v),
            None => {
                let n = self.first_thing().unwrap_or(self.start().0);
                self.shown(n, look)
            }
        };
        let v = v.unwrap_or_default();
        if look == Size {
            return size_number(&v).map_or(String::new(), |n| n.to_string());
        }
        v
    }

    // ---- What the next letter will look like ----

    fn wanted(&mut self, look: Look) -> Option<Want> {
        let now = self.range.get();
        let w = self.writing();
        if w.at != Some(now) {
            return None;
        }
        w.wanted.iter().find(|x| x.0 == look).map(|x| x.1.clone())
    }
    pub fn wanted_state(&mut self, look: Look) -> Option<bool> {
        match self.wanted(look)? {
            Want::State(b) => Some(b),
            Want::Value(_) => None,
        }
    }
    pub fn wanted_value(&mut self, look: Look) -> Option<String> {
        match self.wanted(look)? {
            Want::Value(v) => Some(v),
            Want::State(_) => None,
        }
    }
    fn want(&mut self, look: Look, want: Option<Want>) {
        let now = self.range.get();
        let w = self.writing();
        if w.at != Some(now) {
            w.wanted.clear();
            w.at = Some(now);
        }
        w.wanted.retain(|x| x.0 != look);
        w.wanted.extend(want.map(|x| (look, x)));
    }
    pub fn all_wanted(&mut self) -> Vec<(Look, Want)> {
        let now = self.range.get();
        let w = self.writing();
        if w.at == Some(now) {
            w.wanted.clone()
        } else {
            Vec::new()
        }
    }
    /// What the marked text looks like, to give the same to what is written in
    /// its place.
    pub fn look_of_marked(&mut self) -> Vec<(Look, Want)> {
        let Some(n) = self.first_thing() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(v) = self.shown(n, Link) {
            out.push((Link, Want::Value(v)));
        }
        for look in Look::STATES {
            let v = self.shown(n, look);
            out.push((look, Want::State(look.is_on(v.as_deref()))));
        }
        for look in [Font, Ink, Back, Size] {
            if let Some(v) = self.shown(n, look) {
                out.push((look, Want::Value(v)));
            }
        }
        out
    }
    /// Gives marked text the looks in a list, or else the next letter.
    pub fn give(&mut self, wants: &[(Look, Want)]) {
        if self.first_thing().is_none() {
            for (look, want) in wants {
                self.want(*look, Some(want.clone()));
            }
            return;
        }
        for (look, want) in wants {
            match want {
                Want::State(on) => {
                    if self.is_look_on(*look) != *on {
                        self.toggle(*look);
                    }
                }
                Want::Value(v) => {
                    let Some(n) = self.first_thing() else { return };
                    let now = self.wanted_value(*look).or_else(|| self.shown(n, *look));
                    if !look.alike(now.as_deref(), Some(v)) {
                        let v = match look {
                            Size => match size_number(v) {
                                Some(n) => SIZES[n - 1].0.to_string(),
                                None => continue,
                            },
                            _ => v.clone(),
                        };
                        self.set_look(*look, Some(&v));
                    }
                }
            }
        }
    }

    // ---- The elements around a text ----

    /// An element that is there only for the look of what is in it.
    fn is_plain_look(&mut self, n: NodeId) -> bool {
        const NAMES: &[&str] = &[
            "a", "b", "em", "font", "i", "s", "span", "strike", "strong", "sub", "sup", "u",
        ];
        if !self.is(n, NAMES) {
            return false;
        }
        let all = self.attributes(n);
        let one = match all.as_slice() {
            [] => return true,
            [one] => one.clone(),
            _ => return false,
        };
        match &*one {
            "href" => return self.is(n, &["a"]),
            "color" | "face" | "size" => return self.is(n, &["font"]),
            "style" => {}
            _ => return false,
        }
        let Some(b) = self.style(n) else { return false };
        let only = |name: &str| {
            let mut c = b.clone();
            c.remove(name) && c.list().is_empty()
        };
        if b.list().is_empty() {
            return true;
        }
        if only("text-decoration") {
            let line = b.value("text-decoration-line");
            return self.is(n, &["a", "font", "s", "span", "strike", "u"])
                && matches!(&*line, "line-through" | "underline" | "overline" | "none");
        }
        (only("font-weight") && self.is(n, &["b", "strong"]))
            || (only("font-style") && self.is(n, &["i", "em"]))
            || (b.list().len() == 1 && self.is(n, &["a", "font", "span"]))
    }
    /// An element that is there for a look and could have more than one.
    fn is_look(&mut self, n: NodeId) -> bool {
        let allowed: &[&str] = if self.is(n, &["font"]) {
            &["style", "color", "face", "size"]
        } else if self.is(n, &["a"]) {
            &["style", "href"]
        } else if self.is(
            n,
            &["b", "em", "i", "s", "span", "strong", "sub", "sup", "u"],
        ) {
            &["style"]
        } else {
            return false;
        };
        self.attributes(n).iter().all(|a| allowed.contains(&&**a))
    }
    /// Turns `<u><b>x</b></u>` into `<b><u>x</u></b>`, so that the `b` can be
    /// made longer.
    fn turn_out(&mut self, n: NodeId, look: Look, value: &str) {
        let mut at = n;
        for _ in 0..DEEP {
            if !self.is_look(at) {
                break;
            }
            let children = self.children(at);
            let [only] = children.as_slice() else { break };
            if !self.is_look(*only) {
                break;
            }
            if self.is_plain_look(at) && look.same(self.said(at, look).as_deref(), Some(value)) {
                break;
            }
            at = *only;
        }
        if at == n
            || !self.is_plain_look(at)
            || !look.same(self.said(at, look).as_deref(), Some(value))
            || !look.alike(self.shown(at, look).as_deref(), Some(value))
        {
            return;
        }
        let (Some(inner), Some(outer)) = (self.dom().parent(at), self.dom().parent(n)) else {
            return;
        };
        for c in self.children(at) {
            self.put(c, inner, Some(at));
        }
        let next = self.dom().next(n);
        self.dom().insert(at, outer, next);
        self.put_last(n, at);
    }
    /// What the nodes look like by what is around them, to give it back after
    /// they were moved.
    pub fn record(&mut self, nodes: &[NodeId]) -> Values {
        let mut out = Vec::new();
        for &n in nodes {
            for look in Look::RECORDED {
                let by = self.sayer(n, look);
                let v = by.and_then(|a| self.said(a, look));
                out.push((n, look, v));
            }
        }
        out
    }
    /// The innermost element around a node, or itself, that says something of
    /// a look.
    fn sayer(&mut self, n: NodeId, look: Look) -> Option<NodeId> {
        let mut at = if self.dom().is_element(n) {
            Some(n)
        } else {
            self.dom().parent_element(n)
        };
        while let Some(a) = at {
            if self.said(a, look).is_some() {
                return Some(a);
            }
            at = self.dom().parent_element(a);
        }
        None
    }
    pub fn restore(&mut self, values: &Values) {
        for (n, look, value) in values {
            let by = self.sayer(*n, *look);
            match (by, value) {
                (Some(_), None) => self.push_down(*n, *look, None),
                (Some(a), Some(v)) => {
                    if !look.same(self.said(a, *look).as_deref(), Some(v)) {
                        self.force(*n, *look, Some(v), 0);
                    }
                }
                (None, Some(v)) => self.force(*n, *look, Some(v), 0),
                (None, None) => {}
            }
        }
    }
    /// Takes away what an element says of a look. Gives the nodes that were in
    /// it when it is gone, or what it has become.
    pub fn clear_look(&mut self, n: NodeId, look: Look) -> Vec<NodeId> {
        if !self.editable(n) || self.said(n, look).is_none() {
            return Vec::new();
        }
        if self.is_plain_look(n) {
            let all = self.children(n);
            if let Some(p) = self.dom().parent(n) {
                for &c in &all {
                    self.put(c, p, Some(n));
                }
                self.remove(n);
            }
            return all;
        }
        if matches!(look, Strike | Underline) {
            if let (Some(v), Some(on)) = (self.drawn(n), look.on()) {
                let rest: Vec<&str> = v.split_whitespace().filter(|w| *w != on).collect();
                let rest = rest.join(" ");
                if rest.is_empty() {
                    self.set_style(n, "text-decoration", None);
                } else if rest != v {
                    self.set_style(n, "text-decoration-line", Some(&rest));
                }
            }
        }
        if let Some(p) = look.property() {
            self.set_style(n, p, None);
        }
        let gone = match look {
            Ink => Some("color"),
            Font => Some("face"),
            Size => Some("size"),
            _ => None,
        };
        if let Some(name) = gone {
            if self.is(n, &["font"]) {
                self.dom().remove_attr(n, &LocalName::from(name));
            }
        }
        if look == Link && self.is(n, &["a"]) {
            self.dom().remove_attr(n, &local_name!("href"));
        }
        if self.said(n, look).is_none() {
            return Vec::new();
        }
        vec![self.rename(n, "span")]
    }
    /// Takes a look off the elements around a node and gives it to all the
    /// other nodes in them.
    pub fn push_down(&mut self, n: NodeId, look: Look, value: Option<&str>) {
        let Some(up) = self.dom().parent_element(n) else {
            return;
        };
        if look.alike(self.shown(n, look).as_deref(), value) {
            return;
        }
        let mut around = Vec::new();
        let mut at = Some(up);
        while let Some(a) = at {
            if !self.editable(a) || look.alike(self.shown(a, look).as_deref(), value) {
                break;
            }
            around.push(a);
            at = self.dom().parent_element(a);
        }
        let Some(&top) = around.last() else { return };
        let mut spread = self.said(top, look);
        if spread.is_none() && value.is_some() {
            return;
        }
        let outer = self.dom().parent(top);
        let outside = outer.and_then(|p| self.shown(p, look));
        if value.is_some() && !look.alike(outside.as_deref(), value) {
            return;
        }
        while let Some(a) = around.pop() {
            let said = self.said(a, look);
            let children = self.children(a);
            if said.is_some() {
                spread = said;
                self.clear_look(a, look);
            }
            for c in children {
                if c == n || around.last() == Some(&c) {
                    continue;
                }
                if self.dom().is_element(c) {
                    let own = self.said(c, look);
                    if own.is_some() && !look.same(own.as_deref(), spread.as_deref()) {
                        continue;
                    }
                }
                self.force(c, look, spread.as_deref(), 0);
            }
        }
    }
    /// Makes a node look some way whatever is around it.
    pub fn force(&mut self, n: NodeId, look: Look, value: Option<&str>, deep: u32) {
        let (Some(v), Some(_)) = (value, self.dom().parent(n)) else {
            return;
        };
        if deep > DEEP {
            return;
        }
        let in_line = self.goes_into(n, "span");
        if in_line {
            let near = [self.dom().prev(n), self.dom().next(n)];
            for x in near.into_iter().flatten() {
                self.turn_out(x, look, v);
            }
            self.wrap(
                &[n],
                &mut |w, s| {
                    w.is_plain_look(s)
                        && look.same(w.said(s, look).as_deref(), value)
                        && look.alike(w.shown(s, look).as_deref(), value)
                },
                &mut |_| None,
            );
        }
        if self.is_unseen(n) || look.alike(self.shown(n, look).as_deref(), value) {
            return;
        }
        if !in_line {
            return self.force_children(n, look, v, deep);
        }
        let Some(parent) = self.dom().parent(n) else {
            return;
        };
        let new = self.make_look(n, look, v);
        self.dom().insert(new, parent, Some(n));
        if !look.alike(self.shown(new, look).as_deref(), value) {
            if let Some(p) = look.property() {
                self.set_style(new, p, value);
            }
        }
        if matches!(look, Strike | Underline) && self.shown(new, look).as_deref() != look.on() {
            self.set_style(new, "text-decoration", value);
        }
        self.put_last(n, new);
        if self.dom().is_element(n) && !look.alike(self.shown(n, look).as_deref(), value) {
            self.put(n, parent, Some(new));
            self.remove(new);
            self.force_children(n, look, v, deep);
        }
    }
    fn force_children(&mut self, n: NodeId, look: Look, v: &str, deep: u32) {
        for c in self.children(n) {
            if self.dom().is_element(c) {
                let own = self.said(c, look);
                if own.is_some() && !look.same(own.as_deref(), Some(v)) {
                    continue;
                }
            }
            self.force(c, look, Some(v), deep + 1);
        }
    }
    /// An element that has a look, for `n` to go into.
    fn make_look(&mut self, n: NodeId, look: Look, v: &str) -> NodeId {
        let set = |w: &mut Self, name: &str, value: &str| {
            let e = w.make(if look == Link { "a" } else { "font" });
            w.dom()
                .set_attr(e, LocalName::from(name), Text::from(value));
            e
        };
        if !self.writing().by_css {
            let tag = match look {
                Bold => "b",
                Italic => "i",
                Strike => "s",
                Underline => "u",
                _ => "",
            };
            if look.on() == Some(v) && !tag.is_empty() {
                return self.make(tag);
            }
            if look == Ink {
                if let Some(h) = hex(v) {
                    return set(self, "color", &h);
                }
            }
            if look == Font {
                return set(self, "face", v);
            }
        }
        match (look, v) {
            (Link, _) => {
                // A link does not go into a link.
                let mut at = self.dom().parent(n);
                while let Some(a) = at {
                    let a = if self.is(a, &["a"]) && self.editable(a) {
                        self.rename(a, "span")
                    } else {
                        a
                    };
                    at = self.dom().parent(a);
                }
                set(self, "href", v)
            }
            (Size, _) if !self.writing().by_css || v == "xxx-large" => match size_number(v) {
                Some(i) if SIZES[i - 1].0 == v => set(self, "size", &i.to_string()),
                _ => self.make("span"),
            },
            (Sub | Sup, "subscript") => self.make("sub"),
            (Sub | Sup, "superscript") => self.make("sup"),
            _ => self.make("span"),
        }
    }
    /// The ends of what is marked become ends of texts.
    fn cut_ends(&mut self) {
        let (a, b) = self.range.get();
        let len = |w: &mut Self, n: NodeId| w.dom().length(n);
        if self.dom().is_text(a.0) && self.editable(a.0) && a.1 != 0 && a.1 != len(self, a.0) {
            if let Ok(rest) = self.dom().split_text(a.0, a.1) {
                let b = if b.0 == a.0 {
                    (rest, b.1 - a.1)
                } else {
                    self.end()
                };
                self.range.set(((rest, 0), b));
            }
        }
        let b = self.end();
        if self.dom().is_text(b.0) && self.editable(b.0) && b.1 != 0 && b.1 != len(self, b.0) {
            let a = self.start();
            if self.dom().split_text(b.0, b.1).is_ok() {
                self.range.set((a, b));
            }
        }
    }
    /// Makes all that is marked look some way, or the next letter when nothing
    /// is marked. No value takes the look away.
    pub fn set_look(&mut self, look: Look, value: Option<&str>) {
        if self.first_thing().is_none() {
            let want = if look.on().is_some() {
                Some(Want::State(look.is_on(value)))
            } else {
                value.map(|v| Want::Value(v.into()))
            };
            self.want(look, want);
            match look {
                Sub => self.want(Sup, None),
                Sup => self.want(Sub, None),
                _ => {}
            }
            return;
        }
        self.cut_ends();
        let mut all = self.covered();
        all.retain(|&n| self.dom().is_element(n) && self.editable(n));
        for n in all {
            self.clear_look(n, look);
        }
        let mut all = self.covered();
        all.retain(|&n| self.editable(n));
        for n in all {
            self.push_down(n, look, value);
            if self.goes_into(n, "span") {
                self.force(n, look, value, 0);
            }
        }
    }
    /// Switches a look on, or off when all that is marked has it.
    pub fn toggle(&mut self, look: Look) {
        let on = self.is_look_on(look);
        match look {
            Sub | Sup => {
                self.set_look(look, None);
                if !on {
                    self.set_look(look, look.on());
                }
            }
            Bold | Italic if on => self.set_look(look, Some("normal")),
            _ => self.set_look(look, look.on().filter(|_| !on)),
        }
    }

    // ---- Links and plain text ----

    /// The links around or in what is marked.
    fn links(&mut self) -> Vec<NodeId> {
        let range = self.range.get();
        let is_link = |w: &mut Self, n: NodeId| w.said(n, Link).is_some();
        let mut all = Vec::new();
        for (n, _) in [range.0, range.1] {
            let around: Vec<NodeId> = {
                let dom = self.dom();
                std::iter::once(n).chain(dom.ancestors(n)).collect()
            };
            for a in around {
                if is_link(self, a) && !all.contains(&a) {
                    all.push(a);
                }
            }
        }
        all.extend(self.contained(range, false, &mut |w, n| is_link(w, n)));
        all
    }
    pub fn link(&mut self, to: &str) -> bool {
        if to.is_empty() {
            return false;
        }
        for n in self.covered() {
            let mut at = self.dom().parent(n);
            while let Some(a) = at.filter(|&a| self.editable(a)) {
                if self.said(a, Link).is_some_and(|v| v != to) {
                    self.dom().set_attr(a, local_name!("href"), Text::from(to));
                }
                at = self.dom().parent(a);
            }
        }
        self.set_look(Link, Some(to));
        true
    }
    pub fn unlink(&mut self) {
        for a in self.links() {
            self.clear_look(a, Link);
        }
    }
    /// Takes away all that makes marked text look otherwise.
    pub fn plain(&mut self) {
        const NAMES: &[&str] = &[
            "abbr", "acronym", "b", "bdi", "bdo", "big", "blink", "cite", "code", "dfn", "em",
            "font", "i", "ins", "kbd", "mark", "nobr", "q", "s", "samp", "small", "span", "strike",
            "strong", "sub", "sup", "tt", "u", "var",
        ];
        let is_one = |w: &mut Self, n: NodeId| w.is(n, NAMES) && w.editable(n);
        for n in self.covered() {
            if !is_one(self, n) {
                continue;
            }
            if let Some(p) = self.dom().parent(n) {
                for c in self.children(n) {
                    self.put(c, p, Some(n));
                }
                self.remove(n);
            }
        }
        self.cut_ends();
        for n in self.covered() {
            if !self.editable(n) {
                continue;
            }
            while let Some(p) = self.dom().parent(n) {
                if !is_one(self, p) || !self.same_host(p, n) {
                    break;
                }
                self.split_parent(&[n]);
            }
        }
        for look in [Sub, Bold, Font, Size, Ink, Back, Italic, Strike, Underline] {
            self.set_look(look, None);
        }
    }

    /// The style a page sets with a command, or `false` when it is not one.
    pub fn set_value(&mut self, look: Look, value: &str) -> bool {
        let v = match look {
            Size => size_word(value).map(ToString::to_string),
            Ink | Back => color_of(value),
            _ => Some(value.to_string()),
        };
        match v {
            Some(v) => {
                self.set_look(look, Some(&v));
                true
            }
            None => false,
        }
    }
    /// Whether a paragraph could stand in the host.
    pub fn takes_paragraphs(&mut self, n: NodeId) -> bool {
        self.may_hold(n, &Kid::Tag(LocalName::from("p")))
    }
}

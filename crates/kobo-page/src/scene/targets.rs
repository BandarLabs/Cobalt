//! What a finger can press, and where.
//!
//! Pages seldom say it plainly: besides links and controls, anything may
//! listen for a tap. What an element says of itself and whether a script
//! listens at it both count. A page that listens at its root for everything
//! gives no sign but the hand it shows over what can be pressed.

use super::boxes::{common, Frame};
use super::skin::{get, P};
use super::Painter;
use crate::css;
use crate::flow::Source;
use crate::forms::{self, Type};
use crate::page::page;
use kobo_dom::{LocalName, NodeId};
use kobo_flow::style::Position;
use kobo_flow::{Id, PAGE};
use kobo_js::Vm;
use kobo_paint::scene::{Cover, Rect, Target, TargetKind};

/// What pressing an element would do, if anything.
pub fn kind(vm: &mut Vm, n: NodeId) -> Option<TargetKind> {
    let p = page(vm);
    let local = p.dom.local(n)?.clone();
    let has = |name: &str| p.dom.has_attr(n, &LocalName::from(name));
    let usable = |k: TargetKind| (!forms::is_disabled(&p.dom, n)).then_some(k);
    match &*local {
        "a" | "area" if has("href") => return Some(TargetKind::Link),
        "option" if crate::picker::is_reached(p, n) => return Some(TargetKind::Press),
        "html" | "body" | "form" | "option" => return None,
        "button" | "summary" => return usable(TargetKind::Press),
        "textarea" => return usable(TargetKind::Entry),
        "audio" | "video" if crate::media::is_pressed(p, n) => return Some(TargetKind::Press),
        // The page itself shows what there is to choose from.
        "select" if crate::picker::has_own(p, n) => return usable(TargetKind::Press),
        "select" => return usable(TargetKind::Choice),
        "input" => {
            return match forms::input_type(&p.dom, n) {
                Type::Hidden => None,
                Type::Checkbox
                | Type::Radio
                | Type::Submit
                | Type::Reset
                | Type::Button
                | Type::Image => usable(TargetKind::Press),
                Type::Range
                | Type::Color
                | Type::File
                | Type::Date
                | Type::Month
                | Type::Week
                | Type::Time
                | Type::DateTime => usable(TargetKind::Choice),
                _ => usable(TargetKind::Entry),
            }
        }
        "label" => {
            // Its text presses the control it is for.
            let c = forms::controlled(&p.dom, n)?;
            return (!forms::is_disabled(&p.dom, c)).then_some(TargetKind::Press);
        }
        _ => {}
    }
    let role = p.dom.attr(n, &LocalName::from("role"));
    let role = role.map(|r| r.to_str().trim().to_ascii_lowercase());
    const PRESSED: &[&str] = &[
        "button",
        "link",
        "tab",
        "menuitem",
        "menuitemradio",
        "menuitemcheckbox",
        "option",
        "switch",
        "checkbox",
        "radio",
        "treeitem",
    ];
    if role.is_some_and(|r| PRESSED.contains(&&*r)) || has("onclick") {
        return Some(TargetKind::Press);
    }
    if has("contenteditable") && crate::focus::editing_host(p, n) == Some(n) {
        return Some(TargetKind::Entry);
    }
    // Everything is around something that listens on pages that listen at the
    // outermost box of their own.
    if crate::event::listens(vm, n, "click") && css::has_pointer_cursor(vm, n) {
        return Some(TargetKind::Press);
    }
    let up = page(vm).dom.parent(n);
    let hand = css::has_pointer_cursor(vm, n);
    if hand && !up.is_some_and(|u| css::has_pointer_cursor(vm, u)) {
        return Some(TargetKind::Press);
    }
    None
}

impl Painter<'_, '_> {
    /// The nearest element around a box, itself included, that can be pressed.
    fn pressed(&mut self, id: Id) -> Option<(NodeId, TargetKind)> {
        let mut way = Vec::new();
        let mut i = id;
        let mut found = loop {
            if i == PAGE {
                break None;
            }
            if let Some(t) = self.taps.get(&i) {
                break *t;
            }
            way.push(i);
            i = self.d.parent(i);
        };
        while let Some(i) = way.pop() {
            if let Some(Source::Element(n)) = self.d.source(i) {
                if let Some(k) = kind(self.vm, n) {
                    found = Some((n, k));
                }
            }
            if let Some(Source::Part(n, i)) = self.d.source(i) {
                if i > crate::boxes::markers::GROUP {
                    found = Some((n, TargetKind::Press));
                }
            }
            self.taps.insert(i, found);
        }
        found
    }
    pub(super) fn target(&mut self, id: Id, frames: &[Frame]) {
        let Some((n, kind)) = self.pressed(id) else {
            return;
        };
        // What is in it is found by its own boxes: those of a link may be
        // larger than the link itself.
        for f in frames {
            self.add_target(n, kind, f.border);
        }
    }
    pub(super) fn text_target(&mut self, id: Id, r: Rect) {
        if let Some((n, kind)) = self.pressed(id) {
            self.add_target(n, kind, r);
        }
    }
    /// What is taken out of the text and laid over the page keeps taps from
    /// whatever is beneath it.
    pub(super) fn cover(&mut self, id: Id, frames: &[Frame]) {
        let position = self.d.look(id).position;
        let lies_over = matches!(position, Position::Absolute | Position::Fixed);
        if !lies_over || !self.skin(id).visible {
            return;
        }
        let key = self.d.key(self.vm, id);
        if key.is_some_and(|k| &*get(self.vm, k, P::PointerEvents) == "none") {
            return;
        }
        for f in frames {
            let rect = self.in_sight(f.border);
            self.add_cover(rect, self.targets.len() as u32);
        }
    }
    pub(super) fn add_cover(&mut self, rect: Rect, over: u32) {
        // Nothing that could be pressed is as small as that.
        if over > 0 && rect.size.iter().all(|x| *x > 8.0) {
            self.covers.push(Cover {
                rect,
                fixed: self.on == 1,
                over,
            });
        }
    }
    /// What the clips in force leave of a place.
    pub(super) fn in_sight(&self, rect: Rect) -> Rect {
        let clips = self.open.iter();
        clips.fold(rect, |r, c| {
            common(r, self.clips[*c as usize - 1].shape.rect)
        })
    }
    fn add_target(&mut self, n: NodeId, kind: TargetKind, rect: Rect) {
        let rect = self.in_sight(rect);
        if rect.size.iter().any(|x| *x <= 0.0) {
            return;
        }
        let fixed = self.on == 1;
        if let Some(last) = self.targets.last() {
            let same = last.node == n.raw() && last.fixed == fixed && last.stick == self.stick;
            if same && super::boxes::holds(last.rect, rect) {
                return;
            }
            // Of a link with very many lines a few together are one place.
            let lines = if same { self.lines_of_target + 1 } else { 0 };
            self.lines_of_target = lines;
            let last = self.targets.last_mut().expect("it was there just now");
            if lines > 1000 && last.rect.size[1] < 200.0 && last.rect.size[0] < 2000.0 {
                last.rect = super::boxes::around(last.rect, rect);
                return;
            }
        }
        self.targets.push(Target {
            rect,
            node: n.raw(),
            kind,
            fixed,
            stick: self.stick,
        });
    }
    /// Whether the text of an element can be typed into, for its caret.
    pub(super) fn is_focused(&mut self, n: NodeId) -> bool {
        crate::focus::focused(page(self.vm)) == Some(n)
    }
}

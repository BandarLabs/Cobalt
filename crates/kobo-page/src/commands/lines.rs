//! Two lines that become one when what divides them is taken away.

use super::work::{Work, DEEP};
use crate::css::props;
use kobo_dom::range::{Point, Take};
use kobo_dom::{local_name, NodeId, Text};

/// Whether white space of an element is kept, and whether its lines wrap.
type Spacing = (String, String);

/// The word a style uses for it.
fn word(s: &Spacing) -> &'static str {
    match (&*s.0, &*s.1) {
        ("preserve", "nowrap") => "pre",
        ("preserve", _) => "pre-wrap",
        ("preserve-breaks", _) => "pre-line",
        ("break-spaces", _) => "break-spaces",
        (_, "nowrap") => "nowrap",
        _ => "normal",
    }
}

impl Work<'_> {
    /// Makes the line at the beginning of `last` go on in the line at the end
    /// of `first`. What follows in `last` stays there.
    pub fn join_blocks(&mut self, first: NodeId, last: NodeId) {
        let children = self.children(first);
        if let [only] = children.as_slice() {
            if self.is_prop(*only) {
                self.remove(*only);
            }
        }
        let within = self.dom().contains(first, last);
        let outside = !within && self.dom().contains(last, first);
        // The child of one block that the other is in.
        let (top, inner) = if within { (first, last) } else { (last, first) };
        let mut at = inner;
        if within || outside {
            while let Some(p) = self.dom().parent(at).filter(|&p| p != top) {
                at = p;
            }
        }
        if within {
            let i = self.dom().index_of(at);
            self.caret((first, i));
            if self.dom().first(last).is_none() {
                self.drop_joined(first, last);
                return;
            }
        } else {
            let len = self.dom().length(first);
            self.caret((first, len));
        }
        let from = if outside {
            self.dom().next(at)
        } else {
            self.dom().first(last)
        };
        let line = self.first_line(last, from);
        let spaced: Vec<Spacing> = line.iter().map(|&n| self.spacing(n)).collect();
        // What an element such as `pre` does by itself stays with it.
        let keep = self.is_spaced(first) || self.is_spaced(last);
        let values = self.record(&line);
        if within {
            for _ in 0..DEEP {
                let up = line.first().and_then(|&n| self.dom().parent(n));
                if up == Some(first) || !up.is_some_and(|p| self.editable(p)) {
                    break;
                }
                self.split_parent(&line);
            }
            let before = match line.first() {
                Some(&n) => self.dom().prev(n),
                None => self.dom().prev(at),
            };
            if let Some(br) = before.filter(|_| !line.is_empty()) {
                if self.is_br(br) && self.editable(br) {
                    self.remove(br);
                }
            }
        } else {
            self.drop_last_break(first, line.first().copied());
            for &n in &line {
                self.put_last(n, first);
            }
        }
        if !outside {
            self.drop_hollow(last, first);
        }
        self.join_lists(first);
        self.restore(&values);
        if keep {
            self.keep_spacing(&line, &spaced);
        }
        if !self.has_seen_child(first) && self.is_block(first) {
            let inner = self.innermost(first);
            self.add_break(inner, None);
        }
        self.drop_idle_breaks_at_end(first);
        // The caret is in the last line and not behind what holds it open.
        let (n, i) = self.start();
        if n == first && i > 0 && i == self.dom().length(n) && self.is_caret() {
            let last = self.dom().child_at(n, i - 1);
            if last.is_some_and(|b| self.is_bare_break(b)) {
                self.caret((n, i - 1));
            }
        }
    }
    /// An empty element goes, with whatever held only it.
    fn drop_hollow(&mut self, n: NodeId, keep: NodeId) {
        let mut at = n;
        while !self.has_content(at) && self.editable(at) && !self.dom().contains(at, keep) {
            let Some(p) = self.dom().parent(at) else {
                return;
            };
            self.remove(at);
            at = p;
        }
    }
    /// White space between blocks is nothing.
    fn has_content(&mut self, n: NodeId) -> bool {
        let children = self.children(n);
        children.into_iter().any(|c| {
            let dom = self.dom();
            !dom.is_text(c) || dom.length(c) > 0 && self.is_seen(c)
        })
    }
    fn spacing(&mut self, n: NodeId) -> Spacing {
        let n = if self.dom().is_text(n) {
            self.dom().parent(n).unwrap_or(n)
        } else {
            n
        };
        (
            self.css(n, "white-space-collapse"),
            self.css(n, "text-wrap-mode"),
        )
    }
    /// Whether the page itself says how white space is to be shown here.
    fn is_spaced(&mut self, n: NodeId) -> bool {
        let all = [
            props::id("white-space-collapse"),
            props::id("text-wrap-mode"),
        ];
        let host = self.host;
        let mut at = Some(n);
        while let Some(e) = at {
            // Reading a value brings the styles up to date.
            let _ = self.css(e, "white-space-collapse");
            if crate::css::cascade::is_authored(self.vm, (e, 0), &all) {
                return true;
            }
            at = self.dom().parent(e).filter(|_| e != host);
        }
        false
    }
    /// White space that showed in the line a text came from shows in its new
    /// one.
    fn keep_spacing(&mut self, line: &[NodeId], spaced: &[Spacing]) {
        let mut open: Option<(NodeId, &Spacing)> = None;
        for (&n, had) in line.iter().zip(spaced) {
            if !self.dom().node(n).connected {
                open = None;
            } else if self.spacing(n) == *had {
                // Said by a rule, which may not hold in another place.
                let up = self.dom().parent(n).unwrap_or(n);
                if self.dom().is_element(n) && self.spacing(up) != *had {
                    self.set_style(n, "white-space", Some(word(had)));
                }
                open = None;
            } else if self.dom().is_element(n) {
                self.set_style(n, "white-space", Some(word(had)));
                open = None;
            } else if let Some((span, _)) = open.filter(|o| o.1 == had) {
                self.put_last(n, span);
            } else if self.dom().is_text(n) && self.dom().length(n) > 0 {
                let Some(up) = self.dom().parent(n) else {
                    continue;
                };
                let span = self.make("span");
                self.set_style(span, "white-space", Some(word(had)));
                self.put(span, up, Some(n));
                self.put_last(n, span);
                open = Some((span, had));
            }
        }
    }
    /// The nodes that make up the line which begins at `from`, a child of
    /// `block`. What ended the line is taken away, and an element that the line
    /// ends within is cut in two there.
    fn first_line(&mut self, block: NodeId, from: Option<NodeId>) -> Vec<NodeId> {
        let Some(from) = from else {
            return Vec::new();
        };
        let mut end: Option<(Point, bool)> = None;
        let mut top = Some(from);
        'line: while let Some(t) = top {
            let below: Vec<NodeId> = self.dom().descendants(t).collect();
            for n in std::iter::once(t).chain(below) {
                let place = self.place_of(n, false);
                if self.is_br(n) {
                    end = place.map(|p| (p, true));
                    break 'line;
                }
                if !self.is_inline(n) {
                    end = place.map(|p| (p, false));
                    break 'line;
                }
                if let Some(i) = self.sign_in(n) {
                    end = Some(((n, i), true));
                    break 'line;
                }
            }
            top = self.dom().next(t);
        }
        let mut line = Vec::new();
        let Some((end, sign)) = end else {
            let mut next = Some(from);
            while let Some(n) = next {
                line.push(n);
                next = self.dom().next(n);
            }
            return line;
        };
        let start = (block, self.dom().index_of(from));
        let ended = sign.then(|| self.dom().child_at(end.0, end.1).unwrap_or(end.0));
        if self.before(start, end) {
            let Ok(taken) = self.dom().take_contents(start, end, Take::Out) else {
                return line;
            };
            for (_, copy, whole) in taken.copies {
                if !whole && self.dom().is_element(copy) {
                    // One name for one element.
                    self.dom().remove_attr(copy, &local_name!("id"));
                }
            }
            line = self.children(taken.fragment);
            let next = self.dom().child_at(start.0, start.1);
            self.dom().insert(taken.fragment, block, next);
        }
        if let Some(n) = ended {
            let up = self.dom().parent(n);
            if self.dom().is_text(n) {
                let _ = self.dom().replace_data(n, 0, 1, &Text::new());
                if self.dom().length(n) == 0 {
                    self.remove(n);
                }
            } else {
                self.remove(n);
            }
            if let Some(up) = up.filter(|&up| up != block) {
                self.drop_hollow(up, block);
            }
        }
        line
    }
    /// Where a sign in a text ends a line.
    fn sign_in(&mut self, n: NodeId) -> Option<u32> {
        let i = self
            .dom()
            .char_data(n)?
            .units()
            .position(|u| u == u16::from(b'\n'))?;
        let kept = self.dom().is_text(n)
            && matches!(
                &*self.css(n, "white-space-collapse"),
                "preserve" | "break-spaces" | "preserve-breaks"
            );
        kept.then_some(i as u32)
    }
}

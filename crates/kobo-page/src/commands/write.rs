//! Commands that put something into a text or take something out of it.

use super::work::{Kid, Work};
use kobo_dom::range::{Point, Take};
use kobo_dom::{local_name, LocalName, NodeId, Text};

const HARD: u16 = 0xA0;
const SOFT: u16 = 0x20;

/// How marked text is taken away.
#[derive(Clone, Copy)]
pub struct Erase {
    /// The lines at both ends become one.
    pub join: bool,
    /// Elements such as `b` go with the last thing in them. They stay when
    /// something is about to be written there.
    pub strip: bool,
    /// The caret goes to the front of it.
    pub forward: bool,
}
impl Default for Erase {
    fn default() -> Erase {
        Erase {
            join: true,
            strip: true,
            forward: false,
        }
    }
}

/// So many spaces that all of them show, and that a line can still be broken
/// at some of them. At the edge of a line a common space would not show.
fn spaces(n: usize, at_start: bool, at_end: bool) -> Vec<u16> {
    match (n, at_start || at_end) {
        (0, _) => return Vec::new(),
        (1, false) => return vec![SOFT],
        (1, true) => return vec![HARD],
        _ => {}
    }
    let pair = if at_start { [HARD, SOFT] } else { [SOFT, HARD] };
    let mut out = Vec::with_capacity(n);
    let mut n = n;
    while n > 3 {
        out.extend(pair);
        n -= 2;
    }
    out.extend(match (n, at_start, at_end) {
        (3, false, false) => &[SOFT, HARD, SOFT][..],
        (3, true, false) => &[HARD, HARD, SOFT],
        (3, false, true) => &[SOFT, HARD, HARD],
        (3, true, true) => &[HARD, SOFT, HARD],
        (_, _, false) => &[HARD, SOFT],
        (_, false, true) => &[SOFT, HARD],
        (_, true, true) => &[HARD, HARD],
    });
    out
}
fn is_gap(u: u16) -> bool {
    u == SOFT || u == HARD
}

impl Work<'_> {
    // ---- Spaces ----

    /// The unit of a text on one side of a place, if it is one that spaces are
    /// evened out in.
    fn gap_at(&mut self, (n, i): Point, back: bool) -> Option<u16> {
        if !self.dom().is_text(n) {
            return None;
        }
        let i = if back { i.checked_sub(1)? } else { i } as usize;
        let u = self.dom().char_data(n).filter(|t| i < t.len())?.at(i);
        let kept = is_gap(u) && {
            let breaks = self.css(n, "white-space-collapse") == "break-spaces";
            breaks || self.keeps_space(n)
        };
        (is_gap(u) && !kept).then_some(u)
    }
    /// Makes the spaces around a place show as many as there are. With `fix`,
    /// those that do not show are taken away.
    pub fn even_spaces(&mut self, p: Point, fix: bool) {
        if !self.open(p.0) {
            return;
        }
        let mut start = p;
        loop {
            let before = start
                .1
                .checked_sub(1)
                .and_then(|i| self.dom().child_at(start.0, i));
            if let Some(c) = before.filter(|&c| self.same_host(c, start.0)) {
                start = (c, self.dom().length(c));
            } else if start.1 == 0 {
                let up = self.place_of(start.0, false);
                match up.filter(|u| self.same_host(u.0, start.0)) {
                    Some(u) if !self.begins_line(start.0) => start = u,
                    _ => break,
                }
            } else if self.gap_at(start, true).is_some() {
                start.1 -= 1;
            } else {
                break;
            }
        }
        let mut end = start;
        let mut count = 0_usize;
        let at_start = start.1 == 0 && self.begins_line(start.0);
        let mut lost = at_start;
        loop {
            let len = self.dom().length(end.0);
            let next = self.dom().child_at(end.0, end.1);
            if let Some(c) = next.filter(|&c| self.same_host(c, end.0)) {
                end = (c, 0);
            } else if end.1 >= len {
                let up = self.place_of(end.0, true);
                match up.filter(|u| self.same_host(u.0, end.0)) {
                    // White space may be all that the line still has.
                    Some(u) if !self.is_border(u) => end = u,
                    _ => break,
                }
            } else if let Some(u) = self.gap_at(end, false) {
                if fix && lost && u == SOFT {
                    let _ = self.dom().replace_data(end.0, end.1, 1, &Text::new());
                    continue;
                }
                lost = u == SOFT;
                end.1 += 1;
                count += 1;
            } else {
                break;
            }
        }
        if fix {
            while self.before(start, end) {
                let before = end
                    .1
                    .checked_sub(1)
                    .and_then(|i| self.dom().child_at(end.0, i));
                if let Some(c) = before.filter(|&c| self.same_host(c, end.0)) {
                    end = (c, self.dom().length(c));
                } else if end.1 == 0 {
                    let up = self.place_of(end.0, false);
                    match up.filter(|u| self.same_host(u.0, end.0)) {
                        Some(u) => end = u,
                        None => break,
                    }
                } else if end.1 == self.dom().length(end.0)
                    && self.gap_at(end, true) == Some(SOFT)
                    && self.ends_line(end.0)
                {
                    end.1 -= 1;
                    count = count.saturating_sub(1);
                    let _ = self.dom().replace_data(end.0, end.1, 1, &Text::new());
                } else {
                    break;
                }
            }
        }
        if count == 0 {
            return;
        }
        // What is not text may go, and the space would be the last thing then.
        let next = self.dom().child_at(end.0, end.1);
        let at_end = next.is_some_and(|c| self.is_island(c) || self.is_br(c) || self.is_block(c))
            || end.1 == self.dom().length(end.0) && self.ends_line(end.0);
        let mut new = spaces(count, at_start, at_end).into_iter();
        while self.before(start, end) {
            if let Some(c) = self.dom().child_at(start.0, start.1) {
                start = (c, 0);
                continue;
            }
            let here = self
                .dom()
                .char_data(start.0)
                .filter(|t| (start.1 as usize) < t.len())
                .map(|t| t.at(start.1 as usize));
            let Some(here) = here else {
                match self.place_of(start.0, true) {
                    Some(p) => start = p,
                    None => break,
                }
                continue;
            };
            let Some(want) = new.next() else { break };
            if want != here && is_gap(here) {
                // Put in first and taken out then, so that a caret beside the
                // space stays where it is.
                let t = Text::from_units(vec![want]);
                let _ = self.dom().replace_data(start.0, start.1, 0, &t);
                let _ = self
                    .dom()
                    .replace_data(start.0, start.1 + 1, 1, &Text::new());
            }
            start.1 += 1;
        }
    }

    // ---- Taking away ----

    /// The block at an end of what is marked, when lines may be joined there.
    fn line_block(&mut self, n: NodeId) -> Option<NodeId> {
        let mut b = n;
        while let Some(p) = self.dom().parent(b) {
            if !self.is_inline(b) || !self.same_host(p, b) {
                break;
            }
            b = p;
        }
        let is_host = self.host_of(b) == Some(b);
        let span = Kid::Tag(LocalName::from("span"));
        let fits = (self.is_block(b) || is_host) && self.may_hold(b, &span);
        (fits && !self.is(b, &["td", "th"])).then_some(b)
    }
    /// Whether a place in a text is where one of its lines begins, in a text
    /// whose line ends are kept.
    fn begins_kept_line(&mut self, (n, i): Point) -> bool {
        if !self.dom().is_text(n) {
            return false;
        }
        let says = self.css(n, "white-space-collapse");
        if !matches!(&*says, "preserve" | "preserve-breaks" | "break-spaces") {
            return false;
        }
        match i.checked_sub(1) {
            Some(i) => {
                let t = self.dom().char_data(n);
                t.is_some_and(|t| (i as usize) < t.len() && t.at(i as usize) == 10)
            }
            None => {
                let block = self.block_of(n);
                self.dom().first(block) == Some(n)
            }
        }
    }
    /// Takes away what is marked.
    pub fn erase(&mut self, how: Erase) {
        let start = self.start();
        let whole_lines = self.begins_kept_line(start);
        self.even_spaces(start, true);
        let end = self.end();
        self.even_spaces(end, true);
        let (start, end) = self.range.get();
        let mut start = self.last_same(start);
        let mut end = self.first_same(end);
        if !self.before(start, end) {
            self.to_end(how.forward);
            return;
        }
        if self.dom().is_text(start.0) && start.1 == 0 {
            start = self.place_of(start.0, false).unwrap_or(start);
        }
        if self.dom().is_text(end.0) && end.1 == self.dom().length(end.0) {
            end = self.place_of(end.0, true).unwrap_or(end);
        }
        self.mark(start, end);
        let first = self.line_block(start.0);
        let last = self.line_block(end.0);
        let looks = self.look_of_marked();
        if start.0 == end.0 && self.dom().is_text(start.0) && self.editable(start.0) {
            let _ = self
                .dom()
                .replace_data(start.0, start.1, end.1 - start.1, &Text::new());
            self.even_spaces(start, false);
            self.to_end(how.forward);
            self.give(&looks);
            return;
        }
        if self.dom().is_text(start.0) && self.editable(start.0) {
            let len = self.dom().length(start.0);
            let _ = self
                .dom()
                .replace_data(start.0, start.1, len - start.1, &Text::new());
        }
        let range = self.range.get();
        let nodes = self.contained(range, true, &mut |w, n| {
            w.may_go(n) && !w.is(n, &["thead", "tbody", "tfoot", "tr", "th", "td"])
        });
        for n in nodes {
            let Some(mut up) = self.dom().parent(n) else {
                continue;
            };
            self.remove(n);
            let block = self.block_of(up);
            // An element within a line needs nothing to hold it open.
            let host = self.host;
            let holds = self.is_block(block) && self.dom().contains(host, block);
            if holds && !self.has_seen_child(block) && self.open(up) {
                self.add_break(up, None);
            }
            let start = self.start().0;
            if how.strip || !self.dom().contains(up, start) {
                while self.dom().length(up) == 0 && self.editable(up) && self.is_inline(up) {
                    let Some(p) = self.dom().parent(up) else {
                        break;
                    };
                    self.remove(up);
                    up = p;
                }
            }
        }
        let end = self.end();
        if self.dom().is_text(end.0) && self.editable(end.0) {
            let _ = self.dom().replace_data(end.0, 0, end.1, &Text::new());
        }
        let start = self.start();
        self.even_spaces(start, false);
        let end = self.end();
        self.even_spaces(end, false);
        let ends = first
            .zip(last)
            .filter(|&(a, b)| how.join && a != b && self.same_host(a, b));
        // Lines in front of a block that go as a whole leave nothing which the
        // first line of that block could be joined to.
        if ends.is_some_and(|(a, b)| whole_lines && self.dom().contains(a, b)) {
            self.to_end(false);
            self.give(&looks);
            return;
        }
        match ends {
            Some((first, last)) => self.join_blocks(first, last),
            None => self.to_end(how.forward),
        }
        self.give(&looks);
    }
    pub fn drop_last_break(&mut self, block: NodeId, next: Option<NodeId>) {
        let goes_on = next.is_some_and(|n| self.is_inline(n));
        if let Some(br) = self.dom().node(block).last.filter(|_| goes_on) {
            if self.is_br(br) {
                self.remove(br);
            }
        }
    }
    /// An empty block goes, with whatever held only it.
    pub fn drop_joined(&mut self, first: NodeId, last: NodeId) {
        let mut last = last;
        while let Some(p) = self.dom().parent(last).filter(|&p| p != first) {
            let alone = self.dom().child_count(p) == 1;
            if !alone || !self.editable(last) {
                break;
            }
            self.remove(last);
            last = p;
        }
        if !self.editable(last) {
            return;
        }
        let near = [self.dom().prev(last), self.dom().next(last)];
        let within = near.iter().all(|n| n.is_some_and(|n| self.is_inline(n)));
        if within && self.is_block(last) {
            if let Some(up) = self.dom().parent(last) {
                self.add_break(up, near[1]);
            }
        }
        self.remove(last);
    }
    /// Two lists that came to stand side by side are one.
    pub fn join_lists(&mut self, n: NodeId) {
        let mut at = Some(n);
        while let Some(a) = at.filter(|&a| self.same_host(a, n)) {
            let next = self.dom().next(a);
            let joins = next.filter(|&b| {
                self.same_host(a, b)
                    && ((self.is(a, &["ol"]) && self.is(b, &["ol"]))
                        || (self.is(a, &["ul"]) && self.is(b, &["ul"])))
            });
            match joins {
                Some(b) => {
                    for c in self.children(b) {
                        self.put_last(c, a);
                    }
                    self.remove(b);
                }
                None => at = self.dom().parent(a),
            }
        }
    }

    /// Takes what is marked away for something that comes in its place.
    fn make_room(&mut self) -> bool {
        self.erase(Erase {
            strip: false,
            ..Erase::default()
        });
        let at = self.start().0;
        self.open(at)
    }
    fn take(&mut self, a: Point, b: Point) {
        self.mark(a, b);
        self.erase(Erase::default());
    }
    /// What the key before the caret does: takes the letter before it away, or
    /// what divides this line from the one above.
    pub fn delete(&mut self) {
        if !self.is_caret() {
            self.erase(Erase::default());
            return;
        }
        let start = self.start();
        self.even_spaces(start, true);
        let (mut n, mut i) = self.start();
        loop {
            let before = i.checked_sub(1).and_then(|i| self.dom().child_at(n, i));
            if i == 0 {
                if let Some(p) = self.dom().prev(n) {
                    if self.editable(p) && self.is_unseen(p) {
                        self.remove(p);
                        continue;
                    }
                }
            }
            if let Some(c) = before {
                if self.editable(c) && self.is_unseen(c) {
                    self.remove(c);
                    i -= 1;
                    continue;
                }
                if self.is_whole(c) {
                    return self.take((n, i - 1), (n, i));
                }
                if self.is(c, &["a"]) && self.editable(c) {
                    // The link goes first, and its text stays.
                    self.unwrap(c);
                    return;
                }
                if !self.is_block(c) && !self.is(c, &["br", "img"]) {
                    n = c;
                    i = self.dom().length(c);
                    continue;
                }
            } else if (i == 0 && self.is_inline(n) || self.is_unseen(n)) && n != self.host {
                match self.place_of(n, false) {
                    Some(p) => (n, i) = p,
                    None => return,
                }
                continue;
            }
            break;
        }
        let before = i.checked_sub(1).and_then(|i| self.dom().child_at(n, i));
        if self.dom().is_text(n) && i > 0 {
            let t = self.dom().char_data(n).cloned().unwrap_or_default();
            let to = crate::editing::char_before(&t, i as usize) as u32;
            return self.take((n, to), (n, i));
        }
        if self.is_block(n) && before.is_some_and(|c| self.is(c, &["br", "hr", "img"])) {
            return self.take((n, i - 1), (n, i));
        }
        if self.is_inline(n) && n != self.host {
            return;
        }
        let is_first = self.dom().prev(n).is_none();
        if self.is_item(n) && is_first && i == 0 && self.editable(n) {
            return self.leave_list(n);
        }
        let mut start = (n, i);
        loop {
            if start.0 == self.host && start.1 == 0 {
                break;
            }
            if start.1 == 0 {
                match self.place_of(start.0, false) {
                    Some(p) => start = p,
                    None => break,
                }
                continue;
            }
            let c = self.dom().child_at(start.0, start.1 - 1);
            match c.filter(|&c| self.editable(c) && self.is_unseen(c)) {
                Some(c) => {
                    self.remove(c);
                    start.1 -= 1;
                }
                None => break,
            }
        }
        if i == 0 && self.stands_in(n) {
            return self.outdent_line((n, 0));
        }
        let (s, si) = start;
        let next = self.dom().child_at(s, si);
        if next.is_some_and(|c| self.is(c, &["table"])) {
            return;
        }
        let Some(c) = si.checked_sub(1).and_then(|i| self.dom().child_at(s, i)) else {
            return;
        };
        if self.is(c, &["table"]) {
            self.mark((s, si - 1), (s, si));
            return;
        }
        let lone_break = self.is_br(c) && {
            let p = self.dom().prev(c);
            p.is_none_or(|p| self.is_br(p) || self.is_block(p))
        };
        if i == 0 && (self.is(c, &["hr"]) || lone_break) {
            self.take((s, si - 1), (s, si));
            self.caret((n, i));
            return;
        }
        if let Some(item) = next.filter(|&x| self.is_item(x)) {
            let first = self.dom().first(item);
            if first.is_some_and(|f| self.is_inline(f)) {
                if let Some(l) = self.dom().node(c).last {
                    if self.is_inline(l) && self.is_item(c) {
                        if !self.is_br(l) {
                            self.add_break(c, None);
                        }
                        self.add_break(c, None);
                    }
                }
            }
            if self.is_item(c) {
                let kept = self.range.clone();
                let end = self.dom().length(c);
                self.range = self.dom().new_range((c, end), (item, 0));
                self.erase(Erase::default());
                self.range = kept;
                return;
            }
        }
        while let Some(c) = start
            .1
            .checked_sub(1)
            .and_then(|i| self.dom().child_at(start.0, i))
        {
            if self.editable(c) && self.is_unseen(c) {
                self.remove(c);
                start.1 -= 1;
            } else {
                start = (c, self.dom().length(c));
            }
        }
        self.take(start, (n, i));
    }
    /// Something in the line that goes as one piece.
    fn is_whole(&mut self, c: NodeId) -> bool {
        self.is_island(c)
            || self.is(
                c,
                &[
                    "audio", "button", "canvas", "embed", "iframe", "input", "meter", "progress",
                    "select", "textarea", "video",
                ],
            )
            // What stands in for an object that cannot be shown is text like
            // any other.
            || self.is(c, &["object"]) && self.dom().first(c).is_none()
    }
    /// The first line of a list comes out of it.
    fn leave_list(&mut self, item: NodeId) {
        let mut items: Vec<NodeId> = Vec::new();
        for a in self.dom().ancestors(item).collect::<Vec<_>>() {
            if self.is(a, &["li"]) {
                items.push(a);
            }
        }
        for a in items.into_iter().rev() {
            self.lift_lists(a);
        }
        self.out_of_list(item);
    }
    fn out_of_list(&mut self, item: NodeId) {
        let values = self.record(&[item]);
        self.split_parent(&[item]);
        self.restore(&values);
        let mut item = item;
        if self.is(item, &["dd", "dt"]) && !self.has_a_place(item) {
            let name = self.separator();
            item = self.rename(item, name);
        }
        self.fix_place(item);
    }
    /// What the key behind the caret does.
    pub fn delete_forward(&mut self) {
        if !self.is_caret() {
            self.erase(Erase::default());
            return;
        }
        let start = self.start();
        self.even_spaces(start, true);
        let (mut n, mut i) = self.start();
        loop {
            let len = self.dom().length(n);
            if i >= len {
                if let Some(p) = self.dom().next(n) {
                    if self.editable(p) && self.is_unseen(p) {
                        self.remove(p);
                        continue;
                    }
                }
            }
            if let Some(c) = self.dom().child_at(n, i) {
                if self.editable(c) && self.is_unseen(c) {
                    self.remove(c);
                    continue;
                }
                if self.is_whole(c) {
                    return self.take((n, i), (n, i + 1));
                }
                if !self.is_block(c) && !self.is(c, &["br", "img"]) && !self.is_prop(c) {
                    (n, i) = (c, 0);
                    continue;
                }
            } else if (i >= len && self.is_inline(n) || self.is_unseen(n)) && n != self.host {
                match self.place_of(n, true) {
                    Some(p) => (n, i) = p,
                    None => return,
                }
                continue;
            }
            break;
        }
        if self.dom().is_text(n) && i < self.dom().length(n) {
            let t = self.dom().char_data(n).cloned().unwrap_or_default();
            let to = crate::editing::char_after(&t, i as usize) as u32;
            return self.take((n, i), (n, to));
        }
        if self.is_inline(n) && n != self.host {
            return;
        }
        let next = self.dom().child_at(n, i);
        let is_prop = next.is_some_and(|c| self.is_prop(c));
        if next.is_some_and(|c| self.is(c, &["br", "hr", "img"])) && !is_prop {
            return self.take((n, i), (n, i + 1));
        }
        let mut end = (n, i + u32::from(is_prop));
        loop {
            if end.1 >= self.dom().length(end.0) {
                if end.0 == self.host {
                    return;
                }
                match self.place_of(end.0, true) {
                    Some(p) => end = p,
                    None => return,
                }
                continue;
            }
            let c = self.dom().child_at(end.0, end.1);
            match c.filter(|&c| self.editable(c) && self.is_unseen(c)) {
                Some(c) => self.remove(c),
                None => break,
            }
        }
        let (e, ei) = end;
        let before = ei.checked_sub(1).and_then(|i| self.dom().child_at(e, i));
        if before.is_some_and(|c| self.is(c, &["table"])) {
            return;
        }
        let Some(c) = self.dom().child_at(e, ei) else {
            return;
        };
        if self.is(c, &["table"]) {
            self.mark((e, ei), (e, ei + 1));
            return;
        }
        if i == self.dom().length(n) && self.is(c, &["hr", "br"]) {
            self.take((e, ei), (e, ei + 1));
            self.caret((n, i));
            return;
        }
        while let Some(c) = self.dom().child_at(end.0, end.1) {
            if self.editable(c) && self.is_unseen(c) {
                self.remove(c);
            } else {
                end = (c, 0);
            }
        }
        self.take((n, i), end);
    }

    // ---- Putting in ----

    /// The caret goes between nodes when it is at an edge of a text.
    fn out_of_text(&mut self) {
        let (n, i) = self.start();
        if self.dom().is_text(n) && (i == 0 || i == self.dom().length(n)) {
            if let Some(p) = self.place_of(n, i != 0) {
                self.caret(p);
            }
        }
    }
    fn caret_behind(&mut self, n: NodeId) {
        if let Some(p) = self.place_of(n, true) {
            self.caret(p);
        }
    }
    pub fn rule(&mut self) {
        let (mut a, mut b) = self.range.get();
        let host = self.host;
        while a.1 == 0 && a.0 != host {
            a = self.place_of(a.0, false).unwrap_or((host, 0));
        }
        while b.1 >= self.dom().length(b.0) && b.0 != host {
            b = self.place_of(b.0, true).unwrap_or((host, 0));
        }
        self.mark(a, b);
        self.erase(Erase {
            join: false,
            ..Erase::default()
        });
        let at = self.start().0;
        if !self.open(at) {
            return;
        }
        self.out_of_text();
        let hr = self.make("hr");
        self.insert_at(hr);
        self.fix_place(hr);
        self.caret_behind(hr);
    }
    /// Puts HTML in place of what is marked.
    pub fn html(&mut self, html: &Text) {
        self.erase(Erase::default());
        let at = self.start();
        if !self.open(at.0) {
            return;
        }
        if self.brings_looks(html) {
            self.out_of_looks();
        }
        let at = self.start();
        let around = if self.dom().is_element(at.0) {
            at.0
        } else {
            self.dom().parent(at.0).unwrap_or(self.host)
        };
        let how = kobo_dom::parse::Reading {
            scripting: true,
            inert: true,
            ..Default::default()
        };
        let f = kobo_dom::parse::parse_fragment(self.dom(), around, html, how);
        self.fragment(f);
    }
    /// Whether there is more to some HTML than text.
    fn brings_looks(&mut self, html: &Text) -> bool {
        html.units().any(|u| u == u16::from(b'<'))
    }
    /// The caret goes out of what only makes text look different, as something
    /// with a look of its own is about to come. An element with text on both
    /// sides is cut in two.
    fn out_of_looks(&mut self) {
        loop {
            let (n, i) = self.start();
            let len = self.dom().length(n);
            let is_text = self.dom().is_text(n);
            let up = if is_text {
                self.dom().parent(n)
            } else {
                Some(n)
            };
            let Some(e) = up.filter(|&e| {
                let looks = [
                    "b", "big", "code", "del", "em", "font", "i", "ins", "mark", "s", "small",
                    "span", "strike", "strong", "sub", "sup", "tt", "u",
                ];
                e != self.host && self.is(e, &looks) && self.editable(e) && self.open(e)
            }) else {
                return;
            };
            if i > 0 && i < len {
                if is_text {
                    let _ = self.dom().split_text(n, i);
                    self.caret_behind(n);
                } else {
                    let head: Vec<NodeId> = self.children(n).into_iter().take(i as usize).collect();
                    let name = self.dom().local(e).map(ToString::to_string);
                    let first = self.make(&name.unwrap_or_default());
                    self.copy_attributes(e, first);
                    self.dom().remove_attr(first, &local_name!("id"));
                    let Some(p) = self.dom().parent(e) else {
                        return;
                    };
                    self.put(first, p, Some(e));
                    for c in head {
                        self.put_last(c, first);
                    }
                    self.caret_behind(first);
                }
                continue;
            }
            let from = if is_text { n } else { e };
            match self.place_of(from, i != 0) {
                Some(p) => self.caret(p),
                None => return,
            }
            if !is_text && self.dom().first(e).is_none() {
                self.remove(e);
            }
        }
    }
    /// The text of HTML, for what takes nothing else.
    pub fn plain_html(&mut self, html: &Text) {
        let host = self.host;
        let how = kobo_dom::parse::Reading {
            scripting: true,
            inert: true,
            ..Default::default()
        };
        let f = kobo_dom::parse::parse_fragment(self.dom(), host, html, how);
        let t = self.dom().text_of(f);
        self.text(&t, true);
    }
    /// The same with nodes that were read already.
    pub fn fragment(&mut self, f: NodeId) {
        let Some(last) = self.dom().node(f).last else {
            return;
        };
        let all: Vec<NodeId> = self.dom().descendants(f).collect();
        let at = self.start();
        let in_block = self.is_block(at.0);
        if in_block {
            let children = self.children(at.0);
            for c in children.into_iter().skip(at.1 as usize) {
                if self.editable(c) && self.is_prop(c) {
                    self.remove(c);
                }
            }
        }
        self.insert_at(f);
        let at = self.start();
        if self.is_block(at.0) && !self.has_seen_child(at.0) {
            self.add_break(at.0, None);
        }
        // What is written next goes on in the last of what came.
        let mut end = last;
        while let Some(c) = self.dom().node(end).last {
            if !self.is_inline(end) || self.is_whole(end) || self.is(end, &["a"]) {
                break;
            }
            end = c;
        }
        if self.dom().is_text(end) && end != last {
            let len = self.dom().length(end);
            self.caret((end, len));
        } else {
            self.caret_behind(last);
        }
        for n in all {
            if self.dom().node(n).connected {
                self.fix_place(n);
            }
        }
    }
    pub fn picture(&mut self, from: &Text) -> bool {
        if from.is_empty() {
            return false;
        }
        if !self.make_room() {
            return true;
        }
        let (n, i) = self.start();
        if self.is_block(n) && i == 0 && self.dom().child_count(n) == 1 {
            if let Some(br) = self.dom().first(n) {
                if self.is_br(br) {
                    self.remove(br);
                }
            }
        }
        let img = self.make("img");
        self.dom().set_attr(img, local_name!("src"), from.clone());
        self.insert_at(img);
        self.caret_behind(img);
        true
    }
    /// Whether a line is ended by a sign here and not by an element.
    fn breaks_by_sign(&mut self, n: NodeId) -> bool {
        let host = self.host;
        self.is_plain_host(host)
            && matches!(
                &*self.css(n, "white-space-collapse"),
                "preserve" | "break-spaces" | "preserve-breaks"
            )
    }
    /// Takes nothing but plain text.
    pub fn is_plain_host(&mut self, host: NodeId) -> bool {
        let v = self.dom().attr(host, &local_name!("contenteditable"));
        v.is_some_and(|v| v.eq_ignore_case("plaintext-only"))
    }
    pub fn line_break(&mut self) {
        if !self.make_room() {
            return;
        }
        let at = self.start().0;
        if self.breaks_by_sign(at) {
            return self.sign_break();
        }
        let up = if self.dom().is_element(at) {
            Some(at)
        } else {
            self.dom().parent(at)
        };
        let br = Kid::Tag(local_name!("br"));
        if !up.is_some_and(|p| self.may_hold(p, &br)) {
            return;
        }
        self.out_of_text();
        self.put_break();
    }
    fn put_break(&mut self) {
        let br = self.make("br");
        self.insert_at(br);
        self.caret_behind(br);
        if self.is_bare_break(br) {
            // The last one of a line only ends it.
            let more = self.make("br");
            let at = self.start();
            self.insert_at(more);
            self.caret(at);
        }
    }
    fn sign_break(&mut self) {
        let at = self.start();
        let last = {
            let host = self.host;
            let dom = self.dom();
            crate::editing::beside(dom, host, at, false, crate::editing::Unit::Char).is_none()
        };
        let to = self.put_units(vec![10]);
        self.caret(to);
        if last {
            // The last sign of a text shows no line behind it.
            if let Some((p, i)) = self.place_of(to.0, true) {
                let next = self.dom().child_at(p, i);
                self.add_break(p, next);
            }
        }
    }
    /// Puts units into the text at the caret, or into a new one, as they are.
    fn put_units(&mut self, units: Vec<u16>) -> Point {
        let (n, i) = self.start();
        let len = units.len() as u32;
        let t = Text::from_units(units);
        if self.dom().is_text(n) {
            let _ = self.dom().replace_data(n, i, 0, &t);
            return (n, i + len);
        }
        let children = self.children(n);
        if let [only] = children.as_slice() {
            if self.is_br(*only) && self.is_bare_break(*only) {
                self.remove(*only);
            }
        }
        let host = self.host;
        let doc = self.dom().node(host).doc;
        let new = self.dom().make_text(doc, t);
        self.insert_at(new);
        (new, len)
    }
    /// What Enter does.
    pub fn paragraph(&mut self) {
        let host = self.host;
        let name = self.separator();
        let holds = self.may_hold(host, &Kid::Tag(LocalName::from(name)));
        if !holds {
            return self.line_break();
        }
        self.erase(Erase::default());
        let (mut n, mut i) = self.start();
        if !self.open(n) {
            return;
        }
        if self.dom().is_text(n) && i != 0 && i != self.dom().length(n) {
            let _ = self.dom().split_text(n, i);
        }
        if self.dom().is_text(n) && i != 0 && i == self.dom().length(n) {
            (n, i) = self.place_of(n, true).unwrap_or((n, i));
        }
        if self.dom().char_data(n).is_some() {
            (n, i) = self.place_of(n, false).unwrap_or((n, i));
        }
        self.caret((n, i));
        let mut c = n;
        while !self.is_holder(c) {
            let up = self.dom().parent(c);
            match up.filter(|&p| self.editable(p) && self.same_host(p, n)) {
                Some(p) => c = p,
                None => break,
            }
        }
        if self.editable(c) && self.is(c, &["p", "div"]) {
            let mut outer = c;
            while !self.is_item(outer) {
                let up = self.dom().parent(outer);
                match up.filter(|&p| self.editable(p)) {
                    Some(p) => outer = p,
                    None => break,
                }
            }
            if self.is_item(outer) {
                c = outer;
            }
        }
        if !self.editable(c) || !self.is_holder(c) {
            match self.new_line_holder(name) {
                Some(new) => c = new,
                None => return,
            }
        }
        if self.is(c, &["address", "listing", "pre"]) {
            let br = self.make("br");
            self.insert_at(br);
            self.caret((n, i + 1));
            let ends = self.dom().next(br).is_none() && {
                let mut at = br;
                while let Some(p) = self.dom().parent(at).filter(|&p| p != c) {
                    at = p;
                }
                self.dom().next(at).is_none()
            };
            if ends {
                let more = self.make("br");
                self.insert_at(more);
                self.caret((n, i + 1));
            }
            return;
        }
        let children = self.children(c);
        let bare = match children.as_slice() {
            [] => true,
            [one] => self.is_br(*one),
            _ => false,
        };
        if self.is_item(c) && bare {
            if children.is_empty() {
                self.add_break(c, None);
            }
            return self.out_of_list(c);
        }
        self.part_holder(c, name);
    }
    /// Puts a line that stands loose in the host into an element of its own.
    fn new_line_holder(&mut self, name: &str) -> Option<NodeId> {
        let range = self.range.get();
        let range = self.whole_lines(range);
        let all = self.contained(range, true, &mut |w, n| {
            w.editable(n) && w.goes_into(n, "p")
        });
        let Some(&first) = all.first() else {
            let at = self.start().0;
            if !self.may_hold(at, &Kid::Tag(LocalName::from(name))) {
                return None;
            }
            let new = self.make(name);
            self.insert_at(new);
            self.add_break(new, None);
            self.caret((new, 0));
            return None;
        };
        let mut line = vec![first];
        let mut at = first;
        while let Some(n) = self.dom().next(at).filter(|&n| self.goes_into(n, "p")) {
            line.push(n);
            at = n;
        }
        let name: &'static str = if name == "p" { "p" } else { "div" };
        self.wrap(&line, &mut |_, _| false, &mut |w| Some(w.make(name)))
    }
    /// What is behind the caret goes into a new element of the same kind.
    fn part_holder(&mut self, c: NodeId, name: &str) {
        let end = (c, self.dom().length(c));
        let mut from = self.start();
        // An element that has nothing before or behind the caret is not cut.
        // When the line has nothing there either it is: what is written next
        // looks the same then.
        let mut at = from;
        while at.1 == 0 && !self.is_big(at.0) {
            match self.place_of(at.0, false) {
                Some(p) => at = p,
                None => break,
            }
        }
        if at.1 > 0 {
            from = at;
        }
        at = from;
        while at.1 == self.dom().length(at.0) && !self.is_big(at.0) {
            let is_link = self.is(at.0, &["a"]);
            match self.place_of(at.0, true) {
                Some(p) => at = p,
                None => break,
            }
            if is_link || at.1 < self.dom().length(at.0) {
                from = at;
            }
        }
        let inside = self.contained((from, end), false, &mut |_, _| true);
        let ends = match inside.as_slice() {
            [] => true,
            [one] => self.is_br(*one),
            _ => false,
        };
        let own = self.dom().local(c).map(ToString::to_string);
        let own = own.unwrap_or_default();
        let new_name = match &*own {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if ends => name,
            "dt" if ends => "dd",
            "dd" if ends => "dt",
            own => own,
        };
        let new = self.make(new_name);
        self.copy_attributes(c, new);
        self.dom().remove_attr(new, &local_name!("id"));
        let next = self.dom().next(c);
        let Some(up) = self.dom().parent(c) else {
            return;
        };
        self.dom().insert(new, up, next);
        if let Ok(taken) = self.dom().take_contents(from, end, Take::Out) {
            // The copies of what was cut in two are not to be found by a name
            // that is taken.
            for (_, copy, whole) in taken.copies {
                if !whole && self.dom().is_element(copy) {
                    self.dom().remove_attr(copy, &local_name!("id"));
                }
            }
            self.dom().append(taken.fragment, new);
        }
        for holder in [c, new] {
            let mut h = holder;
            while let Some(l) = self.dom().node(h).last.filter(|&l| self.is_big(l)) {
                h = l;
            }
            if !self.has_seen_child(h) {
                h = self.innermost(h);
                self.add_break(h, None);
            }
        }
        let at = self.innermost(new);
        let first = self.dom().first(at).filter(|&c| self.dom().is_text(c));
        self.caret((first.unwrap_or(at), 0));
    }
    /// The deepest of the elements that a line begins in.
    pub fn innermost(&mut self, n: NodeId) -> NodeId {
        let mut at = n;
        loop {
            while let Some(c) = self.dom().first(at) {
                if !self.dom().is_text(c) || self.dom().length(c) > 0 {
                    break;
                }
                self.remove(c);
            }
            let first = self.dom().child_elements(at).next();
            let first = first.filter(|&c| self.dom().prev(c).is_none());
            match first {
                Some(c)
                    if !self.is_br(c)
                        && !self.is_island(c)
                        && !self.is_whole(c)
                        && !self.is(c, &["img", "hr", "wbr", "table", "object"]) =>
                {
                    at = c;
                }
                _ => return at,
            }
        }
    }
    /// Writes text at the caret, or in place of what is marked. `by_line` makes
    /// a new line of each line break and not a paragraph.
    pub fn text(&mut self, t: &Text, by_line: bool) {
        if self.types_on(t) {
            return;
        }
        if !self.make_room() {
            return;
        }
        for (k, line) in crate::editing::lines(t).iter().enumerate() {
            if k > 0 {
                if by_line {
                    self.line_break();
                } else {
                    self.paragraph();
                }
            }
            if !line.is_empty() {
                self.run(line);
            }
        }
    }
    /// A letter within a word needs none of the rest, and a person who types
    /// waits for each.
    fn types_on(&mut self, t: &Text) -> bool {
        let (a, b) = self.range.get();
        if a != b || t.is_empty() || !self.all_wanted().is_empty() {
            return false;
        }
        let plain = |u: u16| u > 0x20 && u != HARD;
        let dom = self.dom();
        let i = a.1 as usize;
        let fits = dom.is_text(a.0)
            && t.units().all(plain)
            && dom.char_data(a.0).is_some_and(|old| {
                i > 0 && plain(old.at(i - 1)) && (i == old.len() || plain(old.at(i)))
            });
        if !fits || dom.replace_data(a.0, a.1, 0, t).is_err() {
            return false;
        }
        self.caret((a.0, a.1 + t.len() as u32));
        true
    }
    fn run(&mut self, line: &Text) {
        let (mut n, mut i) = self.start();
        let before = i.checked_sub(1).and_then(|i| self.dom().child_at(n, i));
        if let Some(c) = before.filter(|&c| self.dom().is_text(c)) {
            (n, i) = (c, self.dom().length(c));
        } else if let Some(c) = self.dom().child_at(n, i) {
            if self.dom().is_text(c) {
                (n, i) = (c, 0);
            }
        }
        let wants = self.all_wanted();
        self.caret((n, i));
        // What only held the line open goes first, so that a page which
        // watches its text sees the letter come last.
        let next = if i == self.dom().length(n) && self.dom().is_text(n) {
            self.dom().next(n)
        } else {
            self.dom().child_at(n, i)
        };
        if let Some(br) = next.filter(|&b| self.is_br(b) && self.editable(b)) {
            if self.is_bare_break(br) || self.is_idle_break(br) {
                self.remove(br);
            }
        }
        self.even_spaces((n, i), true);
        let units = if self.keeps_space(self.start().0) {
            line.units().collect()
        } else {
            even(line)
        };
        let len = units.len() as u32;
        let end = self.put_units(units);
        self.mark((end.0, end.1 - len), end);
        if !wants.is_empty() {
            self.give(&wants);
        }
        let start = self.start();
        self.even_spaces(start, false);
        let end = self.end();
        self.even_spaces(end, false);
        self.to_end(false);
    }
}
/// A text with its spaces so that all of them show within a line.
fn even(line: &Text) -> Vec<u16> {
    let mut out = Vec::with_capacity(line.len());
    let mut gap = 0;
    for u in line.units() {
        if u == SOFT {
            gap += 1;
            continue;
        }
        out.extend(spaces(gap, false, false));
        gap = 0;
        out.push(u);
    }
    out.extend(spaces(gap, false, false));
    out
}

//! Writing in text fields: what keys and the clipboard do to an `input` or a
//! `textarea`, with the events that go with it.

use crate::choice;
use crate::editing::{self, char_after, char_before, word_after, word_before, Edit, Unit};
use crate::event::{fire, Target, BUBBLES};
use crate::focus;
use crate::forms::{self, control, input_type, is_input, selection_of, value_of, Type, Way};
use crate::page::{page, Page, Part};
use crate::validity::is_read_only;
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Res, Value, Vm};
use std::any::Any;

/// What is in the field while its value is still something else: half a number
/// or half a date is no value at all, and its field says "" to scripts.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    text: Text,
    start: u32,
    end: u32,
    way: Way,
}
#[derive(Default)]
struct Fields {
    /// The field that was written in and what it said before, for `change`.
    before: Option<(NodeId, Text)>,
}
impl Part for Fields {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.before.take_if(|b| gone(b.0));
    }
}

/// A field as the person sees it: its text, and what is marked in it.
#[derive(Clone)]
struct Seen {
    text: Text,
    start: usize,
    end: usize,
    way: Way,
}
impl Seen {
    /// The end that moves when more is marked.
    fn tip(&self) -> usize {
        if self.way == Way::Backward {
            self.start
        } else {
            self.end
        }
    }
    fn root(&self) -> usize {
        self.start + self.end - self.tip()
    }
}
fn draft(p: &Page, n: NodeId) -> Option<&Draft> {
    forms::state(p, n)?.draft.as_deref()
}

/// What the keyboard and the renderer show. The value for scripts and form
/// submission can be different while editing a number or an email address.
pub fn shown(p: &Page, n: NodeId) -> Text {
    draft(p, n).map_or_else(|| value_of(p, n), |d| d.text.clone())
}
fn seen(p: &Page, n: NodeId) -> Seen {
    let (start, end, way) = match draft(p, n) {
        Some(d) => (d.start, d.end, d.way),
        None => selection_of(p, n),
    };
    Seen {
        text: shown(p, n),
        start: start as usize,
        end: end as usize,
        way,
    }
}

/// Called for empty values only. Whitespace trimmed from email addresses
/// and URLs is not a failed numeric conversion.
pub fn is_unread(p: &Page, n: NodeId) -> bool {
    input_type(&p.dom, n).is_numeric() && draft(p, n).is_some_and(|d| !d.text.is_empty())
}
/// The text field with the focus.
pub fn focused(p: &mut Page) -> Option<NodeId> {
    focus::focused(p).filter(|&n| is_field(p, n))
}
pub fn is_area(p: &Page, n: NodeId) -> bool {
    p.dom.is_html(n, &local_name!("textarea"))
}
/// Whether text can be typed in an element, going by what it is.
pub fn is_field(p: &Page, n: NodeId) -> bool {
    is_area(p, n) || (is_input(&p.dom, n) && input_type(&p.dom, n).can_be_read_only())
}
fn is_open(p: &Page, n: NodeId) -> bool {
    is_field(p, n) && !forms::is_disabled(&p.dom, n) && !is_read_only(&p.dom, n)
}
/// What is marked in a field. A password is not for the clipboard.
pub fn marked(p: &mut Page, n: NodeId) -> Text {
    if is_input(&p.dom, n) && input_type(&p.dom, n) == Type::Password {
        return Text::new();
    }
    let s = seen(p, n);
    s.text.slice(s.start, s.end)
}
/// Marks a stretch of a field, or puts the cursor there. `root` stays where it
/// is when more is marked afterwards.
pub fn mark(vm: &mut Vm, n: NodeId, root: usize, tip: usize) {
    let (start, end) = (root.min(tip) as u32, root.max(tip) as u32);
    let way = match () {
        () if tip < root => Way::Backward,
        () if tip > root => Way::Forward,
        () => Way::None,
    };
    let p = page(vm);
    if let Some(d) = &mut control(p, n).draft {
        (d.start, d.end, d.way) = (start, end, way);
    } else {
        forms::mark(vm, n, (start, end, way), start != end);
    }
}
pub fn mark_all(vm: &mut Vm, n: NodeId) {
    let len = seen(page(vm), n).text.len();
    mark(vm, n, 0, len);
}
pub fn to_end(vm: &mut Vm, n: NodeId) {
    let len = seen(page(vm), n).text.len();
    mark(vm, n, len, len);
}

/// Where the line around a place begins and ends. Only a page that is laid out
/// has other lines than those that Enter made.
fn line(t: &Text, at: usize) -> (usize, usize) {
    let mut start = at;
    while start > 0 && t.at(start - 1) != 10 {
        start -= 1;
    }
    let mut end = at;
    while end < t.len() && t.at(end) != 10 {
        end += 1;
    }
    (start, end)
}
/// The stretch of what is in a field that is marked at once around a place.
pub fn around(p: &Page, n: NodeId, at: usize, unit: Unit) -> (usize, usize) {
    let t = shown(p, n);
    let at = at.min(t.len());
    match unit {
        Unit::Char => (at, at),
        Unit::Word => editing::word_at(&t, at),
        Unit::Line if is_area(p, n) => line(&t, at),
        Unit::Line => (0, t.len()),
    }
}
fn beside(t: &Text, at: usize, back: bool, unit: Unit) -> usize {
    match (unit, back) {
        (Unit::Char, true) => char_before(t, at),
        (Unit::Char, false) => char_after(t, at),
        (Unit::Word, true) => word_before(t, at),
        (Unit::Word, false) => word_after(t, at),
        (Unit::Line, true) => line(t, at).0,
        (Unit::Line, false) => line(t, at).1,
    }
}
/// Moves the cursor of a field.
pub fn go(vm: &mut Vm, n: NodeId, back: bool, unit: Unit, extend: bool) {
    let s = seen(page(vm), n);
    if s.start != s.end && !extend && unit == Unit::Char {
        // What was marked is let go of at the side the key points to.
        let at = if back { s.start } else { s.end };
        return mark(vm, n, at, at);
    }
    let to = beside(&s.text, s.tip(), back, unit);
    mark(vm, n, if extend { s.root() } else { to }, to);
}
/// The same for a line up or down. Past the first and the last it goes to the
/// very beginning and end.
pub fn go_line(vm: &mut Vm, n: NodeId, up: bool, extend: bool) {
    let s = seen(page(vm), n);
    let t = &s.text;
    let (start, end) = line(t, s.tip());
    let column = s.tip() - start;
    let to = match () {
        () if up && start == 0 => 0,
        () if !up && end == t.len() => end,
        () => {
            let (a, b) = line(t, if up { start - 1 } else { end + 1 });
            (a + column).min(b)
        }
    };
    mark(vm, n, if extend { s.root() } else { to }, to);
}

/// What of a text goes into a field that says `s` now.
fn fitting(p: &Page, n: NodeId, s: &Seen, t: &Text) -> Text {
    let mut t = forms::plain_newlines(t);
    if !is_area(p, n) {
        let ty = input_type(&p.dom, n);
        let units = t.units().filter_map(|u| match u {
            10 => Some(32),
            _ if ty != Type::Number => Some(u),
            // Letters do not make numbers, apart from the e of 1e3.
            _ => char::from_u32(u.into())
                .filter(|c| c.is_ascii_digit() || "+-.eE".contains(*c))
                .map(|_| u),
        });
        t = Text::from_units(units.collect());
        if !ty.is_text() {
            return t;
        }
    }
    let most = p
        .dom
        .attr(n, &local_name!("maxlength"))
        .and_then(crate::number::integer)
        .filter(|&x| x >= 0.0);
    if let Some(most) = most {
        let room = (most as usize).saturating_sub(s.text.len() - (s.end - s.start));
        if t.len() > room {
            // Parts of what looks like one letter are let in, as elsewhere,
            // but not half a character.
            let splits = room > 0
                && (0xD800..0xDC00).contains(&t.at(room - 1))
                && (0xDC00..0xE000).contains(&t.at(room));
            t = t.slice(0, room - usize::from(splits));
        }
    }
    t
}
/// Physical keys and the reader's keyboard share one pending change. Keep the
/// original value through successive edits, including edits that undo it.
pub(crate) fn begin_edit(p: &mut Page, n: NodeId) {
    if p.part::<Fields>().before.as_ref().is_none_or(|b| b.0 != n) {
        let old = value_of(p, n);
        p.part::<Fields>().before = Some((n, old));
    }
}

/// A single sign belongs at the start of the exponent. Ignore a second
/// sign, exponent or decimal point without losing the value or the caret.
fn number_keys(t: &Text) -> bool {
    let mut point = false;
    let mut power = false;
    let mut after_e = false;
    for c in t.units() {
        match c {
            46 if !point && !power => point = true,
            69 | 101 if !power => power = true,
            43 | 45 if !power || after_e => {}
            48..=57 => {}
            _ => return false,
        }
        after_e = matches!(c, 69 | 101);
    }
    true
}

/// An unfinished decimal such as "3." still represents 3. Keep the dot in
/// the editor for the next keystroke. Script assignments remain strict.
fn typed_number(t: &Text) -> Text {
    let mut start = 0;
    let mut end = t.len();
    if t.units().next() == Some(43) && t.units().nth(1) != Some(45) {
        start = 1;
    }
    if t.units().next_back() == Some(46) && !t.units().any(|c| matches!(c, 69 | 101)) {
        end -= 1;
    }
    t.slice(start, end)
}

/// `taken` is where something was taken out and how much, if that is known.
pub(crate) fn put(vm: &mut Vm, n: NodeId, text: &Text, at: usize, taken: Option<(usize, usize)>) {
    let p = page(vm);
    begin_edit(p, n);
    let before = selection_of(p, n);
    let is_number = is_input(&p.dom, n) && input_type(&p.dom, n) == Type::Number;
    match taken {
        _ if is_number => forms::rewrite_value(p, n, &typed_number(text)),
        Some((at, much)) => forms::splice_value(p, n, text, at as u32, much as u32),
        None => forms::rewrite_value(p, n, text),
    }
    control(p, n).by_user = true;
    let at = at as u32;
    if value_of(p, n) == *text {
        let c = control(p, n);
        (c.start, c.end, c.way) = (at, at, Way::None);
        forms::selection_moved(vm, n, before, false);
    } else {
        control(p, n).draft = Some(Box::new(Draft {
            text: text.clone(),
            start: at,
            end: at,
            way: Way::None,
        }));
    }
}

/// The text, and where the marked part begins and ends.
pub fn content(p: &Page, n: NodeId) -> (Text, u32, u32) {
    let s = seen(p, n);
    (s.text, s.start as u32, s.end as u32)
}
/// Brings back an earlier content.
pub fn restore(vm: &mut Vm, n: NodeId, text: &Text, start: u32, end: u32) {
    put(vm, n, text, end as usize, None);
    mark(vm, n, start as usize, end as usize);
}

/// Makes an edit in a field. False when nothing was changed.
pub fn edit(vm: &mut Vm, n: NodeId, e: &Edit, by_script: bool) -> Res<bool> {
    let p = page(vm);
    if !is_open(p, n) {
        return Ok(false);
    }
    let s = seen(p, n);
    let input = match e {
        // There are no paragraphs in here.
        Edit::Paragraph => Edit::Line.name(false),
        e => e.name(s.start != s.end),
    };
    let data = match e {
        Edit::Text(t) | Edit::Paste(t, _) | Edit::Fallen(t) => crate::conv::value(vm, t),
        _ => Value::NULL,
    };
    vm.root(data);
    if !by_script {
        if !editing::ask(vm, n, input, data, Value::NULL, &[])? {
            return Ok(false);
        }
        let t = match e {
            Edit::Text(t) => Some(t.clone()),
            Edit::Paragraph | Edit::Line => Some("\n".into()),
            _ => None,
        };
        if let Some(t) = t {
            if !editing::text_event(vm, n, &t)? {
                return Ok(false);
            }
        }
    }
    // A listener may have done anything to it.
    let p = page(vm);
    if !is_open(p, n) || !p.dom.node(n).connected {
        return Ok(false);
    }
    let s = seen(p, n);
    let (mut start, mut end) = (s.start, s.end);
    let new = match e {
        Edit::Text(t) | Edit::Paste(t, _) | Edit::Fallen(t) => fitting(p, n, &s, t),
        Edit::Paragraph | Edit::Line if is_area(p, n) => fitting(p, n, &s, &"\n".into()),
        Edit::Paragraph | Edit::Line => return Ok(false),
        Edit::Cut | Edit::Taken => Text::new(),
        Edit::Delete { back, unit } => {
            if start == end {
                let mut to = beside(&s.text, start, *back, *unit);
                if to == start && *unit == Unit::Line {
                    // At the edge of a line its end goes instead.
                    to = beside(&s.text, start, *back, Unit::Char);
                }
                (start, end) = (start.min(to), start.max(to));
            }
            Text::new()
        }
    };
    if start == end && new.is_empty() {
        return Ok(false);
    }
    let typing = matches!(e, Edit::Text(_));
    let mut text = s.text;
    text.splice(start, end - start, &new);
    if typing
        && is_input(&p.dom, n)
        && input_type(&p.dom, n) == Type::Number
        && (new.is_empty() || !number_keys(&text))
    {
        return Ok(false);
    }
    crate::undo::before_edit(vm, n, typing);
    put(vm, n, &text, start + new.len(), Some((start, end - start)));
    crate::undo::after_edit(vm, n, typing);
    editing::told(vm, n, input, data, Value::NULL)?;
    Ok(true)
}
/// The person is done with a field: they left it, or sent the form.
pub fn commit(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    let Some((_, before)) = p.part::<Fields>().before.take_if(|b| b.0 == n) else {
        return Ok(());
    };
    // Somebody was here, even if they left it as it was.
    let is_same = value_of(p, n) == before;
    control(p, n).touched = true;
    p.states += 1;
    if is_same {
        return Ok(());
    }
    fire(vm, Target::Node(n), "change", BUBBLES).map(|_| ())
}

// ---- Arrows in other controls ----

/// An arrow key in a control that is moved by them: `up` is towards the first
/// option and the larger number, `side` tells left and right from up and down.
/// False when the control has no use for it.
pub fn arrow(vm: &mut Vm, n: NodeId, up: bool, side: bool) -> Res<bool> {
    let p = page(vm);
    if forms::is_disabled(&p.dom, n) {
        return Ok(false);
    }
    if choice::is_select(&p.dom, n) {
        if p.dom.has_attr(n, &local_name!("multiple")) {
            return Ok(false);
        }
        let now = choice::chosen(p, n).first().copied();
        let all: Vec<_> = choice::options_of(&p.dom, n)
            .into_iter()
            .filter(|&o| Some(o) == now || !choice::is_disabled(&p.dom, o))
            .collect();
        let at = all.iter().position(|&o| Some(o) == now);
        let to = match at {
            Some(i) if up => i.checked_sub(1),
            Some(i) => Some(i + 1),
            None => Some(0),
        };
        if let Some(&o) = to.and_then(|i| all.get(i)) {
            forms::choose_by_user(vm, o)?;
        }
        return Ok(true);
    }
    if !is_input(&p.dom, n) {
        return Ok(false);
    }
    match input_type(&p.dom, n) {
        Type::Radio => {
            let mut all = forms::group(p, n);
            all.push(n);
            all.retain(|&r| !forms::is_disabled(&p.dom, r));
            p.dom.sort(&mut all, |&n| n);
            let Some(i) = all.iter().position(|&r| r == n) else {
                return Ok(false);
            };
            let to = all[(i + if up { all.len() - 1 } else { 1 }) % all.len()];
            if to != n {
                focus::focus(vm, to, true)?;
                focus::come_into_sight(vm, to);
                crate::ui::synthetic_click(vm, to, true)?;
            }
            Ok(true)
        }
        ty if ty == Type::Range || (ty.is_numeric() && !side) => {
            if is_read_only(&p.dom, n) {
                return Ok(true);
            }
            // To the left is less, though it is the way of the first option.
            let down = up == side;
            let old = value_of(p, n);
            if ty != Type::Range
                && !editing::ask(vm, n, "insertText", Value::NULL, Value::NULL, &[])?
            {
                return Ok(true);
            }
            let p = page(vm);
            if forms::step_by(p, n, 1.0, down) && value_of(p, n) != old {
                forms::changed(vm, n)?;
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

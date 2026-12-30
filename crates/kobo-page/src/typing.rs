//! Keys, and what they do to the element that has the focus.

use crate::boxes::glide::Pace;
use crate::boxes::scroll::Stride;
use crate::commands;
use crate::editing::{self, Edit, Unit};
use crate::event::{dispatch, trusted, How, Target, KEYBOARD_EVENT};
use crate::field;
use crate::focus::windows::in_focus;
use crate::focus::{self, is_html_of};
use crate::page::{page, Page};
use crate::ui::{synthetic_click, Mods, Ui};
use kobo_dom::{local_name, NodeId};
use kobo_js::{Res, Value, Vm};

/// A key by what it means, where it is on the keyboard and which of several it
/// is, as `key`, `code` and `location` of a `KeyboardEvent` say it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Key {
    pub key: String,
    pub code: String,
    pub location: u32,
}
impl Key {
    /// A key with a name, such as `Enter` or `ArrowLeft`.
    pub fn named(name: &str) -> Key {
        let (code, location) = match name {
            "Shift" | "Control" | "Alt" | "Meta" => (format!("{name}Left"), 1),
            _ => (name.to_string(), 0),
        };
        Key {
            key: name.into(),
            code,
            location,
        }
    }
    /// The key that types a letter or sign.
    pub fn letter(c: char) -> Key {
        if c == '\n' || c == '\r' {
            return Key::named("Enter");
        }
        if c == '\t' {
            return Key::named("Tab");
        }
        Key {
            key: c.into(),
            code: code_of(c),
            location: 0,
        }
    }
    /// The text it types, if it types any.
    pub fn text(&self) -> Option<&str> {
        let mut chars = self.key.chars();
        match (chars.next(), chars.next()) {
            (Some(_), None) => Some(&self.key),
            _ => None,
        }
    }
    /// The number keys had before they had names.
    fn number(&self) -> u32 {
        if let Some(t) = self.text() {
            let c = t.chars().next().unwrap_or(' ');
            return match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' => c.to_ascii_uppercase() as u32,
                _ => match &*self.code {
                    "Space" => 32,
                    "Semicolon" => 186,
                    "Equal" => 187,
                    "Comma" => 188,
                    "Minus" => 189,
                    "Period" => 190,
                    "Slash" => 191,
                    "Backquote" => 192,
                    "BracketLeft" => 219,
                    "Backslash" => 220,
                    "BracketRight" => 221,
                    "Quote" => 222,
                    code => match code
                        .strip_prefix("Digit")
                        .and_then(|d| d.parse::<u32>().ok())
                    {
                        Some(d) => 48 + d,
                        None => 0,
                    },
                },
            };
        }
        match &*self.key {
            "Backspace" => 8,
            "Tab" => 9,
            "Clear" => 12,
            "Enter" => 13,
            "Shift" => 16,
            "Control" => 17,
            "Alt" => 18,
            "Pause" => 19,
            "CapsLock" => 20,
            "Escape" => 27,
            "PageUp" => 33,
            "PageDown" => 34,
            "End" => 35,
            "Home" => 36,
            "ArrowLeft" => 37,
            "ArrowUp" => 38,
            "ArrowRight" => 39,
            "ArrowDown" => 40,
            "Insert" => 45,
            "Delete" => 46,
            "Meta" => 91,
            "ContextMenu" => 93,
            "NumLock" => 144,
            "ScrollLock" => 145,
            "Unidentified" => 0,
            k => match k.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
                Some(n @ 1..=24) => 111 + n,
                _ => 0,
            },
        }
    }
}
/// Where a sign is on a keyboard with the American layout.
fn code_of(c: char) -> String {
    let c = match c {
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        c => c,
    };
    match c {
        'a'..='z' | 'A'..='Z' => format!("Key{}", c.to_ascii_uppercase()),
        '0'..='9' => format!("Digit{c}"),
        ' ' => "Space".into(),
        '-' | '_' => "Minus".into(),
        '=' | '+' => "Equal".into(),
        '[' | '{' => "BracketLeft".into(),
        ']' | '}' => "BracketRight".into(),
        '\\' | '|' => "Backslash".into(),
        ';' | ':' => "Semicolon".into(),
        '\'' | '"' => "Quote".into(),
        ',' | '<' => "Comma".into(),
        '.' | '>' => "Period".into(),
        '/' | '?' => "Slash".into(),
        '`' | '~' => "Backquote".into(),
        _ => String::new(),
    }
}

fn mods(vm: &mut Vm) -> &mut Mods {
    &mut page(vm).part::<Ui>().mods
}
/// What keys are sent to: the element with the focus, or the page as a whole.
pub fn listener(p: &mut Page) -> NodeId {
    let doc = p.doc();
    focus::focused(p)
        .or_else(|| p.dom.body(doc))
        .or_else(|| p.dom.document_element(doc))
        .unwrap_or(doc)
}
fn send(vm: &mut Vm, kind: &str, n: NodeId, key: &Key, code: u32, repeat: bool) -> Res<bool> {
    let how = How {
        bubbles: true,
        cancelable: true,
        composed: true,
    };
    let m = *mods(vm);
    let (name, place) = (vm.new_str(&key.key), vm.new_str(&key.code));
    let press = kind == "keypress";
    let fields = [
        ("view", crate::windows::this(vm)),
        ("key", name),
        ("code", place),
        ("location", Value::from_u32(key.location)),
        ("ctrlKey", Value::bool(m.ctrl)),
        ("shiftKey", Value::bool(m.shift)),
        ("altKey", Value::bool(m.alt)),
        ("metaKey", Value::bool(m.meta)),
        ("repeat", Value::bool(repeat)),
        ("which", Value::from_u32(code)),
        ("keyCode", Value::from_u32(code)),
        ("charCode", Value::from_u32(if press { code } else { 0 })),
    ];
    let e = trusted(vm, &KEYBOARD_EVENT, kind, how, &fields);
    dispatch(vm, Target::Node(n), e)
}
fn set_mod(vm: &mut Vm, key: &Key, on: bool) {
    let m = mods(vm);
    match &*key.key {
        "Shift" => m.shift = on,
        "Control" => m.ctrl = on,
        "Alt" => m.alt = on,
        "Meta" => m.meta = on,
        _ => {}
    }
}

/// A key goes down. `repeat` when it is only being held.
pub fn key_down(vm: &mut Vm, key: &Key, repeat: bool) -> Res<()> {
    press(vm, key, repeat).map(|_| ())
}
/// The same, and tells whether the key is left for the program, which may
/// scroll by it: nothing on the page took it and no listener forbade that.
pub fn press(vm: &mut Vm, key: &Key, repeat: bool) -> Res<bool> {
    let mut is_left = false;
    in_focus(vm, |vm| {
        is_left = down(vm, key, repeat, None)?;
        Ok(())
    })?;
    Ok(is_left)
}
/// An explicit action on the soft keyboard may send a multiline query.
/// Keep normal key events so the page can consume Enter or move focus.
pub(crate) fn send_query(vm: &mut Vm, key: &Key, field: NodeId) -> Res<()> {
    in_focus(vm, |vm| down(vm, key, false, Some(field)).map(|_| ()))
}
fn down(vm: &mut Vm, key: &Key, repeat: bool, query: Option<NodeId>) -> Res<bool> {
    set_mod(vm, key, true);
    if !matches!(&*key.key, "Shift" | "Control" | "Alt" | "Meta") {
        crate::focus::by_keys(page(vm));
        // Who types between two presses does not mean them as one, and what
        // was typed is not to be marked and written over by what comes next.
        page(vm).part::<Ui>().last = None;
    }
    if key.key != "Escape" {
        crate::ui::touch_now(vm);
    }
    // No page may keep this from anybody.
    if key.key == "Escape" && (crate::pointer_lock::leave(vm) || crate::whole::leave_all(vm)) {
        return Ok(false);
    }
    let n = listener(page(vm));
    let first = n;
    if page(vm).part::<Ui>().space_on.take().is_some() {
        page(vm).states += 1;
    }
    if !send(vm, "keydown", n, key, key.number(), repeat)? {
        return Ok(false);
    }
    let m = *mods(vm);
    // A listener may have moved the focus, and what is typed goes along.
    let n = listener(page(vm));
    if let Some(c) = key.text() {
        if (m.alt && m.shift) || (m.alt && m.ctrl) {
            return access(vm, c).map(|()| false);
        }
        if m.ctrl || m.meta {
            return command(vm, c).map(|()| false);
        }
    }
    // What this chooses or opens does not wait for the letter that comes of it.
    if query.is_none() && crate::picker::key(vm, key)? {
        return Ok(false);
    }
    let types = match &*key.key {
        "Enter" => Some(13),
        _ => key.text().and_then(|t| t.chars().next()).map(|c| c as u32),
    };
    if let Some(code) = types {
        if !m.alt && !send(vm, "keypress", n, key, code, repeat)? {
            return Ok(false);
        }
    }
    if let Some(field) = query {
        if first == field && listener(page(vm)) == field {
            field::commit(vm, field)?;
            if listener(page(vm)) == field {
                crate::submit::submit_by_return(vm, field)?;
            }
        }
        return Ok(false);
    }
    let is_plain = !(m.ctrl || m.alt || m.meta || m.shift);
    if is_plain && focus::group::go(vm, &key.key)? {
        return Ok(false);
    }
    let is_taken = takes(vm, key);
    if matches!(&*key.key, " " | "ArrowDown" | "ArrowUp") && !m.ctrl && !m.meta {
        let on = focus::focused(page(vm));
        if on.is_some_and(|n| crate::forms::open_list(vm, n)) {
            return Ok(false);
        }
    }
    default(vm, key, first)?;
    Ok(!is_taken)
}
/// Scrolls by a key that [`press`] has left for that, from where the focus is or
/// where the page was last touched. For programs that have no way of their own
/// to turn a page. To be called while the keys that are held with it still are.
pub fn scroll_by(vm: &mut Vm, key: &Key) -> Res<()> {
    let m = *mods(vm);
    if m.ctrl || m.alt {
        return Ok(());
    }
    let (axis, stride) = match &*key.key {
        "ArrowUp" | "ArrowDown" if m.meta => (1, Stride::ToEnd(key.key == "ArrowDown")),
        "ArrowUp" => (1, Stride::Dots(-LINE)),
        "ArrowDown" => (1, Stride::Dots(LINE)),
        _ if m.meta => return Ok(()),
        "ArrowLeft" => (0, Stride::Dots(-LINE)),
        "ArrowRight" => (0, Stride::Dots(LINE)),
        "PageUp" => (1, Stride::Views(-1.0)),
        "PageDown" => (1, Stride::Views(1.0)),
        " " => (1, Stride::Views(if m.shift { -1.0 } else { 1.0 })),
        "Home" | "End" => (1, Stride::ToEnd(key.key == "End")),
        _ => return Ok(()),
    };
    in_focus(vm, |vm| {
        if let Some(n) = focus::whereabouts(page(vm)) {
            crate::boxes::scroll::by_key(vm, n, axis, stride);
        }
        Ok(())
    })
}
/// An arrow scrolls by so many dots.
const LINE: f64 = 40.0;
/// Whether something on the page has a use for a key.
fn takes(vm: &mut Vm, key: &Key) -> bool {
    if matches!(&*key.key, "Tab" | "Enter" | "Escape") || editing::is_active(vm) {
        return true;
    }
    let p = page(vm);
    let Some(n) = focus::focused(p) else {
        return false;
    };
    let is_control = [
        local_name!("input"),
        local_name!("select"),
        local_name!("textarea"),
    ];
    match &*key.key {
        // Those that only have a state to switch have no use for these.
        "PageUp" | "PageDown" | "Home" | "End" => field::is_field(p, n),
        " " => clicks(p, n, true) || is_html_of(p, n, &is_control),
        _ => is_html_of(p, n, &is_control),
    }
}
pub fn key_up(vm: &mut Vm, key: &Key) -> Res<()> {
    in_focus(vm, |vm| up(vm, key))
}
fn up(vm: &mut Vm, key: &Key) -> Res<()> {
    set_mod(vm, key, false);
    let n = listener(page(vm));
    let go = send(vm, "keyup", n, key, key.number(), false)?;
    if key.key == " " {
        let p = page(vm);
        let space = p.part::<Ui>().space_on.take();
        if space.is_some() {
            p.states += 1;
        }
        if go && space == Some(n) {
            synthetic_click(vm, n, true)?;
        }
    }
    Ok(())
}
/// Tells the page of a key at `n` around something that is done by it.
pub fn strike(vm: &mut Vm, n: NodeId, key: &Key, what: impl FnOnce(&mut Vm) -> Res<()>) -> Res<()> {
    send(vm, "keydown", n, key, key.number(), false)?;
    if let Some(c) = key.text().and_then(|t| t.chars().next()) {
        send(vm, "keypress", n, key, c as u32, false)?;
    }
    what(vm)?;
    send(vm, "keyup", n, key, key.number(), false).map(|_| ())
}
/// Types a text key by key, as a keyboard would.
pub fn type_text(vm: &mut Vm, text: &str) -> Res<()> {
    for c in text.chars() {
        let key = Key::letter(c);
        key_down(vm, &key, false)?;
        key_up(vm, &key)?;
    }
    Ok(())
}

/// The first element whose `accesskey` this is gets the focus and a click.
fn access(vm: &mut Vm, c: &str) -> Res<()> {
    let p = page(vm);
    let doc = p.doc();
    let found = p.dom.descendants(doc).find(|&n| {
        p.dom
            .attr(n, &local_name!("accesskey"))
            .is_some_and(|k| k.words().iter().any(|w| w.eq_ignore_case(c)))
    });
    let Some(n) = found else { return Ok(()) };
    if focus::is_disabled(p, n) {
        return Ok(());
    }
    // An option is chosen by its key, which its list has the focus for.
    let is_option = p.dom.is_html(n, &local_name!("option"));
    let list = crate::choice::select_of(&p.dom, n).filter(|_| is_option);
    if let Some(select) = list {
        let is_multiple = p.dom.has_attr(select, &local_name!("multiple"));
        focus::focus(vm, select, true)?;
        return match is_multiple {
            true => crate::forms::choose_by_user(vm, n),
            false => crate::forms::choose_alone_by_user(vm, n),
        };
    }
    focus::focus(vm, n, true)?;
    synthetic_click(vm, n, true)?;
    Ok(())
}
fn command(vm: &mut Vm, c: &str) -> Res<()> {
    match c {
        "a" | "A" => commands::select_all(vm),
        "c" | "C" => {
            commands::clip(vm, "copy")?;
        }
        "x" | "X" => {
            commands::clip(vm, "cut")?;
        }
        "v" | "V" => {
            let t = page(vm).part::<Ui>().clipboard.0.clone();
            commands::paste(vm, &t)?;
        }
        "b" | "B" => commands::by_key(vm, "bold")?,
        "i" | "I" => commands::by_key(vm, "italic")?,
        "u" | "U" => commands::by_key(vm, "underline")?,
        "z" | "Z" => {
            let redo = mods(vm).shift;
            commands::by_key(vm, if redo { "redo" } else { "undo" })?;
        }
        "y" | "Y" => commands::by_key(vm, "redo")?,
        _ => {}
    }
    Ok(())
}

// ---- Where what is typed goes ----

/// Makes an edit in the control with the focus, or where the caret is. False
/// when nothing was done.
pub fn edit(vm: &mut Vm, e: &Edit, by_script: bool) -> Res<bool> {
    if let Some(n) = field::focused(page(vm)) {
        return field::edit(vm, n, e, by_script);
    }
    if !by_script && !editing::is_active(vm) {
        return Ok(false);
    }
    editing::edit(vm, e, by_script)
}

/// Whether Enter or Space clicks an element.
fn clicks(p: &Page, n: NodeId, space: bool) -> bool {
    if is_html_of(p, n, &[local_name!("button")]) || focus::is_details_summary(p, n) {
        return true;
    }
    if crate::ui::is_link(p, n) {
        return !space;
    }
    if !is_html_of(p, n, &[local_name!("input")]) {
        return false;
    }
    let kind = input_type(p, n);
    matches!(
        &*kind,
        "button" | "submit" | "reset" | "image" | "color" | "file"
    ) || (space && matches!(&*kind, "checkbox" | "radio"))
}
fn input_type(p: &Page, n: NodeId) -> String {
    p.dom
        .attr(n, &local_name!("type"))
        .map(|t| t.to_ascii_lower().to_str())
        .unwrap_or_default()
}
/// What a key does when nobody objects.
fn default(vm: &mut Vm, key: &Key, first: NodeId) -> Res<()> {
    let n = listener(page(vm));
    let shift = mods(vm).shift;
    match &*key.key {
        "Tab" => {
            crate::ui::gone_on(page(vm));
            focus::tab(vm, shift).map(|_| ())
        }
        "Escape" => crate::closing::close_last(vm).map(|_| ()),
        "Enter" if clicks(page(vm), n, false) => synthetic_click(vm, n, true).map(|_| ()),
        // The button must have had the key from the beginning.
        " " if clicks(page(vm), n, true) => {
            if n != first {
                return Ok(());
            }
            page(vm).part::<Ui>().space_on = Some(n);
            page(vm).states += 1;
            Ok(())
        }
        "Enter" if is_html_of(page(vm), n, &[local_name!("input")]) => {
            if !editing::ask(vm, n, "insertLineBreak", Value::NULL, Value::NULL, &[])? {
                return Ok(());
            }
            field::commit(vm, n)?;
            if input_type(page(vm), n) == "search" {
                crate::event::fire(vm, Target::Node(n), "search", crate::event::BUBBLES)?;
            }
            crate::navigation::pressed(vm, true);
            crate::submit::submit_by_return(vm, n)
        }
        _ => typed(vm, key),
    }
}
/// What a key does to a text.
fn typed(vm: &mut Vm, key: &Key) -> Res<()> {
    let m = *mods(vm);
    let unit = if m.ctrl || m.alt {
        Unit::Word
    } else if m.meta {
        Unit::Line
    } else {
        Unit::Char
    };
    let delete = |back| Edit::Delete { back, unit };
    let e = match &*key.key {
        "Enter" if m.shift => Edit::Line,
        "Enter" => Edit::Paragraph,
        "Backspace" => delete(true),
        "Delete" => delete(false),
        "ArrowUp" | "ArrowDown" => {
            let up = key.key == "ArrowUp";
            let Some(n) = focus::focused(page(vm)) else {
                return Ok(());
            };
            if !field::arrow(vm, n, up, false)? && field::is_field(page(vm), n) {
                field::go_line(vm, n, up, m.shift);
            }
            return Ok(());
        }
        "ArrowLeft" | "ArrowRight" | "Home" | "End" => {
            let back = matches!(&*key.key, "ArrowLeft" | "Home");
            let unit = if key.key.starts_with("Arrow") {
                unit
            } else {
                Unit::Line
            };
            if let Some(n) = field::focused(page(vm)) {
                field::go(vm, n, back, unit, m.shift);
            } else if let (true, Some(n)) = (key.key.starts_with("Arrow"), focus::focused(page(vm)))
            {
                if field::arrow(vm, n, back, true)? {
                    return Ok(());
                }
            }
            if editing::is_active(vm) {
                editing::go(vm, back, unit, m.shift);
            }
            return Ok(());
        }
        _ => match key.text() {
            Some(t) if !m.alt => Edit::Text(t.into()),
            _ => return Ok(()),
        },
    };
    edit(vm, &e, false)?;
    // Whoever has scrolled away from a field comes back by writing in it.
    if let Some(n) = field::focused(page(vm)) {
        let rest = crate::boxes::scroll::Rest::CenterIfHidden;
        crate::boxes::scroll::into_view(vm, n, [rest; 2], false, Pace::Auto);
    }
    Ok(())
}

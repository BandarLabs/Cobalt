//! Filling in a page's controls from somewhere else.
//!
//! Browse has its own way to fill in a form on electronic ink: a screen for
//! the form with the reader's own keyboard. What was entered there is brought
//! to the page's controls here, with the events that typing and tapping in the
//! page would have sent.

use crate::editing::{Edit, Unit};
use crate::forms;
use crate::page::page;
use crate::typing::{edit, key_down, key_up, Key};
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Res, Vm};
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq)]
pub enum Entry {
    Text(String),
    /// Whether it is ticked, or an option chosen.
    Checked(bool),
    /// The value of one of [`crate::control::Control::suggestions`].
    Suggested(String),
    /// The value of the option or of the radio button in the group.
    Chosen(String),
    /// The files that were picked for an `<input type=file>`.
    Files(Vec<Picked>),
}
/// A file that somebody has picked for a page to have.
#[derive(Clone, PartialEq)]
pub struct Picked {
    pub name: String,
    /// Such as `image/png`. Empty when nobody knows.
    pub kind: String,
    /// In milliseconds since 1970.
    pub modified: f64,
    pub data: Arc<Vec<u8>>,
}
impl Eq for Picked {}

// It may be a password, and whoever writes down what went wrong need not have
// it.
impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Entry::Text(t) => write!(f, "Text({} bytes)", t.len()),
            Entry::Checked(on) => write!(f, "Checked({on})"),
            Entry::Suggested(_) => f.write_str("Suggested"),
            Entry::Chosen(_) => f.write_str("Chosen"),
            Entry::Files(all) => write!(f, "Files({})", all.len()),
        }
    }
}

/// What the name of a control begins with in the page that is handed over: a
/// name leads an entry back to its control as a mark does a tap.
const NAME: &str = "kobo-";

/// The name that stands for a control, with its own name after it.
pub fn marked_name(n: NodeId, own: Option<&str>) -> String {
    match own {
        Some(own) => format!("{NAME}{}-{own}", n.raw()),
        None => format!("{NAME}{}", n.raw()),
    }
}
/// Takes such a name apart into the control's number and its own name.
pub fn unmark_name(name: &str) -> Option<(u32, Option<&str>)> {
    let rest = name.strip_prefix(NAME)?;
    let (number, own) = match rest.split_once('-') {
        Some((number, own)) => (number, Some(own)),
        None => (rest, None),
    };
    Some((number.parse().ok()?, own))
}

/// Fills a password in one operation. Preserve its redaction even if a script
/// later reveals it as text. A subsequent human edit marks it as new again.
pub fn password(vm: &mut Vm, n: NodeId, value: &Text) -> Res<()> {
    let p = page(vm);
    if !matches!(
        crate::control::kind(p, n),
        Some(crate::control::Kind::Secret(_))
    ) {
        return Ok(());
    }
    crate::control::note_secret(p, n);
    forms::write_by_user(vm, n, value, "insertReplacementText")?;
    forms::control(page(vm), n).by_user = false;
    Ok(())
}

/// Brings one control to what was entered. Does nothing where it says that
/// already, so a whole form can be brought over after each change.
pub fn fill(vm: &mut Vm, n: NodeId, entry: &Entry) -> Res<()> {
    match entry {
        Entry::Text(text) => {
            crate::control::note_secret(page(vm), n);
            crate::focus::focus(vm, n, true)?;
            if crate::control::kind(page(vm), n) == Some(crate::control::Kind::Editor) {
                return write_in(vm, n, text);
            }
            let had = crate::field::shown(page(vm), n).to_str();
            if had == *text {
                return Ok(());
            }
            // Many pages look for suggestions when a key goes up. All the text
            // comes at once, so its last letter stands for the others.
            let key = match text.chars().last() {
                Some(c) if !had.starts_with(text.as_str()) => Key::letter(c),
                _ => Key::named("Backspace"),
            };
            crate::typing::strike(vm, n, &key, |vm| {
                forms::set_by_user(vm, n, &Text::from(text.as_str()))
            })
        }
        Entry::Suggested(value) => {
            crate::focus::focus(vm, n, true)?;
            forms::write_by_user(vm, n, &Text::from(value.as_str()), "insertReplacementText")
        }
        Entry::Checked(on) if page(vm).dom.is_html(n, &local_name!("option")) => {
            if crate::choice::is_selected(page(vm), n) != *on {
                forms::choose_by_user(vm, n)?;
            }
            Ok(())
        }
        Entry::Checked(on) => {
            if forms::shown(vm, n).checked == Some(!on) {
                crate::ui::tap(vm, n, (0.0, 0.0))?;
            }
            Ok(())
        }
        Entry::Files(files) => forms::pick_files(vm, n, files),
        Entry::Chosen(value) => {
            let value = Text::from(value.as_str());
            let p = page(vm);
            if p.dom.is_html(n, &local_name!("select")) {
                crate::focus::focus(vm, n, true)?;
                let p = page(vm);
                let option = p.dom.descendants(n).find(|&o| {
                    p.dom.is_html(o, &local_name!("option"))
                        && p.dom
                            .attr(o, &local_name!("value"))
                            .cloned()
                            .unwrap_or_else(|| Text::from(p.dom.text_of(o).to_str().trim()))
                            == value
                });
                return match option {
                    Some(o) => forms::choose_by_user(vm, o),
                    None => Ok(()),
                };
            }
            // The group are the others, and it may be this one that was chosen.
            let all = forms::group(p, n).into_iter().chain([n]);
            let button = { all }.find(|&r| {
                p.dom
                    .attr(r, &local_name!("value"))
                    .map_or(&*value.to_str() == "on", |v| *v == value)
            });
            match button {
                Some(r) if forms::shown(vm, r).checked == Some(false) => {
                    crate::ui::tap(vm, r, (0.0, 0.0))
                }
                _ => Ok(()),
            }
        }
    }
}

/// Brings a part of the page that is written in to what was entered. More at
/// the end is typed behind what is there, which keeps the looks and links of
/// that. Any other change is new text for all of it.
fn write_in(vm: &mut Vm, host: NodeId, text: &str) -> Res<()> {
    let had = crate::control::written(page(vm), host);
    if had == text {
        return Ok(());
    }
    let more = match text.strip_prefix(had.as_str()) {
        Some(more) => {
            crate::editing::put_caret(vm, host, None);
            more
        }
        None => {
            crate::editing::enter(vm, host);
            crate::editing::select_all(vm);
            text
        }
    };
    if more.is_empty() {
        let all = Edit::Delete {
            back: true,
            unit: Unit::Char,
        };
        return edit(vm, &all, false).map(|_| ());
    }
    for (i, line) in more.split('\n').enumerate() {
        if i > 0 {
            edit(vm, &Edit::Paragraph, false)?;
        }
        if !line.is_empty() {
            edit(vm, &Edit::Text(Text::from(line)), false)?;
        }
    }
    Ok(())
}

/// Sends a form off: by its button, or by Return in one of its fields.
pub fn send(vm: &mut Vm, n: NodeId) -> Res<()> {
    if forms::is_submit_button(page(vm), n) {
        return crate::ui::tap(vm, n, (0.0, 0.0));
    }
    crate::focus::focus(vm, n, true)?;
    let enter = Key::named("Enter");
    let p = page(vm);
    if p.dom.is_html(n, &local_name!("textarea"))
        && matches!(
            crate::control::enter_hint(p, n).as_deref(),
            Some("search" | "go" | "send")
        )
    {
        crate::typing::send_query(vm, &enter, n)?;
    } else {
        key_down(vm, &enter, false)?;
    }
    key_up(vm, &enter)
}

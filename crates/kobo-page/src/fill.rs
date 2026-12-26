//! Filling in a page's controls from somewhere else.
//!
//! Browse has its own way to fill in a form on electronic ink: a screen for
//! the form with the reader's own keyboard. What was entered there is brought
//! to the page's controls here, with the events that typing and tapping in the
//! page would have sent.

use crate::forms;
use crate::page::page;
use crate::typing::{key_down, key_up, Key};
use kobo_dom::{local_name, NodeId, Text};
use kobo_js::{Res, Vm};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Text(String),
    Checked(bool),
    /// The value of the option or of the radio button in the group.
    Chosen(String),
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

/// Brings one control to what was entered. Does nothing where it says that
/// already, so a whole form can be brought over after each change.
pub fn fill(vm: &mut Vm, n: NodeId, entry: &Entry) -> Res<()> {
    match entry {
        Entry::Text(text) => {
            crate::focus::focus(vm, n, true)?;
            let had = forms::value_of(page(vm), n).to_str();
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
        Entry::Checked(on) => {
            if forms::shown(vm, n).checked == Some(!on) {
                crate::ui::tap(vm, n, (0.0, 0.0))?;
            }
            Ok(())
        }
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

/// Sends a form off: by its button, or by Return in one of its fields.
pub fn send(vm: &mut Vm, n: NodeId) -> Res<()> {
    if forms::is_submit_button(page(vm), n) {
        return crate::ui::tap(vm, n, (0.0, 0.0));
    }
    crate::focus::focus(vm, n, true)?;
    let enter = Key::named("Enter");
    key_down(vm, &enter, false)?;
    key_up(vm, &enter)
}

//! The rules for the buttons and marks that scroll something: which side each
//! button is for, and which state each of them is in.
//!
//! The matcher knows only of elements. What it finds for these parts is gone
//! through once more here, before the rules of an element are put in order.
//! Pages without such parts never come by.

use super::cascade::{Mode, Styles};
use super::decl::Name;
use super::matching::{Hit, Source};
use super::props;
use crate::boxes::markers::{self, Stand, Which};
use crate::page::{page, Page};
use kobo_dom::select::PseudoElement;
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::LazyLock;

thread_local! {
    static SPOKEN: Cell<bool> = const { Cell::new(false) };
}
/// Some style has spoken of such a part.
pub fn begin() {
    SPOKEN.with(|s| s.set(true));
}
/// Whether any style ever has.
pub fn is_any() -> bool {
    SPOKEN.with(Cell::get)
}

/// The sides of a box, from the upper one on, as buttons are called by them.
pub const SIDES: [&str; 4] = ["up", "right", "down", "left"];
/// The side that a button is for, in an element whose lines go like this.
/// `None` is for the one that stands for all of them.
pub fn side(arg: &str, m: &Mode) -> Option<usize> {
    let start = match m.vertical {
        true if m.block_from_far => 1,
        true => 3,
        false => 0,
    };
    let along = match (m.vertical, m.right_to_left != m.upward) {
        (false, false) => 3,
        (false, true) => 1,
        (true, false) => 0,
        (true, true) => 2,
    };
    Some(match arg {
        "block-start" => start,
        "block-end" => (start + 2) % 4,
        "inline-start" => along,
        "inline-end" => (along + 2) % 4,
        _ => return SIDES.iter().position(|s| *s == arg),
    })
}
fn is_logical(arg: Option<&Rc<str>>) -> bool {
    arg.is_some_and(|a| a.starts_with("block-") || a.starts_with("inline-"))
}
/// The part that a rule or a script means by one of these, where the side is
/// told by the way the lines of the element go.
pub fn physical(p: &Rc<PseudoElement>, m: &Mode) -> Rc<PseudoElement> {
    let arg = p.arg.as_deref().filter(|_| &*p.name == "scroll-button");
    let is_so = is_logical(p.arg.as_ref());
    match arg.filter(|_| is_so).and_then(|a| side(a, m)) {
        Some(i) => Rc::new(PseudoElement {
            name: p.name.clone(),
            arg: SIDES.get(i).map(|s| (*s).into()),
        }),
        None => p.clone(),
    }
}
/// The name by which the styles of a part are asked for.
pub fn name_of(w: Which) -> PseudoElement {
    let (name, arg) = match w {
        Which::Group => ("scroll-marker-group", None),
        Which::Mark => ("scroll-marker", None),
        Which::Column(s) => ("scroll-marker", Some(COLUMNS[s as usize])),
        Which::Button(i) => ("scroll-button", SIDES.get(usize::from(i)).copied()),
    };
    PseudoElement {
        name: name.into(),
        arg: arg.map(Into::into),
    }
}
/// The marks of the columns before the one that is seen, of that one and of
/// those after it. They have the same rules but for their states.
const COLUMNS: [&str; 3] = ["column", "column-now", "column-later"];

fn part_of(p: &Styles, which: u16) -> Option<&Rc<PseudoElement>> {
    let i = usize::from(which).checked_sub(1)?;
    p.pseudos.get(i).filter(|p| p.steers())
}
fn has_group(h: &Hit) -> bool {
    static GROUP: LazyLock<u16> = LazyLock::new(|| props::id("scroll-marker-group"));
    let is = |n: &Name| matches!(n, Name::Long(p) if *p == *GROUP);
    h.source.with(|b| b.list.iter().any(|d| is(&d.name)))
}
/// Whether rules that were found speak of such parts of an element, and
/// whether one has to know which way its lines go.
pub fn spoken(p: &Page, all: &[(u16, Hit)], late: &[(u16, Hit)]) -> Option<bool> {
    let s = p.part_ref::<Styles>()?;
    let mut any = false;
    let mut logical = false;
    for p in all.iter().chain(late).filter_map(|h| part_of(s, h.0)) {
        any = true;
        logical |= is_logical(p.arg.as_ref());
    }
    let any = any || all.iter().any(|h| h.0 == 0 && has_group(&h.1));
    any.then_some(logical)
}
/// Gives each rule for such a part to those it is for as they are now.
pub fn sort_out(
    vm: &mut Vm,
    n: NodeId,
    m: &Mode,
    all: &mut Vec<(u16, Hit)>,
    late: &mut Vec<(u16, Hit)>,
) {
    let grouped = all.iter().any(|h| h.0 == 0 && has_group(&h.1));
    let mut out = [parted(vm, n, m, all), parted(vm, n, m, late)];
    // What is usual for one that no style of the page speaks of is of no use.
    let own = out.iter().flatten().filter(|h| h.1.author);
    let authored: Vec<Which> = own.map(|h| h.0).collect();
    let mut known: Vec<(Which, u16)> = Vec::new();
    for (list, out) in [all, late].into_iter().zip(&mut out) {
        for (one, hit) in out.drain(..) {
            if !authored.contains(&one) && !(grouped && one == Which::Group) {
                continue;
            }
            let at = known.iter().find(|k| k.0 == one).map(|k| k.1);
            let number = at.unwrap_or_else(|| {
                let i = super::cascade::pseudo(vm, &Rc::new(name_of(one)));
                known.push((one, i));
                i
            });
            list.push((number, hit));
        }
    }
}
/// Takes the rules for such parts out of a list, each with those it is for.
fn parted(vm: &mut Vm, n: NodeId, m: &Mode, list: &mut Vec<(u16, Hit)>) -> Vec<(Which, Hit)> {
    let p = &*page(vm);
    let Some(s) = p.part_ref::<Styles>() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    list.retain(|(which, hit)| {
        let Some(e) = part_of(s, *which) else {
            return true;
        };
        let ones: Vec<Which> = match (&*e.name, e.arg.as_deref()) {
            ("scroll-marker-group", _) => vec![Which::Group],
            ("scroll-marker", None) => vec![Which::Mark],
            ("scroll-marker", Some(_)) => {
                let all = [Stand::Before, Stand::Now, Stand::After];
                all.map(Which::Column).into()
            }
            (_, Some("*")) => (0..4).map(Which::Button).collect(),
            (_, arg) => {
                let i = arg.and_then(|a| side(a, m));
                i.map(|i| Which::Button(i as u8)).into_iter().collect()
            }
        };
        for one in ones {
            let fits = match &hit.source {
                Source::Rule(ix, e) => ix.entries.get(*e as usize).is_some_and(|e| {
                    let is = |s| markers::is_in(p, n, one, s);
                    e.selector().fits_part(&is)
                }),
                _ => true,
            };
            if fits {
                out.push((one, hit.clone()));
            }
        }
        false
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_is_for_the_side_that_the_lines_say() {
        let mut m = Mode {
            vertical: false,
            block_from_far: false,
            upward: false,
            right_to_left: false,
            upright: false,
        };
        assert_eq!(side("block-start", &m), Some(0));
        assert_eq!(side("inline-start", &m), Some(3));
        m.right_to_left = true;
        assert_eq!(side("inline-start", &m), Some(1));
        assert_eq!(side("left", &m), Some(3));
        (m.vertical, m.block_from_far, m.right_to_left) = (true, true, false);
        assert_eq!(side("block-start", &m), Some(1));
        assert_eq!(side("block-end", &m), Some(3));
        assert_eq!(side("inline-end", &m), Some(2));
        assert_eq!(side("*", &m), None);
    }
}

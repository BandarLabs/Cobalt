//! `<meta name=viewport>`: how wide the window is that a page is laid out for
//! on a small screen. A page made for a wide one is laid out wide and shown
//! smaller.
//!
//! Its text is small then, and on paper nobody pinches a page to read a line.
//! So each page is tried at the width of the screen first, also one that asks
//! for more, and only one that does not fit there gets its wide window.

use crate::boxes::{self, Boxes};
use crate::page::{page, Page, Part};
use kobo_dom::{local_name, NodeId};
use kobo_js::Vm;
use std::any::Any;

/// What pages are laid out for that say nothing and do not fit.
const DESK: f64 = 980.0;
/// A page that is this much wider than the screen is made for a desk. One that
/// is a little too wide is shown a little smaller.
const FAR: f64 = 1.3;

#[derive(Default)]
struct Viewport {
    /// The size of the screen in CSS pixels.
    screen: [u32; 2],
    /// The width a page needs that has shown that it does not fit.
    wide: Option<f64>,
    /// What the page asks for, and the version of the tree it was read from.
    /// Scripts ask for sizes far more often than the tree changes.
    asks: Option<(u64, Option<String>)>,
}
impl Part for Viewport {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The screen has this size.
pub fn set(p: &mut Page, width: u32, height: u32) {
    p.part::<Viewport>().screen = [width, height];
    (p.options.width, p.options.height) = (width, height);
}
/// By how much the page is shown smaller, 1 for not at all.
pub fn zoom(p: &Page) -> f64 {
    let screen = p.part_ref::<Viewport>().map_or(0, |v| v.screen[0]);
    match screen {
        0 => 1.0,
        w => f64::from(w) / f64::from(p.options.width.max(1)),
    }
}

/// What the page asks for: the last one that says anything counts.
fn written(p: &mut Page) -> Option<String> {
    let version = p.dom.version;
    if let Some((of, text)) = &p.part::<Viewport>().asks {
        if *of == version {
            return text.clone();
        }
    }
    let text = read(p);
    p.part::<Viewport>().asks = Some((version, text.clone()));
    text
}
fn read(p: &Page) -> Option<String> {
    let dom = &p.dom;
    let html = dom.document_element(p.main_doc())?;
    let head = local_name!("head");
    let head: NodeId = dom.child_elements(html).find(|&n| dom.is_html(n, &head))?;
    let name = |n: NodeId| {
        dom.attr(n, &local_name!("name"))
            .is_some_and(|t| t.eq_ignore_case("viewport"))
    };
    let all = dom
        .child_elements(head)
        .filter(|&n| dom.is_html(n, &local_name!("meta")) && name(n));
    let last = all.last()?;
    let t = dom.attr(last, &local_name!("content"))?;
    Some(t.to_str().to_string())
}
/// The width a page asks for on a screen so wide.
fn asked(text: &str, screen: f64) -> Option<f64> {
    let (mut width, mut scale) = (None, None);
    for part in text.split([',', ';']) {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().to_ascii_lowercase();
        let end = value
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(value.len());
        let number = value[..end].parse::<f64>().ok();
        match name.trim().to_ascii_lowercase().as_str() {
            "width" if value == "device-width" => width = Some(screen),
            "width" => width = number.map(|n| n.clamp(1.0, 10_000.0)).or(width),
            "initial-scale" => scale = number.filter(|s| (0.1..=10.0).contains(s)).or(scale),
            _ => {}
        }
    }
    match (width, scale) {
        // At its first scale the page still fills the screen.
        (Some(w), Some(s)) => Some(w.max(screen / s)),
        (Some(w), None) => Some(w),
        (None, Some(s)) => Some(screen / s),
        (None, None) => None,
    }
}
/// Gives the window the width the page asks for, before it is laid out.
pub fn settle(vm: &mut Vm) {
    let p = page(vm);
    if !p.options.small_screen {
        return;
    }
    let (w, h) = (p.options.width, p.options.height);
    let v = p.part::<Viewport>();
    if v.screen == [0, 0] {
        v.screen = [w, h];
    }
    let (screen, wide) = (v.screen, v.wide);
    let across = f64::from(screen[0]);
    let asked = written(p).and_then(|t| asked(&t, across));
    let width = match asked {
        Some(w) if w <= across => w,
        _ => wide.unwrap_or(across).max(across),
    };
    let height = f64::from(screen[1]) * width / across.max(1.0);
    let new = (width.round() as u32, height.round() as u32);
    if new != (p.options.width, p.options.height) {
        (p.options.width, p.options.height) = new;
        p.tasks.draw();
    }
}
/// Once a page is laid out: whether it has to be done again for a wider
/// window. That is so for one that says nothing and is wider than the screen.
pub fn needs_more(p: &mut Page) -> bool {
    if !p.options.small_screen {
        return false;
    }
    let doc = p.main_doc();
    let v = p.part::<Viewport>();
    let across = f64::from(v.screen[0]);
    if v.wide.is_some() {
        return false;
    }
    let Some([w, _]) = p.part::<Boxes>().whole(doc) else {
        return false;
    };
    let w = f64::from(w);
    let asked = written(p).and_then(|t| asked(&t, across));
    // One made for small screens knows what it does at its side.
    if w <= across * 1.02 || asked.is_some_and(|a| a <= across) {
        return false;
    }
    let far = w > across * FAR;
    let desk = asked.unwrap_or(DESK).max(across);
    p.part::<Viewport>().wide = Some(if far { desk } else { w });
    boxes::is_on(p)
}

#[cfg(test)]
mod tests {
    use super::asked;
    #[test]
    fn a_page_gets_the_width_it_asks_for() {
        let on = |t| asked(t, 536.0);
        assert_eq!(on("width=device-width, initial-scale=1"), Some(536.0));
        assert_eq!(on("width=1024"), Some(1024.0));
        assert_eq!(on("width=320, initial-scale=1.0"), Some(536.0));
        assert_eq!(on("initial-scale=0.5"), Some(1072.0));
        assert_eq!(on("user-scalable=no"), None);
    }
}

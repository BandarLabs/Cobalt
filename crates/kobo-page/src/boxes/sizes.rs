//! What stands in a box that is not made of the page's own text: pictures,
//! frames and controls, and how large they are by themselves.

use super::look::{Dress, Shows};
use super::looked_at;
use crate::css::{cascade, compute, props};
use crate::forms::{self, Type};
use crate::page::{page, Page};
use kobo_dom::{local_name, ns, LocalName, NodeId};
use kobo_flow::style::Font;
use kobo_flow::text::{self, Fonts};
use kobo_flow::{Kind, Natural};
use kobo_js::shape::QuickSet;
use kobo_js::Vm;

/// What there is within a box.
pub enum Inside {
    Kids,
    Nothing,
    /// A text that is no part of the tree, such as that of a button.
    Text(String),
}

fn fixed(w: f32, h: f32) -> Kind {
    Kind::Replaced(Natural {
        size: [Some(w), Some(h)],
        ratio: None,
        is_field: false,
    })
}
/// The same for a field that something is typed or chosen in.
fn field(w: f32, h: f32) -> Kind {
    Kind::Replaced(Natural {
        size: [Some(w), Some(h)],
        ratio: None,
        is_field: true,
    })
}
/// What an attribute with a count says, if it is one.
fn count(p: &Page, n: NodeId, name: &str, usual: u32, most: u32) -> u32 {
    let t = p.dom.attr(n, &LocalName::from(name));
    t.and_then(crate::number::integer)
        .filter(|x| *x >= 1.0)
        .map_or(usual, |x| x.min(f64::from(most)) as u32)
}
/// How many columns and rows a cell or a column goes over.
pub fn spans(p: &Page, n: NodeId) -> [u16; 2] {
    let Some(e) = p.dom.element(n) else {
        return [1, 1];
    };
    if e.name.ns == ns!(mathml) && &*e.name.local == "mtd" {
        // No rows at all means all that are left of the group.
        let rows = p.dom.attr(n, &LocalName::from("rowspan"));
        let is_rest = rows.and_then(crate::number::integer) == Some(0.0);
        let rows = match is_rest {
            true => 1000,
            false => count(p, n, "rowspan", 1, 1000) as u16,
        };
        return [count(p, n, "columnspan", 1, 1000) as u16, rows];
    }
    if e.name.ns != ns!(html) {
        return [1, 1];
    }
    match &*e.name.local {
        "td" | "th" => {
            let rows = p.dom.attr(n, &LocalName::from("rowspan"));
            let rows = match rows.and_then(crate::number::integer) {
                // To the end of its group.
                Some(0.0) => 0,
                _ => count(p, n, "rowspan", 1, 65_534) as u16,
            };
            [count(p, n, "colspan", 1, 1000) as u16, rows]
        }
        "col" | "colgroup" => [count(p, n, "span", 1, 1000) as u16, 1],
        _ => [1, 1],
    }
}

/// What an element is and how large by itself. It is told in `wait` if a picture
/// that comes can change that.
pub fn of(
    vm: &mut Vm,
    fonts: &dyn Fonts,
    n: NodeId,
    d: &Dress,
    wait: &mut QuickSet<NodeId>,
) -> (Kind, Inside) {
    let (mut kind, inside) = with_level_lines(vm, fonts, n, d, wait);
    if let (true, Kind::Replaced(size)) = (d.look.mode.vertical, &mut kind) {
        // A field lies along the lines like what is written in it.
        if size.is_field {
            size.size.reverse();
        }
    }
    (kind, inside)
}
fn with_level_lines(
    vm: &mut Vm,
    fonts: &dyn Fonts,
    n: NodeId,
    d: &Dress,
    wait: &mut QuickSet<NodeId>,
) -> (Kind, Inside) {
    let kids = (Kind::Box, Inside::Kids);
    let p = page(vm);
    let Some(e) = p.dom.element(n) else {
        return kids;
    };
    let tag = e.name.local.clone();
    if e.name.ns == ns!(svg) {
        return match &*tag {
            "svg" => {
                let kind = drawing(vm, n);
                let inside = match super::foreign::is_around_some(&page(vm).dom, n) {
                    true => Inside::Kids,
                    false => Inside::Nothing,
                };
                (enlarged(vm, n, kind), inside)
            }
            _ => kids,
        };
    }
    if e.name.ns != ns!(html) {
        return kids;
    }
    // One without a box has no place for a picture instead of what is in it.
    let shown = match d.shows {
        Shows::Contents => None,
        _ => super::shown::kind_of(vm, n, &d.content, wait),
    };
    if let Some(kind) = shown {
        return (enlarged(vm, n, kind), Inside::Nothing);
    }
    let p = page(vm);
    let style = &d.look.style;
    let em = style.font.size;
    let line = text::line_height(fonts, &d.look);
    // Fields are measured by the width of a usual letter.
    let letter = fonts.width(&style.font, "0");
    let kind = match &*tag {
        "br" => Kind::Break,
        "wbr" => Kind::MayBreak,
        "img" => match crate::image::words_for(p, n) {
            Some(t) => return (Kind::Box, Inside::Text(t)),
            None => picture(vm, n),
        },
        "canvas" => {
            let size = crate::canvas::pixels::size(p, n).map(|x| x as f32);
            let whole = Natural {
                size: size.map(Some),
                ratio: (size[0] > 0.0 && size[1] > 0.0).then(|| size[0] / size[1]),
                is_field: false,
            };
            Kind::Replaced(looked_at::sized(vm, n, whole))
        }
        "video" => match crate::media::film_size(p, n) {
            Some(size) => {
                let [w, h] = size.map(|s| s as f32);
                Kind::Replaced(Natural {
                    size: [Some(w), Some(h)],
                    ratio: Some(w / h),
                    is_field: false,
                })
            }
            None => poster(vm, n, wait).unwrap_or_else(|| fixed(300.0, 150.0)),
        },
        "audio" => fixed(300.0, 54.0),
        "iframe" => {
            let axis = d.fits_frame.map(|fit| fit.axis(d.look.mode.vertical));
            let [w, h] = crate::frame::sizing::natural(p, n, axis);
            fixed(w as f32, h as f32)
        }
        "embed" | "object" => {
            let has = |a: &str| p.dom.has_attr(n, &LocalName::from(a));
            let shown = crate::frame::shown_in(p, n);
            let root = shown.and_then(|doc| p.dom.document_element(doc));
            if let Some((_, size)) = crate::frame::picture_in(p, n) {
                let [w, h] = size.map(|x| x as f32);
                return (
                    Kind::Replaced(Natural {
                        size: [Some(w), Some(h)],
                        ratio: (w > 0.0 && h > 0.0).then(|| w / h),
                        is_field: false,
                    }),
                    Inside::Nothing,
                );
            }
            match (shown, root) {
                // It is as large as the drawing that it shows, like a picture.
                (_, Some(r)) if p.dom.element(r).is_some_and(is_drawing) => drawing(vm, r),
                (Some(_), _) if has("data") => fixed(300.0, 150.0),
                // One that names nothing stands for nothing.
                _ if &*tag == "embed" && !has("src") && !has("type") => fixed(0.0, 0.0),
                _ if &*tag == "embed" => fixed(300.0, 150.0),
                _ => return kids,
            }
        }
        "progress" => field(10.0 * em, em),
        "meter" => field(5.0 * em, em),
        "textarea" if d.fits => {
            // Its text is laid out like any other, so it breaks where the box
            // ends. Nothing of it is painted: the field does that.
            let mut t = written_in(p, n);
            if t.is_empty() || t.ends_with('\n') {
                // The line on which something would be typed.
                t.push('\u{200b}');
            }
            return (Kind::Box, Inside::Text(t));
        }
        "textarea" => {
            let cols = count(p, n, "cols", 20, 10_000) as f32;
            let rows = count(p, n, "rows", 2, 10_000) as f32;
            // With the room for a bar to scroll by.
            field((cols * letter).ceil() + 16.0, rows * line)
        }
        "select" if crate::picker::is_drawn_by_page(p, n) => return kids,
        "select" => {
            // Its words stand close, whatever lines are like around it.
            let m = *text::metrics(fonts, &d.look);
            let close = m.ascent.round() + m.descent.round();
            let options = crate::choice::options_of(&p.dom, n);
            let several = p.dom.has_attr(n, &local_name!("multiple"));
            let mut rows = count(p, n, "size", if several { 4 } else { 1 }, 10_000);
            let is_list = rows > 1 || several;
            // One that is kept from growing with its contents is as large as
            // if it had none, and only that side of it.
            let is_shut = style.ignores_contents[style.mode.line()];
            let most = if is_shut { 0 } else { options.len().min(500) };
            let mut shown = options;
            shown.truncate(most);
            let mut listed = Vec::new();
            if is_list {
                let hidden = crate::listed::hidden(vm, n);
                shown.retain(|o| !hidden.contains(o));
                listed = crate::listed::rows(&page(vm).dom, n, 1.0, &hidden);
                crate::listed::measured(page(vm), n, close + 2.0, hidden);
            }
            if is_shut {
                listed.clear();
            }
            let p = page(vm);
            if is_shut {
                // As many rows as it asks for, whatever there is.
            } else if d.fits && is_list {
                rows = listed.len().clamp(1, 10_000) as u32;
            } else if d.fits {
                shown = crate::choice::chosen(p, n);
                shown.truncate(1);
            }
            let p = page(vm);
            let widest = shown.iter().map(|&o| {
                let t = crate::choice::label_of(&p.dom, o).to_str().to_string();
                text::width(fonts, &style.font, &d.cased(&t, false))
            });
            let mut widest = widest.fold(0.0, f32::max).ceil();
            if listed.iter().any(|r| r.within) {
                // Those in groups stand further in, and the groups have names.
                for r in listed.iter().take(500) {
                    let t = crate::listed::text(&page(vm).dom, r);
                    let more = if r.within { crate::listed::INDENT } else { 0.0 };
                    widest = widest
                        .max((text::width(fonts, &style.font, &d.cased(&t, false)) + more).ceil());
                }
            }
            match is_list {
                true => field(widest + 4.0, rows as f32 * (close + 2.0)),
                false => {
                    // Without its own looks it has no arrow, and lines like
                    // any other text.
                    match d.bare {
                        true => field(widest, line),
                        false => field(widest + 16.0, close + 2.0),
                    }
                }
            }
        }
        "input" => {
            // Letters are narrower on average than a zero, but where all are
            // the same.
            let narrow = fonts.width(&style.font, "i") == letter;
            let letter = if narrow { letter } else { em * 0.521_25 };
            return input(vm, fonts, n, d, [line, letter]);
        }
        _ => return kids,
    };
    let is_field = matches!(&kind, Kind::Replaced(size) if size.is_field);
    // Fields are measured by their letters, which are enlarged already.
    let kind = if is_field {
        kind
    } else {
        enlarged(vm, n, kind)
    };
    (kind, Inside::Nothing)
}
/// Pictures and frames tell their sizes in dots of a page that is not enlarged,
/// and so is the size that is taken where nothing is told.
fn enlarged(vm: &mut Vm, n: NodeId, mut kind: Kind) -> Kind {
    if let Kind::Replaced(size) = &mut kind {
        let zoom = cascade::base(vm, (n, 0)).zoom as f32;
        if zoom != 1.0 {
            if size.ratio.is_none() {
                size.size = [size.size[0].or(Some(300.0)), size.size[1].or(Some(150.0))];
            }
            size.size = size.size.map(|x| x.map(|x| x * zoom));
        }
    }
    kind
}
pub(crate) fn is_drawing(e: &kobo_dom::tree::Element) -> bool {
    e.name.ns == ns!(svg) && &*e.name.local == "svg"
}
/// The words that a field shows: what was typed, or what it asks for.
fn written_in(p: &Page, n: NodeId) -> String {
    let t = forms::value_of(p, n).to_str().to_string();
    if !t.is_empty() {
        return match forms::is_text_area(&p.dom, n) {
            false if forms::input_type(&p.dom, n) == Type::Password => {
                "\u{2022}".repeat(t.chars().count())
            }
            _ => t,
        };
    }
    let asks = p.dom.attr(n, &local_name!("placeholder"));
    asks.map_or_else(String::new, |t| t.to_str().to_string())
}
/// The button of a field for files, which pages often give their own looks.
pub struct FileButton {
    pub key: Option<cascade::Key>,
    pub label: &'static str,
    pub font: Font,
    pub size: [f32; 2],
    /// The room around it, from the top on.
    pub around: [f32; 4],
    /// Its borders.
    pub widths: [f32; 4],
    /// Its ground and edge are the page's.
    pub is_styled: bool,
}
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
pub fn file_button(
    vm: &mut Vm,
    fonts: &dyn Fonts,
    n: NodeId,
    font: &Font,
    line: f32,
) -> FileButton {
    let p = page(vm);
    let several = p.dom.has_attr(n, &local_name!("multiple"));
    let mut b = FileButton {
        key: cascade::styled_part(vm, n, "file-selector-button"),
        label: if several {
            "Choose Files"
        } else {
            "Choose File"
        },
        font: font.clone(),
        size: [0.0, line],
        around: [0.0, 4.0, 0.0, 0.0],
        widths: [2.0; 4],
        is_styled: false,
    };
    let mut padding = [1.0, 6.0, 1.0, 6.0];
    if let Some(k) = b.key {
        let has = cascade::names(vm, k);
        let mut pixels = |name: String, into: &mut f32| {
            if !has.has(props::id(&name)) {
                return false;
            }
            let t = cascade::named(vm, k, &name);
            if let Some(x) = compute::pixels(&t) {
                *into = x as f32;
            }
            true
        };
        for (i, side) in SIDES.into_iter().enumerate() {
            pixels(format!("margin-{side}"), &mut b.around[i]);
            pixels(format!("padding-{side}"), &mut padding[i]);
            let drawn = has.has(props::id(&format!("border-{side}-style")));
            b.is_styled |= drawn;
            if drawn {
                pixels(format!("border-{side}-width"), &mut b.widths[i]);
            }
        }
        let was = b.font.size;
        pixels("font-size".into(), &mut b.font.size);
        pixels("letter-spacing".into(), &mut b.font.letter);
        let mut high = line * b.font.size / was.max(0.01);
        pixels("line-height".into(), &mut high);
        b.size[1] = high;
        let ground = ["background-color", "background-image"];
        b.is_styled |= ground.iter().any(|g| has.has(props::id(g)));
        for name in ["font-weight", "font-family"] {
            if has.has(props::id(name)) {
                let t = cascade::named(vm, k, name);
                match name {
                    "font-weight" => b.font.weight = t.parse().unwrap_or(b.font.weight),
                    _ => b.font.family = t.to_ascii_lowercase().into(),
                }
            }
        }
    }
    let sides = |i: usize| padding[i] + padding[i + 2] + b.widths[i] + b.widths[i + 2];
    b.size = [
        fonts.width(&b.font, b.label) + sides(1),
        b.size[1] + sides(0),
    ];
    b
}
fn input(
    vm: &mut Vm,
    fonts: &dyn Fonts,
    n: NodeId,
    d: &Dress,
    [line, letter]: [f32; 2],
) -> (Kind, Inside) {
    let (look, bare) = (&d.look, d.bare);
    let font = &look.font;
    // Those that are not measured by letters.
    let zoom = cascade::base(vm, (n, 0)).zoom as f32;
    let p = page(vm);
    let ty = forms::input_type(&p.dom, n);
    let kind = match ty {
        // A box like any other, in which pages draw a tick of their own.
        Type::Checkbox | Type::Radio if bare => return (Kind::Box, Inside::Kids),
        Type::Checkbox | Type::Radio => field(13.0 * zoom, 13.0 * zoom),
        Type::Range => field(129.0 * zoom, 16.0 * zoom),
        Type::Color => field(42.0 * zoom, 21.0 * zoom),
        Type::Image => match crate::image::words_for(p, n) {
            Some(t) => return (Kind::Box, Inside::Text(t)),
            None => picture(vm, n),
        },
        Type::File => {
            let b = file_button(vm, fonts, n, font, line);
            field(
                253.0 * zoom,
                line.max(b.around[0] + b.size[1] + b.around[2]),
            )
        }
        Type::Date | Type::Month | Type::Week => field(14.6 * letter, line),
        Type::Time => field(11.9 * letter, line),
        Type::DateTime => field(25.0 * letter, line),
        Type::Submit | Type::Reset | Type::Button => {
            let given = p.dom.attr(n, &local_name!("value"));
            let text = match (given, ty) {
                (Some(t), _) => t.to_str().to_string(),
                (None, Type::Submit) => "Submit".into(),
                (None, Type::Reset) => "Reset".into(),
                _ => String::new(),
            };
            // One without a name is as high as one with a name: this takes
            // no width, but makes a line.
            let text = match text.is_empty() {
                true => "\u{200b}".into(),
                false => text,
            };
            return (Kind::Box, Inside::Text(text));
        }
        _ => {
            let sized = !matches!(ty, Type::Number);
            let size = match sized {
                true => count(p, n, "size", 20, 10_000) as f32,
                false => 20.0,
            };
            // What is typed has to fit: lines may only be higher than usual.
            let usual = text::metrics(fonts, look).line;
            let width = match d.fits {
                true => {
                    let t = d.cased(&written_in(p, n), false).into_owned();
                    // With the room for the place where something is typed.
                    text::width(fonts, font, &t).ceil() + 1.0
                }
                false => size * letter,
            };
            field(width, line.max(usual))
        }
    };
    (kind, Inside::Nothing)
}
/// A picture that styles put before or after an element.
pub fn picture_at(vm: &mut Vm, address: &str) -> Kind {
    use crate::scene::pictures::{Gallery, Of};
    of_art(Of(vm).art(address))
}
/// A picture that is not there yet takes no room.
pub fn of_art(art: Option<crate::scene::pictures::Art>) -> Kind {
    let (size, ratio) = art.map_or(([Some(0.0); 2], None), |a| a.natural());
    Kind::Replaced(Natural {
        size,
        ratio,
        is_field: false,
    })
}
/// What is painted as large as it is told to be.
pub fn any_size() -> Kind {
    Kind::Replaced(Natural {
        size: [None; 2],
        ratio: None,
        is_field: false,
    })
}
/// The picture that a film shows before it runs, once it is there.
fn poster(vm: &mut Vm, n: NodeId, wait: &mut QuickSet<NodeId>) -> Option<Kind> {
    use crate::scene::pictures::{is_on, For, Gallery};
    let address = crate::image::poster_address(vm, n).filter(|_| is_on(vm))?;
    wait.insert(n);
    if crate::image::defer_poster(vm, n, &address) {
        return None;
    }
    let (size, ratio) = For(vm, n).art(&address)?.natural();
    let whole = Natural {
        size,
        ratio,
        is_field: false,
    };
    Some(Kind::Replaced(looked_at::sized(vm, n, whole)))
}
fn picture(vm: &mut Vm, n: NodeId) -> Kind {
    let p = page(vm);
    match crate::image::natural_size(p, n) {
        Some((size, shaped)) => {
            let told = crate::image::told_sides(p, n);
            let [w, h] = size.map(|x| x as f32);
            let whole = Natural {
                size: [told[0].then_some(w), told[1].then_some(h)],
                ratio: (shaped && w > 0.0 && h > 0.0).then(|| w / h),
                is_field: false,
            };
            Kind::Replaced(looked_at::sized(vm, n, whole))
        }
        None => Kind::Replaced(Natural {
            size: [Some(0.0), Some(0.0)],
            ratio: None,
            is_field: false,
        }),
    }
}
fn drawing(vm: &mut Vm, n: NodeId) -> Kind {
    let attr = |vm: &mut Vm, name: &str| {
        let own = page(vm).dom.attr(n, &LocalName::from(name));
        own.map(|t| t.to_str().to_string())
    };
    let mut one = |name: &str| {
        let t = attr(vm, name)?;
        // What hangs on a font or a room only counts as what a style says.
        let t = t.trim_ascii().to_ascii_lowercase();
        // The lists of drawings may begin with a comma, but no length does.
        if t.starts_with(',') {
            return None;
        }
        let (x, unit) = crate::svg::shape::number(&t).filter(|(x, _)| *x >= 0.0)?;
        let is_whole = matches!(unit, "" | "px" | "in" | "cm" | "mm" | "q" | "pt" | "pc");
        let each = is_whole.then(|| crate::svg::shape::dots(vm, None, unit, 0.0));
        Some((x * each??) as f32)
    };
    let (w, h) = (one("width"), one("height"));
    let frame = attr(vm, "viewBox").map(|t| crate::svg::numbers(&t));
    let ratio = match (w, h, frame.as_deref()) {
        (Some(w), Some(h), _) if w > 0.0 && h > 0.0 => Some(w / h),
        (_, _, Some(&[_, _, w, h])) if w > 0.0 && h > 0.0 => Some((w / h) as f32),
        _ => None,
    };
    Kind::Replaced(Natural {
        size: [w, h],
        ratio,
        is_field: false,
    })
}

#[cfg(test)]
mod tests {
    use crate::net::{Arrival, Net, Request};
    use crate::scene::pictures::Decoder;
    use crate::{LivePage, Options};
    use kobo_paint::scene::Image;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Every address is that of a picture, but those that say otherwise.
    #[derive(Default)]
    struct Pictures {
        pending: Vec<(u64, Arrival)>,
        requests: Rc<RefCell<Vec<String>>>,
    }
    impl Net for Pictures {
        fn start(&mut self, id: u64, request: Request) {
            self.requests.borrow_mut().push(request.url.to_string());
            self.pending.push(match request.url.ends_with("none") {
                true => (id, Arrival::Failed("it is not there".into())),
                false => (id, Arrival::Picture(40, 20)),
            });
        }
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            self.pending.pop()
        }
        fn busy(&self) -> bool {
            !self.pending.is_empty()
        }
    }
    #[test]
    fn a_field_is_as_large_as_what_is_in_it_where_a_page_asks_for_that() {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><style>input,textarea,select{field-sizing:content}</style>
            <input id=i placeholder=Search size=50><br><textarea id=t cols=60 rows=9></textarea>
            <br><select id=s><option>A<option>A much longer choice</select>
            <select id=l size=9><option>A<option>B<option>C</select>
            <script>
            const by = name => document.getElementById(name).getBoundingClientRect();
            const wide = name => by(name).width, high = name => by(name).height;
            function check(...all) { return all.map(Boolean).join(); }
            </script>",
        );
        p.end();
        let mut is = |script: &str| p.eval(script).expect("runs");
        // As wide as the words that say what it is for, and then as the others.
        is("var w = wide('i'); i.value = 'a'; var one = wide('i')");
        assert_eq!(
            is("check(one > 5, one < w, wide('i') === one)"),
            "true,true,true"
        );
        is("i.value = 'many more words than were in it before'");
        assert_eq!(is("check(wide('i') > w * 2)"), "true");
        is("i.value = ''");
        assert_eq!(is("check(wide('i') === w)"), "true");
        // A line for each, and one more where the next would be typed.
        is("var h = high('t'); t.value = 'a\\nb\\n'; var three = high('t')");
        is("t.style.maxWidth = '60px'; t.value = 'some words that need more than one line'");
        assert_eq!(
            is("check(h > 10, three > h * 2, wide('t') < 80, high('t') > three)"),
            "true,true,true,true"
        );
        is("var a = wide('s'); s.selectedIndex = 1");
        assert_eq!(is("check(wide('s') > a * 2, high('l') < 100)"), "true,true");
    }
    #[test]
    fn a_drawing_that_tells_no_size_grows_with_what_it_is_in() {
        let net = Box::new(crate::net::Offline::new());
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><div style='zoom: 2'><img id=i style='display: block' src=\"data:\
            image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'></svg>\"></div>",
        );
        p.end();
        p.run(Duration::from_millis(50));
        let ask = "const r = i.getBoundingClientRect(); [r.width, r.height].join()";
        assert_eq!(p.eval(ask).expect("it answers"), "600,300");
    }
    struct Nobody;
    impl Decoder for Nobody {
        fn decode(&mut self, _: &str, _: Option<&[u8]>, _: [u32; 2], _: bool) -> Option<Image> {
            None
        }
    }

    #[test]
    fn a_drawing_gets_its_natural_size_only_from_absolute_lengths() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.com/", options, net);
        p.read("<!doctype html><style>svg{width:auto;height:auto}</style><svg id=art></svg>");
        p.end();
        let ask = "['101.6Q',' 1e2pX ','-0cm','+10','2em','1vw','0%','-1',',10','10 px'].map(x=>{
            art.setAttribute('width', x);
            art.setAttribute('height', x);
            return art.clientWidth + 'x' + art.clientHeight;
        }).join()";
        assert_eq!(
            p.eval(ask).as_deref(),
            Ok("96x96,100x100,0x0,10x10,300x150,300x150,300x150,300x150,300x150,300x150")
        );
    }

    #[test]
    fn an_enlarged_page_enlarges_frames_and_drawings_that_tell_no_size_too() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://example.com/", options, net);
        p.read(
            "<!doctype html><style>iframe{border:0}</style><div style='zoom:2'>
            <iframe id=a></iframe><canvas id=b width=30 height=10></canvas><svg id=c></svg>
            <svg id=d width=30></svg></div>",
        );
        p.end();
        let ask = "[a, b, c, d].map(e => e.getBoundingClientRect())
            .map(r => r.width + ' ' + r.height).join()";
        assert_eq!(p.eval(ask).as_deref(), Ok("600 300,60 20,600 300,60 300"));
    }
    #[test]
    fn a_lazy_film_only_requests_the_current_poster_when_it_comes_near() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Pictures::default();
        let requests = net.requests.clone();
        let mut p = LivePage::new("https://example.com/", options, Box::new(net));
        p.set_decoder(Box::new(Nobody));
        p.read(
            "<!doctype html><div style='height:90000px'></div>
                <video id=v loading=lazy poster=old></video>
                <video id=w loading=lazy poster=early></video>
                <video id=u loading=lazy poster=gone></video>",
        );
        p.end();
        let mut sizes = |change: &str| {
            let ask = "[v, w].map(e => e.offsetWidth).join()";
            p.eval(&format!("{change}; {ask}")).unwrap();
            p.run(Duration::from_millis(200));
            p.eval(ask).unwrap()
        };
        assert_eq!(sizes(""), "300,300");
        assert!(requests.borrow().is_empty());
        assert_eq!(
            sizes("v.poster = 'new'; u.remove(); w.loading = 'eager'"),
            "300,40"
        );
        assert_eq!(&*requests.borrow(), &["https://example.com/early"]);
        assert_eq!(
            sizes("v.scrollIntoView()"),
            "40,40",
            "{:?}",
            requests.borrow()
        );
        assert_eq!(sizes("scrollTo(0,0); v.scrollIntoView()"), "40,40");
        assert_eq!(
            &*requests.borrow(),
            &["https://example.com/early", "https://example.com/new"]
        );
    }

    #[test]
    fn a_film_has_the_usual_size_until_the_picture_before_it_is_there() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new("https://example.com/", options, Box::<Pictures>::default());
        p.set_decoder(Box::new(Nobody));
        p.read("<!doctype html><video id=v></video><video id=w poster=none></video>");
        p.end();
        let mut sizes = |change: &str| {
            let ask = "[v, w].map(e => e.offsetWidth + ' ' + e.offsetHeight).join()";
            let first = p.eval(&format!("{change}; {ask}")).expect("it answers");
            for _ in 0..50 {
                p.step(Duration::ZERO);
            }
            [first, p.eval(ask).expect("it answers")]
        };
        assert_eq!(sizes(""), ["300 150,300 150"; 2]);
        assert_eq!(
            sizes("v.poster = 'a'"),
            ["300 150,300 150", "40 20,300 150"]
        );
        assert_eq!(sizes("v.poster = ''"), ["300 150,300 150"; 2]);
    }
    #[test]
    fn a_size_may_be_worked_out_from_what_the_contents_come_to() {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><style>#a { width: 100px } i { display: block; width: 30px;
            height: 20px }</style><div id=a><div id=b><i></i></div></div><script>
            const is = (name, t) => { b.style = ''; b.style[name] = t;
                const s = getComputedStyle(b); return parseFloat(s[name]) }</script>",
        );
        p.end();
        let mut is = |name: &str, t: &str| {
            let script = format!("is('{name}', 'calc-size({t})')");
            p.eval(&script).expect("runs")
        };
        assert_eq!(is("height", "auto, size * 2 + 1px"), "41");
        assert_eq!(is("height", "any, 50% + 7px"), "7");
        assert_eq!(is("height", "50%, size * 3"), "60");
        assert_eq!(
            is("height", "calc-size(max-content, size + 5px), size * 2"),
            "50"
        );
        assert_eq!(is("width", "min-content, size + 10%"), "40");
        assert_eq!(is("width", "fit-content, size - 90px"), "0");
        assert_eq!(is("width", "50%, size - 10px"), "40");
        assert_eq!(is("width", "20px, size * 2"), "40");
    }
    #[test]
    fn sizes_on_their_way_are_told_as_the_layout_would_have_them() {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><style>#a { width: 100px } i { display: block; width: 30px;
            height: 20px }</style><div id=a><div id=b><i></i></div></div><script>
            const is = (name, from, to, at) => {
                const m = b.animate({ [name]: [from, to] }, 100);
                m.pause(); m.currentTime = at;
                const s = getComputedStyle(b)[name]; m.cancel(); return s }</script>",
        );
        p.end();
        // There is nothing between a word and a length.
        for (at, size) in [(30, "0px"), (60, "20px")] {
            let script = format!("is('minHeight', 'auto', '20px', {at})");
            assert_eq!(p.eval(&script).expect("runs"), size);
        }
        // A share of a height that nobody named is no height.
        let script = "is('height', '10px', '50%', 50)";
        assert_eq!(p.eval(script).expect("runs"), "20px");
        p.eval("a.style.height = '60px'").expect("runs");
        assert_eq!(p.eval(script).expect("runs"), "20px");
        p.eval("a.style.height = '100px'").expect("runs");
        assert_eq!(p.eval(script).expect("runs"), "30px");
    }
    #[test]
    fn what_comes_of_a_size_counts_where_shapes_and_boxes_around_it_go_by_that() {
        let options = Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read("<!DOCTYPE html><style>b { display: block }</style><body>");
        p.end();
        // Each of these comes to 100 pixels across and down.
        let words = "<i style='display: inline-block; width: 20px'></i>";
        let around = |room: u32, basis: &str, more: u32| {
            format!(
                "<b style='width: {room}px'><b class=t style='width: fit-content; height: 100px'>
                 <b style='width: calc-size({basis}, size + {more}px)'>{words}{words}</b></b></b>"
            )
        };
        let item = |way: &str, least: &str, own: &str, inner: &str| {
            let (a, b) = match way {
                "row" => ("width", "height"),
                _ => ("height", "width"),
            };
            format!(
                "<b style='display: flex; flex-direction: {way}; {a}: 0px; {b}: 100px'>
                 <b class=t style='min-{a}: calc-size(auto, size {least}); {a}: {own}'>
                 <b style='{a}: {inner}'></b></b></b>"
            )
        };
        let mut all = vec![
            "<b class=t style='aspect-ratio: 1/2; height: 100px;
             width: calc-size(auto, size + 50px)'></b>"
                .to_string(),
            "<b class=t style='aspect-ratio: 2/1; width: 100px;
             height: calc-size(auto, size + 50px)'></b>"
                .into(),
            "<b class=t style='aspect-ratio: 2/1; width: 100px;
             min-height: calc-size(auto, size - 50px)'><b style='height: 150px'></b></b>"
                .into(),
            "<b class=t style='aspect-ratio: 1/2; height: 100px;
             min-width: calc-size(auto, size - 50px)'><b style='width: 150px'></b></b>"
                .into(),
            "<b class=t style='width: fit-content'><b style='aspect-ratio: 1/2; height: 100px;
             min-width: calc-size(auto, size - 50px)'><b style='width: 150px'></b></b></b>"
                .into(),
            // Limits in shares of what is not known yet do not count.
            "<b class=t style='width: fit-content; height: 100px'><b style='display: grid;
             box-sizing: border-box; padding: 5px; min-width: 60px;
             grid-template-columns: repeat(auto-fill, 90px);
             max-width: calc-size(min-content, size * 1000)'></b></b>"
                .into(),
        ];
        for basis in ["auto", "fit-content"] {
            all.extend([
                around(0, basis, 80),
                around(200, basis, 60),
                around(100, basis, 70),
            ]);
        }
        for way in ["row", "column"] {
            all.push(item(way, "+ 20px", "auto", "80px"));
            all.push(item(way, "+ 40px", "60px", "80px"));
            all.push(item(way, "+ 40px", "80px", "60px"));
        }
        for html in &all {
            let script = format!(
                "document.body.innerHTML = {html:?};
                 var t = document.querySelector('.t'); t.offsetWidth + ' ' + t.offsetHeight"
            );
            assert_eq!(p.eval(&script).expect("runs"), "100 100", "{html}");
        }
        // How high it may get is not known when lines are parted.
        let script = "document.body.innerHTML = `<b style='display: flex; width: 100px;
            flex-flow: column wrap; height: calc-size(auto, min(size, 100px))'>
            <b style='width: 100px; height: 60px'></b><b style='width: 100px; height: 60px'></b>
            </b>`; [...document.querySelectorAll('b b')].map(b => b.offsetLeft - b.parentNode.offsetLeft
            + ' ' + b.offsetHeight).join()";
        assert_eq!(p.eval(script).expect("runs"), "0 50,0 50");
    }
}

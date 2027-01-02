//! The page as it is laid out, for whoever paints it: every box with what it
//! is for, where it is, and the pieces of text on its lines.
//!
//! [`lay_out`] brings the boxes up to date and [`read`] shows them. All
//! places are in CSS pixels from the corner of the document, as if nothing
//! were scrolled, turned or stuck to an edge; whoever paints does that by the
//! styles. [`crate::boxes`] keeps the boxes.

use crate::boxes::{self, Boxes, Doc};
use crate::css::cascade::{self, Key};
use crate::page::{page, Page};
use kobo_dom::NodeId;
use kobo_flow::style::Look;
use kobo_flow::{Fragment, Id, Kind, Place};
use kobo_js::Vm;
use std::borrow::Cow;
use std::rc::Rc;

/// What a box is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Element(NodeId),
    Text(NodeId),
    Before(NodeId),
    After(NodeId),
    /// The first letter of a block, which has a look of its own.
    Initial(NodeId),
    /// The mark of an item of a list that stands in its first line.
    Marker(NodeId),
    /// The text that a control or a pseudo-element shows, which is no part of
    /// the tree. It is in the box of whatever shows it.
    Own(NodeId),
    /// A button or a mark that scrolls something, or the group of the marks,
    /// with its number among the boxes of the element. Below those numbers it is
    /// the tick of an option, the arrow of a control or the contents of details, see
    /// [`crate::boxes::EXTRAS`].
    Part(NodeId, u8),
}

/// The mark beside an item of a list. It takes no room, so it is no box.
#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    /// `disc`, `decimal` and so on, as `list-style-type` has it.
    pub kind: Rc<str>,
    /// What is to be written, with the space after it.
    pub text: String,
    /// Where its text ends (or begins, where lines go to the left), and the
    /// line it stands on.
    pub at: [f32; 2],
    pub look: Rc<Look>,
}

/// Lays out what has changed, and tells how large the whole page is. `None`
/// without fonts to measure text by, or when it was broken off.
pub fn lay_out(vm: &mut Vm) -> Option<[f32; 2]> {
    if !boxes::is_on(page(vm)) {
        return None;
    }
    boxes::refresh(vm);
    // What is made smaller may turn out not to fit yet, a few times at most.
    let mut done = 0;
    while !boxes::is_half_done(page(vm)) && crate::viewport::needs_more(page(vm), done) {
        boxes::refresh(vm);
        done += 1;
    }
    if boxes::is_half_done(page(vm)) {
        return None;
    }
    let p = page(vm);
    let doc = crate::frame::popup::front_doc(p);
    p.part::<Boxes>().whole(doc)
}
/// Shows the boxes, while styles can still be asked for.
pub fn read<R>(vm: &mut Vm, see: impl FnOnce(&mut Vm, &Tree) -> R) -> Option<R> {
    lay_out(vm)?;
    let main = crate::frame::popup::front_doc(page(vm));
    let tree = Tree {
        boxes: std::mem::take(page(vm).part::<Boxes>()),
        main,
    };
    let out = see(vm, &tree);
    *page(vm).part::<Boxes>() = tree.boxes;
    Some(out)
}

/// All documents that are shown: the page and those in its frames.
pub struct Tree {
    boxes: Boxes,
    main: NodeId,
}
/// One of them.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    boxes: &'a Boxes,
    d: &'a Doc,
}
impl Tree {
    pub fn page(&self) -> Option<Shown<'_>> {
        self.document(self.main)
    }
    /// The page or what is in a frame, by its document (see
    /// [`crate::frame::document_of`]).
    pub fn document(&self, doc: NodeId) -> Option<Shown<'_>> {
        Some(Shown {
            boxes: &self.boxes,
            d: self.boxes.shown(doc)?,
        })
    }
}
impl<'a> Shown<'a> {
    /// The box of the outermost element.
    pub fn root(self) -> Option<Id> {
        self.d.flow.root()
    }
    /// The window the document is laid out for.
    pub fn view(self) -> [f32; 2] {
        self.d.flow.view()
    }
    pub fn column_pieces(self, id: Id) -> Vec<[f32; 3]> {
        self.d.flow.column_pieces(id)
    }
    /// The head and the foot of a table that are there again in other columns,
    /// each with how far from its own place that is.
    pub fn column_repeats(self, table: Id) -> &'a [(Id, [f32; 2])] {
        self.d.flow.column_repeats(table)
    }
    pub(crate) fn absent_column_clip(self, id: Id) -> Option<Id> {
        self.d.flow.absent_column_clip(id)
    }
    pub(crate) fn column_ancestor_piece(
        self,
        ancestor: Id,
        child: Id,
        index: usize,
    ) -> Option<[f32; 3]> {
        self.d.flow.column_ancestor_piece(ancestor, child, index)
    }
    /// The gaps that lines are drawn in, for each piece of a box, and how far
    /// that is moved.
    pub fn gaps_in_pieces(self, id: Id) -> Vec<(Vec<kobo_flow::gaps::Gap>, [f32; 2])> {
        self.d.flow.gaps_in_pieces(id)
    }
    /// What an `offset-path` does to a box, about its corner.
    pub fn along(self, id: Id) -> Option<crate::css::matrix::M> {
        self.boxes.along(self.d, id)
    }
    /// What a sticky box holds on to.
    pub fn hold(self, id: Id) -> Option<crate::boxes::stick::Hold> {
        self.boxes.held(self.d, id)
    }
    /// How far it is moved to stay there, where things are scrolled so far.
    pub fn stuck(self, id: Id, scrolled: impl Fn(Id) -> (f64, f64)) -> [f64; 2] {
        self.boxes.stuck(self.d, id, scrolled)
    }
    /// The sticky boxes along lines that one is in.
    pub fn sticky_around(self, id: Id) -> impl Iterator<Item = Id> + 'a {
        crate::boxes::stick::in_lines_around(&self.d.flow, id)
    }
    pub fn box_of(self, n: NodeId) -> Option<Id> {
        self.boxes.id(n)
    }
    /// The box of an element and those that styles put before and after what
    /// is in it.
    #[cfg(feature = "movement")]
    pub fn boxes_of(self, n: NodeId) -> [Option<Id>; 3] {
        self.boxes.with_parts(n)
    }
    /// The body, where the whole page is painted with its background.
    pub fn giving_body(self, p: &Page, doc: NodeId) -> Option<NodeId> {
        self.boxes.giving_body(p, doc)
    }
    /// Whether a box is not shown, with all that is in it, for the way it
    /// stands to the box that it is placed by.
    pub fn is_veiled(self, id: Id) -> bool {
        self.boxes.is_veiled(self.d, id)
    }
    /// What is in a box, in the order of the page: elements, text and what
    /// the styles add. Those of a parent without a box stand in its place, and
    /// those that are laid out only for scripts are none.
    pub fn kids(self, id: Id) -> &'a [Id] {
        self.d.flow.shown_kids(id)
    }
    /// The same in the order they are painted in.
    pub fn painted_kids(self, id: Id) -> std::borrow::Cow<'a, [Id]> {
        self.d.flow.painted_kids(id)
    }
    /// The boxes that the layout made for one itself.
    pub fn made(self, id: Id) -> &'a [Id] {
        self.d.flow.made(id)
    }
    /// Whether it stands in a drawing, which says where it is.
    pub fn is_foreign(self, id: Id) -> bool {
        self.d.is_foreign(id)
    }
    /// The box around one, [`PAGE`] for the outermost.
    pub fn parent(self, id: Id) -> Id {
        self.d.flow.parent(id)
    }
    /// Whether a box is within another one, with none but boxes made by the
    /// layout between them.
    pub fn parent_is(self, id: Id, up: Id) -> bool {
        self.kids(up).contains(&id)
    }
    pub fn source(self, id: Id) -> Option<Source> {
        let (n, which) = self.d.of(id)?;
        Some(match which {
            1 => Source::Before(n),
            2 => Source::After(n),
            3 => Source::Marker(n),
            4 => Source::Initial(n),
            boxes::OWN_TEXT => Source::Own(n),
            5..=9 | boxes::markers::GROUP.. => Source::Part(n, which),
            _ if matches!(self.d.flow.kind(id), Kind::Text(_)) => Source::Text(n),
            _ => Source::Element(n),
        })
    }
    /// By which the cascade knows the styles of a box. Text has those of what
    /// it is in.
    pub fn key(self, vm: &mut Vm, id: Id) -> Option<Key> {
        for at in std::iter::once(id).chain(self.d.flow.above(id)) {
            // Boxes that the layout made itself have no styles of their own.
            let Some(source) = self.source(at) else {
                continue;
            };
            let which = match source {
                Source::Element(n) => return Some((n, 0)),
                Source::Before(_) => "before",
                Source::After(_) => "after",
                Source::Initial(_) => "first-letter",
                Source::Marker(_) => "marker",
                Source::Part(_, i) if i < boxes::markers::GROUP => {
                    *boxes::EXTRAS.get(usize::from(i).checked_sub(2)?)?
                }
                Source::Text(n) => {
                    // An element without a box of its own still has a say in how
                    // the text in it looks.
                    let around = cascade::above(vm, (n, 0));
                    if let Some(k) = around.filter(|k| !self.has_box(k.0, at)) {
                        return Some(k);
                    }
                    continue;
                }
                Source::Own(_) => continue,
                Source::Part(n, i) => {
                    let which = self.boxes.which_of(n, i)?;
                    let name = crate::css::steers::name_of(which);
                    return Some((n, cascade::pseudo(vm, &Rc::new(name))));
                }
            };
            let which = kobo_dom::select::PseudoElement {
                name: which.into(),
                arg: None,
            };
            let n = self.d.of(at)?.0;
            return Some((n, cascade::pseudo(vm, &Rc::new(which))));
        }
        None
    }
    /// Whether the first box of an element or of a part of one around a text
    /// is of this element.
    fn has_box(self, n: NodeId, text: Id) -> bool {
        let mut up = self.d.flow.above(text).filter_map(|i| self.source(i));
        match up.next() {
            Some(Source::Element(m)) => m == n,
            // Parts of elements have styles of their own.
            _ => true,
        }
    }
    /// Whether a text stands right in an element that has no box, whose styles
    /// it has all the same.
    pub fn is_without_box_around(self, vm: &mut Vm, text: Id) -> bool {
        let Some(Source::Text(n)) = self.source(text) else {
            return false;
        };
        cascade::above(vm, (n, 0)).is_some_and(|k| !self.has_box(k.0, text))
    }
    /// What the layout knows of its style: font, alignment, how it is placed.
    pub fn look(self, id: Id) -> &'a Rc<Look> {
        self.d.flow.look(id)
    }
    /// What is drawn for a part of a formula beside its letters.
    pub fn drawn(self, id: Id) -> Option<&'a kobo_flow::sums::Drawn> {
        self.d.flow.drawn(id)
    }
    pub fn kind(self, id: Id) -> &'a Kind {
        self.d.flow.kind(id)
    }
    /// What its font measures.
    pub fn metrics(self, id: Id) -> kobo_flow::Metrics {
        self.d.flow.metrics(id)
    }
    /// How far its letters stand below those around it.
    pub fn lowered(self, id: Id) -> f32 {
        self.d.flow.lowered(id)
    }
    /// Its sizes and edges, and the box it is measured from.
    pub fn place(self, id: Id) -> &'a Place {
        self.d.flow.place(id)
    }
    /// Whether it runs along lines, so that it has fragments and no one box.
    pub fn is_in_lines(self, id: Id) -> bool {
        self.d.flow.is_in_lines(id)
    }
    /// The border box: left, top, width and height. For what runs along lines
    /// ask for the fragments.
    pub fn rect(self, id: Id) -> [f32; 4] {
        let [x, y] = self.d.flow.origin(id);
        let [w, h] = self.d.flow.place(id).size;
        [x, y, w, h]
    }
    /// Whether it is the title that stands on the border of the box around it.
    pub fn is_title(self, id: Id) -> bool {
        self.d.flow.stands_on_border(id)
    }
    /// The pieces of a text, or of a box that runs along lines, one for each
    /// line or more. The first of a box has its edge at the start and the last
    /// that at the end.
    pub fn fragments(self, id: Id) -> Vec<Fragment> {
        let p = self.d.flow.place(id);
        let [x, y] = self.d.flow.origin(p.holder);
        let down = usize::from(!self.d.flow.look(id).mode.vertical);
        let more = |f: &Fragment| Fragment {
            at: [f.at[0] + x, f.at[1] + y],
            base: f.base + [x, y][down],
            ..*f
        };
        p.fragments.iter().map(more).collect()
    }
    /// What a piece of text shows.
    pub fn text(self, id: Id, f: &Fragment) -> Cow<'a, str> {
        self.d.flow.shown(id, f)
    }
    /// A piece of a text cut to some of the bytes of it.
    pub fn cut_to(self, id: Id, f: &Fragment, from: u32, to: u32) -> Option<Fragment> {
        self.d.flow.cut_to(id, f, from, to)
    }
    /// How far a box that scrolls by itself is scrolled.
    pub fn scrolled(self, n: NodeId) -> [f32; 2] {
        self.boxes.scrolled_by(n)
    }
    /// Whether a box is an item of a list, with a mark beside it perhaps.
    pub fn is_item(self, id: Id) -> bool {
        use kobo_flow::style::Display::*;
        match self.d.flow.look(id).display {
            ListItem => true,
            InlineBlock | FlowRoot => match self.source(id) {
                Some(Source::Element(n)) => self.boxes.dress(n).is_some_and(|d| d.item),
                Some(Source::Before(_) | Source::After(_)) => {
                    self.d.made.get(&id).is_some_and(|d| d.item)
                }
                _ => false,
            },
            _ => false,
        }
    }
    /// What stands at the end of the last line in a block that does not show
    /// all of them.
    pub fn end_mark(self, id: Id) -> Option<&'a kobo_flow::EndMark> {
        self.d.flow.end_mark(id)
    }
    /// Whether a box comes after the last line that is shown.
    pub fn is_hidden(self, id: Id) -> bool {
        self.d.flow.is_hidden(id)
    }
    /// The mark beside an item of a list, if there is one.
    pub fn mark(self, vm: &mut Vm, id: Id) -> Option<Mark> {
        // What styles put before or after an element can be an item as well.
        let (n, dress, own) = match self.source(id)? {
            Source::Element(n) => (n, self.boxes.dress(n)?, self.d.signs.get(&n)),
            Source::Before(n) | Source::After(n) => (n, &**self.d.made.get(&id)?, None),
            _ => return None,
        };
        let look = self.d.flow.look(id);
        // One with a title is a frame, whatever else it is called.
        if !dress.item || look.framed || boxes::lists::is_inside(dress) {
            return None;
        }
        let (text, kind) = match own.map(|s| &s.says) {
            Some(boxes::lists::Says::Nothing) => return None,
            Some(boxes::lists::Says::Text(t)) => (t.clone(), "".into()),
            _ => {
                let kind = dress.list.kind.clone();
                // One without a sign is only an item because of its picture.
                let odd = match self.source(id)? {
                    Source::Element(_) => self.d.numbers.as_ref().and_then(|all| all.get(&n)),
                    _ => self.d.made_numbers.get(&id),
                };
                let text = match odd {
                    Some(i) if boxes::lists::has_numbers(&kind) => {
                        Some(boxes::lists::numbered(vm, n, &kind, *i))
                    }
                    _ => boxes::lists::mark(vm, n, &kind),
                };
                (text.unwrap_or_default(), kind)
            }
        };
        let place = self.d.flow.place(id);
        let [x, y] = self.d.flow.origin(id);
        let (vertical, reversed) = (look.mode.vertical, look.mode.reversed);
        // Lines that go down stand beside each other.
        let ([along, across], long) = match vertical {
            true => ([y, x], place.size[1]),
            false => ([x, y], place.size[0]),
        };
        let base = self.first_line(id).unwrap_or_else(|| {
            let m = self.metrics(id);
            match vertical {
                true => across + place.border[3] + place.padding[3] + (m.ascent + m.descent) / 2.0,
                false => across + place.border[0] + place.padding[0] + m.ascent,
            }
        });
        let aside = self.d.flow.aside(id);
        let along = match reversed {
            true => along + long - aside,
            false => along + aside,
        };
        Some(Mark {
            kind,
            text: match own {
                Some(s) => s.dress.cased(&text, false).into_owned(),
                None => text,
            },
            at: match vertical {
                true => [base, along],
                false => [along, base],
            },
            look: own.map_or(&dress.text, |s| &s.dress.text).clone(),
        })
    }
    /// The line that the first text in a box stands on.
    fn first_line(self, id: Id) -> Option<f32> {
        let mut work = vec![id];
        let mut steps = 0;
        while let Some(i) = work.pop() {
            steps += 1;
            if steps > 200 {
                return None;
            }
            let look = self.d.flow.look(i);
            if i != id && (look.is_out() || look.floats()) {
                continue;
            }
            if matches!(self.d.flow.kind(i), Kind::Text(_)) {
                if let Some(f) = self.fragments(i).first() {
                    return Some(f.base);
                }
            }
            work.extend(self.d.flow.kids(i).iter().rev());
        }
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::live::{LivePage, Options};

    /// Pages with many elements take much memory in a test, so there is one of
    /// them at a time. Tells how long it took, which must not be long.
    pub fn at_length(what: impl FnOnce()) {
        let _alone = alone();
        let start = std::time::Instant::now();
        what();
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }
    pub fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }
    #[test]
    fn line_height_units_distinguish_normal_from_a_unitless_number() {
        // Average rounds a normal 10px line to 12px. A 1.15 multiplier
        // at that size remains 11.5px, including when inherited.
        let mut p = page_of(
            "<!DOCTYPE html><html style='font-size:10px'>
             <div style='height:10lh'></div>
             <div style='font-size:12px;height:10lh'></div>
             <div style='font-size:12px;height:10rlh'></div>
             <section style='line-height:1.15'><div style='height:10lh'></div>
             <div style='line-height:normal;height:10lh'></div></section>",
        );
        let script = "Array.from(document.querySelectorAll('div'), e => e.offsetHeight).join(',')";
        assert_eq!(p.eval(script).unwrap(), "120,140,120,115,120");
    }

    fn page_of(html: &str) -> LivePage {
        let options = Options {
            width: 536,
            height: 700,
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let mut p = LivePage::new(
            "https://a.test/",
            options,
            Box::new(crate::net::Offline::new()),
        );
        p.read(html);
        p.end();
        p
    }

    /// Makes each change to its page, once that has been laid out, and tells
    /// which of the boxes then stand elsewhere than if the page had been laid
    /// out from the start.
    fn stand_elsewhere(cases: &[(&str, &str)]) -> Vec<String> {
        let script = "
            const all = document.querySelectorAll('body *'), root = document.documentElement;
            const rects = () => [...all].map(e => {
                const r = e.getBoundingClientRect();
                return e.localName + ' ' + [r.x, r.y, r.width, r.height].map(Math.round);
            });
            const was = rects();
            root.style.display = 'none';
            root.offsetHeight;
            root.style.display = '';
            const now = rects();
            was.map((w, i) => w + ' is ' + now[i]).filter((_, i) => was[i] != now[i]).join()";
        let elsewhere = cases.iter().filter_map(|(html, change)| {
            let mut p = page_of(&format!(
                "<!DOCTYPE html><style>body {{ margin: 0 }}</style>{html}"
            ));
            p.eval("document.body.offsetHeight")
                .expect("it is laid out");
            p.eval(change).expect("the change is made");
            let seen = p.eval(script).expect("it is laid out again");
            (!seen.is_empty()).then(|| format!("{html} {change}: {seen}"))
        });
        elsewhere.collect()
    }

    #[test]
    fn boxes_made_around_others_go_when_those_no_longer_need_them() {
        let table = "<div id=a style='display:table'></div>";
        let elsewhere = stand_elsewhere(&[
            ("<hr id=a style='display:table-caption'>", "a.style = ''"),
            ("<div id=a style='display:table-row'></div>", "a.style = ''"),
            (
                "<div id=a style='display:table-cell'></div>x",
                "a.style = ''",
            ),
            (
                "<table><tr id=a style='display:flex'></table>",
                "a.style = ''",
            ),
            (
                "<table><tr><td id=a style='display:flow-root'></table>",
                "a.style = ''",
            ),
            ("<i id=a style='display:table'></i>", "a.innerHTML = '<rt></rt><tfoot>'; a.lastChild.outerHTML = '<b style=display:table-row></b>'; a.offsetTop; a.style.display = 'inline'"),
            (table, "a.append('x'); a.offsetTop; a.firstChild.data = ' '"),
            (table, "a.append(' '); a.offsetTop; a.firstChild.data = 'x'"),
        ]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn what_is_no_longer_laid_out_or_has_nothing_in_it_is_not_where_it_was() {
        let html = "<p id=a style='columns:3'><b>x</b></p>
            <i id=b style='position:relative;left:3px'>t</i>
            <table><colgroup id=c></colgroup><tr><td>x</table>";
        let elsewhere = stand_elsewhere(&[
            (html, "a.firstChild.style = 'column-span:all'"),
            (html, "b.textContent = ''"),
            (html, "c.innerHTML = '<col>'"),
            (
                html,
                "c.span = 5; c.offsetTop; c.innerHTML = '<col><col span=9><col>'",
            ),
        ]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn all_in_a_cell_moves_down_with_it_when_its_row_grows() {
        let html = "<table><tr><td>a<span><b style='display:table-cell'>b</b></span>
            <b style='display:table-cell'>c</b><td><p id=a></table>";
        let elsewhere = stand_elsewhere(&[(html, "a.style.height = '90px'")]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn a_line_in_columns_is_as_high_as_elsewhere_whatever_is_taken_out_of_it() {
        let mut p =
            page_of("<!DOCTYPE html><div style='columns:2;font:10px/30px a'>t<i id=a></i></div>");
        let script = "['static', 'absolute'].map(x => {
            a.style.position = x;
            return a.parentNode.offsetHeight;
        }).join()";
        assert_eq!(p.eval(script).unwrap(), "30,30");
    }
    #[test]
    fn contents_are_skipped_only_in_boxes_that_can_do_without_them() {
        let mut p = page_of(
            "<!DOCTYPE html><style>.h { content-visibility: hidden }</style>
             <table><tr><td><span>x</span><slot>x</slot><td><p>x</table>",
        );
        let script = "['span', 'slot', 'tr', 'table', 'td', 'p'].filter(x => {
            const e = document.querySelector(x), r = document.createRange();
            r.selectNodeContents(e);
            const high = () => r.getBoundingClientRect().height > 0;
            const all = [high()];
            for (e.className of ['h', '']) all.push(high());
            return all.join() != 'true,true,true';
        }).join()";
        // Neither words, nor what has no box, nor any part of a table can be as
        // large as if it were empty.
        assert_eq!(p.eval(script).unwrap(), "p");
    }
    #[test]
    fn an_item_without_a_line_is_as_high_as_its_mark() {
        let mut p = page_of(
            "<!DOCTYPE html><ul style='line-height:20px'><li><li><b></b><li><p></p>
             <li><p style='height:5px'></p><li><p style='height:50px'></p>
             <li style='list-style:none'><b></b></ul>",
        );
        let script = "[...document.querySelectorAll('li')].map(e => e.offsetHeight).join()";
        assert_eq!(p.eval(script).unwrap(), "20,20,20,20,50,0");
    }
    #[test]
    fn what_goes_from_a_box_that_is_none_takes_its_own_along_at_once() {
        // The number of the box that went is that of another by the time the
        // one around is looked at.
        let elsewhere = stand_elsewhere(&[(
            "<div id=a><b id=b style='display:contents'><u>x</u></b></div><p id=c>y</p>",
            "b.after('z'); b.firstChild.remove(); c.prepend(document.createElement('i'));
             c.firstChild.append('new')",
        )]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn only_the_rendered_legend_tells_its_used_size_when_inline() {
        let mut p = page_of(
            "<!DOCTYPE html><style>legend { width:auto }</style>
             <fieldset><legend id=ref>x</legend></fieldset>
             <fieldset><legend id=a>x</legend><legend id=b>x</legend></fieldset>
             <div><legend id=c>x</legend></div>",
        );
        let script = "
            const wanted = getComputedStyle(ref).width;
            const style = e => getComputedStyle(e);
            const shows = (e, d) => style(e).display === d && style(e).width === wanted;
            let ok = wanted !== 'auto';
            for (const d of ['inline', 'ruby', 'ruby-base', 'ruby-text',
                             'ruby-base-container', 'ruby-text-container']) {
                for (const e of [a, b, c]) e.style.display = d;
                ok = ok && shows(a, d) && style(b).width === 'auto' && style(c).width === 'auto';
                a.style.display = 'none';
                ok = ok && shows(b, d);
            }
            ok";
        assert_eq!(p.eval(script).unwrap(), "true");
    }
    #[test]
    fn a_look_that_is_the_same_by_its_styles_is_not_shared_with_other_kinds() {
        let mut p = page_of(
            "<!DOCTYPE html><style>.t { display: table-cell } p { margin: 0 }</style>
             <p>x</p><p><b class=t>x</b><br class=t>y</p><p><br class=t><b class=t>x</b>y</p>
             <div><legend class=t>x</legend><button class=t>x</button></div>",
        );
        let script = "
            const high = [...document.querySelectorAll('p')].map(e => e.offsetHeight);
            const wide = e => document.querySelector(e).offsetWidth;
            [high[1] / high[0], high[2] / high[0], wide('legend') < wide('div'),
             wide('button') < wide('div')].join()";
        assert_eq!(p.eval(script).unwrap(), "3,3,true,true");
    }
    #[test]
    fn a_box_of_only_so_many_lines_counts_them_anew_when_it_gets_another_width() {
        let html = "<div id=d style='width:200px'><div style='display:-webkit-box;
            -webkit-box-orient:vertical;-webkit-line-clamp:2'>
            <p style='width:min-content'>a<br>b</p>line</div></div>";
        let elsewhere = stand_elsewhere(&[(html, "d.style.width = '300px'")]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn a_list_to_choose_from_is_as_wide_as_what_is_left_in_it() {
        let html = "<select id=a><option>x</option><option>a longer one</option></select>";
        let elsewhere = stand_elsewhere(&[(html, "a.lastChild.remove()")]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn what_is_in_a_title_stands_as_its_styles_say() {
        let html = "<fieldset id=a><legend style='display:inline-flex'><col>x</col></legend>";
        let shown = "<legend id=a style='display:grid'></legend>";
        let elsewhere = stand_elsewhere(&[
            (html, "a.firstChild.style.display = ''"),
            (
                shown,
                "const c = document.createElement('col'); c.append('x'); a.append(c);
                 a.offsetWidth; a.style.display = ''",
            ),
        ]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn what_margins_take_up_out_of_its_box_makes_room_for_floats_that_come() {
        let html = "<div id=a><p style='height:50px;margin:0'></p>
            <div><p style='height:20px;margin:0'></p>
            <div style='margin-top:-60px;overflow:hidden'>x</div></div></div>";
        let elsewhere = stand_elsewhere(&[(
            html,
            "const f = document.createElement('p'); f.style = 'float:right;margin:0;height:30px';
             f.append('y'); a.prepend(f)",
        )]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn small_text_beside_words_goes_along_all_of_them() {
        let html = "x<ruby id=a style='writing-mode:vertical-lr'>words<rt>x</rt></ruby>";
        let elsewhere = stand_elsewhere(&[(html, "a.prepend('more ')")]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn what_is_beside_a_shadow_tree_shows_only_while_it_has_a_slot() {
        let mut p = page_of(
            "<!DOCTYPE html><div id=a><b>x</b></div><div id=c><b>x</b></div>
             <script>
             const seen = (...all) => all.map(e => e.getClientRects().length).join('');
             const b = a.firstChild, d = c.firstChild, said = [seen(b, d)];
             const root = a.attachShadow({ mode: 'open' });
             said.push(seen(b));
             b.append('more');
             said.push(seen(b));
             root.innerHTML = '<i>y</i><slot><u>z</u></slot>';
             const [i, slot] = root.children, u = slot.firstChild;
             said.push(seen(b, u));
             slot.name = 'other';
             said.push(seen(b, u));
             b.slot = 'other';
             said.push(seen(b, u));
             i.innerHTML = '<slot name=other></slot>';
             said.push(seen(b, u));
             i.firstChild.remove();
             a.style.display = 'none';
             b.slot = '';
             said.push(seen(b, u));
             a.style.display = '';
             said.push(seen(b, u));
             const by_hand = c.attachShadow({ mode: 'open', slotAssignment: 'manual' });
             by_hand.innerHTML = '<slot><u>z</u></slot>';
             const own = by_hand.firstChild;
             said.push(seen(d, own.firstChild));
             own.assign(d);
             said.push(seen(d, own.firstChild));
             own.assign();
             said.push(seen(d, own.firstChild));
             </script>",
        );
        let said = p.eval("said.join(' ')").expect("it runs");
        assert_eq!(said, "11 0 0 10 01 10 11 00 01 01 10 01");
    }
    #[test]
    fn a_table_has_cells_for_all_that_is_in_it_but_white_space() {
        let mut p = page_of(
            "<!DOCTYPE html><style>div { border-spacing: 5px }</style>
             <div style='display:table'> </div>
             <div style='display:table'><i></i></div>
             <div style='display:table'><i style='position:absolute'></i></div>
             <div style='display:table-row'><u></u></div>",
        );
        let script = "[...document.querySelectorAll('div, u')].map(d => d.offsetHeight).join()";
        assert_eq!(p.eval(script).unwrap(), "0,10,10,0,0");
        // What is left out is not where it was before.
        let script = "
            const d = document.querySelector('div'), r = document.createRange();
            const lines = x => { d.firstChild.data = x; return r.getClientRects().length };
            r.selectNodeContents(d);
            [lines('x'), lines(' ')].join()";
        assert_eq!(p.eval(script).unwrap(), "1,0");
    }
    #[test]
    fn a_box_without_a_title_makes_no_room_for_one_any_more() {
        let html = "<fieldset id=a><legend>title</legend></fieldset>";
        let elsewhere = stand_elsewhere(&[
            (html, "a.style.display = 'inline-table'"),
            (html, "a.style.writingMode = 'vertical-rl'"),
            (html, "a.firstChild.style.position = 'absolute'"),
            (html, "a.firstChild.remove()"),
            (
                "<div id=a></div><fieldset style='height:20px;aspect-ratio:1'><legend>title",
                "a.textContent = 'x'",
            ),
        ]);
        assert_eq!(elsewhere, [""; 0]);
    }
    #[test]
    fn the_end_of_a_line_stays_there_whatever_styles_say_of_it() {
        let mut p = page_of(
            "<!DOCTYPE html><style>.a{position:absolute} .f{float:left} .r{display:table-row}
             </style><div id=d>a<br id=b>b</div>",
        );
        let script = "['', 'a', 'f', 'r'].map(c => {
            b.className = c;
            return d.offsetHeight + ' ' + b.offsetLeft + ' ' + d.childNodes.length;
        }).filter((x, i, all) => x != all[0]).join()";
        assert_eq!(p.eval(script).unwrap(), "");
    }
    #[test]
    fn a_frame_that_is_moved_begins_anew_and_never_shows_what_it_is_in() {
        let html =
            "<!DOCTYPE html><div id=d><iframe id=i></iframe></div><p id=p></p><span id=b></span>";
        let mut p = page_of(html);
        let script = "
            const own = i.contentWindow, f = i;
            own.mark = 1;
            p.append(d);
            const moved = [f.contentWindow === own, f.contentWindow.mark, own.closed];
            const inner = f.contentDocument;
            inner.documentElement.append(d);
            const circle = [f.contentWindow, frames.length, inner.defaultView];
            const root = b.attachShadow({mode: 'open'});
            root.innerHTML = '<iframe></iframe>';
            const hidden = root.firstChild.contentWindow;
            b.remove();
            [moved, circle, hidden.closed].join('|')";
        assert_eq!(p.eval(script).unwrap(), "false,,true|,0,|true");
    }
    #[test]
    fn a_drawing_in_a_link_is_as_wide_as_the_height_around_the_link_makes_it() {
        let mut p = page_of(
            "<!DOCTYPE html><style>figure { margin: 0 } figure, svg { height: 100% }</style>
             <div style='display: flex'><div id=d style='height: 60px'><a><figure>
             <svg viewBox='0 0 166 60'></svg></figure></a></div></div>",
        );
        assert_eq!(p.eval("d.offsetWidth").unwrap(), "166");
    }
    #[test]
    fn what_is_in_a_column_is_not_shown_even_if_it_was_before() {
        let mut p = page_of(
            "<!DOCTYPE html><style>.on, .on col { display: block }</style>
             <table><colgroup id=g class=on><col id=c></colgroup><tr><td>a</table>",
        );
        let script = "
            const high = e => e.getBoundingClientRect().height > 0;
            const [a, b] = [0, 1].map(() => document.createElement('b'));
            a.append('x'); b.append('y'); g.append(a); c.append(b);
            const was = [high(a), high(b)];
            g.className = '';
            const now = [high(a), high(b), g.offsetWidth > 0];
            g.className = 'on';
            [was, now, high(a), high(b)].join()";
        let seen = p.eval(script).unwrap();
        assert_eq!(seen, "true,true,false,false,true,true,true");
    }
    #[test]
    fn what_stands_after_far_too_much_text_is_there_again_when_that_has_gone() {
        at_length(|| {
            let mut p = page_of("<!DOCTYPE html><p id=a></p><p>b</p><p id=c>c</p>");
            let script = "
            const high = () => c.getBoundingClientRect().height > 0;
            const was = high();
            a.textContent = ' a'.repeat(8e5);
            const seen = [was, a.offsetHeight > 1e5, high()];
            c.textContent = 'd';
            seen.push(high());
            a.textContent = 'short';
            seen.push(high(), a.offsetHeight < 100);
            seen.join(' ')";
            let seen = p.eval(script).unwrap();
            assert_eq!(seen, "true true true false true true");
        });
    }
    #[test]
    fn forms_and_radio_buttons_are_not_looked_for_in_the_whole_page() {
        at_length(|| {
            let mut p = page_of("<!DOCTYPE html><div id=d></div>");
            let script = "
            let html = '';
            for (let i = 0; i < 10000; i++)
                html += `<form><input type=radio name=n${i} checked></form>`;
            d.innerHTML = html;
            let sum = 0;
            for (const f of d.children) sum += f.childElementCount;
            for (const f of d.children) f.firstChild.value = 'v';
            sum + document.querySelectorAll(':checked').length";
            assert_eq!(p.eval(script).unwrap(), "20000");
        });
    }
    #[test]
    fn deeply_nested_text_stays_visible_and_reports_the_layout_limit() {
        for display in ["grid", "flex"] {
            let mut p = page_of(&format!(
                "<!DOCTYPE html><style>div {{ display:{display} }}</style>{}<span id=leaf>text</span>{}",
                "<div>".repeat(300),
                "</div>".repeat(300)
            ));
            assert_eq!(
                p.eval("leaf.offsetHeight > 0").unwrap(),
                "true",
                "{display}"
            );
            assert!(p
                .page()
                .console
                .iter()
                .any(|s| s.contains("Layout depth limit")));
        }
    }
    #[test]
    fn other_styles_on_every_level_of_a_deep_tree_are_worked_out_once() {
        at_length(|| {
            let mut p = page_of("<!DOCTYPE html><div id=d></div>");
            let script = "
            let at = d;
            for (let i = 0; i < 5000; i++)
                at = at.appendChild(document.createElement('i'));
            d.offsetWidth;
            for (let e = d; e; e = e.firstChild) e.style.color = 'red';
            d.offsetWidth;
            getComputedStyle(at).color";
            assert_eq!(p.eval(script).unwrap(), "rgb(255, 0, 0)");
        });
    }
    #[test]
    fn places_in_a_very_long_row_are_counted_once_and_again_when_it_changes() {
        at_length(|| {
            let html = "<!DOCTYPE html><style>i:nth-child(10000) { color: red }</style><p id=p>";
            let mut p = page_of(html);
            let script = "
            p.innerHTML = '<i></i>'.repeat(10000);
            const color = n => getComputedStyle(p.children[n]).color;
            p.offsetWidth;
            const before = [color(9999), color(9998)];
            p.prepend(document.createElement('i'));
            p.offsetWidth;
            [...before, color(10000), color(9999)].join(' ')";
            let (red, black) = ("rgb(255, 0, 0)", "rgb(0, 0, 0)");
            let wanted = format!("{red} {black} {black} {red}");
            assert_eq!(p.eval(script).unwrap(), wanted);
        });
    }
    #[test]
    fn many_changes_in_a_long_row_cost_no_more_than_looking_at_all_of_it() {
        at_length(|| {
            for rule in [".q ~ b", "b:has(~ .q)", "b:nth-child(1 of .q)"] {
                let html = format!("<!DOCTYPE html><style>{rule} {{ color: red }}</style><p id=p>");
                let mut p = page_of(&html);
                let script = "
                p.innerHTML = '<b></b>'.repeat(4000);
                p.offsetWidth;
                for (const b of p.children) b.className = 'q';
                p.offsetWidth;
                [0, 1, 3998, 3999].map(n => getComputedStyle(p.children[n]).color == 'rgb(255, 0, 0)').join()";
                let wanted = match rule {
                    ".q ~ b" => "false,true,true,true",
                    "b:has(~ .q)" => "true,true,true,false",
                    _ => "true,false,false,false",
                };
                assert_eq!(p.eval(script).unwrap(), wanted, "{rule}");
            }
        });
    }
    #[test]
    fn containers_within_each_other_do_not_ask_all_that_is_in_them_each_time() {
        at_length(|| {
            let html = "<!DOCTYPE html><style>div { container-type: inline-size }
            @container (width > 9px) { b { color: red } b::before { content: 'x' } }</style><p id=p>";
            for row in [
                "'<div><b>a</b></div>'.repeat(5000)",
                "'<div><b>a</b>'.repeat(300)",
            ] {
                let mut p = page_of(html);
                let script = format!(
                    "p.innerHTML = {row};
                p.offsetWidth;
                getComputedStyle([...document.querySelectorAll('b')].at(-1)).color"
                );
                assert_eq!(p.eval(&script).unwrap(), "rgb(255, 0, 0)");
            }
        });
    }
    #[test]
    fn text_that_a_rule_puts_before_every_element_stays_within_bounds() {
        at_length(|| {
            let text = "'xxxxxxxxx ' counter(a)".repeat(2000);
            let few = format!("<!DOCTYPE html><style>p::before {{ content: {text} }}</style>");
            let mut p = page_of(&(few.clone() + "<p id=p>a"));
            let high = |p: &mut LivePage| p.eval("p.offsetHeight").unwrap().parse::<f64>().unwrap();
            assert!(high(&mut p) > 1000.0);
            let mut p = page_of(&(few + "<p id=p>a" + &"<p>a".repeat(8000)));
            assert!(high(&mut p) < 1000.0);
        });
    }
    #[test]
    fn a_field_is_measured_once_however_many_of_its_options_change() {
        at_length(|| {
            let mut p = page_of("<!DOCTYPE html><select id=s></select>");
            let script = "
            s.innerHTML = '<option>a'.repeat(10000);
            const narrow = s.offsetWidth;
            for (const o of s.children) o.firstChild.data = 'much wider';
            s.offsetWidth > narrow";
            assert_eq!(p.eval(script).unwrap(), "true");
        });
    }
    #[test]
    fn a_page_is_no_higher_than_there_are_numbers_for() {
        let nested = "<div style='font-size:9em'>".repeat(400);
        for html in [
            "<p style='line-height:1e99'>a",
            "<p style='line-height:1e99px;font-size:1e99px'>a",
            &format!("{nested}a"),
        ] {
            let mut p = page_of(&format!("<!DOCTYPE html>{html}"));
            let high = p.eval("document.documentElement.scrollHeight < 1e12");
            assert_eq!(high.unwrap_or_default(), "true", "{html:.40}");
        }
    }

    #[test]
    fn a_frame_that_was_not_shown_is_laid_out_from_the_start() {
        let mut p = page_of(
            "<!DOCTYPE html><iframe id=f srcdoc='<p id=a>in<div id=c><i>x</i></div>'></iframe>",
        );
        p.run(std::time::Duration::from_millis(50));
        let script = "
            const d = f.contentDocument, a = d.getElementById('a'), c = d.getElementById('c');
            const high = n => n.getBoundingClientRect().height > 0;
            const all = [];
            c.style.display = 'contents';
            all.push(high(a));
            f.style.display = 'none';
            all.push(high(a));
            // What changes while nobody sees it is not lost either.
            a.style.color = d.documentElement.style.color = 'blue';
            f.style.display = '';
            all.push(high(a), high(c.firstChild));
            f.style.display = 'none';
            all.push(high(a));
            document.body.append(a);
            all.push(high(a));
            d.body.append(a);
            all.push(high(a));
            f.style.display = '';
            all.push(high(a));
            all.join()";
        let seen = p.eval(script).unwrap();
        assert_eq!(seen, "true,false,true,true,false,true,false,true");
    }
    #[test]
    fn what_is_moved_as_it_is_into_something_that_does_not_show_has_no_box_there() {
        let mut p = page_of(
            "<!DOCTYPE html><div id=h style='display:none'></div><div id=s></div>\
             <select id=c></select><p id=o><b id=b><i id=i>text</i></b>",
        );
        let script = "
            const root = s.attachShadow({ mode: 'open' });
            root.innerHTML = '<div style=display:none><slot></slot></div>';
            const boxes = () => b.getClientRects().length + i.getClientRects().length;
            const all = [];
            for (const to of [h, s, c]) {
                to.moveBefore(b, null);
                all.push(boxes());
                o.moveBefore(b, null);
                all.push(boxes());
            }
            // It is there as soon as what is around it shows.
            h.moveBefore(b, null);
            boxes();
            h.style.display = '';
            all.push(boxes());
            all.join()";
        assert_eq!(p.eval(script).unwrap(), "0,2,0,2,0,2,2");
    }
    #[test]
    fn an_inline_box_stays_parted_by_a_block_deeper_in_it_when_what_is_beside_that_changes() {
        let mut p = page_of(
            "<!DOCTYPE html><div>a <i id=a><b id=b><div>block</div></b><u id=u></u></i></div>",
        );
        let mut parts = |change: &str| {
            p.eval(change).expect("it runs");
            p.eval("[a, b].map(e => e.getClientRects().length + ' ' + e.offsetTop).join()")
                .expect("it runs")
        };
        let before = parts("");
        parts("u.textContent = 'x'");
        assert_eq!(parts("u.textContent = ''"), before);
    }
    #[test]
    fn a_first_letter_stays_set_apart_when_the_text_before_the_block_is_written_again() {
        let mut p = page_of(
            "<!DOCTYPE html><style>p::first-letter{font-size:30px}
             p::before{content:counter(n);counter-increment:n} .n::before{content:none}</style>
             <div id=w><p id=a>low</p></div>",
        );
        let mut high = |change: &str| {
            p.eval(change).expect("it runs");
            p.eval("a.offsetHeight").expect("it runs")
        };
        let before = high("");
        assert_eq!(high("w.style.width = '300px'"), before);
        assert_eq!(high("a.className = 'n'"), before);
        assert_eq!(high("a.firstChild.data = ''; a.className = ''"), before);
        assert_ne!(high("a.className = 'n'"), before);
    }
    /// All that a page says, with the marks of its lists.
    fn said(html: &str) -> Vec<String> {
        let mut p = page_of(&format!(
            "<!DOCTYPE html><style>body, ol, li {{ margin: 0; font: 10px/1 serif }}</style>{html}"
        ));
        let said = read(&mut p.vm, |vm, t| {
            let d = t.page().unwrap();
            let mut out = Vec::new();
            let mut work = vec![d.root().unwrap()];
            while let Some(i) = work.pop() {
                let all = d.fragments(i);
                let texts = all.iter().map(|f| d.text(i, f).trim().to_string());
                out.extend(texts.filter(|t| !t.is_empty()));
                out.extend(d.mark(vm, i).map(|m| m.text.trim().to_string()));
                work.extend(d.kids(i).iter().rev());
            }
            out
        });
        said.unwrap()
    }
    #[test]
    fn items_of_lists_are_numbered_by_a_counter_that_the_page_may_change() {
        let all = said(
            "<ol start=4><li>a<li style='counter-increment: list-item 5'>b
             <li value=2>c<li hidden>d<li>e</ol>",
        );
        assert_eq!(all, ["4.", "a", "9.", "b", "2.", "c", "3.", "e"]);
        let all = said("<ol reversed><li>a<li style='counter-increment: list-item -3'>b<li>c</ol>");
        assert_eq!(all, ["5.", "a", "2.", "b", "1.", "c"]);
        let all = said(
            "<ol style='list-style-position: inside'><li>a<li style='counter-set: list-item 7'>b
             <li>c</ol>",
        );
        assert_eq!(all, ["1.", "a", "7.", "b", "8.", "c"]);
    }
    #[test]
    fn a_counter_that_goes_down_to_nothing_begins_where_what_follows_asks() {
        let all = said(
            "<style>div { counter-reset: reversed(c) } p { counter-increment: c -2; margin: 0 }
             p::before { content: counter(c) }</style><div><p></p><p></p><p></p></div>",
        );
        assert_eq!(all, ["6", "4", "2"]);
    }
    #[test]
    fn what_is_quoted_has_the_marks_of_the_language_around_it() {
        let all = said("<p lang=fr><q lang=ja>a<q>b</q></q><p lang=de><q>c</q>");
        assert_eq!(all, ["«", "a", "『", "b", "』", "»", "„", "c", "“"]);
    }
    #[test]
    fn a_reader_finds_every_box_with_its_text_and_what_the_styles_add() {
        let mut p = page_of(
            "<!DOCTYPE html><style>body{margin:0} p::before{content:'> '}
             li{margin:0}</style><p>One   two <b>three</b></p>
             <ol start=3><li>a<li>b</ol>",
        );
        let said = read(&mut p.vm, |vm, t| {
            let d = t.page().unwrap();
            let mut out = Vec::new();
            let mut work = vec![d.root().unwrap()];
            while let Some(i) = work.pop() {
                for f in d.fragments(i) {
                    let t = d.text(i, &f);
                    if !t.trim().is_empty() {
                        out.push(t.to_string());
                    }
                }
                out.extend(d.mark(vm, i).map(|m| m.text));
                work.extend(d.kids(i).iter().rev());
            }
            out
        });
        let said = said.unwrap();
        assert_eq!(said, ["> ", "One two ", "three", "3. ", "a", "4. ", "b"]);
    }

    #[test]
    fn lines_of_transitional_pages_are_only_as_high_as_what_is_on_them() {
        let high = |doctype: &str| {
            let mut p = page_of(&format!(
                "{doctype}<style>div{{line-height:30px}} a{{line-height:20px}}</style>
                 <div id=d><a>a</a></div>"
            ));
            p.eval("d.offsetHeight").expect("the page answers")
        };
        assert_eq!(high("<!DOCTYPE html>"), "30");
        let transitional = "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\" \"http://www.w3.org/TR/html4/loose.dtd\">";
        assert_eq!(high(transitional), "20");
    }

    #[test]
    fn a_table_in_an_old_document_begins_anew_with_its_font_and_the_way_text_is_aligned() {
        let ask = "[t, d].map(e => getComputedStyle(e)).map(s => [s.fontSize, s.fontWeight,
            s.fontStyle, s.textAlign, s.color, s.lineHeight]).join()";
        let inside = "<style>body { font: bold italic 20px/30px serif; color: red }</style>
            <center><table id=t><tr><td id=d>a</table></center>";
        let one = |s: &str| format!("{s},{s}");
        let mut old = page_of(inside);
        let anew = one("16px,400,normal,start,rgb(255, 0, 0),normal");
        assert_eq!(old.eval(ask).unwrap(), anew);
        let mut new = page_of(&format!("<!DOCTYPE html>{inside}"));
        let going_on = one("20px,700,italic,-webkit-center,rgb(255, 0, 0),30px");
        assert_eq!(new.eval(ask).unwrap(), going_on);
        let middle = "let r = t.getBoundingClientRect(); Math.abs(r.x + r.right - innerWidth) < 2";
        assert_eq!(old.eval(middle).unwrap(), "true");
        assert_eq!(new.eval(middle).unwrap(), "true");
    }

    #[test]
    fn sides_named_by_the_way_of_writing_go_by_variables_too() {
        let mut p = page_of(
            "<!DOCTYPE html><style>:root { --a: 3px; --b: 5px; --both: 7px 9px }
             div { padding-inline: var(--a) var(--b); margin-block: var(--both);
                 inset-inline: var(--b); border-inline-width: var(--a); border-style: solid }
             #r { direction: rtl } #v { writing-mode: vertical-rl }</style>
             <div id=l></div><div id=r></div><div id=v></div>",
        );
        let ask = "[l, r, v].map(e => getComputedStyle(e)).map(s => [s.padding, s.margin,
            s.left, s.top, s.borderWidth].join('/')).join('; ')";
        assert_eq!(
            p.eval(ask).unwrap(),
            "0px 5px 0px 3px/7px 0px 9px/5px/auto/3px; \
             0px 3px 0px 5px/7px 0px 9px/5px/auto/3px; \
             3px 0px 5px/0px 7px 0px 9px/auto/5px/3px"
        );
    }

    #[test]
    fn contents_that_are_skipped_take_the_room_that_is_said_for_them() {
        let size = |css: &str| {
            let inner = "<p style='width: 30px; height: 20px; margin: 9px 0'></p>";
            let mut p = page_of(&format!(
                "<!DOCTYPE html><div style='overflow: hidden'><div id=d style='{css}'>{inner}</div></div>"
            ));
            p.eval("d.offsetWidth + 'x' + d.offsetHeight").unwrap()
        };
        let said = "contain-intrinsic-size: 50px auto 70px; float: left";
        assert_eq!(
            size(&format!("{said}; content-visibility: hidden")),
            "50x70"
        );
        assert_eq!(
            size(&format!("{said}; contain: size; display: flex")),
            "50x70"
        );
        assert_eq!(
            size(&format!("{said}; contain: size; display: grid")),
            "50x70"
        );
        assert_eq!(size(said), "30x38");
        assert_eq!(size("content-visibility: hidden; display: flex"), "520x0");
        // Margins stay within what keeps to itself.
        assert_eq!(size(""), "520x20");
        assert_eq!(size("content-visibility: auto"), "520x38");
    }

    #[test]
    fn a_size_from_before_is_forgotten_once_nobody_asks_for_it() {
        let mut p = page_of(
            "<!DOCTYPE html><div id=d style='float: left; contain-intrinsic-size: auto 5px'>
             <p style='width: 30px; height: 20px; margin: 0'></p></div><script>
             const size = () => d.offsetWidth + 'x' + d.offsetHeight</script>",
        );
        p.run(std::time::Duration::from_millis(50));
        let hidden = "d.style.contentVisibility = 'hidden'; size()";
        assert_eq!(p.eval(hidden).unwrap(), "30x20");
        // Along the lines it is as long as it was, whichever way they go.
        let turned = "d.style.writingMode = 'vertical-rl'; size()";
        assert_eq!(p.eval(turned).unwrap(), "20x30");
        p.eval("d.style.writingMode = ''").unwrap();
        let plain = "d.style.containIntrinsicSize = '5px'; size()";
        assert_eq!(p.eval(plain).unwrap(), "5x5");
        let again = "d.style.containIntrinsicSize = 'auto 5px'; size()";
        assert_eq!(p.eval(again).unwrap(), "5x5");
    }

    #[test]
    fn what_is_shown_in_a_frame_scrolls_the_page_around_it_too() {
        let mut p = page_of(
            "<!DOCTYPE html><style>* { margin: 0 }</style><div style='height: 3000px'></div>
             <iframe id=f style='height: 100px; border: 0; display: block'
                 srcdoc='<style>* { margin: 0 }</style><p style=height:900px></p><b id=b>b</b>'></iframe>
             <div style='height: 3000px'></div>",
        );
        p.run(std::time::Duration::from_millis(50));
        let ask = "let w = f.contentWindow; w.b.scrollIntoView({block: 'start'});
            let at = w.b.getBoundingClientRect().top;
            [w.scrollY, at + w.scrollY, scrollY - 3000 - Math.round(at)].join()";
        let high = p.eval("f.contentWindow.b.offsetHeight").unwrap();
        let down = high.parse::<i32>().unwrap() + 900 - 100;
        assert_eq!(p.eval(ask).unwrap(), format!("{down},900,0"));
    }

    #[test]
    fn what_scrolls_goes_as_far_as_what_is_in_it_with_margins_and_padding() {
        let reach = |css: &str, inner: &str| {
            let mut p = page_of(&format!(
                "<!DOCTYPE html><style>b {{ display: block; flex: none; width: 90px; height: 80px;
                     margin: 3px 4px 6px 8px }}</style>
                 <div id=d style='width: 50px; height: 40px; padding: 5px 7px 11px 13px;
                     position: relative; overflow: auto; {css}'>{inner}</div>"
            ));
            let ask = "d.scrollTop = d.scrollLeft = 9999; let a = [d.scrollLeft, d.scrollTop];
                d.scrollTop = d.scrollLeft = -9999;
                [d.scrollWidth, d.scrollHeight, ...a, d.scrollLeft, d.scrollTop].join()";
            p.eval(ask).unwrap()
        };
        assert_eq!(reach("", "<b></b>"), "122,105,52,49,0,0");
        assert_eq!(reach("overflow: visible", "<b></b>"), "111,88,0,0,0,0");
        assert_eq!(reach("direction: rtl", "<b></b>"), "122,105,0,49,-52,0");
        // The last message of a conversation is at the bottom.
        let up = "display: flex; flex-direction: column-reverse";
        assert_eq!(reach(up, "<b></b>"), "122,105,52,0,0,-49");
        let back = "display: flex; flex-direction: row-reverse";
        assert_eq!(reach(back, "<b></b>"), "122,105,0,49,-52,0");
        // Things that take no room have no margins either.
        let placed = "<b style='position: absolute; left: 30px; top: 40px'></b>";
        assert_eq!(reach("", placed), "128,123,58,67,0,0");
        let lines = "<p style='margin: 0; font-size: 10px; line-height: 30px'>a<br>a<br>a</p>";
        assert_eq!(reach("height: 80px; padding: 0", lines), "50,90,0,10,0,0");
    }

    #[test]
    fn a_page_is_no_longer_for_what_a_contained_box_cuts_off() {
        let high = |css: &str| {
            let mut p = page_of(&format!(
                "<!DOCTYPE html><body style='margin:0'><div style='height:900px;{css}'>
                 <p style='position:absolute;top:0;bottom:-99999px;width:1px'></p></div>"
            ));
            p.eval("document.documentElement.scrollHeight").unwrap()
        };
        for css in [
            "contain:paint",
            "contain:content",
            "content-visibility:auto",
        ] {
            assert_eq!(high(css), "900", "{css}");
        }
        assert_ne!(high("position:relative;contain:layout"), "900");
        assert_ne!(high("position:relative"), "900");
    }

    #[test]
    fn a_table_is_no_narrower_than_its_caption_and_turns_within_its_borders() {
        let mut p = page_of(
            "<!DOCTYPE html><style>body { margin: 0 } td { padding: 0 } div { height: 10px }
             table { border: 0 solid; border-spacing: 0; width: 20px }</style>
             <table id=a><caption style='width: 40px'></caption><td></table>
             <table id=b style='border-width: 1px 2px 3px 14px' dir=rtl><td id=c><div></table>
             <table id=d style='width: 90px' dir=rtl><caption id=e style='width: 40px'></caption>
             <td></table>",
        );
        let ask = "[a.offsetWidth, a.rows[0].cells[0].offsetWidth, c.offsetLeft, c.offsetWidth,
            e.getBoundingClientRect().left, e.offsetWidth].join()";
        assert_eq!(p.eval(ask).unwrap(), "40,40,0,4,50,40");
    }

    #[test]
    fn a_box_to_tick_without_its_own_looks_holds_what_the_styles_put_in_it() {
        let mut p = page_of(
            "<!DOCTYPE html><style>input{margin:0} .x{appearance:none}
             .t::before{content:'';display:block;width:20px;height:30px}</style>
             <input type=checkbox class=x><input type=radio class='x t'>
             <input id=a type=checkbox class=t>",
        );
        let sizes = "[...document.querySelectorAll('input')]
             .map(e => e.offsetWidth + 'x' + e.offsetHeight).join(' ')";
        assert_eq!(p.eval(sizes).unwrap(), "0x0 20x30 13x13");
        let later = format!("a.classList.add('x'), {sizes}");
        assert_eq!(p.eval(&later).unwrap(), "0x0 20x30 20x30");
    }

    #[test]
    fn a_hidden_field_stays_hidden_whatever_a_page_says_of_all_fields() {
        let mut p = page_of(
            "<!DOCTYPE html><style>input, audio, p { display: block }</style>
             <input id=a type=HIDDEN><audio id=b></audio><p id=c hidden>c",
        );
        let ask = "[a, b, c].map(e => getComputedStyle(e).display).join()";
        assert_eq!(p.eval(ask).unwrap(), "none,none,block");
    }

    #[test]
    fn a_button_that_cuts_off_what_is_too_much_stands_on_its_text() {
        let mut p = page_of(
            "<!DOCTYPE html><style>body { font: 14px/21px serif } p { margin: 0 }
             .x { height: 40px; line-height: 14px; padding: 0; border: 0; overflow: hidden }
             span { display: inline-block }</style>
             <p id=a>x<button class=x>Join</button></p>
             <p id=b>x<button class=x><div style='overflow: hidden'>Join</div></button></p>
             <p id=c>x<button class=x></button></p><p id=d>x<span class=x>Join</span></p>",
        );
        let ask = "[a, b, c, d].map(e => e.offsetHeight > 40).join()";
        assert_eq!(p.eval(ask).unwrap(), "false,false,true,true");
    }

    #[test]
    fn words_that_go_into_the_room_before_a_box_do_not_make_it_wider() {
        let mut p = page_of(
            "<!DOCTYPE html><style>body { font: 10px monospace } p { width: min-content }
             b { flex: none }</style><p id=o>Navigation</p>
             <p id=a style='text-indent: -9999em'>Open Navigation Menu</p>
             <p id=b style='text-indent: -30px'>Open Navigation Menu</p>
             <p id=c style='text-indent: -30px'>Navigation Menu</p>
             <p id=d style='text-indent: -9999em'>Open<br>Navigation</p>
             <p id=e style='text-indent: 20px'>i</p>
             <p id=f style='text-indent: 20px; overflow-wrap: anywhere'>iii</p>",
        );
        let wide = |p: &mut LivePage, n: &str| -> f64 {
            let w = p.eval(&format!("{n}.getBoundingClientRect().width"));
            w.unwrap().parse().unwrap()
        };
        let word = wide(&mut p, "o");
        assert_eq!(wide(&mut p, "a"), 0.0);
        assert_eq!(wide(&mut p, "b"), word);
        assert_eq!(wide(&mut p, "c"), word - 30.0);
        assert_eq!(wide(&mut p, "d"), word);
        assert_eq!(wide(&mut p, "f"), wide(&mut p, "e"));
    }

    #[test]
    fn a_soft_hyphen_is_as_wide_as_what_it_shows() {
        let mut p = page_of(
            "<!DOCTYPE html><div id=d style='width: 50px; font: 10px monospace'>\
             abcdef&shy;ghijkl</div>",
        );
        let wide = |p: &mut LivePage, from: u32, to: u32| {
            let ask = format!(
                "r = document.createRange(); r.setStart(d.firstChild, {from});
                 r.setEnd(d.firstChild, {to}); Math.round(r.getClientRects()[0].width)"
            );
            p.eval(&ask).unwrap().parse::<f64>().unwrap()
        };
        let letters = wide(&mut p, 0, 6);
        assert_eq!(wide(&mut p, 0, 3) * 2.0, letters);
        assert!(wide(&mut p, 0, 7) > letters);
        assert!(wide(&mut p, 6, 7) > 0.0);
    }

    #[test]
    fn only_what_is_seen_of_a_box_in_a_scroller_is_brought_into_view() {
        let mut p = page_of(
            "<!DOCTYPE html><style>.s { height: 200px; overflow: auto } p { margin: 0;
             height: 500px }</style><div id=o class=s><p></p><div id=i class=s>
             <p id=a style='position: relative; top: -400px'></p></div><p></p></div>",
        );
        p.eval("a.scrollIntoView()").unwrap();
        assert_eq!(
            p.eval("[i.scrollTop, o.scrollTop].join()").unwrap(),
            "0,500"
        );
        // One may also ask for the nearest scroller alone.
        p.eval("o.scrollTop = 0; a.style.top = '300px'").unwrap();
        p.eval("a.scrollIntoView({container: 'nearest'})").unwrap();
        assert_eq!(
            p.eval("[i.scrollTop, o.scrollTop].join()").unwrap(),
            "300,0"
        );
        // Nothing glides, so whoever waits for the end goes on at once.
        p.eval("o.scrollTo(0, 50).then(r => at = [r.interrupted, o.scrollTop].join())")
            .unwrap();
        assert_eq!(p.eval("at").unwrap(), "false,50");
    }

    #[test]
    fn nothing_is_placed_from_itself() {
        let mut p =
            page_of("<!DOCTYPE html><div id=o style='position:relative'><b id=s>x</b></div>");
        let ask = "[o.offsetParent === document.body, s.offsetParent === o,
            document.body.offsetParent].join()";
        assert_eq!(p.eval(ask).unwrap(), "true,true,");
    }

    /// All texts that are laid out, one after another.
    fn texts(p: &mut LivePage) -> String {
        let said = read(&mut p.vm, |_, t| {
            let d = t.page().unwrap();
            let mut out = String::new();
            let mut work = vec![d.root().unwrap()];
            while let Some(i) = work.pop() {
                for f in d.fragments(i) {
                    out.push_str(d.text(i, &f).trim());
                }
                work.extend(d.kids(i).iter().rev());
            }
            out
        });
        said.unwrap().replace(['\u{25b8}', '\u{25be}'], "")
    }

    #[test]
    fn of_closed_details_only_the_summary_is_laid_out_until_they_open() {
        let mut p = page_of(
            "<!DOCTYPE html><details id=d>a<b>b</b><summary>c</summary>d<p>e</p></details>",
        );
        assert_eq!(texts(&mut p), "c");
        p.eval("d.open = true").unwrap();
        assert_eq!(texts(&mut p), "cabde");
        p.eval("d.open = false").unwrap();
        assert_eq!(texts(&mut p), "c");
    }

    #[test]
    fn the_details_content_slot_obeys_its_own_style_and_keeps_one_summary_outside() {
        let mut p = page_of(
            "<!DOCTYPE html><style>
             .show::details-content { content-visibility:visible; color: red }
             .hide::details-content { display:none }
             </style><details id=d>a<summary id=s>b</summary><span id=x>c</span><summary>d</summary></details>",
        );
        assert_eq!(texts(&mut p), "b");
        p.eval("d.className='show'").unwrap();
        assert_eq!(texts(&mut p), "bacd");
        assert_eq!(p.eval("d.open").unwrap(), "false");
        assert_eq!(
            p.eval("getComputedStyle(x).color").unwrap(),
            "rgb(255, 0, 0)"
        );
        assert_ne!(
            p.eval("getComputedStyle(s).color").unwrap(),
            "rgb(255, 0, 0)"
        );
        assert_eq!(
            p.eval("getComputedStyle(d, '::details-content').display")
                .unwrap(),
            "block"
        );
        assert_eq!(p.eval("d.innerText.includes('c')").unwrap(), "true");
        p.eval("d.className=''; d.open=true").unwrap();
        assert_eq!(texts(&mut p), "bacd");
        p.eval("d.className='hide'").unwrap();
        assert_eq!(texts(&mut p), "b");
        assert_eq!(p.eval("d.innerText.includes('c')").unwrap(), "false");
        p.eval("s.remove()").unwrap();
        assert_eq!(texts(&mut p), "d");
    }

    #[test]
    fn the_details_slot_and_its_host_have_separate_generated_text() {
        let mut p = page_of(
            r#"<!DOCTYPE html><style>
            details::before { content: "a" }
            details::details-content::before { content: attr(data-start) }
            ::details-content::after { content: "e" }
            details::after { content: "f" }
            .flat::details-content { display:contents }
            </style><details id=d data-start=c open><summary>b</summary>d</details>"#,
        );
        assert_eq!(texts(&mut p), "abcdef");
        p.eval("d.open=false").unwrap();
        assert_eq!(texts(&mut p), "abf");
        p.eval("d.open=true; d.dataset.start='x'; d.className='flat'")
            .unwrap();
        assert_eq!(texts(&mut p), "abxdef");
    }

    #[test]
    fn counters_in_the_details_slot_come_after_the_summary() {
        let mut p = page_of(
            r#"<!DOCTYPE html><style>
            details { counter-reset: item }
            summary, details::details-content::before, span { counter-increment: item }
            details::details-content::before, details::details-content::after { content: counter(item) }
            </style><details open><span>x</span><summary>s</summary></details>"#,
        );
        assert_eq!(texts(&mut p), "s2x3");
    }

    #[test]
    fn closed_details_with_very_many_elements_show_their_first_summary_at_once() {
        // Each of them asks whether it is shown. Were all others looked at for
        // that, this would take very long.
        let _alone = alone();
        let many = "<i>a</i>".repeat(20_000);
        let mut p = page_of(&format!(
            "<!DOCTYPE html><details>{many}<summary>c</summary><summary>d</summary></details>"
        ));
        // The summary is at the end. Both read and end can yield before it.
        p.run(std::time::Duration::from_secs(5));
        assert!(p.loading().read);
        assert_eq!(texts(&mut p), "c");
    }

    #[test]
    fn what_is_written_before_and_after_an_element_follows_its_attributes() {
        let mut p = page_of(
            "<!DOCTYPE html><style>p::before{content:attr(data-a)}
             p::after{content:'<' attr(title) '>'}</style><p id=a>b</p>",
        );
        assert_eq!(texts(&mut p), "b<>");
        p.eval("a.dataset.a = 'a'").unwrap();
        assert_eq!(texts(&mut p), "ab<>");
        p.eval("a.title = 'c'").unwrap();
        assert_eq!(texts(&mut p), "ab<c>");
        p.eval("a.removeAttribute('data-a')").unwrap();
        assert_eq!(texts(&mut p), "b<c>");
    }

    /// How high the last box of each of these is, in a document of old and in
    /// one of today, in lines of ten pixels.
    fn high_in_both(cases: &[&str]) -> [String; 2] {
        ["", "<!DOCTYPE html>"].map(|kind| {
            let all: String = cases
                .iter()
                .map(|c| format!("<table cellpadding=0><tr><td class=t>{c}</table>"))
                .collect();
            let mut p = page_of(&format!(
                "{kind}<style>td, h3 {{ font: 10px/10px a }} table {{ border-spacing: 0 }}</style>{all}"
            ));
            let script = "[...document.querySelectorAll('.t')].map(e => e.offsetHeight).join()";
            p.eval(script).expect("it is laid out")
        })
    }
    #[test]
    fn cells_of_old_documents_leave_out_the_margins_that_paragraphs_have_by_themselves() {
        let [old, new] = high_in_both(&[
            "<p>a</p>",
            "<p>a<p>b</p>",
            "<div><p>a</p></div>",
            "a<p>b</p>",
            "<p>a</p>b",
            // Lists and headings show theirs below.
            "<ul><li>a</ul>",
            "<h3>a</h3>",
            // What the page asks for counts, and what keeps to itself.
            "<p style='margin:10px 0'>a</p>",
            "<div style='overflow:hidden'><p>a</p></div>",
            "<p></p>",
            "<p></p>a",
        ]);
        assert_eq!(old, "10,30,10,30,30,20,20,30,30,0,10");
        assert_eq!(new, "30,50,30,40,40,30,30,30,30,10,20");
    }
    #[test]
    fn the_first_paragraph_of_an_old_document_stands_at_the_top() {
        for (kind, want) in [("", "8,8"), ("<!DOCTYPE html>", "20,20")] {
            let mut p = page_of(&format!("{kind}<body><p style='font-size:20px'>a"));
            let script = "const y = e => e.getBoundingClientRect().y;
                [y(document.body), y(document.querySelector('p'))].join()";
            assert_eq!(p.eval(script).unwrap(), want);
        }
    }
    #[test]
    fn lines_in_a_field_are_at_least_as_high_as_its_letters() {
        let mut p = page_of(
            "<!DOCTYPE html><style>input { font-size: 30px; padding: 0; border: 0 }</style>
             <input><input style='line-height:10px'><input style='line-height:60px'>",
        );
        let script = "const [a, b, c] = [...document.querySelectorAll('input')]
            .map(e => e.offsetHeight); [a == b, a >= 30, c].join()";
        assert_eq!(p.eval(script).unwrap(), "true,true,60");
    }
    #[test]
    fn a_tick_box_has_no_room_inside_until_a_page_draws_it_itself() {
        let mut p = page_of(
            "<!DOCTYPE html><style>input { margin: 0; width: 13px; height: 13px; padding: 5px 10px;
             border: 2px solid; box-sizing: content-box } .own { appearance: none }</style>
             <input type=checkbox><input type=radio><input type=checkbox class=own>
             <input type=range>",
        );
        let script = "[...document.querySelectorAll('input')]
            .map(e => e.offsetWidth + 'x' + e.offsetHeight).join()";
        assert_eq!(p.eval(script).unwrap(), "13x13,13x13,37x27,37x27");
    }
    #[test]
    fn edges_take_as_much_room_as_whole_dots_of_the_panel() {
        let options = |scale| Options {
            scale,
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        for (scale, want) in [
            (1.0, "11,11,12"),
            (2.0, "10.5,11.5,12"),
            (3.0, "10.33,11.67,12"),
        ] {
            let net = Box::new(crate::net::Offline::new());
            let mut p = LivePage::new("https://a.test/", options(scale), net);
            p.read(
                "<!DOCTYPE html><style>div { height: 10px; border-top: solid }</style>
                 <div style='border-width:.1px'></div><div style='border-width:1.92px'></div>
                 <div style='border-width:2px'></div>",
            );
            p.end();
            let script = "[...document.querySelectorAll('div')]
                .map(e => +e.getBoundingClientRect().height.toFixed(2)).join()";
            assert_eq!(p.eval(script).unwrap(), want, "{scale}");
        }
    }
    #[test]
    fn questions_about_the_screen_in_a_frame_are_answered_anew_when_it_grows() {
        let mut p = page_of(
            "<!DOCTYPE html><iframe id=f srcdoc='<p>in it' width=200></iframe><script>
             const seen = [];
             f.onload = () => {
                 const w = f.contentWindow, q = w.matchMedia('(max-width: 200px)');
                 seen.push(q.matches);
                 q.onchange = e => seen.push(e instanceof w.MediaQueryListEvent, e.matches);
                 w.onresize = () => seen.push('resize');
                 f.width = 300;
                 seen.push(q.matches);
             };
             </script>",
        );
        p.run(std::time::Duration::from_secs(1));
        assert_eq!(
            p.eval("seen.join()").unwrap(),
            "true,false,resize,true,false"
        );
    }
    #[test]
    fn rows_of_a_table_are_not_what_is_touched() {
        let mut p = page_of(
            "<!DOCTYPE html><table id=t style='margin: 0; border: 3px solid; width: 90px'>
             <tr style='background: grey'><td id=c>cell</table>",
        );
        let script = "[document.elementsFromPoint(30, 20).map(e => e.id).join('/'),
             t.clientWidth, t.offsetWidth].join()";
        assert_eq!(p.eval(script).unwrap(), "c/t//,90,90");
    }
    #[test]
    fn an_old_page_whose_body_scrolls_by_itself_has_nothing_that_scrolls_it() {
        let mut p = page_of("<body>text");
        let script = "const h = document.documentElement.style, b = document.body.style, seen = [];
             const look = () => seen.push(document.scrollingElement?.localName);
             look(); h.overflow = 'clip'; b.overflow = 'scroll'; look(); b.overflow = 'clip';
             look(); seen.join()";
        assert_eq!(p.eval(script).unwrap(), "body,,body");
    }
}

//! From the styles of an element to what the layout engine reads.
//!
//! Elements for which the same rules count, in boxes that look the same, share
//! one [`Dress`]: most of a page is made of a few dozen of them.

use super::along::{self, Along, Around};
use super::anchors::speaks_of_it;
use super::snap::Snap;
use crate::css::cascade::{self, Key, Moving};
use crate::css::compute;
use crate::css::containers::Kind;
use crate::css::customs::Customs;
use crate::css::matrix::{self, M};
use crate::css::props;
use crate::css::rules::What;
use crate::css::sized::OPENS;
use crate::css::value::{single, tokens, Env};
use crate::css::will::Will;
use crate::fonts::read::{mark_of, marked};
use crate::page::{page, Page};
use kobo_dom::select::States;
use kobo_dom::token::Token;
use kobo_dom::{local_name, ns};
use kobo_flow::style::*;
use kobo_flow::Flow;
use kobo_js::shape::QuickMap;
use kobo_js::Vm;
use kobo_paint::fonts::matching::names;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Whether a line is drawn that is said to look so.
fn has_line(t: &str) -> bool {
    crate::scene::skin::line_style(t) != kobo_paint::scene::LineStyle::None
}
/// What an element is to the layout, before anything is asked of its styles.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Trade {
    #[default]
    Plain,
    /// A drawing that is part of the page.
    Drawing,
    /// A part of the page that stands in a drawing.
    Foreign,
    /// The outermost element.
    Root,
    /// The body of a page, whose overflow may be that of the window.
    Body,
    /// A button centers what is in it.
    Button,
    /// The title of a `fieldset`, which stands on its border.
    Legend,
    Fieldset,
    /// What a reader may write in.
    Written,
    /// Fields that show one line of text, in their middle or at the top.
    Field,
    File,
    /// A list of which several lines are seen.
    List,
    /// Tick boxes, and what else has no text.
    Tick,
    Slider,
    Swatch,
    /// What is laid out as one thing, such as a picture.
    Thing,
    /// The end of a line, or a place where one may be.
    LineEnd,
    /// Shown over the page.
    Top,
    Pseudo,
    /// A mark that leads somewhere in what is scrolled, or the group of them.
    Mark,
    /// The same in a box whose children are items.
    MarkItem,
    /// A button that scrolls what is beside it, and one that is an item.
    Pusher,
    PusherItem,
    /// In a document that is read as in old times: its body, a cell, and what
    /// has margins by itself that those do not show at their start, or neither
    /// at their start nor at their end.
    OldBody,
    OldCell,
    Spaced,
    Paragraph,
}
/// Edges are drawn in whole dots of the panel, and take as much room as is
/// drawn. A thin one is at least one dot.
pub(crate) fn whole_dots(wide: f32, scale: f32) -> f32 {
    let dots = wide * scale;
    // A width that is only a sum of parts may come out a little too small.
    match (dots + 0.001).floor() {
        whole if whole.is_finite() && scale > 0.0 && wide > 0.0 => whole.max(1.0) / scale,
        _ => wide,
    }
}
impl Trade {
    fn is_one_thing(self) -> bool {
        use Trade::*;
        matches!(
            self,
            Drawing | Field | File | List | Tick | Slider | Swatch | Thing
        )
    }
    /// How it is laid out, whatever its styles say.
    fn fit(self, display: Display) -> Display {
        let is_part = display.is_table_part();
        match (self, display) {
            // A title stands on a line of its own.
            (Trade::Legend, Display::InlineFlex) => Display::Flex,
            (Trade::Legend, Display::InlineGrid) => Display::Grid,
            (Trade::Legend, Display::InlineTable) => Display::Table,
            (Trade::Legend, d) if is_part || d.is_inline() => Display::Block,
            (
                Trade::Button | Trade::Pusher | Trade::PusherItem,
                Display::Inline | Display::InlineTable,
            ) => Display::InlineBlock,
            (
                Trade::Button | Trade::Pusher | Trade::PusherItem,
                Display::Table | Display::ListItem,
            ) => Display::FlowRoot,
            // It is no part of a table, whatever it is called: search fields
            // often have the look of a cell.
            (Trade::Button | Trade::Pusher | Trade::PusherItem, _) if is_part => {
                Display::InlineBlock
            }
            (t, _) if is_part && t.is_one_thing() => Display::InlineBlock,
            // With a title it can only be a block around that.
            (Trade::Fieldset, Display::Inline | Display::InlineTable) => Display::InlineBlock,
            (Trade::Fieldset, Display::ListItem) => Display::FlowRoot,
            (Trade::Fieldset, d) if is_part || d.is_table() => Display::FlowRoot,
            _ => display,
        }
    }
}

/// Which box there is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Shows {
    None,
    /// None of its own, but what is within shows.
    Contents,
    #[default]
    Box,
}

/// A `transform` with what goes with it, whose shares are of the box.
#[derive(Clone, PartialEq, Debug)]
pub struct Turn {
    /// `translate`, `rotate`, `scale` and `transform`, as far as they are not
    /// `none`, as functions.
    text: String,
    /// Where `transform` begins in it.
    own_from: usize,
    /// The place on an `offset-path`, which comes before `transform`.
    along: Option<Box<Along>>,
    /// The same as a matrix if it does not hang on the box.
    fixed: Option<M>,
    origin: [Len; 2],
    /// In words, for sums.
    origin_text: [String; 2],
    /// How far that place is in front of the page.
    deep: f64,
    /// Shares are of the box without its padding and its border.
    by_content: bool,
    env: Env,
}
impl Turn {
    /// The matrix for a box, about the first corner of its border.
    pub fn of(&self, place: &kobo_flow::Place, around: impl FnOnce() -> Around) -> M {
        let size = place.size.map(f64::from);
        if !self.by_content {
            return self.matrix(size, around);
        }
        let edge = |i: usize| f64::from(place.border[i] + place.padding[i]);
        let [top, right, bottom, left] = [0, 1, 2, 3].map(edge);
        let within = [size[0] - left - right, size[1] - top - bottom];
        let m = self.matrix(within.map(|x| x.max(0.0)), around);
        crate::scene::depth::about([left, top], &m)
    }
    /// The matrix for a box of this size, about its first corner.
    ///
    /// `around` tells of the box it is in, which few ask for.
    pub fn matrix(&self, size: [f64; 2], around: impl FnOnce() -> Around) -> M {
        let read = |t: &str| {
            let whole = |t: &str, i: usize| compute::share(t, &self.env, size[i]);
            matrix::read(&with_shares(t, &whole)).map_or(matrix::ONE, |m| m.0)
        };
        let m = match (&self.along, self.fixed) {
            (Some(a), _) => {
                let there = a.matrix(&self.env, size, self.origin(size), &around());
                let (before, own) = self.text.split_at(self.own_from);
                matrix::times(&matrix::times(&read(before), &there), &read(own))
            }
            (None, Some(m)) => m,
            (None, None) => read(&self.text),
        };
        let o = self.origin(size);
        crate::scene::depth::about_in([o[0], o[1], self.deep], &m)
    }
    fn origin(&self, size: [f64; 2]) -> [f64; 2] {
        [0, 1].map(|i| match self.origin[i] {
            Len::Px(x) => f64::from(x),
            Len::Part(p) => f64::from(p) * size[i],
            _ => compute::share(&self.origin_text[i], &self.env, size[i]).unwrap_or(0.0),
        })
    }
    /// What an `offset-path` alone does to the box.
    pub fn along(&self, size: [f64; 2], around: impl FnOnce() -> Around) -> Option<M> {
        let a = self.along.as_ref()?;
        Some(a.matrix(&self.env, size, self.origin(size), &around()))
    }
}
/// Puts in what the shares in `translate()` and its like come to.
pub fn with_shares(text: &str, whole: &dyn Fn(&str, usize) -> Option<f64>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('(') {
        let name = rest[..at].trim().to_ascii_lowercase();
        // To the end of this function.
        let (mut deep, mut end) = (0, rest.len());
        for (i, c) in rest.char_indices().skip_while(|c| c.0 < at) {
            match c {
                '(' => deep += 1,
                ')' => {
                    deep -= 1;
                    if deep == 0 {
                        end = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let args = &rest[at + 1..end];
        out += &name;
        out.push('(');
        if name.starts_with("translate") {
            let parts = crate::css::decl::commas(args);
            for (i, a) in parts.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let axis = usize::from(i == 1 || name == "translatey");
                match whole(a.trim(), axis) {
                    Some(n) => out += &format!("{n}px"),
                    None => out += a,
                }
            }
        } else {
            out += args;
        }
        out.push(')');
        rest = rest.get(end + 1..).unwrap_or("");
    }
    out
}

/// All the layout and its askers have to know of an element.
#[derive(Clone, PartialEq, Debug)]
pub struct Dress {
    pub look: Rc<Look>,
    /// For the text in it.
    pub text: Rc<Look>,
    pub shows: Shows,
    /// What is in it stands in a flexible box or a grid.
    items: bool,
    /// Whether what is in it is laid out as parts of a formula.
    formula: bool,
    /// Its width and its height are kept for when what is in it is left out.
    pub remembers: [bool; 2],
    /// That is also so while nobody can see it.
    pub is_lazy: bool,
    /// Its size does not go by what is in it.
    pub is_sized: bool,
    /// What is in it is left out, unless a script asks where it is.
    pub skips: bool,
    /// That is so only while nobody is near.
    pub is_auto: bool,
    /// The place in the page is not kept by where this is.
    pub no_anchor: bool,
    /// What scrolls around it begins there.
    pub begins: bool,
    pub visible: bool,
    /// The pointer finds it.
    pub touched: bool,
    /// It is seen through, or changed in its looks.
    pub faint: bool,
    pub level: Option<i32>,
    pub turn: Option<Rc<Turn>>,
    pub shaped: Option<Rc<Shaped>>,
    /// `overflow` as it was before the window took it over.
    pub overflow: [Overflow; 2],
    /// Where what is in it is cut off, if that is not at its padding.
    pub clip_margin: Option<(super::clips::Edge, f32)>,
    pub list: ListStyle,
    pub case: Case,
    /// Small kana are shown as large as the others.
    pub kana: bool,
    /// The room between letters and between words as shares of the font, which
    /// is added to what is said of them in pixels.
    spacings: [f32; 2],
    /// Styles in it may ask how large it is.
    pub container: Option<Rc<Kind>>,
    /// It is an item of a list, however it is laid out otherwise.
    pub item: bool,
    /// The page has a say in how the items of lists are counted here.
    pub counts: bool,
    /// What a pseudo-element says.
    pub content: Rc<str>,
    /// What it says about where scrolling comes to rest.
    pub snap: Option<Rc<Snap>>,
    /// The picture that lines will go around once it has come.
    awaits: Option<Rc<str>>,
    /// Its place hangs on that of another box.
    pub anchored: bool,
    /// The names it has for those that go by it.
    pub anchor_name: Rc<str>,
    /// Names that nothing outside of it can go by.
    pub anchor_scope: Rc<str>,
    /// It says in what order the things in it are gone through.
    pub reads: bool,
    /// A control without the looks it has by itself.
    pub bare: bool,
    /// A control as large as what is in it, by `field-sizing`.
    pub fits: bool,
    /// Counters and quotation marks in it are not told to what is outside.
    pub counts_alone: bool,
    /// It is kept apart in some way, so that a page does not take over what
    /// its outermost elements say.
    pub contained: bool,
    /// Which way a frame is as large as its page, by `frame-sizing`.
    pub fits_frame: Option<crate::frame::sizing::Fit>,
    pub(super) env: Env,
    lines_fixed: bool,
    pub(super) customs: Rc<Customs>,
}
/// How a box is kept apart from the rest of the page.
#[derive(Clone, Copy, Default)]
struct Keeps {
    layout: bool,
    /// Nothing in it is seen beyond its edge.
    paint: bool,
}
/// How a box stands in space, which few say anything of.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Shaped {
    /// How far away `perspective` puts the eye, and the place in front of it.
    pub seen_from: Option<(f64, [String; 2])>,
    /// What is in it stands in one space with it.
    pub keeps_space: bool,
    /// It is not there from behind.
    pub has_no_back: bool,
}
/// `text-transform`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Case {
    #[default]
    AsIs,
    Upper,
    Lower,
    /// The first letter of each word is a capital.
    Words,
    /// One letter alone leans, as a name in a formula does.
    Name,
    /// Nobody is to read it over somebody's shoulder.
    Hidden,
}
impl Case {
    pub fn read(t: &str) -> Case {
        let mut words = t.split(' ');
        let said = words.find_map(|w| match w {
            "uppercase" => Some(Case::Upper),
            "lowercase" => Some(Case::Lower),
            "capitalize" => Some(Case::Words),
            "math-auto" => Some(Case::Name),
            _ => None,
        });
        said.unwrap_or_default()
    }
}
#[derive(Clone, PartialEq, Debug)]
pub struct ListStyle {
    pub kind: Rc<str>,
    pub inside: bool,
}

impl Dress {
    /// A text in it as it is shown. Places in it stay those of the text of the
    /// page. `inside` tells that it goes on within a word.
    pub fn cased<'a>(&self, t: &'a str, inside: bool) -> std::borrow::Cow<'a, str> {
        let tag = self.look.parting.as_ref().map_or("", |p| &*p.language);
        let change = crate::cased::Change {
            case: self.case,
            kana: self.kana,
            tongue: crate::cased::Tongue::of(tag),
            inside,
            keeps: true,
        };
        change.of(t)
    }
    pub fn same_customs(&self, o: &Dress) -> bool {
        Rc::ptr_eq(&self.customs, &o.customs) || self.customs == o.customs
    }
}

/// The dresses that were made, by what made them.
#[derive(Default)]
pub struct Wardrobe {
    /// With the outer one, whose address is in the key.
    made: QuickMap<(usize, u64), (Option<Rc<Dress>>, Rc<Dress>)>,
    /// Sums by their text, since a page writes the same ones again and again.
    sums: HashMap<(String, u64), Len>,
    resizings: HashMap<Rc<str>, (Len, Option<u32>)>,
    /// The last long lists of tracks. A few words can ask for a thousand of
    /// them, and so can every element of a page.
    tracks: Vec<Rc<Tracks>>,
}
impl Wardrobe {
    pub fn forget(&mut self) {
        self.made.clear();
        self.tracks.clear();
    }
}

/// The same tracks as others have, if they are many.
fn shared(kept: &mut Vec<Rc<Tracks>>, t: Tracks) -> Rc<Tracks> {
    let count = |t: &Template| t.before.tracks.len() + t.after.tracks.len();
    if count(&t.rows) + count(&t.columns) < 32 {
        return Rc::new(t);
    }
    if let Some(k) = kept.iter().find(|k| ***k == t) {
        return k.clone();
    }
    if kept.len() >= 16 {
        kept.remove(0);
    }
    kept.push(Rc::new(t));
    kept[kept.len() - 1].clone()
}

/// The dress of an element or a pseudo-element. `old` is the one it had.
pub fn dress(
    vm: &mut Vm,
    w: &mut Wardrobe,
    flow: &mut Flow,
    k: Key,
    trade: Trade,
    rules: &Moving,
    up: Option<&Rc<Dress>>,
    old: Option<&Rc<Dress>>,
) -> Rc<Dress> {
    let outer = up.map_or(0, |u| Rc::as_ptr(u) as usize);
    let language = language(vm, k);
    // Shares of a container that has grown are longer.
    let around = crate::css::value::has_shares_of_containers()
        .then(|| cascade::above(vm, k))
        .flatten()
        .map_or(0, |u| {
            let [w, h] = crate::css::containers::around(page(vm), u.0, [0.0; 2]);
            w.to_bits() ^ h.to_bits().rotate_left(1)
        });
    let key = (
        outer,
        rules.key(
            around
                ^ super::remembered::mark(page(vm), k.0)
                ^ super::beside::mark(page(vm), k.0)
                ^ (u64::from(super::unseen::is_asked(page(vm), k.0)) << 40)
                ^ (u64::from(super::unseen::matters(page(vm), k.0)) << 41)
                ^ (trade as u64 * 1000 + u64::from(k.1))
                ^ language.as_ref().map_or(0, |l| {
                    let mut h = std::hash::DefaultHasher::new();
                    l.1.hash(&mut h);
                    h.finish() | 1
                }),
        ),
    );
    let is_own = rules.is_personal();
    if let Some(d) = w.made.get(&key).filter(|_| !is_own) {
        note(page(vm), k, &d.1);
        // The same looks, whoever they were made for.
        return match old {
            Some(o) if Rc::ptr_eq(o, &d.1) || **o == *d.1 => o.clone(),
            _ => d.1.clone(),
        };
    }
    let mut d = Rc::new(make(vm, w, flow, k, trade, rules, up, language));
    if let Some(o) = old.filter(|o| ***o == *d) {
        d = o.clone();
    }
    note(page(vm), k, &d);
    if is_own {
        return d;
    }
    if w.made.len() > 4000 {
        w.made.clear();
    }
    w.made.insert(key, (up.cloned(), d.clone()));
    d
}

struct Maker<'a> {
    vm: &'a mut Vm,
    sums: &'a mut HashMap<(String, u64), Len>,
    resizings: &'a mut HashMap<Rc<str>, (Len, Option<u32>)>,
    kept: &'a mut Vec<Rc<Tracks>>,
    flow: &'a mut Flow,
    k: Key,
    env: Env,
}
impl Maker<'_> {
    fn text(&mut self, name: &str) -> Rc<str> {
        cascade::named(self.vm, self.k, name)
    }
    fn len(&mut self, name: &str) -> Len {
        let t = self.text(name);
        self.read(&t)
    }
    fn read(&mut self, t: &str) -> Len {
        if let Some(l) = word(t) {
            return l;
        }
        match single(t) {
            Some((n, u)) if u == "%" => return Len::Part((n / 100.0).clamp(-FAR, FAR) as f32),
            Some((n, u)) if u == "px" || u.is_empty() => {
                return Len::Px(n.clamp(-FAR, FAR) as f32);
            }
            _ => {}
        }
        if t.starts_with("fit-content(") {
            return Len::FitContent;
        }
        let key = (t.to_string(), self.env.em.to_bits());
        if let Some(l) = self.sums.get(&key) {
            return *l;
        }
        let env = self.env;
        if t.contains('%') {
            if let Some((px, part)) = compute::linear_length(t, &env) {
                // Tables need to see a plain fraction. For a mixed length
                // keep just the coefficients instead of parsing on each pass.
                let length = if px == 0.0 {
                    Len::Part(part.clamp(-FAR, FAR) as f32)
                } else {
                    self.flow.math(Rc::new(move |whole| {
                        (px + part * f64::from(whole)).clamp(-FAR, FAR) as f32
                    }))
                };
                self.sums.insert(key, length);
                return length;
            }
        }
        if compute::share(t, &env, 100.0).is_none() {
            return Len::Auto;
        }
        let text = t.to_string();
        let sum = move |whole: f32| {
            let x = compute::share(&text, &env, f64::from(whole)).unwrap_or(0.0);
            x.clamp(-FAR, FAR) as f32
        };
        let l = self.flow.math(Rc::new(sum));
        self.sums.insert(key, l);
        l
    }
    /// The size of that name in the style: what the layout is to look for, and
    /// the number of the sum that says what comes of it, if there is one.
    fn size(&mut self, name: &str) -> (Len, Option<u32>) {
        let t = self.text(name);
        if !t.starts_with(OPENS) {
            return (self.read(&t), None);
        }
        if let Some(known) = self.resizings.get(&t) {
            return *known;
        }
        let out = super::resized::read(self.flow, &t).unwrap_or((Len::Auto, None));
        self.resizings.insert(t, out);
        out
    }
    fn px(&mut self, name: &str) -> f32 {
        let t = self.text(name);
        compute::pixels(&t).unwrap_or(0.0).clamp(-FAR, FAR) as f32
    }
    /// So many pixels, and a share of what the property is measured by.
    fn px_and_share(&mut self, name: &str) -> (f32, f32) {
        let t = self.text(name);
        if !t.contains('%') {
            return (self.px(name), 0.0);
        }
        let of = |whole| compute::share(&t, &self.env, whole).unwrap_or(0.0);
        let px = of(0.0);
        let share = (of(100.0) - px) / 100.0;
        (px.clamp(-FAR, FAR) as f32, share.clamp(-FAR, FAR) as f32)
    }
    fn number(&mut self, name: &str) -> f32 {
        let t = self.text(name);
        // One without end is as large as they come.
        let bare = t.strip_prefix("calc(").and_then(|t| t.strip_suffix(')'));
        bare.unwrap_or(&t)
            .parse::<f32>()
            .ok()
            .filter(|x| !x.is_nan())
            .map_or(0.0, |x| x.clamp(f32::MIN, f32::MAX))
    }
}

pub(super) fn word(t: &str) -> Option<Len> {
    Some(match t {
        "auto" | "none" | "normal" | "content" => Len::Auto,
        "0px" => Len::ZERO,
        "min-content" | "-webkit-min-content" | "min-intrinsic" => Len::MinContent,
        "max-content" | "-webkit-max-content" | "intrinsic" => Len::MaxContent,
        "fit-content" | "-webkit-fit-content" => Len::FitContent,
        "stretch" | "-webkit-fill-available" => Len::Stretch,
        _ => return None,
    })
}

/// No length counts for more than this, so that sums of them keep their meaning.
pub(super) const FAR: f64 = 33_554_432.0;

/// The lengths that an element has from the one around it, but for those of
/// its font.
const ENLARGED: [&str; 5] = [
    "letter-spacing",
    "word-spacing",
    "text-indent",
    "border-spacing",
    "tab-size",
];
const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

fn parting(s: &mut Style) -> &mut Parting {
    Rc::make_mut(s.parting.get_or_insert_with(Rc::default))
}
/// Puts the features into a font that have names in the sheets.
fn alternates(c: &mut Maker, font: &mut Font, asked: &str) {
    let doc = page(c.vm).dom.node(c.k.0).doc;
    let rules = cascade::font_features(c.vm, doc);
    let families: Vec<String> = names(&font.family).collect();
    crate::fonts::read::alternates(font, asked, |kind, name| {
        rules.iter().rev().find_map(|r| {
            let What::FontFeatures { family, blocks } = &r.what else {
                return None;
            };
            let family = family.borrow();
            if !names(&family).any(|f| families.contains(&f)) {
                return None;
            }
            let blocks = blocks.borrow();
            let (_, block) = blocks.iter().find(|b| b.0 == kind)?;
            Some(block.iter().find(|b| b.0 == name)?.1.clone())
        })
    });
}
/// What an element says of the language of its text: as the fonts want it, and
/// in small letters. `None` when it says nothing, and text goes on as outside.
fn language(vm: &mut Vm, k: Key) -> Option<(&'static str, Rc<str>)> {
    if k.1 != 0 {
        return None;
    }
    let p = page(vm);
    let dom = &p.dom;
    let own = dom
        .attr_ns(k.0, &ns!(xml), &local_name!("lang"))
        .or_else(|| dom.attr(k.0, &local_name!("lang")))
        .cloned();
    let is_root = dom.document_element(dom.node(k.0).doc) == Some(k.0);
    let of_page = || is_root.then(|| p.language(dom, k.0)).flatten();
    let own = own.or_else(of_page)?;
    let own = own.to_str();
    Some((mark_of(&own), own.trim().to_ascii_lowercase().into()))
}
/// Keeps what others have to know of an element with these looks.
fn note(p: &mut Page, k: Key, d: &Dress) {
    if let Some(address) = &d.awaits {
        super::beside::wait(p, k.0, address);
    }
    if k.1 == 0 {
        super::remembered::note(p, k.0, d);
        super::unseen::note(p, k.0, d.skips, d.is_auto);
    }
}

fn make(
    vm: &mut Vm,
    w: &mut Wardrobe,
    flow: &mut Flow,
    k: Key,
    trade: Trade,
    rules: &Moving,
    up: Option<&Rc<Dress>>,
    language: Option<(&'static str, Rc<str>)>,
) -> Dress {
    let base = cascade::base(vm, k);
    let (names, own_customs) = rules.names();
    // Whatever nobody speaks of is taken over from outside or as usual.
    let mut s = match up {
        Some(u) => u.look.style.anonymous(Display::Inline),
        None => Style::default(),
    };
    let m = base.mode;
    s.mode = Mode {
        vertical: m.vertical,
        from_right: m.vertical && m.block_from_far,
        reversed: m.right_to_left != m.upward,
    };
    s.keeps_line = trade == Trade::Written;
    let mut d = Dress {
        look: Rc::default(),
        text: Rc::default(),
        shows: Shows::Box,
        items: false,
        formula: false,
        remembers: [false; 2],
        is_lazy: false,
        is_sized: false,
        skips: false,
        is_auto: false,
        no_anchor: false,
        begins: false,
        visible: up.is_none_or(|u| u.visible),
        touched: up.is_none_or(|u| u.touched),
        faint: false,
        level: None,
        turn: None,
        shaped: None,
        overflow: [Overflow::Visible; 2],
        clip_margin: None,
        list: up.map_or_else(
            || ListStyle {
                kind: "disc".into(),
                inside: false,
            },
            |u| u.list.clone(),
        ),
        case: up.map_or(Case::AsIs, |u| u.case),
        kana: up.is_some_and(|u| u.kana),
        spacings: up.map_or([0.0; 2], |u| u.spacings),
        container: None,
        item: false,
        counts: false,
        content: "".into(),
        snap: None,
        awaits: None,
        anchored: false,
        anchor_name: "".into(),
        anchor_scope: "".into(),
        reads: false,
        bare: false,
        fits: false,
        counts_alone: false,
        contained: false,
        fits_frame: None,
        env: base.env,
        lines_fixed: up.is_some_and(|u| u.lines_fixed),
        customs: match (own_customs, up) {
            (false, Some(u)) => u.customs.clone(),
            _ => cascade::all_customs(vm, k),
        },
    };
    let mut c = Maker {
        vm,
        sums: &mut w.sums,
        resizings: &mut w.resizings,
        kept: &mut w.tracks,
        flow,
        k,
        env: base.env,
    };
    let far = m.right_to_left != m.upward;
    let mut all: Vec<u16> = names
        .iter()
        .map(|&p| props::physical(p, m.vertical, m.block_from_far, far))
        .collect();
    if names.contains(&props::id("zoom")) {
        // Lengths from outside are others here though nobody speaks of them.
        all.extend(ENLARGED.iter().map(|n| props::id(n)));
    }
    all.sort_unstable();
    all.dedup();

    // With no family named the fonts know best what a language is written in.
    let usual = || Font {
        family: "".into(),
        ..Font::default()
    };
    let mut font = up.map_or_else(usual, |u| (*u.look.font).clone());
    if let Some((mark, tag)) = language {
        parting(&mut s).language = tag;
        let bare = font.family.len() - marked(&font.family).len();
        if mark != &font.family[bare..] {
            font.family = (font.family[..bare].to_string() + mark).into();
        }
    }
    let grew = up.is_none_or(|u| u.env.em != base.env.em);
    // Room that is a share of the letters goes by those of each element.
    if d.spacings != [0.0; 2] {
        font.letter -= d.spacings[0] * font.size;
        font.word -= d.spacings[1] * font.size;
    }
    font.size = base.env.em as f32;
    font.weight = base.weight as f32;
    let mut turns = false;
    let mut is_shaped = false;
    let mut will = Will::default();
    // It may hold what is placed by hand because of how it stands in space.
    let mut leans = false;
    let mut emphasized = false;
    let mut more = false;
    let mut display = false;
    let mut contains = false;
    let mut skips = false;
    // Whether a size is told for when what is in it does not count.
    let mut told = [false; 2];
    let mut no_anchor = false;
    let mut begins = false;
    let mut keeps = Keeps::default();
    // Nothing in it has to do with how things around it are laid out.
    let mut alone = false;
    let mut clamps = false;
    let mut on_line = false;
    let mut folds = false;
    let mut lines = grew;
    let mut tracks: Option<Tracks> = None;
    macro_rules! tracks {
        () => {
            tracks.get_or_insert_with(Tracks::default)
        };
    }
    for p in all {
        let name = props::long(p).name;
        match name {
            // One whose lines go another way than those around it is a block.
            "display" | "-webkit-box-orient" | "writing-mode" => display = true,
            "position" => {
                display = true;
                s.position = match &*c.text(name) {
                    "relative" => Position::Relative,
                    "absolute" => Position::Absolute,
                    "fixed" => Position::Fixed,
                    "sticky" | "-webkit-sticky" => Position::Sticky,
                    _ => Position::Static,
                };
            }
            "float" => {
                display = true;
                let reversed = up.is_some_and(|u| u.look.mode.reversed);
                let upward = up.is_some_and(|u| goes_up(u));
                s.float = match &*c.text(name) {
                    "left" if upward => Float::Right,
                    "right" if !upward => Float::Right,
                    "left" | "right" => Float::Left,
                    "inline-start" if reversed => Float::Right,
                    "inline-end" if !reversed => Float::Right,
                    "inline-start" | "inline-end" => Float::Left,
                    _ => Float::None,
                };
                // What stands in a part of a formula is placed by that alone.
                if s.float != Float::None && compute::is_formula_item(c.vm, k) {
                    s.float = Float::None;
                }
            }
            "clear" => {
                let reversed = up.is_some_and(|u| u.look.mode.reversed);
                let t = c.text(name);
                let start = &*t == "inline-start";
                let end = &*t == "inline-end";
                let sides = match up.is_some_and(|u| goes_up(u)) {
                    true => ["right", "left"],
                    false => ["left", "right"],
                };
                s.clear = Clear {
                    left: matches!(&*t, "both")
                        || *t == *sides[0]
                        || (start && !reversed)
                        || (end && reversed),
                    right: matches!(&*t, "both")
                        || *t == *sides[1]
                        || (end && !reversed)
                        || (start && reversed),
                };
            }
            "scroll-snap-type" | "scroll-snap-align" | "scroll-snap-stop" => {
                let t = c.text(name);
                let mut now = d.snap.as_deref().cloned().unwrap_or_default();
                let said = if &*t == "none" { "".into() } else { t };
                match name {
                    "scroll-snap-type" => now.kind = said,
                    "scroll-snap-align" => now.align = said,
                    _ => now.always = &*said == "always",
                }
                d.snap = Some(Rc::new(now));
            }
            "width" => sized(&mut c, &mut d, &mut s, name, Which::Own, 0),
            "height" => sized(&mut c, &mut d, &mut s, name, Which::Own, 1),
            "min-width" => sized(&mut c, &mut d, &mut s, name, Which::Least, 0),
            "min-height" => sized(&mut c, &mut d, &mut s, name, Which::Least, 1),
            "max-width" => sized(&mut c, &mut d, &mut s, name, Which::Most, 0),
            "max-height" => sized(&mut c, &mut d, &mut s, name, Which::Most, 1),
            "box-sizing" => s.border_box = &*c.text(name) == "border-box",
            "aspect-ratio" => {
                let t = c.text(name);
                s.ratio = ratio(&t);
            }
            "contain" => {
                let t = c.text(name);
                let has = |w: &str| t.split(' ').any(|x| x == w);
                let all = has("strict") || has("size");
                s.ignores_contents = [all || has("inline-size") && !m.vertical, all];
                if m.vertical {
                    s.ignores_contents[1] |= has("inline-size");
                }
                if has("strict") || has("content") || has("layout") || has("paint") {
                    alone = true;
                }
                let both = has("strict") || has("content");
                keeps.layout |= both || has("layout");
                keeps.paint |= both || has("paint");
                d.counts_alone |= both || has("style");
                d.contained |= &*t != "none";
                display = true;
            }
            "container-type" => {
                let t = c.text(name);
                let has = |w: &str| t.split(' ').any(|x| x == w);
                if has("size") {
                    s.ignores_contents = [true; 2];
                } else if has("inline-size") {
                    s.ignores_contents[usize::from(m.vertical)] = true;
                }
                if s.ignores_contents != [false; 2] {
                    d.counts_alone = true;
                    d.contained = true;
                }
                // Which place such a box got is asked by what is in it, so that
                // may not have a say in anything around it.
                d.counts_alone |= has("anchored");
                if &*t != "normal" {
                    display = true;
                    alone = true;
                }
                contains = true;
            }
            "container-name" => contains = true,
            "margin-trim" => {
                let t = c.text(name);
                let whole = &*t == "block";
                s.trims = [whole || &*t == "block-start", whole || &*t == "block-end"];
            }
            "overflow-anchor" => no_anchor = &*c.text(name) == "none",
            "scroll-initial-target" => begins = &*c.text(name) == "nearest",
            "content-visibility" => {
                let t = c.text(name);
                d.is_auto = &*t == "auto" && k.1 == 0 && page(c.vm).options.glides;
                let far = d.is_auto && !super::unseen::matters(page(c.vm), k.0);
                s.skips_contents = &*t == "hidden" || far;
                skips = s.skips_contents;
                d.is_lazy = &*t == "auto" && k.1 == 0;
                if &*t != "visible" {
                    (keeps.layout, keeps.paint) = (true, true);
                    (d.counts_alone, d.contained) = (true, true);
                    display = true;
                    alone = true;
                }
            }
            "contain-intrinsic-width" | "contain-intrinsic-height" => {
                let t = c.text(name);
                let own = t.rsplit(' ').next().and_then(|t| t.strip_suffix("px"));
                let own = own.and_then(|t| t.parse().ok()).unwrap_or(0.0);
                let i = usize::from(name.ends_with("height"));
                s.instead[i] = own;
                told[i] = &*t != "none";
                d.remembers[i] = k.1 == 0 && t.starts_with("auto");
            }
            "overflow-x" | "overflow-y" => {
                let i = usize::from(name == "overflow-y");
                s.overflow[i] = match &*c.text(name) {
                    "visible" => Overflow::Visible,
                    "clip" => Overflow::Clip,
                    "hidden" => Overflow::Hidden,
                    _ => Overflow::Scroll,
                };
            }
            "overflow-clip-margin" => d.clip_margin = Some(super::clips::margin(&c.text(name))),
            "font-family" => {
                let mark = marked(&font.family).to_string();
                font.family = (c.text(name).to_ascii_lowercase() + &mark).into();
            }
            "font-style" => font.italic = &*c.text(name) != "normal",
            _ if crate::fonts::read::MORE.contains(&name) => more = true,
            "letter-spacing" => (font.letter, d.spacings[0]) = c.px_and_share(name),
            "word-spacing" => (font.word, d.spacings[1]) = c.px_and_share(name),
            "line-height" => lines = true,
            "text-align" => {
                let t = c.text(name);
                s.align_blocks = t.starts_with('-');
                s.align = match &*t {
                    "end" => TextAlign::End,
                    "left" | "-webkit-left" => TextAlign::Left,
                    "right" | "-webkit-right" => TextAlign::Right,
                    "center" | "-webkit-center" => TextAlign::Center,
                    "justify" => TextAlign::Justify,
                    _ => TextAlign::Start,
                };
            }
            "text-align-last" => {
                s.align_last = match &*c.text(name) {
                    "start" => Some(TextAlign::Start),
                    "end" => Some(TextAlign::End),
                    "left" => Some(TextAlign::Left),
                    "right" => Some(TextAlign::Right),
                    "center" => Some(TextAlign::Center),
                    "justify" => Some(TextAlign::Justify),
                    _ => None,
                };
            }
            "text-wrap-style" => {
                s.ends = match &*c.text(name) {
                    "balance" => Ends::Balanced,
                    "pretty" => Ends::Pretty,
                    _ => Ends::Full,
                }
            }
            "text-justify" => {
                s.justify = match &*c.text(name) {
                    "none" => Justify::None,
                    "inter-word" => Justify::Words,
                    "inter-character" | "distribute" => Justify::Letters,
                    _ => Justify::Usual,
                }
            }
            "text-emphasis-style" | "text-emphasis-position" => emphasized = true,
            "tab-size" => {
                let t = c.text(name);
                s.tab = match t.parse::<f32>() {
                    Ok(n) => [0.0, n],
                    Err(_) => [c.px(name), 0.0],
                };
            }
            "hyphens" => {
                let t = c.text(name);
                let p = parting(&mut s);
                (p.at_soft, p.by_language) = (&*t != "none", &*t == "auto");
            }
            "hyphenate-character" => {
                let t = c.text(name);
                let string = tokens(&t).into_iter().find_map(|t| match t.t {
                    Token::Str(s) => Some(Rc::from(&*s)),
                    _ => None,
                });
                parting(&mut s).hyphen = string.unwrap_or_else(|| "-".into());
            }
            "hyphenate-limit-chars" => {
                let t = c.text(name);
                let told: Vec<Option<u8>> = t
                    .split(' ')
                    .map(|n| n.parse::<u32>().ok().map(|n| n.min(255) as u8))
                    .collect();
                let of = |i: usize| told.get(i).copied().flatten();
                let before = of(1).unwrap_or(2);
                // One number is for both ends of a word.
                let after = match told.len() {
                    0..=2 => before,
                    _ => of(2).unwrap_or(2),
                };
                parting(&mut s).least = [of(0).unwrap_or(5), before, after];
            }
            "text-box-trim" | "text-box-edge" => {
                let (trim, edge) = (c.text("text-box-trim"), c.text("text-box-edge"));
                let mut words = edge.split(' ').map(|w| match w {
                    "cap" => Edge::Capital,
                    "ex" => Edge::Small,
                    "alphabetic" => Edge::Line,
                    _ => Edge::Letters,
                });
                let over = words.next().unwrap_or(Edge::Letters);
                let (over, under) = match (over, words.next()) {
                    (over, Some(under)) => (over, under),
                    // The lower edge alone.
                    (Edge::Line, None) => (Edge::Letters, Edge::Line),
                    (over, None) => (over, Edge::Letters),
                };
                let both = &*trim == "trim-both";
                s.trim = [
                    (both || &*trim == "trim-start").then_some(over),
                    (both || &*trim == "trim-end").then_some(under),
                ];
            }
            "max-lines" | "block-ellipsis" | "continue" => clamps = true,
            "text-indent" => {
                let t = c.text(name);
                // The words may come before the length and after it.
                let mut said = t.trim();
                let mut told = [false; 2];
                for n in [0, 1, 0] {
                    let word = ["hanging", "each-line"][n];
                    if let Some(rest) = said.strip_suffix(word).or(said.strip_prefix(word)) {
                        (said, told[n]) = (rest.trim(), true);
                    }
                }
                [s.indent_hangs, s.indent_each] = told;
                s.indent = c.read(said);
            }
            "white-space-collapse" => {
                let t = c.text(name);
                s.space.collapse = matches!(&*t, "collapse" | "preserve-breaks");
                s.space.break_spaces = &*t == "break-spaces";
                s.space.keep_breaks =
                    matches!(&*t, "preserve" | "preserve-breaks" | "break-spaces");
            }
            "ruby-align" => {
                s.ruby_align = match &*c.text(name) {
                    "start" => TextAlign::Start,
                    "center" => TextAlign::Center,
                    "space-between" => TextAlign::Between,
                    _ => TextAlign::Around,
                }
            }
            "ruby-position" => s.ruby_under = c.text(name).contains("under"),
            "text-autospace" => {
                let apart = apart(&c.text(name));
                if font.apart() != apart {
                    with_details(&mut font, |d| d.apart = apart);
                }
            }
            "text-spacing-trim" => {
                let keeps = &*c.text(name) == "space-all";
                if font.keeps_halves() != keeps {
                    with_details(&mut font, |d| d.keeps_halves = keeps);
                }
            }
            "ruby-overhang" => {
                use kobo_flow::style::RubyOverhang;
                s.ruby_overhang = match &*c.text(name) {
                    "spaces" => RubyOverhang::Spaces,
                    "none" => RubyOverhang::None,
                    _ => RubyOverhang::Auto,
                }
            }
            "unicode-bidi" => {
                s.bidi = match &*c.text(name) {
                    "embed" => Bidi::Embed,
                    "isolate" => Bidi::Isolate,
                    "bidi-override" => Bidi::Override,
                    "isolate-override" => Bidi::IsolateOverride,
                    "plaintext" => Bidi::Plaintext,
                    _ => Bidi::Normal,
                }
            }
            "text-wrap-mode" => s.space.wrap = &*c.text(name) != "nowrap",
            "word-break" => {
                let t = c.text(name);
                s.breaks = match &*t {
                    "break-all" => Breaks::All,
                    "keep-all" => Breaks::Keep,
                    "auto-phrase" => Breaks::Phrases,
                    _ => Breaks::Usual,
                };
                if &*t == "break-word" {
                    s.cut_words = (true, true);
                }
            }
            "line-break" => match &*c.text(name) {
                "anywhere" => s.breaks = Breaks::Anywhere,
                "strict" => s.strict = Strict::Yes,
                "loose" => s.strict = Strict::No,
                _ => s.strict = Strict::Usual,
            },
            "overflow-wrap" => {
                let t = c.text(name);
                s.cut_words = (matches!(&*t, "break-word" | "anywhere"), &*t == "anywhere");
            }
            "alignment-baseline" | "baseline-shift" => {
                let t = c.text(name);
                // Only one of the two is mostly said, and it is the one that counts.
                if matches!(&*t, "baseline" | "0px") {
                    continue;
                }
                s.vertical_align = match &*t {
                    "baseline" => VerticalAlign::Baseline,
                    "sub" => VerticalAlign::Sub,
                    "super" => VerticalAlign::Super,
                    "middle" => VerticalAlign::Middle,
                    "-webkit-baseline-middle" => VerticalAlign::MiddleOnLine,
                    "text-top" => VerticalAlign::TextTop,
                    "text-bottom" => VerticalAlign::TextBottom,
                    "top" => VerticalAlign::Top,
                    "bottom" => VerticalAlign::Bottom,
                    t => VerticalAlign::Raise(c.read(t)),
                };
            }
            "baseline-source" => {
                s.baseline = match &*c.text(name) {
                    "first" => Baseline::First,
                    "last" => Baseline::Last,
                    _ => Baseline::Usual,
                };
            }
            "border-collapse" => s.collapse_borders = &*c.text(name) == "collapse",
            "box-decoration-break" => s.clones = &*c.text(name) == "clone",
            "border-spacing" => {
                let t = c.text(name);
                let mut all = t
                    .split(' ')
                    .map(|x| compute::pixels(x).unwrap_or(0.0) as f32);
                let first = all.next().unwrap_or(0.0);
                s.spacing = [first, all.next().unwrap_or(first)];
            }
            "table-layout" => s.fixed_table = &*c.text(name) == "fixed",
            "caption-side" => s.caption_below = &*c.text(name) == "bottom",
            "column-wrap" => {
                s.column_wrap = match &*c.text(name) {
                    "nowrap" => Some(false),
                    "wrap" => Some(true),
                    _ => None,
                }
            }
            "column-count" | "column-width" | "column-height" => {
                s.column_height = compute::pixels(&c.text("column-height")).map(|h| h as f32);
                let (count, wide) = (c.text("column-count"), c.text("column-width"));
                let count = count.parse::<u16>().ok().filter(|n| *n > 0);
                let wide = compute::pixels(&wide).map(|x| x as f32);
                s.columns = if count.is_some() || wide.is_some() {
                    Some((count, wide))
                } else {
                    s.column_height.map(|_| (Some(1), None))
                };
            }
            "shape-outside" | "shape-margin" | "shape-image-threshold" => {
                let t = c.text("shape-outside");
                let corners = [
                    "border-top-left-radius",
                    "border-top-right-radius",
                    "border-bottom-right-radius",
                    "border-bottom-left-radius",
                ];
                let says = super::beside::Says {
                    outside: &t,
                    margin: c.px("shape-margin").max(0.0),
                    least: c.number("shape-image-threshold"),
                    zoom: base.zoom as f32,
                    corners: corners.map(|name| c.text(name)),
                    bends: super::shapes::BENT
                        .map(|name| crate::css::grammar::bend(&c.text(name)) as f32),
                };
                let (around, awaits) = super::beside::read(c.vm, k.0, &says);
                s.around = around.map(Rc::new);
                d.awaits = awaits;
            }
            "break-before" | "break-after" => {
                let value = c.text(name);
                s.column_breaks[usize::from(name == "break-after")] =
                    matches!(&*value, "column" | "always" | "all");
                let avoids = matches!(&*value, "avoid" | "avoid-column");
                match name {
                    "break-before" => s.avoid_column_before = avoids,
                    _ => s.avoid_column_after = avoids,
                }
            }
            "break-inside" => s.unbroken = c.text(name).starts_with("avoid"),
            "orphans" | "widows" => {
                let n = c.text(name).parse().unwrap_or(2.0f32) as u16;
                s.kept[usize::from(name == "widows")] = n.max(1);
            }
            "column-fill" => s.fills = &*c.text(name) == "auto",
            "column-rule-style" | "row-rule-style" => {
                let any = |t: &str| t.split([' ', ',', '(', ')']).any(has_line);
                s.has_lines |= any(&c.text(name));
            }
            "column-span" => s.column_span_all = &*c.text(name) == "all",
            "row-gap" => s.gap[0] = c.len(name),
            "column-gap" => s.gap[1] = c.len(name),
            "-webkit-text-security" => {
                if &*c.text(name) != "none" {
                    d.case = Case::Hidden;
                }
            }
            "text-transform" if d.case != Case::Hidden => {
                let t = c.text(name);
                d.case = Case::read(&t);
                d.kana = t.contains("full-size-kana");
            }
            "visibility" => {
                let t = c.text(name);
                (d.visible, folds) = (&*t == "visible", &*t == "collapse");
            }
            "pointer-events" => d.touched = &*c.text(name) != "none",
            "opacity" => d.faint |= c.number(name) < 1.0,
            "mix-blend-mode" => d.faint |= &*c.text(name) != "normal",
            "isolation" => d.faint |= &*c.text(name) == "isolate",
            // What passes on its own is painted as one.
            "view-transition-name" => d.faint |= &*c.text(name) != "none",
            "backface-visibility" | "perspective-origin" => is_shaped = true,
            "transform-style" => {
                is_shaped = true;
                leans |= &*c.text(name) == "preserve-3d";
            }
            "z-index" => d.level = c.text(name).parse().ok(),
            "filter" | "backdrop-filter" => {
                if &*c.text(name) != "none" {
                    (s.holds, s.holds_fixed) = (true, true);
                    d.faint = true;
                }
            }
            "perspective" => {
                is_shaped = true;
                leans |= &*c.text(name) != "none";
            }
            "will-change" => will = Will::of(&c.text(name)),
            "transform" | "translate" | "rotate" | "scale" | "transform-origin"
            | "transform-box" | "offset-path" => turns = true,
            "list-style-type" => d.list.kind = c.text(name),
            "list-style-position" => d.list.inside = &*c.text(name) == "inside",
            "counter-reset" | "counter-increment" | "counter-set" if !d.counts => {
                d.counts =
                    c.text(name).contains("list-item") && cascade::is_authored(c.vm, k, &[p]);
            }
            "content" => d.content = c.text(name),
            "anchor-name" => d.anchor_name = c.text(name),
            "anchor-scope" => d.anchor_scope = c.text(name),
            "reading-flow" => d.reads = &*c.text(name) != "normal",
            "field-sizing" => d.fits = &*c.text(name) == "content",
            "frame-sizing" => d.fits_frame = crate::frame::sizing::Fit::read(&c.text(name)),
            "appearance" => d.bare = &*c.text(name) == "none",
            "position-area"
            | "position-anchor"
            | "position-try-fallbacks"
            | "position-visibility" => {
                d.anchored |= speaks_of_it(name, &c.text(name));
            }

            "flex-direction" => {
                tracks!().direction = match &*c.text(name) {
                    "row-reverse" => FlexDirection::RowReverse,
                    "column" => FlexDirection::Column,
                    "column-reverse" => FlexDirection::ColumnReverse,
                    _ => FlexDirection::Row,
                };
            }
            "flex-wrap" => {
                let t = c.text(name);
                let g = tracks!();
                g.balances = t.ends_with("balance");
                g.wrap = match &*t {
                    "wrap" | "balance" => FlexWrap::Wrap,
                    "wrap-reverse" | "wrap-reverse balance" => FlexWrap::WrapReverse,
                    _ => FlexWrap::NoWrap,
                };
            }
            "flex-line-count" => {
                tracks!().line_count = c.text(name).parse().unwrap_or(1).max(1);
            }
            // Pages name both the old and the new way, and mean the one that
            // the box is laid out in.
            "-webkit-box-flex" if !is_in_old_box(c.vm, c.k) => {}
            "-webkit-box-align" | "-webkit-box-pack" if !is_old_box(c.vm, c.k) => {}
            // The old way has no word for one item alone.
            "align-self" if is_in_old_box(c.vm, c.k) => {}
            "flex-grow" | "-webkit-box-flex" => tracks!().grow = c.number(name).max(0.0),
            "flex-shrink" => tracks!().shrink = c.number(name).max(0.0),
            "flex-basis" => {
                let t = c.text(name);
                let is_content = &*t == "content" || t.starts_with("calc-size(content,");
                let (l, by) = c.size(name);
                let g = tracks!();
                g.basis = if is_content { Len::MaxContent } else { l };
                g.by_content = is_content;
                s.resizes(Which::Basis, 0, by);
            }
            "order" => tracks!().order = c.text(name).parse().unwrap_or(0),
            "align-items" | "-webkit-box-align" => {
                let t = c.text(name);
                let g = tracks!();
                (g.align_items, g.safe.items[1]) = read_safe(&t, align_items);
            }
            "align-self" => {
                let t = c.text(name);
                d.anchored |= speaks_of_it(name, &t);
                let g = tracks!();
                (g.align_self, g.safe.own[1]) = read_safe(&t, align_self);
                g.safe.own_unsafe[1] = t.starts_with("unsafe ");
            }
            "justify-items" => {
                let t = c.text(name);
                let g = tracks!();
                (g.justify_items, g.safe.items[0]) = read_safe(&t, align_items);
            }
            "justify-self" => {
                let t = c.text(name);
                d.anchored |= speaks_of_it(name, &t);
                let g = tracks!();
                (g.justify_self, g.safe.own[0]) = read_safe(&t, align_self);
                g.safe.own_unsafe[0] = t.starts_with("unsafe ");
            }
            "align-content" => {
                let t = c.text(name);
                let g = tracks!();
                (g.align_content, g.safe.content[1]) = read_safe(&t, align_content);
                g.safe.content_unsafe = t.starts_with("unsafe ");
                on_line = &*t == "baseline";
            }
            "justify-content" | "-webkit-box-pack" => {
                let t = c.text(name);
                let g = tracks!();
                (g.justify_content, g.safe.content[0]) = read_safe(&t, align_content);
            }
            "grid-template-rows" | "grid-template-columns" => {
                let t = c.text(name);
                let list = super::grid::template(&t, &mut |t| c.read(t));
                let g = tracks!();
                if name == "grid-template-rows" {
                    g.rows = list;
                } else {
                    g.columns = list;
                }
            }
            "grid-auto-rows" | "grid-auto-columns" => {
                let t = c.text(name);
                let list = super::grid::list(&t, &mut |t| c.read(t));
                let g = tracks!();
                if name == "grid-auto-rows" {
                    g.auto_rows = list;
                } else {
                    g.auto_columns = list;
                }
            }
            "grid-auto-flow" => {
                let t = c.text(name);
                let g = tracks!();
                (g.by_column, g.dense) = (t.contains("column"), t.contains("dense"));
            }
            "grid-template-areas" => tracks!().areas = super::grid::areas(&c.text(name)),
            "grid-row-start" => tracks!().row[0] = super::grid::place(&c.text(name)),
            "grid-row-end" => tracks!().row[1] = super::grid::place(&c.text(name)),
            "grid-column-start" => tracks!().column[0] = super::grid::place(&c.text(name)),
            "grid-column-end" => tracks!().column[1] = super::grid::place(&c.text(name)),
            _ => {
                if let Some(i) = SIDES.iter().position(|x| *x == name) {
                    d.anchored |= speaks_of_it(name, &c.text(name));
                    s.inset[i] = c.len(name);
                } else if let Some(i) = side(name, "margin-") {
                    d.anchored |= speaks_of_it(name, &c.text(name));
                    s.margin[i] = c.len(name);
                } else if let Some(i) = side(name, "padding-") {
                    s.padding[i] = c.len(name);
                } else if let Some(i) = side(name, "border-") {
                    let wide = c.px(&format!("border-{}-width", SIDES[i]));
                    s.border[i] = whole_dots(wide, page(c.vm).options.scale as f32);
                    s.hushed[i] = s.border[i] == 0.0
                        && &*c.text(&format!("border-{}-style", SIDES[i])) == "hidden";
                }
            }
        }
    }
    if d.spacings != [0.0; 2] {
        font.letter += d.spacings[0] * font.size;
        font.word += d.spacings[1] * font.size;
    }
    if more {
        crate::fonts::read::more(&mut font, |name| c.text(name));
        let asked = c.text("font-variant-alternates");
        if &*asked != "normal" {
            alternates(&mut c, &mut font, &asked);
        }
    }
    if m.vertical || font.turned() != Turned::Mixed {
        turned(&mut c, &mut font, m.vertical);
    }
    if font.apart().is_any() && matches!(font.turned(), Turned::Upright | Turned::Together) {
        // Letters and numbers that stand are like those of Chinese themselves.
        with_details(&mut font, |d| d.apart = Default::default());
    }
    if emphasized {
        let style = c.text("text-emphasis-style");
        s.marks = [0.0; 2];
        if super::emphasis::sign(&style, m.vertical).is_some() {
            let below = c.text("text-emphasis-position");
            let i = usize::from(below.contains(if m.vertical { "left" } else { "under" }));
            // As high as a line of letters of that size.
            s.marks[i] = (font.size * super::emphasis::SIZE * 1.15).round();
        }
    }
    if lines {
        let t = c.text("line-height");
        s.line_height = compute::pixels(&t).map(|x| x.max(0.0).min(FAR) as f32);
    }
    if turns {
        d.turn = turn(&mut c).map(Rc::new);
        leans |= d.turn.is_some();
    }
    if is_shaped {
        let s = shaped(&mut c);
        d.shaped = (s != Shaped::default()).then(|| Rc::new(s));
    }
    if contains && k.1 == 0 {
        let names = c.text("container-name");
        let t = c.text("container-type");
        let shown = c.text("display");
        // These have no width of their own to ask for.
        let is_part = shown.starts_with("table") && &*shown != "table-caption"
            || matches!(
                &*shown,
                "inline" | "inline-table" | "contents" | "ruby" | "none"
            );
        let is_replaced = !matches!(trade, Trade::Plain | Trade::Pseudo | Trade::LineEnd);
        let is_free = !is_part || &*shown == "inline" && is_replaced;
        d.container = Kind::of(&names, &t, &m, is_free).map(Rc::new);
    }
    // What it is in may make a block of it.
    let is_item = match trade {
        // These are not in the box that they take their styles from.
        Trade::Mark | Trade::Pusher => false,
        Trade::MarkItem | Trade::PusherItem => true,
        _ => up.is_some_and(|u| u.items),
    };
    if display
        || is_item
        || up.is_some_and(|u| u.formula)
        || matches!(trade, Trade::Root | Trade::Pusher)
    {
        let mut t = c.text("display");
        // What stands in a part of a formula is laid out as a block, though its
        // styles do not say so.
        let is_part = up.is_some_and(|u| u.formula);
        if is_part || matches!(trade, Trade::MarkItem | Trade::PusherItem) {
            t = crate::css::compute::as_block(&t).into();
        }
        show(&t, &mut c, &mut s, &mut d);
        s.display = trade.fit(s.display);
        if trade == Trade::Button
            && (s.display.is_flex() || s.display.is_grid())
            && page(c.vm).dom.is_html(k.0, &local_name!("input"))
        {
            // It holds nothing but its words, which no such box lays out.
            s.display = match s.display {
                Display::InlineFlex | Display::InlineGrid => Display::InlineBlock,
                _ => Display::FlowRoot,
            };
        }
        if s.is_out() {
            let id = props::id("display");
            let t = cascade::given(c.vm, c.k, id);
            s.was_inline = t.contains("inline") || t.starts_with("ruby");
        }
        if is_old_box(c.vm, c.k) {
            if trade == Trade::Fieldset && s.display.is_flex() {
                // The one with a title never was such a box.
                s.display = match s.display {
                    Display::InlineFlex => Display::InlineBlock,
                    _ => Display::FlowRoot,
                };
            } else if s.display.is_flex() {
                let down = matches!(&*c.text("-webkit-box-orient"), "vertical" | "block-axis");
                let back = &*c.text("-webkit-box-direction") == "reverse";
                tracks!().direction = match (down, back) {
                    (false, false) => FlexDirection::Row,
                    (false, true) => FlexDirection::RowReverse,
                    (true, false) => FlexDirection::Column,
                    (true, true) => FlexDirection::ColumnReverse,
                };
                // It has one line only, whatever the new way says of others,
                // and both ends of that turn with its direction.
                let g = tracks!();
                g.wrap = FlexWrap::NoWrap;
                g.justify_content = match g.justify_content {
                    Some(AlignContent::Start) => Some(AlignContent::FlexStart),
                    Some(AlignContent::End) => Some(AlignContent::FlexEnd),
                    other => other,
                };
            }
        }
        if clamps {
            s.clamp = clamped(&mut c, s.display);
        }
        // Among those what may grow may also get as small as there is room, and
        // nothing else gets any smaller.
        if is_item && is_in_old_box(c.vm, c.k) {
            match tracks.as_ref().is_some_and(|t| t.grow > 0.0) {
                true => {
                    for m in s.min.iter_mut().filter(|m| m.is_auto()) {
                        *m = Len::Px(0.0);
                    }
                }
                false => tracks!().shrink = 0.0,
            }
        }
    }
    // What runs along lines is no box that could be moved.
    if s.display == Display::Inline && !trade.is_one_thing() {
        (d.turn, d.shaped) = (None, None);
    } else if leans {
        (s.holds, s.holds_fixed) = (true, true);
    }
    s.folded = folds && s.display.is_table_part();
    // Cells know this by an older name.
    if s.display == Display::Cell {
        if let Some(side) = tracks.as_ref().and_then(|t| t.align_content) {
            s.vertical_align = match side {
                _ if on_line => VerticalAlign::Baseline,
                AlignContent::End | AlignContent::FlexEnd => VerticalAlign::Bottom,
                AlignContent::Center | AlignContent::SpaceAround | AlignContent::SpaceEvenly => {
                    VerticalAlign::Middle
                }
                _ => VerticalAlign::Top,
            };
            tracks!().align_content = None;
        }
    }
    if will != Will::default() {
        // A piece of text in a line is never turned.
        let turns = will.turns && (s.display != Display::Inline || trade.is_one_thing());
        s.holds |= will.holds || turns;
        s.holds_fixed |= will.holds_fixed || turns;
        d.faint |= will.apart || turns;
        if will.level {
            d.level = d.level.or(Some(0));
        }
    }
    if s.display.is_table_part() && s.display != Display::Caption {
        s.ratio = None;
    }
    // Neither a run of text nor most parts of a table or of ruby can be kept
    // apart from what is around them.
    let can_part = match s.display {
        _ if d.shows == Shows::Contents => false,
        Display::Inline => trade.is_one_thing(),
        Display::RubyText => false,
        Display::Cell | Display::Caption => true,
        o => !o.is_table_part(),
    };
    let is_kept = can_part && (keeps.layout || keeps.paint);
    if is_kept {
        (s.holds, s.holds_fixed, s.closed) = (true, true, true);
        s.apart = keeps.layout;
    }
    // What has no size of its own cannot do without what is in it.
    let (skippable, sizable) = match s.display {
        _ if d.shows == Shows::Contents => (false, false),
        Display::Inline => [trade.is_one_thing(); 2].into(),
        Display::RubyText => (false, false),
        Display::Cell => (false, false),
        Display::Caption => (true, true),
        o => [!o.is_table_part() && !o.is_table(); 2].into(),
    };
    d.no_anchor = no_anchor;
    d.begins = begins && k.1 == 0;
    d.skips = s.skips_contents && skippable && k.1 == 0;
    d.is_auto &= skippable;
    if d.is_auto {
        // Nothing is to jump when it is left out for a while.
        d.remembers = [true; 2];
    }
    s.unseen = d.skips && super::unseen::is_asked(page(c.vm), k.0);
    s.skips_contents &= skippable && !s.unseen;
    if skips && skippable {
        s.ignores_contents = [true; 2];
    }
    d.is_sized = s.ignores_contents != [false; 2];
    if skips || (d.is_lazy && d.is_sized && super::remembered::is_away(page(c.vm), k.0)) {
        let last = super::remembered::size(page(c.vm), k.0, s.mode.vertical);
        for i in (0..2).filter(|i| d.remembers[*i]) {
            s.instead[i] = last[i].unwrap_or(s.instead[i]);
        }
    }
    if !sizable {
        s.ignores_contents = [false; 2];
    }
    if s.ignores_contents != [false; 2] && k.1 == 0 {
        let dom = &page(c.vm).dom;
        let is_field = dom.is_html(k.0, &local_name!("select"))
            || dom.is_html(k.0, &local_name!("input"))
            || dom.is_html(k.0, &local_name!("textarea"));
        s.keeps_natural = told.map(|t| is_field && !t);
    }
    if is_kept && s.display == Display::Block {
        s.display = Display::FlowRoot;
    }
    if alone && s.display.is_grid() {
        // Such a one has no tracks from the grid around it.
        let g = tracks!();
        for t in [&mut g.columns, &mut g.rows] {
            if t.follows {
                *t = Default::default();
            }
        }
    }
    // Lanes are columns, unless a page says otherwise or has tracks for rows and
    // none for columns.
    let has_lanes = s.display.is_grid() && c.text("display").ends_with("lanes");
    if has_lanes {
        let is_none = |t: &str| matches!(t, "none" | "");
        let way = c.text("grid-lanes-direction");
        let packs = &*c.text("grid-lanes-pack") == "dense";
        let g = tracks!();
        g.lanes = Some(Lanes {
            rows: match &*way {
                "normal" | "" => {
                    is_none(&c.text("grid-template-columns"))
                        && !is_none(&c.text("grid-template-rows"))
                }
                t => t.starts_with("row"),
            },
            tracks_back: way.contains("track-reverse"),
            fills_back: way.contains("fill-reverse"),
            slack: match &*c.text("fit-tolerance") {
                "normal" => Some(Len::Px(font.size)),
                "infinite" => None,
                t => Some(c.read(t)),
            },
            dense: g.dense || packs,
        });
    }
    let e = page(c.vm).dom.element(k.0);
    let is_math = k.1 == 0 && e.is_some_and(|e| e.name.ns == ns!(mathml));
    d.formula = is_math && {
        let shown = c.text("display");
        compute::is_formula_part(c.vm, k, &shown)
    } || (d.shows == Shows::Contents && up.is_some_and(|u| u.formula));
    d.items = s.display.is_flex()
        || s.display.is_grid()
        || (d.shows == Shows::Contents && up.is_some_and(|u| u.items));
    // What scrolls one way does so the other way too, unless it is cut off there.
    if s.overflow.iter().any(|o| o.scrolls()) {
        s.overflow = s.overflow.map(|o| match o {
            Overflow::Visible => Overflow::Scroll,
            o => o,
        });
    }
    d.overflow = s.overflow;
    if is_kept && keeps.paint && s.display != Display::Inline {
        s.overflow = s.overflow.map(|o| match o {
            Overflow::Visible => Overflow::Clip,
            o => o,
        });
    }
    match trade {
        // The window shows what would be cut off here.
        Trade::Root => s.overflow = [Overflow::Visible; 2],
        Trade::Body | Trade::OldBody
            if !d.contained
                && up.is_some_and(|u| u.overflow == [Overflow::Visible; 2] && !u.contained) =>
        {
            s.overflow = [Overflow::Visible; 2];
        }
        Trade::Button | Trade::Pusher | Trade::PusherItem => {
            // Tracks begin at the top, as in any other grid.
            if !s.display.is_flex() && !s.display.is_grid() {
                let t = tracks!();
                t.align_content = t.align_content.or(Some(AlignContent::Center));
            }
            s.stands = Stands::Middle;
        }
        Trade::Legend => s.title = true,
        Trade::Fieldset => s.framed = true,
        Trade::Field => {
            s.stands = Stands::Middle;
            // What is typed in one line is cut off whatever its style says, and
            // never makes the field a box that scrolls.
            if page(c.vm).dom.is_html(k.0, &local_name!("input")) {
                s.overflow = [Overflow::Visible; 2];
            }
        }
        Trade::File => s.stands = Stands::Top,
        Trade::List => s.stands = Stands::Above(4.0),
        Trade::Tick | Trade::Slider => s.stands = Stands::Border,
        Trade::Swatch => s.stands = Stands::Contents,
        // Unlike other pictures it may be made as narrow as its room is.
        Trade::Drawing if is_item && s.min[0] == Len::Auto => s.min[0] = Len::Px(0.0),
        _ => {}
    }
    if trade == Trade::Tick && !d.bare {
        // One that looks as it does by itself has an edge of its own. A page
        // that gives it another also gives it room for its own drawing, which
        // is not to be seen until it takes the usual looks away.
        s.border = [0.0; 4];
        s.padding = [Len::Px(0.0); 4];
    }
    s.sheds = matches!(trade, Trade::OldBody | Trade::OldCell);
    if matches!(trade, Trade::Spaced | Trade::Paragraph) {
        // Those that the page asks for are shown everywhere.
        let mut is_own = |a, b| !cascade::is_authored(c.vm, k, &[props::id(a), props::id(b)]);
        s.soft = [
            is_own("margin-top", "margin-block-start"),
            trade == Trade::Paragraph && is_own("margin-bottom", "margin-block-end"),
        ];
    }
    // An item without a mark is a block like others: with nothing in it, it
    // takes no room.
    if d.item && &*d.list.kind == "none" && &*c.text("list-style-image") == "none" {
        d.item = false;
        if s.display == Display::ListItem {
            s.display = Display::Block;
        }
    }
    s.tracks = tracks.map(|t| shared(c.kept, t));
    let same = up.filter(|u| *u.look.font == font);
    s.font = same.map_or_else(|| Rc::new(font), |u| u.look.font.clone());
    if trade == Trade::LineEnd {
        // No box is made for the end of a line, so it cannot be put elsewhere.
        s = Style {
            clear: s.clear,
            ..s.anonymous(Display::Inline)
        };
    }
    if trade == Trade::Foreign {
        super::foreign::fit(&mut s, &mut d);
    }
    // Text may take over that of the parent when it looks the same.
    let text = s.anonymous(Display::Inline);
    d.text = match up.filter(|u| u.text.style == text) {
        Some(u) => u.text.clone(),
        None => Look::new(text),
    };
    d.look = Look::new(s);
    d
}
/// Whether the lines in a box run from the bottom to the top, so that what is
/// at the left of them is at its bottom.
fn goes_up(d: &Dress) -> bool {
    d.look.mode.vertical && d.look.style.font.turned() == Turned::Upward
}
/// How the letters of a font stand on lines that run downwards.
fn turned(c: &mut Maker, font: &mut Font, vertical: bool) {
    let way = if !vertical {
        Turned::Mixed
    } else {
        // Where all is on its side, nothing stands, and so nothing together.
        match (&*c.text("writing-mode"), &*c.text("text-orientation")) {
            ("sideways-lr", _) => Turned::Upward,
            ("sideways-rl", _) => Turned::Sideways,
            _ if &*c.text("text-combine-upright") == "all" => Turned::Together,
            (_, "sideways" | "sideways-right") => Turned::Sideways,
            (_, "upright") => Turned::Upright,
            _ => Turned::Mixed,
        }
    };
    if font.turned() != way {
        with_details(font, |d| d.turned = way);
    }
}
/// Changes what few fonts are asked for.
fn with_details(font: &mut Font, change: impl FnOnce(&mut FontDetails)) {
    let mut details = font.details.as_deref().cloned().unwrap_or_default();
    change(&mut details);
    font.details = (details != FontDetails::default()).then(|| Rc::new(details));
}
/// What gets room beside letters of Chinese and Japanese.
fn apart(t: &str) -> Apart {
    let has = |word: &str| t.split(' ').any(|w| w == word);
    // Only a page that speaks of it has it: what is usual by the standard is
    // not what pages are made for.
    let both = has("auto") || has("normal");
    Apart {
        letters: both || has("ideograph-alpha"),
        numbers: both || has("ideograph-numeric"),
    }
}
fn side(name: &str, start: &str) -> Option<usize> {
    let rest = name.strip_prefix(start)?;
    SIDES.iter().position(|s| rest.starts_with(s))
}
/// Whether a box is laid out in the way that was there before `flex`. That has
/// properties of its own, which mean nothing in any other box.
fn is_old_box(vm: &mut Vm, k: Key) -> bool {
    cascade::given(vm, k, props::id("display")).starts_with("-webkit-")
}
fn is_in_old_box(vm: &mut Vm, k: Key) -> bool {
    cascade::above(vm, k).is_some_and(|up| is_old_box(vm, up))
}
fn show(t: &str, c: &mut Maker, s: &mut Style, d: &mut Dress) {
    s.display = match t {
        "none" => {
            d.shows = Shows::None;
            return;
        }
        "contents" => {
            d.shows = Shows::Contents;
            return;
        }
        "block" | "block ruby" => Display::Block,
        "block math" => Display::FlowRoot,
        "math" | "inline math" => Display::InlineBlock,
        "inline-block" => Display::InlineBlock,
        "flow-root" => Display::FlowRoot,
        "flex" => Display::Flex,
        "inline-flex" => Display::InlineFlex,
        "grid" | "grid-lanes" => Display::Grid,
        "inline-grid" | "inline-grid-lanes" => Display::InlineGrid,
        "table" => Display::Table,
        "inline-table" => Display::InlineTable,
        "table-header-group" => Display::HeadGroup,
        "table-row-group" => Display::RowGroup,
        "table-footer-group" => Display::FootGroup,
        "table-row" => Display::Row,
        "table-cell" => Display::Cell,
        "table-column-group" => Display::ColumnGroup,
        "table-column" => Display::Column,
        "table-caption" => Display::Caption,
        "ruby-text" => Display::RubyText,
        // Its old form. With everything one below the other it is a block that
        // ends after so many lines, if it is to.
        "-webkit-box" | "-webkit-inline-box" => {
            let down = matches!(&*c.text("-webkit-box-orient"), "vertical" | "block-axis");
            let ends = down && &*c.text("continue") != "normal";
            match (ends, t == "-webkit-box") {
                (true, true) => Display::FlowRoot,
                (true, false) => Display::InlineBlock,
                (false, true) => Display::Flex,
                (false, false) => Display::InlineFlex,
            }
        }
        t if t.contains("list-item") => {
            d.item = true;
            match (t.contains("inline"), t.contains("flow-root")) {
                (true, true) => Display::InlineBlock,
                (true, false) => Display::Inline,
                // One without anything in it is still as high as its mark.
                (false, is_closed) => {
                    s.closed = is_closed;
                    Display::ListItem
                }
            }
        }
        // It never goes into the block after it, and stands before that as one.
        "run-in" | "run-in ruby" => Display::Block,
        "run-in flow-root" | "run-in math" => Display::FlowRoot,
        "run-in table" => Display::Table,
        "run-in flex" => Display::Flex,
        "run-in grid" | "run-in grid-lanes" => Display::Grid,
        _ => Display::Inline,
    };
    // Cells and what else belongs to a table are cut off like blocks only.
    if matches!(s.display, Display::ColumnGroup | Display::Column) {
        s.overflow = [Overflow::Visible; 2];
    }
}
/// Where a block that shows only a part of what is in it ends. The old words for
/// it count only among the old ones for boxes below each other.
fn clamped(c: &mut Maker, display: Display) -> Option<Rc<Clamp>> {
    let how = c.text("continue");
    let is_old = &*how == "-webkit-legacy";
    let holds_lines = matches!(
        display,
        Display::Block | Display::FlowRoot | Display::InlineBlock | Display::ListItem
    );
    if &*how == "normal" || !holds_lines || (is_old && !is_old_box(c.vm, c.k)) {
        return None;
    }
    let most = c.text("max-lines");
    let mark: Option<String> = match &*c.text("block-ellipsis") {
        "ellipsis" => Some("\u{2026}".into()),
        "no-ellipsis" => None,
        t => tokens(t).iter().find_map(|t| match &t.t {
            Token::Str(s) => Some(s.to_string()),
            _ => None,
        }),
    };
    // It is on one line, whatever is in it.
    let is_break = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    let mark = mark.map(|m| {
        let mut out = String::new();
        for c in m.chars() {
            match is_break(c) {
                true if out.ends_with(' ') => {}
                true => out.push(' '),
                false => out.push(c),
            }
        }
        Rc::from(out)
    });
    Some(Rc::new(Clamp {
        lines: most
            .split(' ')
            .find_map(|n| n.parse().ok())
            .filter(|n| *n > 0),
        fits: most.contains("auto"),
        mark,
        cuts: is_old || &*c.text("text-overflow") != "clip",
        is_old,
    }))
}
fn ratio(t: &str) -> Option<(f32, bool)> {
    let first = t.contains("auto");
    let mut n = t
        .split(['/', ' '])
        .filter_map(|x| x.trim().parse::<f32>().ok());
    let w = n.next()?;
    let r = w / n.next().unwrap_or(1.0);
    (r.is_finite() && r > 0.0).then_some((r, first))
}
/// Reads how large something is, which may be as large as another box.
fn sized(c: &mut Maker, d: &mut Dress, s: &mut Style, name: &str, which: Which, axis: usize) {
    d.anchored |= speaks_of_it(name, &c.text(name));
    let (l, by) = c.size(name);
    match which {
        Which::Least => s.min[axis] = l,
        Which::Most => s.max[axis] = l,
        _ => s.size[axis] = l,
    }
    s.resizes(which, axis, by);
}
/// Where something is to stand, and whether it is to stay where one can scroll
/// to it if it does not fit.
fn read_safe<T>(t: &str, read: fn(&str) -> Option<T>) -> (Option<T>, bool) {
    (read(t), t.starts_with("safe "))
}
/// An item can also say that nothing said of all of them goes for it.
fn align_self(t: &str) -> Option<AlignItems> {
    match t.rsplit(' ').next() {
        Some("normal") => Some(AlignItems::Normal),
        // Without an anchor it stands in the middle of the room it has.
        Some("anchor-center") => Some(AlignItems::Center),
        _ => align_items(t),
    }
}
pub(super) fn align_items(t: &str) -> Option<AlignItems> {
    if t == "last baseline" {
        return Some(AlignItems::LastBaseline);
    }
    Some(match t.rsplit(' ').next()? {
        "start" => AlignItems::Start,
        "end" => AlignItems::End,
        "self-start" => AlignItems::SelfStart,
        "self-end" => AlignItems::SelfEnd,
        "left" => AlignItems::Left,
        "right" => AlignItems::Right,
        "flow-start" | "flex-start" => AlignItems::FlexStart,
        "flow-end" | "flex-end" => AlignItems::FlexEnd,
        "center" | "anchor-center" => AlignItems::Center,
        "baseline" if t.starts_with("last") => AlignItems::LastBaseline,
        "baseline" => AlignItems::Baseline,
        "stretch" => AlignItems::Stretch,
        _ => return None,
    })
}
fn align_content(t: &str) -> Option<AlignContent> {
    Some(match t.rsplit(' ').next()? {
        "baseline" if t.starts_with("last") => AlignContent::End,
        "start" | "baseline" => AlignContent::Start,
        "end" => AlignContent::End,
        "left" => AlignContent::Left,
        "right" => AlignContent::Right,
        "flow-start" | "flex-start" => AlignContent::FlexStart,
        "flow-end" | "flex-end" => AlignContent::FlexEnd,
        "center" => AlignContent::Center,
        "stretch" => AlignContent::Stretch,
        "space-between" | "justify" => AlignContent::SpaceBetween,
        "space-around" => AlignContent::SpaceAround,
        "space-evenly" => AlignContent::SpaceEvenly,
        _ => return None,
    })
}
fn shaped(c: &mut Maker) -> Shaped {
    let far = compute::pixels(&c.text("perspective"));
    Shaped {
        seen_from: far.map(|far| {
            let origin = crate::css::decl::words(&c.text("perspective-origin"));
            let word = |i: usize| origin.get(i).cloned().unwrap_or("50%".into());
            (far.max(1.0), [word(0), word(1)])
        }),
        keeps_space: crate::scene::depth::keeps_space(c.vm, c.k),
        has_no_back: &*c.text("backface-visibility") == "hidden",
    }
}
fn turn(c: &mut Maker) -> Option<Turn> {
    let mut text = String::new();
    let translate = c.text("translate");
    if &*translate != "none" {
        let parts: Vec<String> = crate::css::decl::words(&translate);
        text += match parts.len() {
            3 => "translate3d(",
            _ => "translate(",
        };
        text += &parts.join(",");
        text.push(')');
    }
    let rotate = c.text("rotate");
    if &*rotate != "none" {
        let parts: Vec<&str> = rotate.split(' ').collect();
        text += &match parts[..] {
            [a] => format!("rotate({a})"),
            ["x", a] => format!("rotateX({a})"),
            ["y", a] => format!("rotateY({a})"),
            ["z", a] => format!("rotate({a})"),
            [x, y, z, a] => format!("rotate3d({x},{y},{z},{a})"),
            _ => String::new(),
        };
    }
    let scale = c.text("scale");
    if &*scale != "none" {
        let parts: Vec<&str> = scale.split(' ').collect();
        let name = if parts.len() == 3 { "scale3d" } else { "scale" };
        text += &format!("{name}({})", parts.join(","));
    }
    let own_from = text.len();
    let own = c.text("transform");
    if &*own != "none" {
        text += &own;
    }
    let along = along::read(c.vm, c.k).map(Box::new);
    if text.is_empty() && along.is_none() {
        return None;
    }
    let origin = c.text("transform-origin");
    let words = crate::css::decl::words(&origin);
    let word = |i: usize| words.get(i).cloned().unwrap_or("50%".into());
    let origin_text = [word(0), word(1)];
    let deep = words.get(2).and_then(|t| compute::pixels(t));
    let fixed = match text.contains('%') || text.contains("calc") {
        true => None,
        false => matrix::read(&text).map(|m| m.0),
    };
    Some(Turn {
        fixed,
        text,
        own_from,
        along,
        origin: [c.read(&origin_text[0]), c.read(&origin_text[1])],
        origin_text,
        deep: deep.filter(|x| x.is_finite()).unwrap_or(0.0),
        by_content: matches!(&*c.text("transform-box"), "content-box" | "fill-box"),
        env: c.env,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_with_the_same_thousand_tracks_have_them_together() {
        let grid = |t: &str| Tracks {
            rows: super::super::grid::template(t, &mut |_| Len::Px(1.0)),
            ..Tracks::default()
        };
        let mut kept = Vec::new();
        let many = shared(&mut kept, grid("repeat(999, 1px)"));
        assert_eq!(many.rows.before.tracks.len(), 999);
        let same = shared(&mut kept, grid("repeat(999, 1px)"));
        assert!(Rc::ptr_eq(&many, &same));
        let other = shared(&mut kept, grid("repeat(998, 1px)"));
        assert!(!Rc::ptr_eq(&many, &other));
        // Few of them are not worth a look at the others.
        shared(&mut kept, grid("1px 1px"));
        assert_eq!(kept.len(), 2);
        for i in 40..100 {
            shared(&mut kept, grid(&format!("repeat({i}, 1px)")));
        }
        assert_eq!(kept.len(), 16);
    }
}

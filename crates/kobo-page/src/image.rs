//! `img`: which picture it shows, how large that is, and when the page hears
//! that it has arrived.
//!
//! Nothing is decoded. The file is only read as far as its size goes, or the
//! program that fetches it says the size itself with [`Arrival::Picture`].

use crate::conv;
use crate::css::watch::screen_of;
use crate::error::dom_error;
use crate::event::{fire, Target, QUIET};
use crate::global::this_is;
use crate::html::IMAGE;
use crate::idl::{op, ro};
#[cfg(feature = "offline")]
use crate::net::Head;
use crate::net::{Arrival, Rank, Request};
use crate::number;
use crate::page::{page, wrap, Page, Part};
use crate::picture_size::{look, Look};
use crate::reflect::{CROSS_ORIGIN, REFERRER};
use crate::srcset::{asks_for_its_width, chooses, measured_by, select};
use crate::url::Url;
use kobo_dom::{local_name, ns, Dom, LocalName, NodeId, Text};
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Phase {
    /// There is nothing to load.
    #[default]
    Empty,
    /// It has been decided to look again, but not at what yet.
    Looking,
    /// It is far from what is in sight, and is not fetched before it is near.
    Waiting,
    Loading,
    Done,
    Broken,
}
/// How large a picture is. A density only shrinks what its file says, not what
/// was made up for a drawing without a size.
#[derive(Clone, Copy, Default)]
struct Size {
    sides: [u32; 2],
    from_file: [bool; 2],
    shaped: bool,
}
impl Size {
    fn of(w: u32, h: u32) -> Size {
        Size {
            sides: [w, h],
            from_file: [true; 2],
            shaped: true,
        }
    }
    /// `None` for what is no picture.
    fn seen(look: Look) -> Option<Size> {
        match look {
            Look::Size(w, h) => Some(Size::of(w, h)),
            Look::Drawing(w, h, from_file, shaped) => Some(Size {
                sides: [w, h],
                from_file,
                shaped,
            }),
            Look::More | Look::None => None,
        }
    }
}
#[derive(Default)]
struct Image {
    phase: Phase,
    /// What it shows, or is about to.
    url: String,
    how: How,
    density: f64,
    size: Size,
    /// Counts the decisions to look again, of which only the last counts.
    turn: u32,
    /// The window whose `load` waits for it.
    holds: Option<RealmId>,
    /// Promises of `decode()`.
    decoding: Vec<Obj>,
    /// Its size is known and `load` waits for the rest of its file.
    is_filing: bool,
    /// What it shows until the next one is there.
    before: Option<(String, f64, Size)>,
    /// What it goes back to when the file cannot be had that it would rather
    /// show now that there is more or less room.
    back: Option<Box<Image>>,
    /// The `load` of the window does not wait for it, as it has waited itself
    /// for somebody to come near.
    is_free: bool,
    /// What was chosen for it while it waits.
    picked: Option<(String, f64)>,
    /// How wide it was drawn last, if it asks for that.
    drawn: Option<f64>,
}
impl Image {
    /// What is to be seen of it now: its address, density and size. It stays when the address changes, as the
    /// next picture can take long to come. Pages often want another size of
    /// the same one as soon as their scripts run.
    fn shown(&self) -> Option<(&str, f64, Size)> {
        match self.phase {
            Phase::Done => Some((&self.url, self.density, self.size)),
            Phase::Looking | Phase::Waiting | Phase::Loading => {
                let (url, density, size) = self.before.as_ref()?;
                Some((url, *density, *size))
            }
            Phase::Empty | Phase::Broken => None,
        }
    }
}
/// How a picture is asked for, by the `crossorigin` of its element. What came
/// one way is not known to be allowed another way.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum How {
    #[default]
    Plain,
    Allowed,
    /// With what the reader is known by there.
    Known,
}
impl How {
    fn of(dom: &Dom, n: NodeId) -> How {
        match dom.attr(n, &local_name!("crossorigin")) {
            None => How::Plain,
            Some(t) if t.to_str().eq_ignore_ascii_case("use-credentials") => How::Known,
            Some(_) => How::Allowed,
        }
    }
}
struct Coming {
    url: String,
    how: How,
    /// What has come of it.
    body: Vec<u8>,
    /// Somebody looks at the place where it goes.
    is_seen: bool,
}
#[derive(Default)]
struct Images {
    /// One has come that somebody looks at, since the last scene.
    has_filled: bool,
    all: HashMap<NodeId, Image>,
    /// Files on their way.
    coming: HashMap<u64, Coming>,
    /// Pictures that have been seen, so that a second one is there at once.
    seen: HashMap<(String, How), Size>,
    /// Where files came from in the end, and whom they may be read by.
    heads: HashMap<(String, How), (String, Option<String>)>,
    /// Those that wait until they are near.
    waiting: Vec<NodeId>,
    /// Those whose size is said by a source of their `picture`.
    measured: HashMap<NodeId, NodeId>,
    /// Those that go by how wide they are drawn.
    by_width: HashSet<NodeId>,
}
impl Part for Images {
    fn weigh(&self) -> usize {
        let files: usize = self.coming.values().map(|c| c.body.len()).sum();
        files + self.all.values().map(|i| 200 + i.url.len()).sum::<usize>()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for i in self.all.values() {
            for &p in &i.decoding {
                m.object(p);
            }
        }
    }
    fn nodes(&self) -> Vec<NodeId> {
        // One that is loading stays for as long as somebody may hear of it.
        self.all
            .iter()
            .filter(|(_, i)| matches!(i.phase, Phase::Looking | Phase::Loading))
            .map(|x| *x.0)
            .collect()
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.all.retain(|&n, _| !gone(n));
        self.waiting.retain(|&n| !gone(n));
        self.measured.retain(|&n, &mut s| !gone(n) && !gone(s));
        self.by_width.retain(|&n| !gone(n));
    }
}
fn images(vm: &mut Vm) -> &mut Images {
    page(vm).part()
}
/// An `img`, a button that is one, or a picture in a drawing.
fn is_image(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, &local_name!("img")) || is_button(dom, n) || is_drawn(dom, n)
}
fn is_drawn(dom: &Dom, n: NodeId) -> bool {
    let e = dom.element(n);
    e.is_some_and(|e| e.name.local == local_name!("image") && e.name.ns == ns!(svg))
}
/// Whether an attribute is there that names what an image shows.
fn is_named(dom: &Dom, n: NodeId) -> bool {
    if is_drawn(dom, n) {
        return crate::svg::written(dom, n, "href").is_some();
    }
    dom.has_attr(n, &local_name!("src")) || dom.has_attr(n, &local_name!("srcset"))
}
fn is_button(dom: &Dom, n: NodeId) -> bool {
    crate::forms::is_input(dom, n) && crate::forms::input_type(dom, n) == crate::forms::Type::Image
}
/// The address to show and its density.
fn chosen(vm: &mut Vm, n: NodeId) -> Option<(String, f64)> {
    let p = page(vm);
    if is_button(&p.dom, n) {
        let src = p.dom.attr(n, &local_name!("src"));
        return src.map(|t| (t.to_str(), 1.0));
    }
    if is_drawn(&p.dom, n) {
        return crate::svg::written(&p.dom, n, "href").map(|t| (t.trim().into(), 1.0));
    }
    if !chooses(&p.dom, n) {
        let src = p.dom.attr(n, &local_name!("src"));
        let src = src.map(|t| t.to_str()).filter(|t| !t.is_empty());
        return src.map(|t| (t, 1.0));
    }
    let doc = p.dom.node(n).doc;
    if crate::frame::frame_of(p, doc).is_some() {
        // Another file may do once the frame has another size.
        crate::boxes::watch_views(p);
    }
    let how = How::of(&p.dom, n);
    let drawn = match asks_for_its_width(&p.dom, n) {
        true => {
            let now = crate::layout::element(p, n).map(|b| b.content.width);
            let s = images(vm);
            s.by_width.insert(n);
            let i = s.all.entry(n).or_default();
            i.drawn = now.or(i.drawn);
            i.drawn
        }
        false => None,
    };
    let room = screen_of(vm, doc);
    let base = crate::document::base_url(vm, doc);
    let p: &Page = page(vm);
    let seen = p.part_ref::<Images>().map(|i| &i.seen);
    let is_there = |address: &str| {
        address.starts_with("data:")
            || crate::url::resolve(&base, address).is_some_and(|full| {
                crate::scene::pictures::has_come(p, &full)
                    || seen.is_some_and(|s| s.contains_key(&(full, how)))
            })
    };
    select(&p.dom, n, drawn, &room, &is_there)
}

pub fn install(vm: &mut Vm) {
    let proto = crate::idl::install(vm, &IMAGE);
    crate::idl::members(
        vm,
        proto,
        &[
            ro("naturalWidth", |vm, c| natural(vm, c, 0)),
            ro("naturalHeight", |vm, c| natural(vm, c, 1)),
            ro("complete", |vm, c| {
                let n = this_is(vm, c, &IMAGE)?;
                Ok(Value::bool(is_complete(page(vm), n)))
            }),
            ro("currentSrc", |vm, c| {
                let n = this_is(vm, c, &IMAGE)?;
                let i = images(vm).all.get(&n);
                let own = |i: &Image| match (i.shown(), &i.back) {
                    (Some(s), _) => real(s.0).to_string(),
                    (None, Some(back)) => real(&back.url).to_string(),
                    (None, None) => real(&i.url).to_string(),
                };
                let url = i.map(own);
                Ok(vm.new_str(&url.unwrap_or_default()))
            }),
            ro("x", |vm, c| place(vm, c, 0)),
            ro("y", |vm, c| place(vm, c, 1)),
        ],
        &[op("decode", 0, decode)],
    );
    crate::global::factory(vm, "Image", 0, make, &IMAGE);
}
/// `new Image(width, height)`
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    if !c.is_construct() {
        return Err(vm.type_error("Constructor Image requires 'new'"));
    }
    let p = page(vm);
    let doc = p.doc();
    let n = p.dom.make_element(doc, kobo_dom::tree::html_name("img"));
    for (i, name) in ["width", "height"].into_iter().enumerate() {
        let v = c.arg(vm, i);
        if !v.is_undefined() {
            let x = conv::unsigned_long(vm, v)?;
            let x = if x > i32::MAX as u32 { 0 } else { x };
            let dom = &mut page(vm).dom;
            dom.set_attr(n, LocalName::from(name), Text::from(x.to_string()));
        }
    }
    crate::changes::settle(vm)?;
    crate::global::made(vm, c, &IMAGE, n)
}

fn image_of(p: &Page, n: NodeId) -> Option<&Image> {
    p.part_ref::<Images>()?.all.get(&n)
}
fn size_of(p: &Page, n: NodeId) -> (u32, u32) {
    let Some((_, density, size)) = image_of(p, n).and_then(Image::shown) else {
        return (0, 0);
    };
    let side = |s: usize| {
        let x = f64::from(size.sides[s]);
        let d = if size.from_file[s] { density } else { 1.0 };
        (x / d).round() as u32
    };
    (side(0), side(1))
}
/// The size of a picture that has come, and whether it has a shape to keep.
pub fn natural_size(p: &Page, n: NodeId) -> Option<([u32; 2], bool)> {
    let (_, _, size) = image_of(p, n)?.shown()?;
    let (w, h) = size_of(p, n);
    Some(([w, h], size.shaped))
}
/// Which sides of a picture its file tells. A drawing may only have a shape, and
/// then it is as wide as there is room.
pub fn told_sides(p: &Page, n: NodeId) -> [bool; 2] {
    let shown = image_of(p, n).and_then(Image::shown);
    shown.map_or([true; 2], |(_, _, size)| size.from_file)
}
/// The elements that show this picture hear that it cannot be shown after all.
/// False if there are none.
pub fn lost(vm: &mut Vm, address: &str) -> bool {
    let all = images(vm).all.iter();
    let is_one = |i: &Image| i.phase == Phase::Done && i.url == address;
    let all: Vec<NodeId> = all.filter(|(_, i)| is_one(i)).map(|x| *x.0).collect();
    for n in &all {
        crate::boxes::resized(page(vm), *n);
    }
    !all.is_empty()
}
/// Whether a picture has come, for whatever it was asked for.
pub fn is_there(p: &Page, address: &str) -> bool {
    let is_seen = |i: &Images| {
        let ways = [How::Plain, How::Allowed, How::Known];
        let mut all = ways.iter().map(|how| (address.to_string(), *how));
        all.any(|k| i.seen.contains_key(&k))
    };
    p.part_ref::<Images>().is_some_and(is_seen) || crate::scene::pictures::has_come(p, address)
}
/// Whether it is known that a picture cannot be shown.
pub fn has_failed(p: &Page, n: NodeId) -> bool {
    image_of(p, n).is_some_and(|i| match i.phase {
        Phase::Broken => true,
        Phase::Done => crate::scene::pictures::is_broken(p, &i.url),
        _ => false,
    })
}
/// The words that stand for a picture that has failed or was never named.
/// While one is on its way its place stays empty.
pub fn words_for(p: &Page, n: NodeId) -> Option<String> {
    // One that never had an address was never looked at.
    let stands = |i: &Image| match i.phase {
        Phase::Broken | Phase::Empty => true,
        // Its size was fine, and the rest of it was not.
        Phase::Done => crate::scene::pictures::is_broken(p, &i.url),
        _ => false,
    };
    if !image_of(p, n).is_none_or(stands) {
        return None;
    }
    let says = |name| {
        let t = p.dom.attr(n, &name)?.to_str();
        let t = t.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
        (!t.is_empty()).then_some(t)
    };
    let alt = says(local_name!("alt"));
    match is_button(&p.dom, n) {
        // It can be pressed all the same, for which it has to be seen.
        true => alt
            .or_else(|| says(local_name!("value")))
            .or_else(|| Some("Submit".into())),
        false => alt,
    }
}
/// The address of the picture a film shows before it runs.
pub fn poster(vm: &mut Vm, n: NodeId) -> Option<String> {
    poster_address(vm, n).filter(|url| !defer_poster(vm, n, url))
}
/// Resolve again when the video comes near. Its poster or base may have changed.
pub fn poster_address(vm: &mut Vm, n: NodeId) -> Option<String> {
    let p = page(vm);
    let t = p.dom.attr(n, &LocalName::from("poster"))?.to_str();
    let t = t.trim().to_string();
    let doc = p.dom.node(n).doc;
    if t.is_empty() {
        return None;
    }
    let base = crate::document::base_url(vm, doc);
    crate::url::resolve(&base, &t)
}
/// A poster can be the only resource on a video. Wait with the images,
/// independently of the media player and its source selection.
pub fn defer_poster(vm: &mut Vm, n: NodeId, url: &str) -> bool {
    use crate::scene::pictures;
    let p = page(vm);
    if !is_lazy(&p.dom, n) || pictures::has_entry(p, url) {
        return false;
    }
    if p.dom.node(n).connected && pictures::is_on(vm) {
        let s = images(vm);
        if !s.waiting.contains(&n) {
            s.waiting.push(n);
            page(vm).tasks.draw();
        }
    }
    true
}
/// The address of the picture an element shows.
pub fn address(p: &Page, n: NodeId) -> Option<&str> {
    Some(image_of(p, n)?.shown()?.0)
}
/// Whether scripts of the document may read the pixels of a picture in it: it
/// comes from the same place, or the place it is from allows it.
pub fn can_be_read(p: &Page, n: NodeId) -> bool {
    let doc = p.dom.node(n).doc;
    let own = p.dom.document(doc).map(|d| d.url.as_str());
    let (Some(url), Some(own)) = (address(p, n), own) else {
        return false;
    };
    if url.starts_with("data:") || url.starts_with("blob:") {
        return true;
    }
    #[cfg(feature = "offline")]
    if url.starts_with(OURS) {
        return crate::scene::pictures::is_open(p, url);
    }
    let how = image_of(p, n).map_or(How::Plain, |i| i.how);
    let images = p.part_ref::<Images>();
    let head = images.and_then(|i| i.heads.get(&(url.to_string(), how)));
    let Some((from, allowed)) = head else {
        // Whoever fetched it did not say.
        return false;
    };
    let same = |a: &str| crate::url::same_origin(a, own);
    let is_allowed = |a: &String| a == "*" || *a == crate::url::origin(own);
    same(url) && same(from) || how != How::Plain && allowed.as_ref().is_some_and(is_allowed)
}
fn natural(vm: &mut Vm, c: &Call, side: u8) -> Res<Value> {
    let n = this_is(vm, c, &IMAGE)?;
    let (w, h) = size_of(page(vm), n);
    Ok(Value::from_u32(if side == 0 { w } else { h }))
}
/// `x` and `y`: where its border box is on the page, as if nothing were turned
/// or scrolled.
fn place(vm: &mut Vm, c: &Call, side: usize) -> Res<Value> {
    use crate::layout::{wait_for, What};
    let n = this_is(vm, c, &IMAGE)?;
    wait_for(vm, What::Boxes)?;
    let at = crate::geometry::ask(vm, |b, p| b.has_box(n).then(|| b.between(p, n, None)));
    let at = at.flatten().unwrap_or_default();
    Ok(Value::num(at[side].round()))
}
/// How large an image is drawn, if it is, whatever its styles do to it after
/// that.
fn drawn_size(vm: &mut Vm, n: NodeId) -> Res<Option<[f64; 2]>> {
    use crate::layout::{wait_for, What};
    if !page(vm).dom.node(n).connected || !crate::layout::is_there(page(vm)) {
        return Ok(None);
    }
    wait_for(vm, What::Boxes)?;
    if crate::boxes::unseen::ask(vm, n) {
        wait_for(vm, What::Boxes)?;
    }
    crate::layout::refresh_for_script(vm);
    let p = page(vm);
    let Some(own) = crate::layout::element(p, n) else {
        return Ok(None);
    };
    if own.content.width > 0.0 || own.content.height > 0.0 {
        return Ok(Some([own.content.width, own.content.height]));
    }
    // The words in its place are no box of their own, but have a size.
    let has_words = words_for(p, n).is_some();
    let words = || crate::geometry::ask(vm, |b, p| b.offset_size(p, n));
    let words = has_words.then(words).flatten();
    Ok(Some(words.unwrap_or_default()))
}
/// `width` and `height`: how large it is drawn. For one that is not, what the
/// attribute says, then what the other one and the shape of the picture make of
/// it, then the picture itself.
fn shown(vm: &mut Vm, n: NodeId, name: &str, other: &str, side: u8) -> Res<Value> {
    if let Some(size) = drawn_size(vm, n)? {
        return Ok(Value::num(size[usize::from(side)].round()));
    }
    let p = page(vm);
    let read = |name: &str| {
        p.dom
            .attr(n, &LocalName::from(name))
            .and_then(number::integer)
            .filter(|&x| (0.0..=2_147_483_647.0).contains(&x))
    };
    if let Some(x) = read(name) {
        return Ok(Value::num(x));
    }
    let (w, h) = size_of(p, n);
    let (own, across) = if side == 0 { (w, h) } else { (h, w) };
    let shaped = image_of(p, n).is_some_and(|i| i.size.shaped);
    let drawn = across > 0 && shaped && crate::focus::is_shown(p, n);
    if let Some(o) = read(other).filter(|_| drawn) {
        return Ok(Value::num((o * f64::from(own) / f64::from(across)).round()));
    }
    Ok(Value::from_u32(own))
}
pub fn width(vm: &mut Vm, n: NodeId) -> Res<Value> {
    if !is_image(&page(vm).dom, n) {
        return Ok(Value::ZERO);
    }
    shown(vm, n, "width", "height", 0)
}
pub fn height(vm: &mut Vm, n: NodeId) -> Res<Value> {
    if !is_image(&page(vm).dom, n) {
        return Ok(Value::ZERO);
    }
    shown(vm, n, "height", "width", 1)
}
/// `complete`: nothing that this picture is to show is still on its way.
pub fn is_complete(p: &Page, n: NodeId) -> bool {
    let src = p.dom.attr(n, &local_name!("src"));
    let set = p.dom.has_attr(n, &local_name!("srcset"));
    if !set && src.is_none_or(Text::is_empty) {
        return true;
    }
    let image = p.part_ref::<Images>().and_then(|i| i.all.get(&n));
    image.is_some_and(|i| {
        !i.is_filing && matches!(i.phase, Phase::Done | Phase::Broken | Phase::Empty)
    })
}

/// Something that decides about the picture has changed.
pub fn attribute_changed(
    vm: &mut Vm,
    n: NodeId,
    name: &LocalName,
    [old, new]: [Option<&Text>; 2],
) -> Res<()> {
    let dom = &page(vm).dom;
    if is_image(dom, n) {
        let matters = match &**name {
            "href" => is_drawn(dom, n) && old != new,
            _ if is_drawn(dom, n) => false,
            "src" | "srcset" | "sizes" => true,
            // Another word for the same thing changes nothing.
            "crossorigin" => CROSS_ORIGIN.say(old) != CROSS_ORIGIN.say(new),
            "referrerpolicy" => REFERRER.say(old) != REFERRER.say(new),
            // One that waited does not have to any more.
            "loading" => {
                let i = image_of(page(vm), n);
                i.is_some_and(|i| i.phase == Phase::Waiting) && !is_lazy(&page(vm).dom, n)
            }
            _ => false,
        };
        if !matters {
            return Ok(());
        }
        if &**name == "loading" {
            // It shows what was chosen while it waited.
            let i = images(vm).all.entry(n).or_default();
            let picked = i.picked.take();
            return load(vm, n, picked);
        }
        update(vm, n)?;
    } else if dom.is_html(n, &local_name!("source"))
        && matches!(&**name, "srcset" | "sizes" | "media" | "type")
    {
        if let Some(p) = dom.parent(n) {
            source_changed(vm, p, Some(n))?;
        }
    } else if dom.is_html(n, &local_name!("source")) && matches!(&**name, "width" | "height") {
        let all: Vec<NodeId> = std::iter::successors(dom.next(n), |&n| dom.next(n))
            .filter(|&c| is_image(dom, c))
            .collect();
        for n in all {
            measure(vm, n, true);
        }
    }
    Ok(())
}
/// The sources of a `picture` changed, which matters to the images from
/// `first` on.
fn source_changed(vm: &mut Vm, picture: NodeId, first: Option<NodeId>) -> Res<()> {
    let dom = &page(vm).dom;
    if !dom.is_html(picture, &local_name!("picture")) {
        return Ok(());
    }
    let all: Vec<NodeId> = std::iter::successors(first, |&n| dom.next(n))
        .filter(|&c| is_image(dom, c))
        .collect();
    for n in all {
        update(vm, n)?;
    }
    Ok(())
}
/// Something came into a `picture` or left it. An image that did looks again,
/// and so do those behind a source that did.
pub fn children_changed(
    vm: &mut Vm,
    picture: NodeId,
    added: &[NodeId],
    removed: &[NodeId],
    next: Option<NodeId>,
) -> Res<()> {
    if !page(vm).dom.is_html(picture, &local_name!("picture")) {
        return Ok(());
    }
    let source = local_name!("source");
    let mut first = None;
    for &n in added.iter().chain(removed) {
        let dom = &page(vm).dom;
        if is_image(dom, n) {
            // Reparenting can select a different source, but joining a
            // picture with the same running request does not invalidate
            // callers already waiting for its bytes.
            if image_of(page(vm), n).is_some_and(|i| i.phase == Phase::Loading) {
                if let Some((url, density)) = chosen(vm, n) {
                    let selected = full(vm, n, &url).map(|url| name_for(page(vm), url));
                    let how = How::of(&page(vm).dom, n);
                    if let Some(i) = images(vm).all.get_mut(&n) {
                        if selected.as_ref() == Some(&i.url) && how == i.how {
                            i.density = density;
                            measure(vm, n, false);
                            continue;
                        }
                    }
                }
            }
            update(vm, n)?;
        } else if first.is_none() && dom.is_html(n, &source) {
            let here = dom.parent(n) == Some(picture);
            first = if here { Some(n) } else { next };
        }
    }
    let first = first.filter(|&n| page(vm).dom.parent(n) == Some(picture));
    source_changed(vm, picture, first)
}
/// Elements have left the document. An image that comes back later may be drawn
/// as wide as anything.
pub fn disconnected(vm: &mut Vm) {
    let Some(s) = page(vm).part_ref::<Images>() else {
        return;
    };
    if s.by_width.is_empty() {
        return;
    }
    let all: Vec<NodeId> = s.by_width.iter().copied().collect();
    for n in all {
        if !page(vm).dom.node(n).connected {
            if let Some(i) = images(vm).all.get_mut(&n) {
                i.drawn = None;
            }
        }
    }
}
/// There is more or less room for the page, or for a frame in it: images that
/// have several files to choose from may take another one.
pub fn room_changed(vm: &mut Vm) -> Res<()> {
    let Some(s) = page(vm).part_ref::<Images>() else {
        return Ok(());
    };
    let mut all: Vec<NodeId> = s.all.keys().copied().collect();
    all.retain(|&n| chooses(&page(vm).dom, n));
    page(vm).dom.sort(&mut all, |&n| n);
    for n in all {
        crate::windows::in_realm_of(vm, n, |vm| choose_again(vm, n))?;
    }
    Ok(())
}
/// Takes another file if another one fits better by now. What is shown stays
/// until that has come, and also when it never does.
fn choose_again(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if is_button(&p.dom, n) || !crate::legacy::is_seen(p, p.dom.node(n).doc) {
        return Ok(());
    }
    let Some(phase) = image_of(p, n).map(|i| i.phase) else {
        return Ok(());
    };
    match phase {
        Phase::Done | Phase::Broken => {}
        Phase::Waiting => {
            let picked = chosen(vm, n);
            images(vm).all.entry(n).or_default().picked = picked;
            return Ok(());
        }
        // The next look is still to come, or something is on its way already.
        Phase::Empty | Phase::Looking | Phase::Loading => return Ok(()),
    }
    measure(vm, n, false);
    let Some((url, density)) = chosen(vm, n).filter(|c| !c.0.is_empty()) else {
        return Ok(());
    };
    let Some(address) = full(vm, n, &url) else {
        return Ok(());
    };
    let address = name_for(page(vm), address);
    let i = images(vm).all.entry(n).or_default();
    if i.url == address {
        if i.density != density {
            i.density = density;
            crate::boxes::resized(page(vm), n);
        }
        return Ok(());
    }
    let shown = i.shown().map(|(url, d, size)| (url.to_string(), d, size));
    let back = Image {
        phase,
        url: i.url.clone(),
        how: i.how,
        density: i.density,
        size: i.size,
        ..Image::default()
    };
    i.back = Some(Box::new(back));
    i.before = shown;
    i.is_filing = false;
    i.is_free = true;
    i.turn += 1;
    release(vm, n);
    load(vm, n, Some((url, density)))
}
/// A picture will not come. False if the element has something to go back to,
/// or had none before, of which nobody is told.
fn is_told_of_loss(vm: &mut Vm, n: NodeId) -> bool {
    let Some(i) = images(vm).all.get_mut(&n) else {
        return true;
    };
    let Some(back) = i.back.take() else {
        return true;
    };
    i.before = None;
    if back.phase == Phase::Done {
        (i.phase, i.url, i.how) = (back.phase, back.url, back.how);
        (i.density, i.size) = (back.density, back.size);
    } else {
        i.phase = Phase::Broken;
    }
    crate::boxes::resized(page(vm), n);
    settle_decoding(vm, n);
    false
}
/// Images that come from a document nobody sees start to load.
pub fn adopted(vm: &mut Vm, top: NodeId, old: NodeId) -> Res<()> {
    let p = page(vm);
    if crate::legacy::is_seen(p, old) || !crate::legacy::is_seen(p, p.dom.node(top).doc) {
        return Ok(());
    }
    let mut all = Vec::new();
    let mut at = Some(top);
    while let Some(n) = at {
        if is_image(&p.dom, n) {
            all.push(n);
        }
        at = p.dom.following(n, top);
    }
    for n in all {
        cloned(vm, n)?;
    }
    Ok(())
}
/// One that was made without anybody looking is looked at now.
pub fn connected(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    let known = p.part_ref::<Images>();
    if !is_image(&p.dom, n) || known.is_some_and(|i| i.all.contains_key(&n)) {
        return Ok(());
    }
    cloned(vm, n)
}
pub fn cloned(vm: &mut Vm, n: NodeId) -> Res<()> {
    let dom = &page(vm).dom;
    if is_image(dom, n) && is_named(dom, n) {
        return update(vm, n);
    }
    Ok(())
}

fn full(vm: &mut Vm, n: NodeId, url: &str) -> Option<String> {
    crate::html::address(vm, n, &Text::from(url))
}
/// What the name of a picture begins with that a service worker is asked for.
/// No address has this in it.
const OURS: char = '\0';
/// The name that a picture is kept by. All frames share what is kept, so one
/// that a worker is asked for has the worker in its name: it can answer with
/// what it likes, which is neither for the frames of others to show, nor does
/// it say anything of what they have got from the same address.
#[cfg(feature = "offline")]
fn name_for(p: &Page, url: String) -> String {
    use crate::offline::registry;
    let by = registry::server_of(p, p.realm).filter(|&v| registry::answers(p, v));
    match by.filter(|_| url.starts_with("http")) {
        Some(v) => format!("{OURS}{v}{OURS}{url}"),
        None => url,
    }
}
#[cfg(not(feature = "offline"))]
fn name_for(_: &Page, url: String) -> String {
    url
}
/// The address in the name of a picture.
pub fn real(name: &str) -> &str {
    let named = name.strip_prefix(OURS).and_then(|n| n.split_once(OURS));
    named.map_or(name, |n| n.1)
}
/// The worker in it.
#[cfg(feature = "offline")]
pub fn asked_by(name: &str) -> Option<u32> {
    name.strip_prefix(OURS)?.split_once(OURS)?.0.parse().ok()
}
/// Whether an answer may be looked into by the site whose worker was asked. The
/// server's word counts where the worker has left it to that.
#[cfg(feature = "offline")]
pub fn is_open(vm: &mut Vm, name: &str, how: How, h: &Head) -> bool {
    let p = page(vm);
    let own = asked_by(name).and_then(|v| crate::offline::registry::site_of(p, v));
    let Some(own) = own else { return false };
    let allowed = h.header("access-control-allow-origin").map(str::trim);
    match h.made() {
        Some(made) => made == crate::net::Made::Open,
        None => {
            let same = |a: &str| crate::url::origin(a) == own;
            same(real(name)) && same(&h.url)
                || how != How::Plain && allowed.is_some_and(|a| a == "*" || a == own)
        }
    }
}
/// "Update the image data": looks again at what to show, at once when the
/// picture is known already and otherwise when the script is done.
fn update(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    if !crate::legacy::is_seen(p, p.dom.node(n).doc) {
        return Ok(());
    }
    measure(vm, n, false);
    let how = How::of(&page(vm).dom, n);
    let next = chosen(vm, n).filter(|c| !c.0.is_empty());
    let has_next = next.is_some();
    let next = next.and_then(|(url, density)| Some((full(vm, n, &url)?, density)));
    let mut joining = false;
    if let Some((url, density)) = next {
        let url = name_for(page(vm), url);
        let known = images(vm).seen.get(&(url.clone(), how)).copied();
        if let Some(size) = known {
            // Inserting an already-loaded image into a picture need
            // not change its current request. Leave that request's
            // pending decodes for the queued task in that case.
            let same = images(vm)
                .all
                .get(&n)
                .is_some_and(|i| i.phase == Phase::Done && i.url == url && i.how == how);
            if !same {
                drop_decoding(vm, n);
            }
            let file = real(&url).to_string();
            crate::windows::in_realm_of(vm, n, |vm| crate::performance::had(vm, &file));
            let i = images(vm).all.entry(n).or_default();
            i.turn += 1;
            i.is_filing = false;
            (i.phase, i.url, i.size, i.density) = (Phase::Done, url, size, density);
            i.how = how;
            i.before = None;
            i.back = None;
            i.is_free = false;
            release(vm, n);
            tell_later(vm, n, true);
            return Ok(());
        }
        let is_it = |c: &Coming| c.url == url && c.how == how;
        joining = images(vm).coming.values().any(is_it);
    }
    drop_decoding(vm, n);
    let i = images(vm).all.entry(n).or_default();
    i.turn += 1;
    i.is_filing = false;
    let turn = i.turn;
    // Without an address there is nothing to wait for.
    let before = i.shown().filter(|_| has_next);
    i.before = before.map(|(url, d, size)| (url.to_string(), d, size));
    i.back = None;
    i.is_free = false;
    i.phase = Phase::Looking;
    if !has_next {
        // Nobody sees what was there from now on.
        i.url.clear();
    }
    hold(vm, n);
    // Register with an in-flight request immediately, before attachment
    // can change the selected source. Use the usual lazy and policy checks.
    if joining {
        return begin(vm, n);
    }
    let node = wrap(vm, n);
    let job = vm.new_array(vec![node, Value::from_u32(turn)]);
    crate::task::microtask(vm, look_again, job.into());
    Ok(())
}
/// Finds out whose attributes tell the size of an image. `changed` is for when
/// those of a source are others now.
fn measure(vm: &mut Vm, n: NodeId, changed: bool) {
    let dom = &page(vm).dom;
    let by = match is_button(dom, n) || !chooses(dom, n) {
        true => n,
        false => {
            let doc = dom.node(n).doc;
            let room = screen_of(vm, doc);
            measured_by(&page(vm).dom, n, &room)
        }
    };
    let all = &mut images(vm).measured;
    let old = match by == n {
        true => all.remove(&n),
        false => all.insert(n, by),
    };
    if old != (by != n).then_some(by) || (changed && by != n) {
        let dom = &mut page(vm).dom;
        dom.attributes_from_elsewhere(n, local_name!("width"));
    }
}
/// The element whose attributes tell the size of an image.
pub fn measured(p: &Page, n: NodeId) -> NodeId {
    let known = p.part_ref::<Images>();
    known.and_then(|i| i.measured.get(&n).copied()).unwrap_or(n)
}
fn look_again(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = conv::node(vm, v[0])?;
    let turn = vm.to_uint32(v[1])?;
    if images(vm).all.get(&n).is_none_or(|i| i.turn != turn) {
        return Ok(());
    }
    begin(vm, n)
}
/// Does without its microtask what [`look_again`] does, as none of them has a
/// turn once the scripts of the page are off.
pub fn without_scripts(vm: &mut Vm) {
    let all = images(vm).all.iter();
    let found = all.filter(|(_, i)| i.phase == Phase::Looking);
    let mut found: Vec<NodeId> = found.map(|(n, _)| *n).collect();
    found.sort_unstable();
    for n in found {
        let _ = crate::windows::in_realm_of(vm, n, |vm| begin(vm, n));
    }
}
fn begin(vm: &mut Vm, n: NodeId) -> Res<()> {
    let p = page(vm);
    // Before there are boxes nobody can tell what is near. When this one has
    // been in sight there is no use in waiting for the next frame. One that is
    // not in the document is never near.
    let is_far = is_lazy(&p.dom, n) && !is_near(p, n, 0.0);
    if is_far && crate::layout::is_there(p) {
        let picked = chosen(vm, n);
        let s = images(vm);
        let i = s.all.entry(n).or_default();
        i.phase = Phase::Waiting;
        i.is_free = true;
        i.picked = picked;
        if !s.waiting.contains(&n) {
            s.waiting.push(n);
        }
        release(vm, n);
        page(vm).tasks.draw();
        return Ok(());
    }
    load(vm, n, None)
}
/// Whether the `media` attribute of something in the document of `n` fits the
/// window that is shown in.
pub fn media_fits(vm: &mut Vm, n: NodeId, media: &str) -> bool {
    let doc = page(vm).dom.node(n).doc;
    let room = screen_of(vm, doc);
    crate::srcset::media_fits(media, &room)
}
pub fn is_lazy(dom: &Dom, n: NodeId) -> bool {
    let t = dom.attr(n, &local_name!("loading"));
    t.is_some_and(|t| t.eq_ignore_case("lazy"))
}
/// Whether there are images or players that wait until they are near what is in
/// sight.
pub fn is_waiting(p: &Page) -> bool {
    p.part_ref::<Images>()
        .is_some_and(|i| !i.waiting.is_empty() || !i.by_width.is_empty())
        || crate::media::is_waiting(p)
}
/// Fetches those that have come near, in a frame that has the boxes up to
/// date. How wide one is drawn is known by now, which says which of its files
/// will do.
pub fn look_near(vm: &mut Vm) -> Res<()> {
    crate::media::look_near(vm)?;
    let all = std::mem::take(&mut images(vm).waiting);
    let mut left = Vec::new();
    for n in all {
        let p = page(vm);
        let video = p.dom.is_html(n, &local_name!("video"));
        if video {
            if !p.dom.node(n).connected || !p.dom.has_attr(n, &LocalName::from("poster")) {
                continue;
            }
        } else if image_of(p, n).is_none_or(|i| i.phase != Phase::Waiting) {
            continue;
        }
        let far = crate::intersection::ahead(p).max(2.0);
        if (!video || is_lazy(&p.dom, n)) && !is_near(p, n, far) {
            left.push(n);
        } else if video {
            crate::windows::in_realm_of(vm, n, |vm| {
                use crate::scene::pictures::{For, Gallery};
                if let Some(url) = poster_address(vm, n) {
                    For(vm, n).art(&url);
                }
            });
        } else {
            crate::windows::in_realm_of(vm, n, |vm| load(vm, n, None))?;
        }
    }
    images(vm).waiting.append(&mut left);
    look_at_widths(vm)
}
/// An image that goes by how wide it is drawn may want another file when that is
/// not what it was.
fn look_at_widths(vm: &mut Vm) -> Res<()> {
    if images(vm).by_width.is_empty() {
        return Ok(());
    }
    let mut all: Vec<NodeId> = images(vm).by_width.iter().copied().collect();
    all.sort_unstable();
    for n in all {
        let p = page(vm);
        if !asks_for_its_width(&p.dom, n) {
            images(vm).by_width.remove(&n);
            continue;
        }
        let now = crate::layout::element(p, n).map(|b| b.content.width);
        let was = image_of(p, n).and_then(|i| i.drawn);
        if now.is_some() && now != was {
            crate::windows::in_realm_of(vm, n, |vm| choose_again(vm, n))?;
        }
    }
    Ok(())
}
/// Somebody sees this part of the page now: pictures that are on it are fetched
/// before all that only scripts want. Each is moved up once.
pub fn hurry(vm: &mut Vm) {
    if !crate::first::is_told(page(vm)) {
        return;
    }
    crate::scene::pictures::hurry(vm);
    let s = images(vm);
    let later = s.coming.iter().filter(|(_, c)| !c.is_seen);
    let later: HashMap<&str, u64> = later.map(|(id, c)| (&*c.url, *id)).collect();
    if later.is_empty() {
        return;
    }
    let loading = s.all.iter().filter(|(_, i)| i.phase == Phase::Loading);
    let id = |(n, i): (&NodeId, &Image)| Some((*later.get(&*i.url)?, *n));
    let mut all: Vec<(u64, NodeId)> = loading.filter_map(id).collect();
    all.sort_unstable();
    for (id, n) in all {
        let p = page(vm);
        if !is_near(p, n, 0.0) {
            continue;
        }
        let wire = p.wire.clone();
        // Two may show the same file.
        let moves = |c: &mut Coming| !std::mem::replace(&mut c.is_seen, true);
        if images(vm).coming.get_mut(&id).is_some_and(moves) {
            wire.borrow_mut().hurry(id, Rank::Seen);
        }
    }
}
/// A scene has been made with what has come by now.
pub fn seen(vm: &mut Vm) {
    images(vm).has_filled = false;
}
/// Whether a picture has come since the last scene that goes where somebody
/// looks, and no other is on its way there.
pub fn has_filled_the_screen(vm: &mut Vm) -> bool {
    images(vm).has_filled && !awaits_in_sight(vm)
}
/// The same, though others may be on their way.
pub fn has_filled(vm: &mut Vm) -> bool {
    images(vm).has_filled
}
fn awaits_in_sight(vm: &mut Vm) -> bool {
    let s = images(vm);
    let coming: HashSet<&str> = s.coming.values().map(|c| &*c.url).collect();
    if coming.is_empty() {
        return false;
    }
    let is_coming = |i: &Image| i.phase == Phase::Loading && coming.contains(&*i.url);
    let all: Vec<NodeId> = s
        .all
        .iter()
        .filter(|(_, i)| is_coming(i))
        .map(|(n, _)| *n)
        .collect();
    let p = page(vm);
    all.into_iter().any(|n| is_near(p, n, 0.0))
}
/// Within so many screens of what is in sight, with which the next page is
/// there when it is turned to. One that has no box is nowhere.
pub fn is_near(p: &Page, n: NodeId, far: f64) -> bool {
    let Some(b) = crate::layout::element(p, n) else {
        return false;
    };
    // What is in a frame is measured from the corner of the frame.
    let view = crate::layout::viewport(p);
    let (across, down) = (far.min(2.0) * view.width, far * view.height);
    let r = b.border;
    r.y < view.height + down
        && r.y + r.height >= -down
        && r.x < view.width + across
        && r.x + r.width >= -across
}
/// Decides on a file, unless one has been picked, and fetches it.
fn load(vm: &mut Vm, n: NodeId, picked: Option<(String, f64)>) -> Res<()> {
    let found = picked.or_else(|| chosen(vm, n));
    let found = found.filter(|c| !c.0.is_empty());
    let Some((url, density)) = found else {
        // An empty address is a mistake; no address at all is not, and neither
        // is a list of files with nothing in it.
        let dom = &page(vm).dom;
        let set = dom.attr(n, &local_name!("srcset"));
        let is_empty_set = set.is_some_and(|t| t.to_str().trim().is_empty());
        let wrong = is_named(dom, n) && (!is_empty_set || dom.has_attr(n, &local_name!("src")));
        let i = images(vm).all.entry(n).or_default();
        i.url.clear();
        i.phase = if wrong { Phase::Broken } else { Phase::Empty };
        crate::boxes::resized(page(vm), n);
        release(vm, n);
        if wrong {
            tell_later(vm, n, false);
        } else {
            settle_decoding(vm, n);
        }
        return Ok(());
    };
    let full =
        full(vm, n, &url).filter(|f| crate::csp::may_show(vm, n, crate::csp::What::Picture, f));
    let Some(full) = full else {
        let i = images(vm).all.entry(n).or_default();
        i.url = url;
        i.phase = Phase::Broken;
        crate::boxes::resized(page(vm), n);
        release(vm, n);
        if is_told_of_loss(vm, n) {
            tell_later(vm, n, false);
        }
        return Ok(());
    };
    let lazy = is_lazy(&page(vm).dom, n);
    let how = How::of(&page(vm).dom, n);
    let full = name_for(page(vm), full);
    let known = images(vm).seen.get(&(full.clone(), how)).copied();
    let i = images(vm).all.entry(n).or_default();
    (i.url, i.how) = (full.clone(), how);
    i.density = density;
    i.phase = Phase::Loading;
    i.picked = None;
    if let Some(size) = known.filter(|_| i.back.is_some()) {
        // Nothing has to come for this one to take the place of the other.
        (i.phase, i.size) = (Phase::Done, size);
        (i.before, i.back) = (None, None);
        crate::boxes::resized(page(vm), n);
        tell_later(vm, n, true);
        return Ok(());
    }
    if lazy {
        release(vm, n);
    }
    if full.starts_with("data:") {
        // There is nothing to fetch.
        let file = Url::parse(&full, None).and_then(|u| crate::fetch::data::read(&u));
        let size = file.and_then(|f| Size::seen(look(&f.1)));
        arrived_at(vm, &full, how, size, false);
        return Ok(());
    }
    let mut coming = images(vm).coming.values();
    if coming.any(|c| c.url == full && c.how == how) {
        return Ok(());
    }
    let mut request = Request::picture(real(&full));
    let p = page(vm);
    if p.dom.is_html(n, &local_name!("input")) {
        request.initiator = "input";
    } else if is_drawn(&p.dom, n) {
        request.initiator = "image";
    }
    let is_seen = crate::first::is_told(p) && is_near(p, n, 0.0);
    if is_seen {
        request.rank = Rank::Seen;
    }
    request.policy = crate::fetch::policy::of_element(p, n);
    if let Some(how) = p.dom.attr(n, &local_name!("crossorigin")) {
        request.across(&how.to_str());
    }
    request.strayed = Some(Default::default());
    let is_in_picture = |n| p.dom.is_html(n, &local_name!("picture"));
    let parent = p.dom.node(n).parent;
    request.is_choice =
        p.dom.has_attr(n, &local_name!("srcset")) || parent.is_some_and(is_in_picture);
    let request = p.sign(request);
    let id = page(vm).wire.borrow_mut().start(request);
    // An image of another window may want the same file.
    page(vm).wire.borrow_mut().of_page(id);
    let coming = Coming {
        url: full,
        how,
        body: Vec::new(),
        is_seen,
    };
    images(vm).coming.insert(id, coming);
    Ok(())
}
/// Lets the page's `load` event come without this image.
fn release(vm: &mut Vm, n: NodeId) {
    let i = images(vm).all.get_mut(&n);
    if let Some(r) = i.and_then(|i| i.holds.take()) {
        if vm.has_realm(r) {
            vm.in_realm(r, |vm| crate::reader::hold_for_picture(vm, false));
        }
    }
}
fn hold(vm: &mut Vm, n: NodeId) {
    let r = vm.realm();
    if let Some(i) = images(vm).all.get_mut(&n) {
        if i.holds.is_none() && !i.is_free {
            i.holds = Some(r);
            crate::reader::hold_for_picture(vm, true);
        }
    }
}
/// A frame shows another document now, and nobody hears of the images in the
/// one before.
pub fn forget(vm: &mut Vm, doc: NodeId) {
    let all: Vec<NodeId> = images(vm).all.keys().copied().collect();
    for n in all {
        if page(vm).dom.node(n).doc == doc {
            crate::windows::in_realm_of(vm, n, |vm| drop_decoding(vm, n));
            release(vm, n);
            images(vm).all.remove(&n);
        }
    }
}

/// Whether the elements that show a picture may have it from where a server has
/// sent the page on to.
fn may_go_on(vm: &mut Vm, asked: &str, url: &str) -> bool {
    let shows = |i: &(&NodeId, &Image)| i.1.url == asked;
    let mut all: Vec<NodeId> = images(vm).all.iter().filter(shows).map(|i| *i.0).collect();
    all.sort_unstable();
    let what = crate::csp::What::Picture;
    // Every one of them is told.
    let refused = |n: &NodeId| !crate::csp::may_go_on(vm, Some(*n), what, (url, real(asked)));
    all.into_iter().filter(refused).count() == 0
}

/// Something came from the network. False when it was not for an image.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> bool {
    let i = images(vm);
    let Some(&Coming { ref url, how, .. }) = i.coming.get(&id) else {
        return false;
    };
    if let Arrival::Head(h) = what {
        let asked = url.clone();
        if crate::csp::went_on(real(&asked), &h.url) && !may_go_on(vm, &asked, &h.url) {
            images(vm).coming.remove(&id);
            page(vm).wire.borrow_mut().cancel(id);
            arrived_at(vm, &asked, how, None, false);
            return true;
        }
    }
    if let Arrival::Head(h) = what {
        // One that another site has had a hand in is not the page's own any
        // more, wherever it has come from in the end.
        let has_strayed = page(vm).wire.borrow().has_strayed(id);
        let i = images(vm);
        let Some(Coming { url, .. }) = i.coming.get(&id) else {
            return false;
        };
        if i.heads.len() > 1000 {
            i.heads.clear();
        }
        let allowed = h.header("access-control-allow-origin");
        let last = if has_strayed { "" } else { &*h.url };
        let from = (last.to_string(), allowed.map(|a| a.trim().to_string()));
        i.heads.insert((url.clone(), how), from);
        #[cfg(feature = "offline")]
        if url.starts_with(OURS) {
            let name = url.clone();
            let open = is_open(vm, &name, how, h);
            crate::scene::pictures::judged(vm, &name, open);
        }
    }
    let i = images(vm);
    let Some(Coming { body, .. }) = i.coming.get_mut(&id) else {
        return false;
    };
    let size = match what {
        Arrival::Head(_) | Arrival::Sent(_) => return true,
        Arrival::Picture(w, h) => Some(Size::of(*w, *h)),
        Arrival::Data(d) => {
            body.extend_from_slice(d);
            match look(body) {
                Look::More => return true,
                seen => Size::seen(seen),
            }
        }
        Arrival::Done | Arrival::Failed(_) => None,
    };
    let Some(Coming {
        url, body, is_seen, ..
    }) = images(vm).coming.remove(&id)
    else {
        return true;
    };
    let mut wait_for_error = false;
    if !matches!(what, Arrival::Done | Arrival::Failed(_)) {
        // The rest of it is for whoever draws it.
        if !crate::scene::pictures::is_on(vm) {
            crate::performance::is_there(vm, id);
            page(vm).wire.borrow_mut().cancel(id);
        } else if let Arrival::Picture(w, h) = what {
            crate::performance::is_there(vm, id);
            crate::scene::pictures::is_outside(vm, &url, [*w, *h]);
        } else {
            if !cfg!(feature = "large") {
                // Its elements are told before the rest of it is there.
                crate::performance::is_there(vm, id);
            }
            let filing = crate::scene::pictures::take_over(vm, id, &url, body);
            // The first bytes can rule out a picture before the download
            // ends. Where timing covers the whole file, wait for its entry
            // before dispatching the error, just as for a successful load.
            wait_for_error = cfg!(feature = "large") && size.is_none() && filing;
        }
    }
    arrived_at(vm, &url, how, size, wait_for_error);
    // It may have been far down when it was sent for, and be in front of the
    // reader by now.
    let is_seen = is_seen || is_in_sight(vm, &url);
    images(vm).has_filled |= is_seen;
    true
}
fn is_in_sight(vm: &mut Vm, url: &str) -> bool {
    let shows = |i: &(&NodeId, &Image)| i.1.url == url;
    let all: Vec<NodeId> = images(vm).all.iter().filter(shows).map(|i| *i.0).collect();
    let p = page(vm);
    all.into_iter().any(|n| is_near(p, n, 0.0))
}
fn arrived_at(vm: &mut Vm, url: &str, how: How, size: Option<Size>, wait_for_error: bool) {
    let s = images(vm);
    if let Some(size) = size {
        if s.seen.len() > 1000 {
            s.seen.clear();
        }
        s.seen.insert((url.to_string(), how), size);
    }
    let mut all: Vec<NodeId> = s
        .all
        .iter()
        .filter(|(_, i)| i.phase == Phase::Loading && i.url == url && i.how == how)
        .map(|x| *x.0)
        .collect();
    let dom = &page(vm).dom;
    dom.sort(&mut all, |&n| n);
    for n in all {
        if size.is_none() && !crate::windows::in_realm_of(vm, n, |vm| is_told_of_loss(vm, n)) {
            continue;
        }
        if let Some(i) = images(vm).all.get_mut(&n) {
            i.phase = if size.is_some() {
                Phase::Done
            } else {
                Phase::Broken
            };
            i.size = size.unwrap_or_default();
            i.is_filing = wait_for_error;
            (i.before, i.back) = (None, None);
        }
        crate::windows::in_realm_of(vm, n, |vm| {
            crate::boxes::resized(page(vm), n);
            if wait_for_error {
                hold(vm, n);
            } else {
                tell_later(vm, n, size.is_some());
            }
        });
    }
}
fn tell_later(vm: &mut Vm, n: NodeId, good: bool) {
    // `load` of the page comes after that of its images.
    images(vm).all.entry(n).or_default();
    hold(vm, n);
    if good && awaits_file(vm, n) {
        return;
    }
    tell(vm, n, good);
}
fn tell(vm: &mut Vm, n: NodeId, good: bool) {
    let turn = i_turn(vm, n);
    let node = wrap(vm, n);
    let job = vm.new_array(vec![node, Value::from_u32(turn), Value::bool(good)]);
    crate::task::queue(vm, told, job.into());
}
/// Whether nobody hears of a picture before all of its file is there. A script
/// that has made one without a place in the document is about to draw it, and
/// it would draw nothing, and so it is with one in the document that nobody
/// sees. Any other is seen as soon as it can be, and a page of a reader does
/// not wait for the rest of all of them.
fn awaits_file(vm: &mut Vm, n: NodeId) -> bool {
    let dom = &page(vm).dom;
    // Whoever asks another site for leave to look into it is going to look.
    let is_apart = !dom.node(n).connected || dom.has_attr(n, &local_name!("crossorigin"));
    let Some(url) = images(vm).all.get(&n).map(|i| i.url.clone()) else {
        return false;
    };
    let is_seen = |vm: &mut Vm| {
        crate::css::is_shown(vm, n) && crate::css::value(vm, n, "visibility") == "visible"
    };
    let waits = crate::scene::pictures::is_coming(vm, &url, is_apart)
        && (is_apart || cfg!(feature = "large") || !is_seen(vm));
    if let Some(i) = images(vm).all.get_mut(&n) {
        i.is_filing = waits;
    }
    waits
}
/// The file of a picture is there, or it is known that it will not be.
pub fn has_file(vm: &mut Vm, address: &str, good: bool) {
    let mut all = Vec::new();
    for (n, i) in &mut images(vm).all {
        if i.is_filing && i.url == address {
            i.is_filing = false;
            all.push(*n);
        }
    }
    page(vm).dom.sort(&mut all, |&n| n);
    for n in all {
        let good = good
            && images(vm)
                .all
                .get(&n)
                .is_some_and(|i| i.phase != Phase::Broken);
        crate::windows::in_realm_of(vm, n, |vm| tell(vm, n, good));
    }
}
fn i_turn(vm: &mut Vm, n: NodeId) -> u32 {
    images(vm).all.get(&n).map_or(0, |i| i.turn)
}
fn told(vm: &mut Vm, job: Value) -> Res<()> {
    let v = vm.collect(job)?;
    let n = conv::node(vm, v[0])?;
    let turn = vm.to_uint32(v[1])?;
    if i_turn(vm, n) != turn {
        return Ok(());
    }
    settle_decoding(vm, n);
    let kind = if v[2] == Value::TRUE { "load" } else { "error" };
    let r = fire(vm, Target::Node(n), kind, QUIET);
    if i_turn(vm, n) == turn {
        release(vm, n);
    }
    r.map(|_| ())
}

fn decode(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::promised(vm, |vm| {
        let n = this_is(vm, c, &IMAGE)?;
        let p = vm.new_promise();
        vm.root(p.into());
        let live = {
            let p = page(vm);
            p.is_shown(p.dom.node(n).doc)
        };
        if !live {
            refuse(vm, p);
            return Ok(p.into());
        }
        images(vm).all.entry(n).or_default().decoding.push(p);
        if images(vm)
            .all
            .get(&n)
            .is_some_and(|i| i.phase != Phase::Done)
        {
            settle_decoding(vm, n);
            return Ok(p.into());
        }
        // The picture may still go away while it is made ready.
        let node = crate::page::wrap(vm, n);
        let run = |vm: &mut Vm, v: Value| {
            let n = conv::node(vm, v)?;
            settle_decoding(vm, n);
            Ok(())
        };
        crate::task::queue(vm, run, node);
        Ok(p.into())
    })
}
fn refuse(vm: &mut Vm, p: Obj) {
    let e = dom_error(vm, "EncodingError", "There is no picture to decode.");
    vm.reject_promise(p, e.value());
}
/// Answers those who wait for the picture, if it is known what comes of it.
fn settle_decoding(vm: &mut Vm, n: NodeId) {
    // A pending decode can be moved into an inactive document even when
    // all of the image bytes were already cached at decode() time.
    let p = page(vm);
    if !p.is_shown(p.dom.node(n).doc) {
        drop_decoding(vm, n);
        return;
    }
    let i = images(vm).all.entry(n).or_default();
    let good = match i.phase {
        _ if i.is_filing => return,
        Phase::Looking | Phase::Waiting | Phase::Loading => return,
        Phase::Done => true,
        Phase::Broken | Phase::Empty => false,
    };
    for p in std::mem::take(&mut i.decoding) {
        if good {
            vm.resolve_promise(p, Value::UNDEFINED);
        } else {
            refuse(vm, p);
        }
    }
}
/// The picture is about to be another, so nobody will see the old one.
fn drop_decoding(vm: &mut Vm, n: NodeId) {
    let old = images(vm)
        .all
        .get_mut(&n)
        .map(|i| std::mem::take(&mut i.decoding))
        .unwrap_or_default();
    // A request that was superseded while decoding rejects in a task,
    // after the current microtask checkpoint. Queue each promise itself,
    // since a new decode may already be waiting on the replacement by then.
    for p in old {
        crate::task::queue_for(
            vm,
            p,
            |vm, promise| {
                refuse(vm, promise.as_object().expect("the old decode promise"));
                Ok(())
            },
            p.into(),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::live::{LivePage, Options};
    use crate::net::{Arrival, Net, Rank, Request};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::time::Duration;

    /// What has been asked for, and answers that somebody else puts in.
    #[derive(Default)]
    struct Desk {
        asked: Vec<(u64, String, Rank)>,
        came: VecDeque<(u64, Arrival)>,
    }
    struct Slow(Rc<RefCell<Desk>>);
    impl Net for Slow {
        fn start(&mut self, id: u64, r: Request) {
            self.0.borrow_mut().asked.push((id, r.url, r.rank));
        }
        fn cancel(&mut self, _: u64) {}
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            self.0.borrow_mut().came.pop_front()
        }
        fn busy(&self) -> bool {
            !self.0.borrow().came.is_empty()
        }
    }
    /// A page that draws one frame and no other, and its desk.
    fn slow(html: &str) -> (LivePage, Rc<RefCell<Desk>>) {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            frame: Duration::from_secs(600),
            early: true,
            ..Options::default()
        };
        let desk = Rc::new(RefCell::new(Desk::default()));
        let mut p = LivePage::new("https://a.test/", options, Box::new(Slow(desk.clone())));
        p.read(html);
        p.end();
        (p, desk)
    }

    #[test]
    fn replacing_a_pending_decode_waits_for_a_task_and_keeps_the_new_one() {
        let (mut p, desk) = slow(
            "<script>
             let order = [], img = new Image();
             img.src = '/slow';
             img.decode().catch(e => order.push(e.name));
             Promise.resolve().then(() => {
               img.src = '/next';
               img.decode().then(() => order.push('next'), () => order.push('wrong'));
               queueMicrotask(() => order.push('checkpoint'));
             });
             </script>",
        );
        p.run(Duration::from_millis(100));
        assert_eq!(
            p.eval("order.join()").as_deref(),
            Ok("checkpoint,EncodingError")
        );
        let next = desk
            .borrow()
            .asked
            .iter()
            .find(|a| a.1.ends_with("/next"))
            .unwrap()
            .0;
        desk.borrow_mut()
            .came
            .push_back((next, Arrival::Picture(5, 5)));
        p.run(Duration::from_millis(100));
        assert_eq!(
            p.eval("order.join()").as_deref(),
            Ok("checkpoint,EncodingError,next")
        );
    }

    #[test]
    fn attaching_an_image_joined_to_a_pending_request_keeps_its_decode() {
        let (mut p, desk) = slow("<img src=/shared><picture id=box></picture>");
        p.eval(
            "let result = 'pending', img = new Image();
            img.src = '/shared';
            img.decode().then(() => result = 'done', () => result = 'wrong');
            box.append(img);",
        )
        .unwrap();
        p.run(Duration::from_millis(100));
        assert_eq!(p.eval("result").as_deref(), Ok("pending"));
        assert_eq!(desk.borrow().asked.len(), 1);
        let first = desk.borrow().asked[0].0;
        desk.borrow_mut()
            .came
            .push_back((first, Arrival::Picture(5, 5)));
        p.run(Duration::from_millis(100));
        assert_eq!(p.eval("result").as_deref(), Ok("done"));
    }

    #[test]
    fn attaching_a_cached_picture_preserves_its_pending_decode_task() {
        let (mut p, desk) = slow("<img src=/cached><picture id=box></picture>");
        let first = desk.borrow().asked[0].0;
        desk.borrow_mut()
            .came
            .push_back((first, Arrival::Picture(5, 5)));
        p.run(Duration::from_millis(100));
        p.eval(
            "let order = [], img = new Image();
            img.src = '/cached';
            img.decode().then(() => order.push('done'), () => order.push('wrong'));
            box.append(img);
            queueMicrotask(() => order.push('checkpoint'));",
        )
        .unwrap();
        p.run(Duration::from_millis(100));
        assert_eq!(p.eval("order.join()").as_deref(), Ok("checkpoint,done"));
    }

    #[test]
    fn a_kind_that_takes_long_is_sent_for_only_where_there_is_no_other() {
        let kind = "<source type='image/avif' srcset='s.avif'>";
        let dot = "data:image/gif;base64,R0lGODlhAQABAAAAACw=";
        for (inside, want) in [
            (format!("{kind}<img src=a.jpg>"), &["a.jpg"][..]),
            (
                format!("{kind}<source type=image/webp srcset=a.webp><img src=a.jpg>"),
                &["a.webp"],
            ),
            (format!("{kind}<img>"), &["s.avif"]),
            (format!("{kind}<img src='{dot}'>"), &["s.avif"]),
            (
                "<source srcset='s.avif?w=9'><img src=a.jpg>".into(),
                &["a.jpg"],
            ),
            (
                "<img srcset='b.avif 2x, a.jpg 1x' src=c.jpg>".into(),
                &["a.jpg"],
            ),
            ("<img srcset='b.AVIF 600w' src=c.jpg>".into(), &["c.jpg"]),
            ("<img src=s.avif>".into(), &["s.avif"]),
            ("<source type=image/jxl srcset=s.jxl><img>".into(), &[]),
        ] {
            let (_page, desk) = slow(&format!("<picture>{inside}</picture>"));
            let desk = desk.borrow();
            let asked: Vec<_> = desk
                .asked
                .iter()
                .filter_map(|a| a.1.rsplit('/').next())
                .collect();
            assert_eq!(asked, want, "{inside}");
        }
    }

    #[test]
    fn a_picture_stays_until_the_one_a_script_puts_in_its_place_is_there() {
        let html = "<!DOCTYPE html><img id=a style='display:block' loading=lazy src=/one>";
        let (mut p, desk) = slow(html);
        let come = |p: &mut LivePage, name: &str, w, h| {
            p.run(Duration::from_millis(100));
            let mut desk = desk.borrow_mut();
            let asked: Vec<_> = desk.asked.iter().map(|a| a.1.clone()).collect();
            let found = desk.asked.iter().find(|a| a.1.ends_with(name));
            let id = found
                .unwrap_or_else(|| panic!("{name} is not in {asked:?}"))
                .0;
            desk.came.push_back((id, Arrival::Picture(w, h)));
            drop(desk);
            p.run(Duration::from_millis(100));
        };
        let ask = "[a.currentSrc.split('/').pop(), a.naturalWidth, a.offsetHeight, a.complete]";
        come(&mut p, "/one", 40, 30);
        assert_eq!(p.eval(ask).unwrap(), "one,40,30,true");
        p.eval("a.src = '/two'").unwrap();
        p.run(Duration::from_millis(100));
        assert_eq!(p.eval(ask).unwrap(), "one,40,30,false");
        // It was asked for though no frame was drawn since.
        come(&mut p, "/two", 80, 60);
        assert_eq!(p.eval(ask).unwrap(), "two,80,60,true");
        p.eval("a.src = '/none'; a.removeAttribute('src')").unwrap();
        p.run(Duration::from_millis(100));
        assert_eq!(p.eval("a.naturalWidth + a.currentSrc").unwrap(), "0");
    }
    #[test]
    fn a_broken_picture_has_a_timing_entry_when_its_error_fires() {
        struct Refuse;
        impl crate::scene::pictures::Decoder for Refuse {
            fn decode(
                &mut self,
                _: &str,
                _: Option<&[u8]>,
                _: [u32; 2],
                _: bool,
            ) -> Option<kobo_paint::scene::Image> {
                None
            }
        }
        for status in [200, 404] {
            let (mut p, desk) = slow("<!doctype html><body>");
            p.set_decoder(Box::new(Refuse));
            p.eval("let results = [], image = new Image();
                image.onerror = () => {
                    let entries = performance.getEntriesByName(image.src);
                    results.push([entries.length, entries[0]?.responseStatus, entries[0]?.decodedBodySize]);
                };
                image.onload = () => results.push('load');
                document.body.append(image);
                image.src = '/broken.png';").unwrap();
            p.run(Duration::from_millis(100));
            let (id, url, _) = desk.borrow().asked[0].clone();
            let head = crate::net::Head {
                url,
                status,
                reason: String::new(),
                headers: vec![("Content-Type".into(), "image/png".into())],
            };
            desk.borrow_mut().came.extend([
                (id, Arrival::Head(head)),
                (id, Arrival::Data(vec![b'x'; 20])),
            ]);
            p.run(Duration::from_millis(100));
            if cfg!(feature = "large") {
                assert_eq!(p.eval("results.length").unwrap(), "0");
            }
            desk.borrow_mut()
                .came
                .extend([(id, Arrival::Data(vec![b'y'; 5])), (id, Arrival::Done)]);
            p.run(Duration::from_millis(100));
            let bytes = if cfg!(feature = "large") { 25 } else { 20 };
            assert_eq!(
                p.eval("results.join()").unwrap(),
                format!("1,{status},{bytes}")
            );
            assert_eq!(
                p.eval("performance.getEntriesByName(image.src).length")
                    .unwrap(),
                "1"
            );
        }
    }

    #[test]
    fn a_picture_that_nobody_sees_is_told_of_once_all_of_it_is_there_to_be_drawn() {
        struct Black;
        impl crate::scene::pictures::Decoder for Black {
            fn decode(
                &mut self,
                _: &str,
                _: Option<&[u8]>,
                size: [u32; 2],
                _: bool,
            ) -> Option<kobo_paint::scene::Image> {
                let rgba = [0, 0, 0, 255].repeat((size[0] * size[1]) as usize).into();
                Some(kobo_paint::scene::Image { size, rgba })
            }
        }
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..Options::default()
        };
        let desk = Rc::new(RefCell::new(Desk::default()));
        let mut p = LivePage::new("https://a.test/", options, Box::new(Slow(desk.clone())));
        p.set_decoder(Box::new(Black));
        p.read(
            "<!DOCTYPE html><script>var told = [];</script>
             <img src=/seen onload='told.push(\"seen\")'>
             <img src=/apart onload='told.push(\"apart\")' style='display:none'>",
        );
        p.end();
        p.run(Duration::from_millis(100));
        // The start of a file, which says how large the picture is.
        let mut head = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        head.extend([0, 0, 0, 4, 0, 0, 0, 4, 8, 6, 0, 0, 0]);
        head.resize(1000, 0);
        let asked: Vec<_> = desk.borrow().asked.iter().map(|a| a.0).collect();
        for id in &asked {
            let data = Arrival::Data(head.clone());
            desk.borrow_mut().came.push_back((*id, data));
        }
        p.run(Duration::from_millis(100));
        let soon = p.eval("told.join()").unwrap();
        // A computer waits for all of every picture, and a reader only for what
        // a script may want to draw.
        let early = if cfg!(feature = "large") { "" } else { "seen" };
        assert_eq!(soon, early);
        for id in asked {
            desk.borrow_mut().came.push_back((id, Arrival::Done));
        }
        p.run(Duration::from_millis(100));
        assert_eq!(p.eval("told.sort().join()").unwrap(), "apart,seen");
    }
    #[test]
    fn a_lazy_picture_of_the_first_screen_is_asked_for_as_soon_as_that_is_there() {
        let html = "<!DOCTYPE html><img loading=lazy src=/one><p>a<p>b<p>c<p>d<p>e<p>f
            <img loading=lazy src=/two style='position:absolute;top:9000px'>";
        let (mut p, desk) = slow(html);
        while !p.first_screen() {
            p.step(Duration::ZERO);
        }
        let desk = desk.borrow();
        let asked: Vec<_> = desk.asked.iter().map(|a| (&*a.1, a.2)).collect();
        assert_eq!(asked, [("https://a.test/one", Rank::Seen)]);
    }

    #[test]
    fn a_lazy_picture_is_fetched_where_a_page_is_read_on_after_its_scripts_are_off() {
        let html = "<!DOCTYPE html><p>words<img loading=lazy src=/one
             style='position:absolute;top:9000px;width:9px;height:9px'>
            <script>setTimeout(() => { for (;;); })</script>";
        // It goes there after that, or while a script keeps it from hearing so.
        for is_after in [true, false] {
            let (mut p, desk) = slow(html);
            p.page().options.slice = Some(Duration::from_millis(1));
            p.page().options.book = Some(Rc::default());
            while !p.is_aside() {
                p.step(Duration::ZERO);
            }
            assert!(p.scene().is_some());
            assert!(desk.borrow().asked.is_empty());
            if is_after {
                p.stop_for_memory();
            }
            p.scrolled_to(0.0, 8900.0);
            if !is_after {
                assert!(desk.borrow().asked.is_empty());
                p.stop_for_memory();
            }
            assert!(p.scene().is_some());
            let desk = desk.borrow();
            let asked: Vec<_> = desk.asked.iter().map(|a| &*a.1).collect();
            assert_eq!(asked, ["https://a.test/one"], "after: {is_after}");
        }
    }
    #[test]
    fn a_lazy_picture_is_fetched_once_it_is_near_and_then_by_the_width_it_is_drawn_at() {
        let options = Options {
            width: 500,
            height: 100,
            scale: 2.0,
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        let img = |id: &str| {
            format!(
                "<img id={id} loading=lazy sizes='auto, 100vw' width=900 height=10
                 style='width:200px;display:block' srcset='/s 300w, /m 500w, /l 1200w'>"
            )
        };
        p.read(&format!(
            "<!DOCTYPE html>{}<div style='height:2000px'></div>{}{}",
            img("a"),
            img("b"),
            img("c").replace("display:block", "display:none"),
        ));
        p.end();
        let mut said = |js: &str| {
            p.run(Duration::from_millis(200));
            p.eval(js).expect("the page answers")
        };
        let ask = "[a, b, c].map(i => i.currentSrc.split('/').pop() + i.complete)";
        assert_eq!(said(ask), "mtrue,false,false");
        assert_eq!(said("document.readyState"), "complete");
        // As when a person turns to a later screen.
        p.act(|vm| {
            crate::ui::scrolled_to(vm, 0.0, 1800.0);
            Ok(())
        });
        p.run(Duration::from_millis(200));
        let mut said = |js: &str| {
            p.run(Duration::from_millis(200));
            p.eval(js).expect("the page answers")
        };
        assert_eq!(said(ask), "mtrue,mtrue,false");
        said("c.loading = 'eager'");
        assert_eq!(said(ask), "mtrue,mtrue,ltrue");
    }
    /// Every address is that of a picture.
    #[derive(Default)]
    struct Always(Vec<u64>);
    impl Net for Always {
        fn start(&mut self, id: u64, _: Request) {
            self.0.push(id);
        }
        fn cancel(&mut self, id: u64) {
            self.0.retain(|&x| x != id);
        }
        fn poll(&mut self, _: Duration) -> Option<(u64, Arrival)> {
            self.0.pop().map(|id| (id, Arrival::Picture(40, 20)))
        }
        fn busy(&self) -> bool {
            !self.0.is_empty()
        }
    }
    /// A page that is laid out, with everything it asks for there at once.
    fn quick(html: &str) -> LivePage {
        let options = Options {
            width: 600,
            height: 400,
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(Always::default());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(html);
        p.end();
        p.run(Duration::from_millis(200));
        p
    }
    #[test]
    fn an_image_in_a_frame_chooses_by_the_room_there_and_again_when_that_changes() {
        let mut p = quick(
            "<!DOCTYPE html><iframe id=f style='width:100px' srcdoc=\"
             <img srcset='/s 100w, /l 500w' sizes=100vw>\"></iframe>",
        );
        let ask = "f.contentDocument.images[0].currentSrc.split('/').pop()";
        assert_eq!(p.eval(ask).unwrap(), "s");
        p.eval(
            "var loads = 0; f.contentDocument.images[0].onload = () => loads++;
                f.style.width = '500px'",
        )
        .unwrap();
        p.pass(Duration::from_millis(500));
        assert_eq!(p.eval(&format!("{ask} + loads")).unwrap(), "l1");
    }
    #[test]
    fn an_image_chooses_again_when_its_frame_is_first_laid_out_at_another_size() {
        // Nobody asks how large the frame is before that changes.
        let mut p = quick(
            "<!DOCTYPE html><iframe id=f style='width:100px'></iframe><script>
             var loads = [];
             f.onload = () => {
               const i = f.contentDocument.images[0];
               i.onload = () => loads.push(i.currentSrc.split('/').pop());
               f.style.width = '500px';
             };
             f.srcdoc = `<img srcset='/s 100w, /l 500w' sizes=100vw>`;</script>",
        );
        p.pass(Duration::from_millis(500));
        assert_eq!(p.eval("loads.join()").unwrap(), "l");
    }
    #[test]
    fn an_image_that_goes_by_its_width_keeps_that_while_it_is_hidden() {
        let img = "loading=lazy sizes=auto style='width:50px;height:9px'";
        let mut p = quick(&format!(
            "<!DOCTYPE html><img id=a {img} srcset='/s 50w, /l 500w'>
             <picture><source srcset='/t 50w, /m 500w'><img id=b {img}></picture>"
        ));
        let ask = "[a, b].map(i => i.currentSrc.split('/').pop()).join()";
        assert_eq!(p.eval(ask).unwrap(), "s,t");
        p.eval("a.style.display = 'none'; a.offsetWidth; a.srcset = '/s2 50w, /l2 500w'")
            .unwrap();
        p.run(Duration::from_millis(200));
        p.eval("a.loading = 'eager'; b.style.width = '400px'")
            .unwrap();
        p.run(Duration::from_millis(200));
        assert_eq!(p.eval(ask).unwrap(), "s2,m");
    }
    #[test]
    fn an_image_without_an_address_shows_nothing_at_once_and_an_empty_list_is_no_mistake() {
        let mut p = quick(
            "<!DOCTYPE html><script>var bad = [];</script>
             <img id=a src=/one><img id=b srcset='' onerror='bad.push(1)'>
             <img src='' onerror='bad.push(2)'>",
        );
        let ask = "a.removeAttribute('src'); [a.currentSrc, a.width, a.complete, bad].join()";
        assert_eq!(p.eval(ask).unwrap(), ",0,true,2");
    }
    #[test]
    fn the_size_of_an_image_is_that_at_which_it_is_drawn() {
        let mut p = quick(
            "<!DOCTYPE html><style>#b { width: auto; height: auto }</style>
             <img id=a src=/one width=9 style='width:200px;height:90px;border:2px solid;scale:.5'>
             <img id=b src=/one width=9><img id=c src=/one width=9 style='display:none'>",
        );
        let ask = "[a.width, a.height, b.width === b.naturalWidth, c.width].join()";
        assert_eq!(p.eval(ask).unwrap(), "200,90,true,9");
    }
    #[test]
    fn a_picture_that_was_never_named_is_as_wide_as_its_words_and_one_on_its_way_is_not() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><img id=a width=24 height=24 alt='a long name'>
             <img id=b width=24 height=24 alt='a long name' loading=lazy src=/b
                  style='position:absolute;top:9000px'>
             <img id=c width=24 height=24 alt='a long name' style='display:block'><i id=d></i>",
        );
        p.end();
        p.run(Duration::from_millis(200));
        let wide = "[a, b, c].map(i => i.offsetWidth > 24 ? 'words' : i.offsetWidth)";
        assert_eq!(p.eval(wide).unwrap(), "words,24,24");
        let shorter = "let w = a.offsetWidth; a.alt = 'name'; a.offsetWidth < w";
        assert_eq!(p.eval(shorter).unwrap(), "true");
        assert_eq!(p.eval("a.alt = ''; a.offsetWidth").unwrap(), "24");
    }
    #[test]
    fn a_button_without_its_picture_shows_words_to_press() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><style>input { font: inherit }</style>
             <input type=image id=a><input type=image id=b alt='a long name'>
             <img id=c><span id=d>Submit</span><span id=e>a long name</span>",
        );
        p.end();
        p.run(Duration::from_millis(200));
        let same = "[a.offsetWidth == d.offsetWidth, b.offsetWidth == e.offsetWidth,
            c.offsetWidth, getComputedStyle(b).borderTopWidth].join()";
        assert_eq!(p.eval(same).unwrap(), "true,true,0,0px");
    }
    #[test]
    fn the_source_that_a_picture_shows_says_how_large_it_is() {
        let options = Options {
            fonts: Some(Rc::new(kobo_flow::Average)),
            width: 600,
            ..Options::default()
        };
        let net = Box::new(crate::net::Offline::new());
        let mut p = LivePage::new("https://a.test/", options, net);
        p.read(
            "<!DOCTYPE html><picture><source id=s media='(min-width: 500px)' srcset=/w width=84 height=29>
             <img id=a style='display:block' src=/n width=25 height=25></picture>
             <picture><source media='(min-width: 900px)' srcset=/w width=84 height=29>
             <img id=b style='display:block' src=/n width=25 height=25></picture>",
        );
        p.end();
        p.run(Duration::from_millis(200));
        let size = "[a, b].map(i => i.offsetWidth + 'x' + i.offsetHeight)";
        assert_eq!(p.eval(size).unwrap(), "84x29,25x25");
        let wider = format!("s.width = 90; {size}");
        assert_eq!(p.eval(&wider).unwrap(), "90x29,25x25");
        let own = format!("s.removeAttribute('width'); s.removeAttribute('height'); {size}");
        assert_eq!(p.eval(&own).unwrap(), "25x25,25x25");
    }
}

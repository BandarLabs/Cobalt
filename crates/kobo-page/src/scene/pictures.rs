//! The files of pictures, from the network to pixels.
//!
//! Files are kept as they came and decoded only while they are on the screen,
//! no larger than they are drawn there. Whoever runs the page knows how to
//! decode them, see [`Decoder`].

// A build without helpers has nothing that would make those pictures.
#[cfg_attr(not(any(test, feature = "helpers")), allow(dead_code))]
pub mod clocks;
#[cfg_attr(not(any(test, feature = "helpers")), allow(dead_code))]
pub mod reels;

#[cfg(any(test, feature = "helpers"))]
use super::helpers::{Decode, Moves, Wake};
use super::helpers::{Did, Helpers};
use super::skin::{get, P};
use crate::css::cascade;
use crate::css::{decl, props};
use crate::net::{Arrival, Rank, Request};
use crate::page::{page, Page, Part};
use crate::picture_size::{look, told, Look};
use crate::url::Url;
use clocks::file_of;
use kobo_dom::NodeId;
use kobo_js::Vm;
use kobo_paint::scene::{Color, Image, Item, Loose, Scene, Source};
use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Makes pixels of a file.
pub trait Decoder {
    /// `file` is `None` for a picture whose size was told with
    /// [`Arrival::Picture`]: whoever told it has kept the file. The picture is
    /// drawn as large as `need` in pixels, so a larger one has to be made
    /// smaller while it is read: a photo may have fifty times the pixels that
    /// there is memory for. With `greys` nothing else can be shown, and it has
    /// a quarter of the bytes that way, see [`Image`].
    fn decode(
        &mut self,
        address: &str,
        file: Option<&[u8]>,
        need: [u32; 2],
        greys: bool,
    ) -> Option<Image>;
}
/// What pictures may take, for a program that has more than a reader has.
#[cfg(any(test, feature = "helpers"))]
pub struct Means {
    /// So many threads make pixels beside the one of the page.
    pub helpers: usize,
    /// Does what the [`Decoder`] does, on a thread of its own.
    pub decode: Decode,
    /// Gives such a thread the pictures of a file that has one after another.
    pub moves: Moves,
    /// Called on such a thread when a picture is done.
    pub wake: Wake,
    /// Bytes of files, of decoded pictures that are not on the screen, and of
    /// all decoded ones.
    pub files: usize,
    pub kept: usize,
    pub most: usize,
}

/// What an address stands for.
#[derive(Clone, Debug, PartialEq)]
pub enum Art {
    /// A picture made of pixels, by its natural size.
    Pixels([f32; 2]),
    Drawing {
        svg: Rc<str>,
        size: [Option<f32>; 2],
        ratio: Option<f32>,
    },
}
impl Art {
    /// Its natural size, and width by height.
    pub fn natural(&self) -> ([Option<f32>; 2], Option<f32>) {
        match self {
            Art::Pixels([w, h]) => ([Some(*w), Some(*h)], Some(w / h.max(1.0))),
            Art::Drawing { size, ratio, .. } => (*size, *ratio),
        }
    }
    /// The drawing as it is where it is drawn that large. One that says nothing
    /// about its size is not made larger there: more of it is seen.
    pub fn drawing(&self, room: [f32; 2]) -> Option<Rc<str>> {
        match self {
            Art::Pixels(_) => None,
            Art::Drawing {
                svg,
                size: [None, None],
                ratio: None,
            } => Some(seen_in(svg, room).map_or_else(|| svg.clone(), Rc::from)),
            Art::Drawing { svg, .. } => Some(svg.clone()),
        }
    }
}
/// A drawing with this size written into its first tag, in place of what it
/// says there. `None` for a tag that is not written as usual.
fn seen_in(svg: &str, [w, h]: [f32; 2]) -> Option<String> {
    let start = svg.find("<svg")? + "<svg".len();
    let mut out = format!("{} width=\"{w}\" height=\"{h}\"", &svg[..start]);
    let mut rest = &svg[start..];
    loop {
        let name = rest.trim_start();
        if name.starts_with(['>', '/']) {
            out.push_str(rest);
            return Some(out);
        }
        let (before, value) = name.split_once('=')?;
        let quote = value.trim_start().chars().next()?;
        let value = value.trim_start().strip_prefix(['"', '\''])?;
        let (_, after) = value.split_once(quote)?;
        if !matches!(before.trim_end(), "width" | "height") {
            out.push_str(&rest[..rest.len() - after.len()]);
        }
        rest = after;
    }
}
/// Whoever has pictures.
pub trait Gallery {
    /// `None` for what is not there, or not yet.
    fn art(&mut self, address: &str) -> Option<Art>;
    /// What the scene is to call it. One that moves may be another picture in
    /// each element.
    fn name(&mut self, address: &Rc<str>) -> Rc<str> {
        address.clone()
    }
}

enum File {
    Coming,
    /// Shared with whoever makes pixels of it.
    Here(Arc<Vec<u8>>),
    /// The one who decodes has it.
    Outside,
    /// There was no room for it. It is sent for again when it is on a screen.
    Left,
    Broken,
}
struct Entry {
    file: File,
    /// Known as long as anything asks for it, so that a page does not move
    /// when a file goes.
    art: Option<Art>,
    /// It may have more than one picture.
    moves: bool,
    /// The last screen it was on.
    screen: u64,
    /// It is a background, and the worker of the page's own site has made it.
    #[cfg(feature = "offline")]
    made: bool,
}
impl Entry {
    fn weight(&self) -> usize {
        let text = match &self.art {
            Some(Art::Drawing { svg, .. }) => svg.len(),
            _ => 0,
        };
        match &self.file {
            File::Here(b) => b.len() + text,
            _ => text,
        }
    }
}
/// More than this is not kept of decoded pictures that are not on the screen.
const PIXELS: usize = 8 << 20;
/// No more than this is there at once, even if all of it is seen. One that is
/// too much is not shown, which is better than an end of the program.
const MOST: usize = 16 << 20;
/// Files, those that are still coming too.
const FILES: usize = 12 << 20;
const LARGEST: usize = 8 << 20;
/// A picture inside of a drawing has no more pixels than this.
const INSIDE: f32 = 640_000.0;

/// A decoded one by its address, its size, and whether it has its colors.
type Key = (Rc<str>, [u32; 2], bool);
/// How a picture is to be made that is not there yet.
struct Order {
    key: Key,
    /// Bytes of a pixel.
    each: usize,
    /// Pixels in its file, which is what it takes long by.
    pixels: f32,
}
/// A picture with fewer pixels in its file is made at once, helpers or not: it
/// takes less than another frame would.
const SMALL: f32 = 128.0 * 128.0;

pub struct Pictures {
    decoder: Option<Box<dyn Decoder>>,
    helpers: Option<Helpers>,
    /// What the helpers have to do, by the numbers of these jobs, and the bytes
    /// that will come out.
    under_way: HashMap<u64, (Key, usize)>,
    jobs: u64,
    /// Those that move, for as long as they are seen.
    reels: HashMap<Key, reels::Reel>,
    /// How elements show those, and the number of the scene they are in.
    clocks: clocks::Clocks,
    scene: u64,
    /// Pixels have come from a helper since the last screen was put together.
    is_ready: bool,
    /// Those that the last screen went without because a helper has them.
    awaited: Vec<Key>,
    /// See `Means`.
    room_files: usize,
    room_kept: usize,
    room_most: usize,
    files: HashMap<Rc<str>, Entry>,
    /// The bytes of all files, and of what has come of others.
    size: usize,
    coming: HashMap<u64, (Rc<str>, Vec<u8>)>,
    /// The elements that show one that is still to come, a few of each.
    owners: HashMap<Rc<str>, Vec<NodeId>>,
    /// Decoded ones with the time they were last seen.
    made: HashMap<Key, (u64, Option<Image>)>,
    clock: u64,
    /// When the screen of now began. What was seen after that stays.
    since: u64,
    /// Counts the screens.
    screen: u64,
    /// The bytes that are in the scene itself.
    held: usize,
    /// Memory was short once, so less is kept from then on.
    is_short: bool,
    /// Whether nothing but greys can be shown.
    greys: bool,
    /// Those that turned out to be broken after their size was known. Words
    /// stand for them from then on.
    lost: Vec<Rc<str>>,
    /// Whether the site whose worker was asked for a picture may look into it.
    /// Once it may not it never may again, as the file that is here can be any
    /// of the answers there were.
    #[cfg(feature = "offline")]
    open: HashMap<Rc<str>, bool>,
    /// Something has come since the last scene.
    pub news: bool,
}
impl Default for Pictures {
    fn default() -> Self {
        Pictures {
            decoder: None,
            helpers: None,
            under_way: HashMap::new(),
            jobs: 0,
            reels: HashMap::new(),
            clocks: HashMap::new(),
            scene: 0,
            is_ready: false,
            awaited: Vec::new(),
            room_files: FILES,
            room_kept: PIXELS,
            room_most: MOST,
            files: HashMap::new(),
            size: 0,
            coming: HashMap::new(),
            owners: HashMap::new(),
            made: HashMap::new(),
            clock: 0,
            since: 0,
            // One that was on none is further back than the last one.
            screen: 1,
            held: 0,
            is_short: false,
            greys: false,
            lost: Vec::new(),
            #[cfg(feature = "offline")]
            open: HashMap::new(),
            news: false,
        }
    }
}
impl Part for Pictures {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn freed(&mut self, gone: &dyn Fn(NodeId) -> bool) {
        self.forget_clocks(gone);
    }
}
fn pictures(vm: &mut Vm) -> &mut Pictures {
    let greys = page(vm).options.grey > 0;
    let p: &mut Pictures = page(vm).part();
    p.greys = greys;
    p
}
pub fn set_decoder(vm: &mut Vm, d: Box<dyn Decoder>) {
    pictures(vm).decoder = Some(d);
}
/// Has pixels made on other threads from now on, and says how much there may be
/// of them.
#[cfg(any(test, feature = "helpers"))]
pub fn set_means(vm: &mut Vm, m: Means) {
    let p = pictures(vm);
    p.helpers = (m.helpers > 0).then(|| Helpers::new(m.helpers, m.decode, m.moves, m.wake));
    (p.room_files, p.room_kept) = (m.files.max(LARGEST), m.kept);
    p.room_most = m.most.max(MOST);
}
/// Whether files are worth keeping.
pub fn is_on(vm: &mut Vm) -> bool {
    pictures(vm).decoder.is_some()
}
/// Whether one cannot be shown, though its size may be known.
pub fn is_broken(p: &Page, address: &str) -> bool {
    let e = p.part_ref::<Pictures>().and_then(|p| p.files.get(address));
    e.is_some_and(|e| matches!(e.file, File::Broken))
}
/// Whether asking for the picture has already started, even if it failed.
pub fn has_entry(p: &Page, address: &str) -> bool {
    p.part_ref::<Pictures>()
        .is_some_and(|pictures| pictures.files.contains_key(address))
}
/// Whether the file of a picture is there.
pub fn has_come(p: &Page, address: &str) -> bool {
    let e = p.part_ref::<Pictures>().and_then(|p| p.files.get(address));
    e.is_some_and(|e| e.art.is_some())
}
/// Lets the elements know whose pictures were lost.
fn tell_lost(vm: &mut Vm) {
    for address in std::mem::take(&mut pictures(vm).lost) {
        if crate::image::lost(vm, &address) {
            pictures(vm).news = true;
        }
    }
}
/// How many are still on their way.
pub fn waiting(vm: &mut Vm) -> usize {
    pictures(vm).coming.len()
}
/// The bytes of all files and all pixels that are kept here.
pub fn bytes(vm: &mut Vm) -> usize {
    let p = pictures(vm);
    p.size + p.pixels_of(|_| true)
}

fn read(file: &[u8]) -> Option<Art> {
    // All other files begin with bytes that no text begins with.
    let text = file.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(file);
    let first = text.iter().find(|b| !b.is_ascii_whitespace());
    let said = (first == Some(&b'<')).then(|| told(file)).flatten();
    if let Some(t) = said {
        // Its own size goes before the shape of its view.
        let (size, ratio) = match (t.size, t.ratio) {
            // No height at all is none that a drawing could be seen with.
            ([Some(w), Some(0.0)], Some(r)) if w > 0.0 => ([Some(w), Some(w / r)], Some(r)),
            ([Some(w), Some(h)], _) => ([Some(w), Some(h)], Some(w / h)),
            ([Some(w), None], Some(r)) => ([Some(w), Some(w / r)], Some(r)),
            ([None, Some(h)], Some(r)) => ([Some(h * r), Some(h)], Some(r)),
            (size, ratio) => (size, ratio),
        };
        return Some(Art::Drawing {
            // A view without any room hides what is in it, and nothing else.
            svg: match t.is_empty {
                true => NOTHING.into(),
                false => on_its_ground(&in_old_words(&crate::script::decode(file, None))).into(),
            },
            size: size.map(|x| x.map(|x| x as f32)),
            ratio: ratio.map(|r| r as f32),
        });
    }
    match look(file) {
        Look::Size(w, h) => Some(Art::Pixels([w as f32, h as f32])),
        _ => None,
    }
}
/// A drawing with nothing in it.
const NOTHING: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>";
/// Ways to write a color that who paints drawings does not know.
const NEWER: [&str; 8] = [
    "color",
    "color-mix",
    "hwb",
    "lab",
    "lch",
    "light-dark",
    "oklab",
    "oklch",
];
/// A drawing with all its colors in words that have been known for long. Else
/// everything in one of the others would be black, and programs that people
/// draw with write each color in both ways.
fn in_old_words(svg: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut kept = 0;
    for (open, _) in svg.match_indices('(') {
        let before = &svg[..open];
        let is_part = |c: char| c.is_ascii_alphabetic() || c == '-';
        let from = before.trim_end_matches(is_part).len();
        let name = &before[from..];
        let is_value = before[..from].trim_end().ends_with([':', '"', '\'']);
        if from < kept || !is_value || !NEWER.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            continue;
        }
        let mut deep = 0;
        // No color is as long as that.
        let end = svg.bytes().enumerate().skip(open).take(300).find(|(_, b)| {
            deep += i32::from(*b == b'(') - i32::from(*b == b')');
            deep == 0
        });
        let Some(end) = end.map(|e| e.0 + 1) else {
            continue;
        };
        if let Some(Color([r, g, b, a])) = super::read::color(&svg[from..end]) {
            out.push_str(&svg[kept..from]);
            out.push_str(&match a {
                255 => format!("#{r:02x}{g:02x}{b:02x}"),
                _ => format!("rgba({r}, {g}, {b}, {:.3})", f32::from(a) / 255.0),
            });
            kept = end;
        }
    }
    if kept == 0 {
        return svg.into();
    }
    out.push_str(&svg[kept..]);
    out.into()
}
/// A drawing with the color that its first tag has behind it painted as its
/// first shape. Who paints drawings only knows one of the two names for that
/// color, and has it end where the coordinates do and not the picture.
fn on_its_ground(svg: &str) -> Cow<'_, str> {
    ground(svg).map_or(Cow::Borrowed(svg), |([from, to, inner], shape)| {
        // So that it is not painted there once more, by whatever declaration.
        let style = &svg[from..to];
        let lower = style.to_ascii_lowercase();
        let mut quiet = String::with_capacity(style.len() + 8);
        let mut at = 0;
        for (i, name) in lower.match_indices("background-color") {
            quiet.push_str(&style[at..i]);
            quiet.push_str("-was-");
            quiet.push_str(name);
            at = i + name.len();
        }
        quiet.push_str(&style[at..]);
        [&svg[..from], &quiet, &svg[to..inner], &shape, &svg[inner..]]
            .concat()
            .into()
    })
}
/// That shape, if there is such a color, with where the style of the first tag
/// begins and ends and where what is in that tag begins.
fn ground(svg: &str) -> Option<([usize; 3], String)> {
    let start = svg.find("<svg")? + "<svg".len();
    let mut rest = &svg[start..];
    let (mut style, mut end, mut view) = ("", 0, None);
    let (mut own, mut sides) = (None, [None; 2]);
    loop {
        let name = rest.trim_start();
        if let Some(inner) = name.strip_prefix('>') {
            rest = inner;
            break;
        }
        // One that ends here comes to this too, and has nothing to see.
        let (before, value) = name.split_once('=')?;
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = value[1..].split_once(quote)?;
        match before.trim_end() {
            "style" => (style, end) = (value, svg.len() - after.len() - 1),
            "viewBox" => view = Some(value),
            "color" => own = Some(value),
            "width" => sides[0] = Some(value),
            "height" => sides[1] = Some(value),
            _ => {}
        }
        rest = after;
    }
    if !style.to_ascii_lowercase().contains("background") {
        return None;
    }
    // Programs write words here that no browser knows. Those say nothing, and
    // of the others one counts as it would on a page.
    let block = decl::block_of(style, decl::Holds::default());
    let value = said(&block, "background-color")?;
    let has_rules = svg.contains("<style");
    let behind = if value.eq_ignore_ascii_case("currentcolor") {
        match said(&block, "color").as_deref().or(own) {
            Some(c) => super::read::color(c)?,
            // Rules may give it one, which are not looked at here.
            None if has_rules => return None,
            None => Color([0, 0, 0, 255]),
        }
    } else if value.to_ascii_lowercase().contains("currentcolor") {
        return None;
    } else {
        super::read::color(&value)?
    };
    let Color([r, g, b, a]) = behind;
    // A rule that counts shapes would count this one, or find that another one
    // comes after it.
    let counts = ["-child", "-of-type", "~", "+"];
    // One that is important would also be for this shape, and who paints it does
    // not let what an element says itself go before that.
    let is_met = has_rules && (svg.contains("important") || counts.iter().any(|c| svg.contains(c)));
    if a == 0 || is_met {
        return None;
    }
    // It goes past the shape of the drawing to the edges of its box.
    let place = match view {
        None => "width=\"100%\" height=\"100%\"".to_string(),
        Some(view) => {
            let all = view.split([' ', ',', '\t', '\n', '\r']);
            let all = all.filter(|x| !x.is_empty()).map(str::parse::<f64>);
            let all = all.collect::<Result<Vec<_>, _>>().ok()?;
            let [x, y, w, h] = all[..] else {
                return None;
            };
            // What is drawn is made to fit into a box that may be much longer.
            let long = match sides.map(|s| pixels(s?)) {
                [Some(a), Some(b)] if a > 0.0 && b > 0.0 => a.max(b) / (a / w).min(b / h),
                _ => 0.0,
            };
            let far = (50.0 * w.max(h)).max(long);
            format!(
                "x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
                x - far,
                y - far,
                w + 2.0 * far,
                h + 2.0 * far
            )
        }
    };
    let a = f32::from(a) / 255.0;
    let shape = format!(
        "<rect {place} style=\"fill:#{r:02x}{g:02x}{b:02x};fill-opacity:{a:.3};stroke:none;\
         opacity:1;display:inline;visibility:visible;transform:none;filter:none;mask:none;\
         clip-path:none\"/>"
    );
    Some(([end - style.len(), end, svg.len() - rest.len()], shape))
}
/// What the declarations of an element come to for one property.
fn said(block: &decl::Block, name: &str) -> Option<String> {
    let id = props::id(name);
    let mut all = block.list.iter().filter(|d| d.name == decl::Name::Long(id));
    let first = all.next()?;
    let last = all.fold(first, |a, b| match a.important && !b.important {
        true => a,
        false => b,
    });
    match &last.val {
        decl::Val::Text(t) => Some(t.to_string()),
        _ => None,
    }
}
/// A length in an attribute, where it is a number of pixels.
fn pixels(t: &str) -> Option<f64> {
    let t = t.trim();
    t.strip_suffix("px").unwrap_or(t).parse().ok()
}
impl Pictures {
    /// Makes room for so many bytes of files. For one that is waited for on
    /// this screen all others may go, else only those that were seen before.
    fn has_room(&mut self, more: usize, wanted: bool) -> bool {
        let most = if self.is_short {
            FILES / 4
        } else {
            self.room_files
        };
        while self.size + more > most {
            let old = self.files.iter().filter(|(_, e)| {
                let is_free = e.screen < self.screen && (wanted || e.screen > 0);
                is_free && matches!(e.file, File::Here(_))
            });
            // One that was not seen yet is more likely to be next.
            let last = old.min_by_key(|(_, e)| (e.screen == 0, e.screen));
            let Some(name) = last.map(|(n, _)| n.clone()) else {
                return false;
            };
            if let Some(e) = self.files.get_mut(&name) {
                let before = e.weight();
                e.file = File::Left;
                self.size -= before - e.weight();
            }
        }
        true
    }
    fn is_wanted(&self, address: &str) -> bool {
        let e = self.files.get(address);
        e.is_some_and(|e| e.screen == self.screen)
    }
    /// How a file is from now on. `art` stays as it was for `None`.
    fn put(&mut self, address: &Rc<str>, file: File, art: Option<Art>) {
        let e = self.files.entry(address.clone()).or_insert(Entry {
            file: File::Coming,
            art: None,
            moves: false,
            screen: 0,
            #[cfg(feature = "offline")]
            made: false,
        });
        self.size -= e.weight();
        match &file {
            File::Broken => self.lost.push(address.clone()),
            File::Here(b) => e.moves = reels::may_move(b),
            _ => {}
        }
        e.file = file;
        if art.is_some() {
            e.art = art;
        }
        self.size += e.weight();
    }
    #[cfg(feature = "offline")]
    fn forget(&mut self, address: &str) {
        if let Some(e) = self.files.remove(address) {
            self.size -= e.weight();
        }
        self.made.retain(|k, _| file_of(&k.0) != address);
        self.reels.retain(|k, _| file_of(&k.0) != address);
        self.clocks.retain(|k, _| &*k.1 != address);
    }
    /// A whole file has come.
    fn keep(&mut self, address: &Rc<str>, mut file: Vec<u8>) {
        self.news = true;
        if let Some((_, part)) = address.split_once('#') {
            // All other files begin with bytes that no text begins with.
            if file.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<') {
                let svg = crate::script::decode(&file, None);
                if let Some(seen) = super::view::through(&svg, part) {
                    file = seen.into_bytes();
                }
            }
        }
        let Some(art) = read(&file) else {
            return self.put(address, File::Broken, None);
        };
        let wanted = self.is_wanted(address);
        if let Art::Drawing { svg, .. } = &art {
            // It is painted from its text, which is part of what it is.
            let (file, art) = match self.has_room(svg.len(), true) {
                true => (File::Here(Arc::default()), Some(art)),
                false => (File::Broken, None),
            };
            return self.put(address, file, art);
        }
        file.shrink_to_fit();
        let file = match self.has_room(file.len(), wanted) {
            true => File::Here(Arc::new(file)),
            false => File::Left,
        };
        self.put(address, file, Some(art));
    }
}
/// An `img` has seen how large its picture is. The rest of the file is read
/// here. Returns whether this request will report its completion.
pub fn take_over(vm: &mut Vm, id: u64, address: &str, body: Vec<u8>) -> bool {
    let p = pictures(vm);
    let address: Rc<str> = address.into();
    if (p.files.get(&address)).is_some_and(|e| !matches!(e.file, File::Left)) {
        page(vm).wire.borrow_mut().cancel(id);
        return false;
    }
    p.put(&address, File::Coming, None);
    p.size += body.len();
    p.coming.insert(id, (address, body));
    true
}
/// Whether the file of a picture is still on its way. With `asks` it is sent for
/// when it is not here, as when it had to go for others.
pub fn is_coming(vm: &mut Vm, address: &str, asks: bool) -> bool {
    if !is_on(vm) {
        return false;
    }
    let is_gone = |e: &Entry| matches!(e.file, File::Left);
    if asks && pictures(vm).files.get(address).is_none_or(is_gone) {
        ask(vm, address.into());
    }
    let file = pictures(vm).files.get(address).map(|e| &e.file);
    matches!(file, Some(File::Coming))
}
/// The size of a picture is known and its file is elsewhere.
pub fn is_outside(vm: &mut Vm, address: &str, size: [u32; 2]) {
    let art = Art::Pixels(size.map(|x| x as f32));
    let p = pictures(vm);
    p.news = true;
    p.put(&address.into(), File::Outside, Some(art));
}
/// So many pictures of workers are told apart. Those after them stay closed.
#[cfg(feature = "offline")]
const TOLD: usize = 10_000;
/// Notes what an answer says about who may look into a picture.
#[cfg(feature = "offline")]
pub fn judged(vm: &mut Vm, name: &str, open: bool) {
    let all = &mut pictures(vm).open;
    if let Some(before) = all.get_mut(name) {
        *before &= open;
    } else if all.len() < TOLD {
        all.insert(name.into(), open);
    }
}
#[cfg(feature = "offline")]
pub fn is_open(p: &Page, name: &str) -> bool {
    let all = p.part_ref::<Pictures>().map(|p| &p.open);
    all.and_then(|all| all.get(name)) == Some(&true)
}
/// Something came from the network. False when it is not for a picture.
pub fn arrived(vm: &mut Vm, id: u64, what: &Arrival) -> bool {
    let p = pictures(vm);
    let Some((address, body)) = p.coming.get_mut(&id) else {
        return false;
    };
    let address = address.clone();
    #[cfg(feature = "offline")]
    if let Arrival::Head(h) = what {
        if crate::image::asked_by(&address).is_some() {
            let open = crate::image::is_open(vm, &address, Default::default(), h);
            judged(vm, &address, open);
        } else if let Some(e) = p.files.get_mut(&address) {
            e.made = h.made().is_some();
        }
        return true;
    }
    match what {
        Arrival::Head(_) | Arrival::Sent(_) => return true,
        Arrival::Data(d) if body.len() + d.len() <= LARGEST => {
            let wanted = p.is_wanted(&address);
            if p.has_room(d.len(), wanted) {
                if let Some((_, body)) = p.coming.get_mut(&id) {
                    // Not twice as much as there is, as it would grow else.
                    body.reserve_exact(d.len().max(body.len() / 4));
                    body.extend_from_slice(d);
                    p.size += d.len();
                }
                return true;
            }
        }
        _ => {}
    }
    let Some((_, body)) = p.coming.remove(&id) else {
        return true;
    };
    p.size -= body.len();
    match what {
        Arrival::Done => p.keep(&address, body),
        Arrival::Picture(w, h) => {
            let art = Art::Pixels([*w as f32, *h as f32]);
            p.put(&address, File::Outside, Some(art));
        }
        // There was no room for more of it, but its size may be known.
        Arrival::Data(d) if body.len() + d.len() <= LARGEST => {
            let art = read(&body).filter(|a| matches!(a, Art::Pixels(_)));
            let known = art.is_some() || p.files.get(&address).is_some_and(|e| e.art.is_some());
            let file = if known { File::Left } else { File::Broken };
            p.put(&address, file, art);
        }
        _ => p.put(&address, File::Broken, None),
    }
    p.news = true;
    let is_broken = matches!(p.files.get(&address).map(|e| &e.file), Some(File::Broken));
    tell_lost(vm);
    crate::image::has_file(vm, &address, !is_broken);
    crate::performance::news(page(vm));
    crate::boxes::picture_came(page(vm));
    if !matches!(what, Arrival::Done | Arrival::Failed(_)) {
        page(vm).wire.borrow_mut().cancel(id);
    }
    true
}
/// Sends for a file that is not there, or reads it if it is all in its
/// address.
fn ask(vm: &mut Vm, key: Rc<str>) {
    // Which of the documents drawn here wants it is not known. With several,
    // the rules of one would be held against the others.
    #[cfg(feature = "offline")]
    if let Some(v) = crate::image::asked_by(&key) {
        return ask_again(vm, key, v);
    }
    let has_strangers = crate::asker::has_strangers(page(vm));
    let doc = page(vm).main_doc();
    if !has_strangers && !crate::csp::may_use(vm, doc, crate::csp::What::Picture, &key) {
        return pictures(vm).put(&key, File::Broken, None);
    }
    if key.starts_with("data:") {
        let file = Url::parse(&key, None).and_then(|u| crate::fetch::data::read(&u));
        let p = pictures(vm);
        match file {
            Some(f) => p.keep(&key, f.1.to_vec()),
            None => p.put(&key, File::Broken, None),
        }
        return;
    }
    if !key.starts_with("http") && !key.starts_with("blob:") {
        return pictures(vm).put(&key, File::Broken, None);
    }
    let mut request = Request::picture(&key);
    request.initiator = "css";
    if let Some((sheet, policy)) = crate::css::whence::of(vm, &key) {
        request.told = sheet.to_string();
        request.policy = policy;
    }
    let mut request = page(vm).sign(request);
    if has_strangers {
        request.is_for_somebody();
    }
    let id = page(vm).wire.borrow_mut().start(request);
    let p = pictures(vm);
    p.put(&key, File::Coming, None);
    p.coming.insert(id, (key, Vec::new()));
}
/// Asks the same worker once more, for one of the windows that it serves.
#[cfg(feature = "offline")]
fn ask_again(vm: &mut Vm, key: Rc<str>, version: u32) {
    let p = page(vm);
    let Some(r) = crate::offline::registry::served_by(p, version) else {
        return pictures(vm).put(&key, File::Broken, None);
    };
    let request = p.sign_for(r, Request::picture(crate::image::real(&key)));
    let id = p.wire.borrow_mut().start_for_page(request);
    let p = pictures(vm);
    p.put(&key, File::Coming, None);
    p.coming.insert(id, (key, Vec::new()));
}

/// The pictures of a page. One that nobody has asked for yet is sent for.
pub struct Of<'v>(pub &'v mut Vm);
impl Gallery for Of<'_> {
    fn art(&mut self, address: &str) -> Option<Art> {
        let vm = &mut *self.0;
        #[cfg(feature = "offline")]
        if pictures(vm).files.get(address).is_some_and(|e| e.made)
            && crate::asker::has_strangers(page(vm))
        {
            // Another site's frame may have the same one, and must not get what
            // the page's own worker has made up.
            pictures(vm).forget(address);
        }
        if !pictures(vm).files.contains_key(address) {
            ask(vm, address.into());
        }
        let e = pictures(vm).files.get(address)?;
        let is_there = !matches!(e.file, File::Broken);
        e.art.clone().filter(|_| is_there)
    }
}
impl Of<'_> {
    /// Decoded at once, for a picture that is drawn that large.
    pub fn pixels(&mut self, address: &str, need: [f32; 2]) -> Option<Image> {
        let p = pictures(self.0);
        let need = need.map(|x| (x * 2.0).ceil().max(1.0) as u32);
        // It stays for as long as the scene does, on the screen or not.
        let left = p.for_patterns().saturating_sub(p.held);
        let i = p.pixels(address, need, false)?;
        let i = i.lean(left / 4, false).filter(|_| left >= 4)?;
        p.held += i.rgba.len();
        Some(i)
    }
}
/// The same for what an element shows, so that it can be fetched before the
/// others if somebody looks at that element.
pub struct For<'v>(pub &'v mut Vm, pub NodeId);
impl Gallery for For<'_> {
    fn art(&mut self, address: &str) -> Option<Art> {
        /// One that stands in every line of a list is seen with the first.
        const OWNERS: usize = 4;
        let art = Of(self.0).art(address);
        let p = pictures(self.0);
        if let Some((name, e)) = p.files.get_key_value(address) {
            if matches!(e.file, File::Coming) {
                let all = p.owners.entry(name.clone()).or_default();
                if all.len() < OWNERS && !all.contains(&self.1) {
                    all.push(self.1);
                }
            }
        }
        art
    }
}
/// The pictures of a page for the scene, where an element shows them. For one
/// that is nobody's they are as they are for all.
pub struct By<'v>(pub &'v mut Vm, pub Option<cascade::Key>);
impl Gallery for By<'_> {
    fn art(&mut self, address: &str) -> Option<Art> {
        match self.1 {
            Some(k) => For(self.0, k.0).art(address),
            None => Of(self.0).art(address),
        }
    }
    fn name(&mut self, address: &Rc<str>) -> Rc<str> {
        match self.1 {
            Some(k) => clocks::name_for(self.0, k, address),
            None => address.clone(),
        }
    }
}
/// Pictures that films and backgrounds show where somebody looks now are
/// fetched before all others. Each is moved up once.
pub fn hurry(vm: &mut Vm) {
    let mut owners = std::mem::take(&mut pictures(vm).owners);
    let p = page(vm);
    owners.retain(|address, all| {
        let coming = &p.part::<Pictures>().coming;
        let Some(id) = coming.iter().find(|c| c.1 .0 == *address).map(|c| *c.0) else {
            return false;
        };
        let is_seen = all.iter().any(|n| crate::image::is_near(p, *n, 0.0));
        if is_seen {
            p.wire.borrow_mut().hurry(id, Rank::Seen);
        }
        !is_seen
    });
    pictures(vm).owners = owners;
}
impl Pictures {
    /// One picture may have half of what all may have, and is decoded smaller
    /// if it has more.
    fn one(&self) -> usize {
        self.room_most / 2
    }
    /// What patterns may hold for as long as there is the scene they are in.
    fn for_patterns(&self) -> usize {
        self.room_most / 16 * 3
    }
    /// The bytes of the decoded ones that were last seen at such a time.
    fn pixels_of(&self, when: impl Fn(u64) -> bool) -> usize {
        let all = self.made.values().filter(|m| when(m.0));
        all.filter_map(|m| m.1.as_ref().map(|i| i.rgba.len())).sum()
    }
    /// A picture that is there already, or how it is to be made. `Err(None)`
    /// for one that cannot be made now.
    fn find(
        &mut self,
        address: &str,
        need: [u32; 2],
        colors: bool,
    ) -> Result<Option<Image>, Option<Order>> {
        self.clock += 1;
        let (name, e) = self.files.get_key_value(file_of(address)).ok_or(None)?;
        let name = match name.len() == address.len() {
            true => name.clone(),
            false => address.into(),
        };
        let Some(Art::Pixels(size)) = &e.art else {
            return Err(None);
        };
        // One that is drawn larger than it is has no more to show.
        let need = std::array::from_fn(|i| need[i].min(size[i].ceil().max(1.0) as u32));
        let greys = self.greys && !colors;
        let each = if greys { 1 } else { 4 };
        let key = (name, within(need, self.one() / each), greys);
        if let Some((seen, image)) = self.made.get_mut(&key) {
            *seen = self.clock;
            return Ok(image.clone());
        }
        let is_there = matches!(e.file, File::Here(_) | File::Outside);
        Err(is_there.then_some(Order {
            key,
            each,
            pixels: size[0] * size[1],
        }))
    }
    fn pixels(&mut self, address: &str, need: [u32; 2], colors: bool) -> Option<Image> {
        let order = match self.find(address, need, colors) {
            Ok(image) => return image,
            Err(order) => order?,
        };
        // A helper has it already, so it is there sooner than it could be made.
        while self.under_way.values().any(|w| w.0 == order.key) {
            self.take_done(true)?;
        }
        match self.find(address, need, colors) {
            Ok(image) => image,
            Err(order) => self.make(order?),
        }
    }
    fn make(&mut self, Order { key, each, .. }: Order) -> Option<Image> {
        let (name, need, greys) = &key;
        // Known before it is made, or there would be too much for a moment.
        self.make_room(need[0] as usize * need[1] as usize * each)?;
        let name = file_of(name);
        let file = match &self.files.get(name)?.file {
            File::Here(b) => Some(&b[..]),
            _ => None,
        };
        let decoder = self.decoder.as_mut()?;
        let image = decoder.decode(name, file, *need, *greys);
        self.made_of(key, image)
    }
    /// Keeps what has come out of a file.
    fn made_of(&mut self, key: Key, image: Option<Image>) -> Option<Image> {
        let greys = key.2;
        let each = if greys { 1 } else { 4 };
        if image.is_none() {
            // It is broken, or it takes more than there is.
            self.put(&file_of(&key.0).into(), File::Broken, None);
            return None;
        }
        let mut image = image.and_then(|i| i.lean(self.one() / each, greys));
        let bytes = image.as_ref().map_or(0, |i| i.rgba.len());
        if bytes > self.one() || self.make_room(bytes).is_none() {
            // It has an alpha, or it is larger than what was asked for.
            image = image.and_then(|i| {
                let [w, h] = i.size.map(|n| n as usize);
                i.lean(w * h / 4, greys)
            });
        }
        let shown = self.meanwhile(&key).or(image);
        self.opens(&key);
        self.made.insert(key, (self.clock, shown.clone()));
        shown
    }
    /// The same as [`Pictures::pixels`], but what takes long is left to the
    /// helpers. `None` until they have made it.
    fn pixels_soon(&mut self, address: &str, need: [u32; 2]) -> Option<Image> {
        let order = match self.find(address, need, false) {
            Ok(image) => return image,
            Err(order) => order?,
        };
        if self.helpers.is_none() || order.pixels < SMALL {
            return self.make(order);
        }
        let Some(bytes) = self.is_to_begin(&order) else {
            self.awaited.push(order.key);
            return None;
        };
        self.make_room(bytes)?;
        if !self.begin(&order, bytes, true) {
            return self.make(order);
        }
        self.awaited.push(order.key);
        None
    }
    /// How many bytes a picture will have, unless a helper has it already.
    fn is_to_begin(&self, order: &Order) -> Option<usize> {
        let is_new = self.under_way.values().all(|w| w.0 != order.key);
        let [w, h] = order.key.1.map(|n| n as usize);
        is_new.then_some(w * h * order.each)
    }
    /// Gives a picture to the helpers. False if they cannot make it.
    fn begin(&mut self, order: &Order, bytes: usize, is_seen: bool) -> bool {
        let (name, need, greys) = &order.key;
        let Some(File::Here(file)) = self.files.get(file_of(name)).map(|e| &e.file) else {
            return false;
        };
        let file = file.clone();
        self.jobs += 1;
        let helpers = self.helpers.as_mut();
        let begun = helpers.is_some_and(|h| h.begin(self.jobs, file, (*need, *greys), is_seen));
        if begun {
            let job = (order.key.clone(), bytes);
            self.under_way.insert(self.jobs, job);
        }
        begun
    }
    /// Takes in what the helpers have made, the next one if `waits`. `None`
    /// when there was nothing.
    fn take_done(&mut self, waits: bool) -> Option<()> {
        let mut waits = waits && !self.under_way.is_empty();
        let mut any = None;
        while let Some((job, did)) = self.helpers.as_ref()?.done(waits) {
            (waits, any) = (false, Some(()));
            let made = match did {
                Did::Made(made) => made,
                Did::Next(next) => {
                    self.has_next(job, next);
                    continue;
                }
            };
            if let Some((key, _)) = self.under_way.remove(&job) {
                self.made_of(key, made.map(|m: Loose| m.into()));
                self.is_ready = true;
            }
        }
        any
    }
    /// Lets go of others until so many bytes more may be there.
    fn make_room(&mut self, more: usize) -> Option<()> {
        let coming: usize = self.under_way.values().map(|w| w.1).sum();
        self.lessen(self.room_most.checked_sub(more + coming)?)
    }
    /// Has a picture made that is not seen yet, if there is room for it beside
    /// all that is there.
    fn makes_ahead(&mut self, address: &str, need: [u32; 2]) {
        let Err(Some(order)) = self.find(address, need, false) else {
            return;
        };
        let Some(bytes) = self.is_to_begin(&order) else {
            return;
        };
        let coming: usize = self.under_way.values().map(|w| w.1).sum();
        let is_small = order.pixels < SMALL;
        if !is_small && self.pixels_of(|_| true) + coming + bytes <= self.room_kept {
            self.begin(&order, bytes, false);
        }
    }
    /// Nobody waits for other pictures than these any more.
    fn call_off(&mut self, wanted: &[&Rc<str>]) {
        let Some(h) = &self.helpers else { return };
        let is_unwanted = |job: u64| {
            let key = self.under_way.get(&job).map(|w| &w.0 .0);
            key.is_none_or(|k| !wanted.contains(&k))
        };
        for job in h.call_off(is_unwanted) {
            self.under_way.remove(&job);
        }
    }
    /// Lets go of those that were not seen for longest until there are no
    /// more than so many bytes. `None` if the screen of now has more.
    fn lessen(&mut self, most: usize) -> Option<()> {
        while self.pixels_of(|_| true) > most {
            let old = self.made.iter().filter(|m| m.1 .0 < self.since);
            let k = old.min_by_key(|m| m.1 .0).map(|m| m.0.clone())?;
            self.made.remove(&k);
        }
        Some(())
    }
}
/// A size of the same shape with no more pixels than this.
fn within([w, h]: [u32; 2], most: usize) -> [u32; 2] {
    let by = (most as f64 / (f64::from(w) * f64::from(h)).max(1.0)).sqrt();
    if by >= 1.0 {
        return [w, h];
    }
    // One that is very thin has at least one pixel across.
    let side = |x: u32| (f64::from(x) * by).max(1.0) as u32;
    let (w, h) = (side(w), side(h));
    [w.min(most as u32 / h.max(1)).max(1), h.min(most as u32)]
}
/// Heights after layer transforms and, when painting a viewport, sticky offsets.
/// A plain document strip leaves sticky layers at their original positions.
fn heights(items: &[Item], viewport: Option<[f32; 2]>) -> HashMap<usize, [f32; 2]> {
    let mut found = HashMap::new();
    let mut around = Vec::new();
    // How the height on the page comes from a place in the layer.
    let mut now = [0.0, 1.0, 0.0];
    for (n, i) in items.iter().enumerate() {
        match i {
            Item::Push(l) => {
                around.push(now);
                if let (Some(s), Some([top, bottom])) = (l.stick, viewport) {
                    now[2] += s.moved(top, bottom);
                }
                if let Some([a, b, c, d, e, f]) = l.matrix {
                    let [x, y, z] = now;
                    now = [x * a + y * b, x * c + y * d, x * e + y * f + z];
                }
            }
            Item::Pop => now = around.pop().unwrap_or(now),
            Item::Image { shown, .. } | Item::Tiles { shown, .. } => {
                let (at, size) = (shown.rect.at, shown.rect.size);
                let first = now[0] * at[0] + now[1] * at[1] + now[2];
                let (x, y) = (now[0] * size[0], now[1] * size[1]);
                let up = first + x.min(0.0) + y.min(0.0);
                found.insert(n, [up, up + x.abs() + y.abs()]);
            }
            _ => {}
        }
    }
    found
}
/// Decodes the pictures that are seen from `top` to `bottom`, at so many
/// pixels to one of CSS, and lets go of the others.
pub fn develop(vm: &mut Vm, scene: &mut Scene, top: f32, bottom: f32, density: f32, stuck: bool) {
    let p = pictures(vm);
    p.screen += 1;
    p.since = p.clock + 1;
    let Scene {
        items,
        fixed,
        pictures: sources,
        ..
    } = scene;
    let places = heights(items, stuck.then_some([top, bottom]));
    let is_seen =
        |s: &Source| s.fixed || (places.get(&s.item)).is_some_and(|p| p[0] < bottom && p[1] > top);
    // Those that are left go first, so that there is room for the new ones.
    let mut gone: Vec<Rc<str>> = Vec::new();
    for s in sources.iter() {
        let list = if s.fixed { &mut *fixed } else { &mut *items };
        if let Some((image, _)) = list.get_mut(s.item).and_then(Item::picture_mut) {
            image.rgba = Rc::new([]);
        }
        if !is_seen(s) {
            continue;
        }
        let now = p.screen;
        if let Some(e) = p.files.get_mut(file_of(&s.address)) {
            // One for which there was no room on the last screen would find
            // none on this one, and come again and again.
            if matches!(e.file, File::Left) && e.screen + 1 < now {
                gone.push(file_of(&s.address).into());
            }
            e.screen = now;
        }
    }
    for address in gone {
        ask(vm, address);
    }
    let p = pictures(vm);
    p.take_done(false);
    p.is_ready = false;
    p.awaited.clear();
    let mut wanted = Vec::new();
    for s in sources.iter().filter(|s| is_seen(s)) {
        let list = if s.fixed { &mut *fixed } else { &mut *items };
        if let Some((image, to)) = list.get_mut(s.item).and_then(Item::picture_mut) {
            let need = kobo_paint::raster::pixels(to, density);
            wanted.push(&s.address);
            if let Some(i) = p.pixels_soon(&s.address, need) {
                *image = i;
            }
        }
    }
    if p.helpers.is_some() {
        // Those that are a screen away are next, whichever way it goes.
        let high = bottom - top;
        let is_near = |s: &Source| {
            let at = places.get(&s.item).filter(|_| !s.fixed);
            at.is_some_and(|p| p[0] < bottom + high && p[1] > top - high)
        };
        for s in sources.iter().filter(|s| !is_seen(s) && is_near(s)) {
            if let Some((_, to)) = items.get(s.item).and_then(Item::picture) {
                let need = kobo_paint::raster::pixels(to, density);
                wanted.push(&s.address);
                p.makes_ahead(&s.address, need);
            }
        }
        p.call_off(&wanted);
    }
    let _ = p.lessen(p.room_kept);
    tell_lost(vm);
}
/// The same, but all that is seen is there afterwards, however long it takes.
pub fn develop_all(vm: &mut Vm, scene: &mut Scene, top: f32, bottom: f32, density: f32) {
    loop {
        develop(vm, scene, top, bottom, density, true);
        if pictures(vm).take_done(true).is_none() {
            break;
        }
    }
    #[cfg(feature = "gl")]
    crate::webgl::fill_holes(vm, scene);
}
/// Whether helpers have made pictures since the last screen was put together,
/// and how many they still have to make.
pub fn made(vm: &mut Vm) -> (bool, usize) {
    let p = pictures(vm);
    p.take_done(false);
    let all = (p.is_ready, p.under_way.len());
    tell_lost(vm);
    all
}
/// Whether helpers still make one that the last screen went without.
pub fn is_awaited(vm: &mut Vm) -> bool {
    let p = pictures(vm);
    p.take_done(false);
    let mut all = p.under_way.values();
    all.any(|w| p.awaited.contains(&w.0))
}
/// Whether a scene that was just made is the one that was developed before,
/// whatever pixels that one has got since.
pub fn is_same(new: &Scene, developed: &Scene) -> bool {
    fn is_alike(a: &Item, b: &Item) -> bool {
        match (a, b) {
            (
                Item::Image {
                    image,
                    to,
                    shown,
                    repeats,
                    pixelated,
                },
                Item::Image {
                    image: own,
                    to: own_to,
                    shown: own_shown,
                    repeats: own_repeats,
                    pixelated: own_pixelated,
                },
            ) => {
                // One without pixels gets them by its address, which is compared
                // with the others below.
                (image.rgba.is_empty() || image == own)
                    && (to, shown, repeats, pixelated)
                        == (own_to, own_shown, own_repeats, own_pixelated)
            }
            (
                Item::Tiles {
                    items,
                    tile,
                    step,
                    shown,
                },
                Item::Tiles {
                    items: own,
                    tile: own_tile,
                    step: own_step,
                    shown: own_shown,
                },
            ) => (tile, step, shown) == (own_tile, own_step, own_shown) && are_alike(items, own),
            _ => a == b,
        }
    }
    fn are_alike(a: &[Item], b: &[Item]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| is_alike(a, b))
    }
    // No part of a scene is forgotten here when another is added.
    let Scene {
        size,
        ground,
        items,
        fixed,
        between,
        targets,
        covers,
        whole,
        pictures,
    } = new;
    let b = developed;
    (size, ground, between, targets) == (&b.size, &b.ground, &b.between, &b.targets)
        && (covers, whole, pictures) == (&b.covers, &b.whole, &b.pictures)
        && are_alike(items, &b.items)
        && are_alike(fixed, &b.fixed)
}

/// A picture as an address that has all of its file in it. It is sent for when
/// it is not there yet, and what is large is made smaller for this.
pub fn whole(vm: &mut Vm, address: &str) -> Option<String> {
    let art = Of(vm).art(address)?;
    let say = |kind: &str, file: &[u8]| {
        let file = crate::encoding::base64(file);
        Some(format!("data:{kind};base64,{file}"))
    };
    let [w, h] = match &art {
        Art::Drawing { svg, .. } => return say("image/svg+xml", svg.as_bytes()),
        Art::Pixels(size) => *size,
    };
    let p = pictures(vm);
    if let Some(File::Here(b)) = p.files.get(address).map(|e| &e.file) {
        let begins = |with: &[u8]| b.starts_with(with);
        let is_known = begins(b"\x89PNG") || begins(b"\xff\xd8") || begins(b"GIF8");
        if is_known && w * h <= INSIDE && b.len() < 1 << 20 {
            // Whoever reads it finds out by its first bytes what it is.
            return say("text/plain", b);
        }
    }
    let by = (INSIDE / (w * h).max(1.0)).sqrt().min(1.0);
    let image = p.pixels(
        address,
        [w, h].map(|x| (x * by).ceil().max(1.0) as u32),
        false,
    )?;
    say("image/png", &kobo_paint::canvas::file(&image)?)
}
/// Whether it is a drawing, which can be painted as large as it is needed.
pub fn is_drawing(vm: &mut Vm, address: &str) -> bool {
    matches!(Of(vm).art(address), Some(Art::Drawing { .. }))
}
/// The pixels of a picture that a script draws somewhere.
pub fn drawn(vm: &mut Vm, address: &str, need: [u32; 2]) -> Option<Image> {
    if let Art::Drawing { svg, .. } = Of(vm).art(address)? {
        return kobo_paint::drawing::pixels(&svg, need);
    }
    let p = pictures(vm);
    // A script may ask for the colors.
    let image = p.pixels(address, need, true);
    p.since = p.clock + 1;
    let most = p.room_kept;
    let _ = p.lessen(most);
    image
}
/// The pixels of a file that a script has. It has no address, and nothing of it
/// is kept here.
pub fn of_file(vm: &mut Vm, file: &[u8], need: [u32; 2]) -> Option<Image> {
    let decoder = pictures(vm).decoder.as_mut()?;
    decoder.decode("", Some(file), need, false)
}
/// Something is seen otherwise now that is no change of the tree.
pub fn renewed(vm: &mut Vm) {
    pictures(vm).news = true;
}

/// Lets go of all that is not on the screen, and keeps less from now on. Says
/// how many bytes that gave.
pub fn give_back(vm: &mut Vm) -> usize {
    let p = pictures(vm);
    let before = p.size + p.pixels_of(|_| true);
    p.is_short = true;
    let (since, screen) = (p.since, p.screen);
    p.made.retain(|_, m| m.0 >= since);
    let mut less = 0;
    for e in p.files.values_mut().filter(|e| e.screen < screen) {
        if matches!(e.file, File::Here(_)) {
            let was = e.weight();
            e.file = File::Left;
            less += was - e.weight();
        }
    }
    p.size -= less;
    before - (p.size + p.pixels_of(|_| true))
}
/// A scene is about to be made of what is there now.
pub fn seen(vm: &mut Vm) {
    let p = pictures(vm);
    p.news = false;
    p.held = 0;
    p.scene += 1;
}
/// Whether pictures have come that the last scene does not have.
pub fn has_news(vm: &mut Vm) -> bool {
    pictures(vm).news
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_paint::scene::{Layer, Place, Rect, Shape, Stick};

    #[test]
    fn a_picture_is_looked_for_where_its_bar_or_its_frame_has_taken_it() {
        let rect = Rect {
            at: [10.0, 20.0],
            size: [50.0, 30.0],
        };
        let shown = Shape {
            rect,
            ..Shape::default()
        };
        let picture = Item::Image {
            image: Image {
                size: [1, 1],
                rgba: Rc::new([]),
            },
            to: rect,
            shown,
            repeats: [false; 2],
            pixelated: false,
        };
        let bar = Stick {
            top: Some(0.0),
            most: 5000.0,
            ..Stick::default()
        };
        let layer = |stick, matrix| {
            Item::layer(Layer {
                stick,
                matrix,
                ..Layer::default()
            })
        };
        let items = [
            picture.clone(),
            layer(Some(bar), None),
            picture.clone(),
            Item::Pop,
            layer(None, Some([1.0, 0.0, 0.0, 1.0, 0.0, 700.0])),
            picture.clone(),
            layer(None, Some([0.0, 1.0, -1.0, 0.0, 0.0, 0.0])),
            picture.clone(),
            Item::Pop,
            Item::Pop,
            picture,
        ];
        let strip = heights(&items, None);
        assert_eq!(strip[&2], [20.0, 50.0]);
        assert_eq!(strip[&7], [710.0, 760.0]);
        let at = heights(&items, Some([1000.0, 1600.0]));
        assert_eq!(at[&0], [20.0, 50.0]);
        assert_eq!(at[&2], [1020.0, 1050.0]);
        assert_eq!(at[&5], [720.0, 750.0]);
        assert_eq!(at[&7], [710.0, 760.0]);
        assert_eq!(at[&10], [20.0, 50.0]);
    }

    /// Has a picture for every address, each with its number in its file.
    #[derive(Default)]
    struct Shelf {
        /// Who asked, the number, and which part of the file is next.
        ready: std::collections::VecDeque<(u64, u8, usize)>,
        asked: Rc<std::cell::Cell<usize>>,
    }
    const FILE: usize = 400_000;
    /// This one says that it has others after it.
    const MOVES: u8 = 200;
    impl crate::net::Net for Shelf {
        fn start(&mut self, id: u64, request: Request) {
            self.asked.set(self.asked.get() + 1);
            let number: String = request.url.chars().filter(char::is_ascii_digit).collect();
            let number = number.parse().expect("a number");
            // The last one says where it comes from, before all others.
            let parts = [5, 0, 1, 2, 3, 4];
            self.ready.extend(parts.map(|part| (id, number, part)));
        }
        fn cancel(&mut self, id: u64) {
            self.ready.retain(|x| x.0 != id);
        }
        fn poll(&mut self, _: std::time::Duration) -> Option<(u64, Arrival)> {
            let (id, number, part) = self.ready.pop_front()?;
            let mut file = match part {
                0 => b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec(),
                4 => return Some((id, Arrival::Done)),
                5 => {
                    let head = crate::net::Head {
                        status: 200,
                        reason: String::new(),
                        url: format!("https://a.test/{number}"),
                        headers: Vec::new(),
                    };
                    return Some((id, Arrival::Head(head)));
                }
                _ => Vec::new(),
            };
            if part == 0 {
                file.extend(1072u32.to_be_bytes());
                file.extend(1600u32.to_be_bytes());
                file.extend([8, 2, 0, 0, 0, number]);
                if number == MOVES {
                    file.extend(b"\0\0\0\0\0\0\x08acTL");
                }
            }
            file.resize(FILE / 4, 0);
            Some((id, Arrival::Data(file)))
        }
        fn busy(&self) -> bool {
            !self.ready.is_empty()
        }
    }
    /// Makes a picture that is all of its number.
    struct Numbers;
    impl Decoder for Numbers {
        fn decode(
            &mut self,
            _: &str,
            file: Option<&[u8]>,
            need: [u32; 2],
            _: bool,
        ) -> Option<Image> {
            let v = file?[29];
            let one = [v, v, v, 255];
            Some(Image {
                size: need,
                rgba: one.repeat((need[0] * need[1]) as usize).into(),
            })
        }
    }

    #[test]
    fn an_offscreen_window_decodes_pictures_at_its_own_scale() {
        use crate::render::{Painter, Window};
        let options = crate::Options {
            width: 64,
            height: 32,
            scale: 1.0,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..crate::Options::default()
        };
        let mut page = crate::LivePage::new("https://a.test/", options, Box::<Shelf>::default());
        page.set_decoder(Box::new(Numbers));
        page.read(
            "<!DOCTYPE html><body style='margin:0;height:300px'>\
                   <img style='display:block;position:sticky;top:0' src=/1 width=24 height=12>",
        );
        page.end();
        page.run(std::time::Duration::from_secs(3));
        let window = Window {
            width: 128,
            height: 64,
            top: 100.0,
            scale: 2.0,
            fixed: true,
            stuck: true,
            color: true,
        };
        let mut painter = Painter::new();
        let strip = Window {
            stuck: false,
            ..window
        };
        page.paint_window(&mut painter, strip, 128 * 64 * 3)
            .unwrap();
        assert!(pictures(&mut page.vm).made.is_empty());
        let pixels = page
            .paint_window(&mut painter, window, 128 * 64 * 3)
            .unwrap();
        assert_eq!(&pixels.data[..3], &[1, 1, 1]);
        assert!(pictures(&mut page.vm).made.keys().any(|k| k.1 == [48, 24]));
    }

    #[test]
    fn pictures_that_are_not_seen_go_when_memory_is_short_and_come_back_when_they_are() {
        let options = crate::Options {
            width: 536,
            height: 635,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..crate::Options::default()
        };
        let net = Shelf::default();
        let mut p = crate::LivePage::new("https://a.test/", options, Box::new(net));
        p.set_decoder(Box::new(Numbers));
        let img = |n: usize| format!("<img src=/{n} style='display:block;width:536px'>");
        let all: String = (0..9).map(img).collect();
        p.read(&format!("<!DOCTYPE html><body style='margin:0'>{all}"));
        p.end();
        let long = std::time::Duration::from_millis(100);
        // Whether the picture at the top of this screen is shown in the end.
        let look = |p: &mut crate::LivePage, top: f32| {
            (0..20).any(|_| {
                p.run(long);
                let mut s = p.scene().unwrap();
                p.develop(&mut s, top, top + 635.0);
                let mut images = s.items.iter().filter_map(|i| match i {
                    Item::Image { image, to, .. } => Some((image, to)),
                    _ => None,
                });
                images.any(|(i, to)| {
                    to.at[1] <= top && top < to.at[1] + to.size[1] && !i.rgba.is_empty()
                })
            })
        };
        assert!(look(&mut p, 0.0));
        assert!(look(&mut p, 1600.0));
        let before = p.picture_bytes();
        p.give_back();
        assert!(p.picture_bytes() < before, "{before}");
        // What is in front has not gone.
        assert!(look(&mut p, 1600.0));
        assert!(look(&mut p, 0.0));
        p.stop_for_memory();
        assert_eq!(p.news(), [crate::Cut::OffForMemory]);
        assert!(p.eval("1").is_err());
        assert!(look(&mut p, 1600.0));
    }

    #[test]
    fn a_script_that_waited_for_its_picture_can_draw_it() {
        let options = crate::Options {
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..crate::Options::default()
        };
        let mut p = crate::LivePage::new("https://a.test/", options, Box::new(Shelf::default()));
        p.set_decoder(Box::new(Numbers));
        p.read("<!DOCTYPE html><canvas id=c width=9 height=9></canvas>");
        p.end();
        p.eval(
            "said = [];
            const x = document.getElementById('c').getContext('2d');
            const draws = (n, next) => {
                const i = new Image(), early = [];
                i.onload = () => {
                    x.clearRect(0, 0, 9, 9);
                    x.drawImage(i, 0, 0, 9, 9);
                    said.push(x.getImageData(4, 4, 1, 1).data[0], i.complete);
                    next?.();
                };
                i.src = '/' + n;
                said.push(i.complete);
                i.decode().then(() => said.push('decoded'));
            };
            // One of an address that is known already is there no sooner.
            draws(7, () => draws(7, () => draws(8)));",
        )
        .unwrap();
        for _ in 0..20 {
            p.run(std::time::Duration::from_millis(100));
        }
        let said = "false,7,true,true,decoded,7,true,false,decoded,8,true,decoded";
        assert_eq!(p.eval("said.join()").as_deref(), Ok(said));
        // One that is to show something else is neither of the two until then.
        p.eval("var i = new Image(); i.src = '/7'").unwrap();
        for _ in 0..20 {
            p.run(std::time::Duration::from_millis(100));
        }
        let draws = "x.clearRect(0, 0, 9, 9); x.drawImage(i, 0, 0, 9, 9);
            [x.getImageData(4, 4, 1, 1).data[0], x.createPattern(i, '') === null].join()";
        assert_eq!(p.eval(draws).as_deref(), Ok("7,false"));
        let other = format!("i.src = '/9'; {draws}");
        assert_eq!(p.eval(&other).as_deref(), Ok("0,true"));
    }

    #[test]
    fn a_long_page_of_large_pictures_shows_each_and_keeps_few_of_them() {
        let options = crate::Options {
            width: 536,
            height: 635,
            scale: 2.0,
            grey: 4,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..crate::Options::default()
        };
        let net = Shelf::default();
        let asked = net.asked.clone();
        let mut p = crate::LivePage::new("https://a.test/", options, Box::new(net));
        p.set_decoder(Box::new(Numbers));
        let img = |n: usize| format!("<img src=/{n} style='display:block;width:536px'>");
        let all: String = (0..200).map(img).collect();
        p.read(&format!("<!DOCTYPE html><body style='margin:0'>{all}"));
        p.end();
        let mut most = 0;
        let long = std::time::Duration::from_millis(100);
        // The whole height is known once the fake network has delivered
        // the dimensions of all 200 pictures. A single slice can stop early.
        assert_eq!(
            p.run(std::time::Duration::from_secs(5)),
            crate::Status::Idle
        );
        // Down over all of it and back to where it began.
        for top in (0..160).chain([80, 0]).map(|n| n as f32 * 1000.0) {
            let mut is_shown = false;
            for _ in 0..9 {
                p.run(long);
                let mut s = p.scene().expect("a page");
                assert_eq!(s.size[1], 160_000.0);
                p.develop(&mut s, top, top + 635.0);
                most = most.max(p.picture_bytes());
                if p.pictures().1 == 0 {
                    let seen = s.items.iter().enumerate().filter_map(|(n, i)| match i {
                        Item::Image { image, .. } if !image.rgba.is_empty() => Some((n, image)),
                        _ => None,
                    });
                    let numbers: Vec<_> = seen.map(|(_, i)| usize::from(i.rgba[0])).collect();
                    let (first, last) = (top as usize / 800, (top as usize + 634) / 800);
                    assert_eq!(numbers, (first..=last).collect::<Vec<_>>(), "{top}");
                    is_shown = true;
                    break;
                }
            }
            assert!(is_shown, "{top}");
        }
        println!("{} MB at most, asked {} times", most >> 20, asked.get());
        assert!(most < 30 << 20, "{most}");
        // Each when it is seen, and the first ones early.
        assert!(asked.get() < 500, "{}", asked.get());
    }

    /// A page of pictures with helpers that decode so, and what tells when one
    /// of them is done.
    fn helped(html: &str, decode: Decode) -> (crate::LivePage, std::sync::mpsc::Receiver<()>) {
        let (tell, told) = std::sync::mpsc::channel();
        let means = Means {
            helpers: 2,
            decode,
            moves: |_, _, _| None,
            wake: Arc::new(move || _ = tell.send(())),
            files: FILES,
            kept: PIXELS,
            most: MOST,
        };
        (helped_by(html, means), told)
    }
    fn helped_by(html: &str, means: Means) -> crate::LivePage {
        let options = crate::Options {
            width: 536,
            height: 635,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..crate::Options::default()
        };
        let mut p = crate::LivePage::new("https://a.test/", options, Box::<Shelf>::default());
        p.set_decoder(Box::new(Numbers));
        p.set_picture_means(means);
        p.read(&format!("<!DOCTYPE html><body style='margin:0'>{html}"));
        p.end();
        p.run(std::time::Duration::from_millis(500));
        p
    }
    fn number(file: &[u8], need: [u32; 2], greys: bool) -> Option<Loose> {
        let i = Numbers.decode("", Some(file), need, greys)?;
        Some(Loose {
            size: i.size,
            rgba: i.rgba.to_vec(),
        })
    }
    /// The first byte of each picture that has its pixels.
    fn numbers(s: &Scene) -> Vec<u8> {
        let all = s.items.iter().filter_map(Item::picture);
        all.filter_map(|(i, _)| i.rgba.first().copied()).collect()
    }
    /// Counts up to three, and is done.
    struct Counts(u8);
    impl kobo_paint::scene::Frames for Counts {
        fn next(&mut self) -> Option<(Loose, std::time::Duration)> {
            self.0 += 1;
            let picture = Loose {
                size: [1, 1],
                rgba: vec![self.0; 4],
            };
            (self.0 < 4).then_some((picture, std::time::Duration::from_secs(5)))
        }
        fn bytes(&self) -> usize {
            1
        }
        fn place(&self) -> Place {
            (1, self.0.into())
        }
        fn go_to(&mut self, place: Place) {
            self.0 = place.1 as u8 - 1;
        }
    }
    fn counting(html: &str) -> crate::LivePage {
        let means = Means {
            helpers: 1,
            decode: |_, _, _| {
                Some(Loose {
                    size: [1, 1],
                    rgba: vec![1; 4],
                })
            },
            moves: |_, _, _| Some(Box::new(Counts(0))),
            wake: Arc::new(|| ()),
            files: FILES,
            kept: PIXELS,
            most: MOST,
        };
        let mut p = helped_by(html, means);
        // Those of backgrounds are only sent for with the first scene.
        p.scene();
        p.run(std::time::Duration::from_millis(500));
        p
    }
    /// What a page shows so many seconds after `start`.
    fn shows(p: &mut crate::LivePage, start: std::time::Instant, seconds: u64) -> Vec<u8> {
        let now = start + std::time::Duration::from_secs(seconds);
        let mut scene = p.scene().unwrap();
        for _ in 0..40 {
            p.develop_all(&mut scene, 0.0, 600.0);
            p.play_pictures(now);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        p.develop(&mut scene, 0.0, 600.0);
        numbers(&scene)
    }
    #[test]
    fn styles_hold_a_picture_that_moves_and_let_it_go_on_for_one_element_alone() {
        let mut p = counting(
            "<style>img{width:9px;height:9px}</style><img id=a src=/200><img id=b src=/200>\
             <div id=c style='width:9px;height:9px;background:url(/200);image-animation:running'>\
             </div><p style='image-animation:paused'><img src=/200></p>",
        );
        let start = std::time::Instant::now();
        let mut at = |script: &str, seconds: u64| {
            p.eval(script).expect("a script that is right");
            shows(&mut p, start, seconds)
        };
        // What is behind a box comes first: c, a, b and the last one.
        // One that is held before it begins does not.
        assert_eq!(at("", 1), [1, 1, 1, 1]);
        assert_eq!(at("", 7), [2, 2, 2, 1]);
        // It stays where it is while the others go on, however long that is.
        assert_eq!(at("a.style.imageAnimation = 'paused'", 8), [2, 2, 2, 1]);
        assert_eq!(at("", 14), [3, 2, 3, 1]);
        // From there it goes on by itself.
        assert_eq!(at("a.style.imageAnimation = 'running'", 15), [3, 2, 3, 1]);
        assert_eq!(at("", 21), [3, 3, 3, 1]);
        assert_eq!(at("b.style.imageAnimation = 'stopped'", 22), [3, 3, 1, 1]);
        // Held again after that, it is still the first one.
        assert_eq!(at("b.style.imageAnimation = 'paused'", 23), [3, 3, 1, 1]);
        // As usual is as all others that are.
        assert_eq!(at("b.style.imageAnimation = ''", 24), [3, 3, 3, 1]);
    }
    #[test]
    fn a_picture_that_was_taken_out_of_the_page_begins_anew_and_an_invisible_one_does_not() {
        let mut p = counting("<img id=a src=/200 style='image-animation:running'>");
        let start = std::time::Instant::now();
        let mut at = |script: &str, seconds: u64| {
            p.eval(script).expect("a script that is right");
            shows(&mut p, start, seconds)
        };
        assert_eq!((at("", 1), at("", 7)), (vec![1], vec![2]));
        assert_eq!(at("a.style.visibility = 'hidden'", 8), []);
        assert_eq!(at("a.style = 'image-animation:paused'", 9), [2]);
        assert_eq!(at("a.style.display = 'none'", 10), []);
        assert_eq!(at("a.style.display = ''", 11), [1]);
    }
    #[test]
    fn a_picture_that_is_held_has_as_much_time_left_when_it_goes_on() {
        let mut p = counting(
            "<style>img{width:9px;height:9px}</style><img id=a src=/200>\
             <img id=b style='image-animation:running' src=/200>",
        );
        let start = std::time::Instant::now();
        let mut at = |script: &str, seconds: u64| {
            p.eval(script).expect("a script that is right");
            shows(&mut p, start, seconds)
        };
        // Each is shown for five seconds: the second one from 6 to 11.
        assert_eq!((at("", 1), at("", 7)), (vec![1, 1], vec![2, 2]));
        // One that was as all others are, and one that was not.
        let hold = "a.style.imageAnimation = b.style.imageAnimation = 'paused'";
        assert_eq!(at(hold, 10), [2, 2]);
        assert_eq!(at("", 30), [2, 2]);
        let go = "a.style.imageAnimation = b.style.imageAnimation = 'running'";
        assert_eq!(at(go, 40), [2, 2]);
        assert_eq!(at("", 42), [3, 3]);
    }
    #[test]
    fn a_picture_goes_on_from_where_it_is_when_it_is_shown_in_another_size() {
        let mut p = counting("<img id=a src=/200 style='width:9px;height:9px'>");
        let start = std::time::Instant::now();
        let mut at = |script: &str, seconds: u64| {
            p.eval(script).expect("a script that is right");
            shows(&mut p, start, seconds)
        };
        assert_eq!(at("a.style.imageAnimation = 'running'", 1), [1]);
        assert_eq!(at("", 7), [2]);
        assert_eq!(at("a.style.width = '20px'", 9), [2]);
        // It is not shown for longer because of that.
        assert_eq!(at("", 12), [3]);
        // The one of the first size has not come as far.
        assert_eq!(at("a.style.width = '9px'", 13), [3]);
        assert_eq!(at("a.style.imageAnimation = 'paused'", 14), [3]);
        assert_eq!(at("a.style.width = '30px'", 15), [3]);
    }
    #[test]
    fn a_picture_goes_on_from_where_it_was_when_its_pixels_were_let_go_of() {
        for how in ["running", "paused"] {
            let mut p = counting("<img id=a src=/200 style='image-animation:running'>");
            let start = std::time::Instant::now();
            shows(&mut p, start, 1);
            assert_eq!(shows(&mut p, start, 7), [2]);
            p.eval(&format!("a.style.imageAnimation = '{how}'"))
                .unwrap();
            assert_eq!(shows(&mut p, start, 8), [2]);
            p.eval("a.style.visibility = 'hidden'").unwrap();
            assert_eq!(shows(&mut p, start, 9), []);
            p.give_back();
            shows(&mut p, start, 9);
            p.eval("a.style.visibility = ''").unwrap();
            // Its file is sent for again.
            shows(&mut p, start, 10);
            p.run(std::time::Duration::from_millis(500));
            assert_eq!(shows(&mut p, start, 10), [2], "{how}");
        }
    }
    #[test]
    fn a_picture_with_room_between_its_copies_moves_as_others_do() {
        let spaced = "background:url(/200) 0 0/9px 9px space";
        let border = "border:9px solid;border-image:url(/200) 300 space";
        for look in [spaced, border] {
            let mut p = counting(&format!(
                "<div id=a style='width:31px;height:31px;image-animation:running;{look}'></div>"
            ));
            let scene = p.scene().unwrap();
            let is_spaced = |i: &Item| matches!(i, Item::Tiles { .. }) && i.picture().is_some();
            assert!(scene.items.iter().any(is_spaced), "{look}");
            let start = std::time::Instant::now();
            let mut at = |seconds: u64| {
                let mut all = shows(&mut p, start, seconds);
                all.dedup();
                all
            };
            assert_eq!(
                (at(1), at(7), at(12)),
                (vec![1], vec![2], vec![3]),
                "{look}"
            );
            p.eval("a.style.imageAnimation = 'stopped'").unwrap();
            let mut all = shows(&mut p, start, 13);
            all.dedup();
            assert_eq!(all, [1], "{look}");
        }
    }
    #[test]
    fn the_picture_behind_a_page_moves_as_its_outermost_element_says() {
        for (styles, want) in [
            ("body{image-animation:paused}", 2),
            ("html{image-animation:paused}", 1),
            (
                "html{image-animation:paused}body{image-animation:normal}",
                1,
            ),
        ] {
            let mut p = counting(&format!(
                "<style>body{{background:url(/200)}}{styles}</style>"
            ));
            let start = std::time::Instant::now();
            shows(&mut p, start, 1);
            assert_eq!(shows(&mut p, start, 7), [want], "{styles}");
        }
    }
    #[test]
    fn a_picture_that_moves_shows_its_others_when_it_is_time_for_them() {
        use std::time::{Duration, Instant};
        let mut p = counting("<img src=/200>");
        let start = Instant::now();
        let mut scene = p.scene().unwrap();
        p.develop_all(&mut scene, 0.0, 600.0);
        // What it shows once `count` of them are due, and whether that is all.
        let mut at = |count: u32| {
            let mut is_over = false;
            for _ in 0..200 {
                let now = start + Duration::from_secs(5) * count + Duration::from_millis(900);
                is_over |= !p.play_pictures(now).over.is_empty();
                std::thread::sleep(Duration::from_millis(2));
            }
            p.develop(&mut scene, 0.0, 600.0);
            (numbers(&scene), is_over)
        };
        assert_eq!(at(0), (vec![1], false));
        assert_eq!(at(1), (vec![2], false));
        assert_eq!(at(3), (vec![3], true));
        assert_eq!(at(9), (vec![3], false));
    }
    const THREE: &str = "<style>img { display: block; width: 100px }</style>
        <img src=/1><img src=/2><img src=/3><p id=p>Words";
    const LONG: std::time::Duration = std::time::Duration::from_secs(20);

    #[test]
    fn a_picture_that_another_thread_decodes_is_there_on_a_later_screen() {
        let (mut p, told) = helped(THREE, |file, need, greys| {
            // The page is not kept from anything by one that takes long.
            std::thread::sleep(std::time::Duration::from_millis(150));
            number(file, need, greys)
        });
        let mut s = p.scene().expect("a page");
        p.develop(&mut s, 0.0, 635.0);
        assert_eq!(numbers(&s), []);
        assert_eq!(p.developed().1, 3);
        assert!(p.awaits_pictures());
        (0..3).for_each(|_| told.recv_timeout(LONG).expect("it is told"));
        assert_eq!(p.developed(), (true, 0));
        assert!(!p.awaits_pictures());
        p.develop(&mut s, 0.0, 635.0);
        assert_eq!(numbers(&s), [1, 2, 3]);
        assert_eq!(p.developed(), (false, 0));
        // It is the scene that it was, though it has its pixels now.
        let again = p.scene().expect("a page");
        assert!(*again != *s && is_same(&again, &s));
        p.eval("p.textContent = 'Others'").expect("a change");
        assert!(!is_same(&p.scene().expect("a page"), &s));
    }
    #[test]
    fn whoever_wants_all_of_a_screen_waits_for_the_other_threads() {
        let (mut p, _told) = helped(THREE, number);
        let mut s = p.scene().expect("a page");
        p.develop_all(&mut s, 0.0, 635.0);
        assert_eq!(numbers(&s), [1, 2, 3]);
    }
    #[test]
    fn a_picture_that_a_decoder_stumbles_over_is_broken_and_the_page_goes_on() {
        let (mut p, _told) = helped(THREE, |file, need, greys| {
            assert!(file[29] != 2, "a file that no decoder was made for");
            number(file, need, greys)
        });
        let mut s = p.scene().expect("a page");
        p.develop_all(&mut s, 0.0, 635.0);
        assert_eq!(numbers(&s), [1, 3]);
        // Words may stand for it now, so the page has something new.
        assert!(p.pictures().0);
        assert_eq!(p.eval("1 + 1").as_deref(), Ok("2"));
    }
    #[test]
    fn pictures_that_nobody_waits_for_any_more_are_not_decoded() {
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let img = |n: usize| format!("<img src=/{n} style='display:block;width:536px'>");
        let all: String = (0..12).map(img).collect();
        let (mut p, _told) = helped(&all, |file, need, greys| {
            MADE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(60));
            number(file, need, greys)
        });
        let mut s = p.scene().expect("a page");
        // Somebody goes down fast, and only sees where the way ends.
        for top in 0..12 {
            p.develop(&mut s, top as f32 * 800.0, top as f32 * 800.0 + 635.0);
        }
        p.develop_all(&mut s, 8800.0, 9435.0);
        assert_eq!(numbers(&s), [11]);
        let made = MADE.load(std::sync::atomic::Ordering::SeqCst);
        assert!(made < 9, "{made}");
    }

    /// Refuses every picture, as one that would take too much.
    struct Refuses;
    impl Decoder for Refuses {
        fn decode(&mut self, _: &str, _: Option<&[u8]>, _: [u32; 2], _: bool) -> Option<Image> {
            None
        }
    }
    #[test]
    fn words_stand_for_a_picture_that_cannot_be_shown_though_its_size_is_known() {
        let options = crate::Options {
            // The page is as high as its window at least.
            height: 100,
            book: Some(Rc::new(kobo_paint::FontBook::new())),
            ..crate::Options::default()
        };
        let mut p = crate::LivePage::new("https://a.test/", options, Box::<Shelf>::default());
        p.set_decoder(Box::new(Refuses));
        p.read(
            "<!DOCTYPE html><body style='margin:0'>
             <img src=/1 width=200 height=100 alt='a table of bridges' style='display:block'>
             <img src=/2 width=200 height=100 style='display:block'>",
        );
        p.end();
        p.run(std::time::Duration::from_millis(100));
        let mut s = p.scene().expect("a page");
        let texts = |s: &Scene| {
            let is_text = |i: &&Item| matches!(i, Item::Text(_));
            s.items.iter().filter(is_text).count()
        };
        assert_eq!(texts(&s), 0);
        p.pictures();
        p.develop(&mut s, 0.0, 600.0);
        // Whoever shows the page hears that there is something else to see.
        assert!(p.pictures().0);
        let mut s = p.scene().expect("a page");
        assert!(texts(&s) > 0);
        assert_eq!(s.size[1], 200.0);
        p.develop(&mut s, 0.0, 600.0);
        assert!(!p.pictures().0);
        // For a script nothing has changed.
        let size = "let i = document.images[0]; i.complete + ' ' + i.naturalWidth";
        assert_eq!(p.eval(size).as_deref(), Ok("true 1072"));
    }

    #[test]
    fn a_picture_larger_than_all_the_room_is_decoded_smaller() {
        assert_eq!(within([100, 50], 5000), [100, 50]);
        for size in [[8000, 6000], [1, 90_000_000], [60_000, 3], [1072, 21_000]] {
            let [w, h] = within(size, MOST / 2);
            assert!(
                w * h <= (MOST / 2) as u32 && w > 0 && h > 0,
                "{size:?} {w} {h}"
            );
        }
        let [w, h] = within([8000, 6000], 1 << 20);
        assert!((w * 3).abs_diff(h * 4) < 8 && w > 1100, "{w} {h}");
    }

    #[test]
    fn a_drawing_without_any_size_is_seen_through_a_window_of_that_size() {
        let of = |file: &str| {
            let art = read(file.as_bytes()).expect("a drawing");
            art.drawing([30.0, 20.5]).expect("a drawing").to_string()
        };
        assert_eq!(
            of("<?xml version='1.0'?><svg xmlns='x' width='100%' height = \"50%\" id='a>b'><g/></svg>"),
            "<?xml version='1.0'?><svg width=\"30\" height=\"20.5\" xmlns='x' id='a>b'><g/></svg>"
        );
        for whole in [
            "<svg xmlns='x' viewBox='0 0 9 9'></svg>",
            "<svg xmlns='x' width='5' height='5'></svg>",
        ] {
            assert_eq!(of(whole), whole);
        }
    }
    #[test]
    fn colors_in_newer_words_are_told_in_older_ones_to_who_paints_a_drawing() {
        let of = |t: &str| in_old_words(t).into_owned();
        assert_eq!(
            of("<rect style='fill:#baac9a;fill: color(display-p3 .7306 .6758 .6028);x:1'/>"),
            "<rect style='fill:#baac9a;fill: #bdac97;x:1'/>"
        );
        assert_eq!(
            of("<a fill=\"hwb(120 0% 0%)\" stroke='oklch(1 0 0 / 40%)'>"),
            "<a fill=\"#00ff00\" stroke='rgba(255, 255, 255, 0.400)'>"
        );
        // Neither words that are read nor what is no color.
        for same in [
            "<text>lab(1 2 3)</text>",
            "<a style='fill:lab(oops)'>",
            "a:color(",
        ] {
            assert_eq!(of(same), same);
        }
    }
    #[test]
    fn a_drawing_has_the_color_behind_it_that_its_first_tag_names() {
        let of = |t: &str| on_its_ground(t).into_owned();
        let shape = |t: &str| {
            let all = of(t);
            let from = all.find("<rect ").expect("a shape of that color");
            let end = from + all[from..].find("/>").unwrap() + 2;
            let rest = [&all[..from], &all[end..]].concat();
            let same = rest.replace("-was-background-color", "background-color");
            assert_eq!(same, t, "nothing else changes");
            // Who paints it has a name for that color too.
            assert!(!rest
                .replace("-was-background-color", "")
                .contains("background-color"));
            all[from..end].to_string()
        };
        let whole = shape("<?xml?><svg style='background: green' width='9'><g/></svg>");
        assert!(whole.contains("width=\"100%\" height=\"100%\""), "{whole}");
        assert!(whole.contains("fill:#008000;fill-opacity:1.000"), "{whole}");

        // The box may have another shape than what is drawn in it.
        let wide = shape(
            "<svg viewBox='10,20 4 2' style='top:0;background-color:rgba(0, 0, 255, 0.5)'>\
             <g/></svg>",
        );
        let place = "x=\"-190\" y=\"-180\" width=\"404\" height=\"402\"";
        assert!(wide.contains(place), "{wide}");
        assert!(wide.contains("fill:#0000ff;fill-opacity:0.50"), "{wide}");
        // One that is fitted into a line leaves most of that line beside it.
        let long = shape(
            "<svg width='1000' height='1px' viewBox='0 0 1 1' style='background:red'><g/></svg>",
        );
        assert!(
            long.contains("x=\"-1000\"") && long.contains("width=\"2001\""),
            "{long}"
        );

        // Of more than one the same counts as on a page.
        for (style, fill) in [
            (
                "background-color:green!important;background-color:red",
                "#008000",
            ),
            ("background:none;background-color:green", "#008000"),
            ("background:green;background:new 0 0 9 9", "#008000"),
            ("color:red;background-color:currentColor", "#ff0000"),
            ("background:currentColor", "#000000"),
        ] {
            let svg = shape(&format!("<svg style='{style}'><g/></svg>"));
            assert!(svg.contains(&format!("fill:{fill};")), "{style}: {svg}");
        }
        let blue = shape("<svg color='blue' style='background:currentcolor'><g/></svg>");
        assert!(blue.contains("fill:#0000ff;"), "{blue}");

        for same in [
            "<svg style='background:red;background:none'><g/></svg>",
            // Nobody has looked at that rule yet.
            "<svg style='background:currentColor'><style>svg{color:red}</style></svg>",
            "<svg style='background:red'><style>rect ~ rect{fill:blue}</style><rect/></svg>",
            "<svg width='9'><g style='background:red'/></svg>",
            // What a drawing program writes, which is no color.
            "<svg style='enable-background:new 0 0 9 9;background:new 0 0 9 9'><g/></svg>",
            "<svg style='background:transparent'><g/></svg>",
            "<svg style='background:red'/>",
            // One more shape would change which of them is the first.
            "<svg style='background:red'><style>rect:first-child{fill:blue}</style></svg>",
            // Or paint over it, whatever it says itself.
            "<svg style='background:red'><style>rect{fill:blue ! important}</style></svg>",
            "<svg style='background:red",
            "no drawing",
        ] {
            assert_eq!(of(same), same);
        }
    }
    #[test]
    fn a_drawing_that_tells_both_its_sides_is_still_a_drawing() {
        let file = br#" <svg height="18" viewBox="4 4 188 188" width="36"><path/></svg>"#;
        let Some(Art::Drawing { size, ratio, .. }) = read(file) else {
            panic!("no drawing");
        };
        assert_eq!((size, ratio), ([Some(36.0), Some(18.0)], Some(2.0)));
        // Also where its view has no room, and nothing in it is seen.
        let file = br#"<svg width="200" height="100" viewBox="0 0 0 100"><path/></svg>"#;
        let Some(Art::Drawing { size, ratio, svg }) = read(file) else {
            panic!("no drawing");
        };
        assert_eq!((size, ratio), ([Some(200.0), Some(100.0)], Some(2.0)));
        assert!(!svg.contains("path"));
    }
}

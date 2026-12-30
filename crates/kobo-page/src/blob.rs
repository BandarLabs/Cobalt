//! `Blob`, `File`, `FileList` and `FileReader`, and the `blob:` addresses that
//! stand for them.

use crate::cloning::{Cloner, Packed};
use crate::conv;
use crate::encoding::base64;
use crate::error::{dom_error, exception};
use crate::event::{dispatch, trusted, Target, EVENT_TARGET, PROGRESS_EVENT, QUIET};
use crate::handler::on;
use crate::idl::{illegal_this, need, op, ro, Interface, Method, INTERFACE};
use crate::page::{page, Page, Part};
use crate::windows::{for_owner, Origin};
use encoding_rs::{Encoding, UTF_8};
use kobo_dom::Text;
use kobo_js::atom::Atom;
use kobo_js::data::{HostData, Kind};
use kobo_js::shape::attr;
use kobo_js::vm::HostClass;
use kobo_js::vm::Prop;
use kobo_js::{Call, Marker, Obj, RealmId, Res, Value, Vm};
use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

/// Part of some bytes that nobody changes any more, so that a slice of a large
/// file takes no memory.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Bytes {
    all: Arc<Vec<u8>>,
    from: usize,
    to: usize,
}
impl Bytes {
    /// Roughly how many bytes it takes, with those who share them each taking
    /// a part.
    pub fn weigh(&self) -> usize {
        self.all.len() / Arc::strong_count(&self.all)
    }
    pub fn new(all: Vec<u8>) -> Bytes {
        Bytes {
            from: 0,
            to: all.len(),
            all: Arc::new(all),
        }
    }
    /// The same bytes as somebody else has.
    pub fn shared(all: Arc<Vec<u8>>) -> Bytes {
        Bytes {
            from: 0,
            to: all.len(),
            all,
        }
    }
    /// All of them for somebody else, without a copy if this is all there is.
    pub fn share(&self) -> Arc<Vec<u8>> {
        if self.len() == self.all.len() {
            return Arc::clone(&self.all);
        }
        Arc::new(self.get().to_vec())
    }
    pub fn get(&self) -> &[u8] {
        &self.all[self.from..self.to]
    }
    pub fn len(&self) -> usize {
        self.to - self.from
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
#[derive(Clone)]
pub struct Blob {
    pub data: Bytes,
    pub kind: String,
    /// The name and the time it was last changed, for a `File`.
    pub file: Option<(Text, f64)>,
}
impl HostData for Blob {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn weigh(&self) -> usize {
        150 + self.data.weigh()
    }
}

pub static BLOB: Interface = Interface {
    name: "Blob",
    make: Some((0, |vm, c| {
        let parts = c.arg(vm, 0);
        let data = if parts.is_undefined() {
            Pieces::default()
        } else {
            pieces(vm, parts)?
        };
        let options = c.arg(vm, 1);
        let (data, kind) = finish(vm, data, options)?;
        let file = None;
        crate::idl::construct(vm, c, &BLOB, Blob { data, kind, file })
    })),
    attrs: &[
        ro("size", |vm, c| {
            Ok(Value::from_usize(this(vm, c)?.data.len()))
        }),
        ro("type", |vm, c| {
            let kind = this(vm, c)?.kind.clone();
            Ok(vm.new_str(&kind))
        }),
    ],
    methods: &[
        op("slice", 0, |vm, c| for_owner(vm, c, slice)),
        op("stream", 0, |vm, c| {
            let b = this(vm, c)?.data.get().to_vec();
            Ok(crate::streams::from_bytes(vm, b)?.into())
        }),
        op("text", 0, whole).with(0),
        op("arrayBuffer", 0, whole).with(1),
        op("textStream", 0, |vm, c| {
            let b = this(vm, c)?.data.get().to_vec();
            let t = UTF_8.decode_with_bom_removal(&b).0;
            crate::streams::from_text(vm, &t).map(Value::from)
        }),
        op("bytes", 0, whole).with(2),
    ],
    ..INTERFACE
};
pub static FILE: Interface = Interface {
    name: "File",
    parent: Some(&BLOB),
    make: Some((2, make_file)),
    attrs: &[
        ro("name", |vm, c| {
            let (name, _) = file(vm, c)?;
            Ok(conv::value(vm, &name))
        }),
        ro("lastModified", |vm, c| Ok(Value::num(file(vm, c)?.1))),
        ro("webkitRelativePath", |vm, c| {
            file(vm, c)?;
            Ok(vm.new_str(""))
        }),
    ],
    ..INTERFACE
};
pub static FILE_LIST: Interface = Interface {
    name: "FileList",
    attrs: &[ro("length", |vm, c| {
        Ok(Value::from_usize(files(vm, c.this)?.len()))
    })],
    methods: &[op("item", 1, |vm, c| {
        files(vm, c.this)?;
        need(vm, c, 1)?;
        let i = c.arg(vm, 0);
        let i = conv::unsigned_long(vm, i)?;
        let f = files(vm, c.this)?.get(i as usize).copied();
        Ok(f.map_or(Value::NULL, Value::from))
    })],
    later: Some(crate::lists::iterable_values),
    ..INTERFACE
};

fn blob(vm: &mut Vm, v: Value) -> Option<&Blob> {
    vm.host_data::<Blob>(v)
}
fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a Blob> {
    if blob(vm, c.this).is_none() {
        return illegal_this(vm);
    }
    Ok(blob(vm, c.this).expect("just looked"))
}
fn file(vm: &mut Vm, c: &Call) -> Res<(Text, f64)> {
    match this(vm, c)?.file.clone() {
        Some(f) => Ok(f),
        None => illegal_this(vm),
    }
}
/// The bytes and the type of a `Blob` or `File`, `None` for anything else.
pub fn contents(vm: &mut Vm, v: Value) -> Option<Blob> {
    blob(vm, v).cloned()
}
pub fn new_blob(vm: &mut Vm, data: Vec<u8>, kind: String) -> Obj {
    let b = Blob {
        data: Bytes::new(data),
        kind,
        file: None,
    };
    crate::idl::new_object(vm, &BLOB, b)
}
/// A `File`; `modified` is in milliseconds since 1970.
pub fn new_file(vm: &mut Vm, b: Blob, name: Text, modified: f64) -> Obj {
    let file = Some((name, modified));
    crate::idl::new_object(vm, &FILE, Blob { file, ..b })
}

// ---- Making them ----

enum Piece {
    Bytes(Vec<u8>),
    Blob(Bytes),
    Text(String),
}
type Pieces = Vec<Piece>;

fn pieces(vm: &mut Vm, v: Value) -> Res<Pieces> {
    let mut out = Vec::new();
    conv::each(vm, v, |vm, v| {
        if let Some(b) = blob(vm, v) {
            out.push(Piece::Blob(b.data.clone()));
        } else if let Some(b) = v.as_object().and_then(|o| vm.buffer_bytes(o)) {
            out.push(Piece::Bytes(b.to_vec()));
        } else {
            out.push(Piece::Text(conv::text(vm, v)?.to_str()));
        }
        Ok(())
    })?;
    Ok(out)
}
/// A type may only have characters that are seen on a keyboard.
fn clean_type(vm: &mut Vm, v: Option<Value>) -> Res<String> {
    let Some(v) = v else {
        return Ok(String::new());
    };
    let t = conv::text(vm, v)?;
    if t.units().any(|u| !(0x20..=0x7e).contains(&u)) {
        return Ok(String::new());
    }
    Ok(t.to_ascii_lower().to_str())
}
fn finish(vm: &mut Vm, pieces: Pieces, options: Value) -> Res<(Bytes, String)> {
    let native = match conv::member(vm, options, "endings")? {
        None => false,
        Some(v) => match &*vm.to_text(v)? {
            "transparent" => false,
            "native" => true,
            s => {
                let why = format!("'{s}' is not a valid value for endings.");
                return Err(vm.type_error(&why));
            }
        },
    };
    let kind = conv::member(vm, options, "type")?;
    let kind = clean_type(vm, kind)?;
    if let [Piece::Blob(b)] = &pieces[..] {
        return Ok((b.clone(), kind));
    }
    let size = pieces.iter().map(|p| match p {
        Piece::Bytes(b) => b.len(),
        Piece::Blob(b) => b.len(),
        Piece::Text(s) => s.len(),
    });
    let size = size.sum();
    vm.reserve(size)?;
    let mut all = Vec::with_capacity(size);
    for p in pieces {
        match p {
            Piece::Bytes(b) => all.extend_from_slice(&b),
            Piece::Blob(b) => all.extend_from_slice(b.get()),
            Piece::Text(s) if native => {
                let s = s.replace("\r\n", "\n").replace('\r', "\n");
                all.extend_from_slice(s.as_bytes());
            }
            Piece::Text(s) => all.extend_from_slice(s.as_bytes()),
        }
    }
    Ok((Bytes::new(all), kind))
}
fn make_file(vm: &mut Vm, c: &Call) -> Res<Value> {
    if c.is_construct() {
        need(vm, c, 2)?;
    }
    let parts = c.arg(vm, 0);
    let data = pieces(vm, parts)?;
    let name = c.arg(vm, 1);
    let name = conv::usv(vm, name)?;
    let options = c.arg(vm, 2);
    let (data, kind) = finish(vm, data, options)?;
    let modified = match conv::member(vm, options, "lastModified")? {
        // Whole numbers of 64 bits, of which a double holds only some.
        Some(v) => {
            let n = vm.to_number(v)?;
            if n.is_finite() {
                n.trunc() + 0.0
            } else {
                0.0
            }
        }
        None => (vm.clock)().floor(),
    };
    let file = Some((name, modified));
    crate::idl::construct(vm, c, &FILE, Blob { data, kind, file })
}
/// What a `blob:` address stands for, and who has given it out.
#[derive(Clone)]
pub struct Given {
    pub data: Bytes,
    pub kind: String,
    /// The window or worker with which the address ends.
    pub by: RealmId,
    /// Under which name that one keeps things. Only those who keep theirs under
    /// the same one find anything at the address, so that nobody is known again
    /// by it from one site to the next.
    pub place: String,
}
/// Under which name the addresses that a window or worker gives out are known.
pub fn place_of(p: &Page, r: RealmId) -> String {
    let own = match p.origin_of(r) {
        Some(Origin::Opaque(n)) => format!("null:{n}"),
        _ => crate::asker::origin(p, r),
    };
    crate::asker::kept_for(p, r, own)
}
/// The site in front of whoever keeps things under a name.
fn site_in(place: &str) -> String {
    match place.split_once('^') {
        Some((_, site)) if !site.is_empty() => site.into(),
        _ => crate::cookies::Owner::at(place).map_or_else(|| place.into(), |o| o.site()),
    }
}
/// Whether an address stands for a blob that was made below another site than
/// the one in front of a window. Whoever opens a window with it from there is
/// not known to that window.
pub fn is_from_elsewhere(p: &Page, r: RealmId, url: &str) -> bool {
    if !url.starts_with("blob:") {
        return false;
    }
    let url = url.split('#').next().unwrap_or(url);
    let wire = p.wire.borrow();
    let given = wire.blobs.get(url);
    given.is_some_and(|g| site_in(&g.place) != site_in(&place_of(p, r)))
}
/// The addresses that a window or worker has given out end with it.
pub fn window_gone(p: &mut Page, r: RealmId) {
    let mut gone = Vec::new();
    p.wire.borrow_mut().blobs.retain(|url, g| {
        if g.by == r {
            gone.push(url.clone());
        }
        g.by != r
    });
    if !gone.is_empty() {
        crate::csp::forget_blobs(p, &gone);
    }
}
/// Keeps what a `blob:` address stands for now.
pub fn hold(vm: &mut Vm, url: &mut crate::url::Url) {
    if url.scheme == "blob" {
        let p = page(vm);
        let place = place_of(p, p.realm);
        let wire = p.wire.borrow();
        let given = wire.blobs.get(&url.without_fragment());
        let given = given.filter(|g| g.place == place);
        url.blob = given.map(|g| (g.data.clone(), g.kind.clone()));
    }
}
/// `[Clamp] long long`, counted from the end when less than zero.
fn place(vm: &mut Vm, v: Value, size: usize, missing: usize) -> Res<usize> {
    if v.is_undefined() {
        return Ok(missing);
    }
    let n = vm.to_number(v)?;
    let n = if n.is_nan() { 0.0 } else { n.round_ties_even() };
    let n = if n < 0.0 { size as f64 + n } else { n };
    Ok(n.clamp(0.0, size as f64) as usize)
}
fn slice(vm: &mut Vm, c: &Call) -> Res<Value> {
    let data = this(vm, c)?.data.clone();
    let size = data.len();
    let (from, to) = (c.arg(vm, 0), c.arg(vm, 1));
    let from = place(vm, from, size, 0)?;
    let to = place(vm, to, size, size)?.max(from);
    let kind = c.arg(vm, 2);
    let kind = clean_type(vm, (!kind.is_undefined()).then_some(kind))?;
    let b = Blob {
        data: Bytes {
            from: data.from + from,
            to: data.from + to,
            all: data.all,
        },
        kind,
        file: None,
    };
    Ok(crate::idl::new_object(vm, &BLOB, b).into())
}
fn whole(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(b) = blob(vm, c.this).map(|b| b.data.clone()) else {
        return crate::streams::illegal_promise(vm);
    };
    vm.reserve(b.len())?;
    let v = match c.data {
        0 => {
            let t = conv::from_utf8(b.get());
            conv::value(vm, &t)
        }
        1 => vm.new_buffer(b.get().to_vec()).into(),
        _ => vm.new_bytes(b.get().to_vec()).into(),
    };
    vm.root(v);
    let p = vm.new_promise();
    vm.root(p.into());
    vm.resolve_promise(p, v);
    Ok(p.into())
}

/// Where a header like `bytes=5-9` begins and ends in so many bytes.
pub fn range(s: &str, size: usize) -> Option<(usize, usize)> {
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let (unit, s) = s.split_once('=')?;
    let (from, to) = s.trim_matches([' ', '\t']).split_once('-')?;
    let (from, to) = (from.trim_end(), to.trim_start());
    if unit.trim_end() != "bytes" || !digits(from) || !digits(to) {
        return None;
    }
    let number = |s: &str| s.parse().unwrap_or(usize::MAX);
    let (from, to) = match (from, to) {
        ("", "") => return None,
        ("", n) => (size.saturating_sub(number(n)), size),
        (from, "") => (number(from), size),
        (from, to) if number(from) > number(to) => return None,
        (from, to) => (number(from), number(to).saturating_add(1).min(size)),
    };
    (from < size || (from == 0 && size == 0)).then_some((from, to))
}

// ---- FileList ----

struct Files {
    lists: HashMap<u32, (Obj, Vec<Obj>)>,
    last: u32,
    class: u16,
}
impl Default for Files {
    fn default() -> Self {
        Files {
            lists: HashMap::new(),
            last: 0,
            class: u16::MAX,
        }
    }
}
impl Part for Files {
    fn weigh(&self) -> usize {
        self.lists.values().map(|l| 100 + l.1.len() * 8).sum()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for (_, files) in self.lists.values() {
            files.iter().for_each(|&f| m.object(f));
        }
    }
    fn swept(&mut self, m: &Marker) {
        self.lists.retain(|_, l| m.has_object(l.0));
    }
}
fn files(vm: &mut Vm, v: Value) -> Res<Vec<Obj>> {
    let kind = v.as_object().map(|o| &vm.heap.head(o).kind);
    if let Some(&Kind::Page { class, id }) = kind {
        let part = page(vm).part::<Files>();
        if let (true, Some(l)) = (part.class == class, part.lists.get(&id)) {
            return Ok(l.1.clone());
        }
    }
    illegal_this(vm)
}
/// The files behind a `FileList`, or `None` for anything else.
pub fn files_in(vm: &mut Vm, v: Value) -> Option<Vec<Value>> {
    let all = files(vm, v).ok()?;
    Some(all.into_iter().map(Value::from).collect())
}
fn file_at(vm: &mut Vm, _: Obj, id: u32, key: Atom) -> Res<Option<Prop>> {
    let Some(i) = vm.array_index(key) else {
        return Ok(None);
    };
    let list = page(vm).part::<Files>().lists.get(&id);
    let f = list.and_then(|l| l.1.get(i as usize)).copied();
    Ok(f.map(|f| Prop::data(f.into(), attr::E | attr::C)))
}
/// The list an `<input type=file>` shows its files with.
pub fn new_file_list(vm: &mut Vm, files: Vec<Obj>) -> Obj {
    let proto = crate::idl::install(vm, &FILE_LIST);
    let part = page(vm).part::<Files>();
    part.last += 1;
    let (class, id) = (part.class, part.last);
    let o = vm.new_with(proto, Kind::Page { class, id });
    vm.root(o.into());
    page(vm).part::<Files>().lists.insert(id, (o, files));
    o
}

/// Shows other files in a list that a script holds.
pub fn fill_list(vm: &mut Vm, list: Obj, files: Vec<Obj>) {
    if let Kind::Page { class, id } = vm.heap.head(list).kind {
        let part = page(vm).part::<Files>();
        if let (true, Some(l)) = (part.class == class, part.lists.get_mut(&id)) {
            l.1 = files;
        }
    }
}

pub static CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let b = contents(vm, o.into());
        Ok(b.map(|b| {
            let p: Packed = Rc::new(b);
            p
        }))
    },
    unpack: |vm, p| {
        Ok(p.downcast_ref::<Blob>()
            .cloned()
            .map(|b| remake(vm, b).into()))
    },
};
fn remake(vm: &mut Vm, b: Blob) -> Obj {
    let i = if b.file.is_some() { &FILE } else { &BLOB };
    crate::idl::new_object(vm, i, b)
}
pub static LIST_CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let class = page(vm).part::<Files>().class;
        if !matches!(vm.heap.obj(o).kind, Kind::Page { class: c, .. } if c == class) {
            return Ok(None);
        }
        let files = files(vm, o.into())?;
        let all: Vec<Blob> = files
            .into_iter()
            .filter_map(|f| contents(vm, f.into()))
            .collect();
        let p: Packed = Rc::new(all);
        Ok(Some(p))
    },
    unpack: |vm, p| {
        let Some(all) = p.downcast_ref::<Vec<Blob>>().cloned() else {
            return Ok(None);
        };
        let files = all.into_iter().map(|b| remake(vm, b)).collect();
        Ok(Some(new_file_list(vm, files).into()))
    },
};

// ---- Addresses ----

pub const URL_CREATE: Method = op("createObjectURL", 1, |vm, c| {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let Some(b) = contents(vm, v) else {
        return match crate::stream::address(vm, v) {
            Some(url) => Ok(vm.new_str(&url)),
            None => Err(vm.type_error("The value is not of type 'Blob'.")),
        };
    };
    let origin = crate::handler::page_origin(vm);
    let url = format!("blob:{origin}/{}", crate::misc::random_uuid());
    page(vm).charge(300);
    let p = page(vm);
    let given = Given {
        data: b.data,
        kind: b.kind,
        by: p.realm,
        place: place_of(p, p.realm),
    };
    p.wire.borrow_mut().blobs.insert(url.clone(), given);
    crate::frame::note_blob(vm, &url, true);
    crate::csp::note_blob(vm, &url, true);
    Ok(vm.new_str(&url))
});
pub const URL_REVOKE: Method = op("revokeObjectURL", 1, |vm, c| {
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let url = vm.to_text(v)?;
    if crate::url::origin(&url) != crate::handler::page_origin(vm) {
        // It is another site's.
        return Ok(Value::UNDEFINED);
    }
    // What a script puts together for a film is none of these.
    crate::stream::forget(vm, &url);
    let p = page(vm);
    let place = place_of(p, p.realm);
    let is_own = |g: &Given| g.place == place;
    if !p.wire.borrow().blobs.get(&*url).is_some_and(is_own) {
        // It was given out below another site.
        return Ok(Value::UNDEFINED);
    }
    p.wire.borrow_mut().blobs.remove(&*url);
    crate::frame::note_blob(vm, &url, false);
    crate::csp::note_blob(vm, &url, false);
    Ok(Value::UNDEFINED)
});

// ---- FileReader ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum As {
    Buffer,
    Binary,
    Text,
    DataUrl,
}
enum Step {
    Start,
    Progress,
    End,
}
struct Reader {
    /// `EMPTY`, `LOADING` or `DONE`.
    state: u32,
    result: Value,
    error: Value,
    /// Which reading this is: steps of one that was given up do nothing.
    turn: u32,
    steps: VecDeque<(u32, Step)>,
    blob: Option<Blob>,
    how: As,
    encoding: Option<String>,
}
impl HostData for Reader {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.result);
        m.value(self.error);
    }
}
pub static FILE_READER: Interface = Interface {
    name: "FileReader",
    parent: Some(&EVENT_TARGET),
    make: Some((0, |vm, c| {
        let r = Reader {
            state: 0,
            result: Value::NULL,
            error: Value::NULL,
            turn: 0,
            steps: VecDeque::new(),
            blob: None,
            how: As::Buffer,
            encoding: None,
        };
        crate::idl::construct(vm, c, &FILE_READER, r)
    })),
    consts: &[("EMPTY", 0), ("LOADING", 1), ("DONE", 2)],
    attrs: &[
        ro("readyState", |vm, c| {
            Ok(Value::from_u32(reader(vm, c.this)?.state))
        }),
        ro("result", |vm, c| Ok(reader(vm, c.this)?.result)),
        ro("error", |vm, c| Ok(reader(vm, c.this)?.error)),
        on("onloadstart"),
        on("onprogress"),
        on("onload"),
        on("onabort"),
        on("onerror"),
        on("onloadend"),
    ],
    methods: &[
        op("readAsArrayBuffer", 1, |vm, c| begin(vm, c, As::Buffer)),
        op("readAsBinaryString", 1, |vm, c| begin(vm, c, As::Binary)),
        op("readAsText", 1, |vm, c| begin(vm, c, As::Text)),
        op("readAsDataURL", 1, |vm, c| begin(vm, c, As::DataUrl)),
        op("abort", 0, abort),
    ],
    ..INTERFACE
};
/// Reads a file at once, which only a worker may do.
pub static FILE_READER_SYNC: Interface = Interface {
    name: "FileReaderSync",
    make: Some((0, |vm, c| {
        crate::idl::construct(vm, c, &FILE_READER_SYNC, AtOnce)
    })),
    methods: &[
        op("readAsArrayBuffer", 1, |vm, c| read_now(vm, c, As::Buffer)),
        op("readAsBinaryString", 1, |vm, c| read_now(vm, c, As::Binary)),
        op("readAsText", 1, |vm, c| read_now(vm, c, As::Text)),
        op("readAsDataURL", 1, |vm, c| read_now(vm, c, As::DataUrl)),
    ],
    ..INTERFACE
};
struct AtOnce;
crate::idl::plain_data!(AtOnce);
fn read_now(vm: &mut Vm, c: &Call, how: As) -> Res<Value> {
    if vm.host_data::<AtOnce>(c.this).is_none() {
        return illegal_this(vm);
    }
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let Some(b) = contents(vm, v) else {
        return Err(vm.type_error("The value is not of type 'Blob'."));
    };
    let label = c.arg(vm, 1);
    let label = if how == As::Text && !label.is_undefined() {
        Some(vm.to_text(label)?.to_string())
    } else {
        None
    };
    made(vm, &b, how, label)
}
fn reader(vm: &mut Vm, v: Value) -> Res<&mut Reader> {
    if vm.host_data::<Reader>(v).is_none() {
        return illegal_this(vm);
    }
    Ok(vm.host_data_mut(v).expect("just looked"))
}
fn begin(vm: &mut Vm, c: &Call, how: As) -> Res<Value> {
    reader(vm, c.this)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let Some(b) = contents(vm, v) else {
        return Err(vm.type_error("The value is not of type 'Blob'."));
    };
    let label = c.arg(vm, 1);
    let encoding = if how == As::Text && !label.is_undefined() {
        Some(vm.to_text(label)?.to_string())
    } else {
        None
    };
    let r = reader(vm, c.this)?;
    if r.state == 1 {
        return Err(dom_error(
            vm,
            "InvalidStateError",
            "The reader is busy with another file.",
        ));
    }
    r.state = 1;
    r.result = Value::NULL;
    r.error = Value::NULL;
    r.turn += 1;
    r.blob = Some(b);
    r.how = how;
    r.encoding = encoding;
    queue(vm, c.this, Step::Start)?;
    Ok(Value::UNDEFINED)
}
fn queue(vm: &mut Vm, v: Value, step: Step) -> Res<()> {
    let r = reader(vm, v)?;
    r.steps.push_back((r.turn, step));
    crate::task::queue(vm, go_on, v);
    Ok(())
}
fn tell(vm: &mut Vm, v: Value, kind: &str) -> Res<()> {
    let r = reader(vm, v)?;
    let size = r.blob.as_ref().map_or(0, |b| b.data.len());
    let loaded = if kind == "loadstart" { 0 } else { size };
    let fields = [
        ("lengthComputable", Value::bool(size > 0)),
        ("loaded", Value::from_usize(loaded)),
        ("total", Value::from_usize(size)),
    ];
    let e = trusted(vm, &PROGRESS_EVENT, kind, QUIET, &fields);
    match v.as_object() {
        Some(o) => dispatch(vm, Target::Obj(o), e).map(|_| ()),
        None => Ok(()),
    }
}
fn go_on(vm: &mut Vm, v: Value) -> Res<()> {
    let r = reader(vm, v)?;
    let Some((turn, step)) = r.steps.pop_front() else {
        return Ok(());
    };
    if turn != r.turn {
        return Ok(());
    }
    match step {
        Step::Start => {
            let empty = r.blob.as_ref().is_none_or(|b| b.data.is_empty());
            tell(vm, v, "loadstart")?;
            if reader(vm, v)?.turn == turn {
                queue(vm, v, if empty { Step::End } else { Step::Progress })?;
            }
        }
        Step::Progress => {
            tell(vm, v, "progress")?;
            if reader(vm, v)?.turn == turn {
                queue(vm, v, Step::End)?;
            }
        }
        Step::End => {
            r.state = 2;
            let made = result(vm, v);
            let r = reader(vm, v)?;
            let kind = match made {
                Ok(x) => {
                    r.result = x;
                    "load"
                }
                Err(t) if t.is_stopped() => return Err(t),
                Err(_) => {
                    let e = exception(vm, "NotReadableError", "The file is too large.");
                    reader(vm, v)?.error = e;
                    "error"
                }
            };
            tell(vm, v, kind)?;
            if reader(vm, v)?.state != 1 {
                tell(vm, v, "loadend")?;
            }
        }
    }
    Ok(())
}
fn result(vm: &mut Vm, v: Value) -> Res<Value> {
    let r = reader(vm, v)?;
    let (how, label) = (r.how, r.encoding.take());
    let b = r.blob.clone();
    let Some(b) = b else { return Ok(Value::NULL) };
    made(vm, &b, how, label)
}
fn made(vm: &mut Vm, b: &Blob, how: As, label: Option<String>) -> Res<Value> {
    vm.reserve(b.data.len())?;
    let bytes = b.data.get();
    Ok(match how {
        As::Buffer => vm.new_buffer(bytes.to_vec()).into(),
        As::Binary => conv::value(vm, &Text::from_latin1(bytes)),
        As::DataUrl => {
            let kind = if b.kind.is_empty() {
                "application/octet-stream"
            } else {
                &b.kind
            };
            vm.new_str(&format!("data:{kind};base64,{}", base64(bytes)))
        }
        As::Text => {
            let named = label.and_then(|l| Encoding::for_label(l.as_bytes()));
            let by_type = || {
                let after = b.kind.split(';').skip(1);
                let charset = after
                    .filter_map(|p| p.trim().strip_prefix("charset="))
                    .next()?;
                Encoding::for_label(charset.trim_matches('"').as_bytes())
            };
            let encoding = named.or_else(by_type).unwrap_or(UTF_8);
            let text = encoding.decode(bytes).0;
            vm.new_str(&text)
        }
    })
}
fn abort(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = reader(vm, c.this)?;
    if r.state != 1 {
        r.result = Value::NULL;
        return Ok(Value::UNDEFINED);
    }
    r.state = 2;
    r.result = Value::NULL;
    r.turn += 1;
    let e = exception(vm, "AbortError", "Reading was given up.");
    reader(vm, c.this)?.error = e;
    tell(vm, c.this, "abort")?;
    if reader(vm, c.this)?.state != 1 {
        tell(vm, c.this, "loadend")?;
    }
    Ok(Value::UNDEFINED)
}

pub fn install(vm: &mut Vm) {
    for i in [&BLOB, &FILE, &FILE_LIST, &FILE_READER] {
        crate::idl::install(vm, i);
    }
    let class = page(vm).claim_class("files");
    page(vm).part::<Files>().class = class;
    crate::lists::set_class(
        vm,
        class,
        HostClass {
            behind: true,
            item: None,
            get: file_at,
            set: Some(|vm, _, _, key, _| Ok(vm.array_index(key).map(|_| false))),
            delete: Some(|vm, o, id, key| Ok(file_at(vm, o, id, key)?.map(|_| false))),
            keys: Some(|vm, _, id| {
                let list = page(vm).part::<Files>().lists.get(&id);
                let n = list.map_or(0, |l| l.1.len() as u32);
                (0..n).map(Atom::from_index).collect()
            }),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::range;

    #[test]
    fn a_range_is_cut_to_what_is_there() {
        assert_eq!(range("bytes=2-4", 10), Some((2, 5)));
        assert_eq!(range("bytes=2-", 10), Some((2, 10)));
        assert_eq!(range("bytes=-3", 10), Some((7, 10)));
        assert_eq!(range("bytes=-30", 10), Some((0, 10)));
        assert_eq!(range("bytes=8-99", 10), Some((8, 10)));
        assert_eq!(range("bytes=10-", 10), None);
        assert_eq!(range("bytes=4-2", 10), None);
        assert_eq!(range("lines=1-2", 10), None);
    }
}

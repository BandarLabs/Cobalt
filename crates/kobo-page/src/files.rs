//! The files that a site has for itself, `navigator.storage.getDirectory()`.
//!
//! None of them is a file of the reader's, and no page can name one that is:
//! they are records beside the databases of the site, see [`crate::idb::files`],
//! and what a script holds is only the path of one among them. Everything is
//! done at once and told by a promise.
//!
//! What is written goes into a copy, which takes the place of the file when the
//! script closes it.

use crate::blob::{contents, Blob, Bytes};
use crate::cloning::{Cloner, Packed};
use crate::conv;
use crate::error::dom_error;
use crate::idb::files::{self, is_directory, Path};
use crate::idl::{illegal_this, members, need, new_object, op, promised, ro, Interface, INTERFACE};
use crate::page::{page, Part};
use crate::streams::{self, host_data, of, readable, writable};
use kobo_js::atom::sym;
use kobo_js::shape::attr;
use kobo_js::{Call, Obj, Res, Throw, Value, Vm};
use std::any::Any;
use std::rc::{Rc, Weak};

// ---- Who has a file open ----

/// Lasts for as long as somebody has a file open. Whoever is forgotten without
/// having closed it lets go of it that way too.
type Hold = Rc<()>;
struct Held {
    at: usize,
    path: Path,
    /// Nobody else may open it.
    alone: bool,
    hold: Weak<()>,
}
#[derive(Default)]
struct Holds(Vec<Held>);
impl Part for Holds {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
fn is_held(vm: &mut Vm, at: usize, path: &[u8], if_alone: bool) -> bool {
    let all = &mut page(vm).part::<Holds>().0;
    all.retain(|h| h.hold.strong_count() > 0);
    let is = |h: &Held| h.at == at && files::are_related(&h.path, path);
    all.iter().any(|h| is(h) && (h.alone || !if_alone))
}
fn hold(vm: &mut Vm, h: &Handle, alone: bool) -> Res<Hold> {
    if is_held(vm, h.at, &h.path, !alone) {
        return Err(in_use(vm));
    }
    let hold = Rc::new(());
    page(vm).part::<Holds>().0.push(Held {
        at: h.at,
        path: h.path.clone(),
        alone,
        hold: Rc::downgrade(&hold),
    });
    Ok(hold)
}
fn in_use(vm: &mut Vm) -> Throw {
    let why = "The file is open somewhere.";
    dom_error(vm, "NoModificationAllowedError", why)
}
fn missing(vm: &mut Vm) -> Throw {
    dom_error(vm, "NotFoundError", "There is no such file or directory.")
}

// ---- Files and directories ----

#[derive(Clone, PartialEq)]
struct Handle {
    /// Whose files these are.
    at: usize,
    path: Path,
}
host_data!(Handle, |_s, _m| {});
impl Handle {
    /// The last part of its path.
    fn name(&self) -> &[u8] {
        let path = self.path.strip_suffix(b"/").unwrap_or(&self.path);
        path.rsplit(|&b| b == b'/').next().unwrap_or(path)
    }
    /// The directory that it is in.
    fn parent(&self) -> &[u8] {
        let end = self.path.strip_suffix(b"/").unwrap_or(&self.path).len();
        &self.path[..end - self.name().len()]
    }
    fn is_there(&self, vm: &mut Vm) -> Res<()> {
        match files::is_there(vm, self.at, &self.path) {
            true => Ok(()),
            false => Err(missing(vm)),
        }
    }
    fn to_object(&self, vm: &mut Vm) -> Value {
        let i = match is_directory(&self.path) {
            true => &DIRECTORY,
            false => &FILE,
        };
        new_object(vm, i, self.clone()).into()
    }
}

static HANDLE: Interface = Interface {
    name: "FileSystemHandle",
    attrs: &[
        ro("kind", |vm, c| {
            let is = is_directory(&any(vm, c.this)?.path);
            Ok(vm.new_str(if is { "directory" } else { "file" }))
        }),
        ro("name", |vm, c| {
            let name = conv::from_utf8(any(vm, c.this)?.name());
            Ok(conv::value(vm, &name))
        }),
    ],
    methods: &[
        op("isSameEntry", 1, |vm, c| {
            soon(vm, |vm| {
                let own = any(vm, c.this)?;
                need(vm, c, 1)?;
                let other = c.arg(vm, 0);
                let other = given(vm, other)?;
                Ok(Value::bool(own == other))
            })
        }),
        op("getUniqueId", 0, |vm, c| {
            soon(vm, |vm| {
                let own = any(vm, c.this)?;
                own.is_there(vm)?;
                let id = files::id(vm, own.at, &own.path);
                Ok(vm.new_str(&id))
            })
        }),
        op("move", 1, |vm, c| soon(vm, |vm| rename(vm, c))),
        op("remove", 0, |vm, c| {
            soon(vm, |vm| {
                let own = any(vm, c.this)?;
                let options = c.arg(vm, 0);
                let all = conv::member_bool(vm, options, "recursive", false)?;
                remove(vm, &own, all)
            })
        }),
    ],
    ..INTERFACE
};
static FILE: Interface = Interface {
    name: "FileSystemFileHandle",
    parent: Some(&HANDLE),
    methods: &[
        op("getFile", 0, |vm, c| soon(vm, |vm| get_file(vm, c))),
        op("createWritable", 0, |vm, c| {
            soon(vm, |vm| {
                let own = file(vm, c.this)?;
                let options = c.arg(vm, 0);
                let keeps = conv::member_bool(vm, options, "keepExistingData", false)?;
                let open = Open::new(vm, own, false, keeps)?;
                let stream = new_writable(vm, open)?;
                Ok(stream)
            })
        }),
    ],
    ..INTERFACE
};
static DIRECTORY: Interface = Interface {
    name: "FileSystemDirectoryHandle",
    parent: Some(&HANDLE),
    methods: &[
        op("getFileHandle", 1, |vm, c| inside(vm, c, false)),
        op("getDirectoryHandle", 1, |vm, c| inside(vm, c, true)),
        op("removeEntry", 1, |vm, c| {
            soon(vm, |vm| {
                let own = directory(vm, c.this)?;
                need(vm, c, 1)?;
                let (name, options) = (c.arg(vm, 0), c.arg(vm, 1));
                let name = conv::usv(vm, name)?.to_str();
                let all = conv::member_bool(vm, options, "recursive", false)?;
                let (as_file, as_directory) = own.with(vm, &name)?;
                own.is_there(vm)?;
                match files::is_there(vm, own.at, &as_file.path) {
                    true => remove(vm, &as_file, all),
                    false => remove(vm, &as_directory, all),
                }
            })
        }),
        op("resolve", 1, |vm, c| {
            soon(vm, |vm| {
                let own = directory(vm, c.this)?;
                need(vm, c, 1)?;
                let other = c.arg(vm, 0);
                let other = given(vm, other)?;
                let rest = other.path.strip_prefix(&own.path[..]);
                let Some(rest) = rest.filter(|_| own.at == other.at) else {
                    return Ok(Value::NULL);
                };
                let parts = rest.split(|&b| b == b'/').filter(|p| !p.is_empty());
                let parts = parts.map(|p| {
                    let name = conv::value(vm, &conv::from_utf8(p));
                    vm.root(name)
                });
                let parts = parts.collect();
                let parts = vm.new_array(parts);
                Ok(parts.into())
            })
        }),
        op("entries", 0, walk).with(0),
        op("keys", 0, walk).with(1),
        op("values", 0, walk).with(2),
    ],
    later: Some(|vm, _, proto| {
        let entries = vm.intern("entries");
        if let Ok(f) = vm.get(proto, entries) {
            vm.put_new(proto, sym::ASYNC_ITERATOR, f, attr::HIDDEN);
        }
    }),
    ..INTERFACE
};

pub fn install(vm: &mut Vm) {
    for i in [&HANDLE, &FILE, &DIRECTORY, &WRITABLE] {
        crate::idl::install(vm, i);
    }
    // What does not go by promises would keep a window waiting.
    let waits = crate::workers::is_worker(vm) && !crate::workers::is_shared(vm);
    #[cfg(feature = "offline")]
    let waits = waits && !crate::workers::is_service(vm);
    if waits {
        crate::idl::install(vm, &ACCESS);
        let proto = crate::idl::install(vm, &FILE);
        let make = op("createSyncAccessHandle", 0, |vm, c| {
            soon(vm, |vm| {
                let own = file(vm, c.this)?;
                let open = Open::new(vm, own, true, true)?;
                let access = new_object(vm, &ACCESS, open);
                Ok(access.into())
            })
        });
        members(vm, proto, &[], &[make]);
    }
}
/// What `getDirectory` gives: the directory that all of a site's are in.
pub fn root(vm: &mut Vm) -> Res<Value> {
    soon(vm, |vm| {
        let at = files::place(vm)?;
        let path = Path::new();
        Ok(Handle { at, path }.to_object(vm))
    })
}
/// Does something and tells it by a promise, but not before the next task, as
/// with files that take their time. Pages count on what comes meanwhile.
fn soon(vm: &mut Vm, run: impl FnOnce(&mut Vm) -> Res<Value>) -> Res<Value> {
    let p = vm.new_promise();
    vm.root(p.into());
    let (v, worked) = match streams::caught(run(vm))? {
        Ok(v) => (v, Value::TRUE),
        Err(e) => (e, Value::FALSE),
    };
    vm.root(v);
    let told = vm.new_array(vec![p.into(), v, worked]);
    crate::task::queue(
        vm,
        |vm, told| {
            let told = told.as_object().map(|o| vm.heap.obj(o).elems().to_vec());
            if let Some([p, v, worked]) = told.as_deref() {
                let p = p.as_object().expect("the promise made with it");
                match *worked == Value::TRUE {
                    true => vm.resolve_promise(p, *v),
                    false => vm.reject_promise(p, *v),
                }
            }
            Ok(())
        },
        told.into(),
    );
    Ok(p.into())
}

fn any(vm: &mut Vm, v: Value) -> Res<Handle> {
    match vm.host_data::<Handle>(v) {
        Some(h) => Ok(h.clone()),
        None => illegal_this(vm),
    }
}
fn file(vm: &mut Vm, v: Value) -> Res<Handle> {
    let h = any(vm, v)?;
    if is_directory(&h.path) {
        return illegal_this(vm);
    }
    Ok(h)
}
fn directory(vm: &mut Vm, v: Value) -> Res<Handle> {
    let h = any(vm, v)?;
    if !is_directory(&h.path) {
        return illegal_this(vm);
    }
    Ok(h)
}
fn given(vm: &mut Vm, v: Value) -> Res<Handle> {
    match vm.host_data::<Handle>(v) {
        Some(h) => Ok(h.clone()),
        None => Err(vm.type_error("The value is not a FileSystemHandle.")),
    }
}
impl Handle {
    /// The file and the directory that could have this name in it.
    fn with(&self, vm: &mut Vm, name: &str) -> Res<(Handle, Handle)> {
        if matches!(name, "" | "." | "..") || name.contains(['/', '\\']) {
            return Err(vm.type_error("Nothing can have such a name."));
        }
        let with = |end: &[u8]| Handle {
            at: self.at,
            path: [&self.path, name.as_bytes(), end].concat(),
        };
        Ok((with(b""), with(b"/")))
    }
}
fn inside(vm: &mut Vm, c: &Call, directories: bool) -> Res<Value> {
    soon(vm, |vm| {
        let own = directory(vm, c.this)?;
        need(vm, c, 1)?;
        let (name, options) = (c.arg(vm, 0), c.arg(vm, 1));
        let name = conv::usv(vm, name)?.to_str();
        let makes = conv::member_bool(vm, options, "create", false)?;
        let (as_file, as_directory) = own.with(vm, &name)?;
        own.is_there(vm)?;
        let (wanted, other) = match directories {
            true => (as_directory, as_file),
            false => (as_file, as_directory),
        };
        if files::is_there(vm, own.at, &other.path) {
            let why = "The name belongs to something of the other kind.";
            return Err(dom_error(vm, "TypeMismatchError", why));
        }
        if !makes {
            wanted.is_there(vm)?;
        } else if !files::is_there(vm, own.at, &wanted.path) {
            files::write(vm, own.at, &wanted.path, Vec::new())?;
        }
        let found = wanted.to_object(vm);
        Ok(found)
    })
}
fn remove(vm: &mut Vm, h: &Handle, all: bool) -> Res<Value> {
    h.is_there(vm)?;
    let has_some = is_directory(&h.path) && files::next_in(vm, h.at, &h.path, None).is_some();
    if is_held(vm, h.at, &h.path, false) {
        return Err(in_use(vm));
    }
    // The one that all others are in goes with them: it is there again at once.
    if has_some && !all && !h.path.is_empty() {
        let why = "There is something in the directory.";
        return Err(dom_error(vm, "InvalidModificationError", why));
    }
    files::remove(vm, h.at, &h.path)?;
    Ok(Value::UNDEFINED)
}
/// `move(name)`, `move(directory)` and `move(directory, name)`.
fn rename(vm: &mut Vm, c: &Call) -> Res<Value> {
    let own = any(vm, c.this)?;
    need(vm, c, 1)?;
    let (first, second) = (c.arg(vm, 0), c.arg(vm, 1));
    let into = vm.host_data::<Handle>(first).cloned();
    let name = match (&into, second.is_undefined()) {
        (None, _) => conv::usv(vm, first)?.to_str(),
        (Some(_), false) => conv::usv(vm, second)?.to_str(),
        (Some(_), true) => String::from_utf8_lossy(own.name()).into_owned(),
    };
    let into = into.unwrap_or_else(|| Handle {
        at: own.at,
        path: own.parent().to_vec(),
    });
    if !is_directory(&into.path) || own.at != into.at {
        let why = "Things can only be moved into directories of the same site.";
        return Err(dom_error(vm, "NotSupportedError", why));
    }
    if is_directory(&own.path) && into.path.starts_with(&own.path) {
        let why = "A directory cannot be moved into itself.";
        return Err(dom_error(vm, "InvalidModificationError", why));
    }
    let (as_file, as_directory) = into.with(vm, &name)?;
    let (to, other) = match is_directory(&own.path) {
        true => (as_directory, as_file),
        false => (as_file, as_directory),
    };
    own.is_there(vm)?;
    into.is_there(vm)?;
    if to == own {
        return Ok(Value::UNDEFINED);
    }
    // A file takes the place of another one, but a directory would take away
    // all that is in it.
    let is_taken = files::is_there(vm, into.at, &other.path)
        || is_directory(&to.path) && files::is_there(vm, into.at, &to.path);
    if is_taken {
        let why = "Something else has this name.";
        return Err(dom_error(vm, "InvalidModificationError", why));
    }
    if is_held(vm, own.at, &own.path, false) || is_held(vm, to.at, &to.path, false) {
        return Err(in_use(vm));
    }
    files::rename(vm, own.at, &own.path, &to.path)?;
    if let Some(h) = vm.host_data_mut::<Handle>(c.this) {
        *h = to;
    }
    Ok(Value::UNDEFINED)
}
fn get_file(vm: &mut Vm, c: &Call) -> Res<Value> {
    let own = file(vm, c.this)?;
    let Some((bytes, changed)) = files::read(vm, own.at, &own.path)? else {
        return Err(missing(vm));
    };
    let blob = Blob {
        data: Bytes::new(bytes.to_vec()),
        kind: String::new(),
        file: None,
    };
    let name = conv::from_utf8(own.name());
    let file = crate::blob::new_file(vm, blob, name, changed);
    Ok(file.into())
}

// ---- Walking through a directory ----

struct Walk {
    of: Handle,
    /// The path that came last.
    last: Option<Path>,
    /// 0 for names with what they belong to, 1 for names, 2 for the others.
    what: u32,
    is_over: bool,
}
host_data!(Walk, |_s, _m| {});
static ITERATOR: Interface = Interface {
    name: "FileSystemDirectoryHandle AsyncIterator",
    methods: &[op("next", 0, |vm, c| soon(vm, |vm| step(vm, c)))],
    ..INTERFACE
};
fn walk(vm: &mut Vm, c: &Call) -> Res<Value> {
    let of = directory(vm, c.this)?;
    let proto = crate::idl::async_iterator(vm, &ITERATOR)?;
    let walk = Walk {
        of,
        last: None,
        what: c.data,
        is_over: false,
    };
    Ok(vm.new_with(proto, kobo_js::data::Kind::host(walk)).into())
}
fn step(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(w) = vm.host_data::<Walk>(c.this) else {
        return illegal_this(vm);
    };
    let (own, last, what, is_over) = (w.of.clone(), w.last.clone(), w.what, w.is_over);
    let next = if is_over {
        None
    } else {
        own.is_there(vm)?;
        files::next_in(vm, own.at, &own.path, last.as_deref())
    };
    if let Some(w) = vm.host_data_mut::<Walk>(c.this) {
        w.is_over = next.is_none();
        w.last.clone_from(&next);
    }
    let Some(path) = next else {
        let end = vm.iter_result(Value::UNDEFINED, true);
        return Ok(end);
    };
    let found = Handle { at: own.at, path };
    let name = conv::value(vm, &conv::from_utf8(found.name()));
    vm.root(name);
    let v = match what {
        1 => name,
        _ => found.to_object(vm),
    };
    let v = match what {
        0 => vm.new_array(vec![name, v]).into(),
        _ => v,
    };
    vm.root(v);
    let v = vm.iter_result(v, false);
    Ok(v)
}

// ---- What is being written ----

/// The copy of a file that is written to.
struct Open {
    of: Handle,
    data: Vec<u8>,
    /// Where the next bytes go or come from.
    place: usize,
    /// `None` once it has been closed.
    hold: Option<Hold>,
    /// It is not what the file is any more.
    changed: bool,
}
host_data!(Open, |_s, _m| {}, |s| 200 + s.data.len());
impl Open {
    fn new(vm: &mut Vm, of: Handle, alone: bool, keeps: bool) -> Res<Open> {
        let Some((bytes, _)) = files::read(vm, of.at, &of.path)? else {
            return Err(missing(vm));
        };
        let hold = hold(vm, &of, alone)?;
        Ok(Open {
            of,
            data: if keeps { bytes.to_vec() } else { Vec::new() },
            place: 0,
            hold: Some(hold),
            changed: !keeps && !bytes.is_empty(),
        })
    }
}
/// Makes it as large as this, with zeros where nothing was.
fn resize(vm: &mut Vm, o: Obj, size: usize) -> Res<()> {
    let (at, path) = {
        let h = &of::<Open>(vm, o).of;
        (h.at, h.path.clone())
    };
    let before = of::<Open>(vm, o).data.len();
    if size > before {
        let kept = files::size(vm, at, &path);
        if size > files::free(vm, at).saturating_add(kept) {
            return Err(files::no_room(vm, size));
        }
        vm.reserve(size - before)?;
    }
    let open = of::<Open>(vm, o);
    open.data.resize(size, 0);
    open.changed = true;
    Ok(())
}
fn put(vm: &mut Vm, o: Obj, at: usize, bytes: &[u8]) -> Res<()> {
    let end = at.saturating_add(bytes.len());
    if !bytes.is_empty() {
        if end > of::<Open>(vm, o).data.len() {
            resize(vm, o, end)?;
        }
        let open = of::<Open>(vm, o);
        open.data[at..end].copy_from_slice(bytes);
        open.changed = true;
    }
    of::<Open>(vm, o).place = end;
    Ok(())
}
fn cut(vm: &mut Vm, o: Obj, size: usize) -> Res<()> {
    resize(vm, o, size)?;
    let open = of::<Open>(vm, o);
    open.place = open.place.min(size);
    Ok(())
}
/// Puts it in the place of the file.
fn save(vm: &mut Vm, o: Obj) -> Res<()> {
    let open = of::<Open>(vm, o);
    if !open.changed {
        return Ok(());
    }
    let (at, path, data) = (open.of.at, open.of.path.clone(), open.data.clone());
    files::write(vm, at, &path, data)?;
    of::<Open>(vm, o).changed = false;
    Ok(())
}

// ---- Writing as a stream ----

static WRITABLE: Interface = Interface {
    name: "FileSystemWritableFileStream",
    parent: Some(&writable::WRITABLE_STREAM),
    methods: &[
        op("write", 1, |vm, c| {
            promised(vm, |vm| {
                need(vm, c, 1)?;
                let chunk = c.arg(vm, 0);
                write(vm, c, chunk)
            })
        }),
        op("seek", 1, |vm, c| command(vm, c, "seek", "position")),
        op("truncate", 1, |vm, c| command(vm, c, "truncate", "size")),
    ],
    ..INTERFACE
};
fn new_writable(vm: &mut Vm, open: Open) -> Res<Value> {
    let state = streams::hold(vm, open);
    let sink = writable::Sink::Native {
        state: state.into(),
        write: |vm, state, chunk| {
            told(vm, state, |vm, o| {
                let taken = take(vm, o, chunk);
                if taken.is_err() {
                    // Nothing can be done with the stream after this, so that
                    // others may have the file.
                    let_go(vm, o);
                }
                taken
            })
        },
        close: |vm, state, _| {
            told(vm, state, |vm, o| {
                let saved = save(vm, o);
                let_go(vm, o);
                saved
            })
        },
        abort: |vm, state, _| {
            told(vm, state, |vm, o| {
                let_go(vm, o);
                Ok(())
            })
        },
    };
    let proto = crate::idl::install(vm, &WRITABLE);
    let start = readable::Start::None;
    let s = writable::create_as(vm, proto, sink, start, 1.0, Value::UNDEFINED)?;
    Ok(s.into())
}
fn told(vm: &mut Vm, state: Value, run: impl FnOnce(&mut Vm, Obj) -> Res<()>) -> Res<Obj> {
    let o = state.as_object().expect("made with the stream");
    let r = run(vm, o).map(|()| Value::UNDEFINED);
    streams::as_promise(vm, r)
}
fn let_go(vm: &mut Vm, o: Obj) {
    let open = of::<Open>(vm, o);
    open.hold = None;
    open.data = Vec::new();
}
fn write(vm: &mut Vm, c: &Call, chunk: Value) -> Res<Value> {
    // A stream that writes to something else has none of these methods.
    let s = writable::as_stream(vm, c.this);
    let state = s.and_then(|s| writable::native_state(vm, s));
    let is_own = state.is_some_and(|v| streams::is::<Open>(vm, v).is_some());
    let Some(s) = s.filter(|_| is_own) else {
        return illegal_this(vm);
    };
    let writer = writable::acquire(vm, s)?;
    let p = writable::write(vm, writer, chunk);
    writable::release(vm, writer);
    p.map(Value::from)
}
fn command(vm: &mut Vm, c: &Call, name: &str, member: &str) -> Res<Value> {
    promised(vm, |vm| {
        need(vm, c, 1)?;
        let n = c.arg(vm, 0);
        let n = Value::num(vm.to_number(n)?);
        let name = vm.new_str(name);
        vm.root(name);
        let chunk = conv::dict(vm, &[("type", name), (member, n)]);
        vm.root(chunk.into());
        write(vm, c, chunk.into())
    })
}
/// The bytes that a script gives to be written, `None` if it is something that
/// says what to do.
fn bytes_of(vm: &mut Vm, v: Value) -> Res<Option<Vec<u8>>> {
    if let Some(b) = contents(vm, v) {
        return Ok(Some(b.data.get().to_vec()));
    }
    match v.as_object() {
        Some(o) => Ok(vm.buffer_bytes(o).map(<[u8]>::to_vec)),
        None if v.is_nullish() => Ok(None),
        None => Ok(Some(conv::usv(vm, v)?.to_str().into_bytes())),
    }
}
/// A place or a size. What is too large for any is left to whoever looks how
/// much room there is.
fn number(vm: &mut Vm, v: Value) -> Res<Option<usize>> {
    if v.is_nullish() {
        return Ok(None);
    }
    let n = vm.to_number(v)?;
    Ok(Some(if n <= -1.0 { usize::MAX } else { n as usize }))
}
fn take(vm: &mut Vm, o: Obj, chunk: Value) -> Res<()> {
    if let Some(bytes) = bytes_of(vm, chunk)? {
        let at = of::<Open>(vm, o).place;
        return put(vm, o, at, &bytes);
    }
    if !chunk.is_object() {
        return Err(vm.type_error("There is nothing to write."));
    }
    let data = conv::member(vm, chunk, "data")?;
    let data = data.map(|d| vm.root(d));
    let bytes = match data {
        Some(d) => bytes_of(vm, d)?,
        None => None,
    };
    let position = conv::member(vm, chunk, "position")?.unwrap_or(Value::NULL);
    let position = number(vm, position)?;
    let size = conv::member(vm, chunk, "size")?.unwrap_or(Value::NULL);
    let size = number(vm, size)?;
    let Some(kind) = conv::member(vm, chunk, "type")? else {
        return Err(vm.type_error("It is not said what is to be done."));
    };
    let kind = vm.to_text(kind)?;
    match (&*kind, position, size, bytes) {
        ("write", at, _, Some(bytes)) => {
            let at = at.unwrap_or(of::<Open>(vm, o).place);
            put(vm, o, at, &bytes)
        }
        ("seek", Some(at), ..) => {
            of::<Open>(vm, o).place = at;
            Ok(())
        }
        ("truncate", _, Some(size), _) => cut(vm, o, size),
        ("write", ..) if data.is_some() => Err(vm.type_error("There is nothing to write.")),
        ("write" | "seek" | "truncate", ..) => {
            let why = "Something is missing that is needed for this.";
            Err(dom_error(vm, "SyntaxError", why))
        }
        _ => Err(vm.type_error(&format!("'{kind}' is nothing that can be done."))),
    }
}

// ---- Reading and writing without waiting ----

static ACCESS: Interface = Interface {
    name: "FileSystemSyncAccessHandle",
    methods: &[
        op("read", 1, |vm, c| access(vm, c, false)),
        op("write", 1, |vm, c| access(vm, c, true)),
        op("truncate", 1, |vm, c| {
            let size = c.arg(vm, 0);
            opened(vm, c)?;
            need(vm, c, 1)?;
            let size = conv::enforce(vm, size, 0.0, MOST)?;
            let o = open(vm, c)?;
            cut(vm, o, size as usize)?;
            Ok(Value::UNDEFINED)
        }),
        op("getSize", 0, |vm, c| {
            let o = open(vm, c)?;
            Ok(Value::from_usize(of::<Open>(vm, o).data.len()))
        }),
        op("flush", 0, |vm, c| {
            let o = open(vm, c)?;
            save(vm, o)?;
            Ok(Value::UNDEFINED)
        }),
        op("close", 0, |vm, c| {
            let o = opened(vm, c)?;
            if of::<Open>(vm, o).hold.is_some() {
                let saved = save(vm, o);
                let_go(vm, o);
                saved?;
            }
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
/// The largest whole number that a double tells from the next one.
const MOST: f64 = 9_007_199_254_740_991.0;
fn opened(vm: &mut Vm, c: &Call) -> Res<Obj> {
    match streams::is::<Open>(vm, c.this) {
        Some(o) => Ok(o),
        None => illegal_this(vm),
    }
}
fn open(vm: &mut Vm, c: &Call) -> Res<Obj> {
    let o = opened(vm, c)?;
    if of::<Open>(vm, o).hold.is_none() {
        let why = "The file has been closed.";
        return Err(dom_error(vm, "InvalidStateError", why));
    }
    Ok(o)
}
fn access(vm: &mut Vm, c: &Call, writes: bool) -> Res<Value> {
    opened(vm, c)?;
    need(vm, c, 1)?;
    let (buffer, options) = (c.arg(vm, 0), c.arg(vm, 1));
    let into = buffer.as_object();
    let Some(into) = into.filter(|&b| vm.buffer_bytes(b).is_some()) else {
        return Err(vm.type_error("The value is not a buffer or a view of one."));
    };
    let at = match conv::member(vm, options, "at")? {
        Some(at) => Some(conv::enforce(vm, at, 0.0, MOST)? as usize),
        None => None,
    };
    let o = open(vm, c)?;
    let at = at.unwrap_or(of::<Open>(vm, o).place);
    // The script may have changed the buffer while the options were read.
    let size = vm.buffer_bytes(into).map_or(0, <[u8]>::len);
    if writes {
        let bytes = vm.buffer_bytes(into).unwrap_or_default().to_vec();
        put(vm, o, at, &bytes)?;
        return Ok(Value::from_usize(size));
    }
    let open = of::<Open>(vm, o);
    let from = at.min(open.data.len());
    let to = from.saturating_add(size).min(open.data.len());
    open.place = at.saturating_add(to - from);
    let bytes = open.data[from..to].to_vec();
    vm.write_bytes(into, &bytes);
    Ok(Value::from_usize(bytes.len()))
}

// ---- Handing them on ----

/// A handle on its way. In a database it only has a path, as the site is the
/// one that the database belongs to.
pub struct Sent {
    at: Option<usize>,
    pub path: Path,
}
impl Sent {
    pub fn kept(path: Path) -> Sent {
        Sent { at: None, path }
    }
}
pub static CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let h = vm.host_data::<Handle>(o.into());
        let sent = h.map(|h| Sent {
            at: Some(h.at),
            path: h.path.clone(),
        });
        Ok(sent.map(|s| Rc::new(s) as Packed))
    },
    unpack: |vm, p| {
        let Some(s) = p.downcast_ref::<Sent>() else {
            return Ok(None);
        };
        let own = match crate::window::is_secure(vm) {
            true => files::place(vm).ok(),
            false => None,
        };
        let own = own.filter(|&own| s.at.is_none_or(|at| at == own));
        let Some(at) = own else {
            let why = "The file belongs to another site.";
            return Err(dom_error(vm, "DataCloneError", why));
        };
        let path = s.path.clone();
        Ok(Some(Handle { at, path }.to_object(vm)))
    },
};
#[cfg(test)]
mod tests;

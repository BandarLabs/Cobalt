//! The files of a site's own, in one more database that its scripts do not
//! find among the others. So the program around the page keeps them as it keeps
//! those, and they count towards the same room.
//!
//! A file goes by its path, as in `notes/today`, and a directory by the same
//! with `/` at the end; the one that all others are in has the empty path.
//! What is in a directory comes right behind it that way.

use super::data::{Database, Record, Store, Stored};
use super::key::Key;
use super::{db, find, idb, keep, load, room, Log};
use crate::cloning::bytes::Out;
use crate::error::{dom_error, quota_error};
use crate::shell::shell;
use kobo_dom::Text;
use kobo_js::{Res, Vm};
use std::collections::BTreeMap;
use std::ops::Bound;
use std::rc::Rc;

/// What the database is called. A page cannot open one with this name.
pub const NAME: &str = "\0files";
/// Its only store.
const ALL: u32 = 1;
/// Under what number the time of a change stands with a file.
const CHANGED: u32 = 0;
/// As deep as directories can be in each other, in bytes of the path.
const LONGEST: usize = 4096;

pub type Path = Vec<u8>;
pub fn is_directory(path: &[u8]) -> bool {
    path.last().is_none_or(|&b| b == b'/')
}
/// Whether one of them is the other or in it.
pub fn are_related(a: &[u8], b: &[u8]) -> bool {
    let holds = |a: &[u8], b: &[u8]| a == b || is_directory(a) && b.starts_with(a);
    holds(a, b) || holds(b, a)
}

/// Where the files of the running window are.
pub fn place(vm: &mut Vm) -> Res<usize> {
    let i = find(vm, &Text::from(NAME))?;
    load(vm, i);
    let data = &mut db(vm, i).data;
    if data.version == 0.0 {
        *data = Database {
            version: 1.0,
            last: ALL,
            ..Database::default()
        };
        data.stores.push(Store {
            id: ALL,
            name: Text::new(),
            path: None,
            auto: false,
            next: 1.0,
            records: BTreeMap::new(),
            indexes: Vec::new(),
            gone: false,
        });
    }
    Ok(i)
}
/// Whether the running window is of the site that these files belong to.
pub fn is_own(vm: &mut Vm, i: usize) -> bool {
    match super::origin(vm) {
        Ok(own) => idb(vm).all.get(i).is_some_and(|d| d.origin == own),
        Err(_) => false,
    }
}

pub fn is_there(vm: &mut Vm, i: usize, path: &[u8]) -> bool {
    path.is_empty() || record(vm, i, path).is_some()
}
fn record<'a>(vm: &'a mut Vm, i: usize, path: &[u8]) -> Option<&'a Record> {
    db(vm, i).data.record(ALL, &Key::Bytes(path.to_vec()))
}
pub fn size(vm: &mut Vm, i: usize, path: &[u8]) -> usize {
    record(vm, i, path).map_or(0, |r| r.value.size)
}
fn changed(r: &Record) -> Option<f64> {
    r.entries.iter().find_map(|e| match e.1 {
        Key::Date(t) => Some(t),
        _ => None,
    })
}
/// The bytes of a file and when they were last changed.
pub fn read(vm: &mut Vm, i: usize, path: &[u8]) -> Res<Option<(Rc<[u8]>, f64)>> {
    let Some(r) = record(vm, i, path) else {
        return Ok(None);
    };
    let changed = changed(r).unwrap_or(0.0);
    if let Some(b) = r.value.bytes.clone() {
        return Ok(Some((b, changed)));
    }
    let d = db(vm, i);
    let (origin, name) = (d.origin.clone(), d.name.clone());
    let mut key = Out::default();
    Key::Bytes(path.to_vec()).write(&mut key);
    match shell(vm).record(&origin, &name, ALL, &key.0) {
        Some(b) => Ok(Some((b.into(), changed))),
        None => {
            let why = "The file could not be read from where it is kept.";
            Err(dom_error(vm, "NotReadableError", why))
        }
    }
}
/// The first thing in a directory whose path comes after `last`.
pub fn next_in(vm: &mut Vm, i: usize, directory: &[u8], last: Option<&[u8]>) -> Option<Path> {
    let all = &db(vm, i).data.store(ALL)?.records;
    let from = Key::Bytes(last.unwrap_or(directory).to_vec());
    let after = all.range((Bound::Excluded(from), Bound::Unbounded));
    let after = after.map_while(|(k, _)| match k {
        Key::Bytes(b) => b.strip_prefix(directory).map(|rest| (b, rest)),
        _ => None,
    });
    let is_right_in = |rest: &[u8]| {
        let name = rest.strip_suffix(b"/").unwrap_or(rest);
        !name.is_empty() && !name.contains(&b'/')
    };
    { after }
        .find(|(_, rest)| is_right_in(rest))
        .map(|(b, _)| b.clone())
}

/// How many bytes a file of this size may still grow by.
pub fn free(vm: &mut Vm, i: usize) -> usize {
    room(vm, i)
}
pub fn no_room(vm: &mut Vm, wanted: usize) -> kobo_js::Throw {
    let why = "The files of a site cannot take so much room.";
    let quota = super::quota(vm) as f64;
    quota_error(vm, why, quota, wanted as f64)
}
/// Puts records in the place of others, all of them or none.
fn change(vm: &mut Vm, i: usize, all: Vec<(Path, Option<Record>)>) -> Res<()> {
    let mut log = Log::default();
    let mut before = Vec::new();
    let was = db(vm, i).data.used;
    for (path, new) in all {
        let k = Key::Bytes(path);
        log.records.insert((ALL, k.clone()));
        let old = db(vm, i).data.replace(ALL, &k, new);
        before.push((k, old));
    }
    let used = db(vm, i).data.used;
    // What only gets smaller always fits.
    let fits = used <= was || {
        let own = db(vm, i).origin.clone();
        super::used(vm, &own) <= super::quota(vm)
    };
    if fits && keep(vm, i, &log, false) {
        crate::page::page(vm).charge(used.saturating_sub(was));
        return Ok(());
    }
    for (k, old) in before.into_iter().rev() {
        db(vm, i).data.replace(ALL, &k, old);
    }
    Err(no_room(vm, used))
}
fn new(bytes: Vec<u8>, now: f64) -> Record {
    Record {
        value: Stored {
            size: bytes.len(),
            bytes: Some(bytes.into()),
            others: Rc::new([]),
        },
        entries: vec![(CHANGED, Key::Date(now))],
    }
}
/// Makes a file with these bytes, or gives them to the one that is there.
pub fn write(vm: &mut Vm, i: usize, path: &[u8], bytes: Vec<u8>) -> Res<()> {
    if path.len() > LONGEST {
        return Err(vm.type_error("The name of the file is too long."));
    }
    // A file that is written twice in a moment is still seen to have changed.
    let before = record(vm, i, path).and_then(changed);
    let now = (vm.clock)().floor();
    let now = before.map_or(now, |b| now.max(b + 1.0));
    change(vm, i, vec![(path.to_vec(), Some(new(bytes, now)))])
}
/// Takes away what is there, with all that is in it.
pub fn remove(vm: &mut Vm, i: usize, path: &[u8]) -> Res<()> {
    let of = db(vm, i).data.store(ALL);
    let all = of.into_iter().flat_map(|s| s.records.keys());
    let all = all.filter_map(|k| match k {
        Key::Bytes(b) if b == path || is_directory(path) && b.starts_with(path) => {
            Some((b.clone(), None))
        }
        _ => None,
    });
    let all = all.collect();
    change(vm, i, all)
}
/// Gives what is there another path, with all that is in it. A file takes the
/// place of the one that has the path so far.
pub fn rename(vm: &mut Vm, i: usize, from: &[u8], to: &[u8]) -> Res<()> {
    let of = db(vm, i).data.store(ALL);
    let all = of.into_iter().flat_map(|s| s.records.keys());
    let all = all.filter_map(|k| match k {
        Key::Bytes(b) if b == from || is_directory(from) && b.starts_with(from) => Some(b.clone()),
        _ => None,
    });
    let all: Vec<Path> = all.collect();
    let mut steps = Vec::with_capacity(all.len() * 2);
    for old in all {
        let path = [to, old.get(from.len()..).unwrap_or_default()].concat();
        if path.len() > LONGEST {
            return Err(vm.type_error("The name of the file is too long."));
        }
        let Some((bytes, _)) = read(vm, i, &old)? else {
            continue;
        };
        let Some(mut r) = record(vm, i, &old).cloned() else {
            continue;
        };
        r.value.bytes = Some(bytes);
        steps.push((old, None));
        steps.push((path, Some(r)));
    }
    change(vm, i, steps)
}
/// What a file or directory is known by, for as long as it has its path. It is
/// made of that and of whose it is, so that nothing has to be kept for it and no
/// two sites see the same.
pub fn id(vm: &mut Vm, i: usize, path: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(db(vm, i).origin.as_bytes());
    hash.update([0]);
    hash.update(path);
    let hash = hash.finalize();
    let mut b = [0; 16];
    b.iter_mut().zip(hash.iter()).for_each(|(b, h)| *b = *h);
    // The marks of an identifier that says nothing by itself.
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let mut out = String::with_capacity(36);
    for (at, b) in b.iter().enumerate() {
        if matches!(at, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out += &format!("{b:02x}");
    }
    out
}

//! What the network needs to know about blobs and files.

use crate::blob;
use kobo_dom::Text;
use kobo_js::{Value, Vm};

/// The bytes and the type of a `Blob`.
pub fn of(vm: &mut Vm, v: Value) -> Option<(Vec<u8>, String)> {
    blob::contents(vm, v).map(|b| (b.data.get().to_vec(), b.kind))
}
pub fn is_blob(vm: &mut Vm, v: Value) -> bool {
    blob::contents(vm, v).is_some()
}
/// A new `Blob`.
pub fn blob(vm: &mut Vm, bytes: Vec<u8>, kind: &str) -> Value {
    blob::new_blob(vm, bytes, kind.into()).into()
}
/// A new `File`, changed just now.
pub fn file(vm: &mut Vm, bytes: Vec<u8>, kind: &str, name: &str) -> Value {
    let b = blob::Blob {
        data: blob::Bytes::new(bytes),
        kind: kind.into(),
        file: None,
    };
    let now = (vm.clock)().floor();
    blob::new_file(vm, b, Text::from(name), now).into()
}
/// The same content under another name, changed when a `File` was.
pub fn renamed(vm: &mut Vm, v: Value, name: &str) -> Option<Value> {
    let b = blob::contents(vm, v)?;
    let time = match b.file {
        Some((_, time)) => time,
        None => (vm.clock)().floor(),
    };
    Some(blob::new_file(vm, b, Text::from(name), time).into())
}
/// The name of a `File`, `None` for any other blob.
pub fn name(vm: &mut Vm, v: Value) -> Option<String> {
    let (name, _) = blob::contents(vm, v)?.file?;
    Some(name.well_formed().to_str())
}

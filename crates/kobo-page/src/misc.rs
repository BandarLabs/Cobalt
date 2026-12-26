//! `crypto` and `screen`.

use crate::conv;
use crate::digest::{digest, Sha};
use crate::error::{dom_error, exception, quota_error};
use crate::event::EVENT_TARGET;
use crate::idl::{need, op, ro, single, this_single, Interface, INTERFACE};
use crate::page::page;
use kobo_js::data::{ElemKind, Kind};
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::hash::{BuildHasher, RandomState};

// ---- Randomness ----

/// Bytes nobody can guess. There is no other source here than the key that
/// the standard library asks of the system for each of its hash tables; a
/// keyed hash of a count is as good as the key.
pub fn random_bytes(n: usize) -> Vec<u8> {
    let keys = [RandomState::new(), RandomState::new()];
    let mut out = Vec::with_capacity(n + 8);
    let mut count = 0u64;
    while out.len() < n {
        let word = keys[0].hash_one(count) ^ keys[1].hash_one(!count);
        out.extend_from_slice(&word.to_le_bytes());
        count += 1;
    }
    out.truncate(n);
    out
}
pub fn random_uuid() -> String {
    let mut b = random_bytes(16);
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let mut s = String::with_capacity(36);
    for (i, b) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push_str(&format!("{b:02x}"));
    }
    s
}

pub static CRYPTO: Interface = Interface {
    name: "Crypto",
    methods: &[op("getRandomValues", 1, random_values)],
    ..INTERFACE
};
pub static SUBTLE_CRYPTO: Interface = Interface {
    name: "SubtleCrypto",
    methods: &[
        op("digest", 2, hash),
        op("encrypt", 3, no_keys),
        op("decrypt", 3, no_keys),
        op("sign", 3, no_keys),
        op("verify", 4, no_keys),
        op("generateKey", 3, no_keys),
        op("deriveKey", 5, no_keys),
        op("deriveBits", 2, no_keys),
        op("importKey", 5, no_keys),
        op("exportKey", 2, no_keys),
        op("wrapKey", 4, no_keys),
        op("unwrapKey", 7, no_keys),
    ],
    ..INTERFACE
};

fn random_values(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &CRYPTO)?;
    need(vm, c, 1)?;
    let v = c.arg(vm, 0);
    let kind = v.as_object().map(|o| (o, &vm.heap.head(o).kind));
    let o = match kind {
        Some((o, Kind::Typed(t)))
            if !matches!(t.kind, ElemKind::F16 | ElemKind::F32 | ElemKind::F64) =>
        {
            o
        }
        Some((_, Kind::Typed(_) | Kind::DataView(_))) => {
            return Err(dom_error(
                vm,
                "TypeMismatchError",
                "Only arrays of whole numbers can be filled.",
            ))
        }
        _ => return Err(vm.type_error("The value is not a view of a buffer.")),
    };
    let n = vm.buffer_bytes(o).map_or(0, <[u8]>::len);
    if n > 65536 {
        return Err(quota_error(
            vm,
            "At most 65536 bytes can be asked for at once.",
            65536.0,
            n as f64,
        ));
    }
    vm.write_bytes(o, &random_bytes(n));
    Ok(v)
}
fn uuid(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &CRYPTO)?;
    Ok(vm.new_str(&random_uuid()))
}
/// A promise for the outcome of something that is done at once.
fn promise(vm: &mut Vm, r: Res<Value>) -> Res<Value> {
    crate::streams::as_promise(vm, r).map(Value::from)
}
fn hash(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = hash_now(vm, c);
    promise(vm, r)
}
fn hash_now(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &SUBTLE_CRYPTO)?;
    need(vm, c, 2)?;
    let mut name = c.arg(vm, 0);
    if name.is_object() {
        name = match conv::member(vm, name, "name")? {
            Some(v) => v,
            None => return Err(vm.type_error("The algorithm has no name.")),
        };
    }
    let name = vm.to_text(name)?;
    let data = c.arg(vm, 1);
    let data = crate::encoding::source(vm, data)?;
    match Sha::named(&name) {
        Some(kind) => Ok(vm.new_buffer(digest(kind, &data)).into()),
        None => Err(dom_error(
            vm,
            "NotSupportedError",
            "There is no such digest here.",
        )),
    }
}
/// Everything that needs keys. A page that has another way hears of it by the
/// promise, as it would for an algorithm that is not known.
fn no_keys(vm: &mut Vm, c: &Call) -> Res<Value> {
    let r = this_single(vm, c, &SUBTLE_CRYPTO).and_then(|()| {
        Err(dom_error(
            vm,
            "NotSupportedError",
            "Keys cannot be used here.",
        ))
    });
    promise(vm, r)
}

// ---- Screen ----

pub static SCREEN: Interface = Interface {
    name: "Screen",
    attrs: &[
        ro("availWidth", size).with(0),
        ro("availHeight", size).with(1),
        ro("width", size).with(0),
        ro("height", size).with(1),
        ro("colorDepth", size).with(2),
        ro("pixelDepth", size).with(2),
        ro("orientation", |vm, c| {
            this_single(vm, c, &SCREEN)?;
            let o = c.this.as_object().expect("just looked");
            let slot = page(vm).slots.slot_a;
            crate::idl::same(vm, o, slot, |vm| Ok(single(vm, &ORIENTATION).into()))
        }),
    ],
    ..INTERFACE
};
pub static ORIENTATION: Interface = Interface {
    name: "ScreenOrientation",
    parent: Some(&EVENT_TARGET),
    attrs: &[
        ro("type", |vm, c| {
            this_single(vm, c, &ORIENTATION)?;
            let o = &page(vm).options;
            let tall = o.height >= o.width;
            Ok(vm.new_str(if tall {
                "portrait-primary"
            } else {
                "landscape-primary"
            }))
        }),
        ro("angle", |vm, c| {
            this_single(vm, c, &ORIENTATION)?;
            Ok(Value::ZERO)
        }),
        crate::handler::on("onchange"),
    ],
    methods: &[
        op("lock", 1, |vm, _| {
            let e = exception(
                vm,
                "NotSupportedError",
                "The page cannot choose how the reader is held.",
            );
            promise(vm, Err(kobo_js::Throw(e)))
        }),
        op("unlock", 0, |vm, c| {
            this_single(vm, c, &ORIENTATION)?;
            Ok(Value::UNDEFINED)
        }),
    ],
    ..INTERFACE
};
fn size(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &SCREEN)?;
    let o = &page(vm).options;
    Ok(Value::from_u32(match c.data {
        0 => o.width,
        1 => o.height,
        _ => 24,
    }))
}

pub fn install(vm: &mut Vm) {
    install_crypto(vm);
    crate::idl::install(vm, &ORIENTATION);
    let screen = single(vm, &SCREEN);
    page(vm).part::<Singles>().0.push(screen);
    let g = vm.global;
    let screen = ro("screen", |vm, _| Ok(page(vm).part::<Singles>().0[2].into()));
    crate::idl::members(vm, g, &[screen.replaceable()], &[]);
}
/// What workers have of this too.
pub fn install_crypto(vm: &mut Vm) {
    let crypto = single(vm, &CRYPTO);
    let subtle = single(vm, &SUBTLE_CRYPTO);
    page(vm).part::<Singles>().0 = vec![crypto, subtle];
    let g = vm.global;
    let crypto = ro("crypto", |vm, _| Ok(page(vm).part::<Singles>().0[0].into()));
    crate::idl::members(vm, g, &[crypto], &[]);
    if crate::window::is_secure(vm) {
        let proto = crate::idl::install(vm, &CRYPTO);
        crate::idl::members(
            vm,
            proto,
            &[ro("subtle", |vm, c| {
                this_single(vm, c, &CRYPTO)?;
                Ok(page(vm).part::<Singles>().0[1].into())
            })],
            &[op("randomUUID", 0, uuid)],
        );
    }
}

#[derive(Default)]
struct Singles(Vec<Obj>);
impl crate::page::Part for Singles {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn trace(&self, m: &mut kobo_js::Marker) {
        self.0.iter().for_each(|&o| m.object(o));
    }
}

#[cfg(test)]
mod tests {
    use super::{random_bytes, random_uuid};

    #[test]
    fn no_two_random_values_are_the_same() {
        assert_ne!(random_bytes(16), random_bytes(16));
        assert_eq!(random_bytes(13).len(), 13);
        let a = random_uuid();
        assert_ne!(a, random_uuid());
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
    }
}

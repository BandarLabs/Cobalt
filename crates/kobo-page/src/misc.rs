//! `crypto` and `screen`.

use crate::error::dom_error;
use crate::event::EVENT_TARGET;
use crate::idl::{need, op, ro, single, this_single, Interface, INTERFACE};
use crate::page::page;
use kobo_js::data::{ElemKind, Kind};
use kobo_js::{Call, Obj, Res, Value, Vm};
use std::hash::{BuildHasher, RandomState};

// ---- Randomness ----

/// Bytes nobody can guess, as the system gives them. Where it gives none there
/// is still the key that the standard library asked it for, for its hash
/// tables; a keyed hash of a count is as good as the key.
pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut out = vec![0; n];
    if getrandom::getrandom(&mut out).is_ok() {
        return out;
    }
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
        op("digest", 2, crate::keys::run).with(11),
        op("encrypt", 3, crate::keys::run).with(0),
        op("decrypt", 3, crate::keys::run).with(1),
        op("sign", 3, crate::keys::run).with(2),
        op("verify", 4, crate::keys::run).with(3),
        op("generateKey", 3, crate::keys::run).with(4),
        op("deriveKey", 5, crate::keys::run).with(5),
        op("deriveBits", 2, crate::keys::run).with(6),
        op("importKey", 5, crate::keys::run).with(7),
        op("exportKey", 2, crate::keys::run).with(8),
        op("wrapKey", 4, crate::keys::run).with(9),
        op("unwrapKey", 7, crate::keys::run).with(10),
        op("getPublicKey", 2, crate::keys::run).with(12),
    ],
    statics: &[op("supports", 2, crate::keys::supports)],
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
    crate::isolation::own_bytes_only(vm, o.into())?;
    let n = vm.buffer_bytes(o).map_or(0, <[u8]>::len);
    if n > 65536 {
        let why = "At most 65536 bytes can be asked for at once.";
        return Err(dom_error(vm, "QuotaExceededError", why));
    }
    vm.write_bytes(o, &random_bytes(n));
    Ok(v)
}
fn uuid(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &CRYPTO)?;
    Ok(vm.new_str(&random_uuid()))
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
/// The ways of holding it that a page may name.
const WAYS_UP: [&str; 8] = [
    "any",
    "natural",
    "landscape",
    "portrait",
    "portrait-primary",
    "portrait-secondary",
    "landscape-primary",
    "landscape-secondary",
];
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
        op("lock", 1, |vm, c| {
            crate::idl::promised(vm, |vm| {
                this_single(vm, c, &ORIENTATION)?;
                need(vm, c, 1)?;
                let way = c.arg(vm, 0);
                let way = crate::conv::text(vm, way)?.to_str();
                if !WAYS_UP.contains(&&*way) {
                    return Err(vm.type_error("There is no such way to hold it."));
                }
                let why = "The page cannot choose how the reader is held.";
                Err(dom_error(vm, "NotSupportedError", why))
            })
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
    let p = page(vm);
    // A window that is no longer shown is on no screen.
    let is_shown = crate::frame::is_live(p, p.realm);
    let o = &p.options;
    Ok(Value::from_u32(match c.data {
        0 | 1 if !is_shown => 0,
        0 => o.width,
        1 => o.height,
        _ => 24,
    }))
}

pub fn install(vm: &mut Vm) {
    install_crypto(vm);
    crate::idl::install(vm, &ORIENTATION);
    let screen = single(vm, &SCREEN);
    page(vm).part::<Singles>().screen = screen;
    let g = vm.global;
    let screen = ro("screen", |vm, _| {
        Ok(page(vm).part::<Singles>().screen.into())
    });
    crate::idl::members(vm, g, &[screen.replaceable()], &[]);
}
/// What workers have of this too.
pub fn install_crypto(vm: &mut Vm) {
    let crypto = single(vm, &CRYPTO);
    page(vm).part::<Singles>().crypto = crypto;
    let g = vm.global;
    let crypto = ro("crypto", |vm, _| {
        Ok(page(vm).part::<Singles>().crypto.into())
    });
    crate::idl::members(vm, g, &[crypto], &[]);
    if crate::window::is_secure(vm) {
        crate::idl::install(vm, &crate::keys::CRYPTO_KEY);
        let subtle = single(vm, &SUBTLE_CRYPTO);
        page(vm).part::<Singles>().subtle = subtle;
        let proto = crate::idl::install(vm, &CRYPTO);
        crate::idl::members(
            vm,
            proto,
            &[ro("subtle", |vm, c| {
                this_single(vm, c, &CRYPTO)?;
                Ok(page(vm).part::<Singles>().subtle.into())
            })],
            &[op("randomUUID", 0, uuid)],
        );
    }
}

/// By name, as a page that is not safe has no `subtle`.
struct Singles {
    crypto: Obj,
    subtle: Obj,
    screen: Obj,
}
impl Default for Singles {
    fn default() -> Self {
        let [crypto, subtle, screen] = [Obj::NONE; 3];
        Singles {
            crypto,
            subtle,
            screen,
        }
    }
}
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
        let all = [self.crypto, self.subtle, self.screen];
        let there = all.into_iter().filter(|o| !o.is_none());
        there.for_each(|o| m.object(o));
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

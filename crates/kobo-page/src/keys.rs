//! `crypto.subtle` with keys: seals and opens, signs and checks, and makes keys
//! of other secrets.
//!
//! Everything is done at once and told by a promise. The ciphers and curves are
//! those of well-known libraries; what stands here is which key may be used
//! for what, and how keys are written down. RSA is there with the keys of
//! others only, which is what pages do with it that check who a visitor is or
//! seal a password. A page that wants one of its own hears that there is none.

mod ciphers;
mod curve;
mod der;
mod rsa;
#[cfg(test)]
mod tests;

use crate::cloning::{Cloner, Packed};
use crate::conv;
use crate::digest::{digest, Sha};
use crate::encoding::{base64, source};
use crate::error::dom_error;
use crate::idl::{illegal_this, new_object, ro, Interface, INTERFACE};
use crate::streams::as_promise;
use curve::Curve;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use rsa::Public;
use std::any::Any;
use std::rc::Rc;

/// What a key is for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Alg {
    Cbc,
    Ctr,
    Gcm,
    Wrap,
    Hmac(Sha),
    Pbkdf2,
    Hkdf,
    Ecdsa(Curve),
    Ecdh(Curve),
    /// RSASSA-PKCS1-v1_5
    Rsa(Sha),
    Pss(Sha),
    Oaep(Sha),
}
#[derive(Clone, PartialEq)]
enum Stuff {
    Bytes(Vec<u8>),
    Point(Vec<u8>),
    /// With the point that belongs to it.
    Secret(Vec<u8>, Vec<u8>),
    Rsa(Public),
}
#[derive(Clone)]
struct Raw {
    alg: Alg,
    stuff: Stuff,
    extractable: bool,
    /// One bit for each of [`USES`].
    uses: u8,
}
const USES: [&str; 8] = [
    "encrypt",
    "decrypt",
    "sign",
    "verify",
    "deriveKey",
    "deriveBits",
    "wrapKey",
    "unwrapKey",
];
const ENCRYPT: u8 = 1;
const DECRYPT: u8 = 2;
const SIGN: u8 = 4;
const VERIFY: u8 = 8;
const DERIVE_KEY: u8 = 16;
const DERIVE_BITS: u8 = 32;
const WRAP: u8 = 64;
const UNWRAP: u8 = 128;

/// A key as a script holds it, with the objects that describe it.
struct Key(Raw, Value, Value);
impl HostData for Key {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.1);
        m.value(self.2);
    }
}
pub static CRYPTO_KEY: Interface = Interface {
    name: "CryptoKey",
    attrs: &[
        ro("type", describe).with(0),
        ro("extractable", describe).with(1),
        ro("algorithm", describe).with(2),
        ro("usages", describe).with(3),
    ],
    ..INTERFACE
};
fn describe(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(k) = vm.host_data::<Key>(c.this) else {
        return illegal_this(vm);
    };
    Ok(match c.data {
        0 => {
            let kind = k.0.kind();
            vm.new_str(kind)
        }
        1 => Value::bool(k.0.extractable),
        2 => k.1,
        _ => k.2,
    })
}
/// Keys go to other windows and into databases, whether or not a script may
/// see what is in them.
pub static CLONER: Cloner = Cloner {
    pack: |vm, o| {
        let k = vm.host_data::<Key>(o.into());
        Ok(k.map(|k| Rc::new(k.0.clone()) as Packed))
    },
    unpack: |vm, p| match p.downcast_ref::<Raw>() {
        Some(k) => new_key(vm, k.clone()).map(Some),
        None => Ok(None),
    },
};

impl Alg {
    fn name(self) -> &'static str {
        match self {
            Alg::Cbc => "AES-CBC",
            Alg::Ctr => "AES-CTR",
            Alg::Gcm => "AES-GCM",
            Alg::Wrap => "AES-KW",
            Alg::Hmac(_) => "HMAC",
            Alg::Pbkdf2 => "PBKDF2",
            Alg::Hkdf => "HKDF",
            Alg::Ecdsa(_) => "ECDSA",
            Alg::Ecdh(_) => "ECDH",
            Alg::Rsa(_) => "RSASSA-PKCS1-v1_5",
            Alg::Pss(_) => "RSA-PSS",
            Alg::Oaep(_) => "RSA-OAEP",
        }
    }
    fn is_aes(self) -> bool {
        matches!(self, Alg::Cbc | Alg::Ctr | Alg::Gcm | Alg::Wrap)
    }
    fn curve(self) -> Option<Curve> {
        match self {
            Alg::Ecdsa(c) | Alg::Ecdh(c) => Some(c),
            _ => None,
        }
    }
    /// What such a key can do at all, a public one or another.
    fn uses(self, public: bool) -> u8 {
        match (self, public) {
            (Alg::Cbc | Alg::Ctr | Alg::Gcm, _) => ENCRYPT | DECRYPT | WRAP | UNWRAP,
            (Alg::Wrap, _) => WRAP | UNWRAP,
            (Alg::Hmac(_), _) => SIGN | VERIFY,
            (Alg::Pbkdf2 | Alg::Hkdf, _) => DERIVE_KEY | DERIVE_BITS,
            (Alg::Ecdsa(_) | Alg::Rsa(_) | Alg::Pss(_), true) => VERIFY,
            (Alg::Ecdsa(_) | Alg::Rsa(_) | Alg::Pss(_), false) => SIGN,
            (Alg::Ecdh(_), true) => 0,
            (Alg::Ecdh(_), false) => DERIVE_KEY | DERIVE_BITS,
            (Alg::Oaep(_), true) => ENCRYPT | WRAP,
            (Alg::Oaep(_), false) => DECRYPT | UNWRAP,
        }
    }
    /// What it is called in a JSON Web Key.
    fn web_name(self, size: usize) -> Option<String> {
        let of = |sha: Sha| sha.sizes().0;
        Some(match self {
            Alg::Cbc => format!("A{}CBC", size * 8),
            Alg::Ctr => format!("A{}CTR", size * 8),
            Alg::Gcm => format!("A{}GCM", size * 8),
            Alg::Wrap => format!("A{}KW", size * 8),
            Alg::Hmac(Sha::One) => "HS1".into(),
            Alg::Hmac(s) => format!("HS{}", of(s)),
            Alg::Rsa(Sha::One) => "RS1".into(),
            Alg::Rsa(s) => format!("RS{}", of(s)),
            Alg::Pss(Sha::One) => "PS1".into(),
            Alg::Pss(s) => format!("PS{}", of(s)),
            Alg::Oaep(Sha::One) => "RSA-OAEP".into(),
            Alg::Oaep(s) => format!("RSA-OAEP-{}", of(s)),
            _ => return None,
        })
    }
}
impl Raw {
    fn kind(&self) -> &'static str {
        match self.stuff {
            Stuff::Bytes(_) => "secret",
            Stuff::Secret(..) => "private",
            Stuff::Point(_) | Stuff::Rsa(_) => "public",
        }
    }
}

// ---- What scripts give ----

fn wrong<T>(vm: &mut Vm, name: &str, why: &str) -> Res<T> {
    Err(dom_error(vm, name, why))
}
fn some<T>(vm: &mut Vm, v: Option<T>, name: &str, why: &str) -> Res<T> {
    match v {
        Some(v) => Ok(v),
        None => wrong(vm, name, why),
    }
}
/// The name of an algorithm in capital letters.
fn name_of(vm: &mut Vm, v: Value) -> Res<String> {
    let name = if v.is_object() {
        must(vm, v, "name")?
    } else {
        v
    };
    Ok(vm.to_text(name)?.to_ascii_uppercase())
}
fn must(vm: &mut Vm, v: Value, name: &str) -> Res<Value> {
    match conv::member(vm, v, name)? {
        Some(v) => Ok(v),
        None => Err(vm.type_error(&format!("The algorithm needs '{name}'."))),
    }
}
fn bytes_in(vm: &mut Vm, v: Value, name: &str) -> Res<Vec<u8>> {
    let v = must(vm, v, name)?;
    source(vm, v)
}
fn number_in(vm: &mut Vm, v: Value, name: &str) -> Res<Option<u32>> {
    match conv::member(vm, v, name)? {
        Some(n) => {
            let n = conv::double(vm, n)?;
            if !(0.0..=f64::from(u32::MAX)).contains(&n) {
                return Err(vm.type_error(&format!("The number '{name}' is out of range.")));
            }
            Ok(Some(n as u32))
        }
        None => Ok(None),
    }
}
fn sha_in(vm: &mut Vm, v: Value) -> Res<Sha> {
    let v = must(vm, v, "hash")?;
    let name = name_of(vm, v)?;
    some(
        vm,
        Sha::named(&name),
        "NotSupportedError",
        "There is no such digest here.",
    )
}
fn curve_in(vm: &mut Vm, v: Value) -> Res<Curve> {
    let v = must(vm, v, "namedCurve")?;
    let name = vm.to_text(v)?;
    some(
        vm,
        Curve::named(&name),
        "NotSupportedError",
        "There is no such curve here.",
    )
}
/// The algorithm of a key that is made or read. The length is that of the key
/// in bits, where one is given.
fn alg_in(vm: &mut Vm, v: Value) -> Res<(Alg, Option<u32>)> {
    let name = name_of(vm, v)?;
    // A name alone is an algorithm that needs nothing else.
    let v = if v.is_object() { v } else { Value::UNDEFINED };
    let alg = match &*name {
        "AES-CBC" => Alg::Cbc,
        "AES-CTR" => Alg::Ctr,
        "AES-GCM" => Alg::Gcm,
        "AES-KW" => Alg::Wrap,
        "HMAC" => Alg::Hmac(sha_in(vm, v)?),
        "PBKDF2" => Alg::Pbkdf2,
        "HKDF" => Alg::Hkdf,
        "ECDSA" => Alg::Ecdsa(curve_in(vm, v)?),
        "ECDH" => Alg::Ecdh(curve_in(vm, v)?),
        "RSASSA-PKCS1-V1_5" => Alg::Rsa(sha_in(vm, v)?),
        "RSA-PSS" => Alg::Pss(sha_in(vm, v)?),
        "RSA-OAEP" => Alg::Oaep(sha_in(vm, v)?),
        _ => return wrong(vm, "NotSupportedError", "There is no such algorithm here."),
    };
    Ok((alg, number_in(vm, v, "length")?))
}
fn uses_in(vm: &mut Vm, v: Value) -> Res<u8> {
    let mut uses = 0;
    for u in conv::sequence(vm, v)? {
        let u = vm.to_text(u)?;
        match USES.iter().position(|n| *n == &*u) {
            Some(i) => uses |= 1 << i,
            None => return Err(vm.type_error(&format!("'{u}' is not a use of a key."))),
        }
    }
    Ok(uses)
}
fn key_in(vm: &mut Vm, v: Value) -> Res<Raw> {
    match vm.host_data::<Key>(v) {
        Some(k) => Ok(k.0.clone()),
        None => Err(vm.type_error("The value is not a CryptoKey.")),
    }
}
/// A key that may be used for this, with this algorithm.
fn key_for(vm: &mut Vm, v: Value, name: &str, wanted: u8) -> Res<Raw> {
    let k = key_in(vm, v)?;
    if !k.alg.name().eq_ignore_ascii_case(name) {
        return wrong(
            vm,
            "InvalidAccessError",
            "The key is for another algorithm.",
        );
    }
    if k.uses & wanted == 0 {
        return wrong(vm, "InvalidAccessError", "The key is not for this use.");
    }
    Ok(k)
}

// ---- Keys and their descriptions ----

fn words(vm: &mut Vm, uses: u8) -> Vec<Value> {
    let all = USES.iter().enumerate().filter(|u| uses >> u.0 & 1 == 1);
    all.map(|u| vm.new_str(u.1)).collect()
}
fn new_key(vm: &mut Vm, k: Raw) -> Res<Value> {
    let name = vm.new_str(k.alg.name());
    vm.root(name);
    let mut all = vec![("name", name)];
    let named = |vm: &mut Vm, n: &str| {
        let v = vm.new_str(n);
        vm.root(v)
    };
    let sha = match k.alg {
        Alg::Hmac(s) | Alg::Rsa(s) | Alg::Pss(s) | Alg::Oaep(s) => Some(s),
        _ => None,
    };
    if let Some(s) = sha {
        let s = named(vm, s.name());
        let hash = conv::dict(vm, &[("name", s)]);
        all.push(("hash", vm.root(hash.into())));
    }
    if let Some(c) = k.alg.curve() {
        all.push(("namedCurve", named(vm, c.name())));
    }
    match &k.stuff {
        Stuff::Bytes(b) if k.alg.is_aes() || matches!(k.alg, Alg::Hmac(_)) => {
            all.push(("length", Value::from_usize(b.len() * 8)));
        }
        Stuff::Rsa(p) => {
            all.push(("modulusLength", Value::from_usize(p.bits())));
            let e = vm.new_buffer(p.e.clone());
            vm.root(e.into());
            let view = vm.intern("Uint8Array");
            let view = vm.get(vm.global, view)?;
            let e = match view.as_object() {
                Some(view) => vm.construct(view, &[e.into()], view)?,
                None => e.into(),
            };
            all.push(("publicExponent", vm.root(e)));
        }
        _ => {}
    }
    let algorithm = conv::dict(vm, &all);
    vm.root(algorithm.into());
    let uses = words(vm, k.uses);
    let uses = vm.new_array(uses);
    vm.root(uses.into());
    let key = Key(k, algorithm.into(), uses.into());
    let key = new_object(vm, &CRYPTO_KEY, key);
    Ok(vm.root(key.into()))
}
/// A key as it is when its uses fit it.
fn checked(vm: &mut Vm, k: Raw) -> Res<Value> {
    let public = k.kind() == "public";
    if k.uses & !k.alg.uses(public) != 0 {
        return wrong(vm, "SyntaxError", "Such a key cannot be used for that.");
    }
    if k.uses == 0 && !public {
        return wrong(vm, "SyntaxError", "The key would be of no use.");
    }
    new_key(vm, k)
}
fn random(vm: &mut Vm, size: usize) -> Res<Vec<u8>> {
    let mut out = vec![0; size];
    let is = getrandom::getrandom(&mut out).ok().map(|()| out);
    some(
        vm,
        is,
        "OperationError",
        "The system gives no random numbers.",
    )
}
fn aes_size(vm: &mut Vm, bits: Option<u32>) -> Res<usize> {
    let size = bits.filter(|b| matches!(b, 128 | 192 | 256));
    some(
        vm,
        size,
        "OperationError",
        "A key has 128, 192 or 256 bits.",
    )
    .map(|b| b as usize / 8)
}

fn generate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, bits) = {
        let v = c.arg(vm, 0);
        alg_in(vm, v)?
    };
    let (extractable, uses) = (c.arg(vm, 1), c.arg(vm, 2));
    let extractable = vm.truthy(extractable);
    let uses = uses_in(vm, uses)?;
    if let Some(curve) = alg.curve() {
        let both = alg.uses(true) | alg.uses(false);
        if uses & !both != 0 || uses & alg.uses(false) == 0 {
            return wrong(vm, "SyntaxError", "Such a key cannot be used for that.");
        }
        let secret = curve.new_secret();
        let point = curve.point_of(&secret).unwrap_or_default();
        let public = Raw {
            alg,
            stuff: Stuff::Point(point.clone()),
            extractable: true,
            uses: uses & alg.uses(true),
        };
        let private = Raw {
            alg,
            stuff: Stuff::Secret(secret, point),
            extractable,
            uses: uses & alg.uses(false),
        };
        let public = new_key(vm, public)?;
        let private = new_key(vm, private)?;
        let both = [("privateKey", private), ("publicKey", public)];
        return Ok(conv::dict(vm, &both).into());
    }
    if uses & !alg.uses(false) != 0 {
        return wrong(vm, "SyntaxError", "Such a key cannot be used for that.");
    }
    let size = match alg {
        Alg::Hmac(sha) => match bits {
            Some(b) if b % 8 != 0 || b == 0 || b > 1 << 20 => {
                return wrong(vm, "OperationError", "A key has whole bytes.")
            }
            Some(b) => b as usize / 8,
            None => sha.sizes().1 / 8,
        },
        a if a.is_aes() => aes_size(vm, bits)?,
        _ => return wrong(vm, "NotSupportedError", "Such keys are not made here."),
    };
    let stuff = Stuff::Bytes(random(vm, size)?);
    checked(
        vm,
        Raw {
            alg,
            stuff,
            extractable,
            uses,
        },
    )
}

// ---- Keys written down ----

const FORMATS: [&str; 4] = ["raw", "pkcs8", "spki", "jwk"];
fn format_in(vm: &mut Vm, v: Value) -> Res<&'static str> {
    let f = vm.to_text(v)?;
    match FORMATS.iter().find(|x| **x == &*f) {
        Some(f) => Ok(f),
        None => Err(vm.type_error(&format!("'{f}' is not a form of keys."))),
    }
}
fn to_web(bytes: &[u8]) -> String {
    let t = base64(bytes).replace('+', "-").replace('/', "_");
    t.trim_end_matches('=').into()
}
fn from_web(vm: &mut Vm, key: Value, name: &str) -> Res<Option<Vec<u8>>> {
    let Some(t) = conv::member(vm, key, name)? else {
        return Ok(None);
    };
    let t = vm.to_text(t)?.replace('-', "+").replace('_', "/");
    Ok(crate::encoding::from_base64(t.encode_utf16()))
}
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
fn rsa_from_spki(bytes: &[u8]) -> Option<Public> {
    let mut key = der::Reader(bytes).list()?;
    (key.list()?.take(der::NAME)? == RSA).then_some(())?;
    let mut numbers = der::Reader(key.take(der::BITS)?.strip_prefix(&[0])?).list()?;
    Public::new(numbers.take(der::NUMBER)?, numbers.take(der::NUMBER)?)
}
fn rsa_to_spki(k: &Public) -> Vec<u8> {
    let numbers = der::part(der::LIST, &[&der::number(&k.n), &der::number(&k.e)]);
    let bits = der::part(der::BITS, &[&[0], &numbers]);
    let (name, none) = (der::part(der::NAME, &[RSA]), der::part(der::NULL, &[]));
    der::part(der::LIST, &[&der::part(der::LIST, &[&name, &none]), &bits])
}

/// Reads a key. `data` is an object for a JSON Web Key and bytes otherwise.
fn read_key(
    vm: &mut Vm,
    format: &str,
    data: Value,
    (alg, bits): (Alg, Option<u32>),
    extractable: bool,
    uses: u8,
) -> Res<Value> {
    if format == "jwk" {
        if !data.is_object() {
            return Err(vm.type_error("A key of this form is an object."));
        }
        return read_web_key(vm, data, (alg, bits), extractable, uses);
    }
    let bytes = source(vm, data)?;
    let bad = "The key cannot be read.";
    let stuff = match (alg, format) {
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "raw") => c.point(&bytes).map(Stuff::Point),
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "spki") => c.from_spki(&bytes).map(Stuff::Point),
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "pkcs8") => c
            .from_pkcs8(&bytes)
            .and_then(|s| c.point_of(&s).map(|p| Stuff::Secret(s, p))),
        (Alg::Rsa(_) | Alg::Pss(_) | Alg::Oaep(_), "spki") => rsa_from_spki(&bytes).map(Stuff::Rsa),
        (Alg::Rsa(_) | Alg::Pss(_) | Alg::Oaep(_), _) => {
            return wrong(vm, "NotSupportedError", "Only public RSA keys work here.")
        }
        (_, "raw") => secret_of(alg, bits, bytes).map(Stuff::Bytes),
        _ => return wrong(vm, "NotSupportedError", "Such keys have another form."),
    };
    let stuff = some(vm, stuff, "DataError", bad)?;
    if matches!(alg, Alg::Pbkdf2 | Alg::Hkdf) && extractable {
        return wrong(vm, "SyntaxError", "Such a key cannot be taken out again.");
    }
    checked(
        vm,
        Raw {
            alg,
            stuff,
            extractable,
            uses,
        },
    )
}
/// The bytes of a secret key if there are as many as there should be.
fn secret_of(alg: Alg, bits: Option<u32>, bytes: Vec<u8>) -> Option<Vec<u8>> {
    let is_good = match alg {
        Alg::Hmac(_) => !bytes.is_empty() && bits.is_none_or(|b| b as usize == bytes.len() * 8),
        a if a.is_aes() => matches!(bytes.len(), 16 | 24 | 32),
        _ => true,
    };
    is_good.then_some(bytes)
}
fn read_web_key(
    vm: &mut Vm,
    key: Value,
    (alg, bits): (Alg, Option<u32>),
    extractable: bool,
    uses: u8,
) -> Res<Value> {
    let text = |vm: &mut Vm, name: &str| -> Res<Option<String>> {
        match conv::member(vm, key, name)? {
            Some(v) => Ok(Some(vm.to_text(v)?.to_string())),
            None => Ok(None),
        }
    };
    let kind = text(vm, "kty")?.unwrap_or_default();
    let (named, purpose) = (text(vm, "alg")?, text(vm, "use")?);
    let stuff = match (alg, &*kind) {
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "EC") => {
            let same = text(vm, "crv")?.as_deref() == Some(c.name());
            let (x, y) = (from_web(vm, key, "x")?, from_web(vm, key, "y")?);
            let has_secret = conv::member(vm, key, "d")?.is_some();
            let d = from_web(vm, key, "d")?;
            let point = x.zip(y).filter(|_| same).and_then(|(x, y)| {
                let is_whole = x.len() == c.size() && y.len() == c.size();
                is_whole.then(|| [&[4], &*x, &*y].concat())
            });
            let point = point.and_then(|p| c.point(&p));
            match (point, d) {
                (Some(p), Some(d)) => {
                    let is = c.point_of(&d).is_some_and(|q| q == p);
                    is.then_some(Stuff::Secret(d, p))
                }
                (Some(p), None) if !has_secret => Some(Stuff::Point(p)),
                _ => None,
            }
        }
        (Alg::Rsa(_) | Alg::Pss(_) | Alg::Oaep(_), "RSA") => {
            if conv::member(vm, key, "d")?.is_some() {
                return wrong(vm, "NotSupportedError", "Only public RSA keys work here.");
            }
            let (n, e) = (from_web(vm, key, "n")?, from_web(vm, key, "e")?);
            n.zip(e)
                .and_then(|(n, e)| Public::new(&n, &e))
                .map(Stuff::Rsa)
        }
        (_, "oct") if alg.is_aes() || matches!(alg, Alg::Hmac(_)) => {
            let k = from_web(vm, key, "k")?;
            k.and_then(|k| secret_of(alg, bits, k)).map(Stuff::Bytes)
        }
        _ => None,
    };
    let size = match &stuff {
        Some(Stuff::Bytes(b)) => b.len(),
        _ => 0,
    };
    let is_named = match (alg.web_name(size), named) {
        (Some(own), Some(named)) => own == named,
        _ => true,
    };
    let meant = match alg {
        Alg::Ecdsa(_) | Alg::Rsa(_) | Alg::Pss(_) | Alg::Hmac(_) => "sig",
        _ => "enc",
    };
    let is_meant = uses == 0 || purpose.is_none_or(|u| u == meant);
    let ops = match conv::member(vm, key, "key_ops")? {
        Some(o) => {
            let mut all = 0;
            for o in conv::sequence(vm, o)? {
                let o = vm.to_text(o)?;
                all |= USES.iter().position(|u| *u == &*o).map_or(0, |i| 1 << i);
            }
            all
        }
        None => u8::MAX,
    };
    let ext = match conv::member(vm, key, "ext")? {
        Some(e) => vm.truthy(e),
        None => true,
    };
    let fits = is_named && is_meant && uses & !ops == 0 && (ext || !extractable);
    let stuff = some(
        vm,
        stuff.filter(|_| fits),
        "DataError",
        "The key cannot be read.",
    )?;
    checked(
        vm,
        Raw {
            alg,
            stuff,
            extractable,
            uses,
        },
    )
}
fn write_key(vm: &mut Vm, format: &str, k: &Raw) -> Res<Value> {
    if !k.extractable {
        return wrong(vm, "InvalidAccessError", "The key is not to be taken out.");
    }
    let bytes = match (&k.stuff, format, k.alg.curve()) {
        (_, "jwk", _) => return write_web_key(vm, k).map(Value::from),
        (Stuff::Bytes(b), "raw", _) => b.clone(),
        (Stuff::Point(p), "raw", _) => p.clone(),
        (Stuff::Point(p), "spki", Some(c)) => c.to_spki(p),
        (Stuff::Secret(s, p), "pkcs8", Some(c)) => c.to_pkcs8(s, p),
        (Stuff::Rsa(p), "spki", _) => rsa_to_spki(p),
        (Stuff::Bytes(_), ..) => {
            return wrong(vm, "NotSupportedError", "Such keys have another form.")
        }
        _ => return wrong(vm, "InvalidAccessError", "Such keys have another form."),
    };
    Ok(vm.new_buffer(bytes).into())
}
fn write_web_key(vm: &mut Vm, k: &Raw) -> Res<Obj> {
    let mut all: Vec<(&str, String)> = Vec::new();
    let mut size = 0;
    let halves = |p: &[u8]| {
        let (x, y) = p[1..].split_at(p.len() / 2);
        (to_web(x), to_web(y))
    };
    match &k.stuff {
        Stuff::Bytes(b) => {
            size = b.len();
            all.extend([("kty", "oct".into()), ("k", to_web(b))]);
        }
        Stuff::Point(p) | Stuff::Secret(_, p) => {
            let (x, y) = halves(p);
            let curve = k.alg.curve().map_or("", Curve::name);
            all.extend([
                ("kty", "EC".into()),
                ("crv", curve.into()),
                ("x", x),
                ("y", y),
            ]);
            if let Stuff::Secret(d, _) = &k.stuff {
                all.push(("d", to_web(d)));
            }
        }
        Stuff::Rsa(p) => {
            all.extend([
                ("kty", "RSA".into()),
                ("n", to_web(&p.n)),
                ("e", to_web(&p.e)),
            ]);
        }
    }
    all.extend(k.alg.web_name(size).map(|n| ("alg", n)));
    let mut out = Vec::new();
    for (name, t) in all {
        let t = vm.new_str(&t);
        out.push((name, vm.root(t)));
    }
    let uses = words(vm, k.uses);
    let uses = vm.new_array(uses);
    out.push(("key_ops", vm.root(uses.into())));
    out.push(("ext", Value::TRUE));
    let o = conv::dict(vm, &out);
    vm.root(o.into());
    Ok(o)
}
fn import(vm: &mut Vm, c: &Call) -> Res<Value> {
    let format = c.arg(vm, 0);
    let format = format_in(vm, format)?;
    let (data, alg) = (c.arg(vm, 1), c.arg(vm, 2));
    let alg = alg_in(vm, alg)?;
    let (extractable, uses) = (c.arg(vm, 3), c.arg(vm, 4));
    let extractable = vm.truthy(extractable);
    let uses = uses_in(vm, uses)?;
    read_key(vm, format, data, alg, extractable, uses)
}
fn export(vm: &mut Vm, c: &Call) -> Res<Value> {
    let format = c.arg(vm, 0);
    let format = format_in(vm, format)?;
    let key = c.arg(vm, 1);
    let key = key_in(vm, key)?;
    if matches!(key.alg, Alg::Pbkdf2 | Alg::Hkdf) {
        return wrong(vm, "NotSupportedError", "Such a key cannot be taken out.");
    }
    write_key(vm, format, &key)
}

// ---- What is done with them ----

/// Seals or opens. `wanted` are the uses that allow it.
fn cipher(vm: &mut Vm, alg: Value, key: Value, wanted: u8, data: Value) -> Res<Vec<u8>> {
    let seals = wanted & (ENCRYPT | WRAP) != 0;
    let data = source(vm, data)?;
    let name = name_of(vm, alg)?;
    let failed = "The data cannot be brought into the other form.";
    let block = |vm: &mut Vm, member: &str| -> Res<[u8; 16]> {
        let b = bytes_in(vm, alg, member)?;
        let b = b.try_into().ok();
        some(vm, b, "OperationError", "A block has 16 bytes.")
    };
    let out = match &*name {
        "AES-CBC" => {
            let iv = block(vm, "iv")?;
            let k = key_for(vm, key, &name, wanted)?;
            ciphers::cbc(k.stuff.bytes(), &iv, &data, seals)
        }
        "AES-CTR" => {
            let start = block(vm, "counter")?;
            let bits = number_in(vm, alg, "length")?;
            let k = key_for(vm, key, &name, wanted)?;
            let bits = bits.filter(|b| (1..=128).contains(b));
            bits.and_then(|b| ciphers::ctr(k.stuff.bytes(), &start, b, &data))
        }
        "AES-GCM" => {
            let iv = bytes_in(vm, alg, "iv")?;
            let beside = match conv::member(vm, alg, "additionalData")? {
                Some(b) => source(vm, b)?,
                None => Vec::new(),
            };
            let tag = number_in(vm, alg, "tagLength")?.unwrap_or(128);
            let k = key_for(vm, key, &name, wanted)?;
            if !matches!(tag, 32 | 64 | 96 | 104 | 112 | 120 | 128) {
                return wrong(vm, "OperationError", "The tag has a wrong length.");
            }
            ciphers::gcm(
                k.stuff.bytes(),
                &iv,
                &beside,
                tag as usize / 8,
                &data,
                seals,
            )
        }
        "RSA-OAEP" => {
            let label = match conv::member(vm, alg, "label")? {
                Some(b) => source(vm, b)?,
                None => Vec::new(),
            };
            let k = key_for(vm, key, &name, wanted)?;
            match (&k.stuff, k.alg) {
                (Stuff::Rsa(p), Alg::Oaep(sha)) => {
                    let seed = random(vm, sha.sizes().0 / 8)?;
                    p.seal(sha, &label, &data, &seed)
                }
                _ => None,
            }
        }
        _ => return wrong(vm, "NotSupportedError", "There is no such algorithm here."),
    };
    some(vm, out, "OperationError", failed)
}
impl Stuff {
    fn bytes(&self) -> &[u8] {
        match self {
            Stuff::Bytes(b) | Stuff::Point(b) | Stuff::Secret(b, _) => b,
            Stuff::Rsa(p) => &p.n,
        }
    }
}
fn encrypt(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key, data) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let out = cipher(vm, alg, key, ENCRYPT, data)?;
    Ok(vm.new_buffer(out).into())
}
fn decrypt(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key, data) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let out = cipher(vm, alg, key, DECRYPT, data)?;
    Ok(vm.new_buffer(out).into())
}
/// Signs, or looks whether a signature is good when there is one.
fn signature(vm: &mut Vm, c: &Call, given: Option<Vec<u8>>, data: Vec<u8>) -> Res<Value> {
    let (alg, key) = (c.arg(vm, 0), c.arg(vm, 1));
    let name = name_of(vm, alg)?;
    let sha = match &*name {
        "ECDSA" => Some(sha_in(vm, alg)?),
        "HMAC" | "RSASSA-PKCS1-V1_5" => None,
        "RSA-PSS" => None,
        _ => return wrong(vm, "NotSupportedError", "There is no such algorithm here."),
    };
    let salt = match &*name {
        "RSA-PSS" => {
            must(vm, alg, "saltLength")?;
            number_in(vm, alg, "saltLength")?.unwrap_or(0) as usize
        }
        _ => 0,
    };
    let wanted = if given.is_some() { VERIFY } else { SIGN };
    let k = key_for(vm, key, &name, wanted)?;
    let is_good = match (k.alg, &k.stuff, given) {
        (Alg::Hmac(sha), Stuff::Bytes(b), given) => {
            let own = ciphers::mac(sha, b, &data).unwrap_or_default();
            match given {
                Some(g) => ciphers::same(&own, &g),
                None => return Ok(vm.new_buffer(own).into()),
            }
        }
        (Alg::Ecdsa(curve), Stuff::Secret(s, _), None) => {
            let hash = digest(sha.unwrap_or(Sha::S256), &data);
            let out = curve.sign(s, &hash);
            let out = some(vm, out, "OperationError", "The data cannot be signed.")?;
            return Ok(vm.new_buffer(out).into());
        }
        (Alg::Ecdsa(curve), Stuff::Point(p), Some(g)) => {
            let hash = digest(sha.unwrap_or(Sha::S256), &data);
            curve.signed(p, &hash, &g)
        }
        (Alg::Rsa(sha), Stuff::Rsa(p), Some(g)) => p.signed(sha, &data, &g),
        (Alg::Pss(sha), Stuff::Rsa(p), Some(g)) => p.signed_pss(sha, salt, &data, &g),
        _ => return wrong(vm, "InvalidAccessError", "The key is not for this use."),
    };
    Ok(Value::bool(is_good))
}
fn sign(vm: &mut Vm, c: &Call) -> Res<Value> {
    let data = c.arg(vm, 2);
    let data = source(vm, data)?;
    signature(vm, c, None, data)
}
fn verify(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (given, data) = (c.arg(vm, 2), c.arg(vm, 3));
    let given = source(vm, given)?;
    let data = source(vm, data)?;
    signature(vm, c, Some(given), data)
}

/// Rounds of a digest that may be asked for in one go. More would hold up a
/// small machine for longer than anybody waits.
const ROUNDS: u64 = 20_000_000;
/// Makes so many bits of a secret, or as many as there are.
fn derive(vm: &mut Vm, alg: Value, key: Value, wanted: u8, bits: Option<u32>) -> Res<Vec<u8>> {
    let name = name_of(vm, alg)?;
    let odd = "Only whole bytes can be made.";
    match &*name {
        "ECDH" => {
            let other = must(vm, alg, "public")?;
            let other = key_in(vm, other)?;
            let k = key_for(vm, key, &name, wanted)?;
            let (Some(curve), Stuff::Secret(own, _)) = (k.alg.curve(), &k.stuff) else {
                return wrong(vm, "InvalidAccessError", "The key is not a secret one.");
            };
            let point = match other.stuff {
                Stuff::Point(p) if other.alg == k.alg => p,
                _ => {
                    return wrong(
                        vm,
                        "InvalidAccessError",
                        "The other key does not go with it.",
                    )
                }
            };
            let mut out = curve.shared(own, &point).unwrap_or_default();
            if let Some(bits) = bits {
                let size = (bits % 8 == 0).then_some(bits as usize / 8);
                let size = size.filter(|&s| s <= out.len());
                let size = some(vm, size, "OperationError", "There are not so many bits.")?;
                out.truncate(size);
            }
            Ok(out)
        }
        "HKDF" | "PBKDF2" => {
            let sha = sha_in(vm, alg)?;
            let salt = bytes_in(vm, alg, "salt")?;
            let more = match &*name {
                "HKDF" => Err(bytes_in(vm, alg, "info")?),
                _ => {
                    must(vm, alg, "iterations")?;
                    Ok(number_in(vm, alg, "iterations")?.unwrap_or(0))
                }
            };
            let k = key_for(vm, key, &name, wanted)?;
            let size = bits.filter(|b| b % 8 == 0).map(|b| b as usize / 8);
            let size = some(vm, size, "OperationError", odd)?;
            let secret = k.stuff.bytes();
            let out = match more {
                Err(info) if size <= 255 * sha.sizes().0 / 8 => {
                    ciphers::hkdf(sha, secret, &salt, &info, size)
                }
                Ok(rounds) if rounds > 0 => {
                    let blocks = (size * 8).div_ceil(sha.sizes().0) as u64;
                    let fits = u64::from(rounds) * blocks <= ROUNDS;
                    fits.then(|| ciphers::pbkdf2(sha, secret, &salt, rounds, size))
                }
                _ => None,
            };
            some(vm, out, "OperationError", "So many bits cannot be made.")
        }
        _ => wrong(vm, "NotSupportedError", "There is no such algorithm here."),
    }
}
fn derive_bits(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key, bits) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let bits = match bits.is_nullish() {
        true => None,
        false => Some(conv::unsigned_long(vm, bits)?),
    };
    let out = derive(vm, alg, key, DERIVE_BITS, bits)?;
    Ok(vm.new_buffer(out).into())
}
fn derive_key(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key, into) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let into = alg_in(vm, into)?;
    let (extractable, uses) = (c.arg(vm, 3), c.arg(vm, 4));
    let extractable = vm.truthy(extractable);
    let uses = uses_in(vm, uses)?;
    let bits = match into.0 {
        a if a.is_aes() => Some(aes_size(vm, into.1)? as u32 * 8),
        Alg::Hmac(sha) => Some(into.1.unwrap_or(sha.sizes().1 as u32)),
        Alg::Pbkdf2 | Alg::Hkdf => None,
        _ => {
            return wrong(
                vm,
                "NotSupportedError",
                "Such a key cannot be made of another.",
            )
        }
    };
    let out = derive(vm, alg, key, DERIVE_KEY, bits)?;
    let out = vm.new_buffer(out);
    vm.root(out.into());
    read_key(vm, "raw", out.into(), into, extractable, uses)
}
fn wrap(vm: &mut Vm, c: &Call) -> Res<Value> {
    let format = c.arg(vm, 0);
    let format = format_in(vm, format)?;
    let (inner, key, alg) = (c.arg(vm, 1), c.arg(vm, 2), c.arg(vm, 3));
    let inner = key_in(vm, inner)?;
    let mut data = write_key(vm, format, &inner)?;
    if format == "jwk" {
        let text = vm.write_json(data)?;
        let text = vm.to_text(text)?.to_string();
        data = vm.new_buffer(text.into_bytes()).into();
    }
    vm.root(data);
    let out = match &*name_of(vm, alg)? {
        "AES-KW" => {
            let k = key_for(vm, key, "AES-KW", WRAP)?;
            let data = source(vm, data)?;
            let out = ciphers::wrap(k.stuff.bytes(), &data, true);
            some(
                vm,
                out,
                "OperationError",
                "Only whole blocks can be wrapped.",
            )?
        }
        _ => cipher(vm, alg, key, WRAP, data)?,
    };
    Ok(vm.new_buffer(out).into())
}
fn unwrap(vm: &mut Vm, c: &Call) -> Res<Value> {
    let format = c.arg(vm, 0);
    let format = format_in(vm, format)?;
    let (data, key, alg) = (c.arg(vm, 1), c.arg(vm, 2), c.arg(vm, 3));
    let into = c.arg(vm, 4);
    let into = alg_in(vm, into)?;
    let (extractable, uses) = (c.arg(vm, 5), c.arg(vm, 6));
    let extractable = vm.truthy(extractable);
    let uses = uses_in(vm, uses)?;
    let out = match &*name_of(vm, alg)? {
        "AES-KW" => {
            let k = key_for(vm, key, "AES-KW", UNWRAP)?;
            let data = source(vm, data)?;
            let out = ciphers::wrap(k.stuff.bytes(), &data, false);
            some(vm, out, "OperationError", "The key cannot be taken out.")?
        }
        _ => cipher(vm, alg, key, UNWRAP, data)?,
    };
    let data = if format == "jwk" {
        let text = String::from_utf8(out).ok();
        let text = some(vm, text, "DataError", "The key cannot be read.")?;
        match vm.parse_json(&text) {
            Ok(v) => v,
            Err(t) if t.is_stopped() => return Err(t),
            Err(_) => return wrong(vm, "DataError", "The key cannot be read."),
        }
    } else {
        vm.new_buffer(out).into()
    };
    vm.root(data);
    read_key(vm, format, data, into, extractable, uses)
}

/// Each of them by the number that stands with it in the list of methods. All
/// is told by a promise, also what is wrong with the arguments.
pub fn run(vm: &mut Vm, c: &Call) -> Res<Value> {
    const ALL: [(usize, fn(&mut Vm, &Call) -> Res<Value>); 11] = [
        (3, encrypt),
        (3, decrypt),
        (3, sign),
        (4, verify),
        (3, generate),
        (5, derive_key),
        (2, derive_bits),
        (5, import),
        (2, export),
        (4, wrap),
        (7, unwrap),
    ];
    let (least, run) = ALL[c.data as usize];
    let r = crate::idl::this_single(vm, c, &crate::misc::SUBTLE_CRYPTO)
        .and_then(|()| crate::idl::need(vm, c, least))
        .and_then(|()| run(vm, c));
    as_promise(vm, r).map(Value::from)
}

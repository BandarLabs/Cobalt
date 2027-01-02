//! What scripts give to the methods of `crypto.subtle`, as the standards turn
//! it into what the methods work with.
//!
//! The order is that of the standards. A script can see it, as its own getters
//! may run while an object is read, and what they do to the data must neither
//! be missed nor get into the middle of anything. So all arguments are looked
//! at first, then the algorithm is read, and only then are bytes copied. What
//! comes after that has no script in it any more.

use super::{Alg, Key, Raw};
use crate::conv;
use crate::digest::Sha;
use crate::encoding::source;
use crate::error::dom_error;
use crate::keys::curve::Curve;
use crate::keys::twist::Twist;
use kobo_js::data::{ElemKind, Kind};
use kobo_js::{Res, Value, Vm};
use std::collections::HashSet;

/// Whether the program has the algorithms that few ask for.
pub const RARE: bool = cfg!(feature = "rare-keys");

pub fn wrong<T>(vm: &mut Vm, name: &str, why: &str) -> Res<T> {
    Err(dom_error(vm, name, why))
}
fn unknown<T>(vm: &mut Vm) -> Res<T> {
    wrong(vm, "NotSupportedError", "There is no such algorithm here.")
}

// ---- Arguments ----

/// An algorithm as it is given: a name alone, or an object that has one.
pub struct Given {
    name: Option<String>,
    of: Value,
}
pub fn given(vm: &mut Vm, v: Value) -> Res<Given> {
    if v.is_object() {
        return Ok(Given { name: None, of: v });
    }
    let name = Some(vm.to_text(v)?.to_string());
    // A name alone is an algorithm that needs nothing else.
    let of = Value::UNDEFINED;
    Ok(Given { name, of })
}
impl Given {
    /// Its name in capital letters.
    pub fn name(&self, vm: &mut Vm) -> Res<String> {
        let name = match &self.name {
            Some(n) => n.clone(),
            None => {
                let n = must(vm, self.of, "name")?;
                vm.to_text(n)?.to_string()
            }
        };
        Ok(name.to_ascii_uppercase())
    }
}
/// A buffer or a view of one, whose bytes are not looked at yet.
pub fn buffer(vm: &mut Vm, v: Value) -> Res<Value> {
    if v.as_object().and_then(|o| vm.buffer_bytes(o)).is_none() {
        // This says what is wrong with it.
        source(vm, v)?;
    }
    crate::isolation::own_bytes_only(vm, v)?;
    Ok(v)
}
pub fn key(vm: &mut Vm, v: Value) -> Res<Raw> {
    match vm.host_data::<Key>(v) {
        Some(k) => Ok(k.0.clone()),
        None => Err(vm.type_error("The value is not a CryptoKey.")),
    }
}
pub const USES: [&str; 12] = [
    "encrypt",
    "decrypt",
    "sign",
    "verify",
    "deriveKey",
    "deriveBits",
    "wrapKey",
    "unwrapKey",
    "encapsulateKey",
    "encapsulateBits",
    "decapsulateKey",
    "decapsulateBits",
];
pub const ENCRYPT: u16 = 1;
pub const DECRYPT: u16 = 2;
pub const SIGN: u16 = 4;
pub const VERIFY: u16 = 8;
pub const DERIVE_KEY: u16 = 16;
pub const DERIVE_BITS: u16 = 32;
pub const WRAP: u16 = 64;
pub const UNWRAP: u16 = 128;

fn use_named(name: &str) -> Option<u16> {
    USES.iter().position(|n| *n == name).map(|i| 1 << i)
}
pub fn uses(vm: &mut Vm, v: Value) -> Res<u16> {
    let mut all = 0;
    for u in conv::sequence(vm, v)? {
        let u = vm.to_text(u)?;
        match use_named(&u) {
            Some(u) => all |= u,
            None => return Err(vm.type_error(&format!("'{u}' is not a use of a key."))),
        }
    }
    Ok(all)
}
const FORMATS: [&str; 6] = ["raw", "raw-secret", "raw-public", "pkcs8", "spki", "jwk"];
pub fn format(vm: &mut Vm, v: Value) -> Res<&'static str> {
    let f = vm.to_text(v)?;
    match FORMATS.iter().find(|x| **x == &*f) {
        Some(f) => Ok(f),
        None => Err(vm.type_error(&format!("'{f}' is not a form of keys."))),
    }
}

/// A key in the form of an object, `JsonWebKey`.
#[derive(Default)]
pub struct WebKey {
    pub texts: Vec<(&'static str, String)>,
    pub ext: Option<bool>,
    /// The uses it is for. `None` inside when one stands there twice, which
    /// the standard forbids.
    pub uses: Option<Option<u16>>,
    /// Whether it has more than two primes.
    pub has_others: bool,
}
impl WebKey {
    pub fn text(&self, name: &str) -> Option<&str> {
        let t = self.texts.iter().find(|t| t.0 == name)?;
        Some(&t.1)
    }
    /// The bytes of a member. What is no base 64 of the kind for addresses is
    /// taken for nothing.
    pub fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        let t = self.text(name)?;
        let fits = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        t.bytes().all(fits).then_some(())?;
        let t = t.bytes().map(|b| match b {
            b'-' => b'+',
            b'_' => b'/',
            b => b,
        });
        crate::encoding::from_base64(t.map(u16::from))
    }
}
/// The names of its members in the order in which they are read and written.
pub const WEB_KEY: [&str; 18] = [
    "alg", "crv", "d", "dp", "dq", "e", "ext", "k", "key_ops", "kty", "n", "oth", "p", "q", "qi",
    "use", "x", "y",
];
pub fn web_key(vm: &mut Vm, v: Value) -> Res<WebKey> {
    let mut key = WebKey::default();
    for name in WEB_KEY {
        let Some(v) = conv::member(vm, v, name)? else {
            continue;
        };
        match name {
            "ext" => key.ext = Some(vm.truthy(v)),
            "oth" => key.has_others = !conv::sequence(vm, v)?.is_empty(),
            "key_ops" => {
                let mut seen = HashSet::new();
                let mut all = Some(0);
                for u in conv::sequence(vm, v)? {
                    let u = vm.to_text(u)?.to_string();
                    all = all.map(|a| a | use_named(&u).unwrap_or(0));
                    if !seen.insert(u) {
                        all = None;
                    }
                }
                key.uses = Some(all);
            }
            _ => key.texts.push((name, vm.to_text(v)?.to_string())),
        }
    }
    Ok(key)
}
/// What a key is read from.
pub enum Data {
    /// Bytes that are copied once the algorithm is known.
    Held(Value),
    Web(WebKey),
}
pub fn data(vm: &mut Vm, v: Value) -> Res<Data> {
    let bytes = v.as_object().and_then(|o| vm.buffer_bytes(o)).is_some();
    if bytes || !(v.is_object() || v.is_nullish()) {
        return buffer(vm, v).map(Data::Held);
    }
    web_key(vm, v).map(Data::Web)
}

// ---- Members of algorithms ----

fn must(vm: &mut Vm, v: Value, name: &str) -> Res<Value> {
    match conv::member(vm, v, name)? {
        Some(v) => Ok(vm.root(v)),
        None => Err(vm.type_error(&format!("The algorithm needs '{name}'."))),
    }
}
fn buffer_in(vm: &mut Vm, v: Value, name: &str) -> Res<Value> {
    let b = must(vm, v, name)?;
    buffer(vm, b)
}
fn number_or_none(vm: &mut Vm, v: Value, name: &str, most: u32) -> Res<Option<u32>> {
    match conv::member(vm, v, name)? {
        Some(n) => Ok(Some(conv::enforce(vm, n, 0.0, f64::from(most))? as u32)),
        None => Ok(None),
    }
}
fn number(vm: &mut Vm, v: Value, name: &str, most: u32) -> Res<u32> {
    let n = must(vm, v, name)?;
    Ok(conv::enforce(vm, n, 0.0, f64::from(most))? as u32)
}
/// A number of any length, which is always given as an `Uint8Array`.
fn big_number(vm: &mut Vm, v: Value, name: &str) -> Res<Vec<u8>> {
    let n = must(vm, v, name)?;
    let is = n
        .as_object()
        .is_some_and(|o| matches!(&vm.heap.head(o).kind, Kind::Typed(t) if t.kind == ElemKind::U8));
    if !is {
        return Err(vm.type_error(&format!("'{name}' is not an Uint8Array.")));
    }
    source(vm, n)
}
const OCTET: u32 = 0xff;
const SHORT: u32 = 0xffff;

/// The digest that an algorithm names, which is an algorithm itself.
struct Hash(Given);
fn hash_in(vm: &mut Vm, v: Value) -> Res<Hash> {
    let v = must(vm, v, "hash")?;
    given(vm, v).map(Hash)
}
impl Hash {
    fn read(&self, vm: &mut Vm) -> Res<Sha> {
        digest(vm, &self.0)
    }
}
fn digest(vm: &mut Vm, given: &Given) -> Res<Sha> {
    let name = given.name(vm)?;
    match Sha::named(&name) {
        Some(sha) => Ok(sha),
        None => no_digest(vm),
    }
}
pub fn no_digest<T>(vm: &mut Vm) -> Res<T> {
    wrong(vm, "NotSupportedError", "There is no such digest here.")
}
/// What a page may have a digest made with. Only the first kind also stands
/// inside of other algorithms.
pub enum Digest {
    Sha(Sha),
    #[cfg_attr(not(feature = "rare-keys"), allow(dead_code))]
    Sponge(Sponge),
}
/// A function of the family of SHA-3.
#[cfg_attr(not(feature = "rare-keys"), allow(dead_code))]
pub enum Sponge {
    /// With this many bits.
    Fixed(usize),
    /// With as many as are wanted, and words that set it apart from others.
    Named {
        /// Its safety in bits.
        half: usize,
        /// Bytes that are wanted.
        size: usize,
        function: Vec<u8>,
        custom: Vec<u8>,
    },
}
pub fn any_digest(vm: &mut Vm, given: &Given) -> Res<Digest> {
    let name = given.name(vm)?;
    if let Some(sha) = Sha::named(&name) {
        return Ok(Digest::Sha(sha));
    }
    Ok(Digest::Sponge(match &*name {
        "SHA3-256" if RARE => Sponge::Fixed(256),
        "SHA3-384" if RARE => Sponge::Fixed(384),
        "SHA3-512" if RARE => Sponge::Fixed(512),
        "CSHAKE128" | "CSHAKE256" if RARE => {
            let custom = buffer_or_none(vm, given.of, "customization")?;
            let function = buffer_or_none(vm, given.of, "functionName")?;
            Sponge::Named {
                half: if name.ends_with("128") { 128 } else { 256 },
                size: size_in(vm, given.of, "outputLength")?,
                function,
                custom,
            }
        }
        _ => return no_digest(vm),
    }))
}
/// Bytes that may be given beside the rest. None at all are as good as none.
fn buffer_or_none(vm: &mut Vm, v: Value, name: &str) -> Res<Vec<u8>> {
    match conv::member(vm, v, name)? {
        Some(b) => source(vm, b),
        None => Ok(Vec::new()),
    }
}
/// The most bytes of a digest that a page may have. Nobody needs more, and all
/// of them are made in one go.
const MOST: usize = 16 << 20;
/// A length in bits as a number of bytes.
fn size_in(vm: &mut Vm, v: Value, name: &str) -> Res<usize> {
    let bits = number(vm, v, name, u32::MAX)? as usize;
    if bits % 8 == 0 && bits / 8 <= MOST {
        return Ok(bits / 8);
    }
    wrong(vm, "OperationError", "A digest cannot have such a length.")
}

// ---- What is done with a key ----

/// An algorithm with all that it needs, for one thing that is done with a key.
pub enum How {
    Cbc(Vec<u8>),
    /// The first block, and how many of its bits count.
    Ctr(Vec<u8>, u32),
    Gcm {
        iv: Vec<u8>,
        beside: Vec<u8>,
        /// Bits of the proof.
        tag: u32,
    },
    /// The same with another way to prove it.
    #[cfg_attr(not(feature = "rare-keys"), allow(dead_code))]
    Ocb {
        iv: Vec<u8>,
        beside: Vec<u8>,
        tag: u32,
    },
    #[cfg_attr(not(feature = "rare-keys"), allow(dead_code))]
    ChaCha {
        iv: Vec<u8>,
        beside: Vec<u8>,
        tag: u32,
    },
    Wrap,
    Oaep(Vec<u8>),
    Hmac,
    /// With how many bytes the proof has.
    #[cfg_attr(not(feature = "rare-keys"), allow(dead_code))]
    Kmac {
        half: usize,
        custom: Vec<u8>,
        size: usize,
    },
    Rsa,
    /// With the length of the salt.
    Pss(u32),
    Ecdsa(Sha),
    /// With the key of the other one.
    Ecdh(Box<Raw>),
    X25519(Box<Raw>),
    Ed25519,
    Hkdf {
        sha: Sha,
        salt: Vec<u8>,
        info: Vec<u8>,
    },
    Pbkdf2 {
        sha: Sha,
        salt: Vec<u8>,
        rounds: u32,
    },
}
impl How {
    pub fn is_for(&self, alg: Alg) -> bool {
        match self {
            How::Cbc(_) => alg == Alg::Cbc,
            How::Ctr(..) => alg == Alg::Ctr,
            How::Gcm { .. } => alg == Alg::Gcm,
            How::Ocb { .. } => alg == Alg::Ocb,
            How::ChaCha { .. } => alg == Alg::ChaCha,
            How::Kmac { half, .. } => alg == Alg::Kmac(*half),
            How::Wrap => alg == Alg::Wrap,
            How::Oaep(_) => matches!(alg, Alg::Oaep(_)),
            How::Hmac => matches!(alg, Alg::Hmac(_)),
            How::Rsa => matches!(alg, Alg::Rsa(_)),
            How::Pss(_) => matches!(alg, Alg::Pss(_)),
            How::Ecdsa(_) => matches!(alg, Alg::Ecdsa(_)),
            How::Ecdh(_) => matches!(alg, Alg::Ecdh(_)),
            How::X25519(_) => alg == Alg::Twist(Twist::X),
            How::Ed25519 => alg == Alg::Twist(Twist::Ed),
            How::Hkdf { .. } => alg == Alg::Hkdf,
            How::Pbkdf2 { .. } => alg == Alg::Pbkdf2,
        }
    }
}
/// What is wanted of an algorithm. Not each can do everything.
#[derive(Clone, Copy, PartialEq)]
pub enum For {
    Sealing,
    /// Keys in keys. Whatever can seal can do that too.
    Wrapping,
    Signing,
    Deriving,
}
/// What a cipher needs that also proves what it hides: its start, what goes with
/// it in the open, and how many bits the proof has.
fn proving(vm: &mut Vm, v: Value) -> Res<(Vec<u8>, Vec<u8>, u32)> {
    let beside = match conv::member(vm, v, "additionalData")? {
        Some(b) => {
            vm.root(b);
            Some(buffer(vm, b)?)
        }
        None => None,
    };
    let iv = buffer_in(vm, v, "iv")?;
    let tag = number_or_none(vm, v, "tagLength", OCTET)?.unwrap_or(128);
    let iv = source(vm, iv)?;
    let beside = beside.map_or(Ok(Vec::new()), |b| source(vm, b))?;
    Ok((iv, beside, tag))
}
pub fn how(vm: &mut Vm, alg: &Given, what: For) -> Res<How> {
    let name = alg.name(vm)?;
    let v = alg.of;
    let seals = matches!(what, For::Sealing | For::Wrapping);
    let (signs, derives) = (what == For::Signing, what == For::Deriving);
    Ok(match &*name {
        "AES-CBC" if seals => {
            let iv = buffer_in(vm, v, "iv")?;
            How::Cbc(source(vm, iv)?)
        }
        "AES-CTR" if seals => {
            let start = buffer_in(vm, v, "counter")?;
            let bits = number(vm, v, "length", OCTET)?;
            How::Ctr(source(vm, start)?, bits)
        }
        "AES-GCM" if seals => {
            let (iv, beside, tag) = proving(vm, v)?;
            How::Gcm { iv, beside, tag }
        }
        "AES-OCB" if RARE && seals => {
            let (iv, beside, tag) = proving(vm, v)?;
            How::Ocb { iv, beside, tag }
        }
        "CHACHA20-POLY1305" if RARE && seals => {
            let (iv, beside, tag) = proving(vm, v)?;
            How::ChaCha { iv, beside, tag }
        }
        "AES-KW" if what == For::Wrapping => How::Wrap,
        "RSA-OAEP" if seals => How::Oaep(buffer_or_none(vm, v, "label")?),
        "HMAC" if signs => How::Hmac,
        "KMAC128" | "KMAC256" if RARE && signs => {
            let custom = buffer_or_none(vm, v, "customization")?;
            let size = size_in(vm, v, "outputLength")?;
            if size == 0 {
                // Anybody could have made that.
                return wrong(vm, "OperationError", "A proof cannot be empty.");
            }
            let half = if name.ends_with("128") { 128 } else { 256 };
            How::Kmac { half, custom, size }
        }
        "RSASSA-PKCS1-V1_5" if signs => How::Rsa,
        "RSA-PSS" if signs => How::Pss(number(vm, v, "saltLength", u32::MAX)?),
        "ECDSA" if signs => {
            let sha = hash_in(vm, v)?;
            How::Ecdsa(sha.read(vm)?)
        }
        "ED25519" if signs => How::Ed25519,
        "ECDH" | "X25519" if derives => {
            let other = must(vm, v, "public")?;
            let other = Box::new(key(vm, other)?);
            match &*name {
                "ECDH" => How::Ecdh(other),
                _ => How::X25519(other),
            }
        }
        "HKDF" if derives => {
            let sha = hash_in(vm, v)?;
            let (info, salt) = (buffer_in(vm, v, "info")?, buffer_in(vm, v, "salt")?);
            How::Hkdf {
                sha: sha.read(vm)?,
                salt: source(vm, salt)?,
                info: source(vm, info)?,
            }
        }
        "PBKDF2" if derives => {
            let sha = hash_in(vm, v)?;
            let rounds = number(vm, v, "iterations", u32::MAX)?;
            let salt = buffer_in(vm, v, "salt")?;
            How::Pbkdf2 {
                salt: source(vm, salt)?,
                sha: sha.read(vm)?,
                rounds,
            }
        }
        _ => return unknown(vm),
    })
}

// ---- What a key is made for ----

/// The algorithm of a key that is made or read.
#[derive(Clone)]
pub struct Wanted {
    pub alg: Alg,
    /// The length of the key in bits, where one is given.
    pub bits: Option<u32>,
    /// The bits of a new key for RSA and its open exponent.
    pub open: Option<(u32, Vec<u8>)>,
    /// False for a curve that is not here. That is told only after other
    /// things that may be wrong.
    pub is_known: bool,
}
#[derive(Clone, Copy, PartialEq)]
pub enum To {
    Make,
    Read,
    /// To find how long a key is that is made of another.
    Measure,
}
pub fn wanted(vm: &mut Vm, alg: &Given, to: To) -> Res<Wanted> {
    let name = alg.name(vm)?;
    let v = alg.of;
    let mut out = Wanted {
        alg: Alg::Cbc,
        bits: None,
        open: None,
        is_known: true,
    };
    let makes = to == To::Make;
    let curve = |vm: &mut Vm, of: fn(Curve) -> Alg| -> Res<(Alg, bool)> {
        let c = must(vm, v, "namedCurve")?;
        let c = Curve::named(&vm.to_text(c)?);
        Ok((of(c.unwrap_or(Curve::P256)), c.is_some()))
    };
    out.alg = match &*name {
        "AES-CBC" => Alg::Cbc,
        "AES-CTR" => Alg::Ctr,
        "AES-GCM" => Alg::Gcm,
        "AES-KW" => Alg::Wrap,
        "AES-OCB" if RARE => Alg::Ocb,
        "CHACHA20-POLY1305" if RARE => Alg::ChaCha,
        "KMAC128" | "KMAC256" if RARE => {
            out.bits = number_or_none(vm, v, "length", u32::MAX)?;
            Alg::Kmac(if name.ends_with("128") { 128 } else { 256 })
        }
        "HMAC" => {
            let sha = hash_in(vm, v)?;
            out.bits = number_or_none(vm, v, "length", u32::MAX)?;
            Alg::Hmac(sha.read(vm)?)
        }
        "PBKDF2" if !makes => Alg::Pbkdf2,
        "HKDF" if !makes => Alg::Hkdf,
        "ED25519" if to != To::Measure => Alg::Twist(Twist::Ed),
        "X25519" if to != To::Measure => Alg::Twist(Twist::X),
        "ECDSA" | "ECDH" if to != To::Measure => {
            let of = match &*name {
                "ECDSA" => Alg::Ecdsa,
                _ => Alg::Ecdh,
            };
            (out.alg, out.is_known) = curve(vm, of)?;
            out.alg
        }
        "RSASSA-PKCS1-V1_5" | "RSA-PSS" | "RSA-OAEP" if to != To::Measure => {
            if makes {
                let bits = number(vm, v, "modulusLength", u32::MAX)?;
                out.open = Some((bits, big_number(vm, v, "publicExponent")?));
            }
            let sha = hash_in(vm, v)?.read(vm)?;
            match &*name {
                "RSA-PSS" => Alg::Pss(sha),
                "RSA-OAEP" => Alg::Oaep(sha),
                _ => Alg::Rsa(sha),
            }
        }
        _ => return unknown(vm),
    };
    if out.alg.is_aes() && to != To::Read {
        out.bits = Some(number(vm, v, "length", SHORT)?);
    }
    Ok(out)
}

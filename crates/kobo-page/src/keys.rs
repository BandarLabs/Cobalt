//! `crypto.subtle` with keys: seals and opens, signs and checks, and makes keys
//! of other secrets.
//!
//! Everything is done at once and told by a promise. The ciphers and curves are
//! those of well-known libraries; what stands here is which key may be used
//! for what, and how keys are written down. Only RSA is our own, see [`odd`].

mod ciphers;
mod curve;
mod der;
mod given;
mod known;
mod odd;
#[cfg(feature = "rare-keys")]
mod rare;
mod rsa;
#[cfg(test)]
mod tests;
mod twist;
mod written;

use crate::cloning::{Cloner, Packed};
use crate::conv;
use crate::digest::Sha;
use crate::encoding::source;
use crate::idl::{illegal_this, new_object, ro, Interface, INTERFACE};
use crate::streams::as_promise;
use curve::Curve;
use given::*;
pub use known::supports;
use kobo_js::data::HostData;
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use rsa::{Private, Public, Search};
use std::any::Any;
use std::rc::Rc;
use std::time::{Duration, Instant};
use twist::Twist;
use written::{Fault, Written};

/// What a key is for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Alg {
    Cbc,
    Ctr,
    Gcm,
    Wrap,
    Ocb,
    /// ChaCha20-Poly1305
    ChaCha,
    Hmac(Sha),
    /// With its safety in bits.
    Kmac(usize),
    Pbkdf2,
    Hkdf,
    Ecdsa(Curve),
    Ecdh(Curve),
    Twist(Twist),
    /// RSASSA-PKCS1-v1_5
    Rsa(Sha),
    Pss(Sha),
    Oaep(Sha),
}
#[derive(Clone, PartialEq)]
enum Stuff {
    /// With how many of their bits count.
    Bytes(Vec<u8>, usize),
    Point(Vec<u8>),
    /// With the point that belongs to it.
    Secret(Vec<u8>, Vec<u8>),
    Rsa(Public),
    RsaSecret(Rc<Private>),
}
#[derive(Clone)]
struct Raw {
    alg: Alg,
    stuff: Stuff,
    extractable: bool,
    /// One bit for each of [`USES`].
    uses: u16,
}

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
        // Whoever has no ciphers does not get a key by way of a message.
        Some(_) if !crate::window::is_secure(vm) => {
            let why = "Keys are only for pages that came safely.";
            Err(crate::error::dom_error(vm, "DataCloneError", why))
        }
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
            Alg::Ocb => "AES-OCB",
            Alg::ChaCha => "ChaCha20-Poly1305",
            Alg::Kmac(128) => "KMAC128",
            Alg::Kmac(_) => "KMAC256",
            Alg::Hmac(_) => "HMAC",
            Alg::Pbkdf2 => "PBKDF2",
            Alg::Hkdf => "HKDF",
            Alg::Ecdsa(_) => "ECDSA",
            Alg::Ecdh(_) => "ECDH",
            Alg::Twist(t) => t.name(),
            Alg::Rsa(_) => "RSASSA-PKCS1-v1_5",
            Alg::Pss(_) => "RSA-PSS",
            Alg::Oaep(_) => "RSA-OAEP",
        }
    }
    /// The one with this name in capital letters, for any curve or digest.
    fn named(name: &str) -> Option<Alg> {
        let (sha, curve) = (Sha::S256, Curve::P256);
        let all = [
            Alg::Cbc,
            Alg::Ctr,
            Alg::Gcm,
            Alg::Wrap,
            Alg::Hmac(sha),
            Alg::Pbkdf2,
            Alg::Hkdf,
            Alg::Ecdsa(curve),
            Alg::Ecdh(curve),
            Alg::Twist(Twist::Ed),
            Alg::Twist(Twist::X),
            Alg::Rsa(sha),
            Alg::Pss(sha),
            Alg::Oaep(sha),
        ];
        let rare = [Alg::Ocb, Alg::ChaCha, Alg::Kmac(128), Alg::Kmac(256)];
        { all }
            .into_iter()
            .chain(rare.into_iter().filter(|_| RARE))
            .find(|a| a.name().eq_ignore_ascii_case(name))
    }
    fn is_aes(self) -> bool {
        matches!(self, Alg::Cbc | Alg::Ctr | Alg::Gcm | Alg::Wrap | Alg::Ocb)
    }
    /// Keys that prove something with a secret, which may be of any length.
    fn has_any_length(self) -> bool {
        matches!(self, Alg::Hmac(_) | Alg::Kmac(_))
    }
    /// Keys that both sides have.
    fn is_shared(self) -> bool {
        self.is_aes() || self.has_any_length() || self == Alg::ChaCha
    }
    fn curve(self) -> Option<Curve> {
        match self {
            Alg::Ecdsa(c) | Alg::Ecdh(c) => Some(c),
            _ => None,
        }
    }
    /// What such a key can do at all, a public one or another.
    fn uses(self, public: bool) -> u16 {
        match (self, public) {
            (Alg::Cbc | Alg::Ctr | Alg::Gcm, _) => ENCRYPT | DECRYPT | WRAP | UNWRAP,
            (Alg::Ocb | Alg::ChaCha, _) => ENCRYPT | DECRYPT | WRAP | UNWRAP,
            (Alg::Wrap, _) => WRAP | UNWRAP,
            (Alg::Hmac(_) | Alg::Kmac(_), _) => SIGN | VERIFY,
            (Alg::Pbkdf2 | Alg::Hkdf, _) => DERIVE_KEY | DERIVE_BITS,
            (Alg::Ecdsa(_) | Alg::Rsa(_) | Alg::Pss(_) | Alg::Twist(Twist::Ed), true) => VERIFY,
            (Alg::Ecdsa(_) | Alg::Rsa(_) | Alg::Pss(_) | Alg::Twist(Twist::Ed), false) => SIGN,
            (Alg::Ecdh(_) | Alg::Twist(Twist::X), true) => 0,
            (Alg::Ecdh(_) | Alg::Twist(Twist::X), false) => DERIVE_KEY | DERIVE_BITS,
            (Alg::Oaep(_), true) => ENCRYPT | WRAP,
            (Alg::Oaep(_), false) => DECRYPT | UNWRAP,
        }
    }
}
impl Raw {
    fn kind(&self) -> &'static str {
        match self.stuff {
            Stuff::Bytes(..) => "secret",
            Stuff::Secret(..) | Stuff::RsaSecret(_) => "private",
            Stuff::Point(_) | Stuff::Rsa(_) => "public",
        }
    }
}

// ---- Keys and their descriptions ----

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
    let open = match &k.stuff {
        Stuff::Rsa(p) => Some(p),
        Stuff::RsaSecret(k) => Some(&k.open),
        _ => None,
    };
    match &k.stuff {
        Stuff::Bytes(_, bits) if !k.alg.only_derives() && k.alg != Alg::ChaCha => {
            all.push(("length", Value::from_usize(*bits)));
        }
        _ => {}
    }
    if let Some(p) = open {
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
    let algorithm = conv::dict(vm, &all);
    vm.root(algorithm.into());
    let uses = USES.iter().enumerate();
    let uses = uses.filter(|u| k.uses >> u.0 & 1 == 1);
    let uses = uses.map(|u| vm.new_str(u.1)).collect();
    let uses = vm.new_array(uses);
    vm.root(uses.into());
    let key = Key(k, algorithm.into(), uses.into());
    let key = new_object(vm, &CRYPTO_KEY, key);
    Ok(vm.root(key.into()))
}
fn told<T>(vm: &mut Vm, r: Result<T, Fault>) -> Res<T> {
    r.or_else(|(name, why)| wrong(vm, name, why))
}
const FAILED: Fault = (
    "OperationError",
    "The data cannot be brought into the other form.",
);
const WRONG_KIND: Fault = ("InvalidAccessError", "The key is not for this use.");
const TOO_MANY: Fault = ("OperationError", "So many bits cannot be made.");

/// A key may be used for this, with this algorithm.
fn allow(k: &Raw, how: &How, wanted: u16) -> Result<(), Fault> {
    if !how.is_for(k.alg) {
        return Err(("InvalidAccessError", "The key is for another algorithm."));
    }
    (k.uses & wanted != 0).then_some(()).ok_or(WRONG_KIND)
}
fn random(size: usize) -> Result<Vec<u8>, Fault> {
    let mut out = vec![0; size];
    match getrandom::getrandom(&mut out) {
        Ok(()) => Ok(out),
        Err(_) => Err(("OperationError", "The system gives no random numbers.")),
    }
}

// ---- Making keys ----

/// Bits of a key for HMAC that may be asked for. Nobody has use for more, and
/// all of them are kept.
const MOST_BITS: u32 = 1 << 20;
/// How many bits a key has that is made or derived. `None` when it does not
/// matter.
fn length(w: &Wanted) -> Result<Option<u32>, Fault> {
    let whole = matches!(w.alg, Alg::Kmac(_));
    match (w.alg, w.bits) {
        (Alg::Hmac(sha), None) => Ok(Some(sha.sizes().1 as u32)),
        (Alg::Kmac(half), None) => Ok(Some(half as u32)),
        (a, Some(b)) if a.has_any_length() => {
            if b == 0 || b > MOST_BITS || whole && b % 8 != 0 {
                return Err(("OperationError", "A key cannot be so long or so short."));
            }
            Ok(w.bits)
        }
        (Alg::ChaCha, _) => Ok(Some(256)),
        (a, b) if a.is_aes() => match b {
            Some(128 | 192 | 256) => Ok(b),
            _ => Err(("OperationError", "A key has 128, 192 or 256 bits.")),
        },
        _ => Ok(None),
    }
}
enum Made {
    One(Raw),
    /// The public one and the other.
    Two(Raw, Raw),
}
fn make(w: &Wanted, extractable: bool, uses: u16) -> Result<Made, Fault> {
    let alg = w.alg;
    if uses & !(alg.uses(true) | alg.uses(false)) != 0 {
        return Err(written::MISUSED);
    }
    if !w.is_known {
        return Err(written::NO_SUCH_CURVE);
    }
    if let Some(curve) = alg.curve() {
        let secret = curve.new_secret();
        let point = curve.point_of(&secret).unwrap_or_default();
        let secret = Stuff::Secret(secret, point.clone());
        return pair(alg, Stuff::Point(point), secret, extractable, uses);
    }
    if let Alg::Twist(t) = alg {
        let secret = random(twist::SIZE)?;
        let point = t.point_of(&secret).unwrap_or_default();
        let secret = Stuff::Secret(secret, point.clone());
        return pair(alg, Stuff::Point(point), secret, extractable, uses);
    }
    let bits = length(w)?.unwrap_or(0) as usize;
    let mut bytes = random(bits.div_ceil(8))?;
    written::cut(&mut bytes, bits);
    if uses == 0 {
        return Err(written::USELESS);
    }
    Ok(Made::One(Raw {
        alg,
        stuff: Stuff::Bytes(bytes, bits),
        extractable,
        uses,
    }))
}
fn pair(alg: Alg, open: Stuff, secret: Stuff, extractable: bool, uses: u16) -> Result<Made, Fault> {
    if uses & alg.uses(false) == 0 {
        return Err(written::USELESS);
    }
    let public = Raw {
        alg,
        stuff: open,
        extractable: true,
        uses: uses & alg.uses(true),
    };
    let private = Raw {
        alg,
        stuff: secret,
        extractable,
        uses: uses & alg.uses(false),
    };
    Ok(Made::Two(public, private))
}
fn to_script(vm: &mut Vm, made: Made) -> Res<Value> {
    match made {
        Made::One(k) => new_key(vm, k),
        Made::Two(public, private) => {
            let public = new_key(vm, public)?;
            let private = new_key(vm, private)?;
            let both = [("privateKey", private), ("publicKey", public)];
            Ok(conv::dict(vm, &both).into())
        }
    }
}
fn generate(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, extractable, uses) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let alg = given(vm, alg)?;
    let extractable = vm.truthy(extractable);
    let uses = given::uses(vm, uses)?;
    let wanted = wanted(vm, &alg, To::Make)?;
    if let Some((bits, e)) = &wanted.open {
        let search = search(&wanted, *bits, e, uses);
        let search = told(vm, search)?;
        return Ok(begin(vm, search, wanted.alg, extractable, uses).into());
    }
    let made = told(vm, make(&wanted, extractable, uses))?;
    to_script(vm, made)
}

/// A search for a key for RSA.
fn search(w: &Wanted, bits: u32, e: &[u8], uses: u16) -> Result<Search, Fault> {
    if uses & !(w.alg.uses(true) | w.alg.uses(false)) != 0 {
        return Err(written::MISUSED);
    }
    let such = ("OperationError", "Such a key cannot be made here.");
    let search = Search::new(bits as usize, e).ok_or(such)?;
    if uses & w.alg.uses(false) == 0 {
        return Err(written::USELESS);
    }
    Ok(search)
}
/// A search that is going on, and the promise for what it finds.
struct Searching {
    search: Search,
    alg: Alg,
    extractable: bool,
    uses: u16,
    promise: Obj,
}
impl HostData for Searching {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.promise.into());
    }
}
/// For how long a search goes on before the page may do something else. One
/// step of it may take a slow machine longer than that.
const TURN: Duration = Duration::from_millis(8);
fn begin(vm: &mut Vm, search: Search, alg: Alg, extractable: bool, uses: u16) -> Obj {
    let promise = vm.new_promise();
    vm.root(promise.into());
    let all = Searching {
        search,
        alg,
        extractable,
        uses,
        promise,
    };
    let all = crate::streams::hold(vm, all);
    crate::task::queue(vm, go_on, all.into());
    promise
}
/// Goes on with a search as a task of the page, and leaves the rest to another.
/// So the page can be used meanwhile, no turn is long enough to be ended for
/// it, and when the page is left, the search ends with its tasks.
fn go_on(vm: &mut Vm, v: Value) -> Res<()> {
    let began = Instant::now();
    let mut fill = |b: &mut [u8]| getrandom::getrandom(b).is_ok();
    loop {
        let Some(s) = vm.host_data_mut::<Searching>(v) else {
            return Ok(());
        };
        let found = s.search.step(&mut fill);
        let (alg, promise) = (s.alg, s.promise);
        let (extractable, uses) = (s.extractable, s.uses);
        match found {
            Ok(None) if began.elapsed() < TURN => {}
            Ok(None) => {
                crate::task::queue(vm, go_on, v);
                return Ok(());
            }
            Ok(Some(k)) => {
                let open = Stuff::Rsa(k.open.clone());
                let made = pair(alg, open, Stuff::RsaSecret(Rc::new(k)), extractable, uses);
                let made = told(vm, made)?;
                let made = to_script(vm, made)?;
                vm.root(made);
                vm.resolve_promise(promise, made);
                return Ok(());
            }
            Err(()) => {
                let why = "The system gives no random numbers.";
                let e = crate::error::dom_error(vm, "OperationError", why);
                vm.reject_promise(promise, e.value());
                return Ok(());
            }
        }
    }
}

// ---- Keys written down ----

fn copied(vm: &mut Vm, format: &str, data: Data) -> Res<Written> {
    match data {
        Data::Web(k) if format == "jwk" => Ok(Written::Web(k)),
        Data::Held(b) if format != "jwk" => source(vm, b).map(Written::Bytes),
        _ => Err(vm.type_error("The key is not in the form that is named.")),
    }
}
fn import(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (format, data, alg) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let (extractable, uses) = (c.arg(vm, 3), c.arg(vm, 4));
    let format = given::format(vm, format)?;
    let data = given::data(vm, data)?;
    let alg = given(vm, alg)?;
    let extractable = vm.truthy(extractable);
    let uses = given::uses(vm, uses)?;
    let wanted = wanted(vm, &alg, To::Read)?;
    let data = copied(vm, format, data)?;
    let key = written::read(format, &data, &wanted, extractable, uses);
    let key = told(vm, key)?;
    new_key(vm, key)
}
fn write(format: &'static str, k: &Raw) -> Result<Written, Fault> {
    if k.alg.only_derives() {
        return Err(("NotSupportedError", "Such a key cannot be taken out."));
    }
    if !k.extractable {
        return Err(("InvalidAccessError", "The key is not to be taken out."));
    }
    written::write(format, k)
}
fn export(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (format, key) = (c.arg(vm, 0), c.arg(vm, 1));
    let format = given::format(vm, format)?;
    let key = given::key(vm, key)?;
    Ok(match told(vm, write(format, &key))? {
        Written::Bytes(b) => vm.new_buffer(b).into(),
        Written::Web(k) => k.to_object(vm).into(),
    })
}

// ---- What is done with them ----

/// Bits that can prove what was sealed.
const TAGS: [u32; 7] = [32, 64, 96, 104, 112, 120, 128];
const OCB_TAGS: [u32; 3] = [64, 96, 128];
const BAD_TAG: Fault = ("OperationError", "The tag has a wrong length.");
/// Seals or opens.
fn cipher(how: &How, k: &Raw, data: &[u8], seals: bool) -> Result<Vec<u8>, Fault> {
    let out = match (how, &k.stuff, k.alg) {
        (How::Cbc(iv), Stuff::Bytes(key, _), _) => {
            let iv = iv.as_slice().try_into().ok();
            iv.and_then(|iv| ciphers::cbc(key, iv, data, seals))
        }
        (How::Ctr(start, bits @ 1..=128), Stuff::Bytes(key, _), _) => {
            let start = start.as_slice().try_into().ok();
            start.and_then(|s| ciphers::ctr(key, s, *bits, data))
        }
        (How::Gcm { iv, beside, tag }, Stuff::Bytes(key, _), _) => {
            if !TAGS.contains(tag) {
                return Err(BAD_TAG);
            }
            ciphers::gcm(key, iv, beside, *tag as usize / 8, data, seals)
        }
        #[cfg(feature = "rare-keys")]
        (How::Ocb { iv, beside, tag }, Stuff::Bytes(key, _), _) => {
            if !OCB_TAGS.contains(tag) {
                return Err(BAD_TAG);
            }
            rare::ocb(key, iv, beside, *tag as usize / 8, data, seals)
        }
        #[cfg(feature = "rare-keys")]
        (How::ChaCha { iv, beside, tag }, Stuff::Bytes(key, _), _) => {
            if *tag != 128 {
                return Err(BAD_TAG);
            }
            rare::chacha(key, iv, beside, data, seals)
        }
        (How::Wrap, Stuff::Bytes(key, _), _) => ciphers::wrap(key, data, seals),
        (How::Oaep(label), Stuff::Rsa(p), Alg::Oaep(sha)) if seals => {
            let seed = random(sha.sizes().0 / 8)?;
            p.seal(sha, label, data, &seed)
        }
        (How::Oaep(label), Stuff::RsaSecret(k), Alg::Oaep(sha)) if !seals => {
            k.open(sha, label, data)
        }
        (How::Oaep(_), ..) => return Err(WRONG_KIND),
        _ => None,
    };
    out.ok_or(FAILED)
}
fn code(vm: &mut Vm, c: &Call, wanted: u16) -> Res<Value> {
    let (alg, key, data) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let alg = given(vm, alg)?;
    let key = given::key(vm, key)?;
    let data = buffer(vm, data)?;
    let how = how(vm, &alg, For::Sealing)?;
    let data = source(vm, data)?;
    let out = allow(&key, &how, wanted);
    let out = out.and_then(|()| cipher(&how, &key, &data, wanted == ENCRYPT));
    let out = told(vm, out)?;
    Ok(vm.new_buffer(out).into())
}
fn encrypt(vm: &mut Vm, c: &Call) -> Res<Value> {
    code(vm, c, ENCRYPT)
}
fn decrypt(vm: &mut Vm, c: &Call) -> Res<Value> {
    code(vm, c, DECRYPT)
}

fn sign_with(how: &How, k: &Raw, data: &[u8]) -> Result<Vec<u8>, Fault> {
    let out = match (how, k.alg, &k.stuff) {
        (How::Hmac, Alg::Hmac(sha), Stuff::Bytes(b, _)) => ciphers::mac(sha, b, data),
        #[cfg(feature = "rare-keys")]
        (How::Kmac { half, custom, size }, _, Stuff::Bytes(b, _)) => {
            Some(rare::kmac(*half, b, custom, data, *size))
        }
        (How::Ecdsa(sha), Alg::Ecdsa(curve), Stuff::Secret(s, _)) => {
            curve.sign(s, &crate::digest::digest(*sha, data))
        }
        (How::Ed25519, _, Stuff::Secret(s, _)) => twist::sign(s, data),
        (How::Rsa, Alg::Rsa(sha), Stuff::RsaSecret(k)) => k.sign(sha, data),
        (How::Pss(salt), Alg::Pss(sha), Stuff::RsaSecret(k)) => {
            // The salt is only made once it is known to be short.
            let size = Some(*salt as usize).filter(|&s| k.has_room(sha, s));
            let salt = size.map(random).transpose()?;
            salt.and_then(|s| k.sign_pss(sha, data, &s))
        }
        _ => return Err(WRONG_KIND),
    };
    out.ok_or(("OperationError", "The data cannot be signed."))
}
fn is_signed(how: &How, k: &Raw, given: &[u8], data: &[u8]) -> Result<bool, Fault> {
    Ok(match (how, k.alg, &k.stuff) {
        (How::Hmac, Alg::Hmac(sha), Stuff::Bytes(b, _)) => {
            ciphers::mac(sha, b, data).is_some_and(|own| ciphers::same(&own, given))
        }
        #[cfg(feature = "rare-keys")]
        (How::Kmac { half, custom, size }, _, Stuff::Bytes(b, _)) => {
            // One of another length than was asked for proves nothing.
            given.len() == *size && ciphers::same(&rare::kmac(*half, b, custom, data, *size), given)
        }
        (How::Ecdsa(sha), Alg::Ecdsa(curve), Stuff::Point(p)) => {
            curve.signed(p, &crate::digest::digest(*sha, data), given)
        }
        (How::Ed25519, _, Stuff::Point(p)) => twist::signed(p, data, given),
        (How::Rsa, Alg::Rsa(sha), Stuff::Rsa(p)) => p.signed(sha, data, given),
        (How::Pss(salt), Alg::Pss(sha), Stuff::Rsa(p)) => {
            p.signed_pss(sha, *salt as usize, data, given)
        }
        _ => return Err(WRONG_KIND),
    })
}
fn sign(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key, data) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let alg = given(vm, alg)?;
    let key = given::key(vm, key)?;
    let data = buffer(vm, data)?;
    let how = how(vm, &alg, For::Signing)?;
    let data = source(vm, data)?;
    let out = allow(&key, &how, SIGN).and_then(|()| sign_with(&how, &key, &data));
    let out = told(vm, out)?;
    Ok(vm.new_buffer(out).into())
}
fn verify(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key) = (c.arg(vm, 0), c.arg(vm, 1));
    let (given_one, data) = (c.arg(vm, 2), c.arg(vm, 3));
    let alg = given(vm, alg)?;
    let key = given::key(vm, key)?;
    let given_one = buffer(vm, given_one)?;
    let data = buffer(vm, data)?;
    let how = how(vm, &alg, For::Signing)?;
    let given_one = source(vm, given_one)?;
    let data = source(vm, data)?;
    let is = allow(&key, &how, VERIFY).and_then(|()| is_signed(&how, &key, &given_one, &data));
    told(vm, is).map(Value::bool)
}

/// Rounds of a digest that may be asked for in one go. More would hold up a
/// small machine for longer than anybody waits.
const ROUNDS: u64 = 20_000_000;
/// Makes so many bits of a secret, or as many as there are.
fn derive(how: &How, k: &Raw, bits: Option<u32>) -> Result<Vec<u8>, Fault> {
    let odd = ("OperationError", "Only whole bytes can be made.");
    let whole = bits.filter(|b| b % 8 == 0).map(|b| b as usize / 8);
    match (how, &k.stuff) {
        (How::Ecdh(other) | How::X25519(other), stuff) => {
            let unlike = ("InvalidAccessError", "The other key does not go with it.");
            let (Stuff::Point(point), true) = (&other.stuff, how.is_for(other.alg)) else {
                return Err(unlike);
            };
            let most = other.alg.curve().map_or(twist::SIZE, Curve::size) * 8;
            let bits = bits.map_or(most, |b| b as usize);
            if bits > most {
                return Err(TOO_MANY);
            }
            let Stuff::Secret(own, _) = stuff else {
                return Err(WRONG_KIND);
            };
            if other.alg != k.alg {
                return Err(unlike);
            }
            let out = match k.alg.curve() {
                Some(curve) => curve.shared(own, point),
                None => twist::shared(own, point),
            };
            let mut out = out.ok_or(FAILED)?;
            written::cut(&mut out, bits);
            Ok(out)
        }
        (How::Hkdf { sha, salt, info }, Stuff::Bytes(secret, _)) => {
            let size = whole.ok_or(odd)?;
            let out = (size <= 255 * sha.sizes().0 / 8)
                .then(|| ciphers::hkdf(*sha, secret, salt, info, size));
            out.flatten().ok_or(TOO_MANY)
        }
        (How::Pbkdf2 { sha, salt, rounds }, Stuff::Bytes(secret, _)) => {
            let size = whole.ok_or(odd)?;
            let blocks = (size * 8).div_ceil(sha.sizes().0) as u64;
            let fits = *rounds > 0 && u64::from(*rounds) * blocks <= ROUNDS;
            fits.then(|| ciphers::pbkdf2(*sha, secret, salt, *rounds, size))
                .ok_or(TOO_MANY)
        }
        _ => Err(WRONG_KIND),
    }
}
fn derive_bits(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key, bits) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let alg = given(vm, alg)?;
    let key = given::key(vm, key)?;
    let bits = match bits.is_nullish() {
        true => None,
        false => Some(conv::enforce(vm, bits, 0.0, f64::from(u32::MAX))? as u32),
    };
    let how = how(vm, &alg, For::Deriving)?;
    let out = allow(&key, &how, DERIVE_BITS).and_then(|()| derive(&how, &key, bits));
    let out = told(vm, out)?;
    Ok(vm.new_buffer(out).into())
}
fn derive_key(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, key, into) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let (extractable, uses) = (c.arg(vm, 3), c.arg(vm, 4));
    let alg = given(vm, alg)?;
    let key = given::key(vm, key)?;
    let into = given(vm, into)?;
    let extractable = vm.truthy(extractable);
    let uses = given::uses(vm, uses)?;
    let how = how(vm, &alg, For::Deriving)?;
    let read = wanted(vm, &into, To::Read)?;
    let measured = wanted(vm, &into, To::Measure)?;
    let made = || {
        allow(&key, &how, DERIVE_KEY)?;
        let bits = length(&measured)?;
        let out = Written::Bytes(derive(&how, &key, bits)?);
        written::read("raw-secret", &out, &read, extractable, uses)
    };
    let made = told(vm, made())?;
    new_key(vm, made)
}

fn wrap(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (format, inner) = (c.arg(vm, 0), c.arg(vm, 1));
    let (key, alg) = (c.arg(vm, 2), c.arg(vm, 3));
    let format = given::format(vm, format)?;
    let inner = given::key(vm, inner)?;
    let key = given::key(vm, key)?;
    let alg = given(vm, alg)?;
    let how = how(vm, &alg, For::Wrapping)?;
    let sealed = || {
        allow(&key, &how, WRAP)?;
        let data = match write(format, &inner)? {
            Written::Bytes(b) => b,
            Written::Web(k) => k.to_json().into_bytes(),
        };
        cipher(&how, &key, &data, true)
    };
    let sealed = told(vm, sealed())?;
    Ok(vm.new_buffer(sealed).into())
}
fn unwrap(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (format, data, key) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let (alg, into) = (c.arg(vm, 3), c.arg(vm, 4));
    let (extractable, uses) = (c.arg(vm, 5), c.arg(vm, 6));
    let format = given::format(vm, format)?;
    let data = buffer(vm, data)?;
    let key = given::key(vm, key)?;
    let alg = given(vm, alg)?;
    let into = given(vm, into)?;
    let extractable = vm.truthy(extractable);
    let uses = given::uses(vm, uses)?;
    let how = how(vm, &alg, For::Wrapping)?;
    let wanted = wanted(vm, &into, To::Read)?;
    let data = source(vm, data)?;
    let out = allow(&key, &how, UNWRAP).and_then(|()| cipher(&how, &key, &data, false));
    let out = told(vm, out)?;
    let data = match format {
        "jwk" => {
            let unreadable = ("DataError", "The key cannot be read.");
            let text = String::from_utf8(out).map_err(|_| unreadable);
            let text = told(vm, text)?;
            let o = match vm.parse_json(&text) {
                Ok(o) if o.is_object() => vm.root(o),
                Err(t) if t.is_stopped() => return Err(t),
                _ => return told(vm, Err(unreadable)),
            };
            let key = web_key(vm, o)?;
            if key.text("kty").is_none() {
                return told(vm, Err(unreadable));
            }
            Written::Web(key)
        }
        _ => Written::Bytes(out),
    };
    let key = written::read(format, &data, &wanted, extractable, uses);
    let key = told(vm, key)?;
    new_key(vm, key)
}

/// The public key that belongs to a private one.
fn public(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (key, uses) = (c.arg(vm, 0), c.arg(vm, 1));
    let k = given::key(vm, key)?;
    let uses = given::uses(vm, uses)?;
    let stuff = match &k.stuff {
        Stuff::Bytes(..) => Err(("NotSupportedError", "Such a key has no public one.")),
        Stuff::Point(_) | Stuff::Rsa(_) => Err(("InvalidAccessError", "The key is public.")),
        Stuff::Secret(_, p) => Ok(Stuff::Point(p.clone())),
        Stuff::RsaSecret(k) => Ok(Stuff::Rsa(k.open.clone())),
    };
    let stuff = told(vm, stuff)?;
    if uses & !k.alg.uses(true) != 0 {
        return told(vm, Err(written::MISUSED));
    }
    let open = Raw {
        stuff,
        extractable: true,
        uses,
        ..k
    };
    new_key(vm, open)
}
fn digest(vm: &mut Vm, c: &Call) -> Res<Value> {
    let (alg, data) = (c.arg(vm, 0), c.arg(vm, 1));
    let alg = given(vm, alg)?;
    let data = buffer(vm, data)?;
    let kind = any_digest(vm, &alg)?;
    let data = source(vm, data)?;
    let out = match kind {
        Digest::Sha(sha) => crate::digest::digest(sha, &data),
        #[cfg(feature = "rare-keys")]
        Digest::Sponge(kind) => rare::digest(&kind, &data),
        #[cfg(not(feature = "rare-keys"))]
        Digest::Sponge(_) => return no_digest(vm),
    };
    Ok(vm.new_buffer(out).into())
}

/// Each of them by the number that stands with it in the list of methods. All
/// is told by a promise, also what is wrong with the arguments.
pub fn run(vm: &mut Vm, c: &Call) -> Res<Value> {
    const ALL: [(usize, fn(&mut Vm, &Call) -> Res<Value>); 13] = [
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
        (2, digest),
        (2, public),
    ];
    let (least, run) = ALL[c.data as usize];
    let r = crate::idl::this_single(vm, c, &crate::misc::SUBTLE_CRYPTO)
        .and_then(|()| crate::idl::need(vm, c, least))
        .and_then(|()| run(vm, c));
    as_promise(vm, r).map(Value::from)
}

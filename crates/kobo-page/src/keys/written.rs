//! Keys written down in the forms that others can read, and read from them.
//! No script is asked anything here: what it gave has been taken apart before.

use super::given::{Wanted, WebKey, USES, WEB_KEY};
use super::rsa::{Private, SECRETS};
use super::twist::{self, Twist};
use super::{der, Alg, Public, Raw, Stuff};
use crate::conv;
use crate::digest::Sha;
use crate::encoding::base64;
use kobo_js::{Obj, Value, Vm};
use std::rc::Rc;

/// The name of an error and what is wrong.
pub type Fault = (&'static str, &'static str);
const UNREADABLE: Fault = ("DataError", "The key cannot be read.");
const NO_SUCH_FORM: Fault = ("NotSupportedError", "Such keys have another form.");
pub const USELESS: Fault = ("SyntaxError", "The key would be of no use.");
pub const MISUSED: Fault = ("SyntaxError", "Such a key cannot be used for that.");
pub const NO_SUCH_CURVE: Fault = ("NotSupportedError", "There is no such curve here.");

/// A key outside of the engine.
pub enum Written {
    Bytes(Vec<u8>),
    Web(WebKey),
}

impl Alg {
    /// What it is called in a JSON Web Key.
    fn web_name(self, size: usize) -> Option<String> {
        let of = |sha: Sha| sha.sizes().0;
        Some(match self {
            Alg::Twist(Twist::Ed) => "Ed25519".into(),
            Alg::Cbc => format!("A{}CBC", size * 8),
            Alg::Ctr => format!("A{}CTR", size * 8),
            Alg::Gcm => format!("A{}GCM", size * 8),
            Alg::Wrap => format!("A{}KW", size * 8),
            Alg::Ocb => format!("A{}OCB", size * 8),
            Alg::ChaCha => "C20P".into(),
            Alg::Kmac(half) => format!("K{half}"),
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
    /// Whether a JSON Web Key may say that it is for this.
    fn is_called(self, name: &str, size: usize) -> bool {
        match self {
            Alg::Ecdsa(c) => name == c.signs_as(),
            Alg::Twist(Twist::Ed) => matches!(name, "Ed25519" | "EdDSA"),
            _ => self.web_name(size).is_none_or(|own| own == name),
        }
    }
    /// The form of bytes alone goes by two more names, one for keys that are
    /// secret and one for those that are not.
    fn plain(self, format: &'static str) -> &'static str {
        let is_secret = self.is_shared() || self.only_derives();
        match format {
            // Whatever came after those names has no other.
            "raw" if matches!(self, Alg::Ocb | Alg::ChaCha | Alg::Kmac(_)) => "",
            "raw-secret" if is_secret => "raw",
            "raw-public" if !is_secret && !self.is_rsa() => "raw",
            f => f,
        }
    }
    fn is_rsa(self) -> bool {
        matches!(self, Alg::Rsa(_) | Alg::Pss(_) | Alg::Oaep(_))
    }
    /// Keys that are nothing but bytes, and are only there to make others.
    pub fn only_derives(self) -> bool {
        matches!(self, Alg::Pbkdf2 | Alg::Hkdf)
    }
}

/// The key that this is. The faults come in the order in which the standard
/// looks for them.
pub fn read(
    format: &'static str,
    data: &Written,
    wanted: &Wanted,
    extractable: bool,
    uses: u16,
) -> Result<Raw, Fault> {
    let alg = wanted.alg;
    let format = alg.plain(format);
    if !wanted.is_known {
        return Err(NO_SUCH_CURVE);
    }
    if alg.has_any_length() && wanted.bits == Some(0) {
        return Err(UNREADABLE);
    }
    let is_shared = alg.is_shared();
    let has_form = match format {
        "raw" => !alg.is_rsa(),
        "jwk" => !alg.only_derives(),
        _ => !is_shared && !alg.only_derives(),
    };
    if !has_form && !is_shared {
        return Err(NO_SUCH_FORM);
    }
    let public = match data {
        _ if is_shared || alg.only_derives() => false,
        Written::Web(key) => key.text("d").is_none(),
        Written::Bytes(_) => format != "pkcs8",
    };
    if uses & !alg.uses(public) != 0 {
        return Err(MISUSED);
    }
    if !has_form {
        return Err(NO_SUCH_FORM);
    }
    if alg.only_derives() && extractable {
        return Err(("SyntaxError", "Such a key cannot be taken out again."));
    }
    let stuff = match data {
        Written::Bytes(b) => from_bytes(format, b, wanted),
        Written::Web(key) => from_web(key, wanted, extractable, uses),
    };
    let stuff = stuff.ok_or(UNREADABLE)?;
    if uses == 0 && !public {
        return Err(USELESS);
    }
    Ok(Raw {
        alg,
        stuff,
        extractable,
        uses,
    })
}
fn from_bytes(format: &str, bytes: &[u8], wanted: &Wanted) -> Option<Stuff> {
    match (wanted.alg, format) {
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "raw") => c.point(bytes).map(Stuff::Point),
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "spki") => c.from_spki(bytes).map(Stuff::Point),
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "pkcs8") => {
            let s = c.from_pkcs8(bytes)?;
            c.point_of(&s).map(|p| Stuff::Secret(s, p))
        }
        (Alg::Twist(_), "raw") => {
            (bytes.len() == twist::SIZE).then(|| Stuff::Point(bytes.to_vec()))
        }
        (Alg::Twist(t), "spki") => t.from_spki(bytes).map(Stuff::Point),
        (Alg::Twist(t), "pkcs8") => {
            let s = t.from_pkcs8(bytes)?;
            t.point_of(&s).map(|p| Stuff::Secret(s, p))
        }
        (Alg::Rsa(_) | Alg::Pss(_) | Alg::Oaep(_), "spki") => rsa_from_spki(bytes).map(Stuff::Rsa),
        (Alg::Rsa(_) | Alg::Pss(_) | Alg::Oaep(_), "pkcs8") => rsa_from_pkcs8(bytes),
        (_, "raw") => secret_of(wanted, bytes.to_vec()),
        _ => None,
    }
}
/// The bytes of a key that both sides know, if there are as many as there
/// should be.
fn secret_of(wanted: &Wanted, mut bytes: Vec<u8>) -> Option<Stuff> {
    let mut bits = bytes.len() * 8;
    match (wanted.alg, wanted.bits) {
        (a, None) if a.has_any_length() => (bits > 0).then_some(())?,
        (a, Some(b)) if a.has_any_length() => {
            // Only the last byte may have more than was asked for.
            let b = b as usize;
            (b.div_ceil(8) == bytes.len()).then_some(())?;
            cut(&mut bytes, b);
            bits = b;
        }
        (Alg::ChaCha, _) => (bits == 256).then_some(())?,
        (a, _) if a.is_aes() => matches!(bits, 128 | 192 | 256).then_some(())?,
        _ => {}
    }
    Some(Stuff::Bytes(bytes, bits))
}
/// Leaves the first bits of these bytes. The rest of the last byte is zero.
pub fn cut(bytes: &mut Vec<u8>, bits: usize) {
    bytes.truncate(bits.div_ceil(8));
    if let (Some(last), 1..) = (bytes.last_mut(), bits % 8) {
        *last &= !(0xff >> (bits % 8));
    }
}
fn from_web(key: &WebKey, wanted: &Wanted, extractable: bool, uses: u16) -> Option<Stuff> {
    let alg = wanted.alg;
    let meant = match alg {
        Alg::Ecdsa(_) | Alg::Rsa(_) | Alg::Pss(_) | Alg::Twist(Twist::Ed) => "sig",
        Alg::Hmac(_) | Alg::Kmac(_) => "sig",
        _ => "enc",
    };
    let is_meant = uses == 0 || key.text("use").is_none_or(|u| u == meant);
    let allows = key.uses.is_none_or(|u| u.is_some_and(|u| uses & !u == 0));
    let may_leave = key.ext != Some(false) || !extractable;
    (is_meant && allows && may_leave).then_some(())?;
    let stuff = match (alg, key.text("kty")?) {
        (Alg::Ecdsa(c) | Alg::Ecdh(c), "EC") => {
            (key.text("crv")? == c.name()).then_some(())?;
            let (x, y) = (key.bytes("x")?, key.bytes("y")?);
            (x.len() == c.size() && y.len() == c.size()).then_some(())?;
            let point = c.point(&[&[4], &*x, &*y].concat())?;
            match key.text("d") {
                None => Stuff::Point(point),
                Some(_) => {
                    let d = key.bytes("d")?;
                    (d.len() == c.size() && c.point_of(&d)? == point).then_some(())?;
                    Stuff::Secret(d, point)
                }
            }
        }
        (Alg::Twist(t), "OKP") => {
            let x = key.bytes("x")?;
            (key.text("crv")? == t.name() && x.len() == twist::SIZE).then_some(())?;
            match key.text("d") {
                None => Stuff::Point(x),
                Some(_) => {
                    let d = key.bytes("d")?;
                    (t.point_of(&d)? == x).then_some(())?;
                    Stuff::Secret(d, x)
                }
            }
        }
        (_, "RSA") if alg.is_rsa() => {
            let open = Public::new(&key.bytes("n")?, &key.bytes("e")?)?;
            match key.text("d") {
                None => Stuff::Rsa(open),
                Some(_) => {
                    (!key.has_others).then_some(())?;
                    let mut secrets = SECRETS.map(|_| Vec::new());
                    for (s, name) in secrets.iter_mut().zip(SECRETS) {
                        *s = key.bytes(name)?;
                    }
                    Stuff::RsaSecret(Rc::new(Private::new(open, secrets)?))
                }
            }
        }
        (_, "oct") if alg.is_shared() => secret_of(wanted, key.bytes("k")?)?,
        _ => return None,
    };
    let size = match &stuff {
        Stuff::Bytes(b, _) => b.len(),
        _ => 0,
    };
    let is_named = key.text("alg").is_none_or(|n| alg.is_called(n, size));
    is_named.then_some(stuff)
}

pub fn write(format: &'static str, k: &Raw) -> Result<Written, Fault> {
    let format = k.alg.plain(format);
    if format == "jwk" {
        return Ok(Written::Web(to_web(k)));
    }
    if let Alg::Twist(t) = k.alg {
        match (&k.stuff, format) {
            (Stuff::Point(p), "spki") => return Ok(Written::Bytes(t.to_spki(p))),
            (Stuff::Secret(s, _), "pkcs8") => return Ok(Written::Bytes(t.to_pkcs8(s))),
            _ => {}
        }
    }
    Ok(Written::Bytes(match (&k.stuff, format, k.alg.curve()) {
        (Stuff::Bytes(b, _), "raw", _) => b.clone(),
        (Stuff::Point(p), "raw", _) => p.clone(),
        (Stuff::Point(p), "spki", Some(c)) => c.to_spki(p),
        (Stuff::Secret(s, p), "pkcs8", Some(c)) => c.to_pkcs8(s, p),
        (Stuff::Rsa(p), "spki", _) => rsa_to_spki(p),
        (Stuff::Bytes(..), ..) => return Err(NO_SUCH_FORM),
        (Stuff::RsaSecret(k), "pkcs8", _) => rsa_to_pkcs8(k),
        (Stuff::Rsa(_) | Stuff::RsaSecret(_), "raw", _) => return Err(NO_SUCH_FORM),
        _ => return Err(("InvalidAccessError", "Such keys have another form.")),
    }))
}
fn to_web(k: &Raw) -> WebKey {
    let text = |b: &[u8]| {
        let t = base64(b).replace('+', "-").replace('/', "_");
        t.trim_end_matches('=').to_string()
    };
    let mut all: Vec<(&'static str, String)> = Vec::new();
    let mut size = 0;
    match &k.stuff {
        Stuff::Bytes(b, _) => {
            size = b.len();
            all.extend([("kty", "oct".into()), ("k", text(b))]);
        }
        Stuff::Point(p) | Stuff::Secret(_, p) => {
            match k.alg.curve() {
                Some(curve) => {
                    let (x, y) = p[1..].split_at(p.len() / 2);
                    all.extend([
                        ("kty", "EC".into()),
                        ("crv", curve.name().into()),
                        ("x", text(x)),
                        ("y", text(y)),
                    ]);
                }
                None => all.extend([
                    ("kty", "OKP".into()),
                    ("crv", k.alg.name().into()),
                    ("x", text(p)),
                ]),
            }
            if let Stuff::Secret(d, _) = &k.stuff {
                all.push(("d", text(d)));
            }
        }
        Stuff::Rsa(p) => {
            all.extend([("kty", "RSA".into()), ("n", text(&p.n)), ("e", text(&p.e))]);
        }
        Stuff::RsaSecret(k) => {
            let (n, e) = (text(&k.open.n), text(&k.open.e));
            all.extend([("kty", "RSA".into()), ("n", n), ("e", e)]);
            all.extend(
                SECRETS
                    .iter()
                    .zip(&k.secrets)
                    .map(|(name, s)| (*name, text(s))),
            );
        }
    }
    all.extend(k.alg.web_name(size).map(|n| ("alg", n)));
    WebKey {
        texts: all,
        // Only keys that may leave are written down at all.
        ext: Some(true),
        uses: Some(Some(k.uses)),
        has_others: false,
    }
}
impl WebKey {
    fn uses(&self) -> impl Iterator<Item = &'static str> {
        let uses = self.uses.flatten().unwrap_or(0);
        let all = USES.iter().enumerate();
        all.filter(move |u| uses >> u.0 & 1 == 1).map(|u| *u.1)
    }
    /// The same as an object of the page.
    pub fn to_object(&self, vm: &mut Vm) -> Obj {
        let mut out = Vec::new();
        for name in WEB_KEY {
            let v = match name {
                "ext" => Value::bool(self.ext == Some(true)),
                "key_ops" => {
                    let uses = self.uses().map(|u| vm.new_str(u)).collect();
                    vm.new_array(uses).into()
                }
                _ => match self.text(name) {
                    Some(t) => vm.new_str(t),
                    None => continue,
                },
            };
            out.push((name, vm.root(v)));
        }
        conv::dict(vm, &out)
    }
    /// The same as text. It is written here, as a page can change what its own
    /// objects look like when they are turned into JSON, and must not learn
    /// of a key that way. Nothing in it needs to be escaped.
    pub fn to_json(&self) -> String {
        let mut out = Vec::new();
        for name in WEB_KEY {
            let v = match name {
                "ext" => (self.ext == Some(true)).to_string(),
                "key_ops" => {
                    let uses: Vec<_> = self.uses().map(|u| format!("\"{u}\"")).collect();
                    format!("[{}]", uses.join(","))
                }
                _ => match self.text(name) {
                    Some(t) => format!("\"{t}\""),
                    None => continue,
                },
            };
            out.push(format!("\"{name}\":{v}"));
        }
        format!("{{{}}}", out.join(","))
    }
}

// ---- RSA ----

const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
fn rsa_name() -> Vec<u8> {
    let (name, none) = (der::part(der::NAME, &[RSA]), der::part(der::NULL, &[]));
    der::part(der::LIST, &[&name, &none])
}
fn rsa_from_spki(bytes: &[u8]) -> Option<Public> {
    let mut all = der::Reader(bytes);
    let mut key = all.list()?;
    (key.list()?.take(der::NAME)? == RSA).then_some(())?;
    let mut bits = der::Reader(key.take(der::BITS)?.strip_prefix(&[0])?);
    let mut numbers = bits.list()?;
    let open = Public::new(numbers.natural()?, numbers.natural()?);
    let is_whole = all.is_empty() && key.is_empty() && bits.is_empty() && numbers.is_empty();
    open.filter(|_| is_whole)
}
fn rsa_to_spki(k: &Public) -> Vec<u8> {
    let numbers = der::part(der::LIST, &[&der::number(&k.n), &der::number(&k.e)]);
    let bits = der::part(der::BITS, &[&[0], &numbers]);
    der::part(der::LIST, &[&rsa_name(), &bits])
}
/// The two versions that stand before the key are zero, as a key with more
/// than two primes is written with another one.
fn rsa_from_pkcs8(bytes: &[u8]) -> Option<Stuff> {
    let mut all = der::Reader(bytes);
    let mut info = all.list()?;
    (info.take(der::NUMBER)? == [0]).then_some(())?;
    (info.list()?.take(der::NAME)? == RSA).then_some(())?;
    let mut key = der::Reader(info.take(der::BYTES)?);
    let mut numbers = key.list()?;
    (numbers.take(der::NUMBER)? == [0]).then_some(())?;
    let open = Public::new(numbers.natural()?, numbers.natural()?)?;
    let mut secrets = SECRETS.map(|_| Vec::new());
    for s in &mut secrets {
        *s = numbers.natural()?.to_vec();
    }
    (all.is_empty() && key.is_empty() && numbers.is_empty()).then_some(())?;
    Some(Stuff::RsaSecret(Rc::new(Private::new(open, secrets)?)))
}
fn rsa_to_pkcs8(k: &Private) -> Vec<u8> {
    let zero = der::number(&[0]);
    let mut numbers = [&zero[..], &der::number(&k.open.n), &der::number(&k.open.e)].concat();
    k.secrets
        .iter()
        .for_each(|s| numbers.extend(der::number(s)));
    let key = der::part(der::BYTES, &[&der::part(der::LIST, &[&numbers])]);
    der::part(der::LIST, &[&zero, &rsa_name(), &key])
}

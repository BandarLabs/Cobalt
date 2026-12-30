//! What `SubtleCrypto.supports` answers: whether something could be done with
//! an algorithm, before anybody has made a key for it. The algorithm is read as
//! the method itself would read it, and what that throws means no.

use super::given::{given, how, wanted, For, Given, How, To};
use super::{length, twist, Alg, Curve, Search, Stuff};
use crate::conv;
use kobo_js::{Call, Res, Value, Vm};

/// The number of bits that are wanted, or the algorithm of the key.
enum More {
    Bits(Option<u32>),
    For(Given),
}

/// Whether what an algorithm says of itself can be worked with.
fn is_sound(how: &How) -> bool {
    match how {
        How::Cbc(iv) => iv.len() == 16,
        How::Ctr(start, bits) => start.len() == 16 && (1..=128).contains(bits),
        How::Gcm { tag, .. } => super::TAGS.contains(tag),
        How::Ocb { iv, tag, .. } => (1..=15).contains(&iv.len()) && super::OCB_TAGS.contains(tag),
        How::ChaCha { iv, tag, .. } => iv.len() == 12 && *tag == 128,
        _ => true,
    }
}
/// Whether a secret can give so many bits.
fn gives(how: &How, bits: Option<u32>) -> bool {
    let whole = bits.filter(|b| b % 8 == 0);
    match how {
        How::Ecdh(other) | How::X25519(other) => {
            let most = other.alg.curve().map_or(twist::SIZE, Curve::size) * 8;
            let is_open = matches!(other.stuff, Stuff::Point(_));
            is_open && how.is_for(other.alg) && bits.is_none_or(|b| b as usize <= most)
        }
        How::Hkdf { sha, .. } => whole.is_some_and(|b| b as usize <= 255 * sha.sizes().0),
        How::Pbkdf2 { rounds, .. } => whole.is_some() && *rounds > 0,
        _ => false,
    }
}
fn has_pair(alg: Alg) -> bool {
    alg.uses(false) != alg.uses(true)
}
/// Whether a key can be made for it, or read. What comes is its algorithm.
fn is_made(vm: &mut Vm, alg: &Given, to: To) -> Res<Option<Alg>> {
    let w = wanted(vm, alg, to)?;
    let is_good = match (&w.open, to) {
        _ if !w.is_known => false,
        (Some((bits, e)), _) => Search::new(*bits as usize, e).is_some(),
        (None, To::Read) => !(w.alg.has_any_length() && w.bits == Some(0)),
        _ => length(&w).is_ok(),
    };
    Ok(is_good.then_some(w.alg))
}
fn can(vm: &mut Vm, what: &str, alg: &Given, more: More) -> Res<bool> {
    let does = |vm: &mut Vm, what| how(vm, alg, what).map(|h| is_sound(&h));
    // A key that is wrapped has to be one that can be written down or read.
    let other = |vm: &mut Vm, what: &str| match &more {
        More::For(inner) => can(vm, what, inner, More::Bits(None)),
        More::Bits(_) => Ok(true),
    };
    Ok(match what {
        "encrypt" | "decrypt" => does(vm, For::Sealing)?,
        "sign" | "verify" => does(vm, For::Signing)?,
        "wrapKey" => does(vm, For::Wrapping)? && other(vm, "exportKey")?,
        "unwrapKey" => does(vm, For::Wrapping)? && other(vm, "importKey")?,
        "digest" => super::given::any_digest(vm, alg).is_ok(),
        "generateKey" => is_made(vm, alg, To::Make)?.is_some(),
        "importKey" => is_made(vm, alg, To::Read)?.is_some(),
        "exportKey" | "getPublicKey" => {
            // Only the name is of interest: nothing else is given for these.
            let alg = Alg::named(&alg.name(vm)?);
            alg.is_some_and(|a| match what {
                "exportKey" => !a.only_derives(),
                _ => has_pair(a),
            })
        }
        "deriveBits" => match more {
            More::Bits(bits) => gives(&how(vm, alg, For::Deriving)?, bits),
            More::For(_) => false,
        },
        "deriveKey" => {
            let More::For(into) = &more else {
                return Ok(false);
            };
            let how = how(vm, alg, For::Deriving)?;
            let measured = wanted(vm, into, To::Measure)?;
            let bits = length(&measured).ok();
            is_made(vm, into, To::Read)?.is_some() && bits.is_some_and(|b| gives(&how, b))
        }
        _ => false,
    })
}
pub fn supports(vm: &mut Vm, c: &Call) -> Res<Value> {
    crate::idl::need(vm, c, 2)?;
    let (what, alg, more) = (c.arg(vm, 0), c.arg(vm, 1), c.arg(vm, 2));
    let what = vm.to_text(what)?.to_string();
    let alg = given(vm, alg)?;
    let more = if more.is_nullish() {
        More::Bits(None)
    } else if more.is_object() || more.is_string() {
        More::For(given(vm, more)?)
    } else {
        let bits = conv::enforce(vm, more, 0.0, f64::from(u32::MAX))?;
        More::Bits(Some(bits as u32))
    };
    match can(vm, &what, &alg, more) {
        Ok(is) => Ok(Value::bool(is)),
        Err(t) if t.is_stopped() => Err(t),
        Err(_) => Ok(Value::FALSE),
    }
}

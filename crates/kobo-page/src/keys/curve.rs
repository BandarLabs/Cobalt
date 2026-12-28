//! Keys on the three curves that pages use. They are kept as bytes, and each use
//! makes them into what the library has for the curve.

use super::der::{self, Reader};
use rand_core::OsRng;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Curve {
    P256,
    P384,
    P521,
}
/// The name of all keys on curves.
const EC: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];

/// Runs the same for each curve, with its library as `c`.
macro_rules! with {
    ($curve:expr, |$c:ident| $do:expr) => {
        match $curve {
            Curve::P256 => {
                use p256 as $c;
                $do
            }
            Curve::P384 => {
                use p384 as $c;
                $do
            }
            Curve::P521 => {
                use p521 as $c;
                $do
            }
        }
    };
}

impl Curve {
    pub fn named(name: &str) -> Option<Curve> {
        match name {
            "P-256" => Some(Curve::P256),
            "P-384" => Some(Curve::P384),
            "P-521" => Some(Curve::P521),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Curve::P256 => "P-256",
            Curve::P384 => "P-384",
            Curve::P521 => "P-521",
        }
    }
    /// What a signature with it is called in a JSON Web Key.
    pub fn signs_as(self) -> &'static str {
        match self {
            Curve::P256 => "ES256",
            Curve::P384 => "ES384",
            Curve::P521 => "ES512",
        }
    }
    /// Bytes in a number.
    pub fn size(self) -> usize {
        match self {
            Curve::P256 => 32,
            Curve::P384 => 48,
            Curve::P521 => 66,
        }
    }
    fn id(self) -> &'static [u8] {
        match self {
            Curve::P256 => &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07],
            Curve::P384 => &[0x2b, 0x81, 0x04, 0x00, 0x22],
            Curve::P521 => &[0x2b, 0x81, 0x04, 0x00, 0x23],
        }
    }
    pub fn new_secret(self) -> Vec<u8> {
        with!(self, |c| c::SecretKey::random(&mut OsRng)
            .to_bytes()
            .to_vec())
    }
    /// The point that belongs to a secret, if that is one.
    pub fn point_of(self, secret: &[u8]) -> Option<Vec<u8>> {
        with!(self, |c| {
            let s = c::SecretKey::from_slice(secret).ok()?;
            Some(s.public_key().to_sec1_bytes().to_vec()).and_then(|p| self.point(&p))
        })
    }
    /// A point as both of its numbers, if it lies on the curve.
    pub fn point(self, bytes: &[u8]) -> Option<Vec<u8>> {
        with!(self, |c| {
            use c::elliptic_curve::sec1::ToEncodedPoint;
            let p = c::PublicKey::from_sec1_bytes(bytes).ok()?;
            Some(p.to_encoded_point(false).as_bytes().to_vec())
        })
    }
    /// What two come to who know a secret each and the point of the other.
    pub fn shared(self, secret: &[u8], point: &[u8]) -> Option<Vec<u8>> {
        with!(self, |c| {
            let s = c::SecretKey::from_slice(secret).ok()?;
            let p = c::PublicKey::from_sec1_bytes(point).ok()?;
            let both = c::ecdh::diffie_hellman(s.to_nonzero_scalar(), p.as_affine());
            Some(both.raw_secret_bytes().to_vec())
        })
    }
    /// A digest as long as the library wants one at least.
    fn whole(self, hash: &[u8]) -> Vec<u8> {
        let mut out = vec![0; self.size().saturating_sub(hash.len())];
        out.extend(hash);
        out
    }
    pub fn sign(self, secret: &[u8], hash: &[u8]) -> Option<Vec<u8>> {
        with!(self, |c| {
            use c::ecdsa::signature::hazmat::PrehashSigner;
            let key = c::ecdsa::SigningKey::from_slice(secret).ok()?;
            let s: c::ecdsa::Signature = key.sign_prehash(&self.whole(hash)).ok()?;
            Some(s.to_bytes().to_vec())
        })
    }
    pub fn signed(self, point: &[u8], hash: &[u8], signature: &[u8]) -> bool {
        with!(self, |c| {
            use c::ecdsa::signature::hazmat::PrehashVerifier;
            let key = c::ecdsa::VerifyingKey::from_sec1_bytes(point);
            let s = c::ecdsa::Signature::from_slice(signature);
            match (key, s) {
                (Ok(k), Ok(s)) => k.verify_prehash(&self.whole(hash), &s).is_ok(),
                _ => false,
            }
        })
    }

    fn names(self) -> Vec<u8> {
        let kind = der::part(der::NAME, &[EC]);
        let curve = der::part(der::NAME, &[self.id()]);
        der::part(der::LIST, &[&kind, &curve])
    }
    fn is_named(self, mut names: Reader) -> bool {
        names.take(der::NAME) == Some(EC) && names.take(der::NAME) == Some(self.id())
    }
    /// A point as others write it, `SubjectPublicKeyInfo`.
    pub fn to_spki(self, point: &[u8]) -> Vec<u8> {
        let bits = der::part(der::BITS, &[&[0], point]);
        der::part(der::LIST, &[&self.names(), &bits])
    }
    pub fn from_spki(self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut all = Reader(bytes);
        let mut key = all.list()?;
        let names = key.list()?;
        let point = key.take(der::BITS)?.strip_prefix(&[0])?;
        let is_whole = all.is_empty() && key.is_empty();
        (is_whole && self.is_named(names)).then_some(())?;
        self.point(point)
    }
    /// A secret as others write it, `PrivateKeyInfo`.
    pub fn to_pkcs8(self, secret: &[u8], point: &[u8]) -> Vec<u8> {
        let one = der::number(&[1]);
        let secret = der::part(der::BYTES, &[secret]);
        let point = der::part(der::BITS, &[&[0], point]);
        let point = der::part(0xa1, &[&point]);
        let key = der::part(der::LIST, &[&one, &secret, &point]);
        let key = der::part(der::BYTES, &[&key]);
        der::part(
            der::LIST,
            &[&der::part(der::NUMBER, &[&[0]]), &self.names(), &key],
        )
    }
    pub fn from_pkcs8(self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut all = Reader(bytes);
        let mut info = all.list()?;
        info.take(der::NUMBER)?;
        let names = info.list()?;
        (all.is_empty() && self.is_named(names)).then_some(())?;
        let mut key = Reader(info.take(der::BYTES)?);
        let mut key = key.list()?;
        (key.take(der::NUMBER)? == [1]).then_some(())?;
        let secret = key.take(der::BYTES)?;
        let point = self.point_of(secret)?;
        // The point may stand behind it, and has to be the one of the secret.
        while let Some((kind, part)) = key.next() {
            if kind == 0xa1 {
                let said = Reader(part).take(der::BITS)?.strip_prefix(&[0])?;
                (self.point(said)? == point).then_some(())?;
            }
        }
        Some(secret.to_vec())
    }
}

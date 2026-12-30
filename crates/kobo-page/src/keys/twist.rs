//! Keys on the curve that has one form for signatures and one for secrets that
//! two share, Ed25519 and X25519. Both kinds are 32 bytes with either half.
//!
//! Any 32 bytes are taken for a key of somebody else, as the standard has it.
//! What is no point of the curve, or one of the few from which nothing secret
//! can come, is only found out when the key is used.

use super::der::{self, Reader};
use curve25519_dalek::montgomery::MontgomeryPoint;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Twist {
    /// Signs.
    Ed,
    /// Shares secrets.
    X,
}
pub const SIZE: usize = 32;

impl Twist {
    pub fn name(self) -> &'static str {
        match self {
            Twist::Ed => "Ed25519",
            Twist::X => "X25519",
        }
    }
    fn id(self) -> &'static [u8] {
        match self {
            Twist::Ed => &[0x2b, 0x65, 0x70],
            Twist::X => &[0x2b, 0x65, 0x6e],
        }
    }
    /// The open half that belongs to a secret.
    pub fn point_of(self, secret: &[u8]) -> Option<Vec<u8>> {
        let secret = secret.try_into().ok()?;
        Some(match self {
            Twist::Ed => SigningKey::from_bytes(secret)
                .verifying_key()
                .to_bytes()
                .to_vec(),
            Twist::X => MontgomeryPoint::mul_base_clamped(*secret)
                .to_bytes()
                .to_vec(),
        })
    }
    fn names(self) -> Vec<u8> {
        der::part(der::LIST, &[&der::part(der::NAME, &[self.id()])])
    }
    /// Nothing may stand behind the name.
    fn is_named(self, mut names: Reader) -> bool {
        names.take(der::NAME) == Some(self.id()) && names.is_empty()
    }
    pub fn to_spki(self, point: &[u8]) -> Vec<u8> {
        let bits = der::part(der::BITS, &[&[0], point]);
        der::part(der::LIST, &[&self.names(), &bits])
    }
    pub fn from_spki(self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut all = Reader(bytes);
        let mut key = all.list()?;
        let is_named = self.is_named(key.list()?);
        let point = key.take(der::BITS)?.strip_prefix(&[0])?;
        let is_whole = all.is_empty() && key.is_empty() && point.len() == SIZE;
        (is_whole && is_named).then(|| point.to_vec())
    }
    pub fn to_pkcs8(self, secret: &[u8]) -> Vec<u8> {
        let key = der::part(der::BYTES, &[&der::part(der::BYTES, &[secret])]);
        der::part(der::LIST, &[&der::number(&[0]), &self.names(), &key])
    }
    pub fn from_pkcs8(self, bytes: &[u8]) -> Option<Vec<u8>> {
        let mut all = Reader(bytes);
        let mut info = all.list()?;
        // The second version may have the open half behind the secret one.
        matches!(info.take(der::NUMBER)?, [0 | 1]).then_some(())?;
        let is_named = self.is_named(info.list()?);
        let mut key = Reader(info.take(der::BYTES)?);
        let secret = key.take(der::BYTES)?;
        let is_whole = all.is_empty() && key.is_empty() && secret.len() == SIZE;
        (is_whole && is_named).then(|| secret.to_vec())
    }
}
pub fn sign(secret: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let key = SigningKey::from_bytes(secret.try_into().ok()?);
    Some(key.sign(data).to_bytes().to_vec())
}
/// Whether it is a signature of the data. The strict way also refuses the few
/// points with which one signature can be good for any data.
pub fn signed(point: &[u8], data: &[u8], signature: &[u8]) -> bool {
    let key = point.try_into().ok();
    let key = key.and_then(|p| VerifyingKey::from_bytes(p).ok());
    match (key, Signature::from_slice(signature)) {
        (Some(k), Ok(s)) => k.verify_strict(data, &s).is_ok(),
        _ => false,
    }
}
/// What two come to who know a secret each and the point of the other. `None`
/// when it is zero, as then it depends on neither secret.
pub fn shared(secret: &[u8], point: &[u8]) -> Option<Vec<u8>> {
    let point = MontgomeryPoint(point.try_into().ok()?);
    let both = point.mul_clamped(secret.try_into().ok()?).to_bytes();
    let any = both.iter().fold(0, |all, b| all | b);
    (any != 0).then(|| both.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example of RFC 7748, section 6.1.
    #[test]
    fn two_secrets_come_to_the_one_that_the_standard_says() {
        let bytes = |t: &str| -> Vec<u8> {
            let digit = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).expect("two digits");
            (0..t.len()).step_by(2).map(digit).collect()
        };
        let own = bytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
        let other = bytes("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
        let both = bytes("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        let own_point = Twist::X.point_of(&own).expect("32 bytes");
        assert_eq!(
            own_point,
            bytes("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
        );
        assert_eq!(shared(&other, &own_point), Some(both));
        assert_eq!(shared(&own, &[0; 32]), None);
    }
}

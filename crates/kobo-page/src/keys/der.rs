//! The little of DER that keys are wrapped in: parts with a kind and a length,
//! some of which hold others.

pub const NUMBER: u8 = 2;
pub const BITS: u8 = 3;
pub const BYTES: u8 = 4;
pub const NULL: u8 = 5;
pub const NAME: u8 = 6;
pub const LIST: u8 = 0x30;

pub struct Reader<'a>(pub &'a [u8]);
impl<'a> Reader<'a> {
    /// The next part, with its kind.
    pub fn next(&mut self) -> Option<(u8, &'a [u8])> {
        let (&kind, rest) = self.0.split_first()?;
        let (&first, mut rest) = rest.split_first()?;
        let mut n = usize::from(first);
        if n >= 0x80 {
            let many = n & 0x7f;
            if many == 0 || many > 4 || rest.len() < many {
                return None;
            }
            let (length, after) = rest.split_at(many);
            n = length.iter().fold(0, |n, &b| n << 8 | usize::from(b));
            rest = after;
        }
        if rest.len() < n {
            return None;
        }
        let (part, rest) = rest.split_at(n);
        self.0 = rest;
        Some((kind, part))
    }
    /// The next part if it is of this kind.
    pub fn take(&mut self, kind: u8) -> Option<&'a [u8]> {
        self.next().filter(|p| p.0 == kind).map(|p| p.1)
    }
    pub fn list(&mut self) -> Option<Reader<'a>> {
        self.take(LIST).map(Reader)
    }
    /// A number that is not negative.
    pub fn natural(&mut self) -> Option<&'a [u8]> {
        let n = self.take(NUMBER)?;
        n.first().is_some_and(|b| b & 0x80 == 0).then_some(n)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub fn part(kind: u8, all: &[&[u8]]) -> Vec<u8> {
    let n: usize = all.iter().map(|p| p.len()).sum();
    let mut out = vec![kind];
    if n < 0x80 {
        out.push(n as u8);
    } else {
        let length = n.to_be_bytes();
        let from = length.iter().position(|&b| b != 0).unwrap_or(0);
        out.push(0x80 | (length.len() - from) as u8);
        out.extend_from_slice(&length[from..]);
    }
    all.iter().for_each(|p| out.extend_from_slice(p));
    out
}
/// A number that is not negative.
pub fn number(bytes: &[u8]) -> Vec<u8> {
    let from = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    let bytes = &bytes[from..];
    // A one in front would make it negative, and nothing at all is no number.
    let zero: &[u8] = match bytes.first() {
        Some(b) if b & 0x80 == 0 => &[],
        _ => &[0],
    };
    part(NUMBER, &[zero, bytes])
}

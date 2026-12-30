//! The bytes of a buffer.

use std::ops::{Deref, DerefMut};

/// Memory of the host that scripts may see as an `ArrayBuffer`.
#[cfg(feature = "lent")]
pub trait Lender {
    fn bytes(&self) -> &[u8];
    fn bytes_mut(&mut self) -> &mut [u8];
}

/// The bytes of a buffer: its own, or, with the feature `lent`, those of
/// something of the host.
pub enum Bytes {
    Own(Vec<u8>),
    /// These can neither be handed over nor made more.
    #[cfg(feature = "lent")]
    Lent(Box<dyn Lender>),
}
impl Bytes {
    pub fn is_lent(&self) -> bool {
        match self {
            Bytes::Own(_) => false,
            #[cfg(feature = "lent")]
            Bytes::Lent(_) => true,
        }
    }
    /// What the buffer itself takes of the memory.
    pub fn capacity(&self) -> usize {
        match self {
            Bytes::Own(b) => b.capacity(),
            #[cfg(feature = "lent")]
            Bytes::Lent(_) => 0,
        }
    }
    /// Its own bytes, to make them more or fewer. Of lent ones it gets a copy.
    pub fn own(&mut self) -> &mut Vec<u8> {
        #[cfg(feature = "lent")]
        if self.is_lent() {
            *self = Bytes::Own(self.to_vec());
        }
        match self {
            Bytes::Own(b) => b,
            #[cfg(feature = "lent")]
            Bytes::Lent(_) => unreachable!("they were copied"),
        }
    }
    /// The bytes without the buffer, which has none then.
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(self.own())
    }
}
impl Default for Bytes {
    fn default() -> Self {
        Bytes::Own(Vec::new())
    }
}
impl From<Vec<u8>> for Bytes {
    fn from(b: Vec<u8>) -> Self {
        Bytes::Own(b)
    }
}
impl Deref for Bytes {
    type Target = [u8];
    #[inline(always)]
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Own(b) => b,
            #[cfg(feature = "lent")]
            Bytes::Lent(l) => l.bytes(),
        }
    }
}
impl DerefMut for Bytes {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [u8] {
        match self {
            Bytes::Own(b) => b,
            #[cfg(feature = "lent")]
            Bytes::Lent(l) => l.bytes_mut(),
        }
    }
}

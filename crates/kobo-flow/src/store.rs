//! Room for a great many of the same kind, which grows without moving what is
//! there: for a moment a list that moves takes the room twice.

use std::ops::{Index, IndexMut};

const BITS: usize = 9;
const MANY: usize = 1 << BITS;

pub(crate) struct Store<T> {
    parts: Vec<Vec<T>>,
}
impl<T> Default for Store<T> {
    fn default() -> Self {
        Store { parts: Vec::new() }
    }
}
impl<T> Store<T> {
    pub fn len(&self) -> usize {
        let last = self.parts.last().map_or(0, Vec::len);
        (self.parts.len().max(1) - 1) * MANY + last
    }
    pub fn push(&mut self, t: T) {
        match self.parts.last_mut() {
            Some(p) if p.len() < MANY => p.push(t),
            // Small pages need no more than they have.
            None => self.parts.push(vec![t]),
            _ => {
                let mut p = Vec::with_capacity(MANY);
                p.push(t);
                self.parts.push(p);
            }
        }
    }
    pub fn get(&self, i: usize) -> Option<&T> {
        self.parts.get(i >> BITS)?.get(i & (MANY - 1))
    }
    pub fn get_mut(&mut self, i: usize) -> Option<&mut T> {
        self.parts.get_mut(i >> BITS)?.get_mut(i & (MANY - 1))
    }
    pub fn each(&mut self, mut f: impl FnMut(&mut T)) {
        self.parts.iter_mut().flatten().for_each(&mut f);
    }
}
impl<T> Index<usize> for Store<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        &self.parts[i >> BITS][i & (MANY - 1)]
    }
}
impl<T> IndexMut<usize> for Store<T> {
    fn index_mut(&mut self, i: usize) -> &mut T {
        &mut self.parts[i >> BITS][i & (MANY - 1)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_put_in_is_found_at_its_number() {
        let mut s = Store::default();
        for i in 0..2000 {
            assert_eq!(s.len(), i);
            s.push(i);
        }
        s.each(|x| *x += 1);
        s[700] = 5;
        assert_eq!((s[0], s[511], s[512], s[700]), (1, 512, 513, 5));
        assert_eq!((s.get(1999), s.get(2000)), (Some(&2000), None));
    }
}

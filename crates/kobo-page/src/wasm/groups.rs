//! Which parts of the store belong together, and which of them no script can
//! come to any more.
//!
//! The interpreter does not say what holds what in there. So all that has ever
//! been handed to each other is taken to hold each other: an instance with its
//! memory, its table and all that it was given, and a function with whoever got
//! it. A group lives as long as a script has one thing of it, or the buffer of
//! its memory. That may keep a little too much, and never too little.

use std::cell::RefCell;

/// The number that something in the store has got when it was made.
pub type Group = u32;

#[derive(Default)]
pub struct Groups {
    /// For each number another one of the same group, or itself.
    next: Vec<u32>,
    /// How many are at work in the store. What they have in their hands is not
    /// known here, so all of it lives until then.
    pub busy: u32,
    round: RefCell<Round>,
}
/// What one collection has found out.
#[derive(Default)]
struct Round {
    live: Vec<bool>,
    has_more: bool,
}

impl Groups {
    pub fn another(&mut self) -> Group {
        let n = self.next.len() as u32;
        self.next.push(n);
        n
    }
    fn first(&self, mut group: Group) -> usize {
        while self.next[group as usize] != group {
            group = self.next[group as usize];
        }
        group as usize
    }
    pub fn join(&mut self, a: Group, b: Group) {
        let (a, b) = (self.first(a), self.first(b));
        // The older one is what many are given one after the other, such as a
        // table, so the way to it stays short.
        let (old, new) = (a.min(b), a.max(b));
        self.next[new] = old as u32;
    }

    pub fn is_busy(&self) -> bool {
        self.busy > 0
    }
    /// Begins a collection.
    pub fn begin(&self) {
        let mut round = self.round.borrow_mut();
        round.live.clear();
        round.live.resize(self.next.len(), self.is_busy());
        round.has_more = self.is_busy();
    }
    /// Something of it was met.
    pub fn lives(&self, group: Group) {
        let first = self.first(group);
        let mut round = self.round.borrow_mut();
        round.has_more |= !std::mem::replace(&mut round.live[first], true);
    }
    /// Whether some of them have turned out to live since this was asked last.
    pub fn has_more(&self) -> bool {
        std::mem::take(&mut self.round.borrow_mut().has_more)
    }
    pub fn is_live(&self, group: Group) -> bool {
        self.round.borrow().live[self.first(group)]
    }
}

#[cfg(test)]
mod tests {
    use super::Groups;

    #[test]
    fn what_was_joined_lives_as_long_as_any_of_it() {
        let mut g = Groups::default();
        let [a, b, c, d] = std::array::from_fn(|_| g.another());
        g.join(c, b);
        g.join(d, c);
        g.begin();
        assert!(!g.has_more());
        g.lives(d);
        assert!(g.has_more() && !g.has_more());
        assert!(!g.is_live(a) && g.is_live(b) && g.is_live(c) && g.is_live(d));
        g.lives(b);
        assert!(!g.has_more());
        g.busy = 1;
        g.begin();
        assert!(g.is_live(a) && g.has_more());
    }
}

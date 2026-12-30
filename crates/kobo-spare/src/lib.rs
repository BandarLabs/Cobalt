//! Memory held back for the moment when there is none left.
//!
//! A program that asks for memory and gets none is ended where it stands, and
//! its owner is back at the launcher. Nearly all code asks without a way to
//! hear no. So a part of what the program may have is set aside at its start.
//! When nothing else is left that part is let go of, the code that asked gets
//! what it wanted and goes on, and the program sees at its next occasion that
//! it has to make do with less.
//!
//! What is held back takes up addresses, which is what an application's limit
//! counts, and no memory.

use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::{AtomicUsize, Ordering};

/// An allocator with something held back behind it.
pub struct Spare<A> {
    from: A,
    bytes: usize,
    /// Where it is, or 0 when it is not held.
    at: AtomicUsize,
}

impl<A> Spare<A> {
    pub const fn new(from: A, bytes: usize) -> Self {
        Self {
            from,
            bytes,
            at: AtomicUsize::new(0),
        }
    }

    /// Sets it aside, unless it is already. False when there is no room for it.
    pub fn hold(&self) -> bool {
        if self.is_held() {
            return true;
        }
        let Some(at) = system::reserve(self.bytes) else {
            return false;
        };
        let first = self
            .at
            .compare_exchange(0, at, Ordering::AcqRel, Ordering::Acquire);
        if first.is_err() {
            system::release(at, self.bytes);
        }
        true
    }

    /// Whether it is there. Once it is not, there was a moment without memory.
    pub fn is_held(&self) -> bool {
        self.at.load(Ordering::Acquire) != 0
    }

    /// Lets go of it. False when there was nothing to let go of.
    fn give(&self) -> bool {
        let at = self.at.swap(0, Ordering::AcqRel);
        if at != 0 {
            system::release(at, self.bytes);
        }
        at != 0
    }

    /// Asks, and once more when that failed and something could be let go of.
    fn insist(&self, ask: impl Fn() -> *mut u8) -> *mut u8 {
        let got = ask();
        if got.is_null() {
            return self.ask_again(ask);
        }
        got
    }

    /// Apart, as the rest is part of every place that asks for memory.
    #[cold]
    #[inline(never)]
    fn ask_again(&self, ask: impl Fn() -> *mut u8) -> *mut u8 {
        if self.give() {
            return ask();
        }
        std::ptr::null_mut()
    }
}
impl<A: GlobalAlloc> Spare<A> {
    /// Whether so much could be had in one piece beside what is held back.
    /// Nothing is written to it, so it costs addresses for a moment and no
    /// memory.
    pub fn has(&self, bytes: usize) -> bool {
        let Ok(layout) = Layout::from_size_align(bytes.max(1), 8) else {
            return false;
        };
        // SAFETY: the layout is not empty, and the block goes back as it came.
        unsafe {
            // Otherwise a compiler may see that nobody uses it and leave it out.
            let block = std::hint::black_box(self.from.alloc(layout));
            if !block.is_null() {
                self.from.dealloc(block, layout);
            }
            !block.is_null()
        }
    }
}

// SAFETY: every call goes on to the allocator behind this one as it came, and
// what that one gives is given on. It is asked a second time only when it gave
// nothing, and a `realloc` that gave nothing has left the old block as it was.
unsafe impl<A: GlobalAlloc> GlobalAlloc for Spare<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's promise about `layout`.
        self.insist(|| unsafe { self.from.alloc(layout) })
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's promise about `layout`.
        self.insist(|| unsafe { self.from.alloc_zeroed(layout) })
    }
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller's promise about all three, see above.
        self.insist(|| unsafe { self.from.realloc(block, layout, size) })
    }
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller's promise about both.
        unsafe { self.from.dealloc(block, layout) }
    }
}

#[cfg(unix)]
mod system {
    /// Takes so many addresses that nothing can be read from or written to.
    pub fn reserve(bytes: usize) -> Option<usize> {
        // SAFETY: a mapping of its own, wherever the system wants it.
        let at = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                bytes,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        (at != libc::MAP_FAILED).then_some(at as usize)
    }
    pub fn release(at: usize, bytes: usize) {
        // SAFETY: only ever called with what `reserve` gave, once.
        unsafe { libc::munmap(at as *mut libc::c_void, bytes) };
    }
}
#[cfg(not(unix))]
mod system {
    pub fn reserve(_: usize) -> Option<usize> {
        None
    }
    pub fn release(_: usize, _: usize) {}
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::alloc::System;
    use std::cell::Cell;

    /// Gives nothing the first time. Counts how often it was asked.
    struct Full<'a>(&'a Cell<u32>);
    // SAFETY: gives what the system gives, or nothing.
    unsafe impl GlobalAlloc for Full<'_> {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            self.0.set(self.0.get() + 1);
            if self.0.get() < 2 {
                return std::ptr::null_mut();
            }
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
            unsafe { System.dealloc(block, layout) }
        }
    }

    #[test]
    fn what_is_held_back_is_let_go_of_when_there_is_nothing_left() {
        let asked = Cell::new(0);
        let spare = Spare::new(Full(&asked), 1 << 20);
        assert!(spare.hold() && spare.hold() && spare.is_held());
        let layout = Layout::new::<u64>();
        let block = unsafe { spare.alloc(layout) };
        assert!(!block.is_null());
        assert_eq!(asked.get(), 2);
        assert!(!spare.is_held());
        unsafe { spare.dealloc(block, layout) };
        // It can be set aside again when there is room once more.
        assert!(spare.hold() && spare.is_held());
    }

    #[test]
    fn to_ask_what_is_left_does_not_use_up_what_is_held_back() {
        let asked = Cell::new(0);
        let spare = Spare::new(Full(&asked), 1 << 20);
        assert!(spare.hold());
        assert!(!spare.has(64) && spare.is_held());
        assert!(spare.has(64) && spare.is_held());
    }

    #[test]
    fn with_nothing_held_back_nobody_is_asked_twice() {
        let asked = Cell::new(0);
        let spare = Spare::new(Full(&asked), 1 << 20);
        let layout = Layout::new::<u64>();
        assert!(unsafe { spare.alloc(layout) }.is_null());
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn more_than_there_can_be_is_not_held() {
        assert!(!Spare::new(System, usize::MAX / 2).hold());
    }
}

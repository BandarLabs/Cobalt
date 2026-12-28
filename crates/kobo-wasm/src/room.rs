//! The memory of a module, which stays where it is as long as it is there.

use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;
use wasmi::{Memory, MemoryType, Store};

const PAGE: usize = 1 << 16;
/// With more than this the bytes would be written over with zeros one by one,
/// and all of them would be real at once.
const ALIGN: usize = 16;

/// Memory for one module, as large as it may ever get. The system gives real
/// memory only for what is used of it.
///
/// Both the interpreter and a buffer of a script point here. That is sound
/// because they take turns: the store runs only through somebody who holds the
/// whole script engine, and no slice of a buffer outlives a call into that.
pub struct Room {
    at: NonNull<u8>,
    layout: Layout,
    /// How much of it there is by now.
    len: Cell<usize>,
}
impl Room {
    /// Makes the memory in a store, which keeps the room for as long as it is
    /// there itself. `None` if there is not enough for the least it asks for.
    pub fn memory<T: AsMut<Vec<Rc<Room>>>>(
        store: &mut Store<T>,
        ty: MemoryType,
        limit: usize,
    ) -> Option<(Memory, Rc<Room>)> {
        let bytes = |pages: u64| usize::try_from(pages).ok()?.checked_mul(PAGE);
        let least = bytes(ty.minimum()).filter(|n| *n <= limit)?;
        let most = ty.maximum().map_or(limit, |m| bytes(m).unwrap_or(limit));
        let all = most.min(limit).max(least).max(PAGE);
        let layout = Layout::from_size_align(all, ALIGN).ok()?;
        // SAFETY: the size is not zero.
        let at = NonNull::new(unsafe { alloc_zeroed(layout) })?;
        let room = Rc::new(Room {
            at,
            layout,
            len: Cell::new(least),
        });
        // SAFETY: these are `all` bytes that were just made and are zero. They
        // stay until the last owner of the room is gone, and the store is one,
        // which is the only place where the slice goes.
        let slice: &'static mut [u8] =
            unsafe { std::slice::from_raw_parts_mut(room.at.as_ptr(), all) };
        store.data_mut().as_mut().push(room.clone());
        let memory = Memory::new_static(&mut *store, ty, slice).ok()?;
        Some((memory, room))
    }
    pub fn len(&self) -> usize {
        self.len.get()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Says how large the memory is now. True if it was not that before.
    pub fn is_now(&self, len: usize) -> bool {
        let len = len.min(self.layout.size());
        self.len.replace(len) != len
    }
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: `len` is never more than there is.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len()) }
    }
    /// To be asked only by the one buffer that scripts have of it at a time.
    #[allow(clippy::mut_from_ref)]
    pub fn bytes_mut(&self) -> &mut [u8] {
        // SAFETY: as above. The buffer hands it out only against itself being
        // borrowed as mutable, and there is one buffer at a time.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.len()) }
    }
}
impl Drop for Room {
    fn drop(&mut self) {
        // SAFETY: made with this layout, and nobody points here any more.
        unsafe { dealloc(self.at.as_ptr(), self.layout) }
    }
}

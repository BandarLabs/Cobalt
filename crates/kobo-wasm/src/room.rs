//! The memory of a module, which stays where it is as long as it is there.

use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::cell::Cell;
use std::ptr::NonNull;
use std::rc::Rc;
use wasmi::core::{LimiterError, ResourceLimiter};
use wasmi::{Memory, MemoryType, Store};

const PAGE: usize = 1 << 16;
/// With more than this the bytes would be written over with zeros one by one,
/// and all of them would be real at once.
const ALIGN: usize = 16;

/// Refuses a memory that would become larger than a room was made. A module is
/// told of that like of a system that has no memory left. The interpreter by
/// itself takes it for a mistake of ours and panics.
///
/// The number has to be the limit that all rooms of the store are made with.
#[derive(Debug, Clone, Copy)]
pub struct Limit(pub usize);
impl ResourceLimiter for Limit {
    fn memory_growing(
        &mut self,
        _: usize,
        desired: usize,
        _: Option<usize>,
    ) -> Result<bool, LimiterError> {
        Ok(desired <= self.0)
    }
    fn table_growing(
        &mut self,
        _: usize,
        _: usize,
        _: Option<usize>,
    ) -> Result<bool, LimiterError> {
        Ok(true)
    }
    fn instances(&self) -> usize {
        usize::MAX
    }
    fn tables(&self) -> usize {
        usize::MAX
    }
    fn memories(&self) -> usize {
        usize::MAX
    }
}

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
    /// there itself. `None` if there is not enough for the least it asks for. The
    /// store needs a [`Limit`] of the same number.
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
    /// Gives back what the system has given for it, once nobody wants to know
    /// what is in it. The room itself stays, as the store keeps it and cannot
    /// be told that this memory is gone. So somebody who did look here all the
    /// same would find numbers that make no sense, and nothing of anybody else.
    pub fn release(&self) {
        self.len.set(0);
        #[cfg(unix)]
        {
            // Only whole pages that nothing else has a part of.
            let page = PAGE;
            let begin = self.at.as_ptr() as usize;
            let from = begin.next_multiple_of(page);
            let to = (begin + self.layout.size()) / page * page;
            if from >= to {
                return;
            }
            #[cfg(target_os = "macos")]
            let how = libc::MADV_FREE_REUSABLE;
            #[cfg(not(target_os = "macos"))]
            let how = libc::MADV_DONTNEED;
            // SAFETY: these pages are all within the room, which stays there. What
            // was in them is lost, and no slice of it is held now: see above.
            unsafe {
                let at = self.at.as_ptr().add(from - begin);
                libc::madvise(at.cast(), to - from, how);
            }
        }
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use wasmi::Engine;

    #[derive(Default)]
    struct Kept(Vec<Rc<Room>>);
    impl AsMut<Vec<Rc<Room>>> for Kept {
        fn as_mut(&mut self) -> &mut Vec<Rc<Room>> {
            &mut self.0
        }
    }
    /// The memory that this process has, in megabytes. Here `ps` would still
    /// say what was given back, until another program needs it.
    #[cfg(target_os = "macos")]
    fn real() -> usize {
        // SAFETY: a list of numbers, which the system fills in.
        let taken = unsafe {
            let mut all: libc::rusage_info_v2 = std::mem::zeroed();
            let to = std::ptr::from_mut(&mut all).cast();
            let id = std::process::id() as i32;
            assert_eq!(libc::proc_pid_rusage(id, libc::RUSAGE_INFO_V2, to), 0);
            all.ri_phys_footprint
        };
        taken as usize >> 20
    }
    #[cfg(not(target_os = "macos"))]
    fn real() -> usize {
        let id = std::process::id().to_string();
        let ps = std::process::Command::new("ps");
        let out = { ps }.args(["-o", "rss=", "-p", &id]).output();
        let text = String::from_utf8(out.expect("ps runs").stdout).expect("a number");
        text.trim().parse::<usize>().expect("a number") >> 10
    }

    #[test]
    fn a_room_that_is_released_gives_its_memory_back_and_can_still_be_read() {
        let mut store = Store::new(&Engine::default(), Kept::default());
        let before = real();
        let ty = MemoryType::new(3200, None);
        let (memory, room) = Room::memory(&mut store, ty, 1 << 30).expect("there is room");
        room.bytes_mut().fill(7);
        assert!(real() > before + 180, "{before} {}", real());
        room.release();
        assert!(real() < before + 50, "{before} {}", real());
        assert!(room.is_empty());
        // The store does not know of it.
        let bytes = memory.data(&store);
        assert_eq!(bytes.len(), 3200 * PAGE);
        assert!(bytes.iter().step_by(4096).all(|b| [0, 7].contains(b)));
    }
}

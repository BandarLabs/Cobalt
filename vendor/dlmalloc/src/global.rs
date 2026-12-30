use crate::Dlmalloc;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use std::alloc::System;

extern crate std;

pub use crate::sys::enable_alloc_after_fork;

/// An instance of a "global allocator" backed by `Dlmalloc`
///
/// This API requires the `global` feature is activated, and this type
/// implements the `GlobalAlloc` trait in the standard library.
pub struct GlobalDlmalloc;

/// Pieces from this size on come from the system one by one and go back to it
/// when they are freed. Kept here, they would leave holes that nothing fits.
pub const LARGE: usize = 128 * 1024;

static mut DLMALLOC: Dlmalloc = Dlmalloc::new();

unsafe impl GlobalAlloc for GlobalDlmalloc {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() >= LARGE {
            return System.alloc(layout);
        }
        let _guard = lock();
        let dlmalloc = ptr::addr_of_mut!(DLMALLOC);
        (*dlmalloc).malloc(layout.size(), layout.align())
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if layout.size() >= LARGE {
            return System.dealloc(ptr, layout);
        }
        let _guard = lock();
        let dlmalloc = ptr::addr_of_mut!(DLMALLOC);
        (*dlmalloc).free(ptr, layout.size(), layout.align())
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if layout.size() >= LARGE {
            return System.alloc_zeroed(layout);
        }
        let _guard = lock();
        let dlmalloc = ptr::addr_of_mut!(DLMALLOC);
        (*dlmalloc).calloc(layout.size(), layout.align())
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        match (layout.size() >= LARGE, new_size >= LARGE) {
            (true, true) => return System.realloc(ptr, layout, new_size),
            (false, false) => {}
            _ => {
                // It moves from one side to the other.
                let to = self.alloc(Layout::from_size_align_unchecked(new_size, layout.align()));
                if !to.is_null() {
                    ptr::copy_nonoverlapping(ptr, to, layout.size().min(new_size));
                    self.dealloc(ptr, layout);
                }
                return to;
            }
        }
        let _guard = lock();
        let dlmalloc = ptr::addr_of_mut!(DLMALLOC);
        (*dlmalloc).realloc(ptr, layout.size(), layout.align(), new_size)
    }
}

unsafe fn lock() -> impl Drop {
    crate::sys::acquire_global_lock();

    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            crate::sys::release_global_lock()
        }
    }

    Guard
}

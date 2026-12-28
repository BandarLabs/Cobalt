//! Which cores of the Mac a page runs on.
//!
//! A process that a window has started counts as work that nobody waits for
//! until it says otherwise, and as soon as the Mac is busy with something else
//! it is moved to the cores that save power. Pages take twice as long there.

use std::sync::atomic::{AtomicBool, Ordering};

/// Someone waits for each step of what this thread does.
const AWAITED: u32 = 0x21;
/// It matters, but nobody looks at it now.
const USUAL: u32 = 0x15;

#[allow(unsafe_code)]
extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, less: i32) -> i32;
}

/// Whether someone looks at the page of this process.
static LOOKED_AT: AtomicBool = AtomicBool::new(true);

/// Has a thread that helps the page go on as fast as the page itself.
pub fn is_as_the_page() {
    set(LOOKED_AT.load(Ordering::Relaxed));
}
/// Tells the system whether someone looks at what the calling thread makes.
pub fn is_looked_at(yes: bool) {
    LOOKED_AT.store(yes, Ordering::Relaxed);
    set(yes);
}
#[allow(unsafe_code)]
fn set(yes: bool) {
    let class = if yes { AWAITED } else { USUAL };
    // SAFETY: It takes two numbers and only changes the calling thread. A
    // number that it does not know is refused with an error, and the thread
    // goes on as before.
    unsafe {
        pthread_set_qos_class_self_np(class, 0);
    }
}

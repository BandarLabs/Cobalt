//! Which cores of the Mac a page runs on.
//!
//! A process that a window has started counts as work that nobody waits for
//! until it says otherwise, and as soon as the Mac is busy with something else
//! it is moved to the cores that save power. Pages take twice as long there.

/// Someone waits for each step of what this thread does.
const AWAITED: u32 = 0x21;
/// It matters, but nobody looks at it now.
const USUAL: u32 = 0x15;

#[allow(unsafe_code)]
extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, less: i32) -> i32;
}

/// Tells the system whether someone looks at what the calling thread makes.
#[allow(unsafe_code)]
pub fn is_looked_at(yes: bool) {
    let class = if yes { AWAITED } else { USUAL };
    // SAFETY: It takes two numbers and only changes the calling thread. A
    // number that it does not know is refused with an error, and the thread
    // goes on as before.
    unsafe {
        pthread_set_qos_class_self_np(class, 0);
    }
}

//! Any text as a script of a page: it may throw, or be stopped for its time or
//! its memory. It may not take the engine down, nor go on after its time.
#![no_main]

use kobo_js::{Limits, Vm};
use libfuzzer_sys::fuzz_target;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_millis(500);
/// A build that checks every access is slow to notice that time is up.
const LATE: Duration = Duration::from_secs(5);

fuzz_target!(|text: &str| {
    let start = Instant::now();
    let mut vm = Vm::new(Limits {
        heap: 16 << 20,
        deadline: Some(start + PATIENCE),
    });
    vm.beside_limit = 16 << 20;
    // The first byte tells whether garbage goes at moments nobody expects.
    if text.as_bytes().first().is_some_and(|b| b % 4 == 0) {
        vm.collect_at_random = Some((text.len() as u64, 300));
    }
    if let Err(thrown) = vm.eval_script(text, "fuzz") {
        if !thrown.is_stopped() {
            // Showing an error runs code of its own.
            let _ = vm.describe(thrown.value());
        }
    }
    let _ = vm.run_jobs();
    vm.collect_garbage();
    let took = start.elapsed();
    assert!(took < PATIENCE + LATE, "it ran for {took:?}");
});

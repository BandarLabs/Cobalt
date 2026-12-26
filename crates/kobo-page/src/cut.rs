//! A script that is ended in the middle of a turn.
//!
//! One that runs for too long is cut off where it is. The error of that passes
//! through the engine and the native functions it has called, and no script
//! runs until the turn is over. The page's own work goes on meanwhile: what
//! follows from changes of the tree is followed to its end, and whatever would
//! have run another script gets a turn of its own.

use crate::task::{queue, Run};
use kobo_js::{Res, Value, Vm};

/// Goes on with the next step, or leaves it for a turn of its own when a script
/// was ended before it.
pub fn then(vm: &mut Vm, done: Res<()>, next: Run, v: Value) -> Res<()> {
    if done.is_err() {
        queue(vm, next, v);
        return done;
    }
    next(vm, v)
}

/// Leaves the page as if the script that was ended had been done. To be called
/// before another one may run.
pub fn tidy(vm: &mut Vm) {
    vm.drop_script_jobs();
    // All it could say is that scripts are ended, which is why this runs.
    let _ = crate::changes::settle(vm);
    if vm.has_jobs() {
        // Those of the page run at the end of a turn, and one has to come.
        queue(vm, |_, _| Ok(()), Value::UNDEFINED);
    }
}

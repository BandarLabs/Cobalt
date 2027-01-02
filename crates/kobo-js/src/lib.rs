//! The JavaScript engine behind Browse.
//!
//! Source text is read once by [`parser`], which checks all of it but keeps a
//! tree only for the code that runs at once; [`compiler`] turns a function's
//! tree into register code the first time it is called; [`interp`] runs it.
//! Objects live in [`heap`], laid out by [`shape`].
//!
//! ```
//! use kobo_js::{Limits, Vm};
//! let mut vm = Vm::new(Limits::default());
//! let answer = vm.eval_script("[1, 2, 3].map(x => x * 2).join()", "demo.js").unwrap();
//! assert_eq!(vm.describe(answer), "2,4,6");
//! ```

pub mod agents;
pub mod ast;
pub mod atom;
pub mod bigint;
mod blocks;
pub mod builtins;
pub mod clock;
pub mod code;
pub mod compiler;
pub mod data;
pub mod date;
mod decorators;
mod fast;
pub mod heap;
pub mod interp;
pub mod lexer;
#[cfg(test)]
mod limit_tests;
pub mod module;
pub mod number;
pub mod object;
mod ops;
pub mod park;
pub mod parser;
mod program;
pub mod proxy;
pub mod realm;
pub mod regexp;
pub mod room;
pub mod shape;
mod text;
pub mod value;
pub mod vm;
pub mod watch;

pub use heap::Marker;
pub use module::{ModuleId, ModuleRun};
pub use park::Parked;
pub use program::Making;
pub use realm::RealmId;
pub use value::{Obj, Res, Throw, Value};
pub use vm::{
    Call, Desc, Host, HostClass, Import, Limits, Loaded, ModuleKind, Phase, Places, PromiseState,
    Prop, Script, Vm,
};
pub use watch::Ended;

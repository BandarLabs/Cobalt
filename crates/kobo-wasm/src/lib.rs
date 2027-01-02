//! What a page needs to run WebAssembly beside an interpreter for it: memory
//! that its scripts see too, without a copy at each call.
//!
//! The interpreter makes the memory of a module itself, where nobody else can
//! reach it for longer than a moment. So a module is changed a little before it
//! is compiled ([`Module::read`]): the memory that it would make becomes one
//! that it asks for, and is given a [`Room`]. In the same way the function that
//! runs at its start becomes one that is called like any other, which can wait
//! for a script.
//!
//! References that the interpreter does not know go by the name of one that it
//! does ([`carried`]).

mod refs;
mod room;
mod sections;

pub use refs::{carried, Carried, Ref, Sign};
pub use room::{Limit, Room};
pub use sections::{Module, OWN, START};
pub use wasmi;

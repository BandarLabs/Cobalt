//! The standard library.

pub mod array;
pub mod bigint;
pub mod boolean;
pub mod collections;
pub mod date;
pub mod dispose;
pub mod error;
pub mod function;
pub mod generator;
pub mod global;
pub mod intl;
pub mod iterator;
pub mod json;
pub mod math;
pub mod number;
pub mod object;
pub mod promise;
pub mod reflect;
pub mod regexp;
pub(crate) mod round;
pub mod shadow;
pub mod string;
pub mod symbol;
pub(crate) mod temporal;
pub mod test_host;
pub mod typed;
pub mod weak;

use crate::vm::Vm;

/// Builds the global object. Prototypes that others point at come first.
pub(crate) fn init(vm: &mut Vm) {
    function::init_proto(vm);
    vm.global = vm.new_object();
    vm.global_this = vm.global.into();
    object::init(vm);
    function::init(vm);
    error::init(vm);
    symbol::init(vm);
    boolean::init(vm);
    iterator::init(vm);
    generator::init(vm);
    array::init(vm);
    string::init(vm);
    number::init(vm);
    bigint::init(vm);
    math::init(vm);
    regexp::init(vm);
    date::init(vm);
    collections::init(vm);
    weak::init(vm);
    promise::init(vm);
    typed::init(vm);
    json::init(vm);
    reflect::init(vm);
    dispose::init(vm);
    intl::init(vm);
    global::init(vm);
}

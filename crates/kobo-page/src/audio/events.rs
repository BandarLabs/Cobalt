//! What a page is told of its sound.

use crate::conv;
use crate::event::{self, EVENT};
use crate::idl::{Interface, INTERFACE};
use crate::kinds::{add_fields, Ty};

/// Everything of an offline context has been made.
pub(crate) static COMPLETION: Interface = Interface {
    name: "OfflineAudioCompletionEvent",
    parent: Some(&EVENT),
    make: Some((2, event::make_event)),
    later: Some(add_fields),
    ..INTERFACE
};
/// A script is to fill a piece of sound.
pub(crate) static PROCESSING: Interface = Interface {
    name: "AudioProcessingEvent",
    parent: Some(&EVENT),
    make: Some((2, |vm, c| {
        let init = c.arg(vm, 1);
        if conv::member(vm, init, "playbackTime")?.is_none() {
            return Err(vm.type_error("The event needs a 'playbackTime'."));
        }
        event::make_event(vm, c)
    })),
    later: Some(add_fields),
    ..INTERFACE
};
pub(super) static ALL: &[&Interface] = &[&COMPLETION, &PROCESSING];
/// What these add to their parents; see [`crate::kinds::KINDS`].
pub(crate) static FIELDS: &[(&Interface, &[(&str, Ty)])] = &[
    (&COMPLETION, &[("renderedBuffer", Ty::Must("AudioBuffer"))]),
    (
        &PROCESSING,
        &[
            ("playbackTime", Ty::Double),
            ("inputBuffer", Ty::Must("AudioBuffer")),
            ("outputBuffer", Ty::Must("AudioBuffer")),
        ],
    ),
];

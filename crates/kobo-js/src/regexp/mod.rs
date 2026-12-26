//! Regular expressions: everything ECMA-262 (2025) asks of `RegExp` patterns,
//! with the older forms of its Annex B.
//!
//! [`check`] is for the parser, which must refuse a bad literal before the
//! script runs. [`compile`] and [`exec`] are for everything else. All
//! positions count UTF-16 units, whatever the width of the text.

mod compile;
mod exec;
mod parse;
mod tables;
#[cfg(test)]
mod tests;
pub mod unicode;

use crate::atom::View;
pub use compile::Program;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Flags {
    pub has_indices: bool,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub unicode_sets: bool,
    pub sticky: bool,
}

impl Flags {
    /// `None` when a flag is unknown or repeated, or when both Unicode flags
    /// are there.
    pub fn parse(flags: View<'_>) -> Option<Flags> {
        let mut f = Flags::default();
        for c in flags.units() {
            let flag = match u8::try_from(c).ok()? {
                b'd' => &mut f.has_indices,
                b'g' => &mut f.global,
                b'i' => &mut f.ignore_case,
                b'm' => &mut f.multiline,
                b's' => &mut f.dot_all,
                b'u' => &mut f.unicode,
                b'v' => &mut f.unicode_sets,
                b'y' => &mut f.sticky,
                _ => return None,
            };
            if std::mem::replace(flag, true) {
                return None;
            }
        }
        (!(f.unicode && f.unicode_sets)).then_some(f)
    }
}

/// The whole message for a `SyntaxError`, in the wording pages see elsewhere.
fn complain(pattern: View<'_>, reason: &str) -> String {
    format!(
        "Invalid regular expression: /{}/: {reason}",
        pattern.to_string_lossy()
    )
}

/// Finds the early errors of a literal without compiling it. The error is the
/// complete message.
pub fn check(pattern: View<'_>, flags: View<'_>) -> Result<(), String> {
    let Some(flags) = Flags::parse(flags) else {
        return Err(format!(
            "Invalid regular expression flags '{}'",
            flags.to_string_lossy()
        ));
    };
    parse::parse(pattern, flags)
        .map(|_| ())
        .map_err(|reason| complain(pattern, reason))
}

/// Compiles a pattern. The error is the complete message.
pub fn compile(pattern: View<'_>, flags: Flags) -> Result<Program, String> {
    let tree = parse::parse(pattern, flags).map_err(|reason| complain(pattern, reason))?;
    Ok(compile::compile(tree, flags))
}

/// Memory a search needs, kept from one to the next.
#[derive(Default)]
pub struct Scratch {
    /// Start and end of each group after a match, the whole match first;
    /// `u32::MAX` for a group that took no part. Meaningless after a search
    /// that found nothing.
    pub caps: Vec<u32>,
    stack: Vec<exec::Entry>,
}

/// Why a search ended without an answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop {
    /// The caller's `tick` asked for it.
    Interrupted,
    /// The pattern left more ways to come back to than memory allows.
    TooDeep,
}

/// Searches from `start`, or tries only at `start` when `sticky`. On a match
/// the positions are in `scratch.caps`. With the Unicode flags a start inside
/// a surrogate pair means the start of that pair, so a match may begin one
/// unit before `start`. `tick` is called every few thousand steps, and when it
/// returns true the search gives up.
pub fn exec(
    program: &Program,
    input: View<'_>,
    start: usize,
    sticky: bool,
    scratch: &mut Scratch,
    tick: &mut dyn FnMut() -> bool,
) -> Result<bool, Stop> {
    match input {
        View::Latin1(text) => exec::search(program, text, start, sticky, scratch, tick),
        View::Wide(text) => exec::search(program, text, start, sticky, scratch, tick),
    }
}

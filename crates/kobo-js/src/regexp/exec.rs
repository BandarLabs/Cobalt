//! The matcher: a loop over instructions with a stack of its own, so that no
//! pattern and no text can exhaust the native one.
//!
//! The stack holds two sorts of things in one order: ways not tried yet, and
//! old values of registers. Failing means unwinding to the newest way not
//! tried, putting registers back on the way down.

use super::compile::{Class, Filter, First, Op, Program, Run, Single, Spans, Start, NONE};
use super::unicode;
use super::{Scratch, Stop};

/// The stack may grow to about 24 MB. It doubles when it is full, so the limit
/// is a little below a power of two, or twice as much would be taken for the
/// last few.
const MAX_STACK: usize = (1 << 21) - (1 << 18);
/// A stack larger than this is given back after use.
const KEEP_STACK: usize = 1 << 16;
/// Work between two calls of the caller's `tick`.
const STRIDE: i64 = 1 << 13;
/// A register without a value.
const UNSET: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Where to go on, or with [`UNDO`] a register. With [`RESUME`] the
    /// instruction there has more ways to offer.
    at: u32,
    /// The position to go on from, or the register's old value.
    pos: u32,
    /// What a resumed instruction needs to know.
    extra: u32,
}

const UNDO: u32 = 1 << 31;
const RESUME: u32 = 1 << 30;

/// One unit of text: a byte or two.
pub trait Unit: Copy + Eq + 'static {
    /// Whether surrogates can occur.
    const WIDE: bool;
    fn code(self) -> u32;
    /// The unit as this type, if it fits.
    fn from_unit(c: u16) -> Option<Self>;
    /// The first unit at or after `from` that lies in one of the ranges.
    fn find(text: &[Self], from: usize, spans: &Spans) -> usize;
    /// The first place at or after `from` where one of the units `one` stands
    /// and one of `two` stands `gap` later.
    fn find_pair(
        text: &[Self],
        from: usize,
        one: (u16, u16),
        two: (u16, u16),
        gap: usize,
    ) -> Option<usize>;
    fn spans(pair: &(Option<Spans>, Option<Spans>)) -> Option<&Spans>;
}

/// Both widths search in blocks of sixteen units with no early exit inside a
/// block, which is the shape the compiler turns into vector instructions.
macro_rules! unit {
    ($type:ty, $wide:expr, $field:tt) => {
        impl Unit for $type {
            const WIDE: bool = $wide;
            #[inline(always)]
            fn code(self) -> u32 {
                u32::from(self)
            }
            #[inline(always)]
            fn from_unit(c: u16) -> Option<Self> {
                c.try_into().ok()
            }
            #[inline]
            fn find(text: &[Self], from: usize, spans: &Spans) -> usize {
                fn block<const N: usize>(text: &[$type], from: usize, spans: &Spans) -> usize {
                    let mut lo = [0; N];
                    let mut span = [0; N];
                    for i in 0..N {
                        lo[i] = spans.lo[i & 3] as $type;
                        span[i] = spans.span[i & 3] as $type;
                    }
                    let inside = |c: $type| {
                        let mut hit = false;
                        for i in 0..N {
                            hit |= c.wrapping_sub(lo[i]) <= span[i];
                        }
                        hit
                    };
                    let rest = text.get(from..).unwrap_or(&[]);
                    let mut chunks = rest.chunks_exact(16);
                    let mut at = from;
                    for chunk in &mut chunks {
                        if chunk.iter().fold(false, |hit, &c| hit | inside(c)) {
                            break;
                        }
                        at += 16;
                    }
                    let rest = text.get(at..).unwrap_or(&[]);
                    at + rest.iter().position(|&c| inside(c)).unwrap_or(rest.len())
                }
                match spans.count {
                    0 => text.len(),
                    1 => block::<1>(text, from, spans),
                    2 => block::<2>(text, from, spans),
                    3 => block::<3>(text, from, spans),
                    _ => block::<4>(text, from, spans),
                }
            }
            fn find_pair(
                text: &[Self],
                from: usize,
                one: (u16, u16),
                two: (u16, u16),
                gap: usize,
            ) -> Option<usize> {
                // When only one of two units fits the type, it is the only
                // one that can occur.
                let fit = |(a, b): (u16, u16)| {
                    let (a, b) = (<$type>::from_unit(a), <$type>::from_unit(b));
                    Some((a.or(b)?, b.or(a)?))
                };
                let ((a, b), (c, d)) = (fit(one)?, fit(two)?);
                let first = text.get(from..)?;
                let second = text.get(from + gap..)?;
                let first = &first[..second.len()];
                let hit = |x: $type, y: $type| ((x == a) | (x == b)) & ((y == c) | (y == d));
                let mut at = 0;
                for (x, y) in first.chunks_exact(16).zip(second.chunks_exact(16)) {
                    if x.iter().zip(y).fold(false, |any, (&x, &y)| any | hit(x, y)) {
                        break;
                    }
                    at += 16;
                }
                let mut rest = first[at..].iter().zip(&second[at..]);
                rest.position(|(&x, &y)| hit(x, y)).map(|n| from + at + n)
            }
            #[inline]
            fn spans(pair: &(Option<Spans>, Option<Spans>)) -> Option<&Spans> {
                pair.$field.as_ref()
            }
        }
    };
}
unit!(u8, false, 0);
unit!(u16, true, 1);

fn is_high(c: u32) -> bool {
    c & 0xFC00 == 0xD800
}
fn is_low(c: u32) -> bool {
    c & 0xFC00 == 0xDC00
}
fn is_line_end(c: u32) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}

/// The unit at a position, as a number.
#[inline(always)]
fn unit<U: Unit>(text: &[U], at: usize) -> Option<u32> {
    text.get(at).map(|c| c.code())
}

/// Whether the position lies between the two halves of a surrogate pair.
#[inline]
fn inside_pair<U: Unit>(text: &[U], at: usize) -> bool {
    U::WIDE
        && at > 0
        && unit(text, at).is_some_and(is_low)
        && unit(text, at - 1).is_some_and(is_high)
}

/// The code point at a position and where the next one begins.
#[inline(always)]
fn point<U: Unit>(text: &[U], at: usize) -> Option<(u32, usize)> {
    let c = unit(text, at)?;
    if U::WIDE && is_high(c) {
        if let Some(low) = unit(text, at + 1).filter(|&c| is_low(c)) {
            return Some((0x10000 + ((c - 0xD800) << 10) + (low - 0xDC00), at + 2));
        }
    }
    Some((c, at + 1))
}

/// The code point that ends at a position and where it begins.
#[inline(always)]
fn point_before<U: Unit>(text: &[U], at: usize) -> Option<(u32, usize)> {
    let c = unit(text, at.checked_sub(1)?)?;
    if U::WIDE && is_low(c) && at > 1 {
        if let Some(high) = unit(text, at - 2).filter(|&c| is_high(c)) {
            return Some((0x10000 + ((high - 0xD800) << 10) + (c - 0xDC00), at - 2));
        }
    }
    Some((c, at - 1))
}

/// One character of a class at a position: where it ends.
#[inline(always)]
fn step<U: Unit>(text: &[U], at: usize, class: &Class) -> Option<usize> {
    if U::WIDE && class.points {
        point(text, at).filter(|p| class.has(p.0)).map(|p| p.1)
    } else {
        unit(text, at).filter(|&c| class.has(c)).map(|_| at + 1)
    }
}

#[inline(always)]
fn step_back<U: Unit>(text: &[U], at: usize, class: &Class) -> Option<usize> {
    if U::WIDE && class.points {
        point_before(text, at)
            .filter(|p| class.has(p.0))
            .map(|p| p.1)
    } else {
        let before = at.checked_sub(1)?;
        unit(text, before).filter(|&c| class.has(c)).map(|_| before)
    }
}

fn is_word(c: Option<u32>, folded: bool) -> bool {
    match c {
        Some(c @ 0..=127) => {
            const WORDS: u128 = {
                let mut words = 1 << b'_';
                let mut c = 0;
                while c < 26 {
                    words |= (1_u128 << (b'a' + c)) | (1_u128 << (b'A' + c));
                    c += 1;
                }
                c = 0;
                while c < 10 {
                    words |= 1_u128 << (b'0' + c);
                    c += 1;
                }
                words
            };
            (WORDS >> c) & 1 != 0
        }
        Some(0x17F | 0x212A) => folded,
        _ => false,
    }
}

/// How far a run of a single character can go: where it ends, having taken no
/// more than `max`, or `None` when that is fewer than `min`.
#[inline]
fn run_end<U: Unit>(program: &Program, text: &[U], from: usize, run: &Run) -> Option<usize> {
    let limit = from.saturating_add(run.max as usize).min(text.len());
    let end = match run.single {
        Single::Unit(c) => {
            let rest = &text[from..limit];
            match U::from_unit(c) {
                Some(c) => from + rest.iter().position(|&x| x != c).unwrap_or(rest.len()),
                None => from,
            }
        }
        Single::Class(n) => {
            let class = &program.classes[n as usize];
            match U::spans(&class.stops) {
                Some(stops)
                    if limit == text.len() && (!U::WIDE || !class.points || run.min <= 1) =>
                {
                    U::find(text, from, stops).min(limit)
                }
                _ if U::WIDE && class.points => {
                    let (mut at, mut left) = (from, run.max);
                    while left > 0 {
                        let Some(next) = step(text, at, class) else {
                            break;
                        };
                        at = next;
                        left -= 1;
                    }
                    return (run.max - left >= run.min).then_some(at);
                }
                _ => {
                    let rest = &text[from..limit];
                    from + rest
                        .iter()
                        .position(|c| !class.has(c.code()))
                        .unwrap_or(rest.len())
                }
            }
        }
    };
    (end - from >= run.min as usize).then_some(end)
}

/// The position after exactly `run.min` characters.
#[inline]
fn run_least<U: Unit>(program: &Program, text: &[U], from: usize, run: &Run) -> Option<usize> {
    let mut at = from;
    if run.min == 0 {
        return Some(at);
    }
    if run.min as usize > text.len() - from {
        return None;
    }
    for _ in 0..run.min {
        at = run_step(program, text, at, run.single)?;
    }
    Some(at)
}

#[inline(always)]
fn run_step<U: Unit>(program: &Program, text: &[U], at: usize, single: Single) -> Option<usize> {
    match single {
        Single::Unit(c) => (unit(text, at) == Some(u32::from(c))).then_some(at + 1),
        Single::Class(n) => step(text, at, &program.classes[n as usize]),
    }
}

fn run_step_back<U: Unit>(
    program: &Program,
    text: &[U],
    at: usize,
    single: Single,
) -> Option<usize> {
    match single {
        Single::Unit(c) => {
            let before = at.checked_sub(1)?;
            (unit(text, before) == Some(u32::from(c))).then_some(before)
        }
        Single::Class(n) => step_back(text, at, &program.classes[n as usize]),
    }
}

/// Whether what must follow a run can start at `at`.
#[inline(always)]
fn fits<U: Unit>(text: &[U], at: usize, first: &First) -> bool {
    match unit(text, at) {
        Some(c) => first.has(c),
        None => first.end,
    }
}

/// The last place from `from` down to `least` where a run could stop and what
/// follows could start.
#[inline]
fn last_fit<U: Unit>(
    text: &[U],
    least: usize,
    from: usize,
    run: &Run,
    points: bool,
) -> Option<usize> {
    if let Some(c) = run.next_unit {
        let c = U::from_unit(c)?;
        let to = (from + 1).min(text.len());
        let part = text.get(least..to)?;
        // The unit searched for never is the second half of a pair here: it
        // begins a character, and the run ends where characters end.
        return part.iter().rposition(|&x| x == c).map(|n| least + n);
    }
    let mut at = from;
    loop {
        if fits(text, at, &run.next) && !(points && inside_pair(text, at)) {
            return Some(at);
        }
        if at <= least {
            return None;
        }
        at -= 1;
    }
}

/// Whether a literal stands at a position, each unit in either form.
#[inline]
fn literal_at<U: Unit>(program: &Program, text: &[U], pos: usize, at: u32, len: u32) -> bool {
    let range = at as usize..(at + len) as usize;
    let (units, others) = (&program.literals[range.clone()], &program.others[range]);
    let Some(there) = text.get(pos..pos + units.len()) else {
        return false;
    };
    let mut all = there.iter().zip(units).zip(others);
    all.all(|((c, &a), &b)| c.code() == u32::from(a) || c.code() == u32::from(b))
}

/// Whether the units around a position pass the filter.
#[inline]
fn passes<U: Unit>(filter: &Filter, text: &[U], at: usize) -> bool {
    if filter.lead == 1 && at > 0 && filter.places(text[at - 1].code()) & 1 == 0 {
        return false;
    }
    (0..filter.depth).all(|i| {
        let places = unit(text, at + i).map_or(filter.end, |c| filter.places(c));
        (places >> (filter.lead + i)) & 1 != 0
    })
}

/// The first position from `at` on that passes the filter.
fn filtered<U: Unit>(filter: &Filter, text: &[U], at: usize) -> Option<usize> {
    if passes(filter, text, at) {
        return Some(at);
    }
    let mut at = at + 1;
    if let Some((place, bytes, units)) = &filter.rare {
        if let Some(spans) = if U::WIDE { units } else { bytes } {
            loop {
                let found = U::find(text, at + place, spans);
                if found >= text.len() {
                    return None;
                }
                at = found - place;
                if passes(filter, text, at) {
                    return Some(at);
                }
                at += 1;
            }
        }
    }
    if at > text.len() {
        return None;
    }
    // One bit for each place still in the running; each unit moves them all
    // one place on and drops those it does not fit.
    let last = 1_u8 << (filter.lead + filter.depth - 1);
    let mut running = 0_u8;
    for (i, c) in text.iter().enumerate().skip(at - filter.lead) {
        running = ((running << 1) | 1) & filter.places(c.code());
        if running & last != 0 {
            return Some(i + 1 - filter.depth);
        }
    }
    // Places whose units run past the end of the text.
    (at.max((text.len() + 1).saturating_sub(filter.depth))..=text.len())
        .find(|&at| passes(filter, text, at))
}

struct Machine<'a> {
    registers: &'a mut Vec<u32>,
    stack: &'a mut Vec<Entry>,
    /// A register was changed without a note of its old value, which is fine
    /// while there is nothing to come back to.
    dirty: bool,
    /// The text was searched for the unit every match needs.
    checked: bool,
    /// It is not there.
    hopeless: bool,
}

impl Machine<'_> {
    #[inline(always)]
    fn set(&mut self, register: u32, value: u32) {
        let Some(slot) = self.registers.get_mut(register as usize) else {
            return;
        };
        if *slot == value {
            return;
        }
        if self.stack.is_empty() {
            self.dirty = true;
        } else {
            self.stack.push(Entry {
                at: UNDO | register,
                pos: *slot,
                extra: 0,
            });
        }
        *slot = value;
    }
    /// Puts the height of the stack in a register, counting the note of the
    /// register's own old value.
    fn mark(&mut self, register: u32) {
        let slot = &mut self.registers[register as usize];
        if self.stack.is_empty() {
            self.dirty = true;
        } else {
            self.stack.push(Entry {
                at: UNDO | register,
                pos: *slot,
                extra: 0,
            });
        }
        *slot = self.stack.len() as u32;
    }
    #[inline(always)]
    fn get(&self, register: u32) -> u32 {
        self.registers
            .get(register as usize)
            .copied()
            .unwrap_or(UNSET)
    }
    #[inline(always)]
    fn keep(&mut self, at: u32, pos: usize, extra: u32) {
        self.stack.push(Entry {
            at,
            pos: pos as u32,
            extra,
        });
    }
}

/// Finds the first match at or after `from`, or only at `from`.
pub fn search<U: Unit>(
    program: &Program,
    text: &[U],
    from: usize,
    sticky: bool,
    scratch: &mut Scratch,
    tick: &mut dyn FnMut() -> bool,
) -> Result<bool, Stop> {
    if from > text.len() {
        return Ok(false);
    }
    let mut from = from;
    // Text is a list of code points under the Unicode flags, and an index
    // into the middle of one means that one.
    if program.unicode && inside_pair(text, from) {
        from -= 1;
    }
    // The first two are only written at the end.
    scratch.caps.resize(program.registers, UNSET);
    if program.registers > 2 {
        scratch.caps[2..].fill(UNSET);
    }
    scratch.stack.clear();
    let mut machine = Machine {
        registers: &mut scratch.caps,
        stack: &mut scratch.stack,
        dirty: false,
        checked: false,
        hopeless: false,
    };
    let mut fuel = STRIDE;
    let mut at = from;
    let found = loop {
        if !sticky {
            match next_start(program, text, at) {
                Some(place) => {
                    fuel -= (place - at) as i64 >> 5;
                    at = place;
                }
                None => break Ok(false),
            }
        }
        if text.len() - at < program.shortest {
            break Ok(false);
        }
        match attempt(program, text, at, &mut machine, &mut fuel, tick) {
            Ok(Some(end)) => {
                machine.registers.truncate(program.captures * 2);
                machine.registers[0] = at as u32;
                machine.registers[1] = end as u32;
                break Ok(true);
            }
            Ok(None) => {}
            Err(stop) => break Err(stop),
        }
        if sticky || machine.hopeless || at >= text.len() {
            break Ok(false);
        }
        if machine.dirty {
            machine.registers.fill(UNSET);
            machine.dirty = false;
        }
        at = match program.start {
            Start::AfterLine { everything: true } => break Ok(false),
            Start::AfterLine { .. } => {
                match text[at..].iter().position(|c| is_line_end(c.code())) {
                    Some(n) => at + n + 1,
                    None => break Ok(false),
                }
            }
            _ if program.unicode => point(text, at).map_or(at + 1, |p| p.1),
            _ => at + 1,
        };
        fuel -= 1;
    };
    scratch.stack.clear();
    if scratch.stack.capacity() > KEEP_STACK {
        scratch.stack.shrink_to(KEEP_STACK);
    }
    found
}

/// The next position at or after `at` worth an attempt.
#[inline]
fn next_start<U: Unit>(program: &Program, text: &[U], at: usize) -> Option<usize> {
    match &program.start {
        Start::Any | Start::AfterLine { .. } => Some(at),
        Start::Text => (at == 0).then_some(0),
        Start::Line => {
            if at == 0 || is_line_end(text[at - 1].code()) {
                return Some(at);
            }
            text[at..]
                .iter()
                .position(|c| is_line_end(c.code()))
                .map(|n| at + n + 1)
        }
        &Start::Literal {
            at: literal,
            len,
            one,
            two,
            behind,
        } => {
            let end = literal + len;
            let (units, others) = (
                &program.literals[literal..end],
                &program.others[literal..end],
            );
            let skip = if behind { len } else { 0 };
            let mut at = at.saturating_sub(skip);
            loop {
                let found = U::find_pair(
                    text,
                    at + one,
                    (units[one], others[one]),
                    (units[two], others[two]),
                    two - one,
                )?;
                at = found - one;
                if at + len > text.len() {
                    return None;
                }
                if literal_at(program, text, at, literal as u32, len as u32) {
                    return Some(at + skip);
                }
                at += 1;
            }
        }
        Start::Filter(filter) => {
            let mut at = at;
            loop {
                at = filtered(filter, text, at)?;
                if !(program.unicode && inside_pair(text, at)) {
                    return Some(at);
                }
                at += 1;
            }
        }
    }
}

/// Tries to match at one position: where the match ends.
fn attempt<U: Unit>(
    program: &Program,
    text: &[U],
    start: usize,
    m: &mut Machine<'_>,
    fuel: &mut i64,
    tick: &mut dyn FnMut() -> bool,
) -> Result<Option<usize>, Stop> {
    let code = &program.code[..];
    let mut pc = 0_usize;
    let mut pos = start;
    // Where the code was entered last. Most instructions are not counted as
    // they run, but all at once when the way they are on turns out wrong.
    let mut entered = 0_usize;
    'run: loop {
        // An arm that succeeds goes on with the loop; one that falls through
        // has failed.
        'fail: {
            let Some(&op) = code.get(pc) else {
                return Ok(None);
            };
            match op {
                Op::Match => return Ok(Some(pos)),
                Op::Jump(to) => {
                    pc = to as usize;
                    continue 'run;
                }
                Op::Unit(c) => {
                    if unit(text, pos) == Some(u32::from(c)) {
                        pos += 1;
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::Two(a, b) => {
                    if unit(text, pos).is_some_and(|x| x == u32::from(a) || x == u32::from(b)) {
                        pos += 1;
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::Class(n) => {
                    if unit(text, pos).is_some_and(|c| program.classes[n as usize].has(c)) {
                        pos += 1;
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::ClassPoint(n) => {
                    if let Some(next) = step(text, pos, &program.classes[n as usize]) {
                        pos = next;
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::UnitBack(c) => {
                    if pos > 0 && unit(text, pos - 1) == Some(u32::from(c)) {
                        pos -= 1;
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::ClassBack(n) | Op::ClassPointBack(n) => {
                    if let Some(next) = step_back(text, pos, &program.classes[n as usize]) {
                        pos = next;
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::Literal { at, len } => {
                    let units = &program.literals[at as usize..(at + len) as usize];
                    if let Some(there) = text.get(pos..pos + units.len()) {
                        if there
                            .iter()
                            .zip(units)
                            .all(|(c, &u)| c.code() == u32::from(u))
                        {
                            pos += units.len();
                            pc += 1;
                            continue 'run;
                        }
                    }
                }
                Op::LiteralEither { at, len } => {
                    if literal_at(program, text, pos, at, len) {
                        pos += len as usize;
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::LiteralBack { at, len } => {
                    if let Some(from) = pos.checked_sub(len as usize) {
                        if literal_at(program, text, from, at, len) {
                            pos = from;
                            pc += 1;
                            continue 'run;
                        }
                    }
                }
                Op::PeekText { at, len, negate } => {
                    if literal_at(program, text, pos, at, len) != negate {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::PeekTextBack { at, len, negate } => {
                    let from = pos.checked_sub(len as usize);
                    if from.is_some_and(|from| literal_at(program, text, from, at, len)) != negate {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::Save(register) => {
                    m.set(register, pos as u32);
                    pc += 1;
                    continue 'run;
                }
                Op::Clear { from, to } => {
                    for register in from..to {
                        m.set(register, UNSET);
                    }
                    *fuel -= i64::from(to - from) >> 3;
                    pc += 1;
                    continue 'run;
                }
                Op::Fork { other, table } | Op::ForkTo { other, table } => {
                    *fuel -= 1;
                    if *fuel <= 0 && rest(program, text, start, m, fuel, tick)? {
                        return Ok(None);
                    }
                    let (mut good, mut bad) = (pc + 1, other as usize);
                    if matches!(op, Op::ForkTo { .. }) {
                        std::mem::swap(&mut good, &mut bad);
                    }
                    if table != NONE {
                        let (preferred, second) = &program.forks[table as usize];
                        match (fits(text, pos, preferred), fits(text, pos, second)) {
                            (true, false) => {
                                pc = good;
                                continue 'run;
                            }
                            (false, true) => {
                                pc = bad;
                                continue 'run;
                            }
                            (false, false) => break 'fail,
                            (true, true) => {}
                        }
                    }
                    m.keep(bad as u32, pos, 0);
                    pc = good;
                    continue 'run;
                }
                Op::Switch(_) => {
                    if let Some(to) = switch(program, text, pc, pos, 0, m) {
                        pc = to;
                        continue 'run;
                    }
                }
                Op::Run(n) => {
                    // Each leaves something to come back to, so that a long
                    // row of them would seem short from the last.
                    *fuel -= 1;
                    let run = &program.runs[n as usize];
                    if run.greedy {
                        if let Some(end) = run_end(program, text, pos, run) {
                            *fuel -= (end - pos) as i64 >> 5;
                            if run.settled {
                                if fits(text, end, &run.next) {
                                    pos = end;
                                    pc += 1;
                                    continue 'run;
                                }
                                break 'fail;
                            }
                            // The shortest it may be, needed only when there
                            // is a choice.
                            if let Some(least) = run_least(program, text, pos, run) {
                                if let Some(at) =
                                    give_back(program, text, run, pc, least, end, m, fuel)
                                {
                                    pos = at;
                                    pc += 1;
                                    continue 'run;
                                }
                            }
                        }
                    } else if let Some(least) = run_least(program, text, pos, run) {
                        let limit = pos.saturating_add(run.max as usize).min(UNSET as usize);
                        if run.settled {
                            if fits(text, least, &run.next) {
                                pos = least;
                                pc += 1;
                                continue 'run;
                            }
                        } else if let Some(at) =
                            take_more(program, text, run, pc, least, limit, m, fuel)
                        {
                            pos = at;
                            pc += 1;
                            continue 'run;
                        }
                    }
                }
                Op::RunBack(n) => {
                    *fuel -= 1;
                    let run = &program.runs[n as usize];
                    let mut least = pos;
                    let mut count = 0;
                    while count < run.min {
                        let Some(next) = run_step_back(program, text, least, run.single) else {
                            break 'fail;
                        };
                        least = next;
                        count += 1;
                    }
                    let mut at = least;
                    if run.greedy {
                        while count < run.max {
                            let Some(next) = run_step_back(program, text, at, run.single) else {
                                break;
                            };
                            at = next;
                            count += 1;
                        }
                        *fuel -= (least - at) as i64 >> 4;
                    }
                    if !run.settled {
                        // Greedy keeps the shortest it may be, lazy how many
                        // more it may take.
                        if run.greedy && at < least {
                            m.keep(pc as u32 | RESUME, at, least as u32);
                        } else if !run.greedy && count < run.max {
                            m.keep(pc as u32 | RESUME, at, (run.max - count).min(UNSET - 1));
                        }
                    }
                    pos = at;
                    pc += 1;
                    continue 'run;
                }
                Op::CountStart(n) => {
                    m.set(program.counts[n as usize].register, 0);
                    pc += 1;
                    continue 'run;
                }
                Op::Count(n) => {
                    *fuel -= 1;
                    if *fuel <= 0 && rest(program, text, start, m, fuel, tick)? {
                        return Ok(None);
                    }
                    let loops = &program.counts[n as usize];
                    let count = m.get(loops.register);
                    if count < loops.min {
                        pc += 1;
                        continue 'run;
                    }
                    if count >= loops.max {
                        pc = loops.exit as usize;
                        continue 'run;
                    }
                    let (mut good, mut bad) = (pc + 1, loops.exit as usize);
                    if !loops.greedy {
                        std::mem::swap(&mut good, &mut bad);
                    }
                    if loops.table != NONE {
                        let (preferred, second) = &program.forks[loops.table as usize];
                        match (fits(text, pos, preferred), fits(text, pos, second)) {
                            (true, false) => {
                                pc = good;
                                continue 'run;
                            }
                            (false, true) => {
                                pc = bad;
                                continue 'run;
                            }
                            (false, false) => break 'fail,
                            (true, true) => {}
                        }
                    }
                    m.keep(bad as u32, pos, 0);
                    pc = good;
                    continue 'run;
                }
                Op::CountEnter(n) => {
                    let loops = &program.counts[n as usize];
                    let count = m.get(loops.register);
                    // A count that high means no upper bound is left to check.
                    m.set(loops.register, count.saturating_add(1).min(UNSET - 1));
                    if loops.place != NONE {
                        m.set(loops.place, pos as u32);
                    }
                    pc += 1;
                    continue 'run;
                }
                Op::Progress(register) => {
                    if m.get(register) != pos as u32 {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::CountProgress(n) => {
                    let loops = &program.counts[n as usize];
                    if m.get(loops.place) != pos as u32 || m.get(loops.register) <= loops.min {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::LookStart(register) => {
                    m.set(register + 1, pos as u32);
                    m.mark(register);
                    pc += 1;
                    continue 'run;
                }
                Op::LookEnd(register) => {
                    pos = m.get(register + 1) as usize;
                    // Ways not tried inside are forgotten, but old values of
                    // registers still matter to ways from before.
                    let height = m.get(register) as usize;
                    if height == 0 {
                        m.dirty = true;
                        m.stack.clear();
                    } else {
                        let mut kept = height;
                        let mut next = height;
                        while let Some(&entry) = m.stack.get(next) {
                            if entry.at & UNDO != 0 {
                                m.stack[kept] = entry;
                                kept += 1;
                            }
                            next += 1;
                        }
                        m.stack.truncate(kept);
                    }
                    pc += 1;
                    continue 'run;
                }
                Op::NotStart { register, next } => {
                    m.mark(register);
                    m.keep(next, pos, 0);
                    pc += 1;
                    continue 'run;
                }
                Op::NotEnd(register) => {
                    let height = m.get(register) as usize;
                    while m.stack.len() > height {
                        let Some(entry) = m.stack.pop() else { break };
                        if entry.at & UNDO != 0 {
                            m.registers[(entry.at & !UNDO) as usize] = entry.pos;
                        }
                    }
                }
                Op::Peek { class, negate } => {
                    if step(text, pos, &program.classes[class as usize]).is_some() != negate {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::PeekBack { class, negate } => {
                    if step_back(text, pos, &program.classes[class as usize]).is_some() != negate {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::Start => {
                    if pos == 0 {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::StartLine => {
                    if pos == 0 || unit(text, pos - 1).is_some_and(is_line_end) {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::End => {
                    if pos == text.len() {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::EndLine => {
                    if unit(text, pos).is_none_or(is_line_end) {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::Boundary { negate, folded } => {
                    let before = is_word(pos.checked_sub(1).and_then(|at| unit(text, at)), folded);
                    let after = is_word(unit(text, pos), folded);
                    if (before != after) != negate {
                        pc += 1;
                        continue 'run;
                    }
                }
                Op::BackRef { group, icase } | Op::BackRefBack { group, icase } => {
                    let back = matches!(op, Op::BackRefBack { .. });
                    let (from, to) = (m.get(group * 2), m.get(group * 2 + 1));
                    if from == UNSET || to == UNSET {
                        pc += 1;
                        continue 'run;
                    }
                    let (from, to) = (from as usize, to as usize);
                    *fuel -= (to - from) as i64 >> 4;
                    if let Some(next) = same_text(program.unicode, text, from, to, pos, back, icase)
                    {
                        pos = next;
                        pc += 1;
                        continue 'run;
                    }
                }
            }
        }
        // Back to the newest way not tried.
        *fuel -= 1 + (pc.abs_diff(entered) >> 4) as i64;
        if *fuel <= 0 && rest(program, text, start, m, fuel, tick)? {
            return Ok(None);
        }
        loop {
            let Some(entry) = m.stack.pop() else {
                return Ok(None);
            };
            if entry.at & UNDO != 0 {
                m.registers[(entry.at & !UNDO) as usize] = entry.pos;
                continue;
            }
            pos = entry.pos as usize;
            if entry.at & RESUME == 0 {
                pc = entry.at as usize;
                break;
            }
            pc = (entry.at & !RESUME) as usize;
            let extra = entry.extra as usize;
            let next = match code[pc] {
                Op::Switch(_) => {
                    if let Some(to) = switch(program, text, pc, pos, extra, m) {
                        pc = to;
                        break;
                    }
                    None
                }
                Op::Run(n) => {
                    let run = &program.runs[n as usize];
                    if run.greedy {
                        // It was longer than its shortest, or it would not
                        // have been kept.
                        let shorter = match run.single {
                            Single::Class(c) if U::WIDE && program.classes[c as usize].points => {
                                point_before(text, pos).map_or(extra, |p| p.1)
                            }
                            _ => pos - 1,
                        };
                        give_back(program, text, run, pc, extra, shorter, m, fuel)
                    } else if pos < extra {
                        run_step(program, text, pos, run.single)
                            .and_then(|at| take_more(program, text, run, pc, at, extra, m, fuel))
                    } else {
                        None
                    }
                }
                Op::RunBack(n) => {
                    let run = &program.runs[n as usize];
                    if run.greedy {
                        let shorter = match run.single {
                            Single::Class(c) if U::WIDE && program.classes[c as usize].points => {
                                point(text, pos).map_or(extra, |p| p.1)
                            }
                            _ => pos + 1,
                        };
                        if shorter < extra {
                            m.keep(pc as u32 | RESUME, shorter, extra as u32);
                        }
                        Some(shorter)
                    } else {
                        let next = run_step_back(program, text, pos, run.single);
                        if let (Some(at), true) = (next, extra > 1) {
                            m.keep(pc as u32 | RESUME, at, extra as u32 - 1);
                        }
                        next
                    }
                }
                _ => None,
            };
            if let Some(at) = next {
                pos = at;
                pc += 1;
                break;
            }
        }
        entered = pc;
    }
}

/// Called now and then: looks at the stack's size and lets the caller stop a
/// search that takes too long. The first time it also makes sure that there is
/// something to find; without that, the patterns that are known for taking
/// forever do so on texts they could never match. True means there is not.
#[cold]
fn rest<U: Unit>(
    program: &Program,
    text: &[U],
    start: usize,
    m: &mut Machine<'_>,
    fuel: &mut i64,
    tick: &mut dyn FnMut() -> bool,
) -> Result<bool, Stop> {
    *fuel = STRIDE;
    if m.stack.len() > MAX_STACK {
        return Err(Stop::TooDeep);
    }
    if tick() {
        return Err(Stop::Interrupted);
    }
    if !m.checked {
        m.checked = true;
        if let Some(needed) = program.needed {
            m.hopeless = U::find_pair(text, start, needed, needed, 0).is_none();
        }
    }
    Ok(m.hopeless)
}

/// The `skip`th alternative that the next unit allows, keeping the rest.
#[inline]
fn switch<U: Unit>(
    program: &Program,
    text: &[U],
    pc: usize,
    pos: usize,
    skip: usize,
    m: &mut Machine<'_>,
) -> Option<usize> {
    let Op::Switch(n) = program.code[pc] else {
        return None;
    };
    let table = &program.switches[n as usize];
    let list = match unit(text, pos) {
        None => table.end,
        Some(c) if !U::WIDE || c < 256 => table.by_byte[c as usize & 255],
        Some(c) => match table.by_unit.binary_search_by_key(&(c as u16), |e| e.0) {
            Ok(at) => table.by_unit[at].1,
            Err(_) => table.other,
        },
    };
    let list = &table.lists[list as usize];
    let to = *list.get(skip)?;
    if skip + 1 < list.len() {
        m.keep(pc as u32 | RESUME, pos, skip as u32 + 1);
    }
    Some(to as usize)
}

/// Settles a greedy run at the last place no later than `end` where what
/// follows can start, keeping the shorter ones for later.
#[inline]
#[allow(clippy::too_many_arguments)]
fn give_back<U: Unit>(
    program: &Program,
    text: &[U],
    run: &Run,
    pc: usize,
    least: usize,
    end: usize,
    m: &mut Machine<'_>,
    fuel: &mut i64,
) -> Option<usize> {
    let points = matches!(run.single, Single::Class(c) if program.classes[c as usize].points);
    let at = last_fit(text, least, end, run, points);
    *fuel -= (end - at.unwrap_or(least)) as i64 >> 5;
    let at = at?;
    if at > least {
        m.keep(pc as u32 | RESUME, at, least as u32);
    }
    Some(at)
}

/// Settles a lazy run at the first place from `at` on where what follows can
/// start, keeping the longer ones for later.
#[inline]
#[allow(clippy::too_many_arguments)]
fn take_more<U: Unit>(
    program: &Program,
    text: &[U],
    run: &Run,
    pc: usize,
    at: usize,
    limit: usize,
    m: &mut Machine<'_>,
    fuel: &mut i64,
) -> Option<usize> {
    let mut to = at;
    while !fits(text, to, &run.next) {
        if to >= limit {
            return None;
        }
        to = run_step(program, text, to, run.single)?;
    }
    *fuel -= (to - at) as i64 >> 3;
    if to < limit && to < text.len() {
        m.keep(pc as u32 | RESUME, to, limit as u32);
    }
    Some(to)
}

/// Compares what a group matched with the text at `pos`, or the text that ends
/// there, and returns the position past it.
fn same_text<U: Unit>(
    unicode: bool,
    text: &[U],
    from: usize,
    to: usize,
    pos: usize,
    back: bool,
    icase: bool,
) -> Option<usize> {
    let len = to - from;
    let (start, next) = if back {
        let start = pos.checked_sub(len)?;
        (start, start)
    } else {
        (pos, pos + len)
    };
    let there = text.get(start..start + len)?;
    let taken = &text[from..to];
    let same = if icase {
        if U::WIDE && unicode {
            // Letters equal without case have the same width, so walking both
            // by code points stays in step.
            let mut at = 0;
            loop {
                match (point(taken, at), point(there, at)) {
                    (Some((a, next)), Some((b, _))) => {
                        if a != b && unicode::canonical(a, true) != unicode::canonical(b, true) {
                            break false;
                        }
                        at = next;
                    }
                    _ => break true,
                }
            }
        } else {
            taken.iter().zip(there).all(|(&a, &b)| {
                a == b
                    || unicode::canonical(a.code(), unicode)
                        == unicode::canonical(b.code(), unicode)
            })
        }
    } else {
        taken == there
    };
    // Half a pair in the text is not the lone surrogate the group matched.
    (same && !(unicode && inside_pair(text, next))).then_some(next)
}

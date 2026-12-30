//! A JavaScript value in eight bytes, on 32-bit and 64-bit machines alike.
//!
//! A double is stored as itself. Everything else hides in the space of
//! not-a-number patterns that arithmetic never produces: the top sixteen bits
//! say what it is and the low thirty-two carry a small integer or a place in
//! one of the heap's tables.

use crate::atom::Atom;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Value(u64);

/// A place in the heap's table of objects.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Obj(pub u32);
/// A place in the heap's table of strings.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Str(pub u32);
/// A place in the heap's table of big integers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Big(pub u32);
/// A place in the heap's table of variable scopes. Also used for the
/// getter and setter pair of an accessor property.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Env(pub u32);

impl Obj {
    pub const NONE: Obj = Obj(u32::MAX);
    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
}
impl Env {
    pub const NONE: Env = Env(u32::MAX);
}

const INT: u64 = 0xFFF9;
const SPECIAL: u64 = 0xFFFA;
const OBJECT: u64 = 0xFFFB;
const STRING: u64 = 0xFFFC;
const SYMBOL: u64 = 0xFFFD;
const BIGINT: u64 = 0xFFFE;
const ENV: u64 = 0xFFFF;

/// A machine with registers of half a value looks at the upper half alone.
/// What is no double has nothing between its tag and its low half.
const HALVES: bool = cfg!(target_pointer_width = "32");
/// There a hole is told by its upper half too, which nothing else has.
const HOLE: u64 = if HALVES { 1 << 32 } else { 0 };

/// A value taken apart, for `match`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum V {
    Undefined,
    Null,
    Bool(bool),
    Int(i32),
    Double(f64),
    Object(Obj),
    String(Str),
    Symbol(Atom),
    BigInt(Big),
    /// A hole in an array, a variable before its declaration, or something
    /// only the engine uses. Scripts never see it.
    Internal,
}

impl Value {
    pub const UNDEFINED: Value = Value(SPECIAL << 48);
    pub const NULL: Value = Value((SPECIAL << 48) | 1);
    pub const FALSE: Value = Value((SPECIAL << 48) | 2);
    pub const TRUE: Value = Value((SPECIAL << 48) | 3);
    /// A hole in an array, or a variable that has no value yet.
    pub const EMPTY: Value = Value((SPECIAL << 48) | HOLE | 4);
    /// Thrown when a limit ends the script; no `catch` sees it.
    pub const STOP: Value = Value((SPECIAL << 48) | 5);
    pub const ZERO: Value = Value(INT << 48);
    pub const NAN: Value = Value(0x7FF8_0000_0000_0000);

    #[inline(always)]
    fn tag(self) -> u64 {
        self.0 >> 48
    }
    #[inline(always)]
    fn high(self) -> u32 {
        (self.0 >> 32) as u32
    }
    #[inline(always)]
    fn is(self, tag: u64) -> bool {
        if HALVES {
            self.high() == (tag as u32) << 16
        } else {
            self.tag() == tag
        }
    }
    /// Whether it comes before everything with this tag.
    #[inline(always)]
    fn before(self, tag: u64) -> bool {
        if HALVES {
            self.high() < (tag as u32) << 16
        } else {
            self.0 < tag << 48
        }
    }
    #[inline(always)]
    pub(crate) const fn low(self) -> u32 {
        self.0 as u32
    }

    #[inline(always)]
    pub fn int(n: i32) -> Value {
        Value((INT << 48) | u64::from(n as u32))
    }
    /// A double kept as a double, even when it is a whole number.
    #[inline(always)]
    pub fn double(x: f64) -> Value {
        let bits = x.to_bits();
        // A not-a-number read out of a typed array can have any payload.
        if bits >= INT << 48 {
            return Value::NAN;
        }
        Value(bits)
    }
    /// The result of adding, subtracting or multiplying. Whatever that gives
    /// for a value that is no number is one [`Value::double`] would keep.
    #[inline(always)]
    pub(crate) fn sum(x: f64) -> Value {
        Value(x.to_bits())
    }
    /// One of the constants above, by its low half.
    #[inline(always)]
    pub(crate) fn special(low: u32) -> Value {
        let hole = if HALVES { u64::from(low >> 2) << 32 } else { 0 };
        Value((SPECIAL << 48) | hole | u64::from(low))
    }
    /// The value in 32 bits, if it fits: what is no number with a fraction and
    /// neither a large number nor in a place far behind does.
    #[inline(always)]
    pub(crate) fn halved(self) -> Option<u32> {
        let kind = self.tag().checked_sub(INT)? as u32;
        let low = self.low();
        let fits = if kind == 0 {
            (low << 3) as i32 >> 3 == low as i32
        } else {
            low >> 29 == 0
        };
        fits.then_some(kind << 29 | low & (u32::MAX >> 3))
    }
    /// Undoes [`Value::halved`].
    #[inline(always)]
    pub(crate) fn from_half(half: u32) -> Value {
        let low = half & (u32::MAX >> 3);
        match half >> 29 {
            0 => Value::int((half << 3) as i32 >> 3),
            1 => Value::special(low),
            kind => Value((INT + u64::from(kind)) << 48 | u64::from(low)),
        }
    }
    /// Two halves in the room of one value. This is not one to be looked at.
    #[inline(always)]
    pub(crate) fn pair(first: u32, second: u32) -> Value {
        Value(u64::from(second) << 32 | u64::from(first))
    }
    #[inline(always)]
    pub(crate) fn half(self, second: bool) -> u32 {
        (if second { self.0 >> 32 } else { self.0 }) as u32
    }
    /// The object's place in the heap's table, and for anything else a place
    /// no table reaches. Asking the table then answers both questions at once.
    #[inline(always)]
    pub(crate) fn object_place(self) -> usize {
        usize::try_from(self.0 ^ (OBJECT << 48)).unwrap_or(usize::MAX)
    }
    /// Equal to nothing but itself: neither a number nor something whose
    /// contents count.
    #[inline(always)]
    pub(crate) fn stands_for_itself(self) -> bool {
        matches!(self.tag(), SPECIAL | OBJECT | SYMBOL)
    }
    /// A number in its smallest form: whole numbers that fit become integers.
    #[inline(always)]
    pub fn num(x: f64) -> Value {
        let n = x as i32;
        if f64::from(n) == x && (n != 0 || x.is_sign_positive()) {
            Value::int(n)
        } else {
            Value::double(x)
        }
    }
    #[inline]
    pub fn from_u32(n: u32) -> Value {
        if n <= i32::MAX as u32 {
            Value::int(n as i32)
        } else {
            Value::double(f64::from(n))
        }
    }
    #[inline]
    pub fn from_usize(n: usize) -> Value {
        if n <= i32::MAX as usize {
            Value::int(n as i32)
        } else {
            Value::double(n as f64)
        }
    }
    #[inline(always)]
    pub fn bool(b: bool) -> Value {
        Value((SPECIAL << 48) | 2 | u64::from(b))
    }
    #[inline(always)]
    pub fn object(o: Obj) -> Value {
        Value((OBJECT << 48) | u64::from(o.0))
    }
    #[inline(always)]
    pub fn string(s: Str) -> Value {
        Value((STRING << 48) | u64::from(s.0))
    }
    #[inline]
    pub fn symbol(a: Atom) -> Value {
        Value((SYMBOL << 48) | u64::from(a.0))
    }
    #[inline]
    pub fn bigint(b: Big) -> Value {
        Value((BIGINT << 48) | u64::from(b.0))
    }
    #[inline(always)]
    pub fn env(e: Env) -> Value {
        Value((ENV << 48) | u64::from(e.0))
    }

    #[inline(always)]
    pub fn is_int(self) -> bool {
        self.is(INT)
    }
    #[inline(always)]
    pub fn is_double(self) -> bool {
        self.before(INT)
    }
    #[inline(always)]
    pub fn is_number(self) -> bool {
        self.before(SPECIAL)
    }
    #[inline(always)]
    pub fn is_object(self) -> bool {
        self.is(OBJECT)
    }
    #[inline(always)]
    pub fn is_string(self) -> bool {
        self.is(STRING)
    }
    #[inline(always)]
    pub fn is_symbol(self) -> bool {
        self.is(SYMBOL)
    }
    #[inline(always)]
    pub fn is_bigint(self) -> bool {
        self.is(BIGINT)
    }
    #[inline(always)]
    pub fn is_undefined(self) -> bool {
        self == Value::UNDEFINED
    }
    #[inline(always)]
    pub fn is_null(self) -> bool {
        self == Value::NULL
    }
    /// `undefined` or `null`.
    #[inline(always)]
    pub fn is_nullish(self) -> bool {
        self.0 | 1 == Value::NULL.0
    }
    #[inline(always)]
    pub fn is_bool(self) -> bool {
        self.0 | 1 == Value::TRUE.0
    }
    #[inline(always)]
    pub fn is_empty(self) -> bool {
        if HALVES {
            self.high() == (Value::EMPTY.0 >> 32) as u32
        } else {
            self == Value::EMPTY
        }
    }
    /// Lives in the heap, so the collector has to be told about it.
    #[inline(always)]
    pub fn is_heap(self) -> bool {
        !self.before(OBJECT)
    }

    #[inline(always)]
    pub fn as_int(self) -> Option<i32> {
        if self.is_int() {
            Some(self.low() as i32)
        } else {
            None
        }
    }
    /// Both operands' integers, when both are integers. One test covers the
    /// common case of arithmetic.
    #[inline(always)]
    pub fn both_int(a: Value, b: Value) -> Option<(i32, i32)> {
        if a.is_int() && b.is_int() {
            Some((a.low() as i32, b.low() as i32))
        } else {
            None
        }
    }
    /// Two numbers that are both kept as fractions.
    #[inline(always)]
    pub(crate) fn both_double(a: Value, b: Value) -> Option<(f64, f64)> {
        (a.is_double() && b.is_double()).then(|| (f64::from_bits(a.0), f64::from_bits(b.0)))
    }
    /// Two numbers of which at least one is likely not an integer. Two
    /// doubles are looked for first: nothing has to be converted then.
    #[inline(always)]
    pub fn both_num(a: Value, b: Value) -> Option<(f64, f64)> {
        if a.is_double() && b.is_double() {
            return Some((f64::from_bits(a.0), f64::from_bits(b.0)));
        }
        Some((a.as_num()?, b.as_num()?))
    }
    /// The number, whichever way it is stored.
    #[inline(always)]
    pub fn as_num(self) -> Option<f64> {
        if self.is_double() {
            Some(f64::from_bits(self.0))
        } else if self.is_int() {
            Some(f64::from(self.low() as i32))
        } else {
            None
        }
    }
    /// A whole number from 0 to 2^31-1, whichever way it is stored.
    #[inline(always)]
    pub fn as_index(self) -> Option<u32> {
        if self.is_int() {
            let n = self.low() as i32;
            return if n >= 0 { Some(n as u32) } else { None };
        }
        if self.is_double() {
            let x = f64::from_bits(self.0);
            let n = x as i32;
            if n >= 0 && f64::from(n) == x {
                return Some(n as u32);
            }
        }
        None
    }
    #[inline(always)]
    pub fn as_object(self) -> Option<Obj> {
        if self.is_object() {
            Some(Obj(self.low()))
        } else {
            None
        }
    }
    #[inline(always)]
    pub fn as_string(self) -> Option<Str> {
        if self.is_string() {
            Some(Str(self.low()))
        } else {
            None
        }
    }
    #[inline]
    pub fn as_symbol(self) -> Option<Atom> {
        self.is_symbol().then(|| Atom(self.low()))
    }
    #[inline]
    pub fn as_bigint(self) -> Option<Big> {
        self.is_bigint().then(|| Big(self.low()))
    }
    #[inline(always)]
    pub fn as_env(self) -> Option<Env> {
        if self.is(ENV) {
            Some(Env(self.low()))
        } else {
            None
        }
    }

    #[inline]
    pub fn unpack(self) -> V {
        if self.is_double() {
            return V::Double(f64::from_bits(self.0));
        }
        match self.tag() {
            INT => V::Int(self.low() as i32),
            OBJECT => V::Object(Obj(self.low())),
            STRING => V::String(Str(self.low())),
            SYMBOL => V::Symbol(Atom(self.low())),
            BIGINT => V::BigInt(Big(self.low())),
            SPECIAL => match self.low() {
                0 => V::Undefined,
                1 => V::Null,
                2 => V::Bool(false),
                3 => V::Bool(true),
                _ => V::Internal,
            },
            _ => V::Internal,
        }
    }
}

// The steps make these from the low half.
const _: () = assert!(Value::EMPTY.low() == 4 && Value::TRUE.low() == 3);

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.unpack())
    }
}

impl Default for Value {
    fn default() -> Self {
        Value::UNDEFINED
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Value {
        Value::bool(b)
    }
}
impl From<i32> for Value {
    fn from(n: i32) -> Value {
        Value::int(n)
    }
}
impl From<f64> for Value {
    fn from(x: f64) -> Value {
        Value::num(x)
    }
}
impl From<Obj> for Value {
    fn from(o: Obj) -> Value {
        Value::object(o)
    }
}
impl From<Str> for Value {
    fn from(s: Str) -> Value {
        Value::string(s)
    }
}
impl From<Big> for Value {
    fn from(b: Big) -> Value {
        Value::bigint(b)
    }
}

/// What a failed operation carries: the thrown value.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Throw(pub Value);

impl Throw {
    pub fn value(&self) -> Value {
        self.0
    }
    /// The script was ended by a limit rather than by itself.
    pub fn is_stopped(&self) -> bool {
        self.0 == Value::STOP
    }
}

pub type Res<T> = Result<T, Throw>;

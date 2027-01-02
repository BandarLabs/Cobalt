//! Interned names: every property key, identifier and symbol as one number.
//!
//! An [`Atom`] below 2^30 is a string in the table. With the top bit set it is
//! an array index, and carries the index itself: the string "7" is always the
//! index 7 and never a table entry, so two spellings of one key cannot differ.
//! With only the second bit set it is a symbol.

use std::rc::Rc;

/// The characters of a string: one byte each while all fit in Latin-1, UTF-16
/// otherwise. A `Wide` string always holds at least one unit above 0xFF.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum JsStr {
    Latin1(Rc<[u8]>),
    Wide(Rc<[u16]>),
}

impl JsStr {
    /// The memory it takes, with the counts in front of the characters.
    fn bytes(&self) -> usize {
        let characters = match self {
            JsStr::Latin1(s) => s.len(),
            JsStr::Wide(s) => 2 * s.len(),
        };
        characters + 3 * size_of::<usize>()
    }
}

/// Borrowed characters of a string.
#[derive(Clone, Copy, Debug)]
pub enum View<'a> {
    Latin1(&'a [u8]),
    Wide(&'a [u16]),
}

impl<'a> View<'a> {
    #[inline]
    pub fn len(self) -> usize {
        match self {
            View::Latin1(s) => s.len(),
            View::Wide(s) => s.len(),
        }
    }
    #[inline]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }
    #[inline]
    pub fn at(self, i: usize) -> u16 {
        match self {
            View::Latin1(s) => u16::from(s[i]),
            View::Wide(s) => s[i],
        }
    }
    #[must_use]
    pub fn slice(self, from: usize, to: usize) -> View<'a> {
        match self {
            View::Latin1(s) => View::Latin1(&s[from..to]),
            View::Wide(s) => View::Wide(&s[from..to]),
        }
    }
    pub fn units(self) -> impl DoubleEndedIterator<Item = u16> + ExactSizeIterator + 'a {
        (0..self.len()).map(move |i| self.at(i))
    }
    pub fn to_units(self) -> Vec<u16> {
        match self {
            View::Latin1(s) => s.iter().map(|&b| u16::from(b)).collect(),
            View::Wide(s) => s.to_vec(),
        }
    }
    /// Lone surrogates become U+FFFD.
    pub fn to_string_lossy(self) -> String {
        match self {
            View::Latin1(s) if s.is_ascii() => String::from_utf8_lossy(s).into_owned(),
            View::Latin1(s) => s.iter().map(|&b| char::from(b)).collect(),
            View::Wide(s) => String::from_utf16_lossy(s),
        }
    }
    /// The code point that starts at `i`, and how many units it takes. A lone
    /// surrogate is a code point of its own.
    pub fn code_point(self, i: usize) -> (u32, usize) {
        let first = u32::from(self.at(i));
        if (0xD800..0xDC00).contains(&first) && i + 1 < self.len() {
            let second = u32::from(self.at(i + 1));
            if (0xDC00..0xE000).contains(&second) {
                return (0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00), 2);
            }
        }
        (first, 1)
    }
    pub fn same(self, other: View<'_>) -> bool {
        match (self, other) {
            (View::Latin1(a), View::Latin1(b)) => a == b,
            (View::Wide(a), View::Wide(b)) => a == b,
            (a, b) => a.len() == b.len() && a.units().eq(b.units()),
        }
    }
    pub fn is_str(self, text: &str) -> bool {
        match self {
            View::Latin1(s) => s == text.as_bytes(),
            View::Wide(_) => false,
        }
    }
    #[inline]
    fn hash(self) -> u32 {
        let mut h = 0x811c_9dc5_u32;
        match self {
            View::Latin1(s) => {
                for &b in s {
                    h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
                }
            }
            View::Wide(s) => {
                for &b in s {
                    h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
                }
            }
        }
        h ^ (h >> 15)
    }
}

impl JsStr {
    pub fn view(&self) -> View<'_> {
        match self {
            JsStr::Latin1(s) => View::Latin1(s),
            JsStr::Wide(s) => View::Wide(s),
        }
    }
    /// Uses one byte per character when every unit allows it.
    pub fn from_units(units: &[u16]) -> JsStr {
        if units.iter().all(|&u| u < 256) {
            JsStr::Latin1(units.iter().map(|&u| u as u8).collect())
        } else {
            JsStr::Wide(units.into())
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Atom(pub u32);

const INDEX: u32 = 1 << 31;
const SYMBOL: u32 = 1 << 30;

impl Atom {
    /// No name at all; never a valid key.
    pub const NONE: Atom = Atom(SYMBOL - 1);

    #[inline]
    pub fn index(self) -> Option<u32> {
        (self.0 & INDEX != 0).then_some(self.0 & !INDEX)
    }
    #[inline]
    pub fn is_index(self) -> bool {
        self.0 & INDEX != 0
    }
    #[inline]
    pub fn is_symbol(self) -> bool {
        self.0 & (INDEX | SYMBOL) == SYMBOL
    }
    #[inline]
    pub fn is_none(self) -> bool {
        self == Self::NONE
    }
    /// The key for an index below 2^31.
    #[inline]
    pub fn from_index(i: u32) -> Atom {
        debug_assert!(i < INDEX);
        Atom(i | INDEX)
    }
    #[inline]
    pub fn symbol_number(self) -> u32 {
        self.0 & !SYMBOL
    }
    #[inline]
    pub fn from_symbol_number(n: u32) -> Atom {
        Atom(n | SYMBOL)
    }
}

impl std::fmt::Debug for Atom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_none() {
            write!(f, "Atom(none)")
        } else if let Some(i) = self.index() {
            write!(f, "Atom[{i}]")
        } else if self.is_symbol() {
            write!(f, "Symbol#{}", self.symbol_number())
        } else {
            write!(f, "Atom({})", self.0)
        }
    }
}

macro_rules! names {
    ($($id:ident = $text:expr),* $(,)?) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u32)]
        enum Number { $($id),* }
        impl Atom { $(pub const $id: Atom = Atom(Number::$id as u32);)* }
        const NAMES: &[&str] = &[$($text),*];
    };
}

// Names the engine itself refers to. The parser counts on the keywords being
// first, in this order (`Atom::AWAIT ..= Atom::YIELD`), and on the special
// names, which no source text can spell.
names! {
    EMPTY = "",
    AWAIT = "await", BREAK = "break", CASE = "case", CATCH = "catch", CLASS = "class",
    CONST = "const", CONTINUE = "continue", DEBUGGER = "debugger", DEFAULT = "default",
    DELETE = "delete", DO = "do", ELSE = "else", ENUM = "enum", EXPORT = "export",
    EXTENDS = "extends", FALSE = "false", FINALLY = "finally", FOR = "for",
    FUNCTION = "function", IF = "if", IMPORT = "import", IN = "in",
    INSTANCEOF = "instanceof", NEW = "new", NULL = "null", RETURN = "return",
    SUPER = "super", SWITCH = "switch", THIS = "this", THROW = "throw", TRUE = "true",
    TRY = "try", TYPEOF = "typeof", VAR = "var", VOID = "void", WHILE = "while",
    WITH = "with",
    // Reserved in strict code only.
    IMPLEMENTS = "implements", INTERFACE = "interface", LET = "let", PACKAGE = "package",
    PRIVATE = "private", PROTECTED = "protected", PUBLIC = "public", STATIC = "static",
    YIELD = "yield",
    // Words with a meaning in some places.
    ACCESSOR = "accessor", AS = "as", ASYNC = "async", FROM = "from", GET = "get", META = "meta",
    OF = "of", SET = "set", TARGET = "target", USING = "using", DEFER = "defer", SOURCE = "source",
    ARGUMENTS = "arguments", EVAL = "eval", CONSTRUCTOR = "constructor",
    PROTOTYPE = "prototype", PROTO = "__proto__", USE_STRICT = "use strict",
    UNDEFINED = "undefined",
    // Special bindings and names: the spaces and stars keep scripts away.
    NEW_TARGET = "new target", HOME = "home object", STAR_DEFAULT = "*default*",
    STAR_NAMESPACE = "*namespace*", FIELDS = "class fields",
    // Property names used by the engine.
    LENGTH = "length", NAME = "name", MESSAGE = "message", STACK = "stack", CAUSE = "cause",
    ERRORS = "errors", ERROR = "error", SUPPRESSED = "suppressed",
    VALUE = "value", DONE = "done", NEXT = "next", RETURN_VALUE = "returnValue",
    WRITABLE = "writable", ENUMERABLE = "enumerable", CONFIGURABLE = "configurable",
    CALLER = "caller", CALLEE = "callee", TO_STRING = "toString", VALUE_OF = "valueOf",
    TO_JSON = "toJSON", TO_ISO_STRING = "toISOString", THEN = "then", RESOLVE = "resolve",
    REJECT = "reject", PROMISE = "promise", STATUS = "status", REASON = "reason",
    FULFILLED = "fulfilled", REJECTED = "rejected", INDEX_NAME = "index", INPUT = "input",
    GROUPS = "groups", INDICES = "indices", LAST_INDEX = "lastIndex", FLAGS = "flags",
    GLOBAL = "global", IGNORE_CASE = "ignoreCase", MULTILINE = "multiline",
    DOT_ALL = "dotAll", UNICODE = "unicode", UNICODE_SETS = "unicodeSets",
    STICKY = "sticky", HAS_INDICES = "hasIndices", EXEC = "exec", RAW = "raw",
    HAS = "has", ADD = "add", KEYS = "keys", SIZE = "size", JOIN = "join", CONCAT = "concat",
    APPLY = "apply", CONSTRUCT = "construct", DEFINE_PROPERTY = "defineProperty",
    DELETE_PROPERTY = "deleteProperty", GET_OWN_PROPERTY_DESCRIPTOR = "getOwnPropertyDescriptor",
    GET_PROTOTYPE_OF = "getPrototypeOf", IS_EXTENSIBLE = "isExtensible", OWN_KEYS = "ownKeys",
    PREVENT_EXTENSIONS = "preventExtensions", SET_PROTOTYPE_OF = "setPrototypeOf",
    GLOBAL_THIS = "globalThis", NUMBER = "number", STRING = "string", BOOLEAN = "boolean",
    OBJECT = "object", SYMBOL = "symbol", BIGINT = "bigint", ANONYMOUS = "anonymous",
    MAX_BYTE_LENGTH = "maxByteLength", RAW_JSON = "rawJSON", MODE = "mode", PADDING = "padding",
    ARRAY_CTOR = "Array", OBJECT_CTOR = "Object", FUNCTION_CTOR = "Function", ERROR_CTOR = "Error",
    CODE_TYPE = "type", JSON_WORD = "json", URL = "url",
}

/// What a symbol is, apart from being itself.
#[derive(Clone, Debug)]
pub struct Symbol {
    pub description: Option<JsStr>,
    /// Came from `Symbol.for`.
    pub registered: bool,
    /// A class's `#name`: never seen by scripts.
    pub private: bool,
}

macro_rules! well_known {
    ($($id:ident = $text:literal),* $(,)?) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u32)]
        enum SymbolNumber { $($id),* }
        /// The well-known symbols.
        pub mod sym {
            use super::{Atom, SymbolNumber, SYMBOL};
            $(pub const $id: Atom = Atom(SYMBOL | SymbolNumber::$id as u32);)*
        }
        /// Each well-known symbol's property name on `Symbol`, in order.
        pub const WELL_KNOWN: &[&str] = &[$($text),*];
    };
}
well_known! {
    ITERATOR = "iterator", ASYNC_ITERATOR = "asyncIterator", HAS_INSTANCE = "hasInstance",
    IS_CONCAT_SPREADABLE = "isConcatSpreadable", MATCH = "match", MATCH_ALL = "matchAll",
    REPLACE = "replace", SEARCH = "search", SPECIES = "species", SPLIT = "split",
    TO_PRIMITIVE = "toPrimitive", TO_STRING_TAG = "toStringTag", UNSCOPABLES = "unscopables",
    DISPOSE = "dispose", ASYNC_DISPOSE = "asyncDispose",
    METADATA = "metadata",
}

/// The table behind every [`Atom`].
pub struct Atoms {
    strings: Vec<JsStr>,
    hashes: Vec<u32>,
    /// Open addressing; zero is empty, otherwise a string number plus one.
    table: Vec<u32>,
    pub symbols: Vec<Symbol>,
    /// Rough bytes held, for the heap limit.
    pub bytes: usize,
    /// How many nodes the tree of a script may have, without the functions in
    /// it that are read only when they are called. It is here because whoever
    /// reads a script is given this table and knows nothing of the heap.
    pub most_nodes: usize,
}

impl Default for Atoms {
    fn default() -> Self {
        Self::new()
    }
}

/// The index a string spells, when it is spelled the one canonical way.
/// Goes up to 2^32 - 2, the largest array index.
pub fn array_index(s: View<'_>) -> Option<u32> {
    let len = s.len();
    if len == 0 || len > 10 {
        return None;
    }
    let first = s.at(0);
    if first == u16::from(b'0') {
        return (len == 1).then_some(0);
    }
    if !(49..=57).contains(&first) {
        return None;
    }
    let mut n = 0_u64;
    for u in s.units() {
        if !(48..58).contains(&u) {
            return None;
        }
        n = n * 10 + u64::from(u - 48);
    }
    (n < 0xFFFF_FFFF).then_some(n as u32)
}

impl Atoms {
    pub fn new() -> Atoms {
        let mut atoms = Atoms {
            strings: Vec::with_capacity(2048),
            hashes: Vec::with_capacity(2048),
            table: vec![0; 4096],
            symbols: Vec::new(),
            bytes: 0,
            most_nodes: 1 << 21,
        };
        for name in NAMES {
            atoms.add_new(View::Latin1(name.as_bytes()));
        }
        for name in WELL_KNOWN {
            let text = format!("Symbol.{name}");
            atoms.new_symbol(Some(JsStr::Latin1(text.as_bytes().into())), false, false);
        }
        atoms
    }

    fn add_new(&mut self, s: View<'_>) -> Atom {
        let h = s.hash();
        let mask = self.table.len() - 1;
        let mut at = h as usize & mask;
        while self.table[at] != 0 {
            at = (at + 1) & mask;
        }
        self.insert_at(at, h, s)
    }

    fn insert_at(&mut self, at: usize, h: u32, s: View<'_>) -> Atom {
        let n = self.strings.len() as u32;
        assert!(n < Atom::NONE.0, "too many different names");
        let owned = match s {
            View::Latin1(s) => JsStr::Latin1(s.into()),
            View::Wide(s) => JsStr::from_units(s),
        };
        // A list has room for up to twice what is in it, and of the table up to
        // three in four are empty.
        self.bytes += owned.bytes() + 2 * (size_of::<JsStr>() + size_of::<u32>()) + 16;
        self.strings.push(owned);
        self.hashes.push(h);
        self.table[at] = n + 1;
        if self.strings.len() * 2 > self.table.len() {
            self.grow();
        }
        Atom(n)
    }

    fn grow(&mut self) {
        let size = self.table.len() * 2;
        let mask = size - 1;
        let mut table = vec![0_u32; size];
        for (n, &h) in self.hashes.iter().enumerate() {
            let mut at = h as usize & mask;
            while table[at] != 0 {
                at = (at + 1) & mask;
            }
            table[at] = n as u32 + 1;
        }
        self.table = table;
    }

    /// The atom for a string, array indices included.
    pub fn intern(&mut self, s: View<'_>) -> Atom {
        if !s.is_empty() && (48..58).contains(&s.at(0)) {
            if let Some(i) = array_index(s) {
                if i < INDEX {
                    return Atom::from_index(i);
                }
            }
        }
        self.intern_name(s)
    }

    /// The same, for text known not to start with a digit.
    pub fn intern_name(&mut self, s: View<'_>) -> Atom {
        let h = s.hash();
        let mask = self.table.len() - 1;
        let mut at = h as usize & mask;
        loop {
            let n = self.table[at];
            if n == 0 {
                return self.insert_at(at, h, s);
            }
            let n = n as usize - 1;
            if self.hashes[n] == h && self.strings[n].view().same(s) {
                return Atom(n as u32);
            }
            at = (at + 1) & mask;
        }
    }

    /// The atom for a string if it has one, without making one.
    #[inline(always)]
    pub fn find(&self, s: View<'_>) -> Option<Atom> {
        if let Some(i) = array_index(s).filter(|&i| i < INDEX) {
            return Some(Atom::from_index(i));
        }
        let h = s.hash();
        let mask = self.table.len() - 1;
        let mut at = h as usize & mask;
        loop {
            let n = self.table[at];
            if n == 0 {
                return None;
            }
            let n = n as usize - 1;
            if self.hashes[n] == h && self.strings[n].view().same(s) {
                return Some(Atom(n as u32));
            }
            at = (at + 1) & mask;
        }
    }

    pub fn intern_str(&mut self, s: &str) -> Atom {
        if s.is_ascii() {
            self.intern(View::Latin1(s.as_bytes()))
        } else {
            let units: Vec<u16> = s.encode_utf16().collect();
            self.intern(View::Wide(&units))
        }
    }

    pub fn new_symbol(
        &mut self,
        description: Option<JsStr>,
        registered: bool,
        private: bool,
    ) -> Atom {
        let n = self.symbols.len() as u32;
        self.bytes += description.as_ref().map_or(0, JsStr::bytes) + 2 * size_of::<Symbol>();
        if registered {
            // It is found by its description, in a table with room to spare.
            self.bytes += 3 * size_of::<(JsStr, Atom)>();
        }
        self.symbols.push(Symbol {
            description,
            registered,
            private,
        });
        Atom::from_symbol_number(n)
    }

    pub fn symbol(&self, atom: Atom) -> &Symbol {
        &self.symbols[atom.symbol_number() as usize]
    }

    /// The characters of a string atom from the table (not an index, not a
    /// symbol).
    #[inline]
    pub fn string(&self, atom: Atom) -> &JsStr {
        &self.strings[atom.0 as usize]
    }

    /// Whether an atom is this name, which is neither a whole number nor a
    /// symbol.
    pub fn is_named(&self, atom: Atom, name: &str) -> bool {
        let in_table = !(atom.is_index() || atom.is_symbol() || atom.is_none());
        in_table && self.string(atom).view().is_str(name)
    }

    /// Any atom as text, for messages. A symbol gives its description.
    pub fn text(&self, atom: Atom) -> String {
        if atom.is_none() {
            String::new()
        } else if let Some(i) = atom.index() {
            i.to_string()
        } else if atom.is_symbol() {
            let s = self.symbol(atom);
            s.description
                .as_ref()
                .map(|d| d.view().to_string_lossy())
                .unwrap_or_default()
        } else {
            self.string(atom).view().to_string_lossy()
        }
    }
}

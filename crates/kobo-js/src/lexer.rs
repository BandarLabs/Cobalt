//! Source bytes into tokens.
//!
//! The first reading of a bundle touches every byte of it, so this file is
//! arranged around what minified code is made of: short names, single
//! punctuation marks and few spaces. A name of up to eight bytes is packed
//! into one number while it is scanned, and that number is the key of a small
//! cache in front of the atom table.
//!
//! Tokens carry no text of their own. Two of them cannot be recognised without
//! knowing the grammar, a regular expression and the rest of a template after
//! `}`, so the parser asks for those by name.

use crate::atom::{Atom, Atoms, View};

/// Why a text is not a program.
#[derive(Clone, Debug)]
pub struct SyntaxError {
    pub message: String,
    /// Byte offset in the source.
    pub at: u32,
    pub reference_error: bool,
}

/// Boxed so that a result of a parsing step fits in two registers.
pub(crate) type Failure = Box<SyntaxError>;
pub(crate) type R<T> = Result<T, Failure>;

#[cold]
#[inline(never)]
pub(crate) fn failure(message: &str, at: u32) -> Failure {
    Box::new(SyntaxError {
        message: message.to_owned(),
        at,
        reference_error: false,
    })
}

/// The kinds of token. The binary operators stand together, and so do the
/// assignments, so that a range check answers "is it one of those".
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(u8)]
pub(crate) enum T {
    Eof,
    /// A name, or a word that is a name in some places (`let`, `yield`,
    /// `await`, `async`...).
    Name,
    /// A reserved word spelled with an escape: a property name at best.
    EscapedWord,
    Private,
    At,
    Num,
    BigInt,
    Str,
    Backtick,
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBrack,
    RBrack,
    Dot,
    Ellipsis,
    Semi,
    Comma,
    Question,
    QuestionDot,
    Colon,
    Arrow,
    Not,
    Tilde,
    Inc,
    Dec,
    // Binary operators.
    Nullish,
    OrOr,
    AndAnd,
    Or,
    Xor,
    And,
    EqEq,
    NotEq,
    EqEqEq,
    NotEqEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    In,
    Instanceof,
    Shl,
    Shr,
    UShr,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    StarStar,
    // Assignments.
    Assign,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    PercentAssign,
    StarStarAssign,
    ShlAssign,
    ShrAssign,
    UShrAssign,
    AndAssign,
    OrAssign,
    XorAssign,
    AndAndAssign,
    OrOrAssign,
    NullishAssign,
    // Reserved words.
    Break,
    Case,
    Catch,
    Class,
    Const,
    Continue,
    Debugger,
    Default,
    Delete,
    Do,
    Else,
    Enum,
    Export,
    Extends,
    False,
    Finally,
    For,
    Function,
    If,
    Import,
    New,
    Null,
    Return,
    Super,
    Switch,
    This,
    Throw,
    True,
    Try,
    Typeof,
    Var,
    Void,
    While,
    With,
}

/// Token kinds of the atoms `Atom::EMPTY ..= Atom::WITH`, by number.
const WORDS: [T; 38] = [
    T::Name,
    T::Name, // await
    T::Break,
    T::Case,
    T::Catch,
    T::Class,
    T::Const,
    T::Continue,
    T::Debugger,
    T::Default,
    T::Delete,
    T::Do,
    T::Else,
    T::Enum,
    T::Export,
    T::Extends,
    T::False,
    T::Finally,
    T::For,
    T::Function,
    T::If,
    T::Import,
    T::In,
    T::Instanceof,
    T::New,
    T::Null,
    T::Return,
    T::Super,
    T::Switch,
    T::This,
    T::Throw,
    T::True,
    T::Try,
    T::Typeof,
    T::Var,
    T::Void,
    T::While,
    T::With,
];
const _: () = assert!(Atom::WITH.0 == 37);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Token {
    pub num: f64,
    pub start: u32,
    pub end: u32,
    /// The name, the string's value, or a BigInt's digits.
    pub atom: Atom,
    pub kind: T,
    /// A line ends somewhere between the token before and this one.
    pub nl: bool,
    /// A name with a `\u` in it: never a contextual keyword.
    pub escaped: bool,
    /// Octal in the old style, which strict code does not allow.
    pub legacy: bool,
    /// Only checked, not evaluated: see [`Lexer::lazy`].
    pub lazy: bool,
}

const START: u8 = 1;
const PART: u8 = 2;
const DIGIT: u8 = 4;
/// A byte that ends the quick scan of a string.
const STOP: u8 = 8;
/// May begin whitespace or a comment, including the HTML forms.
const SPACE: u8 = 16;

const TABLE: [u8; 256] = {
    let mut table = [0_u8; 256];
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        if b.is_ascii_alphabetic() || b == b'$' || b == b'_' {
            table[i] = START | PART;
        } else if b.is_ascii_digit() {
            table[i] = PART | DIGIT;
        } else if b == b'"' || b == b'\'' || b == b'\\' || b == b'\n' || b == b'\r' || b >= 0x80 {
            table[i] = STOP;
        }
        if b <= b' ' || b >= 0x80 || b == b'/' || b == b'<' || b == b'-' {
            table[i] |= SPACE;
        }
        i += 1;
    }
    table
};

const CACHE: usize = 1024;

#[derive(Clone, Copy, Default)]
pub(crate) struct Cached {
    key: u64,
    start: u32,
    len: u32,
    atom: u32,
    /// Which parse filled the entry: older ones speak of another source.
    turn: u32,
}

/// What survives from one parse to the next, to save allocating it again.
pub(crate) struct LexerParts {
    cache: Vec<Cached>,
    turn: u32,
    units: Vec<u16>,
    raw: Vec<u16>,
}

impl Default for LexerParts {
    fn default() -> Self {
        LexerParts {
            cache: vec![Cached::default(); CACHE],
            turn: 0,
            units: Vec::new(),
            raw: Vec::new(),
        }
    }
}

impl LexerParts {
    /// Returns the buffer that [`Lexer::units_of`] lent out.
    pub fn give_back(&mut self, units: Vec<u16>) {
        self.units = units;
    }
}

pub(crate) struct Lexer<'a> {
    pub src: &'a [u8],
    pub pos: usize,
    pub tok: Token,
    /// End of the token before `tok`.
    pub prev_end: u32,
    /// Check literals without computing them. On while reading a function
    /// that is going to be put off: its strings would only fill the table.
    pub lazy: bool,
    /// Whether `<!--` and `-->` begin comments: in scripts only.
    pub html: bool,
    pub atoms: &'a mut Atoms,
    pub parts: LexerParts,
}

enum Escape {
    Point(u32),
    Nothing,
    Octal(u32),
}

/// The code point at `i` and its length in bytes. Accepts a surrogate in three
/// bytes, and takes a stray byte for U+FFFD.
pub(crate) fn decode(src: &[u8], i: usize) -> (u32, usize) {
    let byte = |k: usize| {
        src.get(i + k)
            .copied()
            .filter(|b| b & 0xC0 == 0x80)
            .map(|b| u32::from(b & 0x3F))
    };
    let Some(&first) = src.get(i) else {
        return (0xFFFD, 1);
    };
    let b = u32::from(first);
    match first {
        0..=0x7F => (b, 1),
        0xC2..=0xDF => byte(1).map_or((0xFFFD, 1), |x| (((b & 0x1F) << 6) | x, 2)),
        0xE0..=0xEF => match (byte(1), byte(2)) {
            (Some(x), Some(y)) => (((b & 0xF) << 12) | (x << 6) | y, 3),
            _ => (0xFFFD, 1),
        },
        0xF0..=0xF4 => match (byte(1), byte(2), byte(3)) {
            (Some(x), Some(y), Some(z)) => (((b & 7) << 18) | (x << 12) | (y << 6) | z, 4),
            _ => (0xFFFD, 1),
        },
        _ => (0xFFFD, 1),
    }
}

pub(crate) fn push_point(units: &mut Vec<u16>, cp: u32) {
    if cp > 0xFFFF {
        let c = cp - 0x10000;
        units.push(0xD800 + (c >> 10) as u16);
        units.push(0xDC00 + (c & 0x3FF) as u16);
    } else {
        units.push(cp as u16);
    }
}

/// The names JavaScript allows are `ID_Start` and `ID_Continue`. The tables at
/// hand hold the `XID` forms, which leave out these few.
fn left_out_of_xid(cp: u32) -> bool {
    matches!(
        cp,
        0x37A | 0x309B | 0x309C | 0xFC5E
            ..=0xFC63
                | 0xFDFA
                | 0xFDFB
                | 0xFE70
                | 0xFE72
                | 0xFE74
                | 0xFE76
                | 0xFE78
                | 0xFE7A
                | 0xFE7C
                | 0xFE7E
    )
}

fn id_start(cp: u32) -> bool {
    if cp < 0x80 {
        return TABLE[cp as usize] & START != 0;
    }
    char::from_u32(cp).is_some_and(unicode_ident::is_xid_start)
        || left_out_of_xid(cp)
        || matches!(cp, 0xE33 | 0xEB3 | 0xFF9E | 0xFF9F)
}

fn id_part(cp: u32) -> bool {
    if cp < 0x80 {
        return TABLE[cp as usize] & PART != 0;
    }
    char::from_u32(cp).is_some_and(unicode_ident::is_xid_continue)
        || left_out_of_xid(cp)
        || matches!(cp, 0x200C | 0x200D)
}

/// A run of digits in base 2, 8 or 16 as the nearest double. Past 53 bits the
/// value has to be rounded once, to even, so the bits that fall off are kept
/// as one "there was something" bit.
fn power_of_two_radix(digits: &[u8], bits: u32) -> f64 {
    let mut value = 0_u64;
    let mut dropped = 0_i32;
    let mut sticky = false;
    for &d in digits {
        let d = match d {
            b'0'..=b'9' => d - b'0',
            b'a'..=b'f' => d - b'a' + 10,
            b'A'..=b'F' => d - b'A' + 10,
            _ => continue,
        };
        if value >> (62 - bits) == 0 {
            value = (value << bits) | u64::from(d);
        } else {
            dropped = dropped.saturating_add(bits as i32);
            sticky |= d != 0;
        }
    }
    if dropped == 0 {
        // Below 2^62, and the conversion rounds to even by itself.
        return value as f64;
    }
    let exact = (value << 1) | u64::from(sticky);
    (exact as f64) * 2_f64.powi((dropped - 1).min(4000))
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a [u8], atoms: &'a mut Atoms, mut parts: LexerParts) -> Lexer<'a> {
        parts.turn = parts.turn.wrapping_add(1);
        if parts.turn == 0 {
            parts.cache.fill(Cached::default());
            parts.turn = 1;
        }
        let tok = Token {
            num: 0.0,
            start: 0,
            end: 0,
            atom: Atom::NONE,
            kind: T::Eof,
            nl: true,
            escaped: false,
            legacy: false,
            lazy: false,
        };
        Lexer {
            src,
            pos: 0,
            tok,
            prev_end: 0,
            lazy: false,
            html: true,
            atoms,
            parts,
        }
    }

    /// Steps over `#!` and the rest of its line.
    pub fn hashbang(&mut self) {
        if self.src.starts_with(b"#!") {
            self.pos = self.line_end(2);
        }
    }

    #[inline]
    pub fn byte(&self, i: usize) -> u8 {
        self.src.get(i).copied().unwrap_or(0)
    }

    pub fn text(&self, start: u32, end: u32) -> &'a [u8] {
        &self.src[start as usize..end as usize]
    }

    /// The place of the line terminator that ends the line `i` is on.
    fn line_end(&self, mut i: usize) -> usize {
        while let Some(&b) = self.src.get(i) {
            match b {
                b'\n' | b'\r' => break,
                0xE2 if self.byte(i + 1) == 0x80 && matches!(self.byte(i + 2), 0xA8 | 0xA9) => {
                    break
                }
                _ => i += 1,
            }
        }
        i
    }

    /// Skips spaces and comments; true when a line ended among them.
    fn space(&mut self) -> R<bool> {
        let mut i = self.pos;
        // `-->` is a comment only with nothing but comments before it on its
        // line, and the first line counts too.
        let mut nl = i == 0;
        loop {
            match self.byte(i) {
                b' ' | b'\t' | 0x0B | 0x0C => i += 1,
                b'\n' | b'\r' => {
                    nl = true;
                    i += 1;
                }
                b'/' => match self.byte(i + 1) {
                    b'/' => i = self.line_end(i + 2),
                    b'*' => {
                        let start = i;
                        i += 2;
                        loop {
                            match self.src.get(i) {
                                None => {
                                    return Err(failure(
                                        "this comment is never closed",
                                        start as u32,
                                    ))
                                }
                                Some(b'*') if self.byte(i + 1) == b'/' => break,
                                Some(b'\n' | b'\r') => nl = true,
                                Some(0xE2)
                                    if self.byte(i + 1) == 0x80
                                        && matches!(self.byte(i + 2), 0xA8 | 0xA9) =>
                                {
                                    nl = true;
                                }
                                _ => {}
                            }
                            i += 1;
                        }
                        i += 2;
                    }
                    _ => break,
                },
                b'<' if self.html && self.src[i..].starts_with(b"<!--") => i = self.line_end(i + 4),
                b'-' if self.html && nl && self.src[i..].starts_with(b"-->") => {
                    i = self.line_end(i + 3)
                }
                0x80.. => {
                    let (cp, len) = decode(self.src, i);
                    match cp {
                        0x2028 | 0x2029 => nl = true,
                        0xA0 | 0xFEFF | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000 => {}
                        _ => break,
                    }
                    i += len;
                }
                _ => break,
            }
        }
        self.pos = i;
        Ok(nl)
    }

    /// Reads the next token into `tok`.
    pub fn next(&mut self) -> R<()> {
        self.prev_end = self.tok.end;
        // The very first token counts as being on a new line; after that a
        // line has to end.
        let nl = match self.byte(self.pos) {
            b if TABLE[b as usize] & SPACE == 0 => self.pos == 0 && TABLE[b as usize] & PART == 0,
            _ => self.space()?,
        };
        let start = self.pos;
        self.tok.nl = nl;
        self.tok.start = start as u32;
        self.tok.escaped = false;
        self.tok.legacy = false;
        self.tok.lazy = false;
        let Some(&b) = self.src.get(start) else {
            self.tok.kind = T::Eof;
            self.tok.end = start as u32;
            return Ok(());
        };
        if TABLE[b as usize] & START != 0 {
            return self.name(start);
        }
        let next = self.byte(start + 1);
        let (kind, len) = match b {
            b'(' => (T::LParen, 1),
            b')' => (T::RParen, 1),
            b'{' => (T::LBrace, 1),
            b'}' => (T::RBrace, 1),
            b'[' => (T::LBrack, 1),
            b']' => (T::RBrack, 1),
            b';' => (T::Semi, 1),
            b',' => (T::Comma, 1),
            b':' => (T::Colon, 1),
            b'~' => (T::Tilde, 1),
            b'`' => (T::Backtick, 1),
            b'.' => {
                if next.is_ascii_digit() {
                    return self.number(start);
                }
                if next == b'.' && self.byte(start + 2) == b'.' {
                    (T::Ellipsis, 3)
                } else {
                    (T::Dot, 1)
                }
            }
            b'0'..=b'9' => return self.number(start),
            b'"' | b'\'' => return self.string(start),
            b'=' => match next {
                b'=' if self.byte(start + 2) == b'=' => (T::EqEqEq, 3),
                b'=' => (T::EqEq, 2),
                b'>' => (T::Arrow, 2),
                _ => (T::Assign, 1),
            },
            b'!' => match next {
                b'=' if self.byte(start + 2) == b'=' => (T::NotEqEq, 3),
                b'=' => (T::NotEq, 2),
                _ => (T::Not, 1),
            },
            b'&' => match next {
                b'&' if self.byte(start + 2) == b'=' => (T::AndAndAssign, 3),
                b'&' => (T::AndAnd, 2),
                b'=' => (T::AndAssign, 2),
                _ => (T::And, 1),
            },
            b'|' => match next {
                b'|' if self.byte(start + 2) == b'=' => (T::OrOrAssign, 3),
                b'|' => (T::OrOr, 2),
                b'=' => (T::OrAssign, 2),
                _ => (T::Or, 1),
            },
            b'?' => match next {
                b'?' if self.byte(start + 2) == b'=' => (T::NullishAssign, 3),
                b'?' => (T::Nullish, 2),
                b'.' if !self.byte(start + 2).is_ascii_digit() => (T::QuestionDot, 2),
                _ => (T::Question, 1),
            },
            b'+' => match next {
                b'+' => (T::Inc, 2),
                b'=' => (T::PlusAssign, 2),
                _ => (T::Plus, 1),
            },
            b'-' => match next {
                b'-' => (T::Dec, 2),
                b'=' => (T::MinusAssign, 2),
                _ => (T::Minus, 1),
            },
            b'*' => match next {
                b'*' if self.byte(start + 2) == b'=' => (T::StarStarAssign, 3),
                b'*' => (T::StarStar, 2),
                b'=' => (T::StarAssign, 2),
                _ => (T::Star, 1),
            },
            b'/' if next == b'=' => (T::SlashAssign, 2),
            b'/' => (T::Slash, 1),
            b'%' if next == b'=' => (T::PercentAssign, 2),
            b'%' => (T::Percent, 1),
            b'^' if next == b'=' => (T::XorAssign, 2),
            b'^' => (T::Xor, 1),
            b'<' => match next {
                b'<' if self.byte(start + 2) == b'=' => (T::ShlAssign, 3),
                b'<' => (T::Shl, 2),
                b'=' => (T::LtEq, 2),
                _ => (T::Lt, 1),
            },
            b'>' => match (next, self.byte(start + 2)) {
                (b'>', b'>') if self.byte(start + 3) == b'=' => (T::UShrAssign, 4),
                (b'>', b'>') => (T::UShr, 3),
                (b'>', b'=') => (T::ShrAssign, 3),
                (b'>', _) => (T::Shr, 2),
                (b'=', _) => (T::GtEq, 2),
                _ => (T::Gt, 1),
            },
            b'@' => (T::At, 1),
            b'#' => return self.private(start),
            _ => return self.slow_name(start, start, false),
        };
        self.pos = start + len;
        self.tok.kind = kind;
        self.tok.end = self.pos as u32;
        Ok(())
    }

    /// A name that starts with a plain letter, `$` or `_`.
    #[inline]
    fn name(&mut self, start: usize) -> R<()> {
        let mut key = 0_u64;
        let mut i = start;
        while let Some(&b) = self.src.get(i) {
            if TABLE[b as usize] & PART == 0 {
                if b == b'\\' || b >= 0x80 {
                    return self.slow_name(start, i, false);
                }
                break;
            }
            // Past eight bytes this keeps mixing the early ones in.
            key = ((key << 8) | u64::from(b)) ^ (key >> 56).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            i += 1;
        }
        self.pos = i;
        self.tok.end = i as u32;
        let atom = self.intern_cached(start, i, key);
        self.tok.atom = atom;
        self.tok.kind = if atom.0 <= Atom::WITH.0 {
            WORDS[atom.0 as usize]
        } else {
            T::Name
        };
        Ok(())
    }

    #[inline]
    fn intern_cached(&mut self, start: usize, end: usize, key: u64) -> Atom {
        let len = end - start;
        let slot = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 54) as usize;
        let c = self.parts.cache[slot];
        let text = &self.src[start..end];
        if c.key == key && c.turn == self.parts.turn && c.len as usize == len {
            let before = c.start as usize;
            if len <= 8 || &self.src[before..before + len] == text {
                return Atom(c.atom);
            }
        }
        let atom = self.atoms.intern_name(View::Latin1(text));
        self.parts.cache[slot] = Cached {
            key,
            start: start as u32,
            len: len as u32,
            atom: atom.0,
            turn: self.parts.turn,
        };
        atom
    }

    /// The property name after a `.`. While reading ahead nothing needs to
    /// know which one it is, and a third of all names in a bundle are these.
    /// The one exception matters to the function around it.
    pub fn next_member(&mut self) -> R<()> {
        let mut i = self.pos;
        if self.lazy && TABLE[self.byte(i) as usize] & START != 0 {
            while TABLE[self.byte(i) as usize] & PART != 0 {
                i += 1;
            }
            let after = self.byte(i);
            if after != b'\\' && after < 0x80 {
                self.prev_end = self.tok.end;
                self.tok.start = self.pos as u32;
                self.tok.end = i as u32;
                self.tok.kind = T::Name;
                self.tok.atom = match &self.src[self.pos..i] {
                    b"arguments" => Atom::ARGUMENTS,
                    _ => Atom::EMPTY,
                };
                self.tok.nl = false;
                self.tok.escaped = false;
                self.pos = i;
                return Ok(());
            }
        }
        self.next()
    }

    #[cold]
    fn private(&mut self, start: usize) -> R<()> {
        let b = self.byte(start + 1);
        if TABLE[b as usize] & START == 0 {
            if b == b'\\' || b >= 0x80 {
                return self.slow_name(start, start + 1, true);
            }
            return Err(failure("unexpected character '#'", start as u32));
        }
        let mut i = start + 1;
        while TABLE[self.byte(i) as usize] & PART != 0 {
            i += 1;
        }
        if self.byte(i) == b'\\' || self.byte(i) >= 0x80 {
            return self.slow_name(start, i, true);
        }
        self.tok.atom = self.atoms.intern_name(View::Latin1(&self.src[start..i]));
        self.tok.kind = T::Private;
        self.pos = i;
        self.tok.end = i as u32;
        Ok(())
    }

    /// Names with escapes or letters beyond ASCII. `from` is where the plain
    /// part ends.
    #[cold]
    #[inline(never)]
    fn slow_name(&mut self, start: usize, from: usize, private: bool) -> R<()> {
        let mut units = std::mem::take(&mut self.parts.units);
        units.clear();
        units.extend(self.src[start..from].iter().map(|&b| u16::from(b)));
        let first = start + usize::from(private);
        let mut i = from;
        while i < self.src.len() {
            let (cp, len) = if self.src[i] == b'\\' {
                if self.byte(i + 1) != b'u' {
                    return Err(failure("unexpected character '\\'", i as u32));
                }
                let Some((cp, end)) = self.unicode_escape(i + 2) else {
                    return Err(failure("this Unicode escape is not complete", i as u32));
                };
                self.tok.escaped = true;
                let fits = if i == first {
                    id_start(cp)
                } else {
                    id_part(cp)
                };
                if !fits {
                    return Err(failure(
                        "this escape does not stand for a letter of a name",
                        i as u32,
                    ));
                }
                (cp, end - i)
            } else {
                let (cp, len) = decode(self.src, i);
                let fits = if i == first {
                    id_start(cp)
                } else {
                    id_part(cp)
                };
                if !fits {
                    break;
                }
                (cp, len)
            };
            push_point(&mut units, cp);
            i += len;
        }
        if i == first {
            let (cp, _) = decode(self.src, i);
            let shown = char::from_u32(cp).unwrap_or('\u{FFFD}');
            return Err(failure(
                &format!("unexpected character '{}'", shown.escape_debug()),
                i as u32,
            ));
        }
        let atom = self.atoms.intern_name(View::Wide(&units));
        self.parts.units = units;
        self.tok.atom = atom;
        self.tok.kind = if private {
            T::Private
        } else if atom.0 <= Atom::WITH.0 && !(self.tok.escaped && WORDS[atom.0 as usize] != T::Name)
        {
            WORDS[atom.0 as usize]
        } else if atom.0 <= Atom::WITH.0 {
            T::EscapedWord
        } else {
            T::Name
        };
        self.pos = i;
        self.tok.end = i as u32;
        Ok(())
    }

    /// Reads after `\u`: four digits, or up to 10FFFF in braces.
    fn unicode_escape(&self, i: usize) -> Option<(u32, usize)> {
        let digit = |k: usize| char::from(self.byte(k)).to_digit(16);
        if self.byte(i) == b'{' {
            let mut k = i + 1;
            let mut cp = digit(k)?;
            k += 1;
            while let Some(d) = digit(k) {
                cp = cp * 16 + d;
                if cp > 0x10_FFFF {
                    return None;
                }
                k += 1;
            }
            return (self.byte(k) == b'}').then_some((cp, k + 1));
        }
        let mut cp = 0;
        for k in i..i + 4 {
            cp = cp * 16 + digit(k)?;
        }
        Some((cp, i + 4))
    }

    /// Reads after a `\` in a string or a template; `None` when what follows
    /// is no escape.
    fn escape(&self, i: usize) -> Option<(Escape, usize)> {
        let b = self.byte(i);
        let point = |cp: u8| Some((Escape::Point(u32::from(cp)), i + 1));
        match b {
            b'n' => point(b'\n'),
            b't' => point(b'\t'),
            b'r' => point(b'\r'),
            b'b' => point(8),
            b'f' => point(12),
            b'v' => point(11),
            b'\r' if self.byte(i + 1) == b'\n' => Some((Escape::Nothing, i + 2)),
            b'\r' | b'\n' => Some((Escape::Nothing, i + 1)),
            b'x' => {
                let digit = |k: usize| char::from(self.byte(k)).to_digit(16);
                Some((Escape::Point(digit(i + 1)? * 16 + digit(i + 2)?), i + 3))
            }
            b'u' => self
                .unicode_escape(i + 1)
                .map(|(cp, end)| (Escape::Point(cp), end)),
            b'0' if !self.byte(i + 1).is_ascii_digit() => point(0),
            b'0'..=b'7' => {
                let most = if b <= b'3' { 3 } else { 2 };
                let mut value = 0;
                let mut k = i;
                while k < i + most && (b'0'..=b'7').contains(&self.byte(k)) {
                    value = value * 8 + u32::from(self.byte(k) - b'0');
                    k += 1;
                }
                Some((Escape::Octal(value), k))
            }
            b'8' | b'9' => Some((Escape::Octal(u32::from(b)), i + 1)),
            0x80.. => {
                let (cp, len) = decode(self.src, i);
                if matches!(cp, 0x2028 | 0x2029) {
                    Some((Escape::Nothing, i + len))
                } else {
                    Some((Escape::Point(cp), i + len))
                }
            }
            _ => point(b),
        }
    }

    fn string(&mut self, start: usize) -> R<()> {
        self.tok.kind = T::Str;
        let quote = self.src[start];
        let mut i = start + 1;
        let mut plain = true;
        loop {
            while let Some(&b) = self.src.get(i) {
                if TABLE[b as usize] & STOP != 0 {
                    break;
                }
                i += 1;
            }
            match self.src.get(i) {
                Some(&b) if b == quote => break,
                Some(b'"' | b'\'') => i += 1,
                Some(b'\\') => {
                    plain = false;
                    match self.escape(i + 1) {
                        Some((escape, end)) if end <= self.src.len() => {
                            if matches!(escape, Escape::Octal(_)) {
                                self.tok.legacy = true;
                            }
                            i = end;
                        }
                        _ => return Err(failure("this escape is not complete", i as u32)),
                    }
                }
                Some(0x80..) => {
                    plain = false;
                    i += 1;
                }
                _ => return Err(failure("this string is never closed", start as u32)),
            }
        }
        self.pos = i + 1;
        self.tok.end = self.pos as u32;
        if self.lazy {
            self.tok.lazy = true;
            self.tok.atom = Atom::EMPTY;
        } else if plain {
            self.tok.atom = self.atoms.intern(View::Latin1(&self.src[start + 1..i]));
        } else {
            self.tok.atom = self.string_value(start + 1, i);
        }
        Ok(())
    }

    fn string_value(&mut self, mut i: usize, end: usize) -> Atom {
        let mut units = std::mem::take(&mut self.parts.units);
        units.clear();
        while i < end {
            if self.src[i] == b'\\' {
                let Some((escape, next)) = self.escape(i + 1) else {
                    break;
                };
                if let Escape::Point(cp) | Escape::Octal(cp) = escape {
                    push_point(&mut units, cp);
                }
                i = next;
            } else if self.src[i].is_ascii() {
                units.push(self.src[i] as u16);
                i += 1;
            } else {
                let (cp, len) = decode(self.src, i);
                push_point(&mut units, cp);
                i += len;
            }
        }
        let atom = self.atoms.intern(View::Wide(&units));
        self.parts.units = units;
        atom
    }

    /// Computes the literal in `tok` that was only checked when it was read.
    pub fn evaluate(&mut self) -> R<()> {
        if !self.tok.lazy {
            return Ok(());
        }
        let (tok, pos, lazy) = (self.tok, self.pos, self.lazy);
        self.lazy = false;
        self.tok.lazy = false;
        match tok.kind {
            T::Str => self.string(tok.start as usize)?,
            _ => self.number(tok.start as usize)?,
        }
        self.lazy = lazy;
        self.pos = pos;
        Ok(())
    }

    /// Steps over digits of a radix with single `_` between them.
    fn digits(&self, mut i: usize, radix: u32) -> R<usize> {
        let digit = |k: usize| char::from(self.byte(k)).is_digit(radix);
        if !digit(i) {
            return Err(failure("a digit is missing here", i as u32));
        }
        loop {
            while digit(i) {
                i += 1;
            }
            if self.byte(i) != b'_' {
                return Ok(i);
            }
            if !digit(i + 1) {
                return Err(failure("'_' may only stand between two digits", i as u32));
            }
            i += 1;
        }
    }

    fn number(&mut self, start: usize) -> R<()> {
        self.tok.kind = T::Num;
        self.tok.lazy = self.lazy;
        let first = self.byte(start);
        let mut i = start;
        let mut whole = true;
        let mut old = false;
        if first == b'0' {
            let bits = match self.byte(start + 1) {
                b'x' | b'X' => 4,
                b'o' | b'O' => 3,
                b'b' | b'B' => 1,
                _ => 0,
            };
            if bits != 0 {
                i = self.digits(start + 2, 1 << bits)?;
                if self.byte(i) == b'n' {
                    return self.big(start, i);
                }
                self.number_end(i)?;
                if !self.lazy {
                    self.tok.num = power_of_two_radix(&self.src[start + 2..i], bits);
                }
                return Ok(());
            }
            if self.byte(start + 1).is_ascii_digit() || self.byte(start + 1) == b'_' {
                // 017 is octal; 018 is decimal all the same.
                self.tok.legacy = true;
                old = true;
                i = start;
                while self.byte(i).is_ascii_digit() {
                    i += 1;
                }
                if self.byte(i) == b'_' {
                    return Err(failure(
                        "'_' may not be used in a number that starts with 0",
                        i as u32,
                    ));
                }
                if self.src[start..i].iter().all(|&b| b < b'8') {
                    self.number_end(i)?;
                    self.tok.num = power_of_two_radix(&self.src[start..i], 3);
                    return Ok(());
                }
            } else {
                i = start + 1;
            }
        } else if first != b'.' {
            i = self.digits(start, 10)?;
        }
        if !old && self.byte(i) == b'n' {
            return self.big(start, i);
        }
        if self.byte(i) == b'.' {
            whole = false;
            i += 1;
            if self.byte(i).is_ascii_digit() {
                i = self.digits(i, 10)?;
            }
        }
        if matches!(self.byte(i), b'e' | b'E') {
            whole = false;
            i += 1;
            if matches!(self.byte(i), b'+' | b'-') {
                i += 1;
            }
            i = self.digits(i, 10)?;
        }
        self.number_end(i)?;
        if self.lazy {
            return Ok(());
        }
        let text = &self.src[start..i];
        self.tok.num = if whole && text.len() <= 15 {
            let digits = text.iter().filter(|&&b| b != b'_');
            digits.fold(0_u64, |n, &b| n * 10 + u64::from(b - b'0')) as f64
        } else {
            let clean: String = text
                .iter()
                .filter(|&&b| b != b'_')
                .map(|&b| char::from(b))
                .collect();
            clean.parse().unwrap_or(f64::NAN)
        };
        Ok(())
    }

    fn big(&mut self, start: usize, end: usize) -> R<()> {
        self.number_end(end + 1)?;
        self.tok.kind = T::BigInt;
        if self.lazy {
            self.tok.atom = Atom::EMPTY;
            return Ok(());
        }
        let mut text: Vec<u8> = self.src[start..end]
            .iter()
            .copied()
            .filter(|&b| b != b'_')
            .collect();
        if text.len() > 1 && text[1].is_ascii_uppercase() {
            text[1] = text[1].to_ascii_lowercase();
        }
        self.tok.atom = self.atoms.intern(View::Latin1(&text));
        Ok(())
    }

    /// A number may not run into a name or another digit.
    fn number_end(&mut self, i: usize) -> R<()> {
        let b = self.byte(i);
        let bad = if b < 0x80 {
            TABLE[b as usize] & PART != 0 || b == b'\\'
        } else {
            id_start(decode(self.src, i).0)
        };
        if bad {
            return Err(failure("a name may not follow a number directly", i as u32));
        }
        self.pos = i;
        self.tok.end = i as u32;
        Ok(())
    }

    /// Reads a regular expression whose first `/` is the current token.
    /// Returns the byte ranges of the pattern and the flags, and leaves the
    /// position after it; `next` has to follow.
    pub fn regex(&mut self) -> R<(usize, usize, usize)> {
        let start = self.tok.start as usize;
        let mut i = start + 1;
        let mut in_class = false;
        loop {
            match self.byte(i) {
                b'/' if !in_class => break,
                b'[' => in_class = true,
                b']' => in_class = false,
                b'\\' => {
                    i += 1;
                    if self.line_ends_at(i) {
                        return Err(failure(
                            "this regular expression is never closed",
                            start as u32,
                        ));
                    }
                }
                _ if self.line_ends_at(i) => {
                    return Err(failure(
                        "this regular expression is never closed",
                        start as u32,
                    ));
                }
                _ => {}
            }
            i += decode(self.src, i).1;
        }
        let pattern_end = i;
        i += 1;
        while i < self.src.len() {
            let (cp, len) = decode(self.src, i);
            if cp == u32::from(b'\\') {
                return Err(failure(
                    "a regular expression's flags may not hold escapes",
                    i as u32,
                ));
            }
            if !id_part(cp) {
                break;
            }
            i += len;
        }
        self.pos = i;
        self.tok.end = i as u32;
        Ok((start + 1, pattern_end, i))
    }

    fn line_ends_at(&self, i: usize) -> bool {
        match self.src.get(i) {
            None | Some(b'\n' | b'\r') => true,
            Some(0xE2) => matches!(decode(self.src, i).0, 0x2028 | 0x2029),
            _ => false,
        }
    }

    /// Any stretch of source as units, in the reused buffer.
    pub fn units_of(&mut self, start: usize, end: usize) -> Vec<u16> {
        let mut units = std::mem::take(&mut self.parts.units);
        units.clear();
        let mut i = start;
        while i < end {
            let (cp, len) = decode(self.src, i);
            push_point(&mut units, cp);
            i += len;
        }
        units
    }

    /// The characters of a template from `pos` to the next `${` or the closing
    /// backtick: cooked, raw, and whether it was the last piece. A bad escape
    /// leaves `cooked` at [`Atom::NONE`] and its place in the last field.
    pub fn template(&mut self) -> R<(Atom, Atom, bool, Option<u32>)> {
        let start = self.pos;
        let mut i = start;
        let mut plain = true;
        let mut bad = None;
        let last = loop {
            match self.src.get(i) {
                None => return Err(failure("this template is never closed", self.tok.start)),
                Some(b'`') => break true,
                Some(b'$') if self.byte(i + 1) == b'{' => break false,
                Some(b'\\') => {
                    plain = false;
                    match self.escape(i + 1) {
                        Some((Escape::Octal(_), _)) | None => {
                            bad = bad.or(Some(i as u32));
                            // Whatever stands here, it is text; a backtick or
                            // backslash after the `\` is still escaped.
                            i += 2;
                        }
                        Some((_, end)) => i = end,
                    }
                }
                Some(b'\r' | 0x80..) => {
                    plain = false;
                    i += 1;
                }
                _ => i += 1,
            }
        };
        self.pos = if last { i + 1 } else { i + 2 };
        self.tok.end = self.pos as u32;
        if self.lazy {
            return Ok((Atom::EMPTY, Atom::EMPTY, last, bad));
        }
        if plain {
            let atom = self.atoms.intern(View::Latin1(&self.src[start..i]));
            return Ok((atom, atom, last, None));
        }
        let mut cooked = std::mem::take(&mut self.parts.units);
        let mut raw = std::mem::take(&mut self.parts.raw);
        cooked.clear();
        raw.clear();
        let mut k = start;
        while k < i {
            let b = self.src[k];
            if b == b'\\' && bad.is_none() {
                if let Some((escape, end)) = self.escape(k + 1) {
                    if let Escape::Point(cp) = escape {
                        push_point(&mut cooked, cp);
                    }
                    // A line continuation keeps its line end in the raw form,
                    // written as a single line feed.
                    while k < end {
                        k = self.raw_point(k, &mut raw);
                    }
                    continue;
                }
            }
            let at = raw.len();
            k = self.raw_point(k, &mut raw);
            cooked.extend_from_slice(&raw[at..]);
        }
        let raw_atom = self.atoms.intern(View::Wide(&raw));
        let cooked_atom = if bad.is_some() {
            Atom::NONE
        } else {
            self.atoms.intern(View::Wide(&cooked))
        };
        self.parts.units = cooked;
        self.parts.raw = raw;
        Ok((cooked_atom, raw_atom, last, bad))
    }

    fn raw_point(&self, k: usize, raw: &mut Vec<u16>) -> usize {
        if self.src[k] == b'\r' {
            raw.push(10);
            return if self.byte(k + 1) == b'\n' {
                k + 2
            } else {
                k + 1
            };
        }
        let (cp, len) = decode(self.src, k);
        push_point(raw, cp);
        k + len
    }

    /// Looks one token ahead.
    pub fn peek(&mut self) -> R<Token> {
        let (tok, pos, prev) = (self.tok, self.pos, self.prev_end);
        self.next()?;
        let next = self.tok;
        (self.tok, self.pos, self.prev_end) = (tok, pos, prev);
        Ok(next)
    }

    /// Whether the next token starts with these one or two bytes, looking at
    /// the bytes alone when no comment is in the way.
    #[inline]
    pub fn next_is(&mut self, text: &[u8], kind: T) -> R<bool> {
        let mut i = self.tok.end as usize;
        while matches!(self.byte(i), b' ' | b'\n' | b'\t' | b'\r') {
            i += 1;
        }
        let b = self.byte(i);
        // A comment, a rare kind of space, or on a new line perhaps `-->`.
        let unsure = b == b'/'
            || b >= 0x80
            || b == b'<' && self.byte(i + 1) == b'!'
            || b == b'-' && i != self.tok.end as usize;
        if unsure {
            return Ok(self.peek()?.kind == kind);
        }
        Ok(self.src[i.min(self.src.len())..].starts_with(text))
    }
}

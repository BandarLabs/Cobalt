//! Makes programs to try the engine with. All of them follow from a number, so
//! a finding can be made again without having been kept.

use std::fmt::Write;

/// A plain generator of numbers, good enough to pick things with.
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Dice {
        Dice(seed)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// A number below `n`, which is not 0.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn pick<'a, T: ?Sized>(&mut self, list: &[&'a T]) -> &'a T {
        list[self.below(list.len())]
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

const NUMBERS: &[&str] = &[
    "0",
    "-0",
    "NaN",
    "1",
    "-1",
    "Infinity",
    "-Infinity",
    "0.5",
    "255",
    "256",
    "65535",
    "65536",
    "1073741823",
    "1073741824",
    "2147483647",
    "2147483648",
    "-2147483648",
    "-2147483649",
    "4294967294",
    "4294967295",
    "4294967296",
    "536870888",
    "9007199254740991",
    "9007199254740992",
    "-9007199254740991",
    "1e21",
    "1e308",
    "5e-324",
    "8.64e15",
    "0n",
    "-1n",
    "9223372036854775808n",
    "(1n << 200n)",
];
const NAMES: &[&str] = &[
    "0",
    "5",
    "4294967295",
    "4294967294",
    "2147483648",
    "1.5",
    "5n",
    "'0'",
    "'x y'",
    "''",
    "[Symbol.iterator]",
    "[Symbol.toPrimitive]",
    "[Symbol.species]",
    "[Symbol.hasInstance]",
    "[Symbol.unscopables]",
    "[Symbol.asyncIterator]",
    "[-1]",
    "[2 ** 31]",
    "constructor",
    "prototype",
    "__proto__",
    "length",
    "name",
    "arguments",
    "caller",
    "then",
    "#p",
    "valueOf",
    "toString",
];
const OPERATORS: &[&str] = &[
    "+",
    "-",
    "*",
    "/",
    "%",
    "**",
    "&",
    "|",
    "^",
    "<<",
    ">>",
    ">>>",
    "&&",
    "||",
    "??",
    "==",
    "!=",
    "===",
    "!==",
    "<",
    ">",
    "<=",
    ">=",
    "in",
    "instanceof",
    ",",
];
const ASSIGNS: &[&str] = &[
    "=", "+=", "-=", "*=", "/=", "%=", "**=", "&=", "|=", "^=", "<<=", ">>=", ">>>=", "&&=", "||=",
    "??=",
];
/// Statements that change what the code around them relies on.
const SHOCKS: &[&str] = &[
    "$262.gc();",
    "arguments.length = 0;",
    "this.length = 4294967295;",
    "Array.prototype[0] = 7;",
    "Array.prototype[Symbol.iterator] = function* () { yield 1; $262.gc() };",
    "Object.prototype.x = 1;",
    "Object.prototype.get = () => 1;",
    "Object.setPrototypeOf(Array.prototype, null);",
    "Object.setPrototypeOf(Object.prototype, null);",
    "Array.prototype.push = 5;",
    "Promise.resolve = null;",
    "RegExp.prototype.exec = () => ({ length: 4294967295, index: -1 });",
    "delete Array.prototype[Symbol.iterator];",
    "eval('var a = 1, arguments = 2');",
    "Function.prototype.call = 1;",
    "Function.prototype.apply = function () { return [] };",
    "Object.defineProperty(Object.prototype, 'constructor', { get() { return this } });",
    "Object.freeze(Object.prototype);",
    "Object.defineProperty(Object.prototype, 'then', { get() { throw 1 } });",
    "debugger;",
];

// ---- Changing programs there are ----

/// Cuts a program into words, each with the space and comments after it.
pub fn words(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let is_name = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80;
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let from = i;
        let c = b[i];
        i += 1;
        if is_name(c) || c == b'#' {
            while i < b.len() && (is_name(b[i]) || c.is_ascii_digit() && b[i] == b'.') {
                i += 1;
            }
        } else if c == b'"' || c == b'\'' {
            while i < b.len() && b[i] != c && b[i] != b'\n' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
        } else if b"+-*/%=<>&|^!?".contains(&c) {
            while i < b.len() && i < from + 4 && b"=<>&|*?+-".contains(&b[i]) {
                i += 1;
            }
        }
        i = i.min(b.len());
        loop {
            let rest = &b[i..];
            if rest.first().is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            } else if rest.starts_with(b"//") {
                i += rest.iter().position(|&c| c == b'\n').unwrap_or(rest.len());
            } else if rest.starts_with(b"/*") {
                let end = rest.windows(2).skip(2).position(|w| w == b"*/");
                i += end.map_or(rest.len(), |at| at + 4);
            } else {
                break;
            }
        }
        while !text.is_char_boundary(i) {
            i += 1;
        }
        out.push(text[from..i].to_owned());
    }
    out
}
fn is_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$')
}
fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
}
/// The end of the bracket that opens at `from`.
fn closing(words: &[String], from: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (i, w) in words.iter().enumerate().skip(from) {
        match w.as_bytes()[0] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}
/// A place from which a statement may start.
fn boundary(dice: &mut Dice, words: &[String]) -> usize {
    let from = dice.below(words.len());
    let near = words[from..]
        .iter()
        .position(|w| w.starts_with([';', '}', '{']));
    near.map_or(0, |n| from + n + 1)
}
fn found(dice: &mut Dice, words: &[String], want: impl Fn(&str) -> bool) -> Option<usize> {
    let from = dice.below(words.len());
    (from..words.len())
        .chain(0..from)
        .find(|&i| want(&words[i]))
}

pub fn changed(dice: &mut Dice, text: &str, other: &str) -> String {
    let mut words = words(text);
    let other = self::words(other);
    if words.is_empty() || other.is_empty() {
        return text.to_owned();
    }
    for _ in 0..1 + dice.below(5) {
        if words.is_empty() {
            break;
        }
        change(dice, &mut words, &other);
    }
    words.concat()
}
fn change(dice: &mut Dice, words: &mut Vec<String>, other: &[String]) {
    let n = words.len();
    let at = dice.below(n);
    let end = (at + 1 + dice.below(8)).min(n);
    match dice.below(16) {
        0 => drop(words.drain(at..end)),
        1 => {
            let piece = words[at..end].concat();
            words.insert(at, piece.repeat(1 + dice.below(4)));
        }
        2 => words.swap(at, end - 1),
        3 | 4 => {
            if let Some(i) = found(dice, words, is_number) {
                words[i] = format!("{} ", dice.pick(NUMBERS));
            }
        }
        5 => {
            let to = found(dice, words, is_name).map(|i| words[i].clone());
            if let (Some(to), Some(i)) = (to, found(dice, words, is_name)) {
                words[i] = to;
            }
        }
        6 | 7 => {
            // The name of a member, after a dot or before its brackets.
            let from = dice.below(n);
            let place = (from..n.saturating_sub(1)).find(|&i| {
                is_name(&words[i + 1]) && words[i].starts_with(['.', '{', '}', ';', ','])
            });
            if let Some(i) = place {
                let name = dice.pick(NAMES);
                if words[i].starts_with('.') {
                    if name.starts_with('[') {
                        words[i].clear();
                    } else if !is_name(name) {
                        words[i] = "[".into();
                        words[i + 1] = format!("{name}] ");
                        return;
                    }
                }
                words[i + 1] = format!("{name} ");
                words.retain(|w| !w.is_empty());
            }
        }
        8 | 9 => {
            // A bracket and all in it, from here or from the other program.
            let opens = |w: &str| w.starts_with(['(', '[', '{']);
            let Some(i) = found(dice, words, opens) else {
                return;
            };
            let Some(end) = closing(words, i) else {
                return;
            };
            let from = if dice.one_in(3) { &words[..] } else { other };
            let first = words[i].as_bytes()[0];
            let same = |w: &str| w.as_bytes()[0] == first;
            let Some(j) = found(dice, from, same) else {
                return;
            };
            let Some(until) = closing(from, j).filter(|&e| e - j < 400) else {
                return;
            };
            let piece = from[j..until].to_vec();
            words.splice(i..end, piece);
        }
        10 => {
            let from = boundary(dice, other);
            let until = (from + 1 + dice.below(40)).min(other.len());
            let i = boundary(dice, words);
            let piece = other[from.min(until)..until].to_vec();
            words.splice(i..i, piece);
        }
        11 => {
            let is = |w: &str| OPERATORS.contains(&w.trim());
            if let Some(i) = found(dice, words, is) {
                words[i] = format!("{} ", dice.pick(OPERATORS));
            }
        }
        12 | 13 => {
            let i = boundary(dice, words);
            words.insert(i, format!("{} ", dice.pick(SHOCKS)));
        }
        14 => {
            let before = [
                "async ",
                "*",
                "await ",
                "yield ",
                "yield* ",
                "static ",
                "get ",
                "set ",
                "accessor ",
                "using ",
                "new ",
                "delete ",
                "typeof ",
                "void ",
                "...",
                "@a ",
                "super.",
                "let ",
                "const ",
                "a: ",
                "?.",
                "function ",
                "class ",
            ];
            if let Some(i) = found(dice, words, is_name) {
                words.insert(i, dice.pick(&before).to_owned());
            }
        }
        _ => {
            let (open, close) =
                [("(", ")"), ("[", "]"), ("{", "}"), ("(() => ", ")")][dice.below(4)];
            let times = [1, 2, 60, 600][dice.below(4)];
            words.insert(end, close.repeat(times));
            words.insert(at, open.repeat(times));
        }
    }
}

// ---- Programs by the grammar ----

struct Writer<'a> {
    dice: &'a mut Dice,
    out: String,
    /// How much more may be written before only short things are.
    room: usize,
}

pub fn written(dice: &mut Dice) -> String {
    let mut w = Writer {
        dice,
        out: String::new(),
        room: 1500,
    };
    if w.dice.one_in(4) {
        w.out.push_str("'use strict';\n");
    }
    w.out.push_str(
        "var a = [1, 2.5, 'x', , {}], b = { x: 1, get y() { return a }, 0: 2 }, c = 7, \
         d = function (p) { return p }, e = 'text', f = new Map([[1, 2]]);\n",
    );
    for _ in 0..3 + w.dice.below(8) {
        w.statement(4);
        w.out.push('\n');
    }
    w.out
}

impl Writer<'_> {
    fn put(&mut self, text: &str) {
        self.room = self.room.saturating_sub(1);
        self.out.push_str(text);
    }
    fn name(&mut self) {
        let name = self.dice.pick(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        self.put(name);
    }
    fn member(&mut self) {
        match self.dice.below(3) {
            0 => {
                let name = self.dice.pick(NAMES);
                self.put(name);
            }
            1 => self.name(),
            _ => {
                self.put("[");
                self.short();
                self.put("]");
            }
        }
    }
    fn block(&mut self, depth: usize) {
        self.put("{ ");
        for _ in 0..self.dice.below(4) {
            self.statement(depth);
            self.put(" ");
        }
        self.put("}");
    }
    fn short(&mut self) {
        match self.dice.below(4) {
            0 => {
                let n = self.dice.pick(NUMBERS);
                self.put(n);
            }
            1 => {
                let v = self.dice.pick(&[
                    "this",
                    "null",
                    "undefined",
                    "'x'",
                    "''",
                    "[]",
                    "{}.x",
                    "arguments",
                    "new.target",
                    "super.x",
                    "/(a)|b/gy",
                    "`t`",
                    "Symbol.iterator",
                    "import.meta",
                    "$262.gc()",
                    "Object.prototype",
                ]);
                self.put(v);
            }
            _ => self.name(),
        }
    }
    fn list(&mut self, depth: usize) {
        for _ in 0..self.dice.below(4) {
            if self.dice.one_in(6) {
                self.put("...");
            }
            self.expression(depth);
            self.put(", ");
        }
    }
    fn expression(&mut self, depth: usize) {
        if depth == 0 || self.room == 0 {
            return self.short();
        }
        let d = depth - 1;
        match self.dice.below(27) {
            0..=2 => self.short(),
            3..=5 => {
                self.put("(");
                self.expression(d);
                let op = self.dice.pick(OPERATORS);
                self.put(&format!(" {op} "));
                self.expression(d);
                self.put(")");
            }
            6 => {
                let op = self.dice.pick(&[
                    "-", "+", "!", "~", "typeof ", "void ", "delete ", "await ", "yield ",
                    "yield* ",
                ]);
                self.put("(");
                self.put(op);
                self.expression(d);
                self.put(")");
            }
            7 => {
                self.put("(");
                self.target(d);
                let op = self.dice.pick(ASSIGNS);
                self.put(&format!(" {op} "));
                self.expression(d);
                self.put(")");
            }
            8 => {
                self.put("(");
                self.pattern(d);
                self.put(" = ");
                self.expression(d);
                self.put(")");
            }
            9 => {
                self.expression(d);
                let open = self.dice.pick(&["?.(", "(", "("]);
                self.put(open);
                self.list(d);
                self.put(")");
            }
            10 => {
                self.put("new ");
                self.name();
                self.put("(");
                self.list(d);
                self.put(")");
            }
            11 | 12 => {
                self.put("(");
                self.expression(d);
                self.put(")");
                if self.dice.one_in(5) {
                    self.put("?.");
                }
                self.put("[");
                self.expression(d);
                self.put("]");
            }
            13 => {
                let (a, b) = [("++", ""), ("--", ""), ("", "++"), ("", "--")][self.dice.below(4)];
                self.put(a);
                self.target(d);
                self.put(b);
            }
            14 => {
                self.put("[");
                self.list(d);
                self.put("]");
            }
            15 | 16 => {
                self.put("({ ");
                for _ in 0..self.dice.below(4) {
                    match self.dice.below(3) {
                        0 => self.method(d),
                        1 => {
                            self.put("...");
                            self.expression(d);
                        }
                        _ => {
                            self.member();
                            self.put(": ");
                            self.expression(d);
                        }
                    }
                    self.put(", ");
                }
                self.put("})");
            }
            17 | 18 => {
                self.put("(");
                self.function(d);
                self.put(")");
            }
            19 => {
                self.put("(");
                if self.dice.one_in(3) {
                    self.put("async ");
                }
                self.parameters(d);
                self.put(" => ");
                if self.dice.one_in(2) {
                    self.block(d);
                } else {
                    self.expression(d);
                }
                self.put(")");
            }
            20 => {
                self.put("(");
                self.class(d);
                self.put(")");
            }
            21 => {
                self.put("(");
                self.expression(d);
                self.put(" ? ");
                self.expression(d);
                self.put(" : ");
                self.expression(d);
                self.put(")");
            }
            22 => {
                self.name();
                self.put("`x${");
                self.expression(d);
                self.put("}\\u{41}`");
            }
            23 => {
                self.put("eval('");
                let from = self.out.len();
                self.statement(d);
                let inner = self.out.split_off(from);
                self.out
                    .push_str(&inner.replace('\\', "\\\\").replace('\'', "\\'"));
                self.put("')");
            }
            24 => {
                self.put("Array.from({ length: ");
                self.short();
                self.put(" }, ");
                self.expression(d);
                self.put(")");
            }
            25 => {
                self.expression(d);
                self.put(".");
                self.name();
            }
            _ => {
                self.put("Reflect.construct(");
                self.expression(d);
                self.put(", [");
                self.list(d);
                self.put("])");
            }
        }
    }
    fn target(&mut self, depth: usize) {
        match self.dice.below(4) {
            0 => {
                self.name();
                self.put("[");
                self.expression(depth);
                self.put("]");
            }
            1 => {
                self.name();
                self.put(".");
                self.name();
            }
            _ => self.name(),
        }
    }
    fn pattern(&mut self, depth: usize) {
        if depth == 0 || self.dice.one_in(3) {
            return self.name();
        }
        let d = depth - 1;
        let list = self.dice.one_in(2);
        self.put(if list { "[" } else { "{" });
        for _ in 0..self.dice.below(4) {
            if !list {
                self.member();
                self.put(": ");
            } else if self.dice.one_in(5) {
                self.put(", ");
            }
            self.pattern(d);
            if self.dice.one_in(3) {
                self.put(" = ");
                self.expression(d);
            }
            self.put(", ");
        }
        if self.dice.one_in(4) {
            self.put("...");
            self.name();
        }
        self.put(if list { "]" } else { "}" });
    }
    fn parameters(&mut self, depth: usize) {
        self.put("(");
        for _ in 0..self.dice.below(4) {
            self.pattern(depth.min(1));
            if self.dice.one_in(4) {
                self.put(" = ");
                self.expression(depth.min(1));
            }
            self.put(", ");
        }
        if self.dice.one_in(4) {
            self.put("...");
            self.pattern(depth.min(1));
        }
        self.put(")");
    }
    fn function(&mut self, depth: usize) {
        let kind = self.dice.pick(&[
            "function ",
            "function ",
            "async function ",
            "function* ",
            "async function* ",
        ]);
        self.put(kind);
        self.name();
        self.parameters(depth);
        self.block(depth);
    }
    fn method(&mut self, depth: usize) {
        let kind = self
            .dice
            .pick(&["", "", "get ", "set ", "async ", "*", "async *"]);
        self.put(kind);
        self.member();
        match kind {
            "get " => self.put("()"),
            "set " => {
                self.put("(");
                self.pattern(depth.min(1));
                self.put(")");
            }
            _ => self.parameters(depth),
        }
        self.block(depth);
    }
    fn class(&mut self, depth: usize) {
        if self.dice.one_in(6) {
            self.put("@d ");
        }
        self.put("class ");
        self.name();
        if self.dice.one_in(3) {
            self.put(" extends ");
            self.put("(");
            self.expression(depth);
            self.put(")");
        }
        self.put(" { ");
        let depth = depth.saturating_sub(1);
        for _ in 0..self.dice.below(6) {
            if self.dice.one_in(6) {
                self.put("@d ");
            }
            if self.dice.one_in(3) {
                self.put("static ");
            }
            match self.dice.below(6) {
                0 => {
                    self.member();
                    self.put(" = ");
                    self.expression(depth);
                }
                1 => {
                    self.put("accessor ");
                    self.member();
                    self.put(" = ");
                    self.expression(depth);
                }
                2 => {
                    self.put("static ");
                    self.block(depth);
                }
                3 => {
                    self.put("constructor");
                    self.parameters(depth);
                    self.put("{ super(");
                    self.list(depth.min(1));
                    self.put("); }");
                }
                _ => self.method(depth),
            }
            self.put("; ");
        }
        self.put("}");
    }
    fn statement(&mut self, depth: usize) {
        if depth == 0 || self.room == 0 {
            self.short();
            return self.put(";");
        }
        let d = depth - 1;
        match self.dice.below(24) {
            0..=2 => {
                let kind = self.dice.pick(&["var ", "let ", "const "]);
                self.put(kind);
                self.pattern(d);
                self.put(" = ");
                self.expression(d);
                self.put(";");
            }
            3 => {
                self.put("if (");
                self.expression(d);
                self.put(") ");
                self.block(d);
                if self.dice.one_in(2) {
                    self.put(" else ");
                    self.statement(d);
                }
            }
            4 | 5 => {
                self.put("for (let i = 0; i < 9; i++) ");
                self.block(d);
            }
            6 | 7 => {
                let head = self
                    .dice
                    .pick(&["for (var ", "for (let ", "for (const ", "for ("]);
                self.put(head);
                self.pattern(d.min(2));
                let word = self.dice.pick(&[" of ", " of ", " in "]);
                self.put(word);
                self.expression(d);
                self.put(") ");
                self.block(d);
            }
            8 => {
                self.put("while (");
                self.expression(d);
                self.put(") { ");
                self.statement(d);
                self.put(" break }");
            }
            9 | 10 => {
                self.put("try ");
                self.block(d);
                self.put(" catch ");
                if self.dice.one_in(2) {
                    self.put("(");
                    self.pattern(d.min(1));
                    self.put(") ");
                }
                self.block(d);
                if self.dice.one_in(3) {
                    self.put(" finally ");
                    self.block(d);
                }
            }
            11 => {
                self.put("switch (");
                self.expression(d);
                self.put(") { ");
                for _ in 0..self.dice.below(4) {
                    self.put("case ");
                    self.expression(d);
                    self.put(": ");
                    self.statement(d);
                    self.put(" ");
                }
                self.put("default: ");
                self.statement(d);
                self.put("}");
            }
            12 => {
                let word = self.dice.pick(&["return ", "throw ", "yield ", "await "]);
                self.put(word);
                self.expression(d);
                self.put(";");
            }
            13 => {
                let word = self
                    .dice
                    .pick(&["break", "continue", "break l", "continue l"]);
                self.put(word);
                self.put(";");
            }
            14 => {
                self.put("l: ");
                self.statement(d);
            }
            15 => {
                self.put("with (");
                self.expression(d);
                self.put(") ");
                self.block(d);
            }
            16 | 17 => self.function(d),
            18 => self.class(d),
            19 => {
                let word = self.dice.pick(&["using ", "await using "]);
                self.put("{ ");
                self.put(word);
                self.name();
                self.put(" = ");
                self.expression(d);
                self.put("; ");
                self.statement(d);
                self.put(" }");
            }
            20 => {
                let shock = self.dice.pick(SHOCKS);
                self.put(shock);
            }
            21 => self.block(d),
            _ => {
                self.put("try { (");
                self.expression(d);
                self.put(") } catch {}");
            }
        }
    }
}

// ---- Calls of everything there is ----

/// Finds a way to every function of the engine, as a list of expressions.
pub const FUNCTIONS: &str = r#"
(() => {
  const P = Object.getPrototypeOf, seen = new Set, out = [];
  const all = [['globalThis', globalThis]];
  const add = (path, v) => {
    if ((typeof v !== 'object' && typeof v !== 'function') || v === null || seen.has(v)) return;
    seen.add(v);
    all.push([path, v]);
  };
  for (const text of ["[][Symbol.iterator]()", "new Map().entries()", "new Set().values()",
    "'a'[Symbol.iterator]()", "'a'.matchAll(/a/g)", "(function* () {})()", "(async function* () {})()",
    "(async () => {})", "Iterator.from({ next() {} })", "[].values().map(x => x)",
    "new Intl.Segmenter().segment('a')", "new Intl.Segmenter().segment('a')[Symbol.iterator]()",
    "Iterator.concat([])", "Iterator.zip([])"]) {
    try { add(text, (0, eval)(text)) } catch {}
  }
  for (let i = 0; i < all.length; i++) {
    const [path, o] = all[i];
    if (typeof o === 'function') out.push(path);
    add(`P(${path})`, P(o));
    for (const k of Reflect.ownKeys(o)) {
      if (k === 'agent' || k === 'IsHTMLDDA') continue;
      const name = typeof k === 'symbol' ? k.description.replace(/^Symbol\./, 'Symbol.') : JSON.stringify(k);
      const d = Object.getOwnPropertyDescriptor(o, k);
      const at = `${path}[${name}]`;
      if (d.get) { add(`G(${path}, ${name}).get`, d.get); add(`G(${path}, ${name}).set`, d.set) }
      else add(at, d.value);
    }
  }
  return out.join('\n');
})()
"#;

/// Things to call functions on and with. `mess` changes them in the middle.
const THINGS: &str = r#"
const P = Object.getPrototypeOf, G = Object.getOwnPropertyDescriptor;
var turn = 0, buffer = new ArrayBuffer(64, { maxByteLength: 256 }), plain = new ArrayBuffer(16);
var shared = new SharedArrayBuffer(16, { maxByteLength: 64 });
var bytes = new Uint8Array(buffer), tail = new Float64Array(buffer, 8), words = new BigInt64Array(plain);
var list = [5, 3, , 'x', { a: 1 }, -0, 2.5, [1, [2, [3]]]], doubles = [1.5, 2.5, NaN], ints = [3, 2, 1, 9, 8];
var map = new Map([[1, 2], ['a', {}]]), set = new Set([1, 'b', {}]), weak = new WeakMap, view = new DataView(buffer);
var date = new Date(0), pattern = /(?<n>a)|b*/dgy, text = 'abc\u{1F600}\u0130 a-b', long = 'xy'.repeat(5000);
var object = { x: 1, y: { z: 2 }, get g() { mess(); return 1 }, 0: 'a', length: 3 };
var many = {}; for (let i = 0; i < 70; i++) many['k' + i] = i;
var revoked = Proxy.revocable({}, {}); revoked.revoke(); revoked = revoked.proxy;
var proxy = new Proxy(list, { get(t, k, r) { mess(); return Reflect.get(t, k, r) }, has(t, k) { mess(); return k in t },
  deleteProperty(t, k) { mess(); return delete t[k] } });
var bound = list.at.bind(list, 1), walk = [1, 2, 3].values(), gen = (function* () { yield 1; mess(); yield 2 })();
function mess() {
  if (++turn > 300) return;
  switch (turn % 13) {
    case 0: list.length = 1; break;
    case 1: buffer.resize(4); break;
    case 2: $262.gc(); break;
    case 3: list.push(1, 2, 3); break;
    case 4: buffer.resize(256); break;
    case 5: map.clear(); set.clear(); break;
    case 6: ints.length = 0; $262.gc(); break;
    case 7: doubles.push('x', {}); break;
    case 8: if (turn > 100) $262.detachArrayBuffer(buffer); break;
    case 9: pattern.lastIndex = 2 ** 32; break;
    case 10: map.set({}, turn); set.add(turn); break;
    case 11: ints.push(...many2); delete object.y; break;
    case 12: list[40] = 1; Object.defineProperty(list, 1, { get() { mess(); return 3 }, configurable: true }); break;
  }
}
var many2 = [9, 8, 7, 6, 5, 4, 3, 2, 1, 0];
"#;
const VALUES: &[&str] = &[
    "bytes",
    "tail",
    "words",
    "buffer",
    "plain",
    "shared",
    "list",
    "doubles",
    "ints",
    "map",
    "set",
    "weak",
    "view",
    "date",
    "pattern",
    "text",
    "long",
    "object",
    "many",
    "revoked",
    "proxy",
    "bound",
    "walk",
    "gen",
    "undefined",
    "null",
    "true",
    "''",
    "'0'",
    "'length'",
    "'constructor'",
    "'2020-01-01T00:00Z'",
    "'2020-01-31[u-ca=hebrew]'",
    "'P1Y2M3DT4H'",
    "'en-u-ca-buddhist'",
    "'day'",
    "'\\ud800'",
    "'(a)|[b'",
    "'gimsuy'",
    "Symbol.iterator",
    "Symbol()",
    "Symbol.for('x')",
    "globalThis",
    "Object",
    "Array",
    "Uint8Array",
    "Promise",
    "Function.prototype",
    "Object.prototype",
    "Array.prototype",
    "(class A { constructor() { return list } })",
    "(function () { mess(); return this })",
    "(x => { mess(); return x })",
    "((a, b) => { mess(); return a < b ? -1 : 1 })",
    "((a, b) => { mess(); return a })",
    "(() => { throw 1 })",
    "({ valueOf() { mess(); return 2 } })",
    "({ valueOf() { mess(); return -1 } })",
    "({ valueOf() { list.length = 0; ints.length = 0; $262.gc(); return 3 } })",
    "({ valueOf() { buffer.resize(0); return 5 } })",
    "({ valueOf() { $262.detachArrayBuffer(buffer); return 1 } })",
    "({ toString() { mess(); return 'x' } })",
    "({ [Symbol.toPrimitive]() { mess(); return 1n } })",
    "({ length: 2 ** 53 - 1 })",
    "({ length: 2 ** 32 - 1, 0: 1 })",
    "({ get length() { mess(); return 6 }, 0: 1, 1: 2 })",
    "({ length: 4294967296, get 4294967295() { mess() } })",
    "({ get then() { mess(); return f => f(1) } })",
    "({ [Symbol.iterator]: () => ({ next() { mess(); return { done: turn > 200, value: turn } } }) })",
    "({ get next() { mess(); return () => ({ done: true }) }, return() { mess() } })",
    "({ get: mess, set: mess, has: mess, size: 5, keys: () => ints.values() })",
    "({ size: Infinity, has: x => (mess(), true), keys: () => set.values() })",
    "({ get value() { mess(); return 1 }, get writable() { mess(); return true }, configurable: true })",
    "({ get() { mess(); return 1 }, set() {}, enumerable: true })",
    "({ year: 2020, month: 2, day: 31, hour: 25, overflow: 'constrain', largestUnit: 'auto' })",
    "({ years: 1e9, months: -1, days: 2 ** 32, nanoseconds: 2 ** 53 })",
    "({ smallestUnit: 'nanosecond', roundingIncrement: 1e9, relativeTo: '2020-01-01' })",
    "({ timeZone: '+23:59', style: 'currency', currency: 'XXX', minimumFractionDigits: 100 })",
    "({ localeMatcher: 'lookup', get maximumFractionDigits() { mess(); return 21 }, notation: 'compact' })",
    "Temporal.Now.instant()",
    "Temporal.PlainDate.from('-271821-04-19')",
    "Temporal.PlainDate.from('+275760-09-13')",
    "new Temporal.ZonedDateTime(0n, 'Asia/Kolkata')",
    "Temporal.Duration.from('PT1H')",
    "Object.create(null)",
    "Object.create(list)",
    "Object.freeze([1, 2, 3])",
    "[...Array(40).keys()]",
    "Array(4294967295)",
    "new Array(100000)",
    "new Proxy(function () {}, { apply() { mess(); return list }, construct() { mess(); return list } })",
    "new Error('x', { cause: list })",
    "Promise.resolve(1)",
    "Promise.withResolvers()",
    "new WeakRef(list)",
    "structuredClone",
    "(async () => { mess(); await 1; mess() })",
    "Object(1n)",
    "Object('abc')",
    "Object(Symbol())",
];

fn value(dice: &mut Dice) -> String {
    match dice.below(6) {
        0 | 1 => dice.pick(NUMBERS).to_owned(),
        _ => dice.pick(VALUES).to_owned(),
    }
}
/// Calls of functions picked from `functions`, each on a line that stands by
/// itself.
pub fn calls(dice: &mut Dice, functions: &[&str]) -> String {
    let mut out = String::from(THINGS);
    for _ in 0..12 {
        let mut args = String::new();
        for _ in 0..dice.below(5) {
            args.push_str(&value(dice));
            args.push_str(", ");
        }
        let (f, on) = (dice.pick(functions), value(dice));
        let line = match dice.below(12) {
            0 => format!("Reflect.construct({f}, [{args}])"),
            1 => format!("Reflect.construct({f}, [{args}], {on})"),
            2 => format!("({on})[{}] = {}", value(dice), value(dice)),
            3 => {
                let (k, to) = (value(dice), value(dice));
                format!("Object.defineProperty({on}, {k}, {to})")
            }
            4 => format!("[...Reflect.apply({f}, {on}, [{args}])]"),
            5 => format!("Reflect.apply({f}, {on}, [{args}]).next()"),
            _ => format!("Reflect.apply({f}, {on}, [{args}])"),
        };
        out.push_str(&format!(
            "try {{ var r = {line}; if (typeof r === 'object') list.push(r); `${{r}}` }} catch {{}}\n"
        ));
    }
    out.push_str("try { JSON.stringify(list); list.flat(9).join(); $262.gc() } catch {}\n");
    out
}

// ---- Texts that are read ----

/// What reads a text, with some that it takes.
const READERS: &[(&str, &[&str])] = &[
    ("Temporal.Duration.from(T)", &["P1Y2M3W4DT5H6M7.008S", "-PT1.5H", "+P0D"]),
    (
        "[Temporal.PlainDate, Temporal.PlainDateTime, Temporal.PlainTime, Temporal.PlainYearMonth, Temporal.PlainMonthDay, Temporal.ZonedDateTime, Temporal.Instant].forEach(k => { try { String(k.from(T).toString({ calendarName: 'always' })) } catch {} })",
        &[
            "2020-01-31T23:59:60.123456789+05:30:15.5[Asia/Kolkata][u-ca=hebrew]",
            "-271821-04-20T00Z[UTC]",
            "+275760-09-13T00:00:00Z",
            "T12:30",
            "123045,5",
            "--02-29[!u-ca=iso8601]",
            "2020-02[u-ca=chinese]",
        ],
    ),
    ("new Temporal.ZonedDateTime(0n, T, T).toLocaleString(T)", &["+05:30", "Europe/London", "UTC"]),
    (
        "[new Date(T).toString(), new Date(T).toLocaleString('en', { timeZone: T })]",
        &["2020-01-31T23:59:59.999+05:30", "Tue Mar 01 2022 10:00:00 GMT+0100 (x)", "1/2/3 4:5 pm", "+275760-09-13"],
    ),
    (
        "[Number(T), parseInt(T), parseInt(T, 36), parseFloat(T), T * 1]",
        &["0x1Fz", "-1.5e+308", "  .5e-324\\u3000", "Infinity", "0b102", "1_000"],
    ),
    ("[BigInt(T), BigInt(T) ** 3n]", &["0xffffffffffffffffffff", " -123456789012345678901234567890 "]),
    (
        "[JSON.parse(T), JSON.rawJSON(T), JSON.stringify(JSON.parse(T, (k, v, c) => c), null, T)]",
        &["{\"a\":[1,-0,1e400,\"\\u0041\\ud83d\"],\"__proto__\":null}", "[[],{\"0\":1,\"0\":2}]", "1.5"],
    ),
    (
        "[Intl.getCanonicalLocales(T), new Intl.Locale(T).maximize().toString(), new Intl.Locale(T, { calendar: T }).calendar, 'aI'.toLocaleUpperCase(T), [2, 1].toLocaleString(T)]",
        &["en-Latn-US-u-ca-gregory-nu-arab-t-de-x-priv", "zh-Hant-HK", "sl-rozaj-biske-1994", "i-klingon"],
    ),
    (
        "[new Intl.NumberFormat('en', { style: 'unit', unit: T }).format(1), new Intl.NumberFormat('de', { style: 'currency', currency: T }).format(-1e21), new Intl.NumberFormat('en').format(T), new Intl.NumberFormat('ar').formatRange(T, 5)]",
        &["kilometer-per-hour", "EUR", "12345678901234567890.123456789", "-0"],
    ),
    (
        "[decodeURIComponent(T), decodeURI(T), unescape(T), escape(T), encodeURIComponent(T)]",
        &["%F0%9F%98%80%zz", "%u0041%u00", "%C3%A9"],
    ),
    (
        "[Uint8Array.fromBase64(T), Uint8Array.fromBase64(T, { alphabet: 'base64url', lastChunkHandling: 'stop-before-partial' }), Uint8Array.fromHex(T), new Uint8Array(5).setFromBase64(T)]",
        &["SGVsbG8gd29ybGQ=", "SGVs bG8-_w", "00ffAB1"],
    ),
    (
        "[new RegExp(T, 'dg').exec(U), U.replace(new RegExp(T, 'gu'), U), U.split(new RegExp(T, 'iv'), 9), new RegExp(T, 'gs')[Symbol.replace](U, '$<a>$1$&$`$\\'$$$99'), RegExp.escape(T)]",
        &[
            "(?<a>.)\\\\k<a>|(?<!b+)[^\\\\W\\\\d_]{2,}?(?=c|$)",
            "[\\\\p{L}--[a-z]&&[^é]]+",
            "(?i:a|(?-i:b))*?\\\\1(x)?",
            "\\\\u{1F600}|\\\\cJ|\\\\x41|[\\\\b-\\\\n]",
            "(a*)*(b|ab)+$",
        ],
    ),
    (
        "[U.normalize('NFKD'), U.toWellFormed(), U.localeCompare(T), U.toLocaleLowerCase('lt'), [...new Intl.Segmenter('en', { granularity: 'word' }).segment(U)].length, [...new Intl.Segmenter().segment(U)].length]",
        &["Iİı\\u0307 ΑΣ ς", "e\\u0301\\u0327 한글 \\ud83d\\ude00\\u200d\\ud83d", "don't stop 3.14"],
    ),
    ("new Function(T, T)", &["a, { b = 1 } = {}", "return `a${b}c`", "/[/]/g.x"]),
    ("Symbol.keyFor(Symbol.for(T)) + T.at(-1) + T.codePointAt(1) + T.padEnd(40, T) + T.trim()", &["  x\\ufeff "]),
];
/// Mixed in, as they are written inside a string.
const ODD: &[&str] = &[
    "é",
    "\\u{1F600}",
    "\\ud800",
    "\\udc00",
    "\\u0130",
    "\\u2212",
    "\\0",
    " ",
    "\\t",
    "\\u2028",
    "٣",
    "-",
    "+",
    ".",
    ",",
    ":",
    "[",
    "]",
    "(",
    ")",
    "{",
    "}",
    "0",
    "9",
    "99999999999999999999",
    "e",
    "Z",
    "T",
    "/",
    "%",
    "$",
    "&",
    "*",
    "?",
    "|",
    "^",
    "=",
    "\\\\",
    "\\'",
];
/// Goes on for long with calls that each make a little rubbish, in all the ways
/// in which the language calls a function many times.
pub fn filling(dice: &mut Dice) -> String {
    let mut out = String::from("var c = 0, kept = [];\n");
    let some = format!("{}e{}", 1 + dice.below(9), 4 + dice.below(3));
    let _ = writeln!(out, "var N = {some};");
    let rubbish = |dice: &mut Dice| {
        let all: Vec<&str> = (0..=dice.below(3)).map(|_| dice.pick(RUBBISH)).collect();
        all.join(";")
    };
    let gives =
        |dice: &mut Dice| dice.pick(&["0", "1", "c++", "[]", "''", "{}", "x", "y - x", "[x]"]);
    // Values that make something each time somebody asks them.
    let _ = writeln!(
        out,
        "var v = {{ valueOf() {{ {}; return {} }}, toString() {{ {}; return 'x' + c }},
  get x() {{ {}; return 1 }}, toJSON() {{ {}; return 1 }},
  [Symbol.toPrimitive]: {} }};",
        rubbish(dice),
        dice.pick(&["1", "c++", "'2'", "1n"]),
        rubbish(dice),
        rubbish(dice),
        rubbish(dice),
        dice.pick(&[
            "undefined",
            "undefined",
            "() => [c++, 1][1]",
            "() => 'x' + c++"
        ]),
    );
    let _ = writeln!(
        out,
        "var P = new Proxy({}, {{ get(t, k) {{ {}; return k == 'length' ? N : 1 }}, has() {{ {}; return true }},
  set() {{ {}; return true }}, defineProperty() {{ return true }}, deleteProperty() {{ {}; return true }} }});",
        dice.pick(&["{}", "[]", "() => {}"]),
        rubbish(dice),
        rubbish(dice),
        rubbish(dice),
        rubbish(dice),
    );
    let _ = writeln!(
        out,
        "function* G() {{ for (let i = 0; i < N; i++) {{ {}; yield i }} }}
var I = {{ [Symbol.iterator]() {{ let i = 0; return {{ next() {{ {}; return {{ done: i++ >= N, value: i }} }} }} }} }};",
        rubbish(dice),
        rubbish(dice)
    );
    for _ in 0..=dice.below(2) {
        let f = match dice.below(6) {
            0 => dice.pick(MAKERS).to_owned(),
            1 => format!(
                "function (x, y) {{ {}; return {} }}.bind(0)",
                rubbish(dice),
                gives(dice)
            ),
            2 => format!("new Proxy({}, {{}})", dice.pick(MAKERS)),
            _ => format!("(x, y) => {{ {}; return {} }}", rubbish(dice), gives(dice)),
        };
        let list = dice.pick(&[
            "new Array(N).fill(1)",
            "Array.from({ length: N }, (x, i) => i * 7919 % 300007)",
            "Array.from({ length: N / 9 }, () => ({}))",
            "new Array(N).fill(v)",
            "new Float64Array(N)",
            "new Uint8Array(N)",
            "new Array(N)",
            "P",
        ]);
        let _ = writeln!(out, "var f = {f};\nvar a = {list};");
        let _ = match dice.below(3) {
            0 => writeln!(out, "for (let i = 0; i < N; i++) {};", dice.pick(ASKING)),
            _ => writeln!(out, "{};", dice.pick(FILLING)),
        };
    }
    out
}
/// Small things that nobody keeps.
const RUBBISH: &[&str] = &[
    "({ a: 1 })",
    "[1, 2, 3]",
    "'x' + c++",
    "() => c",
    "new Array(40).fill(0)",
    "(1n << 400n) + BigInt(c++)",
    "new Date",
    "new RegExp('a' + c++ % 99)",
    "new Uint8Array(64)",
    "new ArrayBuffer(500)",
    "new Error('x')",
    "new Map([[1, 2]])",
    "new Set([c++])",
    "Symbol()",
    "[...'abc'].map(x => [x])",
    "'abc'.repeat(30).split('b')",
    "JSON.parse('{\"a\":[1,2]}')",
    "Object(c++)",
    "Promise.resolve(1)",
    "structuredClone?.([1])",
    "new Intl.NumberFormat",
    "(function () { return arguments })(1, 2)",
    "class { a = 1 }",
    "new WeakRef({})",
    "kept[c++ % 999] = {}",
    "Object.defineProperty({}, 'a', { get() {} })",
    "",
];
/// Functions of the language itself that make something when they are called.
const MAKERS: &[&str] = &[
    "Array.of",
    "Array",
    "Object",
    "Object.entries",
    "Object.keys",
    "Object.getOwnPropertyDescriptors",
    "String",
    "Symbol",
    "Date",
    "Error",
    "RegExp",
    "Object.create.bind(0, null)",
    "Array.from",
    "JSON.stringify",
    "Function.prototype.bind",
    "Reflect.ownKeys",
    "Promise.resolve.bind(Promise)",
    "Intl.NumberFormat",
    "eval.bind(0, '({})')",
];
/// What calls `f` many times, or asks many values.
const FILLING: &[&str] = &[
    "[].forEach.call(a, f)",
    "[].every.call(a, f)",
    "[].some.call(a, f)",
    "[].map.call(a, f)",
    "[].filter.call(a, f)",
    "[].find.call(a, f)",
    "[].findLast.call(a, f)",
    "[].findIndex.call(a, f)",
    "[].reduce.call(a, f)",
    "[].reduceRight.call(a, f)",
    "[].flatMap.call(a, f)",
    "[].sort.call(a, f)",
    "[].toSorted.call(a, f)",
    "a.sort?.()",
    "a.sort?.(f)",
    "a.map?.(f)",
    "a.toSorted?.(f)",
    "[].join.call(a, '')",
    "[].indexOf.call(a, v)",
    "[].includes.call(a, v)",
    "[].reverse.call(a)",
    "[].copyWithin.call(a, 0, 1)",
    "[].fill.call(a, v)",
    "[].flat.call([a])",
    "[].concat.call([], a, a)",
    "Array.from(a, f)",
    "Array.from(I, f)",
    "Array.from(G(), f)",
    "Array.fromAsync(a, f)",
    "Array.fromAsync(G(), f)",
    "Uint8Array.from(a, f)",
    "new Float64Array(a)",
    "new Uint8Array(I)",
    "new Set(I)",
    "new Set(a).forEach(f)",
    "new Map(Array.from({ length: N / 9 }, (x, i) => [i, i])).forEach(f)",
    "new Set(a).union(new Set(I))",
    "new Set([1]).isSubsetOf({ size: 9, has: f, keys: G })",
    "new Set(a).difference({ size: 9, has: f, keys: G })",
    "Object.groupBy(a, f)",
    "Map.groupBy(I, f)",
    "Object.fromEntries(G().map(x => [x % 99, f]))",
    "Object.assign({}, a)",
    "Object.entries(a)",
    "Object.getOwnPropertyDescriptors(a)",
    "G().forEach(f)",
    "G().map(f).forEach(f)",
    "G().filter(f).next()",
    "G().flatMap(f).toArray()",
    "G().reduce(f)",
    "G().some(f)",
    "G().drop(N).next()",
    "Iterator.from(I).every(f)",
    "[...I]",
    "Math.max(...G())",
    "let [...rest] = I",
    "for (const x of I) f(x)",
    "for (const x of a) f(x)",
    "for (const x in a) f(x)",
    "'a'.repeat(N).replace(/a/g, f)",
    "'a'.repeat(N).replaceAll('a', f)",
    "[...'a'.repeat(N).matchAll(/a/g)]",
    "for (const m of 'a'.repeat(N).matchAll(/(a)/g));",
    "'a'.repeat(N).match(/a/g)",
    "'a,'.repeat(N).split(',')",
    "'a'.repeat(N).split(/(?=a)/)",
    "var r = /a/g; r.exec = () => (f(), c++ < N ? ['a'] : null); 'a'.replace(r, f)",
    "JSON.stringify(a, f)",
    "JSON.stringify([a])",
    "JSON.stringify({ a, v }, null, 9)",
    "JSON.parse('[' + '1,'.repeat(N) + '1]', f)",
    "JSON.parse('[' + '{\"a\":1},'.repeat(N) + '1]')",
    "var p = Promise.resolve(); (function next() { f(1); if (c++ < N) p.then(next) })()",
    "(async () => { for (let i = 0; i < N; i++) await f(1) })()",
    "(async () => { for await (const x of G()) f(x) })()",
    "Promise.all([].slice.call(a, 0, 1e5).map(x => Promise.resolve(x).then(f)))",
    "Promise.all(G())",
    "with (P) for (var i = 0; i < N; i++) f(i)",
    "structuredClone?.(a)",
    "new Function(...Array.from({ length: 999 }, (x, i) => 'a' + i), 'return 1')(...G())",
];
/// What is asked once for each number.
const ASKING: &[&str] = &[
    "f(i)",
    "new f(i)",
    "f.call(v, i)",
    "f.apply(v, [i])",
    "Reflect.apply(f, 0, [i])",
    "Reflect.construct(Object, [], f)",
    "v < 1",
    "v + ''",
    "`${v}`",
    "+v",
    "v == 1",
    "v.x",
    "({ ...v })",
    "({ [v]: 1 })",
    "[][v]",
    "P[i]",
    "i in P",
    "P[i] = v",
    "delete P[i]",
    "String.fromCharCode(v)",
    "Math.max(v, v)",
    "parseInt(v)",
    "[v, v].join()",
    "[3, 1, 2].sort(f)",
    "[1, 2].map(f)",
    "JSON.stringify(v)",
    "new Date(v)",
    "'abc'.replace('b', f)",
    "'abc'.replace(/b/, f)",
    "/a(b)/.exec('xab')",
    "'a'.padStart(v)",
    "i instanceof { [Symbol.hasInstance]: f }.constructor",
    "new WeakMap().set({}, i)",
    "new FinalizationRegistry(f).register({}, 1)",
    "Object.defineProperty({}, v, { value: 1 })",
    "Object.freeze({ i })",
    "eval('i')",
    "new Function('return 1')",
    "try { null.x } catch (e) { e.stack }",
    "try { f(i) } catch {}",
    "Promise.reject(1).catch(f)",
    "kept[i % 99999] = {}",
    "kept['k' + i % 9999] = i",
    "new Int8Array(new ArrayBuffer(9999))",
    "new Proxy({}, {}).x",
    "BigInt(i) ** 99n",
];
/// Reads texts that are nearly right.
pub fn reading(dice: &mut Dice) -> String {
    let mut out = String::new();
    for _ in 0..20 {
        let (code, texts) = &READERS[dice.below(READERS.len())];
        let mut text = [String::new(), String::new()];
        for t in &mut text {
            let mut parts: Vec<String> = pieces(dice.pick(texts));
            for _ in 0..dice.below(5) {
                let at = dice.below(parts.len() + 1);
                match dice.below(5) {
                    0 if at < parts.len() => drop(parts.remove(at)),
                    1 if at < parts.len() => {
                        let end = (at + 1 + dice.below(5)).min(parts.len());
                        let again = parts[at..end].to_vec();
                        parts.splice(at..at, again);
                    }
                    2 => parts.truncate(at),
                    3 => parts.extend(pieces(dice.pick(texts)).into_iter().skip(at)),
                    _ => parts.insert(at, dice.pick(ODD).to_owned()),
                }
            }
            *t = parts.concat();
        }
        let [t, u] = text;
        out.push_str(&format!(
            "try {{ var T = '{t}', U = '{u}'; for (var r of [{code}].flat()) `${{r}}` }} catch {{}}\n"
        ));
    }
    // Not one of them may keep the others from being tried.
    out
}
/// A string's text in units that must not be torn apart: letters and escapes.
fn pieces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        let mut one = String::from(c);
        if c == '\\' {
            let kind = rest.next().unwrap_or('\\');
            one.push(kind);
            let more = match kind {
                'u' if rest.peek() == Some(&'{') => 7,
                'u' => 4,
                _ => 0,
            };
            one.extend(rest.by_ref().take(more));
        } else if c == '\'' {
            one.insert(0, '\\');
        }
        out.push(one);
    }
    out
}

// ---- Nesting ----

pub fn nested(dice: &mut Dice) -> String {
    let n = [10, 90, 249, 251, 499, 501, 3000, 20_000, 150_000][dice.below(9)];
    const SHAPES: &[(&str, &str, &str)] = &[
        ("(", "1", ")"),
        ("[", "", "]"),
        ("[", "a", "] = []"),
        ("({ a: ", "1", " })"),
        ("({ a: ", "b", " } = {})"),
        ("{", "", "}"),
        ("if (1) ", ";", ""),
        ("if (1) ; else ", ";", ""),
        ("for (;0;) ", ";", ""),
        ("l: ", ";", ""),
        ("-", "1", ""),
        ("!", "1", ""),
        ("- -", "a", ""),
        ("typeof ", "1", ""),
        ("await ", "1", ""),
        ("new ", "a", ""),
        ("new ", "a", "()"),
        ("a = ", "1", ""),
        ("a => ", "1", ""),
        ("async a => ", "1", ""),
        ("(a = ", "1", ") => 1"),
        ("function f() { ", "", " }"),
        ("(function () { ", "", " })()"),
        ("(() => { ", "", " })()"),
        ("class A { static { ", "", " } }"),
        ("class A { [", "1", "] }"),
        ("(class extends ", "null", " {})"),
        ("(class { a = ", "1", " })"),
        ("@(", "a", ") class A {}"),
        ("`${", "1", "}`"),
        ("a`${", "1", "}`"),
        ("1 ? ", "1", " : 1"),
        ("1 ? 1 : ", "1", ""),
        ("1 + ", "1", ""),
        ("1 ** ", "1", ""),
        ("1 && ", "1", ""),
        ("1, ", "1", ""),
        ("", "a", ".a"),
        ("", "a", "?.a"),
        ("", "a", "[0]"),
        ("", "a", "()"),
        ("", "a", "``"),
        ("", "1", " + 1"),
        ("", "'a'", " + 'b'"),
        ("", "1", " && 1"),
        ("", "1", " ?? 1"),
        ("", "1", ", 1"),
        ("a(", "1", ")"),
        ("a[", "1", "]"),
        ("a?.[", "1", "]"),
        ("try { ", "", " } catch {}"),
        ("try {} catch { ", "", " }"),
        ("try {} finally { ", "", " }"),
        ("switch (1) { case 1: ", "", " }"),
        ("switch (1) { case ", "1", ": }"),
        ("while (0) ", ";", ""),
        ("do ", ";", " while (0);"),
        ("with (a) ", ";", ""),
        ("for (a of ", "[]", ");"),
        ("for (const a of [1]) ", ";", ""),
        ("for (", "a", " of []);"),
        ("let [", "a", "] = [];"),
        ("import(", "1", ")"),
        ("({ get a() { return ", "1", " } }).a"),
        ("({ [", "1", "]: 1 })"),
        ("{ using a = null; ", "", " }"),
        ("eval(\"", "1", "\")"),
        ("...", "a", ""),
        ("({ ...", "a", " })"),
        ("[...", "a", "]"),
    ];
    const PATTERNS: &[(&str, &str, &str)] = &[
        ("(", "a", ")"),
        ("(?:", "a", ")"),
        ("(?=", "a", ")"),
        ("(?<!", "a", ")"),
        ("(?:a|", "b", ")*"),
        ("(", "a", ")*"),
        ("(?:", "a", ")+?"),
        ("(?:", "a", "){2}"),
        ("[", "a", "]"),
        ("[a--", "[b]", "]"),
        ("(?i:", "a", ")"),
        ("a|", "b", ""),
        ("a?", "", "a"),
        ("a*", "", ""),
        ("(a)", "", "\\\\1"),
        ("(?=(", "a", "))"),
    ];
    // How to nest a value in itself, and what to do with it then.
    const GROW: &[&str] = &[
        "v = [v]",
        "v = { v }",
        "v = [v, v]",
        "v = { v, w: v }",
        "v = new Proxy(v, {})",
        "v = new Proxy(v, { get: Reflect.get, has: Reflect.has, getPrototypeOf: Reflect.getPrototypeOf })",
        "v = new Proxy({}, v)",
        "v = Object.create(v)",
        "v = Object.create(null, { v: { value: v, enumerable: true } })",
        "v = new Map([[v, v]])",
        "v = new Set([v])",
        "v = f.bind(v); f = v",
        "f = f.bind(null, 1); v = f",
        "v = { toString: () => '' + w, w: v }; w = v",
        "v = ((w) => ({ toString: () => 'a' + w }))(v)",
        "v = ((w) => ({ toJSON: () => w }))(v)",
        "v = ((w) => ({ get v() { return w.v } }))(v)",
        "v = ((w) => ({ get then() { return (r) => r(w) } }))(v)",
        "v = ((w) => (function* () { yield* w })())([v])",
        "v = ((w) => () => w())(typeof v === 'function' ? v : () => 1)",
        "v = ((w) => async () => await w())(typeof v === 'function' ? v : () => 1)",
        "v = 'a' + v",
        "v = v + 'b' + v; if (v.length > 1e6) v = 'c'",
        "v = Promise.resolve(v).then(() => v)",
        "v = class extends (typeof v === 'function' && v.prototype ? v : Object) {}",
        "v = new Error('x', { cause: v })",
        "v = Iterator.from([v]).map(x => x)",
        "v = Iterator.prototype.map.call(typeof v.next === 'function' ? v : [1].values(), x => x)",
        "v = new WeakRef(typeof v === 'object' ? v : {})",
        "v = new AggregateError([v])",
        "v = Object.defineProperty({}, 'v', { get: () => v, enumerable: true })",
        "m.set(v, v = {})",
        "v = structuredClone({ v })",
    ];
    const USE: &[&str] = &[
        "JSON.stringify(v)",
        "JSON.stringify(v, null, 1)",
        "JSON.stringify(v, (k, x) => x)",
        "String(v)",
        "v + ''",
        "v.flat(Infinity)",
        "v.v",
        "v.x = 1",
        "'x' in v",
        "delete v.x",
        "for (const k in v) { }",
        "Object.keys(v)",
        "Reflect.ownKeys(v)",
        "Object.assign({}, v)",
        "Object.getPrototypeOf(v)",
        "Object.setPrototypeOf(v, {})",
        "Object.isExtensible(v)",
        "Object.freeze(v)",
        "Object.defineProperty(v, 'q', { value: 1 })",
        "v instanceof f",
        "v()",
        "new v",
        "Reflect.construct(f, [], v)",
        "[...v]",
        "v.next()",
        "v.return()",
        "v.toString()",
        "Array.isArray(v)",
        "structuredClone(v)",
        "$262.gc()",
        "v = null, w = null, f = null, $262.gc()",
        "f.name",
        "f.length",
        "Promise.all([v])",
        "v.then()",
        "new Map(v)",
        "v == 1",
        "v < 1",
        "v.concat(v)",
        "v.join()",
        "v.toLocaleString()",
        "v.length",
        "v.split('')",
        "v.replace(/a/g, 'b')",
        "v.normalize()",
        "v.stack",
        "eval(v)",
        "`${v}`",
        "Function.prototype.toString.call(v)",
    ];
    match dice.below(8) {
        0..=2 => {
            let mut all = String::new();
            for _ in 0..1 + dice.below(2) {
                let (open, mid, close) = SHAPES[dice.below(SHAPES.len())];
                let inner = if all.is_empty() { mid.to_owned() } else { all };
                all = format!("{}{inner}{}", open.repeat(n), close.repeat(n));
            }
            format!("var a = [];\n{all}")
        }
        3 => {
            let (open, mid, close) = PATTERNS[dice.below(PATTERNS.len())];
            let source = format!("{}{mid}{}", open.repeat(n), close.repeat(n));
            let flags = dice.pick(&["", "i", "u", "v", "iv", "g", "y", "s"]);
            format!("var r = new RegExp(\"{source}\", '{flags}');\nr.exec('a'.repeat(3000) + 'b'.repeat({n}));\nString(r);")
        }
        4 => {
            let (open, mid, close) = [
                ("[", "", "]"),
                ("{\"a\":", "1", "}"),
                ("[1,", "1", "]"),
                ("[", "", ""),
            ][dice.below(4)];
            let with = dice.pick(&[
                "",
                ", (k, v) => v",
                ", function (k, v, c) { delete this[0]; return [v] }",
            ]);
            format!("JSON.parse('{open}'.repeat({n}) + '{mid}' + '{close}'.repeat({n}){with});")
        }
        5 => {
            // Things that call themselves on the way.
            let own = dice.pick(&[
                "var o = { get a() { return o.a } }; o.a",
                "var o = { valueOf() { return +o } }; +o",
                "var o = { toString() { return `${o}` } }; `${o}`",
                "var o = { toJSON() { return JSON.stringify(o) } }; JSON.stringify(o)",
                "var o = { [Symbol.toPrimitive]() { return o + 1 } }; o * 2",
                "var o = []; o.sort = 0; o[0] = o[1] = { toString() { o.concat().sort(); return '' } }; [...o].sort()",
                "var p = new Proxy({}, { get(t, k, r) { return r[k] } }); p.x",
                "var p = new Proxy({}, { has(t, k) { return k in p } }); 'x' in p",
                "var p = {}; p = new Proxy({}, new Proxy({}, { get() { return p.x } })); p.x",
                "function f() { new f } f()",
                "function f() { f.apply(null, arguments) } f(1, 2, 3)",
                "function f() { [1].map(f) } f()",
                "function f() { 'a'.replace(/a/, f) } f()",
                "function f() { [2, 1].sort(f) } f()",
                "function f() { Reflect.construct(f, []) } f()",
                "function f() { eval('f()') } f()",
                "function f() { new Function('f()')() } f()",
                "function f() { try { f() } finally { f() } } f()",
                "function f() { try { f() } catch { f() } } f()",
                "function* g() { yield* g() } [...g()]",
                "function* g() { for (const x of g()) yield x } g().next()",
                "class A extends Object { constructor() { super(new A) } } new A",
                "class A { x = new A } new A",
                "class A { static get [Symbol.hasInstance]() { return 1 instanceof A } } 1 instanceof A",
                "async function f() { await f() } f()",
                "var o = { then(r) { r(o) } }; Promise.resolve(o)",
                "var o = { get then() { return o.then } }; Promise.resolve(o)",
                "var o = {}; o.__proto__ = new Proxy(o, {}); o.x",
                "var o = {}; o.__proto__ = new Proxy({}, { getPrototypeOf: () => o }); o instanceof Object",
                "var a = []; a[0] = a; a.flat(Infinity)",
                "var a = []; a[0] = a; String(a); a.toLocaleString()",
                "var a = [], b = [a]; a[0] = b; JSON.stringify(a)",
                "var a = []; a[Symbol.isConcatSpreadable] = true; a[0] = a; a.concat(a)",
                "function f(a = f()) {} f()",
                "function f({ a = f({}) }) {} f({})",
                "function f() { return f`${f``}` } f``",
                "Object.defineProperty(Object.prototype, 'x', { get() { return this.y.x } }); ({}).x",
                "Object.defineProperty(Function.prototype, 'prototype', { get() { return new this } }); new (() => {}).bind",
                "Error.prepareStackTrace = () => new Error().stack; Error.prototype.toString = function () { return `${this}` }; String(new Error)",
            ]);
            own.to_owned()
        }
        _ => {
            let grow = dice.pick(GROW);
            let mut out = format!(
                "var v = [], w = v, m = new WeakMap, f = function () {{ return 1 }};\n\
                 try {{ for (let i = 0; i < {n}; i++) {{ {grow} }} }} catch {{}}\n"
            );
            for _ in 0..4 {
                out.push_str(&format!("try {{ {} }} catch {{}}\n", dice.pick(USE)));
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_put_together_again_are_the_program() {
        let text = "a.b = 'x\\'y' /* c */ + 1.5; // end\n\u{e9}t\u{e9} >>>= `x`";
        let words = words(text);
        assert_eq!(words.concat(), text);
        assert!(words.contains(&"'x\\'y' /* c */ ".to_owned()));
    }

    #[test]
    fn the_same_number_makes_the_same_program() {
        for make in [written, nested, filling] {
            assert_eq!(make(&mut Dice::new(9)), make(&mut Dice::new(9)));
        }
    }
}

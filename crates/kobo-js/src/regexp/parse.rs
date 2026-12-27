//! Reads a pattern into a tree, reporting every early error the language
//! defines. Three dialects share the code: the Unicode one (`u`), the one with
//! set notation (`v`), and the forgiving one that old pages rely on, where
//! most mistakes stand for themselves.

use super::unicode::{self, Property};
use super::Flags;
use crate::atom::{JsStr, View};
use std::collections::HashMap;

/// Nesting beyond this is refused instead of risking the native stack, which
/// a script may already have used most of when it builds an expression.
const MAX_DEPTH: u32 = 250;
/// Capture slots are cleared one by one when a search starts, so an absurd
/// number of groups is refused too.
const MAX_GROUPS: u32 = 1 << 16;
/// No upper bound on a repeat.
pub const INFINITE: u32 = u32::MAX;

#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    Empty,
    Char {
        c: u32,
        icase: bool,
    },
    /// `.`; with the flag it takes line ends as well.
    Dot(bool),
    Class {
        class: Box<ClassNode>,
        icase: bool,
    },
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Group(u32, Box<Node>),
    Look {
        behind: bool,
        negate: bool,
        node: Box<Node>,
    },
    /// `first..last` are the groups inside, which every round clears.
    Repeat {
        node: Box<Node>,
        min: u32,
        max: u32,
        greedy: bool,
        first: u32,
        last: u32,
    },
    /// `^` and `$`; with the flag they also hold at line ends.
    Start(bool),
    End(bool),
    Boundary {
        negate: bool,
        icase: bool,
    },
    BackRef {
        group: u32,
        icase: bool,
    },
    /// Refers to a name by its place in [`Tree::refs`].
    NamedRef {
        name: usize,
        icase: bool,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub enum ClassItem {
    Range(u32, u32),
    Digit {
        negate: bool,
    },
    Space {
        negate: bool,
    },
    Word {
        negate: bool,
    },
    Prop {
        property: Property,
        negate: bool,
    },
    /// The alternatives of a `\q{...}`.
    Strings(Vec<Vec<u32>>),
    Nested(Box<ClassNode>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SetOp {
    Union,
    Intersect,
    Subtract,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ClassNode {
    pub negate: bool,
    pub op: SetOp,
    pub items: Vec<ClassItem>,
    /// Whether it might match something other than one character. The language
    /// decides this from the way the class is written, not from what is in it.
    strings: bool,
}

pub struct Tree {
    pub root: Node,
    /// Groups, the whole match included.
    pub groups: u32,
    pub names: Vec<(JsStr, Vec<u32>)>,
    /// For each `\k<name>`, the groups with that name.
    pub refs: Vec<Vec<u32>>,
}

type Result<T> = std::result::Result<T, &'static str>;

/// Where a named group stands: which alternative of which disjunction, from
/// the outside in. Two groups may share a name when some disjunction puts
/// them in different alternatives.
type Place = Vec<(u32, u32)>;

/// A group with a name: its number and where it is.
type Named = (u32, Place);

/// `\Z`: the end of the text, or the line end it closes with.
fn last_line_end() -> Node {
    let end = |c| Node::Char { c, icase: false };
    let ends = Node::Alt(vec![
        Node::Empty,
        Node::Seq(vec![end(0xD), end(0xA)]),
        end(0xA),
        end(0xD),
        end(0x2028),
        end(0x2029),
    ]);
    Node::Look {
        behind: false,
        negate: false,
        node: Box::new(Node::Seq(vec![ends, Node::End(false)])),
    }
}

struct Parser<'a> {
    src: View<'a>,
    pos: usize,
    /// Either Unicode flag.
    unicode: bool,
    sets: bool,
    icase: bool,
    multiline: bool,
    dot_all: bool,
    depth: u32,
    groups: u32,
    /// How many groups the whole pattern has and whether any has a name.
    /// Found by a scan ahead the first time the answer matters.
    totals: Option<(u32, bool)>,
    names: Vec<(Vec<u32>, Vec<Named>)>,
    /// Where in that list each name is.
    known: HashMap<Vec<u32>, usize>,
    refs: Vec<Vec<u32>>,
    place: Place,
    disjunctions: u32,
}

/// How many groups all mentions of names may stand for together.
const MOST_REFERRED: usize = 1 << 18;

pub fn parse(src: View<'_>, flags: Flags) -> Result<Tree> {
    let mut p = Parser {
        src,
        pos: 0,
        unicode: flags.unicode || flags.unicode_sets,
        sets: flags.unicode_sets,
        icase: flags.ignore_case,
        multiline: flags.multiline,
        dot_all: flags.dot_all,
        depth: 0,
        groups: 1,
        totals: None,
        names: Vec::new(),
        known: HashMap::new(),
        refs: Vec::new(),
        place: Vec::new(),
        disjunctions: 0,
    };
    let root = p.disjunction()?;
    if p.pos < p.src.len() {
        return Err("Unmatched ')'");
    }
    let mut refs = Vec::with_capacity(p.refs.len());
    let mut sum = 0;
    for name in &p.refs {
        let Some(entry) = p.known.get(name).map(|&at| &p.names[at]) else {
            return Err("Invalid named capture referenced");
        };
        // A name can stand for many groups, and each mention of it for all of
        // them.
        sum += entry.1.len();
        if sum > MOST_REFERRED {
            return Err("Too many groups with the same name");
        }
        refs.push(entry.1.iter().map(|g| g.0).collect());
    }
    let names = p
        .names
        .into_iter()
        .map(|(name, groups)| (js_str(&name), groups.into_iter().map(|g| g.0).collect()));
    Ok(Tree {
        root,
        groups: p.groups,
        names: names.collect(),
        refs,
    })
}

fn js_str(points: &[u32]) -> JsStr {
    let mut units = Vec::with_capacity(points.len());
    for &c in points {
        let (first, second) = split(c);
        units.push(first);
        units.extend(second);
    }
    JsStr::from_units(&units)
}

/// A code point as one or two units.
pub fn split(c: u32) -> (u16, Option<u16>) {
    if c < 0x10000 {
        (c as u16, None)
    } else {
        let c = c - 0x10000;
        (0xD800 + (c >> 10) as u16, Some(0xDC00 + (c & 0x3FF) as u16))
    }
}

fn is_syntax(c: u32) -> bool {
    char::from_u32(c).is_some_and(|c| "^$\\.*+?()[]{}|".contains(c))
}

/// Reads a digit in the given base.
fn digit(c: Option<u32>, base: u32) -> Option<u32> {
    c.and_then(char::from_u32).and_then(|c| c.to_digit(base))
}

fn is(c: Option<u32>, wanted: char) -> bool {
    c == Some(wanted as u32)
}

impl Parser<'_> {
    fn unit(&self, at: usize) -> Option<u32> {
        (at < self.src.len()).then(|| u32::from(self.src.at(at)))
    }
    /// The next character: a code point in the Unicode dialects, else a unit.
    fn peek(&self) -> Option<u32> {
        if self.unicode {
            (self.pos < self.src.len()).then(|| self.src.code_point(self.pos).0)
        } else {
            self.unit(self.pos)
        }
    }
    fn next(&mut self) -> Option<u32> {
        let c = self.peek()?;
        self.pos += if c > 0xFFFF { 2 } else { 1 };
        Some(c)
    }
    fn eat(&mut self, c: char) -> bool {
        let found = is(self.unit(self.pos), c);
        self.pos += usize::from(found);
        found
    }
    fn at(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(i, c)| is(self.unit(self.pos + i), c))
    }
    fn eat_all(&mut self, text: &str) -> bool {
        let found = self.at(text);
        if found {
            self.pos += text.len();
        }
        found
    }

    /// Counts groups and looks for names without parsing. Only group openings
    /// matter, so classes and escapes just have to be skipped.
    fn totals(&mut self) -> (u32, bool) {
        if let Some(totals) = self.totals {
            return totals;
        }
        let (mut groups, mut named) = (1, false);
        let mut at = 0;
        let mut class = 0_u32;
        while let Some(c) = self
            .unit(at)
            .and_then(char::from_u32)
            .or_else(|| self.unit(at).map(|_| 'x'))
        {
            at += 1;
            match c {
                '\\' => at += 1,
                '[' if class == 0 || self.sets => class += 1,
                ']' if class > 0 => class -= 1,
                '(' if class == 0 => {
                    if !is(self.unit(at), '?') {
                        groups += 1;
                    } else if is(self.unit(at + 1), '<')
                        && !is(self.unit(at + 2), '=')
                        && !is(self.unit(at + 2), '!')
                    {
                        groups += 1;
                        named = true;
                    }
                }
                _ => {}
            }
        }
        self.totals = Some((groups, named));
        (groups, named)
    }

    fn disjunction(&mut self) -> Result<Node> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("Regular expression too large");
        }
        self.disjunctions += 1;
        self.place.push((self.disjunctions, 0));
        let mut alternatives = Vec::new();
        loop {
            alternatives.push(self.alternative()?);
            if !self.eat('|') {
                break;
            }
            if let Some(last) = self.place.last_mut() {
                last.1 += 1;
            }
        }
        self.place.pop();
        self.depth -= 1;
        Ok(if alternatives.len() == 1 {
            alternatives.swap_remove(0)
        } else {
            Node::Alt(alternatives)
        })
    }

    fn alternative(&mut self) -> Result<Node> {
        let mut terms = Vec::new();
        while let Some(c) = self.unit(self.pos) {
            if c == u32::from(b'|') || c == u32::from(b')') {
                break;
            }
            match self.term()? {
                Node::Empty => {}
                term => terms.push(term),
            }
        }
        Ok(match terms.len() {
            0 => Node::Empty,
            1 => terms.swap_remove(0),
            _ => Node::Seq(terms),
        })
    }

    fn char(&self, c: u32) -> Node {
        Node::Char {
            c,
            icase: self.icase,
        }
    }

    fn term(&mut self) -> Result<Node> {
        let first = self.groups;
        let start = self.pos;
        let Some(c) = self.next() else {
            return Ok(Node::Empty);
        };
        let node = match char::from_u32(c).unwrap_or('x') {
            '^' => return Ok(Node::Start(self.multiline)),
            '$' => return Ok(Node::End(self.multiline)),
            '(' => {
                let (node, quantifiable) = self.group()?;
                if !quantifiable {
                    return Ok(node);
                }
                node
            }
            '.' => Node::Dot(self.dot_all),
            '[' => {
                let class = Box::new(self.class()?);
                Node::Class {
                    class,
                    icase: self.icase,
                }
            }
            '\\' => {
                if self.eat('b') {
                    return Ok(Node::Boundary {
                        negate: false,
                        icase: self.icase,
                    });
                }
                if self.eat('B') {
                    return Ok(Node::Boundary {
                        negate: true,
                        icase: self.icase,
                    });
                }
                if self.unicode {
                    if self.eat('A') {
                        return Ok(Node::Start(false));
                    }
                    if self.eat('z') {
                        return Ok(Node::End(false));
                    }
                    if self.eat('Z') {
                        return Ok(last_line_end());
                    }
                }
                self.atom_escape()?
            }
            '*' | '+' | '?' => return Err("Nothing to repeat"),
            '{' => {
                self.pos = start;
                if self.unicode || self.braces()?.is_some() {
                    return Err("Nothing to repeat");
                }
                self.pos = start + 1;
                self.char(c)
            }
            '}' | ']' if self.unicode => return Err("Lone quantifier brackets"),
            _ => self.char(c),
        };
        self.quantified(node, first)
    }

    fn quantified(&mut self, node: Node, first: u32) -> Result<Node> {
        let (min, max) = match self.unit(self.pos).and_then(char::from_u32) {
            Some('*') => (0, INFINITE),
            Some('+') => (1, INFINITE),
            Some('?') => (0, 1),
            Some('{') => {
                let start = self.pos;
                match self.braces()? {
                    Some(bounds) => {
                        // The mark after a braced quantifier is read below as
                        // it is for the others, one unit further on.
                        self.pos -= 1;
                        bounds
                    }
                    None if self.unicode => return Err("Incomplete quantifier"),
                    None => {
                        self.pos = start;
                        return Ok(node);
                    }
                }
            }
            _ => return Ok(node),
        };
        self.pos += 1;
        let greedy = !self.eat('?');
        Ok(Node::Repeat {
            node: Box::new(node),
            min,
            max,
            greedy,
            first,
            last: self.groups,
        })
    }

    /// `{n}`, `{n,}` or `{n,m}`. `None` when the text is no quantifier.
    fn braces(&mut self) -> Result<Option<(u32, u32)>> {
        if !self.eat('{') {
            return Ok(None);
        }
        let Some((low, min)) = self.number() else {
            return Ok(None);
        };
        if !self.eat(',') {
            return Ok(self.eat('}').then_some((min, min)));
        }
        if self.eat('}') {
            return Ok(Some((min, INFINITE)));
        }
        let Some((high, max)) = self.number() else {
            return Ok(None);
        };
        if !self.eat('}') {
            return Ok(None);
        }
        // The bounds are compared as written, since they may exceed any
        // number type.
        if (low.len(), &low) > (high.len(), &high) {
            return Err("numbers out of order in {} quantifier");
        }
        Ok(Some((min, max)))
    }

    /// Decimal digits, without leading zeros and as a number that sticks at
    /// [`INFINITE`]: no text is long enough to tell the difference.
    fn number(&mut self) -> Option<(Vec<u8>, u32)> {
        let start = self.pos;
        let mut digits = Vec::new();
        let mut value = 0_u32;
        while let Some(d) = digit(self.unit(self.pos), 10) {
            self.pos += 1;
            if d != 0 || !digits.is_empty() {
                digits.push(d as u8);
            }
            value = value.saturating_mul(10).saturating_add(d);
        }
        (self.pos > start).then_some((digits, value))
    }

    /// After an opening parenthesis. Also says whether a quantifier may
    /// follow, which the old dialect allows after a look ahead but nobody
    /// allows after a look behind.
    fn group(&mut self) -> Result<(Node, bool)> {
        if !self.eat('?') {
            return Ok((self.capture()?, true));
        }
        for (mark, behind, negate) in [
            ("=", false, false),
            ("!", false, true),
            ("<=", true, false),
            ("<!", true, true),
        ] {
            if self.eat_all(mark) {
                let node = Box::new(self.disjunction()?);
                self.close()?;
                return Ok((
                    Node::Look {
                        behind,
                        negate,
                        node,
                    },
                    !behind && !self.unicode,
                ));
            }
        }
        if self.eat('<') {
            let name = self.group_name()?;
            let group = self.groups;
            let place = self.place.clone();
            match self.known.get(&name).map(|&at| &mut self.names[at]) {
                // Those before the last one exclude it, and so they exclude
                // whatever comes after it and does so too.
                Some((_, taken)) => {
                    if taken.last().is_some_and(|t| !exclusive(&t.1, &place)) {
                        return Err("Duplicate capture group name");
                    }
                    taken.push((group, place));
                }
                None => {
                    self.known.insert(name.clone(), self.names.len());
                    self.names.push((name, vec![(group, place)]));
                }
            }
            return Ok((self.capture()?, true));
        }
        let outer = (self.icase, self.multiline, self.dot_all);
        self.modifiers()?;
        let node = self.disjunction()?;
        (self.icase, self.multiline, self.dot_all) = outer;
        self.close()?;
        Ok((node, true))
    }

    fn close(&mut self) -> Result<()> {
        if self.eat(')') {
            Ok(())
        } else {
            Err("Unterminated group")
        }
    }

    fn capture(&mut self) -> Result<Node> {
        let group = self.groups;
        self.groups += 1;
        if self.groups > MAX_GROUPS {
            return Err("Too many captures");
        }
        let node = self.disjunction()?;
        self.close()?;
        Ok(Node::Group(group, Box::new(node)))
    }

    /// The part of `(?ims-ims:` between the question mark and the colon.
    fn modifiers(&mut self) -> Result<()> {
        let mut seen = [false; 3];
        let mut on = true;
        let mut dashed = false;
        loop {
            let Some(c) = self.next() else {
                return Err("Invalid group");
            };
            let which = match char::from_u32(c).unwrap_or('x') {
                ':' if dashed && seen == [false; 3] => return Err("Invalid flag group"),
                ':' => return Ok(()),
                '-' if !dashed => {
                    dashed = true;
                    on = false;
                    continue;
                }
                'i' => 0,
                'm' => 1,
                's' => 2,
                _ => return Err("Invalid group"),
            };
            if seen[which] {
                return Err("Repeated flag in flag group");
            }
            seen[which] = true;
            match which {
                0 => self.icase = on,
                1 => self.multiline = on,
                _ => self.dot_all = on,
            }
        }
    }

    /// A group name and the `>` after it. Names are read as code points in
    /// every dialect.
    fn group_name(&mut self) -> Result<Vec<u32>> {
        const BAD: &str = "Invalid capture group name";
        let mut name = Vec::new();
        loop {
            if self.pos >= self.src.len() {
                return Err(BAD);
            }
            let (mut c, width) = self.src.code_point(self.pos);
            self.pos += width;
            if c == u32::from(b'>') {
                return if name.is_empty() { Err(BAD) } else { Ok(name) };
            }
            if c == u32::from(b'\\') {
                if !self.eat('u') {
                    return Err(BAD);
                }
                c = self.unicode_escape(true).ok_or("Invalid Unicode escape")?;
            }
            let good = if name.is_empty() {
                unicode::name_start(c)
            } else {
                unicode::name_part(c)
            };
            if !good {
                return Err(BAD);
            }
            name.push(c);
        }
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let mut value = 0;
        for i in 0..digits {
            value = value * 16 + digit(self.unit(self.pos + i), 16)?;
        }
        self.pos += digits;
        Some(value)
    }

    /// After `\u`. With `whole`, braces are understood and two escapes that
    /// form a surrogate pair make one character.
    fn unicode_escape(&mut self, whole: bool) -> Option<u32> {
        if whole && self.eat('{') {
            let mut value = 0_u32;
            let start = self.pos;
            while let Some(d) = digit(self.unit(self.pos), 16) {
                value = value.saturating_mul(16).saturating_add(d);
                self.pos += 1;
            }
            return (self.pos > start && value <= unicode::MAX && self.eat('}')).then_some(value);
        }
        let first = self.hex(4)?;
        if whole && (0xD800..0xDC00).contains(&first) {
            let back = self.pos;
            if self.eat_all("\\u") {
                if let Some(second @ 0xDC00..=0xDFFF) = self.hex(4) {
                    return Some(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00));
                }
            }
            self.pos = back;
        }
        Some(first)
    }

    /// After a backslash outside a class.
    fn atom_escape(&mut self) -> Result<Node> {
        let c = self.unit(self.pos).ok_or("\\ at end of pattern")?;
        if (u32::from(b'1')..=u32::from(b'9')).contains(&c) {
            let start = self.pos;
            let (_, value) = self.number().unwrap_or_default();
            if value < self.totals().0 {
                return Ok(Node::BackRef {
                    group: value,
                    icase: self.icase,
                });
            }
            if self.unicode {
                return Err("Invalid escape");
            }
            self.pos = start;
        }
        if c == u32::from(b'k') && (self.unicode || self.totals().1) {
            self.pos += 1;
            if !self.eat('<') {
                return Err("Invalid named reference");
            }
            let name = self.group_name().map_err(|_| "Invalid named reference")?;
            self.refs.push(name);
            return Ok(Node::NamedRef {
                name: self.refs.len() - 1,
                icase: self.icase,
            });
        }
        if let Some((item, strings)) = self.class_escape()? {
            let class = ClassNode {
                negate: false,
                op: SetOp::Union,
                items: vec![item],
                strings,
            };
            return Ok(Node::Class {
                class: Box::new(class),
                icase: self.icase,
            });
        }
        let c = self.character_escape(false)?;
        Ok(self.char(c))
    }

    /// `\d` and its kind, `\p` included. Nothing is read when the escape is
    /// not one of them. Also says whether it may match strings.
    fn class_escape(&mut self) -> Result<Option<(ClassItem, bool)>> {
        let item = match self.unit(self.pos).and_then(char::from_u32) {
            Some('d') => ClassItem::Digit { negate: false },
            Some('D') => ClassItem::Digit { negate: true },
            Some('s') => ClassItem::Space { negate: false },
            Some('S') => ClassItem::Space { negate: true },
            Some('w') => ClassItem::Word { negate: false },
            Some('W') => ClassItem::Word { negate: true },
            Some(c @ ('p' | 'P')) if self.unicode => {
                self.pos += 1;
                let property = self.property().ok_or("Invalid property name")?;
                let strings = matches!(property, Property::Strings(_));
                if strings && c == 'P' {
                    return Err("Invalid property name");
                }
                return Ok(Some((
                    ClassItem::Prop {
                        property,
                        negate: c == 'P',
                    },
                    strings,
                )));
            }
            _ => return Ok(None),
        };
        self.pos += 1;
        Ok(Some((item, false)))
    }

    fn property(&mut self) -> Option<Property> {
        if !self.eat('{') {
            return None;
        }
        let name = self.property_word();
        let value = if self.eat('=') {
            Some(self.property_word())
        } else {
            None
        };
        if !self.eat('}') {
            return None;
        }
        unicode::property(&name, value.as_deref(), self.sets)
    }

    fn property_word(&mut self) -> String {
        let mut word = String::new();
        while let Some(c) = self.unit(self.pos).and_then(char::from_u32) {
            if !c.is_ascii_alphanumeric() && c != '_' {
                break;
            }
            word.push(c);
            self.pos += 1;
        }
        word
    }

    /// After a backslash, an escape that stands for one character.
    fn character_escape(&mut self, class: bool) -> Result<u32> {
        let start = self.pos;
        let c = self.next().ok_or("\\ at end of pattern")?;
        Ok(match char::from_u32(c).unwrap_or('x') {
            'f' => 12,
            'n' => 10,
            'r' => 13,
            't' => 9,
            'v' => 11,
            'c' => {
                let letter = self.unit(self.pos).and_then(char::from_u32).unwrap_or(' ');
                if letter.is_ascii_alphabetic()
                    || (class && !self.unicode && (letter.is_ascii_digit() || letter == '_'))
                {
                    self.pos += 1;
                    u32::from(letter) % 32
                } else if self.unicode {
                    return Err("Invalid unicode escape");
                } else {
                    // The backslash stands for itself and the letter c is
                    // read again as an ordinary one.
                    self.pos = start;
                    u32::from(b'\\')
                }
            }
            '0' if digit(self.unit(self.pos), 10).is_none() => 0,
            '0'..='9' if self.unicode => {
                return Err(if class {
                    "Invalid class escape"
                } else {
                    "Invalid decimal escape"
                })
            }
            '0'..='7' => {
                let mut value = c - 48;
                let limit = if value < 4 { 2 } else { 1 };
                for _ in 0..limit {
                    let Some(d) = digit(self.unit(self.pos), 8) else {
                        break;
                    };
                    value = value * 8 + d;
                    self.pos += 1;
                }
                value
            }
            'x' => match self.hex(2) {
                Some(value) => value,
                None if self.unicode => return Err("Invalid escape"),
                None => c,
            },
            'u' => match self.unicode_escape(self.unicode) {
                Some(value) => value,
                None if self.unicode => return Err("Invalid Unicode escape"),
                None => c,
            },
            _ if self.unicode => {
                if is_syntax(c) || is(Some(c), '/') || (class && is(Some(c), '-')) {
                    c
                } else {
                    return Err("Invalid escape");
                }
            }
            'k' if self.totals().1 => return Err("Invalid escape"),
            _ => c,
        })
    }

    /// After an opening bracket.
    fn class(&mut self) -> Result<ClassNode> {
        if self.sets {
            return self.set_class();
        }
        const OPEN: &str = "Unterminated character class";
        let negate = self.eat('^');
        let mut items = Vec::new();
        loop {
            if self.eat(']') {
                return Ok(ClassNode {
                    negate,
                    op: SetOp::Union,
                    items,
                    strings: false,
                });
            }
            let low = self.class_atom()?;
            if !is(self.unit(self.pos), '-') || is(self.unit(self.pos + 1), ']') {
                items.push(low);
                continue;
            }
            self.pos += 1;
            if self.pos >= self.src.len() {
                return Err(OPEN);
            }
            let high = self.class_atom()?;
            match (&low, &high) {
                (&ClassItem::Range(from, _), &ClassItem::Range(to, _)) => {
                    if from > to {
                        return Err("Range out of order in character class");
                    }
                    items.push(ClassItem::Range(from, to));
                }
                _ if self.unicode => return Err("Invalid character class"),
                // Something like `[\w-a]`: the dash is just a dash.
                _ => items.extend([low, ClassItem::Range(45, 45), high]),
            }
        }
    }

    fn class_atom(&mut self) -> Result<ClassItem> {
        let c = self.next().ok_or("Unterminated character class")?;
        if c != u32::from(b'\\') {
            return Ok(ClassItem::Range(c, c));
        }
        if self.eat('b') {
            return Ok(ClassItem::Range(8, 8));
        }
        if let Some((item, _)) = self.class_escape()? {
            return Ok(item);
        }
        let c = self.character_escape(true)?;
        Ok(ClassItem::Range(c, c))
    }

    /// The set notation of the v flag, after an opening bracket.
    fn set_class(&mut self) -> Result<ClassNode> {
        // These take twice as much of the stack.
        self.depth += 2;
        if self.depth > MAX_DEPTH {
            return Err("Regular expression too large");
        }
        const BAD: &str = "Invalid set operation in character class";
        let negate = self.eat('^');
        let mut node = ClassNode {
            negate,
            op: SetOp::Union,
            items: Vec::new(),
            strings: false,
        };
        let mut first = true;
        while !self.eat(']') {
            if self.pos >= self.src.len() {
                return Err("Unterminated character class");
            }
            let joined = if self.at("&&") {
                Some(SetOp::Intersect)
            } else if self.at("--") {
                Some(SetOp::Subtract)
            } else {
                None
            };
            if let Some(op) = joined {
                // The first operator settles what the class is, and only a
                // single operand may stand before it.
                if first
                    || (node.op == SetOp::Union && node.items.len() > 1)
                    || (node.op != SetOp::Union && node.op != op)
                {
                    return Err(BAD);
                }
                if matches!(node.items[0], ClassItem::Range(low, high) if low != high) {
                    return Err(BAD);
                }
                node.op = op;
                self.pos += 2;
                if op == SetOp::Intersect && is(self.unit(self.pos), '&') {
                    return Err("Invalid character in character class");
                }
            } else if node.op != SetOp::Union {
                return Err(BAD);
            }
            let (item, strings) = self.set_operand()?;
            node.strings = match node.op {
                _ if first => strings,
                SetOp::Union => node.strings || strings,
                SetOp::Intersect => node.strings && strings,
                SetOp::Subtract => node.strings,
            };
            first = false;
            match item {
                ClassItem::Range(low, _) if is(self.unit(self.pos), '-') && !self.at("--") => {
                    self.pos += 1;
                    let high = match self.set_operand()? {
                        (ClassItem::Range(high, _), _) if node.op == SetOp::Union => high,
                        _ => return Err("Invalid character class"),
                    };
                    if low > high {
                        return Err("Range out of order in character class");
                    }
                    // Kept apart from a single character even when both ends
                    // agree, so that an operator after it is still refused.
                    node.items.push(ClassItem::Range(low, high));
                    if low == high {
                        node.items.push(ClassItem::Range(low, high));
                    }
                }
                item => node.items.push(item),
            }
        }
        if negate && node.strings {
            return Err("Negated character class may contain strings");
        }
        // A negated class never matches strings from the outside.
        node.strings &= !negate;
        self.depth -= 2;
        Ok(node)
    }

    fn set_operand(&mut self) -> Result<(ClassItem, bool)> {
        if self.eat('[') {
            let node = self.set_class()?;
            let strings = node.strings;
            return Ok((ClassItem::Nested(Box::new(node)), strings));
        }
        if is(self.unit(self.pos), '\\') {
            self.pos += 1;
            if self.eat('q') {
                return self.quoted();
            }
            if let Some(found) = self.class_escape()? {
                return Ok(found);
            }
            self.pos -= 1;
        }
        let c = self.set_character()?;
        Ok((ClassItem::Range(c, c), false))
    }

    /// `{one|two}` after `\q`.
    fn quoted(&mut self) -> Result<(ClassItem, bool)> {
        if !self.eat('{') {
            return Err("Invalid escape");
        }
        let mut strings = vec![Vec::new()];
        loop {
            if self.eat('}') {
                break;
            }
            if self.eat('|') {
                strings.push(Vec::new());
                continue;
            }
            if self.pos >= self.src.len() {
                return Err("Invalid character class");
            }
            let c = self.set_character()?;
            if let Some(last) = strings.last_mut() {
                last.push(c);
            }
        }
        let long = strings.iter().any(|s| s.len() != 1);
        Ok((ClassItem::Strings(strings), long))
    }

    /// One character of a set class, which reserves more punctuation than
    /// the older kind.
    fn set_character(&mut self) -> Result<u32> {
        const BAD: &str = "Invalid character in character class";
        let c = self.next().ok_or("Unterminated character class")?;
        let plain = char::from_u32(c).unwrap_or('x');
        if plain == '\\' {
            if self.eat('b') {
                return Ok(8);
            }
            return match self.unit(self.pos).and_then(char::from_u32) {
                Some(p) if "&-!#%,:;<=>@`~".contains(p) => {
                    self.pos += 1;
                    Ok(u32::from(p))
                }
                _ => self.character_escape(true),
            };
        }
        if "()[]{}/-|".contains(plain) {
            return Err(BAD);
        }
        if "&!#$%*+,.:;<=>?@^`~".contains(plain) && self.unit(self.pos) == Some(c) {
            return Err("Invalid set operation in character class");
        }
        Ok(c)
    }
}

/// Whether two places can never both take part in a match.
fn exclusive(a: &Place, b: &Place) -> bool {
    a.iter()
        .zip(b)
        .take_while(|(x, y)| x.0 == y.0)
        .any(|(x, y)| x.1 != y.1)
}

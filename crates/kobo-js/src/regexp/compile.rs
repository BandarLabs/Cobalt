//! Turns a parsed pattern into the instructions the matcher runs.
//!
//! Most of the speed is decided here. For every point in the pattern where the
//! matcher has a choice, the compiler works out which characters can come
//! next on either side. When a look at one character settles the matter, no
//! state is kept to come back to, and typical expressions run without ever
//! growing the backtrack stack.

use super::parse::{split, ClassItem, ClassNode, Node, SetOp, Tree, INFINITE};
use super::unicode::{self, CodeSet, Property};
use super::Flags;
use crate::atom::JsStr;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// No register, no table.
pub const NONE: u32 = u32::MAX;

/// One instruction. `u32` operands are either addresses in the code or places
/// in one of the program's side tables. The `Back` ones consume text to the
/// left of the position, for looking behind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Match,
    Jump(u32),
    Unit(u16),
    /// Either of two units, most often both cases of a letter.
    Two(u16, u16),
    Class(u32),
    /// Takes a whole surrogate pair when there is one.
    ClassPoint(u32),
    UnitBack(u16),
    ClassBack(u32),
    ClassPointBack(u32),
    Literal {
        at: u32,
        len: u32,
    },
    /// The same where each unit may also be the one in `others`.
    LiteralEither {
        at: u32,
        len: u32,
    },
    LiteralBack {
        at: u32,
        len: u32,
    },
    /// Puts the position in a register.
    Save(u32),
    /// Unsets registers `from..to`.
    Clear {
        from: u32,
        to: u32,
    },
    /// Goes on with the next instruction and keeps `other` for later.
    Fork {
        other: u32,
        table: u32,
    },
    /// Goes to `other` and keeps the next instruction for later.
    ForkTo {
        other: u32,
        table: u32,
    },
    Switch(u32),
    /// A repeated single character.
    Run(u32),
    RunBack(u32),
    CountStart(u32),
    /// The top of a counted loop; [`Op::CountEnter`] always follows it.
    Count(u32),
    CountEnter(u32),
    /// Fails when the round that ends here consumed nothing.
    Progress(u32),
    CountProgress(u32),
    LookStart(u32),
    LookEnd(u32),
    NotStart {
        register: u32,
        next: u32,
    },
    NotEnd(u32),
    /// A look ahead or behind at one character.
    Peek {
        class: u32,
        negate: bool,
    },
    PeekBack {
        class: u32,
        negate: bool,
    },
    /// The same for a piece of text.
    PeekText {
        at: u32,
        len: u32,
        negate: bool,
    },
    PeekTextBack {
        at: u32,
        len: u32,
        negate: bool,
    },
    Start,
    StartLine,
    End,
    EndLine,
    Boundary {
        negate: bool,
        folded: bool,
    },
    BackRef {
        group: u32,
        icase: bool,
    },
    BackRefBack {
        group: u32,
        icase: bool,
    },
}

/// A superset of the units that can come next, and whether the text may end
/// here. Units above 255 are kept as a few ranges.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct First {
    bits: [u64; 4],
    /// Sorted, apart from each other, unused ones last.
    wide: [(u16, u16); 3],
    pub end: bool,
}

/// An unused range: no unit is at least the first and at most the second.
const UNUSED: (u16, u16) = (u16::MAX, 0);

impl First {
    pub const ANY: First = First {
        bits: [u64::MAX; 4],
        wide: [(256, u16::MAX), UNUSED, UNUSED],
        end: true,
    };
    pub const NEVER: First = First {
        bits: [0; 4],
        wide: [UNUSED; 3],
        end: false,
    };

    fn of(set: &CodeSet) -> First {
        let mut first = First::NEVER;
        let mut wide = Vec::new();
        for &(lo, hi) in set.ranges() {
            for c in lo..=hi.min(255) {
                first.bits[c as usize >> 6] |= 1 << (c & 63);
            }
            if hi <= 255 {
                continue;
            }
            let lo = lo.max(256);
            if lo <= 0xFFFF {
                wide.push((lo as u16, hi.min(0xFFFF) as u16));
            }
            if hi > 0xFFFF {
                // Of an astral character the first half comes first.
                wide.push((split(lo.max(0x10000)).0, split(hi).0));
            }
        }
        first.set_wide(wide);
        first
    }
    fn unit(c: u16) -> First {
        let mut first = First::NEVER;
        if c < 256 {
            first.bits[c as usize >> 6] |= 1 << (c & 63);
        } else {
            first.wide[0] = (c, c);
        }
        first
    }
    fn wide(lo: u16, hi: u16) -> First {
        First {
            wide: [(lo, hi), UNUSED, UNUSED],
            ..First::NEVER
        }
    }
    /// Keeps the ranges, closing the smallest gaps when they are too many.
    fn set_wide(&mut self, mut ranges: Vec<(u16, u16)>) {
        ranges.retain(|r| r.0 <= r.1);
        ranges.sort_unstable();
        let mut merged: Vec<(u16, u16)> = Vec::new();
        for (lo, hi) in ranges {
            match merged.last_mut() {
                Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
                _ => merged.push((lo, hi)),
            }
        }
        if merged.len() > self.wide.len() {
            let mut gaps: Vec<u16> = merged.windows(2).map(|w| w[1].0 - w[0].1).collect();
            gaps.sort_unstable();
            // The two widest gaps stay; one of equal width may close too.
            let keep = gaps[gaps.len() - 2];
            let mut left = 2;
            let mut out: Vec<(u16, u16)> = vec![merged[0]];
            for &(lo, hi) in &merged[1..] {
                let last = out.len() - 1;
                if left > 0 && lo - out[last].1 >= keep {
                    left -= 1;
                    out.push((lo, hi));
                } else {
                    out[last].1 = hi;
                }
            }
            merged = out;
        }
        self.wide = [UNUSED; 3];
        self.wide[..merged.len()].copy_from_slice(&merged);
    }
    fn or(mut self, other: &First) -> First {
        for (a, b) in self.bits.iter_mut().zip(other.bits) {
            *a |= b;
        }
        if self.wide != other.wide {
            self.set_wide(self.wide.iter().chain(&other.wide).copied().collect());
        }
        self.end |= other.end;
        self
    }
    fn and(mut self, other: &First) -> First {
        for (a, b) in self.bits.iter_mut().zip(other.bits) {
            *a &= b;
        }
        if self.wide != other.wide {
            let pairs = self
                .wide
                .iter()
                .flat_map(|a| other.wide.iter().map(move |b| (a, b)));
            self.set_wide(pairs.map(|(a, b)| (a.0.max(b.0), a.1.min(b.1))).collect());
        }
        self.end &= other.end;
        self
    }
    fn is_never(&self) -> bool {
        *self == First::NEVER
    }
    /// Takes every unit there is.
    fn is_full(&self) -> bool {
        self.bits == First::ANY.bits && self.wide == First::ANY.wide
    }
    #[inline]
    pub fn has(&self, c: u32) -> bool {
        if c < 256 {
            (self.bits[(c >> 6) as usize & 3] >> (c & 63)) & 1 != 0
        } else {
            self.wide
                .iter()
                .any(|r| u32::from(r.0) <= c && c <= u32::from(r.1))
        }
    }
    /// The only unit there is, when there is only one.
    fn only(&self) -> Option<u16> {
        match self.spans()[..] {
            [(a, b)] if a == b && !self.end => Some(a),
            _ => None,
        }
    }
    /// The same units as ranges.
    fn spans(&self) -> Vec<(u16, u16)> {
        let mut spans: Vec<(u16, u16)> = Vec::new();
        let narrow = (0..256_u16)
            .filter(|&c| self.has(u32::from(c)))
            .map(|c| (c, c));
        for (lo, hi) in narrow.chain(self.wide.iter().copied().filter(|r| r.0 <= r.1)) {
            match spans.last_mut() {
                Some(last) if last.1 + 1 == lo => last.1 = hi,
                _ => spans.push((lo, hi)),
            }
        }
        spans
    }
}

/// Up to four ranges of units, laid out so that a search for any of them can
/// be done on many units at once.
#[derive(Clone, Copy, Debug)]
pub struct Spans {
    pub count: usize,
    pub lo: [u16; 4],
    /// Last minus first.
    pub span: [u16; 4],
}

impl Spans {
    fn new(ranges: &[(u16, u16)]) -> Option<Spans> {
        if ranges.len() > 4 {
            return None;
        }
        let mut spans = Spans {
            count: ranges.len(),
            lo: [0; 4],
            span: [0; 4],
        };
        for (i, &(lo, hi)) in ranges.iter().enumerate() {
            spans.lo[i] = lo;
            spans.span[i] = hi - lo;
        }
        Some(spans)
    }
    /// Only what a string of single bytes can hold.
    fn narrow(ranges: &[(u16, u16)]) -> Option<Spans> {
        let ranges: Vec<_> = ranges
            .iter()
            .filter(|r| r.0 < 256)
            .map(|r| (r.0, r.1.min(255)))
            .collect();
        Spans::new(&ranges)
    }
}

/// A set of characters in the form the matcher asks it.
#[derive(Debug)]
pub struct Class {
    bits: [u64; 4],
    /// Everything above 255.
    ranges: Box<[(u32, u32)]>,
    /// One bit for each unit, for sets with so many ranges that searching
    /// them would show.
    units: Option<Box<[u64; 1024]>>,
    /// Whether it has to look at whole code points.
    pub points: bool,
    first: First,
    /// For a set that takes nearly everything, what it does not take, so that
    /// a run of it is found by looking for its end. For byte and wide text.
    pub stops: (Option<Spans>, Option<Spans>),
}

impl Class {
    fn new(set: &CodeSet, points: bool) -> Class {
        let first = First::of(set);
        let ranges: Box<[(u32, u32)]> = set
            .ranges()
            .iter()
            .filter(|r| r.1 > 255)
            .map(|r| (r.0.max(256), r.1))
            .collect();
        let units = (ranges.len() > 32).then(|| {
            let mut units = Box::new([0_u64; 1024]);
            for &(lo, hi) in ranges.iter() {
                for c in lo..=hi.min(0xFFFF) {
                    units[c as usize >> 6] |= 1 << (c & 63);
                }
            }
            units
        });
        let ones: u32 = first.bits.iter().map(|b| b.count_ones()).sum();
        let mut stops = (None, None);
        if ones >= 128 {
            let missing = set.complement();
            let missing: Vec<_> = missing
                .ranges()
                .iter()
                .filter(|r| r.0 < 0x10000 || points)
                .copied()
                .collect();
            let units: Vec<_> = missing
                .iter()
                .map(|r| (r.0.min(0xFFFF) as u16, r.1.min(0xFFFF) as u16))
                .collect();
            stops.0 = Spans::narrow(&units);
            // With code points the end of a run must not fall inside a pair.
            if !points
                || missing
                    .iter()
                    .all(|r| r.1 < 0xD800 || (r.0 > 0xDFFF && r.1 < 0x10000))
            {
                stops.1 = Spans::new(&units);
            }
        }
        Class {
            bits: first.bits,
            ranges,
            units,
            points,
            first,
            stops,
        }
    }
    #[inline]
    pub fn has(&self, c: u32) -> bool {
        if c < 256 {
            (self.bits[(c >> 6) as usize & 3] >> (c & 63)) & 1 != 0
        } else {
            self.has_wide(c)
        }
    }
    fn has_wide(&self, c: u32) -> bool {
        if let (Some(units), true) = (&self.units, c < 0x10000) {
            return (units[(c as usize >> 6) & 1023] >> (c & 63)) & 1 != 0;
        }
        let at = self.ranges.partition_point(|r| r.1 < c);
        self.ranges.get(at).is_some_and(|r| r.0 <= c)
    }
}

/// What one round of a [`Run`] matches.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Single {
    Unit(u16),
    Class(u32),
}

/// A single character repeated.
#[derive(Debug)]
pub struct Run {
    pub single: Single,
    pub min: u32,
    pub max: u32,
    pub greedy: bool,
    /// No other length can work out, so there is nothing to come back to.
    pub settled: bool,
    /// What has to follow.
    pub next: First,
    pub next_unit: Option<u16>,
}

/// A counted loop.
#[derive(Debug)]
pub struct Counted {
    pub register: u32,
    /// Where the round started, when a round can be empty.
    pub place: u32,
    pub min: u32,
    pub max: u32,
    pub greedy: bool,
    pub exit: u32,
    pub table: u32,
}

/// A choice among many alternatives by the next unit.
#[derive(Debug)]
pub struct Switch {
    pub lists: Vec<Box<[u32]>>,
    pub by_byte: Box<[u16; 256]>,
    /// Sorted units above 255 with a list of their own.
    pub by_unit: Box<[(u16, u16)]>,
    pub other: u16,
    pub end: u16,
}

/// How to find places where a match may start.
#[derive(Debug)]
pub enum Start {
    /// Anywhere.
    Any,
    /// Only at the very start of the text.
    Text,
    /// At the start of a line.
    Line,
    /// Like `.*` first: when it fails somewhere, it fails up to the next line
    /// (or everywhere, when the dot takes line ends too).
    AfterLine {
        everything: bool,
    },
    /// The pattern begins with this text; the two offsets are where its least
    /// common units are. With `behind` the text has to come before the match
    /// instead.
    Literal {
        at: usize,
        len: usize,
        one: usize,
        two: usize,
        behind: bool,
    },
    Filter(Box<Filter>),
}

/// How many units ahead a [`Filter`] looks.
const AHEAD: usize = 4;
type Ahead = [First; AHEAD];
/// How many parts of a row are looked at for that.
const FAR: usize = 64;

/// Tells from the first few units whether an attempt is worth making, for all
/// of them with one look in a table each.
#[derive(Debug)]
pub struct Filter {
    /// One when the unit before the match matters too, else zero.
    pub lead: usize,
    /// How many units from the start of the match on matter.
    pub depth: usize,
    /// For each unit, a bit for each of the places it may stand in, the
    /// lowest for the first place.
    bits: [u8; 256],
    /// The same for the units above 255: from this unit to the next entry's.
    wide: Vec<(u16, u8)>,
    /// The places where the text may already have ended.
    pub end: u8,
    /// The place easiest to search for, and what stands there.
    pub rare: Option<(usize, Option<Spans>, Option<Spans>)>,
}

impl Filter {
    #[inline(always)]
    pub fn places(&self, c: u32) -> u8 {
        if c < 256 {
            self.bits[c as usize & 255]
        } else {
            let at = self.wide.partition_point(|e| u32::from(e.0) <= c);
            at.checked_sub(1).map_or(0, |at| self.wide[at].1)
        }
    }
}

/// A compiled expression.
#[derive(Debug)]
pub struct Program {
    /// Groups, the whole match included.
    pub captures: usize,
    /// Group names in source order. Several numbers mean the name is used in
    /// several alternatives, of which at most one takes part in a match.
    pub names: Vec<(JsStr, Vec<u32>)>,
    pub(super) code: Vec<Op>,
    pub(super) classes: Vec<Class>,
    pub(super) runs: Vec<Run>,
    pub(super) counts: Vec<Counted>,
    pub(super) forks: Vec<(First, First)>,
    pub(super) switches: Vec<Switch>,
    pub(super) literals: Vec<u16>,
    /// For each unit of `literals` what else it may be, or the same again.
    pub(super) others: Vec<u16>,
    /// Captures first, two each, then what loops and look arounds need.
    pub(super) registers: usize,
    pub(super) start: Start,
    pub(super) unicode: bool,
    /// No match is shorter than this.
    pub(super) shortest: usize,
    /// Every match contains one of these units.
    pub(super) needed: Option<(u16, u16)>,
}

impl Program {
    /// Roughly how many bytes it takes.
    pub fn bytes(&self) -> usize {
        use std::mem::{size_of, size_of_val};
        let classes = self.classes.iter().map(|c| {
            size_of::<Class>()
                + size_of_val(&*c.ranges)
                + c.units.as_ref().map_or(0, |_| size_of::<[u64; 1024]>())
        });
        let switches = self.switches.iter().map(|s| {
            let lists = s.lists.iter().map(|l| 16 + size_of_val(&**l));
            size_of::<Switch>() + 512 + size_of_val(&*s.by_unit) + lists.sum::<usize>()
        });
        size_of::<Program>()
            + self.code.capacity() * size_of::<Op>()
            + self.runs.capacity() * size_of::<Run>()
            + self.counts.capacity() * size_of::<Counted>()
            + self.forks.capacity() * size_of::<(First, First)>()
            + (self.literals.capacity() + self.others.capacity()) * 2
            + self.names.len() * 64
            + classes.sum::<usize>()
            + switches.sum::<usize>()
    }
}

/// The pattern after everything about flags, case and classes is settled.
#[derive(Clone, Debug, PartialEq)]
enum Ir {
    Empty,
    /// One unit; with the Unicode flags never a surrogate.
    Unit(u16),
    /// One character outside the basic plane, Unicode flags only.
    Pair(u16, u16),
    Set(u32),
    Seq(Vec<Ir>),
    Alt(Vec<Ir>),
    Group(u32, Box<Ir>),
    Look {
        behind: bool,
        negate: bool,
        body: Box<Ir>,
    },
    Repeat {
        body: Box<Ir>,
        min: u32,
        max: u32,
        greedy: bool,
        first: u32,
        last: u32,
    },
    Start(bool),
    End(bool),
    Boundary {
        negate: bool,
        folded: bool,
    },
    BackRef {
        group: u32,
        icase: bool,
    },
}

/// What comes after a piece of the pattern.
#[derive(Clone, Copy)]
struct Follow {
    first: First,
    /// It cannot fail, so the piece never has to offer another way.
    sure: bool,
}

const UNKNOWN: Follow = Follow {
    first: First::ANY,
    sure: false,
};
const ACCEPT: Follow = Follow {
    first: First::ANY,
    sure: true,
};

#[derive(Clone, Copy, Default)]
struct Made {
    /// The class made for it, once there is one.
    class: Option<u32>,
    /// Its two units when it has just two.
    two: Option<(u16, u16)>,
}

struct Compiler {
    unicode: bool,
    sets_mode: bool,
    refs: Vec<Vec<u32>>,
    sets: Vec<Rc<CodeSet>>,
    /// What is known about each of them.
    made: Vec<Made>,
    known: HashMap<Rc<CodeSet>, u32>,
    code: Vec<Op>,
    classes: Vec<Class>,
    runs: Vec<Run>,
    counts: Vec<Counted>,
    forks: Vec<(First, First)>,
    switches: Vec<Switch>,
    literals: Vec<u16>,
    others: Vec<u16>,
    registers: u32,
}

pub fn compile(tree: Tree, flags: Flags) -> Program {
    let mut c = Compiler {
        unicode: flags.unicode || flags.unicode_sets,
        sets_mode: flags.unicode_sets,
        refs: tree.refs,
        sets: Vec::new(),
        made: Vec::new(),
        known: HashMap::new(),
        code: Vec::new(),
        classes: Vec::new(),
        runs: Vec::new(),
        counts: Vec::new(),
        forks: Vec::new(),
        switches: Vec::new(),
        literals: Vec::new(),
        others: Vec::new(),
        registers: tree.groups * 2,
    };
    let ir = c.lower(&tree.root, false);
    drop(tree.root);
    c.emit(&ir, &ACCEPT, false);
    c.code.push(Op::Match);
    let start = c.start(&ir);
    let shortest = shortest(&ir) as usize;
    let needed = c.needed(&ir).map(|(_, a, b)| (a, b));
    c.code.shrink_to_fit();
    Program {
        captures: tree.groups as usize,
        names: tree.names,
        code: c.code,
        classes: c.classes,
        runs: c.runs,
        counts: c.counts,
        forks: c.forks,
        switches: c.switches,
        literals: c.literals,
        others: c.others,
        registers: c.registers as usize,
        start,
        unicode: c.unicode,
        shortest,
        needed,
    }
}

impl Compiler {
    // From the tree to the simpler form.

    fn lower(&mut self, node: &Node, back: bool) -> Ir {
        match node {
            Node::Empty => Ir::Empty,
            &Node::Char { c, icase } => self.char(c, icase),
            Node::Dot(all) => {
                let set = if *all {
                    CodeSet::all()
                } else {
                    unicode::line_ends().complement()
                };
                self.set(set)
            }
            Node::Class { class, icase } => {
                let (set, strings) = self.class(class, *icase);
                if strings.is_empty() {
                    return self.set(set);
                }
                // Longer strings go first, whatever order they were written
                // in, which is what the tree of them gives.
                let empty = strings.iter().any(Vec::is_empty);
                let strings: Vec<_> = strings.into_iter().filter(|s| !s.is_empty()).collect();
                let mut alternatives = Vec::new();
                if !strings.is_empty() {
                    match self.strings(strings, *icase, back, 0) {
                        Ir::Alt(all) => alternatives = all,
                        one => alternatives.push(one),
                    }
                }
                if !set.is_empty() {
                    alternatives.push(self.set(set));
                }
                if empty {
                    alternatives.push(Ir::Empty);
                }
                self.alternatives(alternatives)
            }
            Node::Seq(nodes) => {
                let mut items = Vec::with_capacity(nodes.len());
                for node in nodes {
                    match self.lower(node, back) {
                        Ir::Empty => {}
                        Ir::Seq(inner) => items.extend(inner),
                        item => items.push(item),
                    }
                }
                sequence(items)
            }
            Node::Alt(nodes) => {
                let items = nodes.iter().map(|n| self.lower(n, back)).collect();
                self.alternatives(items)
            }
            Node::Group(n, node) => Ir::Group(*n, Box::new(self.lower(node, back))),
            Node::Look {
                behind,
                negate,
                node,
            } => Ir::Look {
                behind: *behind,
                negate: *negate,
                body: Box::new(self.lower(node, *behind)),
            },
            Node::Repeat { max: 0, .. } => Ir::Empty,
            Node::Repeat {
                node,
                min,
                max,
                greedy,
                first,
                last,
            } => {
                let body = self.lower(node, back);
                if zero_width(&body) {
                    // An optional round that consumes nothing never counts,
                    // and required ones all do the same.
                    return if *min == 0 { Ir::Empty } else { body };
                }
                if (*min, *max) == (1, 1) {
                    return body;
                }
                Ir::Repeat {
                    body: Box::new(body),
                    min: *min,
                    max: *max,
                    greedy: *greedy,
                    first: *first,
                    last: *last,
                }
            }
            &Node::Start(line) => Ir::Start(line),
            &Node::End(line) => Ir::End(line),
            &Node::Boundary { negate, icase } => Ir::Boundary {
                negate,
                folded: icase && self.unicode,
            },
            &Node::BackRef { group, icase } => Ir::BackRef { group, icase },
            &Node::NamedRef { name, icase } => {
                // Of groups sharing a name at most one is set, and a
                // reference to an unset group matches nothing.
                let groups = self.refs[name].iter();
                sequence(groups.map(|&group| Ir::BackRef { group, icase }).collect())
            }
        }
    }

    fn char(&mut self, c: u32, icase: bool) -> Ir {
        let set = CodeSet::of(&[(c, c)]);
        self.set(if icase {
            unicode::close(&set, self.unicode)
        } else {
            set
        })
    }

    /// The simplest form of "one character out of this set".
    fn set(&mut self, set: CodeSet) -> Ir {
        if let [(lo, hi)] = *set.ranges() {
            if lo == hi && (!self.unicode || !(0xD800..0xE000).contains(&lo)) {
                return match split(lo) {
                    (unit, None) => Ir::Unit(unit),
                    (high, Some(low)) => Ir::Pair(high, low),
                };
            }
        }
        let set = if self.unicode {
            set
        } else {
            set.intersect(&CodeSet::of(&[(0, 0xFFFF)]))
        };
        Ir::Set(self.set_id(set))
    }

    fn set_id(&mut self, set: CodeSet) -> u32 {
        if let Some(&id) = self.known.get(&set) {
            return id;
        }
        let set = Rc::new(set);
        let id = self.sets.len() as u32;
        let two = match *set.ranges() {
            [(a, x), (b, y)] if a == x && b == y && !self.needs_points(&set) => {
                Some((a as u16, b as u16))
            }
            [(a, b)] if a + 1 == b && !self.needs_points(&set) => Some((a as u16, b as u16)),
            _ => None,
        };
        self.made.push(Made { class: None, two });
        self.known.insert(set.clone(), id);
        self.sets.push(set);
        id
    }

    /// The set a single-character piece stands for.
    fn as_set(&self, ir: &Ir) -> Option<Rc<CodeSet>> {
        match *ir {
            Ir::Unit(c) => Some(Rc::new(CodeSet::of(&[(u32::from(c), u32::from(c))]))),
            Ir::Pair(high, low) => {
                let c = 0x10000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                Some(Rc::new(CodeSet::of(&[(c, c)])))
            }
            Ir::Set(id) => Some(self.sets[id as usize].clone()),
            _ => None,
        }
    }

    /// Neighbouring alternatives of one character each become one set.
    fn alternatives(&mut self, items: Vec<Ir>) -> Ir {
        let mut out: Vec<Ir> = Vec::with_capacity(items.len());
        let mut pending: Option<CodeSet> = None;
        for item in items {
            match self.as_set(&item) {
                Some(set) => {
                    pending = Some(match pending {
                        Some(so_far) => so_far.union(&set),
                        None => (*set).clone(),
                    });
                }
                None => {
                    if let Some(set) = pending.take() {
                        out.push(self.set(set));
                    }
                    match item {
                        Ir::Alt(inner) => out.extend(inner),
                        item => out.push(item),
                    }
                }
            }
        }
        if let Some(set) = pending {
            out.push(self.set(set));
        }
        if out.len() == 1 {
            out.swap_remove(0)
        } else {
            Ir::Alt(out)
        }
    }

    /// Alternatives for the strings of a class, sharing what they begin with
    /// (or end with, when read backwards). Of two strings that both fit, one
    /// begins with the other, and the longer comes first.
    fn strings(&mut self, mut strings: Vec<Vec<u32>>, icase: bool, back: bool, depth: u32) -> Ir {
        let order = |mut items: Vec<Ir>| {
            if back {
                items.reverse();
            }
            sequence(items)
        };
        if strings.len() == 1 || depth > 100 {
            strings.sort_by_key(|s| std::cmp::Reverse(s.len()));
            let mut out = Vec::new();
            for s in strings {
                let chars = if back {
                    s.iter().rev().copied().collect()
                } else {
                    s
                };
                out.push(sequence(
                    chars.into_iter().map(|c| self.char(c, icase)).collect(),
                ));
            }
            return if out.len() == 1 {
                out.swap_remove(0)
            } else {
                Ir::Alt(out)
            };
        }
        let mut by_first: BTreeMap<u32, Vec<Vec<u32>>> = BTreeMap::new();
        let mut empty = false;
        for mut s in strings {
            // Backwards they are taken from the end.
            let c = if back {
                s.pop()
            } else {
                (!s.is_empty()).then(|| s.remove(0))
            };
            match c {
                Some(c) => by_first.entry(c).or_default().push(s),
                None => empty = true,
            }
        }
        let mut by_rest: BTreeMap<Vec<Vec<u32>>, CodeSet> = BTreeMap::new();
        for (c, mut rest) in by_first {
            rest.sort_unstable();
            rest.dedup();
            let mut set = CodeSet::of(&[(c, c)]);
            if icase {
                set = unicode::close(&set, self.unicode);
            }
            let entry = by_rest.entry(rest).or_default();
            *entry = entry.union(&set);
        }
        let mut out = Vec::new();
        for (rest, set) in by_rest {
            let head = self.set(set);
            let tail = self.strings(rest, icase, back, depth + 1);
            out.push(order(vec![head, tail]));
        }
        if empty {
            out.push(Ir::Empty);
        }
        if out.len() == 1 {
            out.swap_remove(0)
        } else {
            Ir::Alt(out)
        }
    }

    /// What a class matches: single characters, and with the v flag strings.
    fn class(&self, class: &ClassNode, icase: bool) -> (CodeSet, Vec<Vec<u32>>) {
        // With the v flag every part is made blind to case before the parts
        // are combined; otherwise that happens to the whole.
        let early = icase && self.sets_mode;
        let folded = icase && self.unicode;
        let mut ranges = Vec::new();
        let mut set = CodeSet::default();
        let mut strings: Vec<Vec<u32>> = Vec::new();
        for (i, item) in class.items.iter().enumerate() {
            let mut long = Vec::new();
            let part = match item {
                &ClassItem::Range(lo, hi) => {
                    if class.op == SetOp::Union && !early {
                        ranges.push((lo, hi));
                        continue;
                    }
                    CodeSet::of(&[(lo, hi)])
                }
                &ClassItem::Digit { negate } => turned(unicode::digits(), negate),
                &ClassItem::Space { negate } => turned(unicode::spaces(), negate),
                &ClassItem::Word { negate } => turned(unicode::words(folded), negate),
                ClassItem::Prop {
                    property: Property::Strings(name),
                    ..
                } => self.sort_strings(unicode::property_strings(name), icase, &mut long),
                &ClassItem::Prop { property, negate } => {
                    let set = unicode::property_set(property);
                    if early {
                        turned(unicode::close(&set, true), negate)
                    } else {
                        turned((*set).clone(), negate)
                    }
                }
                ClassItem::Strings(all) => self.sort_strings(all.clone(), icase, &mut long),
                ClassItem::Nested(inner) => {
                    let (set, inner) = self.class(inner, icase);
                    long = inner;
                    set
                }
            };
            let part = if early {
                unicode::close(&part, true)
            } else {
                part
            };
            match class.op {
                _ if i == 0 => {
                    set = part;
                    strings = long;
                }
                SetOp::Union => {
                    set = set.union(&part);
                    strings.append(&mut long);
                }
                SetOp::Intersect => {
                    set = set.intersect(&part);
                    strings.retain(|s| long.contains(s));
                }
                SetOp::Subtract => {
                    set = set.subtract(&part);
                    strings.retain(|s| !long.contains(s));
                }
            }
        }
        if !ranges.is_empty() {
            set = set.union(&CodeSet::from_ranges(ranges));
        }
        if icase && !early {
            set = unicode::close(&set, self.unicode);
        }
        strings.sort_unstable();
        strings.dedup();
        (turned(set, class.negate), strings)
    }

    /// Splits strings into those of one character, returned as a set, and the
    /// rest, which are put in the form used to compare them.
    fn sort_strings(&self, all: Vec<Vec<u32>>, icase: bool, long: &mut Vec<Vec<u32>>) -> CodeSet {
        let mut single = Vec::new();
        for mut s in all {
            if let [c] = s[..] {
                single.push((c, c));
                continue;
            }
            if icase {
                for c in &mut s {
                    *c = unicode::canonical(*c, true);
                }
            }
            long.push(s);
        }
        CodeSet::from_ranges(single)
    }

    // Questions about a piece.

    fn set_first(&self, id: u32) -> First {
        match self.made[id as usize].class {
            Some(class) => self.classes[class as usize].first,
            None => First::of(&self.sets[id as usize]),
        }
    }

    /// What can come first in a piece followed by `next`.
    fn first(&self, ir: &Ir, next: &First) -> First {
        match ir {
            Ir::Empty | Ir::Boundary { .. } => *next,
            Ir::Unit(c) | Ir::Pair(c, _) => First::unit(*c),
            Ir::Set(id) => self.set_first(*id),
            Ir::Seq(items) => items
                .iter()
                .rev()
                .fold(*next, |next, item| self.first(item, &next)),
            Ir::Alt(items) => items
                .iter()
                .fold(First::NEVER, |all, item| all.or(&self.first(item, next))),
            Ir::Group(_, body) => self.first(body, next),
            Ir::Look {
                behind: false,
                negate: false,
                body,
            } => self.first(body, &First::ANY).and(next),
            Ir::Look { .. } | Ir::Start(_) => *next,
            Ir::Repeat { body, min, .. } => {
                let first = self.first(body, next);
                if *min == 0 {
                    first.or(next)
                } else {
                    first
                }
            }
            Ir::End(line) => {
                let mut ends = First::NEVER;
                if *line {
                    ends = First::of(&unicode::line_ends());
                }
                ends.end = true;
                next.and(&ends)
            }
            Ir::BackRef { .. } => First::ANY,
        }
    }

    // Emitting.

    fn here(&self) -> u32 {
        self.code.len() as u32
    }
    fn push(&mut self, op: Op) -> usize {
        self.code.push(op);
        self.code.len() - 1
    }
    fn register(&mut self) -> u32 {
        self.registers += 1;
        self.registers - 1
    }
    /// Points a jump or fork emitted earlier at the current place.
    fn land(&mut self, at: usize) {
        let here = self.here();
        match &mut self.code[at] {
            Op::Jump(to) | Op::Fork { other: to, .. } | Op::ForkTo { other: to, .. } => *to = here,
            Op::NotStart { next, .. } => *next = here,
            _ => {}
        }
    }
    /// A pair of what the preferred way and the other way can start with, or
    /// [`NONE`] when looking would tell nothing.
    fn table(&mut self, preferred: First, other: First) -> u32 {
        if preferred == First::ANY && other == First::ANY {
            return NONE;
        }
        // Equal pairs come close together, if at all.
        let recent = self.forks.len().saturating_sub(16);
        if let Some(at) = self.forks[recent..]
            .iter()
            .position(|f| *f == (preferred, other))
        {
            return (recent + at) as u32;
        }
        self.forks.push((preferred, other));
        self.forks.len() as u32 - 1
    }

    fn needs_points(&self, set: &CodeSet) -> bool {
        self.unicode
            && set
                .ranges()
                .iter()
                .any(|r| r.1 >= 0xD800 && (r.0 < 0xE000 || r.1 > 0xFFFF))
    }

    fn class_of(&mut self, id: u32) -> u32 {
        if let Some(class) = self.made[id as usize].class {
            return class;
        }
        let set = self.sets[id as usize].clone();
        let class = Class::new(&set, self.needs_points(&set));
        self.classes.push(class);
        let class = self.classes.len() as u32 - 1;
        self.made[id as usize].class = Some(class);
        class
    }

    /// The class of any single-character piece.
    fn class_for(&mut self, ir: &Ir) -> Option<u32> {
        let set = self.as_set(ir)?;
        let id = self.set_id((*set).clone());
        Some(self.class_of(id))
    }

    fn single(&mut self, ir: &Ir) -> Option<Single> {
        match *ir {
            Ir::Unit(c) => Some(Single::Unit(c)),
            Ir::Set(_) | Ir::Pair(..) => self.class_for(ir).map(Single::Class),
            _ => None,
        }
    }

    fn emit(&mut self, ir: &Ir, follow: &Follow, back: bool) {
        match ir {
            Ir::Empty => {}
            Ir::Unit(_) | Ir::Pair(..) | Ir::Set(_) => {
                self.emit_seq(std::slice::from_ref(ir), follow, back)
            }
            Ir::Seq(items) => self.emit_seq(items, follow, back),
            Ir::Alt(items) => self.emit_alt(items, follow, back, None),
            Ir::Group(n, body) => {
                let (open, close) = if back {
                    (n * 2 + 1, n * 2)
                } else {
                    (n * 2, n * 2 + 1)
                };
                self.push(Op::Save(open));
                self.emit(body, follow, back);
                self.push(Op::Save(close));
            }
            Ir::Look {
                behind,
                negate,
                body,
            } => self.emit_look(*behind, *negate, body),
            Ir::Repeat {
                body,
                min,
                max,
                greedy,
                first,
                last,
            } => {
                self.emit_repeat(body, (*min, *max), *greedy, (*first, *last), follow, back);
            }
            Ir::Start(line) => {
                self.push(if *line { Op::StartLine } else { Op::Start });
            }
            Ir::End(line) => {
                self.push(if *line { Op::EndLine } else { Op::End });
            }
            Ir::Boundary { negate, folded } => {
                self.push(Op::Boundary {
                    negate: *negate,
                    folded: *folded,
                });
            }
            Ir::BackRef { group, icase } => {
                let (group, icase) = (*group, *icase);
                self.push(if back {
                    Op::BackRefBack { group, icase }
                } else {
                    Op::BackRef { group, icase }
                });
            }
        }
    }

    /// The units of a piece that is plain text, each with what else it may be.
    fn text(&self, ir: &Ir, out: &mut Vec<(u16, u16)>) -> bool {
        match *ir {
            Ir::Unit(c) => out.push((c, c)),
            Ir::Pair(high, low) => out.extend([(high, high), (low, low)]),
            Ir::Set(id) => match self.made[id as usize].two {
                Some(two) => out.push(two),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    fn literal(&mut self, text: &[(u16, u16)]) -> (u32, u32) {
        let at = self.literals.len() as u32;
        self.literals.extend(text.iter().map(|t| t.0));
        self.others.extend(text.iter().map(|t| t.1));
        (at, text.len() as u32)
    }

    fn emit_seq(&mut self, items: &[Ir], follow: &Follow, back: bool) {
        // What follows each item. In a look behind the items run in the
        // opposite order and nothing is known about the characters.
        let mut follows = vec![*follow; items.len()];
        let mut next = *follow;
        for step in 0..items.len() {
            let i = if back { step } else { items.len() - 1 - step };
            follows[i] = next;
            next = Follow {
                first: if back {
                    First::ANY
                } else {
                    self.first(&items[i], &next.first)
                },
                sure: next.sure && certain(&items[i]),
            };
        }
        let mut done = 0;
        while done < items.len() {
            let at = |n: usize| if back { items.len() - 1 - n } else { n };
            let mut text = Vec::new();
            let mut taken = 0;
            while done + taken < items.len() {
                let mut piece = Vec::new();
                if !self.text(&items[at(done + taken)], &mut piece) {
                    break;
                }
                if back {
                    piece.reverse();
                }
                text.extend(piece);
                taken += 1;
            }
            if text.len() > 1 {
                if back {
                    text.reverse();
                }
                let (at, len) = self.literal(&text);
                self.push(if back {
                    Op::LiteralBack { at, len }
                } else if text.iter().any(|t| t.0 != t.1) {
                    Op::LiteralEither { at, len }
                } else {
                    Op::Literal { at, len }
                });
                done += taken;
                continue;
            }
            let i = at(done);
            done += 1;
            match &items[i] {
                Ir::Unit(c) => {
                    self.push(if back { Op::UnitBack(*c) } else { Op::Unit(*c) });
                }
                Ir::Set(id) => {
                    let op = self.set_op(*id, back);
                    self.push(op);
                }
                item => self.emit(item, &follows[i], back),
            }
        }
    }

    fn set_op(&mut self, id: u32, back: bool) -> Op {
        if !back {
            if let Some((a, b)) = self.made[id as usize].two {
                return Op::Two(a, b);
            }
        }
        let class = self.class_of(id);
        match (self.classes[class as usize].points, back) {
            (false, false) => Op::Class(class),
            (true, false) => Op::ClassPoint(class),
            (false, true) => Op::ClassBack(class),
            (true, true) => Op::ClassPointBack(class),
        }
    }

    /// `looped` is what may follow the loop these are the body of, when they
    /// are the whole body of an endless one.
    fn emit_alt(&mut self, items: &[Ir], follow: &Follow, back: bool, looped: Option<&First>) {
        let firsts: Vec<First> = if back {
            vec![First::ANY; items.len()]
        } else {
            items
                .iter()
                .map(|item| self.first(item, &follow.first))
                .collect()
        };
        let mut ends = Vec::new();
        let switch = items.len() > 2 && firsts.iter().any(|f| *f != First::ANY);
        let mut starts = Vec::new();
        let at = switch.then(|| self.push(Op::Switch(self.switches.len() as u32)));
        if switch {
            // Holds the place, since alternatives may have switches too.
            self.switches.push(Switch {
                lists: Vec::new(),
                by_byte: Box::new([0; 256]),
                by_unit: Box::new([]),
                other: 0,
                end: 0,
            });
        }
        for (i, item) in items.iter().enumerate() {
            starts.push(self.here());
            let last = i + 1 == items.len();
            let mut fork = None;
            if !switch && !last {
                let rest = firsts[i + 1..]
                    .iter()
                    .fold(First::NEVER, |all, f| all.or(f));
                let table = self.table(firsts[i], rest);
                fork = Some(self.push(Op::Fork { other: 0, table }));
            }
            let run = looped.and_then(|exit| self.absorbed(item, i, &firsts, exit));
            if let Some(single) = run {
                self.runs.push(Run {
                    single,
                    min: 1,
                    max: INFINITE,
                    greedy: true,
                    settled: true,
                    next: follow.first,
                    next_unit: None,
                });
                self.push(Op::Run(self.runs.len() as u32 - 1));
            } else {
                self.emit(item, follow, back);
            }
            if !last {
                ends.push(self.push(Op::Jump(0)));
            }
            if let Some(fork) = fork {
                self.land(fork);
            }
        }
        for end in ends {
            self.land(end);
        }
        if let Some(Op::Switch(n)) = at.map(|at| self.code[at]) {
            self.switches[n as usize] = switch_table(&firsts, &starts);
        }
    }

    /// In a loop like `(?:[^"\\]|\\.)*`, an alternative of one character that
    /// nothing else in the loop or after it could take is as well matched as
    /// many times as it goes in one step.
    fn absorbed(&mut self, item: &Ir, at: usize, firsts: &[First], exit: &First) -> Option<Single> {
        let single = self.single(item)?;
        let others = firsts
            .iter()
            .enumerate()
            .filter(|f| f.0 != at)
            .fold(*exit, |all, f| all.or(f.1));
        let mut common = others.and(&firsts[at]);
        common.end = false;
        common.is_never().then_some(single)
    }

    fn emit_look(&mut self, behind: bool, negate: bool, body: &Ir) {
        if let Some(class) = self.class_for(body) {
            self.push(if behind {
                Op::PeekBack { class, negate }
            } else {
                Op::Peek { class, negate }
            });
            return;
        }
        let mut text = Vec::new();
        let plain = match body {
            Ir::Seq(items) => items.iter().all(|item| self.text(item, &mut text)),
            item => self.text(item, &mut text),
        };
        if plain {
            let (at, len) = self.literal(&text);
            self.push(if behind {
                Op::PeekTextBack { at, len, negate }
            } else {
                Op::PeekText { at, len, negate }
            });
            return;
        }
        if negate {
            let register = self.register();
            let start = self.push(Op::NotStart { register, next: 0 });
            self.emit(body, &ACCEPT, behind);
            self.push(Op::NotEnd(register));
            self.land(start);
        } else {
            // The height of the stack, and the position to return to.
            let register = self.register();
            self.register();
            self.push(Op::LookStart(register));
            self.emit(body, &ACCEPT, behind);
            self.push(Op::LookEnd(register));
        }
    }

    fn emit_repeat(
        &mut self,
        body: &Ir,
        (min, max): (u32, u32),
        greedy: bool,
        (first, last): (u32, u32),
        follow: &Follow,
        back: bool,
    ) {
        // In a run of a single captured character only the last capture
        // survives. Match the earlier characters as a run, leaving the last
        // one to the normal group instructions. The run must be able to give
        // characters back even when the whole repetition ends the pattern.
        if !back && max == INFINITE && min <= 1 {
            if let Ir::Group(_, ch) = body {
                if let Some(single) = self.single(ch) {
                    let empty = (min == 0).then(|| self.fork(greedy, NONE));
                    self.emit_run(ch, single, (0, INFINITE), greedy, &UNKNOWN, false);
                    self.emit(body, follow, false);
                    if let Some(fork) = empty {
                        self.land(fork);
                    }
                    return;
                }
            }
        }
        if let Some(single) = self.single(body) {
            let points = matches!(single, Single::Class(c) if self.classes[c as usize].points);
            // A lazy run keeps its limit as a position, which a count of
            // characters of two widths does not give.
            if greedy || !points || max == INFINITE {
                self.emit_run(body, single, (min, max), greedy, follow, back);
                return;
            }
        }
        let (inner, table_in, table_out);
        if back {
            inner = UNKNOWN;
            table_in = First::ANY;
            table_out = First::ANY;
        } else {
            let enter = self.first(body, &follow.first);
            let again = enter.or(&follow.first);
            inner = Follow {
                first: again,
                sure: false,
            };
            table_in = self.first(body, &again);
            table_out = follow.first;
        }
        let may_be_empty = shortest(body) == 0;
        let clear = last > first && max > 1;
        let clear = clear.then_some(Op::Clear {
            from: first * 2,
            to: last * 2,
        });
        let table = if greedy {
            self.table(table_in, table_out)
        } else {
            self.table(table_out, table_in)
        };
        if (min, max) == (0, 1) {
            let fork = self.fork(greedy, table);
            let place = may_be_empty.then(|| self.register());
            if let Some(place) = place {
                self.push(Op::Save(place));
            }
            let after = Follow {
                first: follow.first,
                sure: follow.sure && !may_be_empty,
            };
            self.emit(body, &after, back);
            if let Some(place) = place {
                self.push(Op::Progress(place));
            }
            self.land(fork);
            return;
        }
        if max == INFINITE && min <= 1 {
            let place = may_be_empty.then(|| self.register());
            let fork = (min == 0).then(|| self.fork(greedy, table));
            let mut skip = None;
            if let (Some(place), 1) = (place, min) {
                // The one required round may be empty.
                self.push(Op::Clear {
                    from: place,
                    to: place + 1,
                });
                skip = Some(self.push(Op::Jump(0)));
            }
            let top = self.here();
            if let Some(place) = place {
                self.push(Op::Save(place));
            }
            if let Some(skip) = skip {
                self.land(skip);
            }
            if let Some(clear) = clear {
                self.push(clear);
            }
            match body {
                Ir::Alt(items) if !back => self.emit_alt(items, &inner, back, Some(&follow.first)),
                body => self.emit(body, &inner, back),
            }
            if let Some(place) = place {
                self.push(Op::Progress(place));
            }
            self.push(if greedy {
                Op::ForkTo { other: top, table }
            } else {
                Op::Fork { other: top, table }
            });
            if let Some(fork) = fork {
                self.land(fork);
            }
            return;
        }
        let register = self.register();
        let place = if may_be_empty { self.register() } else { NONE };
        let n = self.counts.len() as u32;
        self.counts.push(Counted {
            register,
            place,
            min,
            max,
            greedy,
            exit: 0,
            table,
        });
        self.push(Op::CountStart(n));
        let top = self.here();
        self.push(Op::Count(n));
        self.push(Op::CountEnter(n));
        if let Some(clear) = clear {
            self.push(clear);
        }
        self.emit(body, &inner, back);
        if may_be_empty {
            self.push(Op::CountProgress(n));
        }
        self.push(Op::Jump(top));
        self.counts[n as usize].exit = self.here();
    }

    /// The choice at the top of a loop: into the body, which comes next, or
    /// past it.
    fn fork(&mut self, greedy: bool, table: u32) -> usize {
        self.push(if greedy {
            Op::Fork { other: 0, table }
        } else {
            Op::ForkTo { other: 0, table }
        })
    }

    fn emit_run(
        &mut self,
        body: &Ir,
        single: Single,
        (min, max): (u32, u32),
        greedy: bool,
        follow: &Follow,
        back: bool,
    ) {
        let mut common = self.first(body, &First::NEVER).and(&follow.first);
        common.end = false;
        // When nothing the run takes can come after it, only the longest run
        // can work, greedy or not.
        let split = !back && common.is_never();
        let settled = split || follow.sure || min == max;
        self.runs.push(Run {
            single,
            min,
            max,
            greedy: greedy || (split && !follow.sure),
            settled,
            next: follow.first,
            // Under the Unicode flags the second half of a pair has to be told
            // from a lone one, which a search for the unit would not do.
            next_unit: follow
                .first
                .only()
                .filter(|c| !self.unicode || !(0xDC00..0xE000).contains(c)),
        });
        let n = self.runs.len() as u32 - 1;
        self.push(if back { Op::RunBack(n) } else { Op::Run(n) });
    }

    /// Picks the fastest way to find where a match could start.
    fn start(&self, ir: &Ir) -> Start {
        if starts_at(ir, false) {
            return Start::Text;
        }
        if starts_at(ir, true) {
            return Start::Line;
        }
        if let Some(everything) = self.takes_line(ir) {
            return Start::AfterLine { everything };
        }
        let first_op = self.code.iter().find(|op| !matches!(op, Op::Save(_)));
        let literal = match first_op {
            Some(&(Op::Literal { at, len } | Op::LiteralEither { at, len })) => {
                Some((at, len, false))
            }
            Some(&Op::PeekTextBack {
                at,
                len: len @ 2..,
                negate: false,
            }) => Some((at, len, true)),
            _ => None,
        };
        if let Some((at, len, behind)) = literal {
            let (at, len) = (at as usize, len as usize);
            let mut order: Vec<usize> = (0..len.min(16)).collect();
            order.sort_by_key(|&i| {
                commonness(self.literals[at + i]) + commonness(self.others[at + i])
            });
            let (one, two) = (order[0].min(order[1]), order[0].max(order[1]));
            return Start::Literal {
                at,
                len,
                one,
                two,
                behind,
            };
        }
        self.filter(ir)
    }

    fn filter(&self, ir: &Ir) -> Start {
        let ahead = self.ahead(ir, &[First::ANY; AHEAD], 0);
        let first = ahead[0];
        // After a word boundary, a first character that is certainly part of
        // a word means the one before is not, and the other way round.
        let boundary = match ir {
            Ir::Seq(items) => items.first(),
            ir => Some(ir),
        };
        let mut places = Vec::new();
        if let Some(&Ir::Boundary { negate, folded }) = boundary {
            let mut words = First::of(&unicode::words(false));
            let mut others = First::of(&unicode::words(false).complement());
            others.end = true;
            if folded {
                // Two wide letters are in words then; which ones is not
                // worth telling apart.
                words.wide = First::ANY.wide;
            }
            let inside = first.and(&others).is_never();
            if inside || first.and(&words).is_never() {
                places.push(if inside == negate { words } else { others });
            }
        }
        let lead = places.len();
        let depth = AHEAD
            - ahead
                .iter()
                .rev()
                .take_while(|f| f.end && f.is_full())
                .count();
        places.extend_from_slice(&ahead[..depth]);
        if places.is_empty() {
            return Start::Any;
        }
        let mut filter = Filter {
            lead,
            depth,
            bits: [0; 256],
            wide: Vec::new(),
            end: 0,
            rare: None,
        };
        for (i, place) in places.iter().enumerate() {
            for (c, bits) in filter.bits.iter_mut().enumerate() {
                *bits |= u8::from(place.has(c as u32)) << i;
            }
            filter.end |= u8::from(place.end) << i;
        }
        let ranges = places.iter().flat_map(|p| p.wide).filter(|r| r.0 <= r.1);
        let mut edges: Vec<u16> = ranges.flat_map(|r| [r.0, r.1.saturating_add(1)]).collect();
        edges.push(u16::MAX);
        edges.sort_unstable();
        edges.dedup();
        for edge in edges {
            let mut bits = 0;
            for (i, place) in places.iter().enumerate() {
                bits |= u8::from(place.has(u32::from(edge))) << i;
            }
            filter.wide.push((edge, bits));
        }
        // Searching for a place that few units fit goes many units at a time;
        // when they are common it would stop too often to pay off.
        let mut best = 50;
        for (i, place) in ahead[..depth]
            .iter()
            .enumerate()
            .take_while(|(_, f)| !f.end)
        {
            let weight = (0..256)
                .filter(|&c| place.has(c))
                .map(|c| frequency(c as u16))
                .sum::<u32>()
                + place
                    .wide
                    .iter()
                    .map(|r| u32::from(r.1.saturating_sub(r.0)).min(200) / 8)
                    .sum::<u32>();
            let spans = place.spans();
            if weight < best && spans.len() <= 4 {
                best = weight;
                filter.rare = Some((i, Spans::narrow(&spans), Spans::new(&spans)));
            }
        }
        Start::Filter(Box::new(filter))
    }

    /// The same as [`Compiler::first`] for the next few units, one entry for
    /// each. Loops inside loops would make this slow, so from some depth on it
    /// says that anything may come.
    fn ahead(&self, ir: &Ir, next: &Ahead, depth: u32) -> Ahead {
        let any = First::ANY;
        let never = [First::NEVER; AHEAD];
        let shift = |first: First, next: &Ahead| [first, next[0], next[1], next[2]];
        let or = |a: Ahead, b: &Ahead| std::array::from_fn(|i| a[i].or(&b[i]));
        match ir {
            Ir::Empty | Ir::Boundary { .. } | Ir::Start(_) => *next,
            Ir::Unit(c) => shift(First::unit(*c), next),
            Ir::Pair(high, low) => shift(First::unit(*high), &shift(First::unit(*low), next)),
            Ir::Set(id) => {
                let first = self.set_first(*id);
                let one = shift(first, next);
                if self.needs_points(&self.sets[*id as usize]) {
                    let low = First::wide(0xDC00, 0xDFFF);
                    or(one, &shift(first, &shift(low, next)))
                } else {
                    one
                }
            }
            Ir::Seq(items) => {
                // In a long row of what may be left out the end could come
                // first too, but knowing that is not worth the time.
                let (near, next) = match items.get(..FAR) {
                    Some(near) => (near, &[any; AHEAD]),
                    None => (&items[..], next),
                };
                near.iter()
                    .rev()
                    .fold(*next, |next, item| self.ahead(item, &next, depth))
            }
            Ir::Alt(items) => items
                .iter()
                .fold(never, |all, item| or(all, &self.ahead(item, next, depth))),
            Ir::Group(_, body) => self.ahead(body, next, depth),
            Ir::Look {
                behind: false,
                negate: false,
                body,
            } if depth < 2 => {
                let inside = self.ahead(body, &[any; AHEAD], depth + 1);
                std::array::from_fn(|i| inside[i].and(&next[i]))
            }
            Ir::Look { .. } => *next,
            Ir::Repeat { body, min, max, .. } => {
                if depth > 1 || shortest(body) == 0 {
                    return [self.first(ir, &next[0]), any, any, any];
                }
                // Every round consumes something, so after as many rounds as
                // there are places the rest is out of sight.
                let mut result = [any; AHEAD];
                for round in (0..AHEAD as u32).rev() {
                    let after = if round < *max {
                        self.ahead(body, &result, depth + 1)
                    } else {
                        never
                    };
                    result = if round >= *min {
                        or(after, next)
                    } else {
                        after
                    };
                }
                result
            }
            Ir::End(line) => {
                let mut ends = if *line {
                    First::of(&unicode::line_ends())
                } else {
                    First::NEVER
                };
                ends.end = true;
                let beyond = if *line { any } else { ends };
                std::array::from_fn(|i| next[i].and(if i == 0 { &ends } else { &beyond }))
            }
            Ir::BackRef { .. } => [any; AHEAD],
        }
    }

    /// A unit that every match contains (or another in its place), the least
    /// common one there is, with how common it is.
    fn needed(&self, ir: &Ir) -> Option<(u8, u16, u16)> {
        let mut text = Vec::new();
        if self.text(ir, &mut text) {
            let units = text
                .into_iter()
                .map(|(a, b)| (commonness(a).max(commonness(b)), a, b));
            return units.min();
        }
        match ir {
            Ir::Seq(items) => items.iter().filter_map(|item| self.needed(item)).min(),
            Ir::Group(_, body) | Ir::Repeat { body, min: 1.., .. } => self.needed(body),
            _ => None,
        }
    }

    /// Whether the pattern begins with an endless run of "anything" (true for
    /// the kind that takes line ends).
    fn takes_line(&self, ir: &Ir) -> Option<bool> {
        match ir {
            Ir::Seq(items) => items.first().and_then(|item| self.takes_line(item)),
            Ir::Repeat {
                body,
                min: 0,
                max: INFINITE,
                ..
            } => {
                let set = self.as_set(body)?;
                let missing = set.complement();
                if missing.ranges().iter().all(|r| r.0 > 0xFFFF) {
                    Some(true)
                } else if missing.intersect(&CodeSet::of(&[(0, 0xFFFF)])) == unicode::line_ends() {
                    Some(false)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// How often a unit turns up in typical text, roughly: looking for the rarest
/// one of a literal finds the fewest false starts.
fn commonness(c: u16) -> u8 {
    match c {
        0x20 | 0x65 | 0x74 | 0x61 => 9,
        0x6F | 0x69 | 0x6E | 0x73 | 0x72 => 8,
        0x6C | 0x64 | 0x63 | 0x75 | 0x70 | 0x6D | 0x68 => 7,
        0x61..=0x7A => 5,
        0x30..=0x39 | 0x0A | 0x22 | 0x2E | 0x2C | 0x3C | 0x3E | 0x2F | 0x3D | 0x2D => 6,
        0x41..=0x5A => 3,
        0xD800..=0xDFFF => 6,
        0x100.. => 4,
        _ => 2,
    }
}

/// The share of typical text a unit makes up, in thousandths.
fn frequency(c: u16) -> u32 {
    match commonness(c) {
        _ if (0x30..0x3A).contains(&c) => 3,
        9 => 85,
        8 => 60,
        7 => 28,
        6 => 8,
        5 => 12,
        3 => 2,
        _ => 0,
    }
}

fn turned(set: CodeSet, negate: bool) -> CodeSet {
    if negate {
        set.complement()
    } else {
        set
    }
}

fn sequence(mut items: Vec<Ir>) -> Ir {
    items.retain(|item| *item != Ir::Empty);
    match items.len() {
        0 => Ir::Empty,
        1 => items.swap_remove(0),
        _ => Ir::Seq(items),
    }
}

/// Fewest units a piece consumes.
fn shortest(ir: &Ir) -> u32 {
    match ir {
        Ir::Unit(_) | Ir::Set(_) => 1,
        Ir::Pair(..) => 2,
        Ir::Seq(items) => items
            .iter()
            .fold(0, |n, item| n.saturating_add(shortest(item))),
        Ir::Alt(items) => items.iter().map(shortest).min().unwrap_or(0),
        Ir::Group(_, body) => shortest(body),
        Ir::Repeat { body, min, .. } => shortest(body).saturating_mul(*min),
        _ => 0,
    }
}

/// Never consumes anything.
fn zero_width(ir: &Ir) -> bool {
    match ir {
        Ir::Empty | Ir::Look { .. } | Ir::Start(_) | Ir::End(_) | Ir::Boundary { .. } => true,
        Ir::Group(_, body) | Ir::Repeat { body, .. } => zero_width(body),
        Ir::Seq(items) | Ir::Alt(items) => items.iter().all(zero_width),
        _ => false,
    }
}

/// Always matches one way or another.
fn certain(ir: &Ir) -> bool {
    match ir {
        Ir::Empty | Ir::Repeat { min: 0, .. } => true,
        Ir::Group(_, body) => certain(body),
        Ir::Seq(items) => items.iter().all(certain),
        Ir::Alt(items) => items.iter().any(certain),
        _ => false,
    }
}

/// Whether every way through begins with `^`, of the given kind.
fn starts_at(ir: &Ir, line: bool) -> bool {
    match ir {
        Ir::Start(kind) => *kind == line,
        Ir::Seq(items) => items.first().is_some_and(|item| starts_at(item, line)),
        Ir::Alt(items) => items.iter().all(|item| starts_at(item, line)),
        Ir::Group(_, body) => starts_at(body, line),
        Ir::Repeat { body, min: 1.., .. } => starts_at(body, line),
        _ => false,
    }
}

/// For each unit that can come next, the alternatives that could take it, in
/// order.
fn switch_table(firsts: &[First], starts: &[u32]) -> Switch {
    let mut lists: Vec<Box<[u32]>> = Vec::new();
    let mut known: HashMap<Vec<u32>, u16> = HashMap::new();
    let mut list = |wanted: &dyn Fn(&First) -> bool| -> u16 {
        let all: Vec<u32> = firsts
            .iter()
            .zip(starts)
            .filter(|(f, _)| wanted(f))
            .map(|(_, &at)| at)
            .collect();
        *known.entry(all).or_insert_with_key(|all| {
            lists.push(all.clone().into());
            lists.len() as u16 - 1
        })
    };
    let mut by_byte = Box::new([0_u16; 256]);
    for (c, entry) in by_byte.iter_mut().enumerate() {
        *entry = list(&|f| f.has(c as u32));
    }
    // Alternatives that begin with one particular wide unit are told apart.
    let alone = |f: &First| f.wide[0].0 == f.wide[0].1 && f.wide[1] == UNUSED;
    let mut points: Vec<u16> = firsts
        .iter()
        .filter(|f| alone(f))
        .map(|f| f.wide[0].0)
        .collect();
    points.sort_unstable();
    points.dedup();
    points.truncate(1024);
    let by_unit = points
        .iter()
        .map(|&c| (c, list(&|f| f.has(u32::from(c)))))
        .collect();
    let other =
        list(&|f| f.wide[0] != UNUSED && !(alone(f) && points.binary_search(&f.wide[0].0).is_ok()));
    let end = list(&|f| f.end);
    Switch {
        lists,
        by_byte,
        by_unit,
        other,
        end,
    }
}

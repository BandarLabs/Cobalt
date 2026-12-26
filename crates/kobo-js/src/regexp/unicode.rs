//! Sets of characters, the Unicode properties behind `\p`, and the two ways
//! the language compares letters without regard to case.
//!
//! The big tables come from `regex-syntax`, which carries Unicode 16. The
//! language follows the latest version, so `tables.rs` holds what version 17
//! changed and it is applied on top.

use super::tables;
use regex_syntax::ast::{self, Ast, ClassUnicodeKind, ClassUnicodeOpKind, Position, Span};
use regex_syntax::hir::{translate::Translator, Class, ClassUnicode, ClassUnicodeRange, HirKind};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

/// The last code point.
pub const MAX: u32 = 0x10_FFFF;

/// A set of code points: sorted ranges that neither touch nor overlap, both
/// ends included. Equal sets have equal ranges.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct CodeSet {
    ranges: Vec<(u32, u32)>,
}

impl CodeSet {
    pub fn all() -> CodeSet {
        CodeSet {
            ranges: vec![(0, MAX)],
        }
    }
    pub fn of(ranges: &[(u32, u32)]) -> CodeSet {
        CodeSet::from_ranges(ranges.to_vec())
    }
    pub fn from_ranges(mut ranges: Vec<(u32, u32)>) -> CodeSet {
        if ranges
            .windows(2)
            .any(|w| w[0].1.saturating_add(1) >= w[1].0)
        {
            ranges.sort_unstable();
            let mut kept = 0;
            for i in 1..ranges.len() {
                let (lo, hi) = ranges[i];
                if lo <= ranges[kept].1.saturating_add(1) {
                    ranges[kept].1 = ranges[kept].1.max(hi);
                } else {
                    kept += 1;
                    ranges[kept] = (lo, hi);
                }
            }
            ranges.truncate(kept + 1);
        }
        CodeSet { ranges }
    }
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }
    pub fn contains(&self, c: u32) -> bool {
        let at = self.ranges.partition_point(|r| r.1 < c);
        self.ranges.get(at).is_some_and(|r| r.0 <= c)
    }
    pub fn union(&self, other: &CodeSet) -> CodeSet {
        let mut ranges = self.ranges.clone();
        ranges.extend_from_slice(&other.ranges);
        CodeSet::from_ranges(ranges)
    }
    #[must_use]
    pub fn complement(&self) -> CodeSet {
        let mut ranges = Vec::with_capacity(self.ranges.len() + 1);
        let mut next = 0;
        for &(lo, hi) in &self.ranges {
            if lo > next {
                ranges.push((next, lo - 1));
            }
            next = hi + 1;
        }
        if next <= MAX {
            ranges.push((next, MAX));
        }
        CodeSet { ranges }
    }
    pub fn intersect(&self, other: &CodeSet) -> CodeSet {
        let (a, b) = (&self.ranges, &other.ranges);
        let (mut i, mut j) = (0, 0);
        let mut ranges = Vec::new();
        while i < a.len() && j < b.len() {
            let lo = a[i].0.max(b[j].0);
            let hi = a[i].1.min(b[j].1);
            if lo <= hi {
                ranges.push((lo, hi));
            }
            if a[i].1 < b[j].1 {
                i += 1;
            } else {
                j += 1;
            }
        }
        CodeSet { ranges }
    }
    pub fn subtract(&self, other: &CodeSet) -> CodeSet {
        self.intersect(&other.complement())
    }
    /// In one of the two and not in both.
    fn differ(&self, other: &CodeSet) -> CodeSet {
        self.union(other).subtract(&self.intersect(other))
    }
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.ranges.iter().flat_map(|&(lo, hi)| lo..=hi)
    }
}

pub fn digits() -> CodeSet {
    CodeSet::of(&[(48, 57)])
}

/// WhiteSpace and LineTerminator together, which is what `\s` means.
pub fn spaces() -> CodeSet {
    CodeSet::of(&[
        (9, 13),
        (32, 32),
        (0xA0, 0xA0),
        (0x1680, 0x1680),
        (0x2000, 0x200A),
        (0x2028, 0x2029),
        (0x202F, 0x202F),
        (0x205F, 0x205F),
        (0x3000, 0x3000),
        (0xFEFF, 0xFEFF),
    ])
}

/// `\w`. With the ignore-case and Unicode flags together two letters outside
/// ASCII fold into it.
pub fn words(folded: bool) -> CodeSet {
    let ascii = [(48, 57), (65, 90), (95, 95), (97, 122)];
    let mut set = CodeSet::of(&ascii);
    if folded {
        set.ranges.extend([(0x17F, 0x17F), (0x212A, 0x212A)]);
    }
    set
}

pub fn line_ends() -> CodeSet {
    CodeSet::of(&[(10, 10), (13, 13), (0x2028, 0x2029)])
}

/// A property named by `\p{...}`, already checked against the specification's
/// tables.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Property {
    Binary(&'static str),
    Category(&'static str),
    Script(&'static str),
    ScriptExtensions(&'static str),
    /// A property of strings; only the v flag knows these.
    Strings(&'static str),
}

/// Finds a name in one of the name tables, where each entry lists a property's
/// long name and then its other spellings. Matching is exact: the language
/// does not allow the loose spellings Unicode permits elsewhere.
fn find(table: &'static str, name: &str) -> Option<&'static str> {
    if name.is_empty() || name.contains([',', ' ']) {
        return None;
    }
    table
        .split(' ')
        .find(|entry| entry.split(',').any(|n| n == name))
        .map(|entry| entry.split(',').next().unwrap_or(entry))
}

/// The property a `\p{name}` or `\p{name=value}` refers to, if it exists.
pub fn property(name: &str, value: Option<&str>, strings: bool) -> Option<Property> {
    match value {
        Some(value) => match name {
            "General_Category" | "gc" => find(tables::CATEGORIES, value).map(Property::Category),
            "Script" | "sc" => find(tables::SCRIPTS, value).map(Property::Script),
            "Script_Extensions" | "scx" => {
                find(tables::SCRIPTS, value).map(Property::ScriptExtensions)
            }
            _ => None,
        },
        None => find(tables::CATEGORIES, name)
            .map(Property::Category)
            .or_else(|| find(tables::BINARY, name).map(Property::Binary))
            .or_else(|| {
                if strings {
                    find(tables::STRINGS, name).map(Property::Strings)
                } else {
                    None
                }
            }),
    }
}

/// One property's table out of `regex-syntax`. Building the syntax tree by
/// hand keeps that crate's parser out of the binary.
fn lookup(name: &str, value: &str) -> Option<CodeSet> {
    let at = Position::new(0, 1, 1);
    let class = ast::ClassUnicode {
        span: Span::new(at, at),
        negated: false,
        kind: if value.is_empty() {
            ClassUnicodeKind::Named(name.to_owned())
        } else {
            ClassUnicodeKind::NamedValue {
                op: ClassUnicodeOpKind::Equal,
                name: name.to_owned(),
                value: value.to_owned(),
            }
        },
    };
    let hir = Translator::new()
        .translate("", &Ast::class_unicode(class))
        .ok()?;
    match hir.kind() {
        HirKind::Class(Class::Unicode(class)) => {
            let ranges = class
                .ranges()
                .iter()
                .map(|r| (u32::from(r.start()), u32::from(r.end())));
            Some(CodeSet::from_ranges(ranges.collect()))
        }
        // A property of a single character comes back as text.
        HirKind::Literal(text) => {
            let text = std::str::from_utf8(&text.0).ok()?;
            Some(CodeSet::from_ranges(
                text.chars().map(|c| (u32::from(c), u32::from(c))).collect(),
            ))
        }
        _ => None,
    }
}

/// What the newest Unicode version changed about a property.
fn update(kind: &str, name: &str) -> CodeSet {
    let mut ranges = Vec::new();
    for line in tables::NEWER.split('\n') {
        let Some((names, codes)) = line.split_once(':') else {
            continue;
        };
        let applies = names.split(';').any(|group| {
            let mut names = group.split(',');
            names.next() == Some(kind) && names.any(|n| n == name)
        });
        if !applies {
            continue;
        }
        let mut last = 0;
        for code in codes.split(' ') {
            let (gap, more) = code.split_once('+').unwrap_or((code, "0"));
            let lo = last + u32::from_str_radix(gap, 16).unwrap_or(0);
            last = lo + u32::from_str_radix(more, 16).unwrap_or(0);
            ranges.push((lo, last));
        }
    }
    CodeSet::from_ranges(ranges)
}

fn load(property: Property) -> CodeSet {
    let surrogates = CodeSet::of(&[(0xD800, 0xDFFF)]);
    let category = |name: &'static str| property_set(Property::Category(name));
    let all = |names: &[&'static str]| {
        let ranges = names.iter().flat_map(|name| category(name).ranges.clone());
        CodeSet::from_ranges(ranges.collect())
    };
    let base = |kind: &str, name: &str, value: &str| {
        let (key, set) = if value.is_empty() {
            (name, lookup(name, ""))
        } else {
            (value, lookup(name, value))
        };
        set.unwrap_or_default().differ(&update(kind, key))
    };
    match property {
        Property::Binary("ASCII") => CodeSet::of(&[(0, 127)]),
        Property::Binary("Any") => CodeSet::all(),
        Property::Binary("Assigned") => category("Unassigned").complement(),
        // Not in the dependency; what case folding and ignorable characters
        // do not explain is in the table of updates.
        Property::Binary(name @ "Changes_When_NFKC_Casefolded") => {
            property_set(Property::Binary("Changes_When_Casefolded"))
                .union(&property_set(Property::Binary(
                    "Default_Ignorable_Code_Point",
                )))
                .differ(&update("b", name))
        }
        Property::Binary(name) => base("b", name, ""),
        Property::Category("Surrogate") => surrogates,
        Property::Category("Unassigned") => base("g", "gc", "Unassigned").subtract(&surrogates),
        // The groups are made of their members, which keeps the table of
        // updates short.
        Property::Category("Cased_Letter") => {
            all(&["Uppercase_Letter", "Lowercase_Letter", "Titlecase_Letter"])
        }
        Property::Category("Letter") => all(&["Cased_Letter", "Modifier_Letter", "Other_Letter"]),
        Property::Category("Mark") => all(&["Nonspacing_Mark", "Spacing_Mark", "Enclosing_Mark"]),
        Property::Category("Number") => all(&["Decimal_Number", "Letter_Number", "Other_Number"]),
        Property::Category("Punctuation") => all(&[
            "Connector_Punctuation",
            "Dash_Punctuation",
            "Open_Punctuation",
            "Close_Punctuation",
            "Initial_Punctuation",
            "Final_Punctuation",
            "Other_Punctuation",
        ]),
        Property::Category("Symbol") => all(&[
            "Math_Symbol",
            "Currency_Symbol",
            "Modifier_Symbol",
            "Other_Symbol",
        ]),
        Property::Category("Other") => all(&[
            "Control",
            "Format",
            "Surrogate",
            "Private_Use",
            "Unassigned",
        ]),
        Property::Category(name) => base("g", "gc", name),
        // By definition what no script claims.
        Property::Script("Unknown") | Property::ScriptExtensions("Unknown") => {
            all(&["Unassigned", "Private_Use", "Surrogate"])
        }
        Property::Script(name) => base("s", "sc", name),
        Property::ScriptExtensions(name) => base("x", "scx", name),
        Property::Strings(_) => CodeSet::default(),
    }
}

thread_local! {
    static LOADED: RefCell<HashMap<Property, Rc<CodeSet>>> = RefCell::new(HashMap::new());
}

/// The code points with a property. Kept once looked up, because pages build
/// the same expression again and again.
pub fn property_set(property: Property) -> Rc<CodeSet> {
    LOADED.with(|loaded| {
        if let Some(set) = loaded.borrow().get(&property) {
            return set.clone();
        }
        let set = Rc::new(load(property));
        loaded.borrow_mut().insert(property, set.clone());
        set
    })
}

/// The strings of a property of strings, those of one code point included.
pub fn property_strings(name: &str) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    match name {
        "Basic_Emoji" => {
            let emoji = property_set(Property::Binary("Emoji"));
            let shown = property_set(Property::Binary("Emoji_Presentation"));
            let parts = property_set(Property::Binary("Emoji_Component"));
            let flags = CodeSet::of(&[(0x1F1E6, 0x1F1FF)]);
            out.extend(shown.subtract(&flags).iter().map(|c| vec![c]));
            out.extend(
                emoji
                    .subtract(&shown)
                    .subtract(&parts)
                    .iter()
                    .map(|c| vec![c, 0xFE0F]),
            );
        }
        "Emoji_Keycap_Sequence" => {
            out.extend(
                "#*0123456789"
                    .chars()
                    .map(|c| vec![u32::from(c), 0xFE0F, 0x20E3]),
            );
        }
        "RGI_Emoji_Modifier_Sequence" => {
            for base in property_set(Property::Binary("Emoji_Modifier_Base")).iter() {
                out.extend(tables::TONES.map(|tone| vec![base, tone]));
            }
        }
        "RGI_Emoji_Flag_Sequence" => {
            let letter = |b: u8| 0x1F1E6 + u32::from(b - b'A');
            for group in tables::FLAGS.split(' ') {
                let (first, rest) = group.as_bytes().split_at(1);
                out.extend(rest.iter().map(|&b| vec![letter(first[0]), letter(b)]));
            }
        }
        "RGI_Emoji_Tag_Sequence" => {
            for region in ["gbeng", "gbsct", "gbwls"] {
                let mut text = vec![0x1F3F4];
                text.extend(region.bytes().map(|b| 0xE0000 + u32::from(b)));
                text.push(0xE007F);
                out.push(text);
            }
        }
        "RGI_Emoji_ZWJ_Sequence" => {
            for template in tables::JOINED.split_ascii_whitespace() {
                expand(template, &mut out);
            }
        }
        "RGI_Emoji" => {
            for part in tables::STRINGS.split(' ').filter(|&n| n != "RGI_Emoji") {
                out.extend(property_strings(part));
            }
        }
        _ => {}
    }
    out
}

/// Writes out the emoji a template in [`tables::JOINED`] stands for.
fn expand(template: &str, out: &mut Vec<Vec<u32>>) {
    let build = |first: Option<u32>, second: Option<u32>, plain: bool| -> Vec<u32> {
        let mut text = Vec::new();
        let mut after_tone = false;
        let mut seen = 0;
        for c in template.chars() {
            match c {
                '+' => text.push(0x200D),
                '~' => text.push(0xFE0F),
                '*' | '#' | '?' | '!' => {
                    // `!` stands in place of the variation selector the
                    // untoned form carries.
                    if plain {
                        if c == '!' {
                            text.push(0xFE0F);
                        }
                    } else {
                        text.extend(if seen == 0 { first } else { second });
                        after_tone = true;
                    }
                    seen += 1;
                }
                c => text.push(u32::from(c)),
            }
        }
        debug_assert!(plain || after_tone || first.is_none());
        text
    };
    if template.contains(['?', '!']) {
        out.push(build(None, None, true));
    }
    let slots = template.chars().filter(|c| "*#?!".contains(*c)).count();
    match slots {
        0 => out.push(build(None, None, true)),
        1 => out.extend(tables::TONES.map(|tone| build(Some(tone), None, false))),
        _ => {
            for a in tables::TONES {
                for b in tables::TONES {
                    // `#` in second place means the two tones differ.
                    if a != b || !template.contains('#') {
                        out.push(build(Some(a), Some(b), false));
                    }
                }
            }
        }
    }
}

/// Letters that count as equal without regard to case, as groups. Every
/// member maps to the group's representative; characters that only equal
/// themselves are absent.
pub struct CaseMap {
    /// Sorted by character.
    to_group: Vec<(u32, u32)>,
    /// The same pairs turned round, sorted by representative.
    members: Vec<(u32, u32)>,
}

impl CaseMap {
    fn new(mut to_group: Vec<(u32, u32)>) -> CaseMap {
        to_group.sort_unstable();
        to_group.dedup();
        let mut members: Vec<(u32, u32)> = to_group.iter().map(|&(c, group)| (group, c)).collect();
        members.sort_unstable();
        CaseMap { to_group, members }
    }

    /// The representative of a character's group.
    pub fn group(&self, c: u32) -> u32 {
        self.to_group
            .binary_search_by_key(&c, |e| e.0)
            .map_or(c, |at| self.to_group[at].1)
    }

    fn members(&self, group: u32) -> impl Iterator<Item = u32> + '_ {
        let from = self.members.partition_point(|e| e.0 < group);
        self.members[from..]
            .iter()
            .take_while(move |e| e.0 == group)
            .map(|e| e.1)
    }
}

/// The uppercase and lowercase pairs the newest Unicode version added.
fn newer_case() -> impl Iterator<Item = (u32, u32)> {
    tables::NEWER_CASE
        .iter()
        .flat_map(|&(upper, lower, n)| (0..n).map(move |i| (upper + i, lower + i)))
}

/// A letter in the other case, for those newer than the standard library.
#[cold]
pub fn newer_other(c: u32, upper: bool) -> u32 {
    let pair = newer_case().find(|p| c == if upper { p.1 } else { p.0 });
    pair.map_or(c, |p| if upper { p.0 } else { p.1 })
}

/// Comparing without case the way expressions without the Unicode flags do:
/// by the simple uppercase form, except that nothing outside ASCII may equal
/// something inside it.
fn upper_map() -> &'static CaseMap {
    static MAP: OnceLock<CaseMap> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut pairs = Vec::new();
        for c in property_set(Property::Binary("Changes_When_Uppercased"))
            .iter()
            .take_while(|&c| c < 0x10000)
        {
            let Some(from) = char::from_u32(c) else {
                continue;
            };
            let mut upper = from.to_uppercase();
            let mut to = upper.next().map_or(c, u32::from);
            // A letter whose uppercase form is longer than one unit stays.
            if upper.next().is_some() || to > 0xFFFF {
                continue;
            }
            if to == c {
                to = newer_case().find(|p| p.1 == c).map_or(c, |p| p.0);
            }
            if to != c && (c < 128 || to >= 128) {
                pairs.extend([(c, to), (to, to)]);
            }
        }
        CaseMap::new(pairs)
    })
}

/// Comparing without case the way the Unicode flags ask for: simple case
/// folding.
fn fold_map() -> &'static CaseMap {
    static MAP: OnceLock<CaseMap> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut pairs = Vec::new();
        for c in property_set(Property::Binary("Changes_When_Casemapped")).iter() {
            let Some(c) = char::from_u32(c) else { continue };
            let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
            if class.try_case_fold_simple().is_err() {
                continue;
            }
            let group = class.ranges().first().map_or(c, ClassUnicodeRange::start);
            if class.ranges().len() > 1
                || class.ranges().first().is_some_and(|r| r.start() != r.end())
            {
                pairs.push((u32::from(c), u32::from(group)));
            }
        }
        for (upper, lower) in newer_case() {
            pairs.retain(|p| p.0 != upper && p.0 != lower);
            pairs.extend([(upper, upper), (lower, upper)]);
        }
        CaseMap::new(pairs)
    })
}

fn case_map(unicode: bool) -> &'static CaseMap {
    if unicode {
        fold_map()
    } else {
        upper_map()
    }
}

/// The form in which two characters are compared when case does not matter.
/// Only good for comparing with another result of this function.
pub fn canonical(c: u32, unicode: bool) -> u32 {
    match c {
        0x41..=0x5A => c,
        0x61..=0x7A => c - 32,
        0..=0x7F => c,
        _ => match case_map(unicode).group(c) {
            // The two letters that fold into ASCII.
            group @ 0x61..=0x7A => group - 32,
            group => group,
        },
    }
}

/// Every character equal to one in `set` when case does not matter, `set`
/// itself included.
pub fn close(set: &CodeSet, unicode: bool) -> CodeSet {
    let mut ranges = set.ranges.clone();
    // The common case first: ASCII letters need no table.
    for (from, to) in [(0x41_u32, 0x61_u32), (0x61, 0x41)] {
        for &(lo, hi) in set.ranges.iter().take_while(|r| r.0 < 128) {
            let (lo, hi) = (lo.max(from), hi.min(from + 25));
            if lo <= hi {
                ranges.push((lo - from + to, hi - from + to));
            }
        }
    }
    if unicode {
        for (outside, inside) in [(0x17F, 0x73), (0x212A, 0x6B)] {
            if set.contains(inside) || set.contains(inside - 32) {
                ranges.push((outside, outside));
            }
        }
    }
    if set.ranges.last().is_some_and(|r| r.1 >= 128) {
        let map = case_map(unicode);
        let mut groups = Vec::new();
        for &(lo, hi) in &set.ranges {
            let from = map.to_group.partition_point(|e| e.0 < lo);
            groups.extend(
                map.to_group[from..]
                    .iter()
                    .take_while(|e| e.0 <= hi)
                    .map(|e| e.1),
            );
        }
        groups.sort_unstable();
        groups.dedup();
        for group in groups {
            ranges.extend(map.members(group).map(|c| (c, c)));
        }
    }
    ranges.sort_unstable();
    CodeSet::from_ranges(ranges)
}

/// Whether a character may start a group name.
pub fn name_start(c: u32) -> bool {
    match char::from_u32(c) {
        Some('$' | '_' | 'a'..='z' | 'A'..='Z') => true,
        Some('\0'..='\x7F') | None => false,
        Some(_) => property_set(Property::Binary("ID_Start")).contains(c),
    }
}

/// Whether a character may continue a group name.
pub fn name_part(c: u32) -> bool {
    match char::from_u32(c) {
        Some('$' | '_' | 'a'..='z' | 'A'..='Z' | '0'..='9' | '\u{200C}' | '\u{200D}') => true,
        Some('\0'..='\x7F') | None => false,
        Some(_) => property_set(Property::Binary("ID_Continue")).contains(c),
    }
}

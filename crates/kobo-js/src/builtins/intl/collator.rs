//! `Intl.Collator`, and comparing and changing the case of strings by
//! language.

use super::{
    alloc, bound, coerce_options, held, instance, read_locales, resolve, usual, Key, Report,
};
use crate::atom::View;
use crate::builtins::string::{collate, collate_by, Order};
use crate::value::{Res, Str, Value};
use crate::vm::{Call, Vm};
use std::rc::Rc;

pub struct Collator {
    locale: String,
    usage: &'static str,
    sensitivity: &'static str,
    collation: String,
    numeric: bool,
    case_first: String,
    order: Order,
}

/// Letters that have a place of their own in the alphabet: each word is a
/// letter and those that follow it.
#[inline(never)]
fn alphabet(language: &str) -> &'static str {
    match language {
        "sv" | "fi" => "zåäö",
        "da" | "nb" | "no" => "zæøå",
        "es" => "nñ",
        "pl" => "aą cć eę lł nń oó sś zźż",
        "cs" => "cč rř sš zž",
        "sk" => "aä cč oô sš zž",
        "hr" => "cčć dđ sš zž",
        "hu" => "oö uü",
        "ro" => "aăâ iî sș tț",
        "tr" => "cç gğ hı oö sş uü",
        _ => "",
    }
}

/// The orders of a language besides its usual one.
#[inline(never)]
pub fn collations(language: &str) -> &'static [&'static str] {
    match language {
        "de" => &["eor", "phonebk"],
        _ => &["eor"],
    }
}

impl Collator {
    #[inline(never)]
    fn read(vm: &mut Vm, locales: Value, options: Value) -> Res<Collator> {
        let requested = read_locales(vm, locales)?;
        let options = coerce_options(vm, options)?;
        let usage = options.choice(vm, "usage", &["sort", "search"], "sort")?;
        options.matcher(vm)?;
        let collation = options.keyword(vm, "collation")?;
        let numeric = options.switch(vm, "numeric")?;
        let firsts = ["upper", "lower", "false"];
        let case_first = options.one_of(vm, "caseFirst", &firsts)?;
        let numeric = numeric.map(|n| if n { "true" } else { "false" });
        let keys = [
            Key {
                name: "co",
                option: collation.as_deref(),
                known: &|l, v| collations(l.language).contains(&v).then(|| v.to_owned()),
            },
            Key {
                name: "kf",
                option: case_first,
                known: &|_, v| firsts.contains(&v).then(|| v.to_owned()),
            },
            Key {
                name: "kn",
                option: numeric,
                known: &|_, v| match v {
                    "" | "true" => Some("true".to_owned()),
                    "false" => Some(v.to_owned()),
                    _ => None,
                },
            },
        ];
        let found = resolve(vm, &requested, &keys);
        let [collation, case_first, numeric]: [String; 3] =
            found.values.try_into().unwrap_or_default();
        let levels = ["base", "accent", "case", "variant"];
        let sensitivity = options.choice(vm, "sensitivity", &levels, "variant")?;
        let skip = options.switch(vm, "ignorePunctuation")?;
        let skip = skip.unwrap_or(found.data.language == "th");
        let numeric = numeric == "true";
        let order = Order {
            alphabet: alphabet(found.data.language),
            // Whoever looks for `AE` is glad to find `Ä`.
            phonebook: collation == "phonebk" || usage == "search" && found.data.language == "de",
            numeric,
            skip_marks: skip,
            accents: matches!(sensitivity, "accent" | "variant"),
            cases: matches!(sensitivity, "case" | "variant"),
            upper_first: case_first == "upper",
        };
        Ok(Collator {
            locale: found.locale,
            usage,
            sensitivity,
            collation: if collation.is_empty() {
                "default".into()
            } else {
                collation
            },
            numeric,
            case_first: if case_first.is_empty() {
                "false".into()
            } else {
                case_first
            },
            order,
        })
    }
}

#[inline(never)]
fn compare_strings(vm: &mut Vm, a: Str, b: Str, order: Option<&Order>) -> Res<Value> {
    vm.heap.flatten(a);
    vm.heap.flatten(b);
    let len = vm.heap.str_len(a).max(vm.heap.str_len(b));
    vm.reserve(len.saturating_mul(32))?;
    let (a, b) = (vm.heap.peek(a), vm.heap.peek(b));
    let result = match order {
        Some(order) => collate_by(a, b, order),
        None => collate(a, b),
    };
    Ok(Value::int(result as i32))
}

#[inline(never)]
pub fn construct(vm: &mut Vm, c: &Call) -> Res<Value> {
    let proto = super::service_proto(vm, c, |i| i.intl_collator_proto)?;
    let collator = Collator::read(vm, c.arg(vm, 0), c.arg(vm, 1))?;
    Ok(alloc(vm, proto, Rc::new(collator)))
}

/// The getter `compare`.
pub fn compare(vm: &mut Vm, c: &Call) -> Res<Value> {
    instance::<Collator>(vm, c, "Collator.prototype.compare")?;
    Ok(bound(vm, c.this, 2, compare_bound))
}
fn compare_bound(vm: &mut Vm, c: &Call) -> Res<Value> {
    let this = vm.captured(c, 0);
    let Some(collator) = held::<Collator>(vm, this) else {
        return Ok(Value::UNDEFINED);
    };
    let (a, b) = (c.arg(vm, 0), c.arg(vm, 1));
    let a = vm.to_string(a)?;
    vm.root(a.into());
    let b = vm.to_string(b)?;
    compare_strings(vm, a, b, Some(&collator.order))
}

#[inline(never)]
pub fn resolved_options(vm: &mut Vm, c: &Call) -> Res<Value> {
    let f = instance::<Collator>(vm, c, "Collator.prototype.resolvedOptions")?;
    let mut out = Report::new(vm);
    out.text(vm, "locale", &f.locale);
    out.text(vm, "usage", f.usage);
    out.text(vm, "sensitivity", f.sensitivity);
    out.value(vm, "ignorePunctuation", f.order.skip_marks.into());
    out.text(vm, "collation", &f.collation);
    out.value(vm, "numeric", f.numeric.into());
    out.text(vm, "caseFirst", &f.case_first);
    Ok(out.done())
}

/// `String.prototype.localeCompare` with everything it was given.
pub(crate) fn locale_compare(
    vm: &mut Vm,
    a: Str,
    b: Str,
    locales: Value,
    options: Value,
) -> Res<Value> {
    if locales.is_undefined() && options.is_undefined() {
        // Sorting a list calls this again and again.
        let plain = &*vm.locale == "en-US" || alphabet(usual(vm).0.language).is_empty();
        if plain {
            return compare_strings(vm, a, b, None);
        }
    }
    let collator = Collator::read(vm, locales, options)?;
    compare_strings(vm, a, b, Some(&collator.order))
}

/// The language whose own capitals apply to a call of `toLocaleUpperCase` or
/// `toLocaleLowerCase`, if it has any: Turkish and its neighbour, Lithuanian,
/// Greek.
pub(crate) fn map_case(vm: &mut Vm, s: Str, locales: Value, upper: bool) -> Res<Option<Vec<u16>>> {
    let requested = read_locales(vm, locales)?;
    let language = match requested.first() {
        Some(tag) => tag.language.clone(),
        None => vm.locale.split('-').next().unwrap_or_default().to_owned(),
    };
    let turkish = matches!(language.as_str(), "tr" | "az");
    if !turkish && language != "lt" && !(upper && language == "el") {
        return Ok(None);
    }
    let units = vm.heap.view(s).to_units();
    Ok(Some(own_case(&language, &units, upper)))
}
fn own_case(language: &str, units: &[u16], upper: bool) -> Vec<u16> {
    if language == "el" {
        return upper_greek(units);
    }
    // Half a pair stands for itself, in a place no letter uses.
    let text: Vec<u32> = char::decode_utf16(units.iter().copied())
        .map(|c| c.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from))
        .collect();
    let mut out = Vec::with_capacity(units.len() + 4);
    let mut push = |c: u32| match char::from_u32(c) {
        Some(c) => out.extend_from_slice(c.encode_utf16(&mut [0; 2])),
        None => out.push(c as u16),
    };
    match (language != "lt", upper) {
        // The only difference is the dot on a capital I.
        (true, true) => text
            .iter()
            .for_each(|&c| push(if c == u32::from(b'i') { 0x130 } else { c })),
        (true, false) => lower_turkish(&text, push),
        (false, true) => upper_lithuanian(&text, push),
        (false, false) => lower_lithuanian(&text, push),
    }
    map_rest(&out, upper)
}

const DOT: u32 = 0x307;

#[inline(never)]
fn class(c: u32) -> u8 {
    char::from_u32(c).map_or(0, unicode_normalization::char::canonical_combining_class)
}
/// Whether a dot follows with nothing but marks below the letter between.
fn before_dot(rest: &[u32]) -> bool {
    let next = rest.iter().find(|&&u| !matches!(class(u), 1..=229 | 231..));
    next == Some(&DOT)
}
/// Whether a mark above the letter follows.
#[inline(never)]
fn more_above(rest: &[u32]) -> bool {
    rest.iter()
        .take_while(|&&u| class(u) != 0)
        .any(|&u| class(u) == 230)
}

#[inline(never)]
fn map_rest(units: &[u16], upper: bool) -> Vec<u16> {
    crate::builtins::string::change_case(View::Wide(units), upper)
}

fn lower_turkish(text: &[u32], mut push: impl FnMut(u32)) {
    let mut skip = false;
    for (i, &c) in text.iter().enumerate() {
        match c {
            0x130 => push(u32::from(b'i')),
            0x49 if before_dot(&text[i + 1..]) => {
                push(u32::from(b'i'));
                skip = true;
                continue;
            }
            0x49 => push(0x131),
            DOT if skip => {
                skip = false;
                continue;
            }
            _ => push(c),
        }
        if class(c) == 0 {
            skip = false;
        }
    }
}
/// Letters with a dot that gives way to other marks: first and last of each
/// row.
const SOFT_DOTTED: [(u32, u32); 32] = [
    (0x69, 0x6A),
    (0x12F, 0x12F),
    (0x249, 0x249),
    (0x268, 0x268),
    (0x29D, 0x29D),
    (0x2B2, 0x2B2),
    (0x3F3, 0x3F3),
    (0x456, 0x456),
    (0x458, 0x458),
    (0x1D62, 0x1D62),
    (0x1D96, 0x1D96),
    (0x1DA4, 0x1DA4),
    (0x1DA8, 0x1DA8),
    (0x1E2D, 0x1E2D),
    (0x1ECB, 0x1ECB),
    (0x2071, 0x2071),
    (0x2148, 0x2149),
    (0x2C7C, 0x2C7C),
    (0x1D422, 0x1D423),
    (0x1D456, 0x1D457),
    (0x1D48A, 0x1D48B),
    (0x1D4BE, 0x1D4BF),
    (0x1D4F2, 0x1D4F3),
    (0x1D526, 0x1D527),
    (0x1D55A, 0x1D55B),
    (0x1D58E, 0x1D58F),
    (0x1D5C2, 0x1D5C3),
    (0x1D5F6, 0x1D5F7),
    (0x1D62A, 0x1D62B),
    (0x1D65E, 0x1D65F),
    (0x1D692, 0x1D693),
    (0x1DF1A, 0x1DF1A),
];
fn upper_lithuanian(text: &[u32], mut push: impl FnMut(u32)) {
    // A dot kept on a small letter below other marks goes with the capital.
    let mut dotted = false;
    for &c in text {
        if c == DOT && dotted {
            dotted = false;
            continue;
        }
        match class(c) {
            0 => {
                let soft = |r: &(u32, u32)| (r.0..=r.1).contains(&c);
                dotted = SOFT_DOTTED.iter().any(soft) || matches!(c, 0x1E04C..=0x1E04D | 0x1E068);
            }
            230 => dotted = false,
            _ => {}
        }
        push(c);
    }
}
fn lower_lithuanian(text: &[u32], mut push: impl FnMut(u32)) {
    for (i, &c) in text.iter().enumerate() {
        let small: &[u32] = match c {
            0xCC => &[0x69, DOT, 0x300],
            0xCD => &[0x69, DOT, 0x301],
            0x128 => &[0x69, DOT, 0x303],
            0x49 if more_above(&text[i + 1..]) => &[0x69, DOT],
            0x4A if more_above(&text[i + 1..]) => &[0x6A, DOT],
            0x12E if more_above(&text[i + 1..]) => &[0x12F, DOT],
            _ => &[c],
        };
        small.iter().for_each(|c| push(*c));
    }
}
fn upper_greek(units: &[u16]) -> Vec<u16> {
    use unicode_normalization::UnicodeNormalization;
    // Greek capitals carry no accents.
    let text = String::from_utf16_lossy(units);
    let mut out = String::with_capacity(text.len());
    let mut greek = false;
    for c in text.nfd() {
        let accent = matches!(
            c,
            '\u{300}'
                | '\u{301}'
                | '\u{304}'
                | '\u{306}'
                | '\u{313}'
                | '\u{314}'
                | '\u{342}'
                | '\u{343}'
        );
        if greek && accent {
            continue;
        }
        if !unicode_normalization::char::is_combining_mark(c) {
            greek = matches!(c, '\u{370}'..='\u{3FF}' | '\u{1F00}'..='\u{1FFF}');
        }
        out.push(c);
    }
    let units: Vec<u16> = out.nfc().collect::<String>().encode_utf16().collect();
    map_rest(&units, true)
}

/// Used in tests to compare without an engine.
#[cfg(test)]
fn order_of(language: &str) -> Order {
    Order {
        alphabet: alphabet(language),
        phonebook: false,
        numeric: false,
        skip_marks: false,
        accents: true,
        cases: true,
        upper_first: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    fn cmp(a: &str, b: &str, order: &Order) -> Ordering {
        let (a, b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
        collate_by(View::Wide(&a), View::Wide(&b), order)
    }

    #[test]
    fn letters_stand_where_the_alphabet_has_them() {
        assert_eq!(cmp("ö", "z", &order_of("en")), Ordering::Less);
        assert_eq!(cmp("ö", "z", &order_of("sv")), Ordering::Greater);
        assert_eq!(cmp("Ä", "ö", &order_of("sv")), Ordering::Less);
        assert_eq!(cmp("ñu", "nz", &order_of("es")), Ordering::Greater);
        assert_eq!(cmp("ña", "o", &order_of("es")), Ordering::Less);
    }

    #[test]
    fn numbers_inside_text_can_be_compared_by_value() {
        let order = Order {
            numeric: true,
            ..order_of("en")
        };
        assert_eq!(cmp("page 2", "page 10", &order), Ordering::Less);
        assert_eq!(cmp("page 2", "page 10", &order_of("en")), Ordering::Greater);
        assert_eq!(cmp("007", "7a", &order), Ordering::Less);
        assert_eq!(
            cmp("a100000000000000000000", "a99999999999999999999", &order),
            Ordering::Greater
        );
    }

    #[test]
    fn accents_and_capitals_can_be_left_out() {
        let base = Order {
            accents: false,
            cases: false,
            ..order_of("en")
        };
        assert_eq!(cmp("Élan", "elan", &base), Ordering::Equal);
        let case = Order {
            accents: false,
            ..order_of("en")
        };
        assert_eq!(cmp("élan", "elan", &case), Ordering::Equal);
        assert_eq!(cmp("Elan", "elan", &case), Ordering::Greater);
        let skip = Order {
            skip_marks: true,
            ..order_of("en")
        };
        assert_eq!(cmp("co-op", "coop", &skip), Ordering::Equal);
    }

    #[test]
    fn turkish_keeps_its_two_letters_i_apart() {
        let map = |language: &str, s: &str, upper: bool| {
            let units: Vec<u16> = s.encode_utf16().collect();
            String::from_utf16(&own_case(language, &units, upper)).expect("text")
        };
        assert_eq!(map("tr", "istanbul ı", true), "İSTANBUL I");
        assert_eq!(map("tr", "DIŞ İL", false), "dış il");
        assert_eq!(map("el", "καλημέρα", true), "ΚΑΛΗΜΕΡΑ");
        assert_eq!(map("lt", "J\u{300} 𝐀", false), "j\u{307}\u{300} 𝐀");
    }
}

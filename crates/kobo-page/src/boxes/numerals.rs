//! Ways of counting that a page makes itself, with `@counter-style` or
//! `symbols()`, and those of other scripts.

use super::{lists, ready, tongues};
use crate::css::cascade;
use crate::css::rules::What;
use crate::css::value::{tokens, Cur};
use kobo_dom::token::Token;
use kobo_dom::NodeId;
use kobo_js::Vm;
use std::borrow::Cow;

/// How numbers are put together from the signs there are.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum System {
    /// The signs over and over again.
    Cyclic,
    /// Each sign once, from this number on.
    Fixed(i32),
    /// The first sign is a zero.
    Numeric,
    /// As letters count: after the last one come two.
    Alphabetic,
    /// After the last one each sign is there twice, then three times.
    Symbolic,
    Additive,
}
#[derive(Clone, PartialEq, Debug)]
pub struct Numerals {
    system: System,
    signs: Vec<String>,
    /// What each sign is worth, for those that are added up.
    worth: Vec<(i32, String)>,
    negative: [String; 2],
    prefix: String,
    suffix: String,
    /// The numbers it is for, `None` for those the system can write.
    range: Option<Vec<[i32; 2]>>,
    pad: (usize, String),
    /// Who writes what this one cannot.
    fallback: String,
    /// A way that is known by its name writes the numbers, and only what goes
    /// around them is said here.
    by: Option<String>,
}
impl Default for Numerals {
    fn default() -> Numerals {
        Numerals {
            system: System::Symbolic,
            signs: Vec::new(),
            worth: Vec::new(),
            negative: ["-".into(), String::new()],
            prefix: String::new(),
            suffix: ". ".into(),
            range: None,
            pad: (0, String::new()),
            fallback: "decimal".into(),
            by: None,
        }
    }
}
/// So many signs are the most that one number is written with.
const LONGEST: usize = 60;
/// So many ways of counting may lean on each other.
const DEEPEST: usize = 8;

/// Scripts that count in tens with digits of their own.
const DIGITS: &[(&str, &str)] = &[
    ("arabic-indic", "٠١٢٣٤٥٦٧٨٩"),
    ("bengali", "০১২৩৪৫৬৭৮৯"),
    ("cjk-decimal", "〇一二三四五六七八九"),
    ("devanagari", "०१२३४५६७८९"),
    ("gujarati", "૦૧૨૩૪૫૬૭૮૯"),
    ("gurmukhi", "੦੧੨੩੪੫੬੭੮੯"),
    ("kannada", "೦೧೨೩೪೫೬೭೮೯"),
    ("cambodian", "០១២៣៤៥៦៧៨៩"),
    ("khmer", "០១២៣៤៥៦៧៨៩"),
    ("lao", "໐໑໒໓໔໕໖໗໘໙"),
    ("malayalam", "൦൧൨൩൪൫൬൭൮൯"),
    ("mongolian", "᠐᠑᠒᠓᠔᠕᠖᠗᠘᠙"),
    ("myanmar", "၀၁၂၃၄၅၆၇၈၉"),
    ("oriya", "୦୧୨୩୪୫୬୭୮୯"),
    ("persian", "۰۱۲۳۴۵۶۷۸۹"),
    ("tamil", "௦௧௨௩௪௫௬௭௮௯"),
    ("telugu", "౦౧౨౩౪౫౬౭౮౯"),
    ("thai", "๐๑๒๓๔๕๖๗๘๙"),
    ("tibetan", "༠༡༢༣༤༥༦༧༨༩"),
    ("urdu", "۰۱۲۳۴۵۶۷۸۹"),
];
/// And those that count with their letters.
const LETTERS: &[(&str, &str)] = &[
    // Without the form of sigma that ends words.
    ("lower-greek", "αβγδεζηθικλμνξοπρστυφχψω"),
    ("hangul", "가나다라마바사아자차카타파하"),
    ("hangul-consonant", "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ"),
    ("ethiopic-halehame", "ሀለሐመሠረሰቀበተኀነአከወዐዘየደገጠጰጸፀፈፐ"),
    (
        "ethiopic-halehame-am",
        "ሀለሐመሠረሰሸቀበተቸኀነኘአከኸወዐዘዠየደጀገጠጨጰጸፀፈፐ",
    ),
    ("ethiopic-halehame-ti-er", "ሀለሐመረሰሸቀቐበተቸነኘአከኸወዐዘዠየደጀገጠጨጰጸፈፐ"),
    (
        "ethiopic-halehame-ti-et",
        "ሀለሐመሠረሰሸቀቐበተቸኀነኘአከኸወዐዘዠየደጀገጠጨጰጸፀፈፐ",
    ),
    (
        "hiragana",
        "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん",
    ),
    (
        "katakana",
        "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン",
    ),
    (
        "hiragana-iroha",
        "いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす",
    ),
    (
        "katakana-iroha",
        "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス",
    ),
];
/// Those that have so many signs and no more.
const FEW: &[(&str, &str)] = &[
    ("cjk-earthly-branch", "子丑寅卯辰巳午未申酉戌亥"),
    ("cjk-heavenly-stem", "甲乙丙丁戊己庚辛壬癸"),
];
/// Letters that stand for numbers and are added up, from one on: nine ones,
/// nine tens and so on.
const SUMS: &[(&str, &str, i32)] = &[
    (
        "ancient-tamil",
        "௧ ௨ ௩ ௪ ௫ ௬ ௭ ௮ ௯ ௰ ௨௰ ௩௰ ௪௰ ௫௰ ௬௰ ௭௰ ௮௰ ௯௰ ௱ ௨௱ ௩௱ ௪௱ ௫௱ ௬௱ ௭௱ ௮௱ ௯௱ ௲ ௨௲ ௩௲ ௪௲ ௫௲ ௬௲ ௭௲ ௮௲ ௯௲",
        9999,
    ),
    ("greek-lower-ancient", "αβγδεϛζηθικλμνξοπϟρστυφχψωϡ", 999),
    (
        "greek-lower-modern",
        "α β γ δ ε στ ζ η θ ι κ λ μ ν ξ ο π ϟ ρ σ τ υ φ χ ψ ω ϡ",
        999,
    ),
    ("greek-upper-ancient", "ΑΒΓΔΕϚΖΗΘΙΚΛΜΝΞΟΠϞΡΣΤΥΦΧΨΩϠ", 999),
    (
        "greek-upper-modern",
        "Α Β Γ Δ Ε ΣΤ Ζ Η Θ Ι Κ Λ Μ Ν Ξ Ο Π Ϟ Ρ Σ Τ Υ Φ Χ Ψ Ω Ϡ",
        999,
    ),
    ("armenian", "ԱԲԳԴԵԶԷԸԹԺԻԼԽԾԿՀՁՂՃՄՅՆՇՈՉՊՋՌՍՎՏՐՑՒՓՔ", 9999),
    ("upper-armenian", "ԱԲԳԴԵԶԷԸԹԺԻԼԽԾԿՀՁՂՃՄՅՆՇՈՉՊՋՌՍՎՏՐՑՒՓՔ", 9999),
    (
        "lower-armenian",
        "աբգդեզէըթժիլխծկհձղճմյնշոչպջռսվտրցւփք",
        9999,
    ),
    ("georgian", "აბგდევზჱთიკლმნჲოპჟრსტჳფქღყშჩცძწჭხჴჯჰჵ", 19_999),
    ("hebrew", "אבגדהוזחטיכלמנסעפצקרשת", 10_999),
];

/// Each letter by itself, or what stands between spaces.
fn letters(t: &str) -> Vec<String> {
    match t.contains(' ') {
        true => t.split(' ').map(String::from).collect(),
        false => t.chars().map(String::from).collect(),
    }
}
impl Numerals {
    /// One that is known without any sheet.
    fn known(name: &str) -> Option<Numerals> {
        let of = |all: &[(&str, &str)]| all.iter().find(|x| x.0 == name).map(|x| letters(x.1));
        if let Some((system, signs, prefix, suffix)) = ready::ready(name) {
            return Some(Numerals {
                system,
                signs: letters(signs),
                prefix: prefix.into(),
                suffix: suffix.into(),
                ..Numerals::default()
            });
        }
        if let Some((worth, most, suffix)) = ready::added(name) {
            return Some(Numerals {
                system: System::Additive,
                worth: worth.iter().map(|w| (w.0, w.1.into())).collect(),
                range: Some(vec![[1, most]]),
                suffix: suffix.into(),
                ..Numerals::default()
            });
        }
        let is_eastern = |n: &str| {
            let first = ["cjk-", "hiragana", "katakana"];
            first.iter().any(|s| n.starts_with(s))
        };
        let suffix = match name {
            "urdu" => "\u{6d4} ",
            n if n.starts_with("ethiopic-halehame") => "\u{1366}",
            n if is_eastern(n) => "\u{3001}",
            _ => ". ",
        };
        let mut n = Numerals {
            suffix: suffix.into(),
            ..Numerals::default()
        };
        if let Some((below, after)) = tongues::around(name) {
            n.by = Some(name.into());
            n.negative[0] = below.into();
            n.suffix = after.into();
            match name {
                "ethiopic-numeric" => n.range = Some(vec![[1, i32::MAX]]),
                "nko-ordinal" => {}
                _ => n.fallback = "cjk-decimal".into(),
            }
        } else if let Some(signs) = of(DIGITS) {
            (n.system, n.signs) = (System::Numeric, signs);
            if name == "cjk-decimal" {
                n.range = Some(vec![[0, i32::MAX]]);
            }
        } else if let Some(signs) = of(FEW) {
            (n.system, n.signs) = (System::Fixed(1), signs);
            n.fallback = "cjk-decimal".into();
        } else if let Some(signs) = of(LETTERS) {
            (n.system, n.signs) = (System::Alphabetic, signs);
        } else {
            let (_, all, most) = SUMS.iter().find(|x| x.0 == name)?;
            let one = |(i, c): (usize, String)| {
                let ten = 10i32.pow((i / 9) as u32);
                (ten * (i % 9 + 1) as i32, c)
            };
            n.worth = letters(all).into_iter().enumerate().map(one).collect();
            n.worth.reverse();
            if name == "hebrew" {
                // Thousands are the letters of the ones with a stroke.
                let ones = all.chars().take(10).zip(1..);
                n.worth
                    .extend(ones.map(|(c, i): (char, i32)| (i * 1000, format!("{c}\u{5f3}"))));
                // These two would spell the name of God.
                n.worth.push((16, "טז".into()));
                n.worth.push((15, "טו".into()));
                n.worth.sort_by_key(|x| std::cmp::Reverse(x.0));
            }
            (n.system, n.range) = (System::Additive, Some(vec![[1, *most]]));
        }
        Some(n)
    }
    /// One of those that every list knows, for another that leans on it.
    fn simple(name: &str) -> Numerals {
        if let Some(sign) = lists::shape(name) {
            return Numerals {
                system: System::Cyclic,
                signs: vec![sign.into()],
                suffix: " ".into(),
                ..Numerals::default()
            };
        }
        let mut n = Numerals {
            by: Some(name.into()),
            ..Numerals::default()
        };
        match name {
            "decimal-leading-zero" => {
                n.by = Some("decimal".into());
                n.pad = (2, "0".into());
            }
            "lower-roman" | "upper-roman" => n.range = Some(vec![[1, 3999]]),
            "lower-alpha" | "lower-latin" | "upper-alpha" | "upper-latin" => {
                n.range = Some(vec![[1, i32::MAX]]);
            }
            _ => {}
        }
        n
    }
    /// The one of a name in a document. `None` for those that every list knows.
    pub fn named(vm: &mut Vm, doc: NodeId, name: &str) -> Option<Numerals> {
        Self::found(vm, doc, name, 0)
    }
    fn found(vm: &mut Vm, doc: NodeId, name: &str, depth: usize) -> Option<Numerals> {
        let name = usual_name(name);
        let name = &*name;
        let Some(rule) = cascade::counter_style(vm, doc, name) else {
            return match name.starts_with("symbols(") {
                true => Self::of_signs(name),
                false => Self::known(name),
            };
        };
        let What::CounterStyle { body, .. } = &rule.what else {
            return None;
        };
        if depth > DEEPEST {
            return None;
        }
        let all: Vec<(&str, String)> = {
            let b = body.get();
            let names = [
                "system",
                "symbols",
                "additive-symbols",
                "negative",
                "prefix",
                "suffix",
                "range",
                "pad",
                "fallback",
            ];
            names.map(|n| (n, b.value(n))).into()
        };
        let of = |n: &str| all.iter().find(|a| a.0 == n).map_or("", |a| &*a.1);
        let system = of("system");
        let mut n = Numerals::default();
        let mut words = system.split(' ');
        match words.next().unwrap_or("") {
            "cyclic" => n.system = System::Cyclic,
            "numeric" => n.system = System::Numeric,
            "alphabetic" => n.system = System::Alphabetic,
            "additive" => n.system = System::Additive,
            "fixed" => {
                let from = words.next().and_then(|w| w.parse().ok());
                n.system = System::Fixed(from.unwrap_or(1));
            }
            "extends" => {
                let other = words.next().unwrap_or("decimal").to_string();
                n = Self::found(vm, doc, &other, depth + 1)
                    .unwrap_or_else(|| Numerals::simple(&other.to_ascii_lowercase()));
            }
            _ => {}
        }
        if !system.starts_with("extends") {
            n.signs = signs(of("symbols"));
            let toks = tokens(of("additive-symbols"));
            for mut c in crate::scene::read::parts(&toks) {
                let (mut worth, mut sign) = (0, String::new());
                while let Some(t) = c.next() {
                    match t {
                        // Only something worked out can come to less than nothing.
                        Token::Number(x) => worth = (x.value as i32).max(0),
                        t => sign = sign_of(t).unwrap_or(sign),
                    }
                }
                n.worth.push((worth, sign));
            }
            // One with too few signs is none.
            let has_enough = match n.system {
                System::Alphabetic | System::Numeric => n.signs.len() > 1,
                System::Additive => !n.worth.is_empty(),
                _ => !n.signs.is_empty(),
            };
            if !has_enough {
                return Self::known(name);
            }
        }
        let has = |name: &str| !of(name).is_empty();
        if has("negative") {
            let mut all = signs(of("negative")).into_iter();
            n.negative = [0; 2].map(|_| all.next().unwrap_or_default());
        }
        for (name, to) in [("prefix", &mut n.prefix), ("suffix", &mut n.suffix)] {
            if has(name) {
                *to = signs(of(name)).concat();
            }
        }
        if has("pad") {
            let toks = tokens(of("pad"));
            for t in &toks {
                match &t.t {
                    Token::Number(x) => n.pad.0 = (x.value as usize).min(LONGEST),
                    t => n.pad.1 = sign_of(t).unwrap_or_default(),
                }
            }
        }
        if has("range") && of("range") != "auto" {
            let one = |r: &str| {
                let mut ends = r.split_whitespace();
                let mut end = |far| ends.next().map_or(far, |w| w.parse().unwrap_or(far));
                [end(i32::MIN), end(i32::MAX)]
            };
            n.range = Some(of("range").split(',').map(one).collect());
        }
        if has("fallback") {
            n.fallback = of("fallback").to_string();
        }
        Some(n)
    }
    /// `symbols(cyclic "*" "+")`, which stands where a name would.
    fn of_signs(t: &str) -> Option<Numerals> {
        let toks = tokens(t);
        Some(Self::of_those(&Cur::new(&toks).enter()?))
    }
    /// The same for what stands in its brackets.
    pub fn of_those(inner: &Cur) -> Numerals {
        let mut n = Numerals {
            suffix: " ".into(),
            ..Numerals::default()
        };
        for t in inner.toks {
            match &t.t {
                Token::Ident(w) => {
                    n.system = match &**w {
                        "cyclic" => System::Cyclic,
                        "numeric" => System::Numeric,
                        "alphabetic" => System::Alphabetic,
                        "fixed" => System::Fixed(1),
                        _ => System::Symbolic,
                    }
                }
                t => n.signs.extend(sign_of(t)),
            }
        }
        n
    }
    /// A number alone, as a counter in a text has it.
    pub fn write(&self, vm: &mut Vm, doc: NodeId, i: i32) -> String {
        self.written(vm, doc, i, 0)
    }
    fn written(&self, vm: &mut Vm, doc: NodeId, i: i32, depth: usize) -> String {
        if let Some(t) = self.own(i) {
            return t;
        }
        let other = match depth < DEEPEST {
            true => Self::named(vm, doc, &self.fallback),
            false => None,
        };
        match other {
            Some(o) => o.written(vm, doc, i, depth + 1),
            None => lists::written(i, &usual_name(&self.fallback)),
        }
    }
    /// The same as the mark of an item, with what goes around it.
    pub fn mark(&self, vm: &mut Vm, doc: NodeId, i: i32) -> String {
        let t = self.write(vm, doc, i);
        format!("{}{t}{}", self.prefix, self.suffix)
    }
    /// `None` for a number that it has no way to write.
    fn own(&self, i: i32) -> Option<String> {
        use System::*;
        let within = |r: &[i32; 2]| r[0] <= i && i <= r[1];
        let by_itself = match self.system {
            _ if self.by.is_some() => true,
            Alphabetic | Symbolic => i >= 1,
            Additive => i >= 0,
            _ => true,
        };
        if !self
            .range
            .as_ref()
            .map_or(by_itself, |r| r.iter().any(within))
        {
            return None;
        }
        let signed = !matches!(self.system, Cyclic | Fixed(_)) || self.by.is_some();
        let size = if signed { i.unsigned_abs() } else { 0 };
        let count = self.signs.len();
        let mut out: Vec<&str> = Vec::new();
        let text;
        match self.system {
            _ if self.by.is_some() => {
                let by = self.by.as_deref().unwrap_or("decimal");
                text = match tongues::around(by) {
                    Some(_) => tongues::say(by, size)?,
                    None => lists::written(i32::try_from(size).unwrap_or(i32::MAX), by),
                };
                out.push(&text);
            }
            Cyclic => {
                let at = (i64::from(i) - 1).rem_euclid(i64::try_from(count).ok()?.max(1));
                out.push(self.signs.get(at as usize)?);
            }
            Fixed(from) => {
                let at = usize::try_from(i64::from(i) - i64::from(from)).ok()?;
                out.push(self.signs.get(at)?);
            }
            Numeric | Alphabetic => {
                let base = u32::try_from(count).ok().filter(|c| *c >= 2)?;
                let less = u32::from(self.system == Alphabetic);
                let mut left = size;
                loop {
                    if left < less {
                        break;
                    }
                    left -= less;
                    out.push(&self.signs[(left % base) as usize]);
                    left /= base;
                    if left == 0 {
                        break;
                    }
                }
                out.reverse();
                if out.is_empty() {
                    return None;
                }
            }
            Symbolic => {
                let at = (size as usize).checked_sub(1)?;
                let sign = self.signs.get(at.checked_rem(count)?)?;
                let times = at / count + 1;
                if times > LONGEST {
                    return None;
                }
                out.resize(times, sign);
            }
            Additive => {
                let mut left = size;
                for (worth, sign) in &self.worth {
                    let worth = u32::try_from(*worth).ok()?;
                    if left == 0 && worth == 0 && size == 0 {
                        out.push(sign);
                    }
                    let times = left.checked_div(worth).unwrap_or(0) as usize;
                    if out.len() + times > LONGEST {
                        return None;
                    }
                    out.resize(out.len() + times, sign);
                    left -= times as u32 * worth;
                }
                if left > 0 || out.is_empty() {
                    return None;
                }
            }
        }
        let below = signed && i < 0;
        let around = match below {
            true => self.negative.iter().map(|n| n.chars().count()).sum(),
            false => 0,
        };
        let long = out.iter().map(|s| s.chars().count()).sum::<usize>() + around;
        let mut t = self.pad.1.repeat(self.pad.0.saturating_sub(long));
        out.iter().for_each(|s| t += s);
        Some(match below {
            true => format!("{}{t}{}", self.negative[0], self.negative[1]),
            false => t,
        })
    }
}
/// Those that every list knows, beside the ones in the tables here.
const SIMPLE: &[&str] = &[
    "decimal",
    "decimal-leading-zero",
    "lower-alpha",
    "lower-latin",
    "lower-roman",
    "upper-alpha",
    "upper-latin",
    "upper-roman",
    "disc",
    "circle",
    "square",
    "disclosure-open",
    "disclosure-closed",
];
/// The name of a way of counting as it is known. Only names that a page gave
/// itself are told apart by the size of their letters.
pub fn usual_name(name: &str) -> Cow<'_, str> {
    if !name.contains(|c: char| c.is_ascii_uppercase()) || name.contains('(') {
        return name.into();
    }
    let low = name.to_ascii_lowercase();
    let among = |all: &[(&str, &str)]| all.iter().any(|x| x.0 == low);
    let is_known = SIMPLE.contains(&&*low)
        || [DIGITS, LETTERS, FEW].iter().any(|all| among(all))
        || SUMS.iter().any(|x| x.0 == low)
        || ready::ready(&low).is_some()
        || ready::added(&low).is_some()
        || tongues::around(&low).is_some();
    match is_known {
        true => low.into(),
        false => name.into(),
    }
}
/// A picture in the place of a sign is not drawn.
fn sign_of(t: &Token) -> Option<String> {
    match t {
        Token::Str(s) | Token::Ident(s) => Some(s.to_string()),
        _ => None,
    }
}
fn signs(t: &str) -> Vec<String> {
    tokens(t).iter().filter_map(|t| sign_of(&t.t)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(system: System, signs: &str, i: i32) -> Option<String> {
        let n = Numerals {
            system,
            signs: letters(signs),
            ..Numerals::default()
        };
        n.own(i)
    }
    #[test]
    fn each_system_puts_its_signs_together_its_own_way() {
        let is = |s, signs, i, want: &str| {
            assert_eq!(own(s, signs, i).as_deref(), Some(want), "{s:?} {i}");
        };
        is(System::Cyclic, "ab", 3, "a");
        is(System::Cyclic, "ab", 0, "b");
        is(System::Numeric, "01", 5, "101");
        is(System::Numeric, "01", -2, "-10");
        is(System::Numeric, "01", 0, "0");
        is(System::Alphabetic, "abc", 4, "aa");
        is(System::Symbolic, "*+", 4, "++");
        is(System::Fixed(3), "ab", 4, "b");
        assert_eq!(own(System::Fixed(3), "ab", 5), None);
        assert_eq!(own(System::Alphabetic, "abc", 0), None);
        assert_eq!(own(System::Cyclic, "", 1), None);
        assert_eq!(own(System::Symbolic, "*", i32::MAX), None);
    }
    #[test]
    fn japanese_formal_keeps_ones_and_drops_empty_places() {
        let n = Numerals::known("japanese-formal").unwrap();
        assert_eq!(n.suffix, "、");
        for (value, expected) in [
            (0, "零"),
            (-1, "マイナス壱"),
            (10, "壱拾"),
            (101, "壱百壱"),
            (6001, "六阡壱"),
            (100_020_003, "壱億弐萬参"),
            (i32::MIN, "マイナス弐拾壱億四阡七百四拾八萬参阡六百四拾八"),
        ] {
            assert_eq!(n.own(value).as_deref(), Some(expected));
        }
    }
    #[test]
    fn letters_that_stand_for_numbers_are_added_up() {
        let of = |name, i| Numerals::known(name).and_then(|n| n.own(i));
        assert_eq!(of("armenian", 1998).as_deref(), Some("ՌՋՂԸ"));
        assert_eq!(of("hebrew", 115).as_deref(), Some("קטו"));
        assert_eq!(of("hebrew", 10_999).as_deref(), Some("י׳תתקצט"));
        assert_eq!(of("greek-lower-modern", 26).as_deref(), Some("κστ"));
        assert_eq!(of("tally-mark", 6).as_deref(), Some("\u{1d378}\u{1d377}"));
        assert_eq!(of("circled-decimal", 0).as_deref(), Some("⓪"));
        assert_eq!(of("georgian", 19_999).as_deref(), Some("ჵჰშჟთ"));
        assert_eq!(of("georgian", 20_000), None);
        assert_eq!(of("lower-greek", 25).as_deref(), Some("αα"));
        assert_eq!(of("hangul", 15).as_deref(), Some("가가"));
        assert_eq!(of("cjk-heavenly-stem", 10).as_deref(), Some("癸"));
        assert_eq!(of("cjk-heavenly-stem", 11), None);
        assert_eq!(of("cjk-decimal", -1), None);
        assert_eq!(of("thai", 10).as_deref(), Some("๑๐"));
        assert_eq!(of("hiragana", 49).as_deref(), Some("ああ"));
    }
    fn mark_of(p: &mut crate::live::LivePage, name: &str, i: i32) -> String {
        let doc = crate::page::page(&mut p.vm).main_doc();
        let n = Numerals::named(&mut p.vm, doc, name).expect("it is known");
        n.mark(&mut p.vm, doc, i)
    }
    #[test]
    fn a_page_can_count_its_own_way() {
        use crate::live::{LivePage, Options};
        let mut p = LivePage::new(
            "https://a.test/",
            Options::default(),
            Box::new(crate::net::Offline::new()),
        );
        p.read(
            "<style>@counter-style a{system:extends decimal;prefix:'[';suffix:'] ';pad:3 '0'}
             @counter-style b{system:additive;additive-symbols:6 '\\2685', 1 '.';range:1 13;fallback:a}
             @counter-style c{system:extends c} @counter-style d{symbols:'!';fallback:d;range:5 6}
             @counter-style upper-roman{system:extends decimal;pad:3 '0'}
             @counter-style z{system:extends decimal-leading-zero}
             @counter-style o{system:extends circle}
             </style>",
        );
        p.end();
        let doc = crate::page::page(&mut p.vm).main_doc();
        let mut mark = |name: &str, i| {
            let n = Numerals::named(&mut p.vm, doc, name).expect("it is known");
            n.mark(&mut p.vm, doc, i)
        };
        assert_eq!(mark("a", -7), "[-07] ");
        assert_eq!(mark("b", 8), "\u{2685}... ");
        assert_eq!(mark("b", 14), "014. ");
        // Two that wait for each other end all the same.
        assert_eq!(mark("c", 3), "3. ");
        assert_eq!(mark("d", 3), "3. ");
        assert_eq!(mark("symbols(cyclic \"x\" \"y\")", 2), "y ");
        assert_eq!(Numerals::named(&mut p.vm, doc, "decimal"), None);
        // One that a page has under a name that is known goes by any letters.
        assert_eq!(mark_of(&mut p, "Upper-Roman", 7), "007. ");
        assert_eq!(mark_of(&mut p, "z", -4), "-4. ");
        assert_eq!(mark_of(&mut p, "o", 4), "\u{25e6} ");
    }
}

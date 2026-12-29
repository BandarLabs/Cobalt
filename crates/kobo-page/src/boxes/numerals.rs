//! Ways of counting that a page makes itself, with `@counter-style` or
//! `symbols()`, and those of other scripts.

use super::lists;
use crate::css::cascade;
use crate::css::rules::What;
use crate::css::value::{tokens, Cur};
use kobo_dom::token::Token;
use kobo_dom::NodeId;
use kobo_js::Vm;

/// How numbers are put together from the signs there are.
#[derive(Clone, Copy, PartialEq, Debug)]
enum System {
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
    ("khmer", "០១២៣៤៥៦៧៨៩"),
    ("lao", "໐໑໒໓໔໕໖໗໘໙"),
    ("malayalam", "൦൧൨൩൪൫൬൭൮൯"),
    ("myanmar", "၀၁၂၃၄၅၆၇၈၉"),
    ("oriya", "୦୧୨୩୪୫୬୭୮୯"),
    ("persian", "۰۱۲۳۴۵۶۷۸۹"),
    ("tamil", "௦௧௨௩௪௫௬௭௮௯"),
    ("telugu", "౦౧౨౩౪౫౬౭౮౯"),
    ("thai", "๐๑๒๓๔๕๖๗๘๙"),
    ("tibetan", "༠༡༢༣༤༥༦༧༨༩"),
];
/// And those that count with their letters.
const LETTERS: &[(&str, &str)] = &[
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
/// Letters that stand for numbers and are added up, from one on: nine ones,
/// nine tens and so on.
const SUMS: &[(&str, &str, i32)] = &[
    ("armenian", "ԱԲԳԴԵԶԷԸԹԺԻԼԽԾԿՀՁՂՃՄՅՆՇՈՉՊՋՌՍՎՏՐՑՒՓՔ", 9999),
    (
        "lower-armenian",
        "աբգդեզէըթժիլխծկհձղճմյնշոչպջռսվտրցւփք",
        9999,
    ),
    ("georgian", "აბგდევზჱთიკლმნჲოპჟრსტჳფქღყშჩცძწჭხჴჯჰ", 9999),
    ("hebrew", "אבגדהוזחטיכלמנסעפצקרשת", 499),
];

/// Formal Japanese writes the one before a power of ten, omits empty
/// places, and groups digits in fours.
fn japanese_formal(value: u32) -> String {
    const DIGITS: [&str; 10] = ["零", "壱", "弐", "参", "四", "伍", "六", "七", "八", "九"];
    if value == 0 {
        return DIGITS[0].into();
    }
    let mut out = String::new();
    for (scale, suffix) in [(100_000_000, "億"), (10_000, "萬"), (1, "")] {
        let group = value / scale % 10_000;
        if group == 0 {
            continue;
        }
        for (unit, label) in [(1000, "阡"), (100, "百"), (10, "拾"), (1, "")] {
            let digit = group / unit % 10;
            if digit != 0 {
                out.push_str(DIGITS[digit as usize]);
                out.push_str(label);
            }
        }
        out.push_str(suffix);
    }
    out
}

fn letters(t: &str) -> Vec<String> {
    t.chars().map(String::from).collect()
}
impl Numerals {
    /// One that is known without any sheet.
    fn known(name: &str) -> Option<Numerals> {
        let of = |all: &[(&str, &str)]| all.iter().find(|x| x.0 == name).map(|x| letters(x.1));
        let is_eastern =
            name.starts_with("cjk") || name.contains("-informal") || name == "japanese-formal";
        let suffix = match is_eastern || name.contains("gana") || name.contains("kana") {
            true => "\u{3001}",
            false => ". ",
        };
        let mut n = Numerals {
            suffix: suffix.into(),
            ..Numerals::default()
        };
        if matches!(
            name,
            "cjk-ideographic"
                | "trad-chinese-informal"
                | "simp-chinese-informal"
                | "japanese-informal"
                | "japanese-formal"
        ) {
            n.by = Some(name.into());
            if name != "japanese-formal" {
                n.range = Some(vec![[-9999, 9999]]);
            }
            n.fallback = "cjk-decimal".into();
            if name.starts_with("japanese-") {
                n.negative[0] = "マイナス".into();
            } else {
                n.negative[0] = if name.starts_with('s') { "负" } else { "負" }.into();
            }
        } else if let Some(signs) = of(DIGITS) {
            (n.system, n.signs) = (System::Numeric, signs);
        } else if let Some(signs) = of(LETTERS) {
            (n.system, n.signs) = (System::Alphabetic, signs);
        } else {
            let (_, all, most) = SUMS.iter().find(|x| x.0 == name)?;
            let one = |(i, c): (usize, char)| {
                let ten = 10i32.pow((i / 9) as u32);
                (ten * (i % 9 + 1) as i32, c.to_string())
            };
            n.worth = all.chars().enumerate().map(one).collect();
            n.worth.reverse();
            if name == "hebrew" {
                // These two would spell the name of God.
                n.worth.insert(0, (16, "טז".into()));
                n.worth.insert(0, (15, "טו".into()));
                n.worth.sort_by_key(|x| std::cmp::Reverse(x.0));
            }
            (n.system, n.range) = (System::Additive, Some(vec![[1, *most]]));
        }
        Some(n)
    }
    /// The one of a name in a document. `None` for those that every list knows.
    pub fn named(vm: &mut Vm, doc: NodeId, name: &str) -> Option<Numerals> {
        Self::found(vm, doc, name, 0)
    }
    fn found(vm: &mut Vm, doc: NodeId, name: &str, depth: usize) -> Option<Numerals> {
        let Some(rule) = cascade::counter_style(vm, doc, name) else {
            return match name.starts_with("symbols(") {
                true => Self::of_signs(name),
                false => Self::known(&name.to_ascii_lowercase()),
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
                n = Self::found(vm, doc, &other, depth + 1).unwrap_or(Numerals {
                    by: Some(other.to_ascii_lowercase()),
                    ..Numerals::default()
                });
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
        let inner = Cur::new(&toks).enter()?;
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
        Some(n)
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
            None => lists::written(i, &self.fallback),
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
                text = match by {
                    "japanese-formal" => japanese_formal(size),
                    _ => lists::written(i32::try_from(size).unwrap_or(i32::MAX), by),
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
        assert_eq!(of("georgian", 10_000), None);
        assert_eq!(of("thai", 10).as_deref(), Some("๑๐"));
        assert_eq!(of("hiragana", 49).as_deref(), Some("ああ"));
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
    }
}

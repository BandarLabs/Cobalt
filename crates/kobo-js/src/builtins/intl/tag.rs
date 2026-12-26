//! Language tags: reading them, writing them the one right way, and filling
//! in what a tag leaves out.
//!
//! The rules are those of Unicode locale identifiers, which are a little
//! stricter than the older language tags: `i-klingon` and `en_US` are not
//! valid.

use super::tags::{
    LANGUAGES, LANGUAGE_ALIASES, LIKELY_BOTH, LIKELY_REGIONS, LIKELY_SCRIPTS, REGION_ALIASES,
    SCRIPT_LANGUAGES,
};

/// A tag taken apart, every part in its proper case.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Tag {
    pub language: String,
    pub script: String,
    pub region: String,
    pub variants: Vec<String>,
    /// The `-u-` part.
    pub attributes: Vec<String>,
    pub keywords: Vec<(String, String)>,
    /// The `-t-` part, already written out.
    transform: String,
    /// Other extensions with their letter.
    others: Vec<(char, String)>,
    private: String,
}

#[inline(never)]
fn alpha(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphabetic())
}
#[inline(never)]
fn digit(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}
fn is_language(s: &str) -> bool {
    matches!(s.len(), 2 | 3 | 5..=8) && alpha(s)
}
fn is_script(s: &str) -> bool {
    s.len() == 4 && alpha(s)
}
fn is_region(s: &str) -> bool {
    s.len() == 2 && alpha(s) || s.len() == 3 && digit(s)
}
fn is_variant(s: &str) -> bool {
    matches!(s.len(), 5..=8) || s.len() == 4 && s.as_bytes()[0].is_ascii_digit()
}
/// The key of a `-u-` keyword: `ca`, `nu`, `k1` is not one but `1k` is.
#[inline(never)]
fn is_key(s: &str) -> bool {
    s.len() == 2 && s.as_bytes()[1].is_ascii_alphabetic()
}
/// The key of a `-t-` field: `m0`.
fn is_field(s: &str) -> bool {
    s.len() == 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1].is_ascii_digit()
}
fn is_type(s: &str) -> bool {
    (3..=8).contains(&s.len())
}
/// Whether text is one value of a keyword: parts of 3 to 8 letters or digits.
#[inline(never)]
pub fn is_keyword_value(s: &str) -> bool {
    s.split('-')
        .all(|p| is_type(p) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}
#[inline(never)]
pub fn title(s: &str) -> String {
    let mut out = s.to_ascii_lowercase();
    if let Some(first) = out.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    out
}

/// Whether text can stand as a language, a script or a region by itself, in
/// any case.
pub fn valid_language(s: &str) -> bool {
    is_language(s)
}
pub fn valid_script(s: &str) -> bool {
    is_script(s)
}
pub fn valid_region(s: &str) -> bool {
    is_region(s)
}
pub fn valid_variants(s: &str) -> bool {
    let parts: Vec<String> = s.split('-').map(str::to_ascii_lowercase).collect();
    let plain = |p: &String| p.bytes().all(|b| b.is_ascii_alphanumeric()) && is_variant(p);
    parts.iter().all(plain) && !has_twice(&parts)
}
#[inline(never)]
fn has_twice(parts: &[String]) -> bool {
    parts
        .iter()
        .enumerate()
        .any(|(i, p)| parts[..i].contains(p))
}

struct Parts<'a> {
    list: Vec<&'a str>,
    at: usize,
}
impl<'a> Parts<'a> {
    #[inline(never)]
    fn peek(&self) -> Option<&'a str> {
        self.list.get(self.at).copied()
    }
    #[inline(never)]
    fn take(&mut self, fits: impl Fn(&str) -> bool) -> Option<&'a str> {
        let part = self.peek().filter(|p| fits(p))?;
        self.at += 1;
        Some(part)
    }
    /// All parts that fit, joined again.
    #[inline(never)]
    fn run(&mut self, fits: impl Fn(&str) -> bool) -> String {
        let from = self.at;
        while self.take(&fits).is_some() {}
        self.list[from..self.at].join("-")
    }
    /// The part both a tag and a `-t-` extension begin with.
    #[inline(never)]
    fn language(&mut self) -> Option<Tag> {
        let mut tag = Tag {
            language: self.take(is_language)?.to_owned(),
            ..Tag::default()
        };
        if let Some(s) = self.take(is_script) {
            tag.script = title(s);
        }
        if let Some(r) = self.take(is_region) {
            tag.region = r.to_ascii_uppercase();
        }
        while let Some(v) = self.take(is_variant) {
            tag.variants.push(v.to_owned());
        }
        if has_twice(&tag.variants) {
            return None;
        }
        Some(tag)
    }
}

impl Tag {
    /// A tag without extensions.
    #[inline(never)]
    pub fn of(language: &str, script: &str, region: &str) -> Tag {
        Tag {
            language: language.to_owned(),
            script: script.to_owned(),
            region: region.to_owned(),
            ..Tag::default()
        }
    }

    /// Reads a tag and brings it into its canonical form. `None` when it is
    /// not a tag.
    #[inline(never)]
    pub fn parse(text: &str) -> Option<Tag> {
        let small = text.to_ascii_lowercase();
        let list: Vec<&str> = small.split('-').collect();
        let sound =
            |p: &&str| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric());
        if !list.iter().all(sound) {
            return None;
        }
        let mut parts = Parts { list, at: 0 };
        let mut tag = parts.language()?;
        let mut seen = Vec::new();
        while let Some(letter) = parts.take(|p| p.len() == 1) {
            let letter = letter.chars().next()?;
            if letter == 'x' {
                tag.private = parts.run(|_| true);
                if tag.private.is_empty() {
                    return None;
                }
                break;
            }
            if seen.contains(&letter) {
                return None;
            }
            seen.push(letter);
            match letter {
                'u' => tag.read_unicode(&mut parts)?,
                't' => tag.read_transform(&mut parts)?,
                _ => {
                    let rest = parts.run(|p| p.len() > 1);
                    if rest.is_empty() {
                        return None;
                    }
                    tag.others.push((letter, rest));
                }
            }
        }
        if parts.peek().is_some() {
            return None;
        }
        sort(&mut tag.others);
        tag.canonicalize_language();
        Some(tag)
    }

    fn read_unicode(&mut self, parts: &mut Parts<'_>) -> Option<()> {
        while let Some(a) = parts.take(is_type) {
            self.attributes.push(a.to_owned());
        }
        sort(&mut self.attributes);
        self.attributes.dedup();
        while let Some(key) = parts.take(is_key) {
            let value = parts.run(is_type);
            // The first of two wins.
            if !self.keywords.iter().any(|(k, _)| k == key) {
                let value = canonical_value(key, &value);
                self.keywords.push((key.to_owned(), value));
            }
        }
        sort(&mut self.keywords);
        (!self.attributes.is_empty() || !self.keywords.is_empty()).then_some(())
    }

    fn read_transform(&mut self, parts: &mut Parts<'_>) -> Option<()> {
        let mut out = Vec::new();
        if parts.peek().is_some_and(is_language) {
            let mut inner = parts.language()?;
            inner.canonicalize_language();
            out.push(inner.base().to_ascii_lowercase());
        }
        let mut fields = Vec::new();
        while let Some(key) = parts.take(is_field) {
            let value = parts.run(is_type);
            if value.is_empty() {
                return None;
            }
            let value = match (key, value.as_str()) {
                ("m0", "names") => "prprname".to_owned(),
                _ => value,
            };
            if !fields.iter().any(|(k, _): &(&str, String)| *k == key) {
                fields.push((key, value));
            }
        }
        sort(&mut fields);
        out.extend(fields.into_iter().map(|(k, v)| format!("{k}-{v}")));
        self.transform = out.join("-");
        (!self.transform.is_empty()).then_some(())
    }

    /// Replaces names that have been given up by the ones that took their
    /// place.
    #[inline(never)]
    pub fn canonicalize_language(&mut self) {
        sort(&mut self.variants);
        // Whole tags from before there were rules, in the order of the list.
        let old = [
            ("art", "lojban", "jbo"),
            ("cel", "gaulish", "xtg"),
            ("zh", "guoyu", "zh"),
            ("zh", "hakka", "hak"),
            ("zh", "xiang", "hsn"),
            ("hy", "arevela", "hy"),
            ("hy", "arevmda", "hyw"),
        ];
        for (language, variant, new) in old {
            if self.language != language {
                continue;
            }
            if let Some(at) = self.variants.iter().position(|v| v == variant) {
                new.clone_into(&mut self.language);
                self.variants.remove(at);
                break;
            }
        }
        if let Some(at) = self.variants.iter().position(|v| v == "heploc") {
            "alalc97".clone_into(&mut self.variants[at]);
            if let Some(at) = self.variants.iter().position(|v| v == "hepburn") {
                self.variants.remove(at);
            }
            sort(&mut self.variants);
            self.variants.dedup();
        }
        if let Some(at) = self.variants.iter().position(|v| v == "polytoni") {
            "polyton".clone_into(&mut self.variants[at]);
        }
        if self.language == "sgn" {
            let signs = [("GR", "gss"), ("DE", "gsg"), ("US", "ase"), ("GB", "bfi")];
            if let Some((_, new)) = signs.iter().find(|(r, _)| *r == self.region) {
                (*new).clone_into(&mut self.language);
                self.region.clear();
            }
        }
        if let Some(new) = lookup(LANGUAGE_ALIASES, &self.language) {
            let mut new = new.split('-');
            new.next()
                .unwrap_or_default()
                .clone_into(&mut self.language);
            for part in new {
                if part.len() == 4 && self.script.is_empty() {
                    part.clone_into(&mut self.script);
                } else if part.len() == 2 && self.region.is_empty() {
                    part.clone_into(&mut self.region);
                }
            }
        }
        if let Some(new) = lookup(REGION_ALIASES, &self.region) {
            // A country that came apart: the piece where the language is at
            // home, or else the first.
            let mut full = Tag::of(&self.language, &self.script, "");
            full.maximize();
            let home = new.split('/').find(|r| *r == full.region);
            let first = new.split('/').next().unwrap_or_default();
            home.unwrap_or(first).clone_into(&mut self.region);
        }
    }

    /// The tag without extensions.
    #[inline(never)]
    pub fn base(&self) -> String {
        let mut out = self.language.clone();
        let parts = [&self.script, &self.region];
        for part in parts.into_iter().chain(&self.variants) {
            if !part.is_empty() {
                out.push('-');
                out.push_str(part);
            }
        }
        out
    }

    #[inline(never)]
    pub fn keyword(&self, key: &str) -> Option<&str> {
        let (_, value) = self.keywords.iter().find(|(k, _)| k == key)?;
        Some(value)
    }

    #[inline(never)]
    pub fn set_keyword(&mut self, key: &str, value: &str) {
        let value = canonical_value(key, value);
        match self.keywords.iter_mut().find(|(k, _)| k == key) {
            Some(pair) => pair.1 = value,
            None => {
                self.keywords.push((key.to_owned(), value));
                sort(&mut self.keywords);
            }
        }
    }

    /// Fills in the script and region a reader would expect. False when the
    /// language is not known, and nothing was changed.
    #[inline(never)]
    pub fn maximize(&mut self) -> bool {
        // The script and region of a language.
        let entry = |language: &str| lookup(LANGUAGES, language)?.split_once('-');
        let (language, (script, region)) = if self.language != "und" {
            let special = LIKELY_SCRIPTS.split('|').find_map(|line| {
                let mut line = line.split(',');
                let mut fits = |own: &str| line.next().is_some_and(|w| w.is_empty() || w == own);
                let fits = fits(&self.language) && fits(&self.script) && fits(&self.region);
                line.next()
                    .filter(|_| fits)?
                    .split_once('-')?
                    .1
                    .split_once('-')
            });
            let Some(found) = special.or_else(|| entry(&self.language)) else {
                return false;
            };
            ("", found)
        } else {
            let both = format!("{}-{}", self.script, self.region);
            let by_region =
                lookup(LIKELY_BOTH, &both).or_else(|| lookup(LIKELY_REGIONS, &self.region));
            let by_script = lookup(SCRIPT_LANGUAGES, &self.script);
            let latin = self.script.is_empty() || self.script == "Latn";
            let found = match (by_region, by_script) {
                // The script decides unless both say the same.
                (Some(l), Some(_)) if entry(l).is_some_and(|e| e.0 == self.script) => Some(l),
                (_, Some(l)) => Some(l),
                (Some(l), None) if latin => Some(l),
                _ => None,
            };
            match found.and_then(|l| Some((l, entry(l)?))) {
                Some(found) => found,
                None => ("en", ("Latn", "US")),
            }
        };
        if self.language == "und" {
            language.clone_into(&mut self.language);
        }
        if self.script.is_empty() {
            script.clone_into(&mut self.script);
        }
        if self.region.is_empty() {
            region.clone_into(&mut self.region);
        }
        true
    }

    /// Leaves out what [`Tag::maximize`] would put back.
    #[inline(never)]
    pub fn minimize(&mut self) {
        let mut full = self.clone();
        if !full.maximize() {
            return;
        }
        let choices = [
            ("", ""),
            ("", full.region.as_str()),
            (full.script.as_str(), ""),
        ];
        for (script, region) in choices {
            let mut small = Tag::of(&full.language, script, region);
            let short = small.clone();
            small.maximize();
            if (&small.script, &small.region) == (&full.script, &full.region) {
                self.language = short.language;
                self.script = short.script;
                self.region = short.region;
                return;
            }
        }
        (self.language, self.script, self.region) = (full.language, full.script, full.region);
    }
}

impl std::fmt::Display for Tag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.base())?;
        let mut unicode = String::new();
        for a in &self.attributes {
            unicode.push('-');
            unicode.push_str(a);
        }
        for (key, value) in &self.keywords {
            unicode.push('-');
            unicode.push_str(key);
            if !value.is_empty() {
                unicode.push('-');
                unicode.push_str(value);
            }
        }
        let mut all: Vec<(char, &str)> = self.others.iter().map(|(c, s)| (*c, &**s)).collect();
        if !unicode.is_empty() {
            all.push(('u', &unicode[1..]));
        }
        if !self.transform.is_empty() {
            all.push(('t', &self.transform));
        }
        sort(&mut all);
        for (letter, rest) in all {
            write!(f, "-{letter}-{rest}")?;
        }
        if !self.private.is_empty() {
            write!(f, "-x-{}", self.private)?;
        }
        Ok(())
    }
}

/// Looks a word up in a table: entries parted by `|`, each a word, a space
/// and what belongs to it. As one text a table takes a third of the room it
/// would take as a list of pairs, and none is long or asked often.
#[inline(never)]
pub fn lookup(table: &'static str, word: &str) -> Option<&'static str> {
    table
        .split('|')
        .find_map(|e| e.strip_prefix(word)?.strip_prefix(' '))
}
/// The words that can be looked up in a table.
#[inline(never)]
pub fn words(table: &'static str) -> impl Iterator<Item = &'static str> {
    table.split('|').filter_map(|e| Some(e.split_once(' ')?.0))
}

/// Sorts a short list. The sorting of the standard library is built for long
/// ones, and its code for each kind of item is larger than a table here.
#[inline(never)]
pub fn sort<T: PartialOrd>(list: &mut [T]) {
    for i in 1..list.len() {
        let place = list[..i].partition_point(|x| *x <= list[i]);
        list[place..=i].rotate_right(1);
    }
}

/// The right spelling of a keyword's value.
#[inline(never)]
pub fn canonical_value(key: &str, value: &str) -> String {
    let value = value.to_ascii_lowercase();
    let switch = matches!(key, "kb" | "kc" | "kh" | "kk" | "kn");
    let new = match (key, value.as_str()) {
        (_, "true") => "",
        (_, "yes") if switch => "",
        ("ca", "ethiopic-amete-alem") => "ethioaa",
        ("ca", "gregorian") => "gregory",
        ("ca", "islamicc") => "islamic-civil",
        ("ks", "primary") => "level1",
        ("ks", "secondary") => "level2",
        ("ks", "tertiary") => "level3",
        ("ks", "quaternary" | "quarternary") => "level4",
        ("ks", "identical") => "identic",
        ("ms", "imperial") => "uksystem",
        ("rg" | "sd", "cn11") => "cnbj",
        ("rg" | "sd", "cz10a") => "cz110",
        ("rg" | "sd", "fra" | "frg") => "frges",
        ("rg" | "sd", "lud") => "lucl",
        ("rg" | "sd", "no23") => "no50",
        ("tz", "cnckg") => "cnsha",
        ("tz", "eire") => "iedub",
        ("tz", "est") => "papty",
        ("tz", "gmt0") => "gmt",
        ("tz", "uct" | "zulu") => "utc",
        _ => return value,
    };
    new.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(text: &str) -> String {
        Tag::parse(text).map_or_else(|| "none".into(), |t| t.to_string())
    }

    #[test]
    fn tags_come_out_in_one_spelling() {
        let same = [
            ("EN-us", "en-US"),
            ("zh-hANS-cn", "zh-Hans-CN"),
            ("iw", "he"),
            ("eng", "en"),
            ("sh", "sr-Latn"),
            (
                "en-b-warble-a-babble-x-warble",
                "en-a-babble-b-warble-x-warble",
            ),
            ("de-u-kn-true-co-phonebk", "de-u-co-phonebk-kn"),
            ("sl-rozaj-1994-biske", "sl-1994-biske-rozaj"),
            ("ru-SU", "ru-RU"),
            ("hy-su", "hy-AM"),
        ];
        for (from, to) in same {
            assert_eq!(canonical(from), to);
        }
    }

    #[test]
    fn what_is_not_a_tag_is_refused() {
        let wrong = [
            "",
            "a",
            "i-klingon",
            "en_US",
            "en-",
            "en-u",
            "en-a",
            "x-whatever",
            "en-a-b-a-bb",
            "de-1996-1996",
            "en-t",
            "zh-min-nan",
            "root-u",
            "en-u-ca-gregory-u-nu-latn",
        ];
        for text in wrong {
            assert_eq!(Tag::parse(text), None, "{text}");
        }
    }

    #[test]
    fn likely_parts_are_filled_in_and_left_out_again() {
        let pairs = [
            ("en", "en-Latn-US", "en"),
            ("zh-TW", "zh-Hant-TW", "zh-TW"),
            ("und", "en-Latn-US", "en"),
            ("sr-Latn", "sr-Latn-RS", "sr-Latn"),
            ("de-DE", "de-Latn-DE", "de"),
            ("und-JP", "ja-Jpan-JP", "ja"),
            ("en-GB", "en-Latn-GB", "en-GB"),
        ];
        for (tag, full, short) in pairs {
            let mut t = Tag::parse(tag).expect("the tag is valid");
            t.maximize();
            assert_eq!(t.to_string(), full);
            t.minimize();
            assert_eq!(t.to_string(), short);
        }
    }
}

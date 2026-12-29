//! `URLPattern`: a shape that addresses either have or do not.
//!
//! A pattern is written as eight texts, one for each part of an address, with
//! wildcards, names and regular expressions among the plain letters. Each is
//! read into a list of [`Part`]s, and from that list come both the regular
//! expression that does the work and the text that the script reads back. An
//! address is taken apart the same way and each part is held against its own
//! expression.
//!
//! Plain letters are written as an address would write them, so `/ü` finds
//! `/%C3%BC`. This is why every part has its own way of being cleaned, in
//! [`clean`], and why a pattern can be refused for what is no pattern at all.

use crate::conv;
use crate::idl::{op, ro, Interface, INTERFACE};
use crate::url::{is_special, special_schemes, Url};
use kobo_js::atom::View;
use kobo_js::regexp::{self, Flags, Program};
use kobo_js::{Call, Res, Value, Vm};
use std::rc::Rc;

const NAMES: [&str; 8] = [
    "protocol", "username", "password", "hostname", "port", "pathname", "search", "hash",
];
const PROTOCOL: usize = 0;
const USERNAME: usize = 1;
const PASSWORD: usize = 2;
const HOSTNAME: usize = 3;
const PORT: usize = 4;
const PATHNAME: usize = 5;
const SEARCH: usize = 6;
const HASH: usize = 7;

/// The parts that a script or an address has given.
type Parts = [Option<String>; 8];

#[derive(Clone)]
struct Component {
    text: String,
    program: Rc<Program>,
    names: Vec<String>,
    has_expression: bool,
}
#[derive(Clone)]
struct Pattern {
    all: Vec<Component>,
    #[cfg_attr(not(feature = "offline"), allow(dead_code))]
    ignores_case: bool,
}
crate::idl::plain_data!(Pattern);

/// A pattern in the hands of somebody other than a script, who has it for
/// longer than the script has its object. It is ready to be held against
/// addresses.
pub struct Shape(Pattern);
#[cfg(feature = "offline")]
impl Shape {
    /// Reads what a script gives where a pattern is wanted: one that it has
    /// made, or what one can be made of. What is missing in that comes from the
    /// base address.
    pub fn given(vm: &mut Vm, v: Value, base: &str) -> Res<Shape> {
        if let Some(p) = vm.host_data::<Pattern>(v) {
            return Ok(Shape(p.clone()));
        }
        let made = match input(vm, v)? {
            Input::Init(mut init) => {
                init.base.get_or_insert_with(|| base.into());
                read(vm, init, false)
            }
            Input::Text(s) => match take_apart(vm, &s)? {
                Ok(parts) => {
                    let base = Some(base.into());
                    read(vm, Init { parts, base }, false)
                }
                Err(e) => Err(e),
            },
        };
        made.map(Shape)
            .map_err(|e| vm.type_error(&format!("The pattern cannot be read: {e}")))
    }
    /// The same from what [`Shape::texts`] has given.
    pub fn kept(vm: &mut Vm, texts: [String; 8], ignores_case: bool) -> Option<Shape> {
        let init = Init {
            parts: texts.map(Some),
            base: None,
        };
        read(vm, init, ignores_case).ok().map(Shape)
    }
    pub fn texts(&self) -> (impl Iterator<Item = &str>, bool) {
        let texts = self.0.all.iter().map(|c| &*c.text);
        (texts, self.0.ignores_case)
    }
    pub fn has_expression(&self) -> bool {
        self.0.all.iter().any(|c| c.has_expression)
    }
    pub fn fits(&self, vm: &mut Vm, url: &Url) -> bool {
        let parts = of_url(url).map(Option::unwrap_or_default);
        let mut both = self.0.all.iter().zip(&parts);
        both.all(|(c, s)| matches!(search(vm, &c.program, s), Ok(Some(_))))
    }
}

pub static URL_PATTERN: Interface = Interface {
    name: "URLPattern",
    make: Some((0, make)),
    attrs: &[
        ro("protocol", text).with(PROTOCOL as u32),
        ro("username", text).with(USERNAME as u32),
        ro("password", text).with(PASSWORD as u32),
        ro("hostname", text).with(HOSTNAME as u32),
        ro("port", text).with(PORT as u32),
        ro("pathname", text).with(PATHNAME as u32),
        ro("search", text).with(SEARCH as u32),
        ro("hash", text).with(HASH as u32),
        ro("hasRegExpGroups", |vm, c| {
            let any = this(vm, c)?.all.iter().any(|p| p.has_expression);
            Ok(Value::bool(any))
        }),
    ],
    methods: &[
        op("test", 0, matches).with(0),
        op("exec", 0, matches).with(1),
    ],
    ..INTERFACE
};
pub fn install(vm: &mut Vm) {
    crate::idl::install(vm, &URL_PATTERN);
}
fn this<'a>(vm: &'a mut Vm, c: &Call) -> Res<&'a Pattern> {
    if vm.host_data::<Pattern>(c.this).is_none() {
        return crate::idl::illegal_this(vm);
    }
    Ok(vm.host_data(c.this).expect("just looked"))
}
fn text(vm: &mut Vm, c: &Call) -> Res<Value> {
    let s = this(vm, c)?.all[c.data as usize].text.clone();
    Ok(vm.new_str(&s))
}

// ---- What scripts hand in ----

/// Why a pattern or an address is refused. Making a pattern throws it, and a
/// search says that nothing was found.
type Checked<T> = Result<T, String>;

#[derive(Clone)]
struct Init {
    parts: Parts,
    base: Option<String>,
}
#[derive(Clone)]
enum Input {
    Text(String),
    Init(Init),
}
fn input(vm: &mut Vm, v: Value) -> Res<Input> {
    let none = || std::array::from_fn(|_| None);
    if v.is_nullish() {
        return Ok(Input::Init(Init {
            parts: none(),
            base: None,
        }));
    }
    if v.as_object().is_none() {
        return Ok(Input::Text(conv::usv(vm, v)?.to_str()));
    }
    let mut init = Init {
        parts: none(),
        base: None,
    };
    // Members of a dictionary are read in the order of the alphabet.
    let mut order: Vec<(&str, usize)> = NAMES.iter().copied().zip(0..).collect();
    order.push(("baseURL", 8));
    order.sort_by_key(|(name, _)| *name);
    for (name, i) in order {
        let Some(v) = conv::member(vm, v, name)? else {
            continue;
        };
        let s = conv::usv(vm, v)?.to_str();
        match init.parts.get_mut(i) {
            Some(part) => *part = Some(s),
            None => init.base = Some(s),
        }
    }
    Ok(Input::Init(init))
}
fn make(vm: &mut Vm, c: &Call) -> Res<Value> {
    let first = c.arg(vm, 0);
    let first = input(vm, first)?;
    let second = c.arg(vm, 1);
    // A second argument that is no object is the address to start from.
    let (base, options) = if second.is_nullish() && c.argc < 3 || second.as_object().is_some() {
        (None, second)
    } else {
        let base = conv::usv(vm, second)?.to_str();
        (Some(base), c.arg(vm, 2))
    };
    let ignores_case = conv::member_bool(vm, options, "ignoreCase", false)?;
    let made = match first {
        Input::Init(_) if base.is_some() => {
            Err("A base address goes into the object, as baseURL.".into())
        }
        Input::Init(init) => read(vm, init, ignores_case),
        Input::Text(s) => match take_apart(vm, &s)? {
            Ok(parts) if base.is_none() && parts[PROTOCOL].is_none() => {
                Err("A pattern without a protocol needs a base address.".into())
            }
            Ok(parts) => read(vm, Init { parts, base }, ignores_case),
            Err(e) => Err(e),
        },
    };
    match made {
        Ok(p) => crate::idl::construct(vm, c, &URL_PATTERN, p),
        Err(e) => Err(vm.type_error(&format!("Failed to construct 'URLPattern': {e}"))),
    }
}
fn read(vm: &mut Vm, init: Init, ignores_case: bool) -> Checked<Pattern> {
    let mut parts = settle(init, true)?;
    let special = |p: &Parts| p[PROTOCOL].as_deref().is_some_and(is_special);
    if special(&parts) {
        let usual = Url::parse(
            &format!("{}://a", parts[PROTOCOL].as_deref().unwrap_or("")),
            None,
        );
        let port = parts[PORT].as_deref().and_then(|p| p.parse::<u16>().ok());
        if port.is_some() && usual.is_some_and(|u| u.usual_port() == port) {
            parts[PORT] = Some(String::new());
        }
    }
    let mut all = Vec::with_capacity(8);
    let mut is_path = true;
    for (which, part) in parts.into_iter().enumerate() {
        let part = part.unwrap_or_else(|| "*".into());
        let mut how = How {
            which,
            delimiter: None,
            prefix: None,
            ignores_case: ignores_case && which >= PATHNAME,
            is_v6: false,
            is_path,
        };
        match which {
            HOSTNAME => {
                how.delimiter = Some('.');
                how.is_v6 = ["[", "{[", "\\["].iter().any(|s| part.starts_with(s));
            }
            PATHNAME if is_path => {
                how.delimiter = Some('/');
                how.prefix = Some('/');
            }
            _ => {}
        }
        let made = how.compile(&part)?;
        if which == PROTOCOL {
            is_path = finds_special(vm, &made.program);
        }
        all.push(made);
    }
    Ok(Pattern { all, ignores_case })
}
/// Whether an expression for the protocol finds one of those that have hosts
/// and paths, such as `https`.
fn finds_special(vm: &mut Vm, program: &Program) -> bool {
    special_schemes().any(|s| matches!(search(vm, program, s), Ok(Some(_))))
}
fn search(vm: &mut Vm, program: &Program, s: &str) -> Res<Option<Vec<Option<String>>>> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let Some(places) = kobo_js::builtins::regexp::find(vm, program, &units)? else {
        return Ok(None);
    };
    let cut = |p: &Option<(usize, usize)>| p.map(|(a, b)| String::from_utf16_lossy(&units[a..b]));
    Ok(Some(places.iter().map(cut).collect()))
}

// ---- Patterns in the rules of a page ----

/// A pattern as a page has written it down, which may still need a base
/// address to mean something.
pub struct Written(Input);
/// Takes a text, or an object with the parts of an address.
pub fn written(vm: &mut Vm, v: Value) -> Res<Written> {
    input(vm, v).map(Written)
}
/// `None` when it is no pattern.
pub fn shape(vm: &mut Vm, written: &Written, base: &str) -> Res<Option<Shape>> {
    let init = match written.0.clone() {
        Input::Init(init) => init,
        Input::Text(s) => match take_apart(vm, &s)? {
            Ok(parts) => Init { parts, base: None },
            Err(_) => return Ok(None),
        },
    };
    let init = Init {
        base: init.base.or_else(|| Some(base.into())),
        ..init
    };
    Ok(read(vm, init, false).ok().map(Shape))
}
/// Whether an address has this shape.
pub fn has(vm: &mut Vm, shape: &Shape, url: &Url) -> Res<bool> {
    let parts = of_url(url).map(Option::unwrap_or_default);
    for (part, s) in shape.0.all.iter().zip(&parts) {
        if search(vm, &part.program, s)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- Looking for a match ----

fn matches(vm: &mut Vm, c: &Call) -> Res<Value> {
    this(vm, c)?;
    let none = |c: &Call| {
        if c.data == 0 {
            Value::bool(false)
        } else {
            Value::NULL
        }
    };
    let first = c.arg(vm, 0);
    let first = input(vm, first)?;
    let base = c.arg(vm, 1);
    let base = match base.is_undefined() {
        true => None,
        false => Some(conv::usv(vm, base)?.to_str()),
    };
    if matches!(first, Input::Init(_)) && base.is_some() {
        return Err(vm.type_error("A base address goes into the object, as baseURL."));
    }
    // What the result shows as the question that was asked.
    let mut asked = Vec::new();
    let parts: Option<[String; 8]> = match first {
        Input::Text(s) => {
            let v = vm.new_str(&s);
            asked.push(vm.root(v));
            let from = match &base {
                None => None,
                Some(b) => {
                    let v = vm.new_str(b);
                    asked.push(vm.root(v));
                    let Some(u) = Url::parse(b, None) else {
                        return Ok(none(c));
                    };
                    Some(u)
                }
            };
            Url::parse(&s, from.as_ref()).map(|u| of_url(&u).map(Option::unwrap_or_default))
        }
        Input::Init(init) => {
            let o = vm.new_object();
            vm.root(o.into());
            let named = NAMES.iter().zip(&init.parts);
            for (name, v) in named.chain([(&"baseURL", &init.base)]) {
                if let Some(v) = v {
                    let v = vm.new_str(v);
                    vm.def_value(o, name, v, kobo_js::shape::attr::ALL);
                }
            }
            asked.push(o.into());
            settle(init, false)
                .ok()
                .map(|p| p.map(Option::unwrap_or_default))
        }
    };
    let Some(parts) = parts else {
        return Ok(none(c));
    };
    let mut found = Vec::with_capacity(8);
    for (i, s) in parts.iter().enumerate() {
        // The search counts against the time of the script, which is why the
        // engine runs it and the expression is lent out for as long.
        let program = this(vm, c)?.all[i].program.clone();
        match search(vm, &program, s)? {
            Some(groups) => found.push(groups),
            None => return Ok(none(c)),
        }
    }
    if c.data == 0 {
        return Ok(Value::bool(true));
    }
    let result = vm.new_object();
    vm.root(result.into());
    let asked = vm.new_array(asked);
    vm.def_value(result, "inputs", asked.into(), kobo_js::shape::attr::ALL);
    for (i, groups) in found.into_iter().enumerate() {
        let names = this(vm, c)?.all[i].names.clone();
        let list = vm.new_object();
        vm.root(list.into());
        for (name, group) in names.iter().zip(groups) {
            let v = group.map_or(Value::UNDEFINED, |g| vm.new_str(&g));
            vm.root(v);
            let key = vm.intern(name);
            vm.set(list, key, v)?;
        }
        let input = vm.new_str(&parts[i]);
        vm.root(input);
        let one = conv::dict(vm, &[("input", input), ("groups", list.into())]);
        vm.def_value(result, NAMES[i], one.into(), kobo_js::shape::attr::ALL);
    }
    Ok(result.into())
}
fn of_url(u: &Url) -> Parts {
    let bare = |s: String, mark: char| s.strip_prefix(mark).map_or(String::new(), str::to_string);
    [
        u.scheme.clone(),
        u.username.clone(),
        u.password.clone(),
        u.hostname(),
        u.port_text(),
        u.pathname(),
        bare(u.search(), '?'),
        bare(u.hash(), '#'),
    ]
    .map(Some)
}

// ---- Filling in from a base address ----

/// Cleans the parts and takes what is missing from the base address. For an
/// address everything that is still missing is empty, for a pattern it stays
/// missing and becomes a wildcard later.
fn settle(init: Init, is_pattern: bool) -> Checked<Parts> {
    let Init { parts: given, base } = init;
    let mut out: Parts = std::array::from_fn(|_| (!is_pattern).then(String::new));
    let base = match base {
        None => None,
        Some(b) => Some(Url::parse(&b, None).ok_or(format!("'{b}' is no address."))?),
    };
    let taken = |s: String| match is_pattern {
        true => escaped(&s, FOR_PATTERN),
        false => s,
    };
    if let Some(b) = &base {
        // What stands to the left of something given is taken over, and what
        // stands to its right is not. A name and its secret never go into a
        // pattern this way.
        const BEFORE: [&[usize]; 8] = [
            &[PROTOCOL],
            &[PROTOCOL, HOSTNAME, PORT, USERNAME],
            &[PROTOCOL, HOSTNAME, PORT, USERNAME, PASSWORD],
            &[PROTOCOL, HOSTNAME],
            &[PROTOCOL, HOSTNAME, PORT],
            &[PROTOCOL, HOSTNAME, PORT, PATHNAME],
            &[PROTOCOL, HOSTNAME, PORT, PATHNAME, SEARCH],
            &[PROTOCOL, HOSTNAME, PORT, PATHNAME, SEARCH, HASH],
        ];
        for (i, s) in of_url(b).into_iter().enumerate() {
            let secret = matches!(i, USERNAME | PASSWORD);
            if !(is_pattern && secret) && BEFORE[i].iter().all(|&j| given[j].is_none()) {
                out[i] = s.map(taken);
            }
        }
    }
    for (i, s) in given.into_iter().enumerate() {
        let Some(mut s) = s else { continue };
        let scheme = out[PROTOCOL].clone().unwrap_or_default();
        match i {
            PROTOCOL if s.ends_with(':') => {
                s.pop();
            }
            SEARCH if s.starts_with('?') => {
                s.remove(0);
            }
            HASH if s.starts_with('#') => {
                s.remove(0);
            }
            PATHNAME => {
                let from = base.as_ref().filter(|b| !b.is_opaque());
                if let Some(b) = from.filter(|_| !is_whole_path(&s, is_pattern)) {
                    let path = taken(b.pathname());
                    if let Some(at) = path.rfind('/') {
                        s.insert_str(0, &path[..=at]);
                    }
                }
            }
            _ => {}
        }
        out[i] = Some(match is_pattern {
            true => s,
            false => clean(i, &s, &scheme, scheme.is_empty() || is_special(&scheme))?,
        });
    }
    Ok(out)
}
fn is_whole_path(s: &str, is_pattern: bool) -> bool {
    s.starts_with('/') || is_pattern && (s.starts_with("\\/") || s.starts_with("{/"))
}

/// Writes a part as an address would.
fn clean(which: usize, s: &str, scheme: &str, is_path: bool) -> Checked<String> {
    let done = match which {
        _ if s.is_empty() => Some(String::new()),
        PROTOCOL => Url::parse(&format!("{s}://a/"), None).map(|u| u.scheme),
        USERNAME | PASSWORD => {
            let mut u = Url::parse("https://a/", None).expect("this is an address");
            if which == USERNAME {
                u.set_username(s);
                Some(u.username)
            } else {
                u.set_password(s);
                Some(u.password)
            }
        }
        HOSTNAME => Url::clean_host(s, scheme),
        PORT => Url::clean_port(s, scheme),
        PATHNAME => Some(Url::clean_path(s, is_path)),
        SEARCH | HASH => {
            let mut u = Url::parse("https://a/", None).expect("this is an address");
            // Only the first mark belongs to the address.
            if which == SEARCH {
                u.set_search(&format!("?{s}"), encoding_rs::UTF_8);
                u.query
            } else {
                u.set_hash(&format!("#{s}"));
                u.fragment
            }
        }
        _ => None,
    };
    done.ok_or_else(|| format!("'{s}' cannot be a {}.", NAMES[which]))
}
fn clean_v6(s: &str) -> Checked<String> {
    let fits = |c: char| c.is_ascii_hexdigit() || matches!(c, '[' | ']' | ':');
    match s.chars().all(fits) {
        true => Ok(s.to_ascii_lowercase()),
        false => Err(format!("'{s}' cannot be a hostname.")),
    }
}

// ---- Reading a pattern ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mark {
    Open,
    Close,
    Expression,
    Name,
    Char,
    Escaped,
    Modifier,
    Star,
    End,
    Wrong,
}
#[derive(Clone, Debug)]
struct Token {
    mark: Mark,
    at: usize,
    value: String,
}
/// Takes a pattern apart. What cannot be read is refused, or left in as a mark
/// of its own when a whole address is only being split at its seams.
fn tokens(s: &[char], lenient: bool) -> Checked<Vec<Token>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&c) = s.get(at) {
        // The mark, where it ends, and which letters of it count.
        let one = |mark| Ok((mark, at + 1, at..at + 1));
        let read = match c {
            '*' => one(Mark::Star),
            '+' | '?' => one(Mark::Modifier),
            '{' => one(Mark::Open),
            '}' => one(Mark::Close),
            '\\' if at + 1 < s.len() => Ok((Mark::Escaped, at + 2, at + 1..at + 2)),
            '\\' => Err("Nothing follows the last backslash."),
            ':' => {
                let goes_on = |(i, c): &(usize, &char)| in_name(**c, *i == 0);
                let n = s[at + 1..].iter().enumerate().take_while(goes_on).count();
                match n {
                    0 => Err("A colon stands without a name."),
                    n => Ok((Mark::Name, at + 1 + n, at + 1..at + 1 + n)),
                }
            }
            '(' => expression(s, at).map(|end| (Mark::Expression, end, at + 1..end - 1)),
            _ => one(Mark::Char),
        };
        let (mark, end, value) = match read {
            Ok(r) => r,
            Err(_) if lenient => (Mark::Wrong, at + 1, at..at + 1),
            Err(why) => return Err(why.into()),
        };
        out.push(Token {
            mark,
            at,
            value: s[value].iter().collect(),
        });
        at = end;
    }
    out.push(Token {
        mark: Mark::End,
        at,
        value: String::new(),
    });
    Ok(out)
}
/// Where the expression ends whose bracket opens at `from`.
fn expression(s: &[char], from: usize) -> Result<usize, &'static str> {
    const BAD: &str = "A regular expression in brackets cannot be read.";
    let mut depth = 1;
    let mut at = from + 1;
    while let Some(&c) = s.get(at) {
        if !c.is_ascii() || at == from + 1 && c == '?' {
            return Err(BAD);
        }
        at += 1;
        match c {
            '\\' => {
                if !s.get(at).is_some_and(char::is_ascii) {
                    return Err(BAD);
                }
                at += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return if at == from + 2 { Err(BAD) } else { Ok(at) };
                }
            }
            '(' => {
                // Only groups that are not counted, or the numbers go wrong.
                depth += 1;
                if s.get(at) != Some(&'?') {
                    return Err(BAD);
                }
            }
            _ => {}
        }
    }
    Err(BAD)
}
fn in_name(c: char, first: bool) -> bool {
    use kobo_js::regexp::unicode::{name_part, name_start};
    match first {
        true => c == '$' || c == '_' || name_start(c.into()),
        false => matches!(c, '$' | '\u{200C}' | '\u{200D}') || name_part(c.into()),
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Kind {
    Fixed,
    Expression,
    /// Up to the next dot of a host, or slash of a path.
    Segment,
    All,
}
#[derive(Clone, Debug)]
struct Part {
    kind: Kind,
    /// Letters, or an expression.
    value: String,
    /// `?`, `*`, `+` or nothing.
    modifier: &'static str,
    name: String,
    prefix: String,
    suffix: String,
}

const FOR_PATTERN: &str = "+*?:{}()\\";
const FOR_EXPRESSION: &str = ".+*?^${}()[]|/\\";
fn escaped(s: &str, marks: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if marks.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// How the pattern for one part of an address is read.
struct How {
    which: usize,
    delimiter: Option<char>,
    /// Goes along with the name behind it, so `/:a?` may be missing whole.
    prefix: Option<char>,
    ignores_case: bool,
    is_v6: bool,
    is_path: bool,
}
impl How {
    fn clean(&self, s: &str) -> Checked<String> {
        match self.is_v6 {
            true => clean_v6(s),
            false => clean(self.which, s, "", self.is_path),
        }
    }
    fn is_prefix(&self, s: &str) -> bool {
        self.prefix.map_or(String::new(), String::from) == s
    }
    fn segment(&self) -> String {
        let d = self.delimiter.map_or(String::new(), String::from);
        format!("[^{}]+?", escaped(&d, FOR_EXPRESSION))
    }
    fn compile(&self, s: &str) -> Checked<Component> {
        let parts = Reader::new(self, s)?.read()?;
        let (expression, names) = self.expression(&parts);
        let units: Vec<u16> = expression.encode_utf16().collect();
        let flags = Flags {
            unicode_sets: true,
            ignore_case: self.ignores_case,
            ..Flags::default()
        };
        Ok(Component {
            text: self.write(&parts),
            program: Rc::new(regexp::compile(View::Wide(&units), flags)?),
            names,
            has_expression: parts.iter().any(|p| p.kind == Kind::Expression),
        })
    }
    fn expression(&self, parts: &[Part]) -> (String, Vec<String>) {
        let mut out = String::from("^");
        let mut names = Vec::new();
        for p in parts {
            let m = p.modifier;
            if p.kind == Kind::Fixed {
                let value = escaped(&p.value, FOR_EXPRESSION);
                match m {
                    "" => out += &value,
                    _ => out += &format!("(?:{value}){m}"),
                }
                continue;
            }
            names.push(p.name.clone());
            let value = match p.kind {
                Kind::Segment => self.segment(),
                Kind::All => ".*".into(),
                _ => p.value.clone(),
            };
            let before = escaped(&p.prefix, FOR_EXPRESSION);
            let after = escaped(&p.suffix, FOR_EXPRESSION);
            let once = matches!(m, "" | "?");
            out += &match (before.is_empty() && after.is_empty(), once) {
                (true, true) => format!("({value}){m}"),
                (true, false) => format!("((?:{value}){m})"),
                (false, true) => format!("(?:{before}({value}){after}){m}"),
                (false, false) => {
                    let none = if m == "*" { "?" } else { "" };
                    format!("(?:{before}((?:{value})(?:{after}{before}(?:{value}))*){after}){none}")
                }
            };
        }
        out.push('$');
        (out, names)
    }
    /// The pattern as a script reads it back, in its shortest form.
    fn write(&self, parts: &[Part]) -> String {
        let mut out = String::new();
        let numbered = |p: &Part| p.name.starts_with(|c: char| c.is_ascii_digit());
        let goes_on = |s: &str| s.chars().next().is_some_and(|c| in_name(c, false));
        for (i, p) in parts.iter().enumerate() {
            if p.kind == Kind::Fixed {
                let value = escaped(&p.value, FOR_PATTERN);
                match p.modifier {
                    "" => out += &value,
                    m => out += &format!("{{{value}}}{m}"),
                }
                continue;
            }
            let before = i.checked_sub(1).map(|i| &parts[i]);
            let named = !numbered(p);
            let mut braces =
                !p.suffix.is_empty() || !p.prefix.is_empty() && !self.is_prefix(&p.prefix);
            // Without braces the next letters would be read as more of the name.
            if let Some(next) = parts.get(i + 1).filter(|n| {
                !braces
                    && named
                    && p.kind == Kind::Segment
                    && p.modifier.is_empty()
                    && n.prefix.is_empty()
                    && n.suffix.is_empty()
            }) {
                braces = match next.kind {
                    Kind::Fixed => goes_on(&next.value),
                    _ => numbered(next),
                };
            }
            let ends_as_prefix = |b: &Part| {
                b.kind == Kind::Fixed && self.prefix.is_some_and(|c| b.value.ends_with(c))
            };
            if !braces && p.prefix.is_empty() && before.is_some_and(ends_as_prefix) {
                braces = true;
            }
            if braces {
                out.push('{');
            }
            out += &escaped(&p.prefix, FOR_PATTERN);
            if named {
                out.push(':');
                out += &p.name;
            }
            match p.kind {
                Kind::Expression => out += &format!("({})", p.value),
                Kind::Segment if !named => out += &format!("({})", self.segment()),
                Kind::All => {
                    let alone =
                        before.is_none_or(|b| b.kind == Kind::Fixed || !b.modifier.is_empty());
                    let star = !named && (alone || braces || !p.prefix.is_empty());
                    out += if star { "*" } else { "(.*)" };
                }
                _ => {}
            }
            if p.kind == Kind::Segment && named && goes_on(&p.suffix) {
                out.push('\\');
            }
            out += &escaped(&p.suffix, FOR_PATTERN);
            if braces {
                out.push('}');
            }
            out += p.modifier;
        }
        out
    }
}

struct Reader<'a> {
    how: &'a How,
    all: Vec<Token>,
    at: usize,
    parts: Vec<Part>,
    /// Plain letters that no part has yet.
    plain: String,
    number: usize,
}
impl Reader<'_> {
    fn new<'a>(how: &'a How, s: &str) -> Checked<Reader<'a>> {
        let s: Vec<char> = s.chars().collect();
        Ok(Reader {
            how,
            all: tokens(&s, false)?,
            at: 0,
            parts: Vec::new(),
            plain: String::new(),
            number: 0,
        })
    }
    fn take(&mut self, mark: Mark) -> Option<Token> {
        let t = self.all.get(self.at).filter(|t| t.mark == mark)?.clone();
        self.at += 1;
        Some(t)
    }
    /// Letters, and what a backslash stands before.
    fn letters(&mut self) -> String {
        let mut out = String::new();
        while let Some(t) = self.take(Mark::Char).or_else(|| self.take(Mark::Escaped)) {
            out += &t.value;
        }
        out
    }
    fn matter(&mut self, name: &Option<Token>) -> Option<Token> {
        let found = self.take(Mark::Expression);
        match name {
            None if found.is_none() => self.take(Mark::Star),
            _ => found,
        }
    }
    fn modifier(&mut self) -> &'static str {
        let t = self.take(Mark::Modifier).or_else(|| self.take(Mark::Star));
        match t.as_ref().map(|t| &*t.value) {
            Some("?") => "?",
            Some("+") => "+",
            Some(_) => "*",
            None => "",
        }
    }
    fn read(mut self) -> Checked<Vec<Part>> {
        while self.at < self.all.len() {
            let letter = self.take(Mark::Char);
            let name = self.take(Mark::Name);
            let matter = self.matter(&name);
            if name.is_some() || matter.is_some() {
                let mut prefix = letter.map_or(String::new(), |t| t.value);
                if !self.how.is_prefix(&prefix) {
                    self.plain += &std::mem::take(&mut prefix);
                }
                let modifier = self.modifier();
                self.add(prefix, name, matter, String::new(), modifier)?;
                continue;
            }
            if let Some(t) = letter.or_else(|| self.take(Mark::Escaped)) {
                self.plain += &t.value;
                continue;
            }
            if self.take(Mark::Open).is_some() {
                let prefix = self.letters();
                let name = self.take(Mark::Name);
                let matter = self.matter(&name);
                let suffix = self.letters();
                if self.take(Mark::Close).is_none() {
                    return Err("A brace is not closed.".into());
                }
                let modifier = self.modifier();
                self.add(prefix, name, matter, suffix, modifier)?;
                continue;
            }
            self.add_plain()?;
            if self.take(Mark::End).is_none() {
                let odd = &self.all[self.at].value;
                return Err(format!("'{odd}' cannot stand where it does."));
            }
        }
        Ok(self.parts)
    }
    fn fixed(&mut self, s: &str, modifier: &'static str) -> Checked<()> {
        if !s.is_empty() {
            self.parts.push(Part {
                kind: Kind::Fixed,
                value: self.how.clean(s)?,
                modifier,
                name: String::new(),
                prefix: String::new(),
                suffix: String::new(),
            });
        }
        Ok(())
    }
    fn add_plain(&mut self) -> Checked<()> {
        let plain = std::mem::take(&mut self.plain);
        self.fixed(&plain, "")
    }
    fn add(
        &mut self,
        prefix: String,
        name: Option<Token>,
        matter: Option<Token>,
        suffix: String,
        modifier: &'static str,
    ) -> Checked<()> {
        if name.is_none() && matter.is_none() {
            if modifier.is_empty() {
                self.plain += &prefix;
                return Ok(());
            }
            self.add_plain()?;
            return self.fixed(&prefix, modifier);
        }
        self.add_plain()?;
        let segment = self.how.segment();
        let (kind, value) = match &matter {
            None => (Kind::Segment, String::new()),
            Some(t) if t.mark == Mark::Star || t.value == ".*" => (Kind::All, String::new()),
            Some(t) if t.value == segment => (Kind::Segment, String::new()),
            Some(t) => (Kind::Expression, t.value.clone()),
        };
        let name = match name {
            Some(t) => t.value,
            None => {
                self.number += 1;
                (self.number - 1).to_string()
            }
        };
        if self.parts.iter().any(|p| p.name == name) {
            return Err(format!("The name '{name}' is there twice."));
        }
        let (prefix, suffix) = (self.how.clean(&prefix)?, self.how.clean(&suffix)?);
        self.parts.push(Part {
            kind,
            value,
            modifier,
            name,
            prefix,
            suffix,
        });
        Ok(())
    }
}

// ---- A pattern written as a whole address ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Init,
    Authority,
    In(usize),
    Done,
}
/// Splits an address with wildcards in it at the marks that an address is
/// split at, but only where these stand for themselves. The outer result is
/// for a script that has run out of time.
fn take_apart(vm: &mut Vm, s: &str) -> Res<Checked<Parts>> {
    let s: Vec<char> = s.chars().collect();
    let all = match tokens(&s, true) {
        Ok(all) => all,
        Err(e) => return Ok(Err(e)),
    };
    let mut x = Splitter {
        text: &s,
        all: &all,
        out: std::array::from_fn(|_| None),
        from: 0,
        at: 0,
        step: 1,
        state: State::Init,
        special: false,
    };
    let (mut depth, mut brackets) = (0usize, 0i32);
    while x.at < all.len() {
        x.step = 1;
        let mark = all[x.at].mark;
        if mark == Mark::End {
            match x.state {
                State::Init => {
                    x.rewind();
                    if x.is(0, '#') {
                        x.go(State::In(HASH), 1);
                    } else if x.starts_search() {
                        x.go(State::In(SEARCH), 1);
                    } else {
                        x.go(State::In(PATHNAME), 0);
                    }
                    x.at += x.step;
                    continue;
                }
                State::Authority => {
                    x.rewind();
                    x.state = State::In(HOSTNAME);
                    continue;
                }
                _ => {
                    x.go(State::Done, 0);
                    break;
                }
            }
        }
        if mark == Mark::Open {
            depth += 1;
            x.at += 1;
            continue;
        }
        if depth > 0 {
            depth -= usize::from(mark == Mark::Close);
            x.at += 1;
            continue;
        }
        match x.state {
            State::Init if x.is(0, ':') => {
                x.rewind();
                x.state = State::In(PROTOCOL);
            }
            State::In(PROTOCOL) if x.is(0, ':') => {
                let how = How {
                    which: PROTOCOL,
                    delimiter: None,
                    prefix: None,
                    ignores_case: false,
                    is_v6: false,
                    is_path: true,
                };
                match how.compile(&x.piece()) {
                    Ok(p) => x.special = finds_special(vm, &p.program),
                    Err(e) => return Ok(Err(e)),
                }
                if x.is(1, '/') && x.is(2, '/') {
                    x.go(State::Authority, 3);
                } else if x.special {
                    x.go(State::Authority, 1);
                } else {
                    x.go(State::In(PATHNAME), 1);
                }
            }
            State::Authority if x.is(0, '@') => {
                x.rewind();
                x.state = State::In(USERNAME);
            }
            State::Authority if x.is(0, '/') || x.starts_search() || x.is(0, '#') => {
                x.rewind();
                x.state = State::In(HOSTNAME);
            }
            State::In(USERNAME) if x.is(0, ':') => x.go(State::In(PASSWORD), 1),
            State::In(USERNAME | PASSWORD) if x.is(0, '@') => x.go(State::In(HOSTNAME), 1),
            State::In(HOSTNAME) if x.is(0, '[') => brackets += 1,
            State::In(HOSTNAME) if x.is(0, ']') => brackets -= 1,
            State::In(HOSTNAME) if x.is(0, ':') && brackets == 0 => x.go(State::In(PORT), 1),
            State::In(HOSTNAME | PORT) if x.is(0, '/') => x.go(State::In(PATHNAME), 0),
            State::In(HOSTNAME | PORT | PATHNAME) if x.starts_search() => {
                x.go(State::In(SEARCH), 1)
            }
            State::In(HOSTNAME | PORT | PATHNAME | SEARCH) if x.is(0, '#') => {
                x.go(State::In(HASH), 1)
            }
            _ => {}
        }
        x.at += x.step;
    }
    if x.out[HOSTNAME].is_some() && x.out[PORT].is_none() {
        x.out[PORT] = Some(String::new());
    }
    Ok(Ok(x.out))
}
struct Splitter<'a> {
    text: &'a [char],
    all: &'a [Token],
    out: Parts,
    /// The first token of the part that is being read.
    from: usize,
    at: usize,
    step: usize,
    state: State,
    special: bool,
}
impl Splitter<'_> {
    fn is(&self, ahead: usize, c: char) -> bool {
        let t = self.all.get(self.at + ahead);
        t.is_some_and(|t| {
            matches!(t.mark, Mark::Char | Mark::Escaped | Mark::Wrong)
                && t.value.chars().eq(std::iter::once(c))
        })
    }
    /// A question mark begins the search, unless it says that what stands
    /// before it may be missing.
    fn starts_search(&self) -> bool {
        if self.is(0, '?') {
            return true;
        }
        if self.all[self.at].value != "?" {
            return false;
        }
        let before = self.at.checked_sub(1).map(|i| self.all[i].mark);
        !matches!(
            before,
            Some(Mark::Name | Mark::Expression | Mark::Close | Mark::Star)
        )
    }
    fn rewind(&mut self) {
        self.at = self.from;
        self.step = 0;
    }
    fn piece(&self) -> String {
        let from = self.all[self.from.min(self.all.len() - 1)].at;
        self.text[from..self.all[self.at].at].iter().collect()
    }
    fn go(&mut self, to: State, skip: usize) {
        if let State::In(i) = self.state {
            self.out[i] = Some(self.piece());
        }
        // What an address leaves out on the way is empty and no wildcard.
        if self.state != State::Init {
            let was = match self.state {
                State::In(i) => i,
                _ => USERNAME,
            };
            if let State::In(new) = to {
                let mut fill = |i: usize, s: &str| {
                    if was < i && new > i {
                        self.out[i].get_or_insert_with(|| s.into());
                    }
                };
                fill(HOSTNAME, "");
                fill(PATHNAME, if self.special { "/" } else { "" });
                fill(SEARCH, "");
            }
        }
        self.state = to;
        self.at += skip;
        self.from = self.at;
        self.step = 0;
    }
}

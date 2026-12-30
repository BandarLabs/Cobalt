//! Cookies: reading what a server or script sets, and giving back what an
//! address is to see.
//!
//! A cookie is what makes somebody signed in, so one goes only where nobody
//! else can misuse it. A page gets the cookies of its own site. What it asks of
//! other sites goes without any, and nothing of theirs is kept. A step to a new
//! page has the cookies that its site allows for steps from elsewhere: whoever
//! signs in by way of another site goes there and back in such steps. When it
//! is not known where a request comes from, it counts as one from elsewhere.

use crate::suffixes;
use crate::url::{Host, Url};
use std::collections::HashMap;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// No cookie lives longer than this, whatever it says: 400 days.
const LONGEST: i64 = 400 * 24 * 3600;
/// Name and value together, and any one attribute.
const MOST_BYTES: usize = 4096;
const MOST_ATTRIBUTE: usize = 1024;
/// How many one site may keep, how many there are in all, and how many bytes
/// all of them have as a text, which has to fit where it is kept. Those that
/// were not used for the longest time go first.
const MOST_PER_SITE: usize = 180;
const MOST: usize = 3000;
const MOST_IN_ALL: usize = 256 << 10;
/// One that is only for a session goes before the others when it was not used
/// for so many seconds.
const IDLE: i64 = 24 * 3600;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SameSite {
    /// Not said, which counts as `Lax`.
    Default,
    None,
    Lax,
    Strict,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    /// Only for the host itself, not for those below it.
    pub host_only: bool,
    pub path: String,
    /// Seconds since 1970; `None` until the browser is closed.
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: SameSite,
    /// Which was first, for the order they are sent in.
    pub turn: u64,
    /// When it was last sent or set, in seconds since 1970.
    pub used: i64,
}
impl Cookie {
    /// The bytes of its line in [`Jar::write`], or a few more.
    fn weigh(&self) -> usize {
        50 + self.name.len() + self.value.len() + self.domain.len() + self.path.len()
    }
    /// Whether one takes the place of the other.
    fn is_same(&self, x: &Cookie) -> bool {
        self.name == x.name
            && self.domain == x.domain
            && self.host_only == x.host_only
            && self.path == x.path
    }
    /// Whether it says the same as an older one, so that nobody has to keep it
    /// anew. Many sites set theirs again with every answer, only to last a
    /// little longer.
    fn is_like(&self, old: &Cookie, now: i64) -> bool {
        let as_long = match (self.expires, old.expires) {
            (Some(new), Some(old)) => {
                let by = new.saturating_sub(old).saturating_abs();
                by.saturating_mul(10) <= new.saturating_sub(now)
            }
            (new, old) => new == old,
        };
        as_long
            && self.value == old.value
            && self.secure == old.secure
            && self.http_only == old.http_only
            && self.same_site == old.same_site
    }
}
// With a cookie one is signed in, so none of these says what is in it: what is
// written that way may end in a file that somebody sends to us.
impl fmt::Debug for Cookie {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "a cookie of {} bytes for {}",
            self.value.len(),
            self.domain
        )
    }
}
impl fmt::Debug for Jar {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} cookies", self.all.len())
    }
}

/// What belongs to one owner: a name that somebody can have, and whether the
/// way there is safe, as whoever sits in between could be anybody otherwise.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Owner(bool, String);
impl Owner {
    pub fn of(url: &Url) -> Option<Owner> {
        url.host.as_ref()?;
        let host = url.hostname();
        let name = suffixes::owned(&host).unwrap_or(&host).to_string();
        Some(Owner(matches!(&*url.scheme, "https" | "wss"), name))
    }
    /// As the start of an address.
    pub fn site(&self) -> String {
        let scheme = if self.0 { "https" } else { "http" };
        format!("{scheme}://{}", self.1)
    }
    pub fn at(url: &str) -> Option<Owner> {
        Owner::of(&Url::parse(url, None)?)
    }
}
/// Whose a cookie's domain is.
fn owner_of(domain: &str) -> &str {
    suffixes::owned(domain).unwrap_or(domain)
}

/// What a request is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Step {
    /// Something for the page that is there.
    #[default]
    No,
    /// A page in a frame.
    Frame,
    /// Another page in front.
    Page,
}
/// Why something is asked for, which decides about the cookies that go with it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Why {
    /// Whose all of it has to be. `None` when nobody has said, and then nothing
    /// counts as the same site.
    owner: Option<Owner>,
    /// Somebody else has had a hand in it.
    crossed: bool,
    step: Step,
    /// Asking changes nothing there, as far as its method says.
    safe: bool,
    /// No cookies at all, as the script wants it.
    without: bool,
}
impl Why {
    /// Something asked for on behalf of the page at `front`. `from` is the
    /// origin that wants it, which is another one within a frame.
    pub fn asked(front: &str, from: &str, step: Step, method: &str) -> Why {
        let from = Owner::at(from);
        // It is the page in front that is left, whoever makes it go.
        let owner = if step == Step::Page {
            from.clone()
        } else {
            Owner::at(front)
        };
        Why {
            crossed: owner.is_none() || from != owner,
            owner,
            step,
            safe: is_safe_method(method),
            without: false,
        }
    }
    /// A step to a page that no other page has asked for: an address that was
    /// typed, a bookmark, a step back.
    pub fn by_hand(url: &str) -> Why {
        Why {
            owner: Owner::at(url),
            step: Step::Page,
            safe: true,
            ..Why::default()
        }
    }
    /// Whether another site has a hand in asking for this address.
    #[cfg(feature = "offline")]
    pub fn is_crossed(&self, url: &str) -> bool {
        self.is_foreign(&Url::parse(url, None))
    }
    /// Another site has had it before.
    pub fn sent_on(self) -> Why {
        Why {
            crossed: true,
            ..self
        }
    }
    pub fn without(self) -> Why {
        Why {
            without: true,
            ..self
        }
    }
    /// The same on the way to another address, where the last one has sent it,
    /// perhaps with another method. Once somebody else was on the way it stays
    /// so.
    pub fn through(&self, last: &str, next_method: &str) -> Why {
        Why {
            crossed: self.is_foreign(&Url::parse(last, None)),
            safe: is_safe_method(next_method),
            ..self.clone()
        }
    }
    fn is_foreign(&self, url: &Option<Url>) -> bool {
        let owner = url.as_ref().and_then(Owner::of);
        self.crossed || owner.is_none() || owner != self.owner
    }
    /// Whether anything that comes back from there may be kept.
    fn keeps(&self, url: &Url) -> bool {
        !self.without && (self.step == Step::Page || !self.is_foreign(&Some(url.clone())))
    }
    fn lets(&self, url: &Url, c: &Cookie) -> bool {
        if self.without {
            return false;
        }
        if !self.is_foreign(&Some(url.clone())) {
            return true;
        }
        self.step == Step::Page
            && match c.same_site {
                SameSite::Strict => false,
                SameSite::None => true,
                // A form that somebody else has made up may do harm in the name
                // of whoever is signed in. A site that wants such forms says so.
                SameSite::Lax | SameSite::Default => self.safe,
            }
    }
}
fn is_safe_method(m: &str) -> bool {
    matches!(m, "GET" | "HEAD" | "OPTIONS" | "TRACE")
}

#[derive(Clone, Default)]
pub struct Jar {
    all: Vec<Cookie>,
    turn: u64,
    changed: bool,
    /// Bytes beyond those that a reader has for them.
    more: usize,
}
/// The first line of what is kept, and the sign between two parts of a line,
/// which no cookie can have in it.
const HEAD: &str = "cookies 1\n";
const BETWEEN: char = '\u{1F}';

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t')
}
fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(i) if i > 0 && path.starts_with('/') => path[..i].into(),
        _ => "/".into(),
    }
}
fn path_matches(path: &str, cookie: &str) -> bool {
    path.strip_prefix(cookie)
        .is_some_and(|rest| rest.is_empty() || cookie.ends_with('/') || rest.starts_with('/'))
}
fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|rest| rest.ends_with('.'))
}
/// Addresses whose way no stranger can listen on.
fn is_safe(url: &Url) -> bool {
    matches!(&*url.scheme, "https" | "wss")
        || matches!(&url.host, Some(Host::V4(n)) if n >> 24 == 127)
        || matches!(&url.host, Some(Host::Domain(d)) if d == "localhost" || d.ends_with(".localhost"))
}

impl Jar {
    pub fn new() -> Jar {
        Jar::default()
    }
    pub fn all(&self) -> &[Cookie] {
        &self.all
    }
    /// Says that something has changed since this was last asked, so that
    /// whoever keeps the jar need not compare.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// The cookies that go with a request. As in all headers, each character
    /// stands for one byte.
    pub fn for_request(&mut self, url: &str, why: &Why) -> String {
        self.find(url, |url, c| why.lets(url, c))
    }
    /// Takes what an answer says about cookies, in all of its headers.
    pub fn answered(&mut self, url: &str, headers: &[(String, String)], why: &Why) {
        let Some(parsed) = Url::parse(url, None).filter(|u| why.keeps(u)) else {
            return;
        };
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("set-cookie") {
                self.set(url, value, false);
            }
        }
        // What comes with the wish to be forgotten is forgotten as well.
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("clear-site-data") && is_safe(&parsed) {
                let wanted = |v: &str| matches!(v.trim(), "\"cookies\"" | "\"*\"");
                if value.split(',').any(wanted) {
                    self.clear_site(url);
                }
            }
        }
    }
    /// Forgets all that the owner of an address has set.
    pub fn clear_site(&mut self, url: &str) {
        let Some(url) = Url::parse(url, None) else {
            return;
        };
        let host = url.hostname();
        let owner = owner_of(&host);
        let before = self.all.len();
        self.all.retain(|c| owner_of(&c.domain) != owner);
        self.changed |= self.all.len() != before;
    }
    pub fn clear(&mut self) {
        self.changed |= !self.all.is_empty();
        self.all.clear();
    }

    /// All of it as a text to be kept, of 256 KB at most. Nobody but
    /// [`Jar::read`] has to understand it, and nobody else should see it: with
    /// it one is signed in. Ask [`Jar::take_changed`] first whether it has to be
    /// kept anew.
    pub fn write(&self) -> String {
        let mut out = String::from(HEAD);
        for c in &self.all {
            let site = match c.same_site {
                SameSite::Default => 'd',
                SameSite::None => 'n',
                SameSite::Lax => 'l',
                SameSite::Strict => 's',
            };
            let flag = |on: bool, c: char| if on { c } else { '-' };
            let flags = [
                flag(c.host_only, 'h'),
                flag(c.secure, 's'),
                flag(c.http_only, 'o'),
                site,
            ];
            out.push_str(&String::from_iter(flags));
            let expires = c.expires.map_or(String::new(), |t| t.to_string());
            let used = c.used.to_string();
            // None of these can hold the sign in between, see `read`.
            for x in [&used, &expires, &c.domain, &c.path, &c.name, &c.value] {
                out.push(BETWEEN);
                out.push_str(x);
            }
            out.push('\n');
        }
        out
    }
    /// Reads what [`Jar::write`] has written. Whatever is wrong in it is left
    /// out: nobody is better off without the rest.
    pub fn read(text: &str) -> Jar {
        Jar::read_with(text, 0)
    }
    /// The same for a program with room for so many bytes more, now and later.
    /// On a computer nobody is to be signed out for having read a lot.
    pub fn read_with(text: &str, more: usize) -> Jar {
        let mut jar = Jar { more, ..Jar::new() };
        let Some(lines) = text.strip_prefix(HEAD) else {
            return jar;
        };
        for line in lines.split('\n').take(MOST) {
            if let Some(c) = read_kept(line) {
                jar.turn += 1;
                jar.all.push(Cookie {
                    turn: jar.turn,
                    ..c
                });
            }
        }
        jar.keep_within();
        jar.changed = false;
        jar
    }

    /// Puts what was kept under what has come since. Where both have the same
    /// cookie, the newer one stays, unless only the server may touch the older
    /// one and the newer may be from a script: nobody knew then that it was not
    /// free.
    pub fn add_older(&mut self, older: Jar) {
        let newer = std::mem::replace(&mut self.all, older.all);
        for c in newer {
            let is_taken = |x: &Cookie| x.http_only && !c.http_only && x.is_same(&c);
            if self.all.iter().any(is_taken) {
                continue;
            }
            self.all.retain(|x| !x.is_same(&c));
            let turn = older.turn + c.turn;
            self.all.push(Cookie { turn, ..c });
        }
        self.turn += older.turn;
        self.keep_within();
    }

    /// Takes a line as in a `Set-Cookie` header. What is not allowed is let go
    /// without a word, as the standard asks.
    pub fn set(&mut self, url: &str, line: &str, by_script: bool) {
        let Some(url) = Url::parse(url, None) else {
            return;
        };
        // Scripts write text and servers bytes, and what is kept is bytes.
        let bytes: String;
        let line = if by_script {
            bytes = line.bytes().map(char::from).collect();
            &bytes
        } else {
            line
        };
        if url.host.is_none() || matches!(url.scheme.as_str(), "file") {
            return;
        }
        if let Some(c) = read(&url, line, by_script) {
            self.put(&url, c, by_script);
        }
    }
    fn put(&mut self, url: &Url, mut c: Cookie, by_script: bool) {
        self.all.retain(|x| x.expires.is_none_or(|t| t > now()));
        if !c.secure && !is_safe(url) {
            // One without protection may not hide one that has it.
            let hides = self.all.iter().any(|x| {
                x.secure
                    && x.name == c.name
                    && (domain_matches(&x.domain, &c.domain)
                        || domain_matches(&c.domain, &x.domain))
                    && path_matches(&c.path, &x.path)
            });
            if hides {
                return;
            }
        }
        self.turn += 1;
        c.turn = self.turn;
        let mut is_new = false;
        if let Some(i) = self.all.iter().position(|x| x.is_same(&c)) {
            if by_script && self.all[i].http_only {
                return;
            }
            let old = self.all.remove(i);
            c.turn = old.turn;
            self.changed |= !c.is_like(&old, now());
        } else {
            is_new = true;
        }
        if c.expires.is_some_and(|t| t <= now()) {
            return;
        }
        self.all.push(c);
        self.changed |= is_new;
        self.keep_within();
    }
    /// Lets some go where there are too many.
    fn keep_within(&mut self) {
        let weight: usize = self.all.iter().map(Cookie::weigh).sum();
        let room = MOST_IN_ALL + self.more;
        if self.all.len() <= MOST_PER_SITE && HEAD.len() + weight <= room {
            return;
        }
        let time = now();
        // The one that is needed least comes last.
        let least = |c: &Cookie| {
            let idle = c.expires.is_none() && time.saturating_sub(c.used) > IDLE;
            std::cmp::Reverse((!idle, c.used, c.turn))
        };
        self.all.sort_by_key(least);
        let mut sites: HashMap<&str, usize> = HashMap::new();
        let (mut count, mut weight) = (0, HEAD.len());
        let stays = self.all.iter().map(|c| {
            let of = sites.entry(owner_of(&c.domain)).or_default();
            let fits = *of < MOST_PER_SITE && count < MOST && weight + c.weigh() <= room;
            if fits {
                *of += 1;
                count += 1;
                weight += c.weigh();
            }
            fits
        });
        let mut stays = stays.collect::<Vec<bool>>().into_iter();
        self.all.retain(|_| stays.next().unwrap_or(false));
        self.all.sort_by_key(|c| c.turn);
    }
    /// What is sent to an address, or shown to a script there.
    pub fn get(&mut self, url: &str, by_script: bool) -> String {
        let all = self.find(url, |_, c| !(by_script && c.http_only));
        if !by_script || all.is_ascii() {
            return all;
        }
        let bytes: Vec<u8> = all.chars().map(|c| c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
    fn find(&mut self, url: &str, lets: impl Fn(&Url, &Cookie) -> bool) -> String {
        let Some(url) = Url::parse(url, None) else {
            return String::new();
        };
        let host = url.hostname();
        let path = url.pathname();
        let safe = is_safe(&url);
        let time = now();
        let mut found: Vec<&mut Cookie> = self
            .all
            .iter_mut()
            .filter(|c| {
                c.expires.is_none_or(|t| t > time)
                    && (if c.host_only {
                        c.domain == host
                    } else {
                        domain_matches(&host, &c.domain)
                    })
                    && path_matches(&path, &c.path)
                    && (safe || !c.secure)
                    && lets(&url, c)
            })
            .collect();
        found.iter_mut().for_each(|c| c.used = time);
        found.sort_by(|a, b| b.path.len().cmp(&a.path.len()).then(a.turn.cmp(&b.turn)));
        let parts: Vec<String> = found
            .into_iter()
            .map(|c| {
                if c.name.is_empty() {
                    c.value.clone()
                } else {
                    format!("{}={}", c.name, c.value)
                }
            })
            .collect();
        parts.join("; ")
    }
}

/// Whether a line that a script on this page writes sets a cookie or takes one
/// away.
pub fn is_kept(url: &str, line: &str) -> bool {
    let line: String = line.bytes().map(char::from).collect();
    Url::parse(url, None).is_some_and(|url| read(&url, &line, true).is_some())
}
/// Reads one line. `None` when it sets nothing.
fn read(url: &Url, line: &str, by_script: bool) -> Option<Cookie> {
    if line
        .chars()
        .any(|c| (c < ' ' && c != '\t') || c == '\u{7F}')
    {
        return None;
    }
    let mut parts = line.split(';');
    let pair = parts.next().unwrap_or("");
    let (name, value) = pair.split_once('=').unwrap_or(("", pair));
    let (name, value) = (name.trim_matches(is_space), value.trim_matches(is_space));
    if (name.is_empty() && value.is_empty())
        || name.chars().chain(value.chars()).count() > MOST_BYTES
    {
        return None;
    }
    let host = url.hostname();
    let mut c = Cookie {
        name: name.into(),
        value: value.into(),
        domain: host.clone(),
        host_only: true,
        path: default_path(&url.pathname()),
        expires: None,
        secure: false,
        http_only: false,
        same_site: SameSite::Default,
        turn: 0,
        used: now(),
    };
    let (mut max_age, mut expires, mut domain, mut has_path) = (None, None, None, false);
    for part in parts {
        let (key, v) = part.split_once('=').unwrap_or((part, ""));
        let (key, v) = (key.trim_matches(is_space), v.trim_matches(is_space));
        if v.len() > MOST_ATTRIBUTE {
            continue;
        }
        match &*key.to_ascii_lowercase() {
            "expires" => {
                if let Some(t) = read_date(v) {
                    expires = Some(t.min(now() + LONGEST));
                }
            }
            "max-age" => {
                let digits = v.strip_prefix('-').unwrap_or(v);
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    let n: i64 =
                        v.parse()
                            .unwrap_or(if v.starts_with('-') { -1 } else { i64::MAX });
                    max_age = Some(if n <= 0 {
                        i64::MIN
                    } else {
                        now() + n.min(LONGEST)
                    });
                }
            }
            // Nobody has this one, unless a better one comes after it.
            "domain" if v == "." => domain = Some(v.into()),
            "domain" => domain = Some(v.strip_prefix('.').unwrap_or(v).to_ascii_lowercase()),
            "path" => {
                has_path = v.starts_with('/');
                c.path = if has_path {
                    v.into()
                } else {
                    default_path(&url.pathname())
                };
            }
            "secure" => c.secure = true,
            "httponly" => c.http_only = true,
            "samesite" => {
                c.same_site = match &*v.to_ascii_lowercase() {
                    "none" => SameSite::None,
                    "lax" => SameSite::Lax,
                    "strict" => SameSite::Strict,
                    _ => SameSite::Default,
                };
            }
            _ => {}
        }
    }
    c.expires = max_age.or(expires);
    if let Some(d) = domain.filter(|d| !d.is_empty()) {
        let d = match Host::parse(&d, true)? {
            Host::Domain(d) => d,
            // An address in numbers has nothing below it.
            h if h.text() == host => h.text(),
            _ => return None,
        };
        if d != host {
            // An end such as `co.uk` belongs to nobody.
            if !domain_matches(&host, &d) || suffixes::owned(&d).is_none() {
                return None;
            }
        }
        // Who has such an end for an address keeps the cookie to itself.
        c.host_only = d == host && suffixes::owned(&d).is_none();
        c.domain = d;
    }
    if (c.secure && !is_safe(url)) || (c.http_only && by_script) {
        return None;
    }
    if c.same_site == SameSite::None && !c.secure {
        return None;
    }
    keeps_its_word(&c, has_path).then_some(c)
}
/// Whether a cookie is what its name promises.
fn keeps_its_word(c: &Cookie, has_path: bool) -> bool {
    let label = if c.name.is_empty() { &c.value } else { &c.name };
    let label = label.to_ascii_lowercase();
    let host_wide = c.secure && c.host_only && c.path == "/" && has_path;
    if c.name.is_empty() {
        !["__secure-", "__host-", "__http-", "__host-http-"]
            .iter()
            .any(|p| label.starts_with(p))
    } else if label.starts_with("__host-http-") {
        host_wide && c.http_only
    } else if label.starts_with("__host-") {
        host_wide
    } else if label.starts_with("__http-") {
        c.secure && c.http_only
    } else {
        !label.starts_with("__secure-") || c.secure
    }
}
/// Reads a line of what was kept, which somebody may have changed or cut off.
fn read_kept(line: &str) -> Option<Cookie> {
    let parts: Vec<&str> = line.split(BETWEEN).collect();
    let &[flags, used, expires, domain, path, name, value] = &parts[..] else {
        return None;
    };
    let &[host_only, secure, http_only, site] = flags.as_bytes() else {
        return None;
    };
    let on = |b: u8, c: u8| match b {
        b'-' => Some(false),
        b if b == c => Some(true),
        _ => None,
    };
    let time = now();
    let past = |t: &str| t.parse::<i64>().ok().map(|t| t.clamp(0, time));
    let expires = match expires {
        "" => None,
        t => Some(t.parse::<i64>().ok()?),
    };
    let c = Cookie {
        name: name.into(),
        value: value.into(),
        domain: domain.into(),
        host_only: on(host_only, b'h')?,
        path: path.into(),
        // A clock that was wrong keeps nothing for ever.
        expires: expires.map(|t| t.min(time.saturating_add(LONGEST))),
        secure: on(secure, b's')?,
        http_only: on(http_only, b'o')?,
        same_site: match site {
            b'd' => SameSite::Default,
            b'n' => SameSite::None,
            b'l' => SameSite::Lax,
            b's' => SameSite::Strict,
            _ => return None,
        },
        turn: 0,
        used: past(used)?,
    };
    let signs = |s: &str| s.chars().any(|c| (c < ' ' && c != '\t') || c == '\u{7F}');
    let host = Host::parse(domain, true)?.text();
    let right = host == domain
        && (c.host_only || suffixes::owned(domain).is_some())
        && c.path.starts_with('/')
        && c.expires.is_none_or(|t| t > time)
        && c.name.len() + c.value.len() <= MOST_BYTES
        && !(c.name.is_empty() && c.value.is_empty())
        && !(c.same_site == SameSite::None && !c.secure)
        && ![&c.name, &c.value, &c.path].iter().any(|s| signs(s))
        && !c.name.contains([';', '='])
        && !c.value.contains(';')
        && !c.path.contains(';')
        && keeps_its_word(&c, true);
    right.then_some(c)
}

/// A date in any of the many ways servers write one.
pub fn read_date(s: &str) -> Option<i64> {
    let is_delimiter = |c: char| matches!(c, '\t' | ' '..='/' | ';'..='@' | '['..='`' | '{'..='~');
    let (mut time, mut day, mut month, mut year) = (None, None, None, None);
    let number = |t: &str, least: usize, most: usize| -> Option<i64> {
        let n = t.bytes().take_while(u8::is_ascii_digit).count();
        (n >= least && n <= most)
            .then(|| t[..n].parse().ok())
            .flatten()
    };
    for token in s.split(is_delimiter).filter(|t| !t.is_empty()) {
        if time.is_none() {
            let parts: Vec<&str> = token.splitn(3, ':').collect();
            if let [h, m, sec] = parts[..] {
                let plain = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
                if plain(h) && plain(m) {
                    if let (Some(h), Some(m), Some(sec)) =
                        (number(h, 1, 2), number(m, 1, 2), number(sec, 1, 2))
                    {
                        time = Some((h, m, sec));
                        continue;
                    }
                }
            }
        }
        if day.is_none() {
            if let Some(d) = number(token, 1, 2) {
                day = Some(d);
                continue;
            }
        }
        if month.is_none() {
            const NAMES: [&str; 12] = [
                "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
            ];
            let low = token.to_ascii_lowercase();
            if let Some(i) = NAMES.iter().position(|n| low.starts_with(n)) {
                month = Some(i as i64 + 1);
                continue;
            }
        }
        if year.is_none() {
            year = number(token, 2, 4).map(|y| match y {
                70..=99 => y + 1900,
                0..=69 => y + 2000,
                _ => y,
            });
        }
    }
    let ((h, m, s), d, mon, y) = (time?, day?, month?, year?);
    if !(1..=31).contains(&d) || y < 1601 || h > 23 || m > 59 || s > 59 {
        return None;
    }
    let days = days_before(y, mon, d);
    // The thirtieth of February and its like do not exist.
    let next = if mon == 12 {
        days_before(y + 1, 1, 1)
    } else {
        days_before(y, mon + 1, 1)
    };
    (days < next).then_some(days * 86400 + h * 3600 + m * 60 + s)
}
/// Days from 1970 to a date of our calendar.
fn days_before(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_that_is_only_a_dot_is_refused() {
        let mut jar = Jar::new();
        jar.set("https://a.com/", "a=1; Domain=.", false);
        assert!(jar.all().is_empty());
        jar.set(
            "https://a.com/",
            "b=1; Domain=.; Domain=a.com; Max-Age=0",
            false,
        );
        jar.set("https://b.com/", "b=2; Domain=.; Domain=b.com", false);
        assert_eq!(jar.get("https://b.com/", false), "b=2");
        jar.set("https://a.com/", "a=1; Domain=", false);
        assert_eq!(jar.get("https://a.com/", false), "a=1");
    }
    #[test]
    fn a_cookie_goes_back_where_it_belongs_and_nowhere_else() {
        let mut j = Jar::new();
        j.set("https://a.b.test/x/y", "one=1", true);
        j.set("https://a.b.test/x/y", "two=2; Domain=b.test; Path=/", true);
        assert_eq!(j.get("https://a.b.test/x/z", true), "one=1; two=2");
        assert_eq!(j.get("https://c.b.test/", true), "two=2");
        assert_eq!(j.get("https://a.b.test/xy", true), "two=2");
        assert_eq!(j.get("https://b.test.evil.test/", true), "");
    }

    #[test]
    fn a_script_neither_sees_nor_replaces_what_only_the_server_may() {
        let mut j = Jar::new();
        j.set("https://a.test/", "id=1; HttpOnly", false);
        j.set("https://a.test/", "id=2", true);
        assert_eq!(j.get("https://a.test/", true), "");
        assert_eq!(j.get("https://a.test/", false), "id=1");
    }

    #[test]
    fn scripts_see_text_where_servers_see_bytes() {
        let at = "https://a.com/";
        let mut jar = Jar::new();
        jar.set(at, "caf\u{C3}\u{A9}=\u{E6}\u{98}\u{A5}", false);
        assert_eq!(jar.get(at, true), "caf\u{E9}=\u{6625}");
        jar.set(at, "caf\u{E9}=\u{E9}", true);
        assert_eq!(jar.get(at, false), "caf\u{C3}\u{A9}=\u{C3}\u{A9}");
        let mut again = Jar::read(&jar.write());
        assert_eq!(again.get(at, true), "caf\u{E9}=\u{E9}");
    }
    #[test]
    fn what_was_kept_goes_under_what_has_come_since() {
        let at = "https://a.com/";
        let mut older = Jar::new();
        older.set(at, "a=1; Max-Age=99", false);
        older.set(at, "b=1; Max-Age=99", false);
        let mut jar = Jar::new();
        jar.set(at, "b=2", false);
        jar.set(at, "c=2", false);
        jar.add_older(Jar::read(&older.write()));
        assert_eq!(jar.get(at, false), "a=1; b=2; c=2");
        jar.set(at, "d=3", false);
        assert_eq!(jar.get(at, false), "a=1; b=2; c=2; d=3");
        assert!(jar.take_changed());
    }
    #[test]
    fn a_script_does_not_replace_what_only_the_server_may_before_it_was_read() {
        let at = "https://a.com/";
        let mut older = Jar::new();
        older.set(at, "id=1; Max-Age=99; HttpOnly", false);
        older.set(at, "both=1; Max-Age=99; HttpOnly", false);
        let mut jar = Jar::new();
        jar.set(at, "id=2; Max-Age=99", true);
        jar.set(at, "both=2; Max-Age=99; HttpOnly", false);
        jar.add_older(older);
        assert_eq!(jar.get(at, false), "id=1; both=2");
        assert_eq!(jar.get(at, true), "");
    }
    #[test]
    fn a_date_that_has_passed_takes_the_cookie_away() {
        let mut j = Jar::new();
        j.set("http://a.test/", "a=1", true);
        j.set(
            "http://a.test/",
            "a=; expires=Thu, 01 Jan 1970 00:00:00 GMT",
            true,
        );
        assert_eq!(j.get("http://a.test/", true), "");
        assert_eq!(
            read_date("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(784_111_777)
        );
        assert_eq!(read_date("30 Feb 2020 00:00:00"), None);
    }

    #[test]
    fn a_name_that_promises_safety_has_to_keep_it() {
        let mut j = Jar::new();
        j.set("https://a.test/", "__Host-a=1; Secure", false);
        j.set("https://a.test/", "__Host-b=1; Secure; Path=/", false);
        j.set("http://a.test/", "c=1; Secure", false);
        assert_eq!(j.get("https://a.test/", false), "__Host-b=1");
    }

    // ---- Which requests they go with ----

    const HOME: &str = "https://www.example.co.uk";
    fn signed_in() -> Jar {
        let mut j = Jar::new();
        for line in [
            "strict=1; SameSite=Strict; Secure",
            "lax=1; SameSite=Lax",
            "none=1; SameSite=None; Secure",
            "unsaid=1; HttpOnly",
        ] {
            j.set(HOME, line, false);
        }
        j
    }
    #[track_caller]
    fn sends(why: &Why, want: &str) {
        assert_eq!(signed_in().for_request(HOME, why), want);
    }
    const ALL: &str = "strict=1; lax=1; none=1; unsaid=1";
    const AWAY: &str = "https://example.org";

    #[test]
    fn a_page_gets_its_own_cookies_for_all_it_asks_for() {
        for from in [HOME, "https://other.example.co.uk"] {
            for step in [Step::No, Step::Frame, Step::Page] {
                for method in ["GET", "POST"] {
                    sends(&Why::asked(from, from, step, method), ALL);
                }
            }
        }
        sends(&Why::by_hand(HOME), ALL);
        sends(&Why::by_hand(HOME).without(), "");
    }
    #[test]
    fn what_other_sites_ask_for_goes_without_cookies() {
        for step in [Step::No, Step::Frame] {
            // Another page, a frame of a stranger, a page in a frame of theirs,
            // and nobody knows who.
            for (front, from) in [
                (AWAY, AWAY),
                (HOME, AWAY),
                (AWAY, HOME),
                (HOME, "null"),
                ("", ""),
            ] {
                sends(&Why::asked(front, from, step, "GET"), "");
            }
        }
        // The same name by a way that is not safe is somebody else.
        let plain = "http://www.example.co.uk";
        sends(&Why::asked(plain, plain, Step::No, "GET"), "");
        sends(&Why::default(), "");
    }
    #[test]
    fn a_step_from_elsewhere_has_the_cookies_that_allow_it() {
        sends(
            &Why::asked(AWAY, AWAY, Step::Page, "GET"),
            "lax=1; none=1; unsaid=1",
        );
        // Two owners below the same end are strangers.
        let twin = "https://www.other.co.uk";
        sends(
            &Why::asked(twin, twin, Step::Page, "GET"),
            "lax=1; none=1; unsaid=1",
        );
        sends(&Why::asked(AWAY, AWAY, Step::Page, "POST"), "none=1");
    }
    #[test]
    fn a_form_of_another_site_takes_along_only_what_its_owner_lets_go_there() {
        // Some sites are told in this way that somebody has signed in at
        // another one. They say so with the cookie they wait with.
        let mut j = Jar::new();
        j.set(HOME, "wait=1; SameSite=None; Secure", false);
        j.set(HOME, "unsaid=1; Secure", false);
        j.set(HOME, "odd=1; SameSite=Sometimes; Secure", false);
        j.set(HOME, "lax=1; SameSite=Lax; Secure", false);
        j.set(HOME, "strict=1; SameSite=Strict; Secure", false);
        let form = |step| Why::asked(AWAY, AWAY, step, "POST");
        assert_eq!(j.for_request(HOME, &form(Step::Page)), "wait=1");
        assert_eq!(j.for_request(HOME, &form(Step::Frame)), "");
        // Nor without a cipher.
        let plain = HOME.replace("https:", "http:");
        assert_eq!(j.for_request(&plain, &form(Step::Page)), "");
        // One that leaves the site on the way back is no longer its own.
        let round = Why::asked(HOME, HOME, Step::Page, "POST").through(AWAY, "POST");
        assert_eq!(j.for_request(HOME, &round), "wait=1");
    }
    #[test]
    fn somebody_else_on_the_way_counts_for_the_rest_of_it() {
        let back = Why::by_hand(HOME).through(HOME, "GET").through(AWAY, "GET");
        sends(&back, "lax=1; none=1; unsaid=1");
        sends(&back.through(HOME, "GET"), "lax=1; none=1; unsaid=1");
        sends(&Why::by_hand(HOME).through(HOME, "GET"), ALL);
        let within = Why::asked(HOME, HOME, Step::No, "GET");
        sends(&within.through(HOME, "GET"), ALL);
        sends(&within.through(AWAY, "GET"), "");
        // A form that turns into a look at a page.
        let form = Why::asked(AWAY, AWAY, Step::Page, "POST");
        sends(&form.through(HOME, "GET"), "lax=1; none=1; unsaid=1");
    }
    #[test]
    fn only_the_page_in_front_leaves_cookies() {
        let line = [("Set-Cookie".to_string(), "a=1".to_string())];
        let kept = |why: &Why| {
            let mut j = Jar::new();
            j.answered(HOME, &line, why);
            j.all().len()
        };
        assert_eq!(kept(&Why::asked(HOME, HOME, Step::No, "GET")), 1);
        assert_eq!(kept(&Why::asked(AWAY, AWAY, Step::Page, "GET")), 1);
        assert_eq!(kept(&Why::asked(AWAY, AWAY, Step::No, "GET")), 0);
        assert_eq!(kept(&Why::asked(AWAY, HOME, Step::Frame, "GET")), 0);
        assert_eq!(kept(&Why::by_hand(HOME).without()), 0);
    }
    #[test]
    fn nobody_sets_a_cookie_for_an_end_that_belongs_to_all() {
        let mut j = Jar::new();
        j.set("https://a.co.uk/", "a=1; Domain=co.uk", false);
        j.set("https://one.github.io/", "a=1; Domain=github.io", false);
        assert_eq!(j.all().len(), 0);
        j.set("https://github.io/", "a=1; Domain=github.io", false);
        assert_eq!(j.get("https://github.io/", true), "a=1");
        assert_eq!(j.get("https://one.github.io/", true), "");
    }
    #[test]
    fn a_site_can_ask_to_be_forgotten() {
        let mut j = signed_in();
        j.set(AWAY, "a=1", false);
        let why = Why::by_hand(HOME);
        let head = |v: &str| [("Clear-Site-Data".to_string(), v.to_string())];
        j.answered(HOME, &head("\"cache\""), &why);
        assert_eq!(j.all().len(), 5);
        j.answered(
            "https://example.co.uk/bye",
            &head("\"cache\", \"cookies\""),
            &why,
        );
        assert_eq!(j.all().len(), 1);
        let mut both = vec![("Set-Cookie".to_string(), "a=1".to_string())];
        both.extend(head("\"*\""));
        j.answered(HOME, &both, &why);
        assert_eq!(j.all().len(), 1);
    }

    // ---- What is kept ----

    #[test]
    fn a_jar_comes_back_as_it_was_kept() {
        let mut j = signed_in();
        j.set(
            HOME,
            "a=\tä=1; Domain=example.co.uk; Path=/x; Max-Age=1000",
            false,
        );
        j.set("https://127.0.0.1:81/", "n=1", false);
        assert!(j.take_changed() && !j.take_changed());
        let mut back = Jar::read(&j.write());
        assert!(!back.take_changed());
        let plain = |j: &Jar| {
            let all = j.all().iter().cloned();
            all.map(|c| Cookie { turn: 0, ..c }).collect::<Vec<_>>()
        };
        assert_eq!(plain(&back), plain(&j));
    }
    #[test]
    fn what_is_wrong_in_a_kept_jar_is_left_out() {
        let text = signed_in().write();
        for i in 0..text.len() {
            // Cut off, and with one byte changed.
            assert!(Jar::read(&text[..i]).all().len() <= 4);
            for b in [b'-', b'\n', 0x1F, 0x7F, b';'] {
                let mut bytes = text.clone().into_bytes();
                bytes[i] = b;
                let text = String::from_utf8_lossy(&bytes);
                assert!(Jar::read(&text).all().len() <= 4);
            }
        }
        let line = |s: &str| {
            Jar::read(&format!("{HEAD}{}\n", s.replace('|', "\u{1F}")))
                .all()
                .len()
        };
        assert_eq!(line("h--d|1||a.test|/|a|1"), 1);
        // An end that belongs to all, a time that is over, a path that is none,
        // a promise that is not kept, and a cookie that ends in the middle.
        assert_eq!(line("---d|1||co.uk|/|a|1"), 0);
        assert_eq!(line("h--d|1|2|a.test|/|a|1"), 0);
        assert_eq!(line("h--d|1||a.test|x|a|1"), 0);
        assert_eq!(line("h--d|1||a.test|/|__Host-a|1"), 0);
        assert_eq!(line("h--n|1||a.test|/|a|1"), 0);
        assert_eq!(line("h--d|1||a.test|/|a|1; b=2"), 0);
        assert_eq!(line("h--d|1||a.test|/|a"), 0);
        assert_eq!(
            line("h--d|9223372036854775807|9223372036854775807|a.test|/|a|1"),
            1
        );
    }
    #[test]
    fn there_is_an_end_to_what_is_kept() {
        let mut j = Jar::new();
        for i in 0..200 {
            j.set(
                &format!("https://h{}.example.org/", i % 7),
                &format!("n{i}=1"),
                false,
            );
        }
        assert_eq!(j.all().len(), MOST_PER_SITE);
        assert_eq!(j.all()[0].name, "n20");
        let long = "x".repeat(4000);
        for i in 0..400 {
            j.set(
                &format!("https://site{i}.test/"),
                &format!("a={long}"),
                false,
            );
        }
        let weight = j.all().iter().map(Cookie::weigh).sum::<usize>();
        assert!(weight <= MOST_IN_ALL && weight > MOST_IN_ALL / 10 * 9);
        let text = j.write().len();
        assert!(text <= MOST_IN_ALL && text > MOST_IN_ALL / 10 * 9);
        // The ones that were set last are there.
        assert!(!j.get("https://site399.test/", false).is_empty());
        // A program with more room for them forgets none of these.
        let mut large = Jar::read_with(&j.write(), 4 << 20);
        let count = large.all().len();
        for i in 0..200 {
            let url = format!("https://other{i}.test/");
            large.set(&url, &format!("a={long}"), false);
        }
        assert_eq!(large.all().len(), count + 200);
    }
    #[test]
    fn what_was_not_used_for_long_goes_first_and_what_is_for_a_session_before_it() {
        let mut j = Jar::new();
        let long = "x".repeat(4000);
        for i in 0..60 {
            let ends = if i % 2 == 0 { "" } else { "; Max-Age=99999" };
            j.set(
                &format!("https://s{i}.test/"),
                &format!("a={long}{ends}"),
                false,
            );
        }
        // One of them is used every day, the others were not for a week.
        j.all.iter_mut().for_each(|c| c.used -= 7 * IDLE);
        assert!(!j
            .for_request("https://s0.test/", &Why::by_hand("https://s0.test/"))
            .is_empty());
        for i in 60..80 {
            j.set(&format!("https://s{i}.test/"), &format!("a={long}"), false);
        }
        let has = |i: usize| j.all.iter().any(|c| c.domain == format!("s{i}.test"));
        assert!(has(0) && has(79) && has(1) && has(59));
        assert!(!has(2));
    }
    #[test]
    fn a_jar_is_kept_anew_only_when_it_says_something_else() {
        let mut j = Jar::new();
        let mut set = |line: &str| {
            j.set("https://a.test/", line, false);
            j.take_changed()
        };
        assert!(set("a=1; Max-Age=1000"));
        assert!(!set("a=1; Max-Age=1010"));
        assert!(set("a=1; Max-Age=5000"));
        assert!(set("a=2; Max-Age=5000"));
        assert!(set("a=2; Max-Age=0"));
        assert!(!set("a=2; Max-Age=0"));
        assert!(!set(""));
    }
    #[test]
    fn nothing_that_is_written_for_us_says_what_is_in_a_cookie() {
        let mut j = Jar::new();
        j.set("https://a.test/", "name=hidden", false);
        let head = crate::net::Head {
            headers: vec![("Set-Cookie".into(), "name=hidden".into())],
            ..Default::default()
        };
        let request = crate::net::Request {
            headers: vec![("Cookie".into(), "name=hidden".into())],
            ..Default::default()
        };
        let mut all = format!("{j:?} {:?} {head:?} {request:?}", j.all()[0]);
        all += &format!("{:?}", crate::net::Arrival::Head(head));
        all += &format!("{:?}", crate::net::Arrival::Data(b"hidden".to_vec()));
        assert!(
            !all.contains("hidden") && !all.contains("104, 105"),
            "{all}"
        );
    }
}

//! What sites have asked Browse to remember for their own scripts:
//! `localStorage`, `sessionStorage` and databases.
//!
//! What belongs to one site is one value in the reader's storage, asked for
//! when a page of it is asked for and written when it has changed. A frame of
//! another site has a place of its own there, so that nobody is known again
//! from one site to the next, and that place goes with the site in front.
//!
//! What lies in there may be as good as a cookie: whoever has it can be signed
//! in. So it is written only where Cobalt keeps it sealed and off the card, and
//! otherwise lasts until Browse is closed. Nothing here prints any of it.

use crate::jar;
use kobo_page::cookies::Owner;
use kobo_page::digest::{digest, Sha};
use kobo_page::shell::{Change, Kept};
use kobo_page::Text;
use kobo_sdk::{Context, SITE_PREFIX};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

/// What all sites together may keep in memory while Browse is open.
const ALL: usize = 4 * 1024 * 1024;
/// How much of one site is made ready to be written. More takes too long on
/// the reader's processor, and hardly fits in one value.
const WRITTEN: usize = 2 * 1024 * 1024;
/// The most that one value in the reader's storage can take.
const VALUE: usize = 256 * 1024;
/// What is kept free of that, as how small something gets is known only once
/// all of it is packed.
const SPARE: usize = 4 * 1024;
/// How long a site waits after it was written before it is written again. A
/// page may write many times a second, and the flash wears.
const BETWEEN: Duration = Duration::from_secs(30);
/// How what is written begins. Another way of writing it gets another number.
const VERSION: u8 = 1;

type Entries = Vec<(Text, Text)>;
type Key = (u32, Vec<u8>);

#[derive(Default)]
struct Database {
    plan: Vec<u8>,
    /// By store and key, with the head and the value.
    records: BTreeMap<Key, (Vec<u8>, Vec<u8>)>,
    /// There was no room for all of it, so what is here is not the database.
    /// The page has the rest for as long as it is open.
    is_short: bool,
}

impl Database {
    fn size(&self) -> usize {
        let records = self.records.iter();
        let records = records.map(|((_, key), (head, value))| record_size(key, head, value));
        self.plan.len() + records.sum::<usize>()
    }
}
fn record_size(key: &[u8], head: &[u8], value: &[u8]) -> usize {
    key.len() + head.len() + value.len() + 32
}

/// What one site has here, for its own pages and for others in them.
#[derive(Default)]
struct Site {
    /// By the name that the page has for whom it is kept.
    entries: BTreeMap<String, Entries>,
    /// By that name and the name of the database.
    databases: HashMap<(String, Text), Database>,
    /// The entries take no more than this when they are written, as far as is
    /// known without packing them.
    packed: usize,
    /// The same upper bound before packing. Both limits apply on each visit.
    unpacked: usize,
    /// Remember repeated attempts without keeping a second copy of the data.
    /// Different values of the same length may pack very differently.
    refused: Option<u64>,
    place: Place,
    /// Something has not been written.
    owes: bool,
    written: Option<Instant>,
    used: Option<Instant>,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    /// Nobody has asked for what was kept.
    #[default]
    Unread,
    Asked,
    Open,
    /// It could not be read. What is there stays, and what comes now lasts
    /// until Browse is closed.
    Shut,
}

#[derive(Default)]
pub(crate) struct Sites {
    by_site: BTreeMap<String, Site>,
    /// What belongs to nobody but the pages that are open: `sessionStorage`,
    /// and all that a page without a site keeps.
    session: BTreeMap<String, Entries>,
    bytes: usize,
}

fn size(entry: &(Text, Text)) -> usize {
    entry.0.bytes() + entry.1.bytes()
}

/// The site under which something is written that a page keeps under this
/// name: the one in front, which stands behind `^` when it is another. `None`
/// for what is not to outlast the page.
fn front(name: &str) -> Option<String> {
    let (origin, front) = name.split_once('^').unwrap_or((name, name));
    if origin.is_empty() || !(front.starts_with("https://") || front.starts_with("http://")) {
        return None;
    }
    Owner::at(front).map(|owner| owner.site())
}

/// The key of a site. Which sites somebody visits is not said in the names of
/// files, and an address can have letters that no key may have.
fn key(site: &str) -> String {
    let mut key = String::from(SITE_PREFIX);
    for byte in &digest(Sha::S256, site.as_bytes())[..16] {
        let _ = write!(key, "{byte:02x}");
    }
    key
}

impl Sites {
    /// Whether what is stored under this key was asked for here.
    pub(crate) fn is_theirs(key: &str) -> bool {
        key.starts_with(SITE_PREFIX)
    }

    /// Asks for what the site of this address has kept, before its page comes.
    /// The answer is quicker than any server. If it is not, the page begins
    /// with nothing and what was kept is joined to what it leaves.
    pub(crate) fn ready(&mut self, context: &mut Context, url: &str) {
        if !jar::are_on() || !context.keeps_sites_apart() {
            return;
        }
        let Some(site) = front(url) else {
            return;
        };
        let known = self.by_site.entry(site.clone()).or_default();
        known.used = Some(Instant::now());
        if known.place == Place::Unread {
            known.place = Place::Asked;
            context.store().load(key(&site));
        }
    }

    /// Takes the answer to that. `None` when it could not be read.
    #[expect(
        clippy::option_option,
        reason = "one that holds nothing is not one that could not be read"
    )]
    pub(crate) fn came(&mut self, under: &str, kept: Option<Option<&[u8]>>) {
        let site = self
            .by_site
            .iter_mut()
            .find(|(name, site)| site.place == Place::Asked && key(name) == under);
        let Some((_, site)) = site else {
            return;
        };
        let Some(kept) = kept else {
            site.place = Place::Shut;
            return;
        };
        site.place = Place::Open;
        let packed = kept.map_or(0, <[u8]>::len);
        let Some(kept) = kept.and_then(Site::read) else {
            return;
        };
        site.packed += packed;
        site.refused = None;
        let before = site.size();
        for (name, older) in kept.entries {
            let entries = site.entries.entry(name.clone()).or_default();
            let mut older: Entries = older
                .into_iter()
                .filter(|(key, _)| entries.iter().all(|newer| newer.0 != *key))
                .collect();
            for (key, value) in &older {
                site.unpacked += written_size(&name, key, value);
            }
            older.append(entries);
            *entries = older;
        }
        for (name, older) in kept.databases {
            site.databases.entry(name).or_insert(older);
        }
        self.bytes = self.bytes + site.size() - before;
        self.make_room();
    }

    /// Writes down what has changed. With `all` that is everything there is,
    /// as Browse may not come back, and otherwise what has waited long enough.
    pub(crate) fn keep(&mut self, context: &mut Context, all: bool) {
        if !jar::are_on() || !context.keeps_sites_apart() {
            return;
        }
        for (name, site) in &mut self.by_site {
            let waits = site.written.is_some_and(|at| at.elapsed() < BETWEEN);
            if !site.owes || site.place != Place::Open || (waits && !all) {
                continue;
            }
            site.owes = false;
            site.written = Some(Instant::now());
            match site.write() {
                Some(value) => context.store().save(key(name), value),
                None => context.store().forget(key(name)),
            }
        }
        self.make_room();
    }
    /// It could not be written, and is tried again with the next change.
    pub(crate) fn not_kept(&mut self, under: &str) {
        if let Some((_, site)) = self.by_site.iter_mut().find(|(name, _)| key(name) == under) {
            site.owes = true;
        }
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Lets the sites go that were looked at longest ago and are written, so
    /// that the next has room. They are asked for again when they are needed.
    fn make_room(&mut self) {
        while self.bytes > ALL / 2 {
            let newest = self.by_site.values().filter_map(|s| s.used).max();
            let oldest = self
                .by_site
                .iter()
                .filter(|(_, s)| s.place == Place::Open && !s.owes && s.used < newest)
                .min_by_key(|(_, s)| s.used)
                .map(|(name, _)| name.clone());
            let Some(site) = oldest.and_then(|name| self.by_site.remove(&name)) else {
                return;
            };
            self.bytes -= site.size();
        }
    }

    fn site(&mut self, name: &str) -> Option<&mut Site> {
        self.by_site.get_mut(&front(name)?)
    }
    /// The same, made if there is none.
    fn site_for(&mut self, name: &str) -> Option<&mut Site> {
        Some(self.by_site.entry(front(name)?).or_default())
    }

    /// What was put into `localStorage` or `sessionStorage` under this name.
    pub(crate) fn stored(&mut self, session: bool, name: &str) -> Entries {
        let entries = if !session && front(name).is_some() {
            self.site(name).and_then(|s| s.entries.get(name))
        } else {
            self.session.get(&place_of(session, name))
        };
        entries.cloned().unwrap_or_default()
    }

    /// Whether this entry would be there again at the next visit. A page that
    /// is told so can make room or do without. One that is not finds it gone.
    pub(crate) fn has_room(&mut self, session: bool, name: &str, key: &Text, value: &Text) -> bool {
        let left = ALL.saturating_sub(self.bytes);
        let is_kept = !session && front(name).is_some();
        let place = place_of(session, name);
        let entries = if is_kept {
            self.site(name).and_then(|site| site.entries.get(name))
        } else {
            self.session.get(&place)
        };
        let old = entries.and_then(|all| all.iter().find(|entry| entry.0 == *key));
        if key.bytes() + value.bytes() > left + old.map_or(0, size) {
            return false;
        }
        match self.site(name).filter(|_| is_kept) {
            // Where nothing is written it lasts until Browse is closed.
            Some(site) if matches!(site.place, Place::Asked | Place::Open) => {
                site.has_room(name, key, value)
            }
            _ => true,
        }
    }

    pub(crate) fn store(
        &mut self,
        session: bool,
        name: &str,
        key: Option<&Text>,
        value: Option<&Text>,
    ) {
        let left = ALL.saturating_sub(self.bytes);
        let is_session = session || front(name).is_none();
        let entries = if is_session {
            self.session.entry(place_of(session, name)).or_default()
        } else {
            let Some(site) = self.site_for(name) else {
                return;
            };
            site.owes = true;
            site.refused = None;
            if let (Some(key), Some(value)) = (key, value) {
                let added = written_size(name, key, value);
                site.packed += added;
                site.unpacked += added;
            }
            site.entries.entry(name.to_owned()).or_default()
        };
        let mut gone = 0;
        let mut at = None;
        let mut index = 0;
        entries.retain(|entry| {
            let goes = key.is_none_or(|key| entry.0 == *key);
            if goes {
                gone += size(entry);
                at = at.or(Some(index));
            }
            index += 1;
            !goes
        });
        let mut come = 0;
        if let (Some(key), Some(value)) = (key, value) {
            let entry = (key.clone(), value.clone());
            // Past the limit the page still has it, but the next one will not.
            if size(&entry) <= left + gone {
                come = size(&entry);
                // Where the old one was: a page may go by their order.
                entries.insert(at.unwrap_or(entries.len()), entry);
            }
        }
        self.bytes = self.bytes + come - gone;
    }

    /// The databases there are under this name, with their plans.
    pub(crate) fn databases(&mut self, name: &str) -> Vec<(Text, Vec<u8>)> {
        let site = self.site(name);
        let all = site.into_iter().flat_map(|site| &site.databases);
        // One that is short belongs to a page that is gone.
        let mut all: Vec<_> = all
            .filter(|((of, _), database)| of == name && !database.is_short)
            .map(|((_, database), kept)| (database.clone(), kept.plan.clone()))
            .collect();
        all.sort_by_cached_key(|(name, _)| name.to_str());
        all
    }
    fn database(&mut self, name: &str, database: &Text) -> Option<&mut Database> {
        let key = (name.to_owned(), database.clone());
        self.site(name)?.databases.get_mut(&key)
    }
    pub(crate) fn records(&mut self, name: &str, database: &Text) -> Vec<(u32, Vec<u8>)> {
        let kept = self.database(name, database);
        let records = kept.into_iter().flat_map(|kept| &kept.records);
        records
            .map(|((store, _), (head, _))| (*store, head.clone()))
            .collect()
    }
    pub(crate) fn record(
        &mut self,
        name: &str,
        database: &Text,
        store: u32,
        key: &[u8],
    ) -> Option<Vec<u8>> {
        let kept = self.database(name, database)?;
        let (_, value) = kept.records.get(&(store, key.to_owned()))?;
        Some(value.clone())
    }

    /// Does what a transaction has done. One for which there is no room is the
    /// page's own to remember, and from then on so is the whole database.
    pub(crate) fn change(&mut self, name: &str, database: &Text, changes: &[Change]) -> Kept {
        let left = ALL.saturating_sub(self.bytes);
        let Some(site) = self.site_for(name) else {
            return Kept::No;
        };
        let key = (name.to_owned(), database.clone());
        if let Some(Change::Gone) = changes.first() {
            if let Some(gone) = site.databases.remove(&key) {
                site.owes = true;
                self.bytes -= gone.size();
            }
            return Kept::Yes;
        }
        let is_new = !site.databases.contains_key(&key);
        let kept = site.databases.entry(key).or_default();
        let new: usize = changes
            .iter()
            .map(|change| match change {
                Change::Plan(plan) => plan.len(),
                Change::Record {
                    key, head, value, ..
                } => record_size(key, head, value.unwrap_or_default()),
                _ => 0,
            })
            .sum();
        // A database that was not here when it was first changed is missing
        // what it held before.
        if new > left || (is_new && !matches!(changes.first(), Some(Change::Plan(_)))) {
            kept.is_short = true;
        }
        if kept.is_short {
            return Kept::No;
        }
        let before = kept.size();
        for change in changes {
            match change {
                Change::Plan(plan) => kept.plan = plan.to_vec(),
                Change::Gone => {}
                Change::StoreGone(store) => kept.records.retain(|(of, _), _| of != store),
                Change::Record {
                    store,
                    key,
                    head,
                    value,
                } => {
                    let record = kept.records.entry((*store, key.to_vec())).or_default();
                    record.0 = head.to_vec();
                    if let Some(value) = value {
                        record.1 = value.to_vec();
                    }
                }
                Change::RecordGone { store, key } => {
                    kept.records.remove(&(*store, key.to_vec()));
                }
            }
        }
        let after = kept.size();
        site.owes = true;
        self.bytes = self.bytes + after - before;
        Kept::Yes
    }
}

fn place_of(session: bool, name: &str) -> String {
    let mark = if session { "tab " } else { "" };
    format!("{mark}{name}")
}

fn pack(out: &Out) -> Vec<u8> {
    let mut packed = vec![VERSION];
    packed.extend(miniz_oxide::deflate::compress_to_vec(&out.0, 1));
    packed
}
/// How long an entry is before it is packed: see [`Out::entry`].
fn written_size(name: &str, key: &Text, value: &Text) -> usize {
    let text = |text: &Text| {
        let is_narrow = text.units().all(|unit| unit < 256);
        5 + text.len() * if is_narrow { 1 } else { 2 }
    };
    4 + name.len() + text(key) + text(value)
}

/// Bytes with their length in front, four of them for a number.
#[derive(Default)]
struct Out(Vec<u8>);
impl Out {
    fn number(&mut self, n: usize) {
        // Nothing here is near four gigabytes long.
        let n = u32::try_from(n).unwrap_or(u32::MAX);
        self.0.extend(n.to_le_bytes());
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.number(bytes.len());
        self.0.extend(bytes);
    }
    fn entry(&mut self, name: &str, (key, value): &(Text, Text)) {
        self.bytes(name.as_bytes());
        self.text(key);
        self.text(value);
    }
    /// A text as its units: a script may put half a letter there. Most have
    /// only letters of one byte, which then take one.
    fn text(&mut self, text: &Text) {
        let narrow = text.units().all(|unit| unit < 256);
        self.0.push(u8::from(narrow));
        self.number(text.len());
        for unit in text.units() {
            if narrow {
                self.0.push(unit.to_le_bytes()[0]);
            } else {
                self.0.extend(unit.to_le_bytes());
            }
        }
    }
}
struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn number(&mut self) -> Option<usize> {
        let bytes = self.take(4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    }
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let count = self.number()?;
        self.take(count)
    }
    fn string(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_owned()).ok()
    }
    fn text(&mut self) -> Option<Text> {
        let narrow = self.byte()? == 1;
        let count = self.number()?;
        if narrow {
            return self.take(count).map(Text::from_latin1);
        }
        let units = self.take(count.checked_mul(2)?)?.chunks_exact(2);
        let units = units.map(|unit| u16::from_le_bytes([unit[0], unit[1]]));
        Some(Text::from_units(units.collect()))
    }
}

impl Site {
    fn size(&self) -> usize {
        let entries = self.entries.values().flatten().map(size).sum::<usize>();
        entries + self.databases.values().map(Database::size).sum::<usize>()
    }

    /// What is written down of it, packed. `None` when there is nothing.
    ///
    /// Not all of it may fit. What frames of other sites have goes first, then
    /// whole databases from the largest on, as a part of one is worth nothing,
    /// and last the longest entries. A site takes one that is missing for one
    /// that was never there.
    fn write(&self) -> Option<Vec<u8>> {
        let mut databases: Vec<_> = self
            .databases
            .iter()
            .filter(|(_, database)| !database.is_short)
            .map(|(name, database)| (name, database, database.size()))
            .collect();
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .flat_map(|(name, entries)| entries.iter().map(move |entry| (name, entry)))
            .collect();
        if databases.is_empty() && entries.is_empty() {
            return None;
        }
        let is_frame = |name: &str| name.contains('^');
        databases.sort_by_key(|(name, _, size)| (is_frame(&name.0), *size));
        entries.sort_by_key(|(name, entry)| (is_frame(name), size(entry)));
        // The page was told that its entries are kept, so a database gives way
        // to them. It goes as a whole, which a site knows from everywhere: any
        // browser may have cleared it.
        let (mut most, mut room) = (WRITTEN, WRITTEN);
        let mut has_all = true;
        loop {
            let mut taken = 0;
            let some: Vec<_> = { entries.iter() }
                .take_while(|(name, e)| {
                    taken += written_size(name, &e.0, &e.1);
                    taken <= most
                })
                .collect();
            let rest = WRITTEN.saturating_sub(taken).min(room);
            let mut taken = 0;
            let whole: Vec<_> = { databases.iter() }
                .take_while(|d| {
                    taken += d.2;
                    has_all && taken <= rest
                })
                .collect();
            let packed = self.packed(&some, &whole);
            if packed.len() <= VALUE {
                return Some(packed);
            }
            if whole.is_empty() {
                has_all = false;
                most /= 2;
            } else {
                room = rest / 2;
            }
        }
    }

    /// Whether this entry can be written with all others that are here.
    fn has_room(&mut self, name: &str, key: &Text, value: &Text) -> bool {
        // Others in the pages of a site have no more than half of its room.
        let most = VALUE - SPARE;
        let most = if name.contains('^') { most / 2 } else { most };
        let new = written_size(name, key, value);
        if self.packed + new <= most && self.unpacked + new <= WRITTEN {
            return true;
        }
        let mut hasher = DefaultHasher::new();
        (name, key, value).hash(&mut hasher);
        let attempt = hasher.finish();
        if self.refused == Some(attempt) {
            return false;
        }
        // Try the same order that write() uses, including an edit in place.
        let entry = (key.clone(), value.clone());
        let mut all: Vec<_> = self
            .entries
            .iter()
            .flat_map(|(of, entries)| entries.iter().map(move |entry| (of.as_str(), entry)))
            .collect();
        let at = all
            .iter()
            .position(|(of, old)| *of > name || (*of == name && old.0 == *key))
            .unwrap_or(all.len());
        if all.get(at).is_some_and(|(of, _)| *of == name) {
            all[at] = (name, &entry);
        } else {
            all.insert(at, (name, &entry));
        }
        let whole: usize = { all.iter() }
            .map(|(of, entry)| written_size(of, &entry.0, &entry.1))
            .sum();
        if whole <= WRITTEN {
            let mut out = Out::default();
            out.number(all.len());
            all.iter().for_each(|(of, entry)| out.entry(of, entry));
            out.number(0);
            let packed = pack(&out).len();
            if packed <= most {
                // It is counted once more when it is stored.
                self.unpacked = whole - new;
                self.packed = packed.saturating_sub(new);
                return true;
            }
        }
        self.refused = Some(attempt);
        false
    }

    fn packed(
        &self,
        entries: &[&(&String, &(Text, Text))],
        databases: &[&(&(String, Text), &Database, usize)],
    ) -> Vec<u8> {
        let mut out = Out::default();
        // In the order they came in, which a script can see.
        let go: HashSet<_> = entries
            .iter()
            .map(|(_, e)| std::ptr::from_ref(*e))
            .collect();
        let all: Vec<_> = self
            .entries
            .iter()
            .flat_map(|(name, entries)| entries.iter().map(move |entry| (name, entry)))
            .filter(|(_, entry)| go.contains(&std::ptr::from_ref(*entry)))
            .collect();
        out.number(all.len());
        for (name, entry) in all {
            out.entry(name, entry);
        }
        out.number(databases.len());
        for ((name, called), database, _) in databases {
            out.bytes(name.as_bytes());
            out.text(called);
            out.bytes(&database.plan);
            out.number(database.records.len());
            for ((store, key), (head, value)) in &database.records {
                out.0.extend(store.to_le_bytes());
                out.bytes(key);
                out.bytes(head);
                out.bytes(value);
            }
        }
        pack(&out)
    }

    /// Reads what was written, or nothing when any of it makes no sense.
    fn read(value: &[u8]) -> Option<Site> {
        let (&VERSION, packed) = value.split_first()? else {
            return None;
        };
        let most = WRITTEN * 2;
        let all = miniz_oxide::inflate::decompress_to_vec_with_limit(packed, most).ok()?;
        let mut from = In(&all);
        let mut site = Site::default();
        for _ in 0..from.number()? {
            let name = from.string()?;
            let entry = (from.text()?, from.text()?);
            site.entries.entry(name).or_default().push(entry);
        }
        for _ in 0..from.number()? {
            let name = (from.string()?, from.text()?);
            let mut database = Database {
                plan: from.bytes()?.to_owned(),
                ..Database::default()
            };
            for _ in 0..from.number()? {
                let store = u32::try_from(from.number()?).ok()?;
                let key = from.bytes()?.to_owned();
                let record = (from.bytes()?.to_owned(), from.bytes()?.to_owned());
                database.records.insert((store, key), record);
            }
            site.databases.insert(name, database);
        }
        Some(site)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOP: &str = "https://shop.example";

    fn put(sites: &mut Sites, name: &str, key: &str, value: &str) {
        sites.store(false, name, Some(&key.into()), Some(&value.into()));
    }
    fn names(sites: &mut Sites, name: &str) -> Vec<String> {
        let all = sites.stored(false, name);
        all.iter().map(|(key, _)| key.to_str()).collect()
    }
    /// What the next Browse finds of it.
    fn again(sites: &Sites, site: &str) -> Sites {
        let written = sites.by_site[site].write().unwrap();
        assert!(written.len() <= VALUE);
        let mut next = Sites::default();
        next.by_site.entry(site.into()).or_default().place = Place::Asked;
        next.came(&key(site), Some(Some(&written)));
        assert_eq!(next.bytes, next.by_site[site].size());
        next
    }

    #[test]
    fn what_a_site_left_comes_back_as_it_was_and_in_its_order() {
        let mut sites = Sites::default();
        put(&mut sites, SHOP, "b", "one");
        put(&mut sites, SHOP, "a", "ünï 漢字 😀");
        put(&mut sites, SHOP, "b", "two");
        let half = Text::from_units(vec![0xd83d]);
        sites.store(false, SHOP, Some(&"half".into()), Some(&half));
        sites.store(true, SHOP, Some(&"tab".into()), Some(&"gone".into()));
        let mut next = again(&sites, SHOP);
        assert_eq!(next.stored(false, SHOP), sites.stored(false, SHOP));
        assert_eq!(names(&mut next, SHOP), ["b", "a", "half"]);
        assert!(next.stored(true, SHOP).is_empty());
    }

    #[test]
    fn a_frame_finds_only_what_it_left_in_pages_of_the_same_site() {
        let mut sites = Sites::default();
        let here = "https://frame.example^https://shop.example";
        let there = "https://frame.example^https://news.example";
        put(&mut sites, here, "who", "1");
        put(&mut sites, "https://www.shop.example", "own", "1");
        assert_eq!(names(&mut sites, here), ["who"]);
        assert!(names(&mut sites, there).is_empty());
        assert!(names(&mut sites, "https://frame.example").is_empty());
        // It goes with the site in front, and so do the others of that site.
        let mut next = again(&sites, SHOP);
        assert_eq!(names(&mut next, here), ["who"]);
        assert_eq!(names(&mut next, "https://www.shop.example"), ["own"]);
        assert!(names(&mut next, SHOP).is_empty());
    }

    #[test]
    fn what_a_page_without_a_site_keeps_is_never_written() {
        let mut sites = Sites::default();
        for name in ["https://frame.example^", "", "null", "file://"] {
            put(&mut sites, name, "k", "v");
            assert_eq!(names(&mut sites, name), ["k"]);
        }
        assert!(sites.by_site.is_empty());
    }

    #[test]
    fn a_database_comes_back_with_its_records() {
        let mut sites = Sites::default();
        let notes = Text::from("notes");
        let record = |key, value| Change::Record {
            store: 1,
            key,
            head: b"head",
            value,
        };
        let all = [
            Change::Plan(b"plan"),
            record(b"a", Some(b"first")),
            record(b"b", Some(b"second")),
        ];
        assert_eq!(sites.change(SHOP, &notes, &all), Kept::Yes);
        // A value that is as it was is not said again.
        let more = [
            Change::Plan(b"plan 2"),
            record(b"a", None),
            Change::RecordGone {
                store: 1,
                key: b"b",
            },
        ];
        assert_eq!(sites.change(SHOP, &notes, &more), Kept::Yes);
        let mut next = again(&sites, SHOP);
        assert_eq!(next.databases(SHOP), [(notes.clone(), b"plan 2".to_vec())]);
        assert_eq!(next.records(SHOP, &notes), [(1, b"head".to_vec())]);
        assert_eq!(next.record(SHOP, &notes, 1, b"a").unwrap(), b"first");
        assert_eq!(next.change(SHOP, &notes, &[Change::Gone]), Kept::Yes);
        assert!(next.databases(SHOP).is_empty());
        assert_eq!(next.bytes, 0);
    }

    #[test]
    fn a_database_with_no_room_is_left_to_its_page_and_never_written_in_part() {
        let mut sites = Sites::default();
        let large = Text::from("large");
        let value = vec![7; ALL];
        let some = [Change::Plan(b"plan")];
        assert_eq!(sites.change(SHOP, &large, &some), Kept::Yes);
        let record = |value| Change::Record {
            store: 1,
            key: b"a",
            head: b"head",
            value: Some(value),
        };
        let too_much = [Change::Plan(b"plan"), record(&value)];
        assert_eq!(sites.change(SHOP, &large, &too_much), Kept::No);
        // Nor is anything smaller after that, as something would be missing.
        let less = [Change::Plan(b"plan"), record(b"1")];
        assert_eq!(sites.change(SHOP, &large, &less), Kept::No);
        assert!(sites.by_site[SHOP].write().is_none());
        assert!(sites.databases(SHOP).is_empty());
    }

    #[test]
    fn what_does_not_fit_leaves_out_frames_and_the_longest_first() {
        let mut sites = Sites::default();
        // Nothing packs these any smaller than three quarters.
        let mut n = 1u32;
        let mut noise = |count: usize| -> String {
            let mut next = || {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                char::from(b'0' + (n >> 26) as u8)
            };
            (0..count).map(|_| next()).collect()
        };
        put(&mut sites, SHOP, "long", &noise(400_000));
        put(&mut sites, SHOP, "short", "1");
        let frame = "https://frame.example^https://shop.example";
        put(&mut sites, frame, "k", &noise(100_000));
        put(&mut sites, SHOP, "middle", &noise(100_000));
        let mut next = again(&sites, SHOP);
        assert_eq!(names(&mut next, SHOP), ["short", "middle"]);
    }

    /// Letters that nothing packs any smaller than three quarters.
    fn noise(count: usize) -> String {
        let mut n = 7u32;
        let mut next = || {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            char::from(b'0' + (n >> 26) as u8)
        };
        (0..count).map(|_| next()).collect()
    }
    /// Stores it as a page does, which asks first.
    fn puts(sites: &mut Sites, name: &str, key: &str, value: &str) -> bool {
        let has = sites.has_room(false, name, &key.into(), &value.into());
        if has {
            put(sites, name, key, value);
        }
        has
    }
    fn opened(site: &str) -> Sites {
        let mut sites = Sites::default();
        sites.by_site.entry(site.into()).or_default().place = Place::Open;
        sites
    }

    #[test]
    fn all_that_a_page_was_told_is_kept_is_there_at_the_next_visit() {
        let mut sites = opened(SHOP);
        let text = noise(20_000);
        let mut kept = 0;
        while puts(&mut sites, SHOP, &format!("k{kept}"), &text[kept * 7..]) {
            kept += 1;
        }
        // They are much alike, and so take less than they would alone.
        assert!(kept > 15, "{kept}");
        let other = noise(250_000);
        assert!(!puts(&mut sites, SHOP, "other", &other[1000..]));
        assert!(puts(&mut sites, SHOP, "small", "1"));
        let mut next = again(&sites, SHOP);
        assert_eq!(next.stored(false, SHOP), sites.stored(false, SHOP));
        assert_eq!(names(&mut next, SHOP).len(), kept + 1);
    }

    #[test]
    fn a_different_value_of_the_same_length_may_fit_after_a_refusal() {
        let mut sites = opened(SHOP);
        let hard = noise(400_000);
        let easy = "a".repeat(hard.len());
        assert!(!puts(&mut sites, SHOP, "state", &hard));
        assert!(puts(&mut sites, SHOP, "state", &easy));
        let mut next = again(&sites, SHOP);
        assert_eq!(next.stored(false, SHOP), sites.stored(false, SHOP));
    }

    #[test]
    fn a_well_packed_site_still_has_a_limit_before_packing() {
        let mut sites = opened(SHOP);
        assert!(puts(&mut sites, SHOP, "large", &"x".repeat(WRITTEN - 100)));
        let mut sites = again(&sites, SHOP);
        assert!(!puts(&mut sites, SHOP, "other", &"y".repeat(100)));
        let mut next = again(&sites, SHOP);
        assert_eq!(next.stored(false, SHOP), sites.stored(false, SHOP));
    }

    #[test]
    fn a_large_entry_can_be_changed_again_and_again() {
        let mut sites = opened(SHOP);
        let text = noise(300_000);
        for n in 0..5 {
            assert!(puts(&mut sites, SHOP, "state", &text[n..]), "{n}");
        }
        // What does not fit leaves the old one, and room once that is gone.
        let long = noise(400_000);
        for _ in 0..3 {
            assert!(!puts(&mut sites, SHOP, "state", &long));
        }
        let state = sites.stored(false, SHOP).remove(0).1;
        assert_eq!(state.len(), text.len() - 4);
        assert!(!puts(&mut sites, SHOP, "more", &text[..100_000]));
        sites.store(false, SHOP, Some(&"state".into()), None);
        assert!(puts(&mut sites, SHOP, "more", &text[..100_000]));
    }

    #[test]
    fn frames_leave_half_of_the_room_to_the_page_and_databases_all_that_it_needs() {
        let mut sites = opened(SHOP);
        let frame = "https://frame.example^https://shop.example";
        let text = noise(330_000);
        assert!(!puts(&mut sites, frame, "k", &text[..200_000]));
        assert!(puts(&mut sites, frame, "k", &text[..150_000]));
        assert!(puts(&mut sites, SHOP, "own", &text[165_000..]));
        let record = Change::Record {
            store: 1,
            key: b"a",
            head: b"head",
            value: Some(&text.as_bytes()[1000..90_000]),
        };
        let all = [Change::Plan(b"plan"), record];
        assert_eq!(sites.change(SHOP, &"notes".into(), &all), Kept::Yes);
        let mut next = again(&sites, SHOP);
        assert_eq!(names(&mut next, SHOP), ["own"]);
        assert_eq!(names(&mut next, frame), ["k"]);
        assert!(next.databases(SHOP).is_empty());
    }

    #[test]
    fn what_is_not_written_has_all_the_room_that_there_is() {
        // Nobody could ask for what was kept of this one.
        let mut sites = Sites::default();
        let text = noise(500_000);
        assert!(puts(&mut sites, SHOP, "k", &text));
        assert!(sites.has_room(true, SHOP, &"k".into(), &text.as_str().into()));
        let most = "a".repeat(ALL);
        assert!(!puts(&mut sites, SHOP, "all", &most));
        assert!(!sites.has_room(true, SHOP, &"all".into(), &most.as_str().into()));
    }

    #[test]
    fn what_makes_no_sense_is_taken_for_nothing() {
        let mut sites = Sites::default();
        put(&mut sites, SHOP, "a", "b");
        let written = sites.by_site[SHOP].write().unwrap();
        assert!(Site::read(&written).is_some());
        for end in 0..written.len() {
            assert!(Site::read(&written[..end]).is_none(), "{end}");
        }
        assert!(Site::read(&[2, 3, 0]).is_none());
        let mut out = Out::default();
        out.number(usize::MAX >> 33);
        let mut bad = vec![VERSION];
        bad.extend(miniz_oxide::deflate::compress_to_vec(&out.0, 1));
        assert!(Site::read(&bad).is_none());
    }

    #[test]
    fn what_a_page_left_before_the_answer_came_goes_before_what_was_kept() {
        let mut old = Sites::default();
        put(&mut old, SHOP, "a", "old");
        put(&mut old, SHOP, "b", "old");
        let written = old.by_site[SHOP].write().unwrap();
        let mut sites = Sites::default();
        sites.by_site.entry(SHOP.into()).or_default().place = Place::Asked;
        put(&mut sites, SHOP, "b", "new");
        sites.came(&key(SHOP), Some(Some(&written)));
        let all = sites.stored(false, SHOP);
        assert_eq!(
            all,
            [("a".into(), "old".into()), ("b".into(), "new".into())]
        );
    }

    #[test]
    fn the_names_of_files_do_not_say_which_sites_somebody_visits() {
        let key = key(SHOP);
        assert!(Sites::is_theirs(&key));
        assert!(!key.contains("shop"));
        assert!(kobo_sdk::is_valid_key(&key), "{key}");
    }
}

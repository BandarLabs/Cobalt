//! The outer part of the file: which piece of it is the picture, how large it
//! is, and what is to be done with it.
//!
//! A file is made of boxes with a length and a name. One of them says of each
//! item what it is, where its bytes are and what is known about it. Only what
//! a still picture needs is read here, and nothing here is larger than the
//! file that it came from.

use crate::Fault;
use std::borrow::Cow;

type Name = [u8; 4];

/// Reads numbers off the front of some bytes.
#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(own)
    }
    /// A number of up to eight bytes.
    fn number(&mut self, bytes: usize) -> Option<u64> {
        let own = self.take(bytes)?;
        Some(own.iter().fold(0, |n, b| (n << 8) | u64::from(*b)))
    }
    fn small(&mut self, bytes: usize) -> Option<u32> {
        u32::try_from(self.number(bytes)?).ok()
    }
    fn name(&mut self) -> Option<Name> {
        self.take(4)?.try_into().ok()
    }
    /// The version of a box that has one, and its flags.
    fn version(&mut self) -> Option<(u8, u32)> {
        let n = self.small(4)?;
        Some(((n >> 24) as u8, n & 0xFF_FFFF))
    }
}

/// Goes over the boxes that stand one after the other. It ends at the first
/// one that is not all there.
struct Boxes<'a>(Reader<'a>);
impl<'a> Iterator for Boxes<'a> {
    type Item = (Name, &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        let (name, long) = head(&mut self.0)?;
        let own = match long {
            Some(n) => self.0.take(n)?,
            None => self.0.take(self.0 .0.len())?,
        };
        Some((name, own))
    }
}
fn boxes(own: &[u8]) -> Boxes<'_> {
    Boxes(Reader(own))
}
/// The name of a box and how long the rest of it is. One without a length goes
/// to the end of the file.
fn head(from: &mut Reader) -> Option<(Name, Option<usize>)> {
    let long = from.number(4)?;
    let name = from.name()?;
    let (long, own) = match long {
        0 => return Some((name, None)),
        1 => (from.number(8)?, 16),
        n => (n, 8),
    };
    let rest = usize::try_from(long.checked_sub(own)?).ok()?;
    Some((name, Some(rest)))
}

/// Whether a file says that it is one of these. The first twelve bytes are
/// enough for almost all of them.
pub fn is_avif(file: &[u8]) -> bool {
    if file.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let long = file
        .first_chunk()
        .map_or(0, |n| u32::from_be_bytes(*n) as usize);
    let brands = &file[8..long.clamp(8, file.len())];
    let mut brands = brands.chunks_exact(4).enumerate();
    // The second is no name but a number.
    brands.any(|(i, b)| i != 1 && matches!(b, b"avif" | b"avis"))
}

/// How the numbers of a picture stand for colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meaning {
    pub matrix: u16,
    pub full: bool,
}

#[derive(Default)]
struct Place {
    in_idat: bool,
    /// Where each part of it begins, and how long it is.
    parts: Vec<(u64, u64)>,
    /// Not said in a way that is known here.
    odd: bool,
}
struct Link {
    kind: Name,
    from: u32,
    to: Vec<u32>,
}

/// What the box says that comes before the pixels.
pub struct Meta<'a> {
    main: u32,
    items: Vec<(u32, Name)>,
    places: Vec<(u32, Place)>,
    links: Vec<Link>,
    known: Vec<(Name, &'a [u8])>,
    /// Which of the known things are true of an item, by their numbers.
    of: Vec<(u32, Vec<u16>)>,
    idat: &'a [u8],
}

/// Nothing has more of these than this, and going over them stays quick.
const MANY: usize = 4096;

impl<'a> Meta<'a> {
    pub fn read(file: &'a [u8]) -> Result<Meta<'a>, Fault> {
        let mut rest = Reader(file);
        loop {
            // The beginning of a file that is still coming.
            if rest.0.len() < 16 && !rest.0.is_empty() {
                return Err(Fault::Cut);
            }
            let (name, long) = head(&mut rest).ok_or(match rest.0.is_empty() {
                true => Fault::Cut,
                false => Fault::Broken,
            })?;
            let own = match long {
                Some(n) => rest.take(n).ok_or(Fault::Cut)?,
                None => rest.0,
            };
            if &name == b"meta" {
                return Meta::of(own).ok_or(Fault::Broken);
            }
            if long.is_none() {
                return Err(Fault::Broken);
            }
        }
    }

    fn of(own: &'a [u8]) -> Option<Meta<'a>> {
        let mut own = Reader(own);
        own.version()?;
        let mut meta = Meta {
            main: 0,
            items: Vec::new(),
            places: Vec::new(),
            links: Vec::new(),
            known: Vec::new(),
            of: Vec::new(),
            idat: &[],
        };
        let mut has_main = false;
        for (name, own) in Boxes(own) {
            let mut r = Reader(own);
            match &name {
                b"pitm" => {
                    let (version, _) = r.version()?;
                    meta.main = r.small(if version == 0 { 2 } else { 4 })?;
                    has_main = true;
                }
                b"iinf" => {
                    let (version, _) = r.version()?;
                    r.small(if version == 0 { 2 } else { 4 })?;
                    for (_, own) in Boxes(r).filter(|b| &b.0 == b"infe").take(MANY) {
                        meta.items.extend(item(own));
                    }
                }
                b"iloc" => meta.places = places(r)?,
                b"iref" => meta.links = links(r)?,
                b"idat" => meta.idat = own,
                b"iprp" => {
                    for (name, own) in boxes(own) {
                        match &name {
                            b"ipco" => meta.known = boxes(own).take(MANY).collect(),
                            b"ipma" => truths(Reader(own), &mut meta.of)?,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        has_main.then_some(meta)
    }

    fn all_of(&self, id: u32) -> impl Iterator<Item = &(Name, &'a [u8])> {
        let own = self.of.iter().filter(move |o| o.0 == id);
        let numbers = own.flat_map(|o| &o.1);
        // They are counted from one.
        numbers.filter_map(|n| self.known.get(usize::from(*n).checked_sub(1)?))
    }
    fn first_of(&self, id: u32, name: &Name) -> Option<Reader<'a>> {
        let mut all = self.all_of(id);
        Some(Reader(all.find(|k| &k.0 == name)?.1))
    }
    fn linked(&self, kind: Name) -> impl Iterator<Item = &Link> {
        self.links.iter().filter(move |l| l.kind == kind)
    }
    fn kind(&self, id: u32) -> Option<Name> {
        Some(self.items.iter().find(|i| i.0 == id)?.1)
    }

    /// The size of an item as it is stored.
    fn size(&self, id: u32) -> Option<[u32; 2]> {
        let mut r = self.first_of(id, b"ispe")?;
        r.version()?;
        let size = [r.small(4)?, r.small(4)?];
        (!size.contains(&0)).then_some(size)
    }

    /// Which way up it is to be shown, as cameras count it.
    fn way(&self, id: u32) -> u8 {
        let of = |name| {
            let own = self.first_of(id, name).and_then(|mut r| r.small(1));
            own.map(|n| n as usize)
        };
        let turns = of(b"irot").unwrap_or(0) & 3;
        // It is turned first, against the clock, and then seen in a mirror
        // that stands below it or beside it.
        match of(b"imir").map(|n| n & 1) {
            None => [1, 8, 3, 6][turns],
            Some(0) => [4, 5, 2, 7][turns],
            Some(_) => [2, 7, 4, 5][turns],
        }
    }

    pub fn main(&self) -> Option<Shape> {
        Some(Shape {
            id: self.main,
            size: self.size(self.main)?,
            way: self.way(self.main),
        })
    }

    /// The item that says how much each pixel of this one hides, and whether
    /// the colors were made darker by it already.
    pub fn alpha(&self, id: u32) -> Option<(u32, bool)> {
        let mut of = self.linked(*b"auxl").filter(|l| l.to.contains(&id));
        let own = of.find(|l| {
            self.first_of(l.from, b"auxC").is_some_and(|mut r| {
                r.version();
                let name = r.0.split(|b| *b == 0).next().unwrap_or_default();
                matches!(
                    name,
                    b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha" | b"urn:mpeg:hevc:2015:auxid:1"
                )
            })
        })?;
        let mut darker = self.linked(*b"prem");
        let is_darker = darker.any(|l| l.from == id && l.to.contains(&own.from));
        Some((own.from, is_darker))
    }

    /// What its numbers mean, if the file says so.
    pub fn meaning(&self, id: u32) -> Option<Meaning> {
        self.all_of(id).find_map(|(name, own)| {
            let mut r = Reader(own);
            if name != b"colr" || &r.name()? != b"nclx" {
                return None;
            }
            r.take(4)?;
            Some(Meaning {
                matrix: r.small(2)? as u16,
                full: r.small(1)? >> 7 == 1,
            })
        })
    }

    /// The items that a picture is put together from, row by row, and how many
    /// there are beside and below each other. One that is no grid is its own
    /// only part.
    pub fn tiles(&self, id: u32, file: &[u8]) -> Result<Tiles, Fault> {
        let size = self.size(id).ok_or(Fault::Broken)?;
        match &self.kind(id).ok_or(Fault::Broken)? {
            b"av01" => Ok(Tiles {
                ids: vec![id],
                across: 1,
                each: size,
                size,
            }),
            b"grid" => self.grid(id, file, size).ok_or(Fault::Broken),
            _ => Err(Fault::Strange),
        }
    }
    fn grid(&self, id: u32, file: &[u8], size: [u32; 2]) -> Option<Tiles> {
        let own = self.bytes(id, file).ok()?;
        let mut r = Reader(&own);
        r.small(1)?;
        let wide = r.small(1)? & 1 == 1;
        let down = r.small(1)? + 1;
        let across = r.small(1)? + 1;
        let long = if wide { 4 } else { 2 };
        let said = [r.small(long)?, r.small(long)?];
        let ids = &self.linked(*b"dimg").find(|l| l.from == id)?.to;
        let count = (across * down) as usize;
        if said != size || ids.len() != count || count > MOST_TILES {
            return None;
        }
        let each = self.size(*ids.first()?)?;
        let covers = |n: u32, each: u32, all: u32| {
            // The last may stand out, but none is there for nothing.
            u64::from(n) * u64::from(each) >= u64::from(all)
                && u64::from(n - 1) * u64::from(each) < u64::from(all)
        };
        let fits = covers(across, each[0], size[0]) && covers(down, each[1], size[1]);
        let same = ids
            .iter()
            .all(|t| self.size(*t) == Some(each) && self.kind(*t) == Some(*b"av01"));
        (fits && same).then(|| Tiles {
            ids: ids.clone(),
            across: across as usize,
            each,
            size,
        })
    }

    /// The settings of the decoder that stand outside of the item.
    pub fn settings(&self, id: u32) -> &'a [u8] {
        self.first_of(id, b"av1C")
            .and_then(|r| r.0.get(4..))
            .unwrap_or_default()
    }
    /// Which of the versions of a picture with layers is shown.
    pub fn version(&self, id: u32) -> usize {
        let own = self.first_of(id, b"a1op").and_then(|mut r| r.small(1));
        own.unwrap_or(0) as usize
    }

    /// The bytes of an item.
    pub fn bytes<'b>(&self, id: u32, file: &'b [u8]) -> Result<Cow<'b, [u8]>, Fault>
    where
        'a: 'b,
    {
        let place = self.places.iter().find(|p| p.0 == id);
        let place = &place.filter(|p| !p.1.odd).ok_or(Fault::Broken)?.1;
        let from: &'b [u8] = if place.in_idat { self.idat } else { file };
        let part = |&(at, long): &(u64, u64)| {
            let at = usize::try_from(at).ok()?;
            let own = from.get(at..)?;
            match usize::try_from(long).ok()? {
                0 => Some(own),
                n => own.get(..n),
            }
        };
        if let [one] = &place.parts[..] {
            return part(one).map(Cow::Borrowed).ok_or(Fault::Cut);
        }
        let mut all = Vec::new();
        for one in &place.parts {
            let own = part(one).ok_or(Fault::Cut)?;
            // Parts may lie over each other, and a small file could become a
            // very large one that way.
            if all.len() + own.len() > file.len() {
                return Err(Fault::Broken);
            }
            all.extend_from_slice(own);
        }
        Ok(all.into())
    }
}

/// More parts than this make no picture that a page has.
const MOST_TILES: usize = 256;

pub struct Shape {
    pub id: u32,
    pub size: [u32; 2],
    pub way: u8,
}
pub struct Tiles {
    pub ids: Vec<u32>,
    pub across: usize,
    /// The size of each of them, and of what they make together.
    pub each: [u32; 2],
    pub size: [u32; 2],
}

fn item(own: &[u8]) -> Option<(u32, Name)> {
    let mut r = Reader(own);
    let (version, _) = r.version()?;
    let id = r.small(match version {
        2 => 2,
        3 => 4,
        _ => return None,
    })?;
    r.small(2)?;
    Some((id, r.name()?))
}

fn places(mut r: Reader) -> Option<Vec<(u32, Place)>> {
    let (version, _) = r.version()?;
    let long = r.small(2)?;
    let [at, size, base, extra] = [12, 8, 4, 0].map(|by| (long >> by) as usize & 15);
    let extra = if version == 0 { 0 } else { extra };
    if [at, size, base, extra]
        .iter()
        .any(|n| ![0, 4, 8].contains(n))
    {
        return None;
    }
    let short = if version < 2 { 2 } else { 4 };
    let count = r.small(short)? as usize;
    let mut all = Vec::new();
    let mut parts = 0;
    for _ in 0..count.min(MANY) {
        let id = r.small(short)?;
        let how = if version == 0 { 0 } else { r.small(2)? & 15 };
        // Its bytes may be in another file.
        let is_elsewhere = r.small(2)? != 0;
        let from = r.number(base)?;
        let mut place = Place {
            in_idat: how == 1,
            parts: Vec::new(),
            odd: how > 1 || is_elsewhere,
        };
        for _ in 0..r.small(2)? {
            r.number(extra)?;
            let start = from.checked_add(r.number(at)?)?;
            place.parts.push((start, r.number(size)?));
            // A file may say that these numbers have no bytes at all, and then
            // have millions of parts in a few of them.
            parts += 1;
            if parts > MANY {
                return None;
            }
        }
        all.push((id, place));
    }
    Some(all)
}

fn links(mut r: Reader) -> Option<Vec<Link>> {
    let (version, _) = r.version()?;
    let short = if version == 0 { 2 } else { 4 };
    let one = |(kind, own)| {
        let mut r = Reader(own);
        let from = r.small(short)?;
        let to = (0..r.small(2)?).map_while(|_| r.small(short));
        // One more is enough to see that they are too many.
        let to = to.take(MOST_TILES + 1).collect();
        Some(Link { kind, from, to })
    };
    Boxes(r).take(MANY).map(one).collect()
}

fn truths(mut r: Reader, of: &mut Vec<(u32, Vec<u16>)>) -> Option<()> {
    let (version, flags) = r.version()?;
    let is_wide = flags & 1 == 1;
    for _ in 0..r.small(4)? {
        if of.len() == MANY {
            return None;
        }
        let id = r.small(if version == 0 { 2 } else { 4 })?;
        let count = r.small(1)?;
        let one = |_| match is_wide {
            true => Some(r.small(2)? as u16 & 0x7FFF),
            false => Some(r.small(1)? as u16 & 0x7F),
        };
        let all: Option<Vec<u16>> = (0..count).map(one).collect();
        of.push((id, all?));
    }
    Some(())
}

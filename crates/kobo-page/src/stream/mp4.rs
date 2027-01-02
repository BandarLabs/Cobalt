//! Takes the pieces of a film apart that a script puts together, which come as
//! MP4 with its table of contents spread over it.
//!
//! The pieces are from strangers, so this is done in the process of the page.
//! The program that shows the film gets nothing but pictures and sounds with
//! their times, and a description of each track that was written anew here from
//! what is known of it.

/// A piece may be cut anywhere, so what is not whole yet is held back. No more
/// than this: a part of a film is a few seconds.
const HELD: usize = 128 << 20;
/// The longest list of tracks, which has no samples in it.
const LIST: u64 = 8 << 20;
/// The most samples that one part may have.
const SAMPLES: usize = 1 << 17;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Picture,
    Sound,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: u32,
    pub sort: Sort,
    /// How many of its units are a second.
    pub scale: u32,
    /// Four letters, such as `avc1`.
    pub codec: [u8; 4],
    /// What the decoder has to know, as MP4 writes it.
    pub entry: Vec<u8>,
    pub size: [u32; 2],
    /// It is locked, and only the system can open it.
    pub lock: Option<Lock>,
}
/// How a track is locked. All of it is written into its description too.
#[derive(Clone, Debug, PartialEq)]
pub struct Lock {
    /// The name of the key.
    pub key: [u8; 16],
    /// The box that says all this, as a page is given it.
    pub said: Vec<u8>,
    /// So many bytes come with each sample to begin with.
    each: usize,
    /// Some of its samples may be open, and this is the number of what
    /// describes those.
    open: Option<u32>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// When it is decoded and when it is shown, in units of the track.
    pub decoded: i64,
    pub shown: i64,
    pub lasts: u32,
    pub size: u32,
    /// It needs none of those before it.
    pub key: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// What follows is of these tracks.
    Tracks(Vec<Track>),
    Samples {
        track: u32,
        samples: Vec<Sample>,
        /// For one that is locked, what says which parts of each sample are.
        /// Nothing for a sample that is open.
        locks: Vec<Vec<u8>>,
        bytes: Vec<u8>,
    },
}
/// The piece is not what it says it is.
#[derive(Debug, PartialEq, Eq)]
pub struct Broken(pub &'static str);
type Read<T> = Result<T, Broken>;

#[derive(Default)]
pub struct Reader {
    held: Vec<u8>,
    /// So many bytes that are still to come are of no use.
    skip: u64,
    tracks: Vec<(Track, Usual)>,
}
/// What a sample is like unless its part says otherwise.
#[derive(Clone, Copy, Default)]
struct Usual {
    lasts: u32,
    size: u32,
    flags: u32,
}

impl Reader {
    /// Takes the next bytes, and gives what is whole now.
    pub fn feed(&mut self, bytes: &[u8]) -> Read<Vec<Part>> {
        if self.held.len() + bytes.len() > HELD {
            return Err(Broken("a part is too large"));
        }
        let skip = usize::try_from(self.skip).unwrap_or(usize::MAX);
        let skip = skip.min(bytes.len());
        self.skip -= skip as u64;
        self.held.extend_from_slice(&bytes[skip..]);
        let (mut parts, mut at) = (Vec::new(), 0);
        while let Some((name, head, size)) = begins(&self.held[at..])? {
            let have = (self.held.len() - at) as u64;
            match &name {
                b"moov" | b"moof" if size > LIST => return Err(Broken("a list is too long")),
                b"moov" | b"moof" if size > have => break,
                b"moov" => {
                    self.tracks = tracks(&self.held[at + head..at + size as usize])?;
                    let all = self.tracks.iter().map(|t| t.0.clone()).collect();
                    parts.push(Part::Tracks(all));
                }
                b"moof" => {
                    let runs = runs(&self.held[at + head..at + size as usize], &self.tracks)?;
                    let end = runs.iter().map(|r| r.at + r.len()).max().unwrap_or(0);
                    if self.held.len() - at < end {
                        if end > HELD {
                            return Err(Broken("a part is too large"));
                        }
                        break;
                    }
                    for r in runs.into_iter().filter(|r| !r.samples.is_empty()) {
                        let bytes = self.held[at + r.at..at + r.at + r.len()].to_vec();
                        parts.push(Part::Samples {
                            track: r.track,
                            samples: r.samples,
                            locks: r.locks,
                            bytes,
                        });
                    }
                }
                // The samples have been taken with the part before it.
                _ if size > have => {
                    self.skip = size - have;
                    at = self.held.len();
                    break;
                }
                _ => {}
            }
            at += size as usize;
        }
        self.held.drain(..at);
        Ok(parts)
    }
    /// Forgets what is not whole, as something else follows. The tracks stay.
    pub fn reset(&mut self) {
        self.held.clear();
        self.skip = 0;
    }
    /// Whether it has come upon the tracks.
    pub fn is_ready(&self) -> bool {
        !self.tracks.is_empty()
    }
}

// ---- Boxes ----

/// The name of the box that begins here, how long its head is and how long all
/// of it. Nothing when there is not enough to tell.
fn begins(b: &[u8]) -> Read<Option<([u8; 4], usize, u64)>> {
    let (Some(size), Some(name)) = (b.get(..4), b.get(4..8)) else {
        return Ok(None);
    };
    let name: [u8; 4] = name.try_into().expect("four of them");
    let (head, size) = match u32::from_be_bytes(size.try_into().expect("four of them")) {
        1 => match b.get(8..16) {
            Some(b) => (16, u64::from_be_bytes(b.try_into().expect("eight of them"))),
            None => return Ok(None),
        },
        // Up to the end, which a film that goes on has not.
        0 => return Err(Broken("a box without an end")),
        n => (8, n.into()),
    };
    if size < head as u64 {
        return Err(Broken("a box that is shorter than its head"));
    }
    Ok(Some((name, head, size)))
}
/// The boxes in one, each with what is in it.
fn boxes(mut b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let (name, head, size) = begins(b).ok()??;
        let size = usize::try_from(size).ok().filter(|&s| s <= b.len())?;
        let (this, rest) = b.split_at(size);
        b = rest;
        Some((name, &this[head..]))
    })
}
fn inside<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter()
        .try_fold(b, |b, name| Some(boxes(b).find(|x| x.0 == **name)?.1))
}
/// Reads numbers one after another.
struct Numbers<'a>(&'a [u8]);
impl Numbers<'_> {
    fn next<const N: usize>(&mut self) -> Read<[u8; N]> {
        let (first, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(Broken("a box ends too soon"))?;
        self.0 = rest;
        Ok(*first)
    }
    fn four(&mut self) -> Read<u32> {
        self.next().map(u32::from_be_bytes)
    }
    fn eight(&mut self) -> Read<u64> {
        self.next().map(u64::from_be_bytes)
    }
    fn two(&mut self) -> Read<u16> {
        self.next().map(u16::from_be_bytes)
    }
    /// The version and the flags that some boxes begin with.
    fn kind(&mut self) -> Read<(u8, u32)> {
        let x = self.four()?;
        Ok(((x >> 24) as u8, x & 0xff_ffff))
    }
}

// ---- Tracks ----

fn tracks(moov: &[u8]) -> Read<Vec<(Track, Usual)>> {
    let mut usual = Vec::new();
    for (name, b) in inside(moov, &[b"mvex"]).into_iter().flat_map(boxes) {
        if &name == b"trex" {
            let mut n = Numbers(b);
            n.kind()?;
            let id = n.four()?;
            n.four()?;
            let (lasts, size, flags) = (n.four()?, n.four()?, n.four()?);
            usual.push((id, Usual { lasts, size, flags }));
        }
    }
    let mut all = Vec::new();
    for (_, b) in boxes(moov).filter(|b| &b.0 == b"trak") {
        if let Some(t) = track(b)? {
            let usual = usual.iter().find(|u| u.0 == t.id).map(|u| u.1);
            all.push((t, usual.unwrap_or_default()));
        }
    }
    if all.is_empty() {
        return Err(Broken("there is nothing in it to be seen or heard"));
    }
    Ok(all)
}
fn track(trak: &[u8]) -> Read<Option<Track>> {
    let none = Broken("a track is not whole");
    let (Some(head), Some(mdhd), Some(hdlr), Some(stsd)) = (
        inside(trak, &[b"tkhd"]),
        inside(trak, &[b"mdia", b"mdhd"]),
        inside(trak, &[b"mdia", b"hdlr"]),
        inside(trak, &[b"mdia", b"minf", b"stbl", b"stsd"]),
    ) else {
        return Err(none);
    };
    let sort = match hdlr.get(8..12) {
        Some(b"vide") => Sort::Picture,
        Some(b"soun") => Sort::Sound,
        // Words, and what is only of use to a player.
        _ => return Ok(None),
    };
    let after = |b: &[u8]| -> Read<u32> {
        let mut n = Numbers(b);
        match n.kind()?.0 {
            1 => (n.eight()?, n.eight()?),
            _ => (n.four()?.into(), n.four()?.into()),
        };
        n.four()
    };
    let (id, scale) = (after(head)?, after(mdhd)?);
    if scale == 0 {
        return Err(Broken("a track has no time"));
    }
    // Only one description for a track is known of films in pieces, but for
    // those that are locked and begin with a part that is not.
    let mut all = boxes(stsd.get(8..).unwrap_or_default());
    let Some((mut codec, own)) = all.next() else {
        return Err(none);
    };
    let (mut entry, size, mut lock) = described(sort, codec, own)?;
    if let Some(l) = &mut lock {
        codec = l.0;
        if let Some((_, (more, ..))) = all
            .find(|a| a.0 == codec)
            .map(|a| described(sort, a.0, a.1).map(|d| (a.0, d)))
            .transpose()?
        {
            entry.extend(more);
            l.1.open = Some(2);
        }
    }
    let lock = lock.map(|l| l.1);
    Ok(Some(Track {
        id,
        sort,
        scale,
        codec,
        entry,
        size,
        lock,
    }))
}
/// Writes the description of a track anew, with what a decoder has to know and
/// nothing else, and says how large its pictures are. One that is locked says
/// what it would be otherwise.
type Described = (Vec<u8>, [u32; 2], Option<([u8; 4], Lock)>);
fn described(sort: Sort, name: [u8; 4], b: &[u8]) -> Read<Described> {
    let lock = match (sort, &name) {
        (Sort::Picture, b"encv") => Some(locked(b, 78)?),
        (Sort::Sound, b"enca") => Some(locked(b, 28)?),
        _ => None,
    };
    let codec = lock.as_ref().map_or(name, |l| l.0);
    // What stays the same about each, and then the boxes that may follow.
    let (fixed, known, needed): (usize, &[&[u8; 4]], &[&[u8; 4]]) = match (sort, &codec) {
        (Sort::Picture, b"avc1" | b"avc3") => (78, &[b"avcC", b"colr", b"pasp"], &[b"avcC"]),
        (Sort::Picture, b"hvc1" | b"hev1") => (78, &[b"hvcC", b"colr", b"pasp"], &[b"hvcC"]),
        (Sort::Picture, b"av01") => (78, &[b"av1C", b"colr", b"pasp"], &[b"av1C"]),
        (Sort::Sound, b"mp4a") => (28, &[b"esds"], &[b"esds"]),
        (Sort::Sound, b"fLaC") => (28, &[b"dfLa"], &[b"dfLa"]),
        (Sort::Sound, b"Opus") => (28, &[b"dOps"], &[b"dOps"]),
        (Sort::Sound, b"ac-3") => (28, &[b"dac3"], &[b"dac3"]),
        (Sort::Sound, b"ec-3") => (28, &[b"dec3"], &[b"dec3"]),
        _ => return Err(Broken("nobody here knows this kind")),
    };
    let short = Broken("a description ends too soon");
    let (front, rest) = b.split_at_checked(fixed).ok_or(short)?;
    let mut out = vec![0; 4];
    out.extend(name);
    // Which of the descriptions it was is of no matter any more.
    out.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    let mut size = [0; 2];
    if sort == Sort::Picture {
        let mut n = Numbers(&front[24..]);
        size = [n.two()?.into(), n.two()?.into()];
        if size.iter().any(|s| !(1..=16384).contains(s)) {
            return Err(Broken("the pictures have no size that can be shown"));
        }
        out.extend([0; 16]);
        out.extend_from_slice(&front[24..28]);
        // 72 points to the inch, and one picture to a sample.
        out.extend([0, 72, 0, 0, 0, 72, 0, 0, 0, 0, 0, 0, 0, 1]);
        out.extend([0; 32]);
        out.extend([0, 24, 255, 255]);
    } else {
        if front[8..10] != [0, 0] {
            return Err(Broken("sound that is described the old way"));
        }
        out.extend([0; 8]);
        out.extend_from_slice(&front[16..20]);
        out.extend([0; 4]);
        out.extend_from_slice(&front[24..28]);
    }
    let mut found = Vec::new();
    for (name, b) in boxes(rest) {
        if known.contains(&&name) && !found.contains(&name) && b.len() < 1 << 16 {
            found.push(name);
            out.extend((b.len() as u32 + 8).to_be_bytes());
            out.extend(name);
            out.extend_from_slice(b);
        }
    }
    if needed.iter().any(|n| !found.contains(n)) {
        return Err(Broken("nothing says how to decode it"));
    }
    if let Some((_, l)) = &lock {
        out.extend_from_slice(&l.said);
    }
    let len = out.len() as u32;
    out[..4].copy_from_slice(&len.to_be_bytes());
    Ok((out, size, lock))
}
/// What a description says about its lock, and what it describes. It is written
/// anew as well.
fn locked(b: &[u8], fixed: usize) -> Read<([u8; 4], Lock)> {
    let none = || Broken("nothing says how it is locked");
    let said = boxes(b.get(fixed..).ok_or_else(none)?).find(|b| &b.0 == b"sinf");
    let said = said.ok_or_else(none)?.1;
    let four =
        |b: Option<&[u8]>, at: usize| -> Option<[u8; 4]> { b?.get(at..at + 4)?.try_into().ok() };
    let codec = four(inside(said, &[b"frma"]), 0).ok_or_else(none)?;
    // Every tenth part of pictures, and all of sound. No system here opens
    // those that are locked in another way.
    if four(inside(said, &[b"schm"]), 4).as_ref() != Some(b"cbcs") {
        return Err(Broken("it is locked in a way that nothing here can open"));
    }
    let tenc = inside(said, &[b"schi", b"tenc"]).ok_or_else(none)?;
    let head: [u8; 24] = tenc
        .get(..24)
        .and_then(|t| t.try_into().ok())
        .ok_or_else(none)?;
    let (pattern, is_on, each) = (head[5], head[6], usize::from(head[7]));
    let mut own = head.to_vec();
    if each == 0 && is_on == 1 {
        // The same beginning for all of them.
        let long = usize::from(*tenc.get(24).ok_or_else(none)?);
        let iv = tenc.get(24..25 + long).filter(|_| matches!(long, 8 | 16));
        own.extend_from_slice(iv.ok_or_else(none)?);
    }
    if is_on != 1 || !matches!(each, 0 | 8 | 16) || head[0] > 1 {
        return Err(none());
    }
    own[1..5].fill(0);
    own[5] = if head[0] == 0 { 0 } else { pattern };
    let named = |name: &[u8; 4], b: &[u8]| {
        let mut out = (b.len() as u32 + 8).to_be_bytes().to_vec();
        out.extend(name);
        out.extend_from_slice(b);
        out
    };
    let inner = [
        named(b"frma", &codec),
        named(b"schm", b"\0\0\0\0cbcs\0\x01\0\0"),
        named(b"schi", &named(b"tenc", &own)),
    ];
    let lock = Lock {
        key: std::array::from_fn(|i| head[8 + i]),
        said: named(b"sinf", &inner.concat()),
        each,
        open: None,
    };
    Ok((codec, lock))
}

// ---- Samples ----

/// Samples whose bytes stand one after another.
struct Run {
    track: u32,
    /// Counted from the beginning of the box that names them.
    at: usize,
    samples: Vec<Sample>,
    locks: Vec<Vec<u8>>,
}
impl Run {
    fn len(&self) -> usize {
        self.samples.iter().map(|s| s.size as usize).sum()
    }
}
/// It depends on others.
const NO_KEY: u32 = 0x1_0000;

fn runs(moof: &[u8], tracks: &[(Track, Usual)]) -> Read<Vec<Run>> {
    let mut all = Vec::new();
    let mut count = 0;
    for (_, traf) in boxes(moof).filter(|b| &b.0 == b"traf") {
        let tfhd = inside(traf, &[b"tfhd"]).ok_or(Broken("a part belongs to nothing"))?;
        let mut n = Numbers(tfhd);
        let flags = n.kind()?.1;
        let id = n.four()?;
        let Some((track, mut usual)) = tracks.iter().find(|t| t.0.id == id) else {
            // One that is neither seen nor heard.
            continue;
        };
        if flags & 1 != 0 {
            // It counts from the beginning of a file that nobody here has.
            return Err(Broken("a part says where it is in a file"));
        }
        let mut lock = track.lock.as_ref();
        if flags & 2 != 0 {
            let which = n.four()?;
            lock = lock.filter(|l| l.open != Some(which));
        }
        if flags & 8 != 0 {
            usual.lasts = n.four()?;
        }
        if flags & 16 != 0 {
            usual.size = n.four()?;
        }
        if flags & 32 != 0 {
            usual.flags = n.four()?;
        }
        let tfdt = inside(traf, &[b"tfdt"]).ok_or(Broken("a part does not say when it is"))?;
        let mut n = Numbers(tfdt);
        let mut time = match n.kind()?.0 {
            1 => i64::try_from(n.eight()?).map_err(|_| Broken("a time is too late"))?,
            _ => n.four()?.into(),
        };
        let mut end = None;
        let first = all.len();
        for (_, b) in boxes(traf).filter(|b| &b.0 == b"trun") {
            let r = run(b, track.id, &usual, &mut time, end, &mut count)?;
            end = Some(r.at + r.len());
            all.push(r);
        }
        if track.lock.is_some() {
            let locks = match lock {
                Some(l) => Some(parts(traf, l.each)?),
                None => None,
            };
            let mut locks = locks.into_iter().flatten();
            for r in &mut all[first..] {
                let own = r.samples.iter().map(|_| match lock {
                    Some(_) => locks
                        .next()
                        .ok_or(Broken("a sample does not say what of it is locked")),
                    None => Ok(Vec::new()),
                });
                r.locks = own.collect::<Read<_>>()?;
            }
        }
    }
    Ok(all)
}
/// Which parts of each sample are locked, as it stands there: what it begins
/// with, how many parts, and for each how much is open and how much is not.
fn parts(traf: &[u8], each: usize) -> Read<Vec<Vec<u8>>> {
    let none = Broken("the parts that are locked are not all there");
    let Some(b) = inside(traf, &[b"senc"]) else {
        return Err(none);
    };
    let mut n = Numbers(b);
    let has_parts = n.kind()?.1 & 2 != 0;
    let many = n.four()? as usize;
    let mut all = Vec::new();
    let mut rest = b.get(8..).unwrap_or_default();
    for _ in 0..many.min(SAMPLES) {
        let mut long = each;
        if has_parts {
            let count = rest
                .get(each..each + 2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]));
            long += 2 + 6 * usize::from(count.ok_or(Broken("a list of parts is cut off"))?);
        }
        let (own, after) = rest
            .split_at_checked(long)
            .ok_or(Broken("a list of parts is cut off"))?;
        // One that says nothing is all locked.
        let own = match (has_parts, own) {
            (false, own) => [own, &[0, 0]].concat(),
            (true, own) => own.to_vec(),
        };
        all.push(own);
        rest = after;
    }
    Ok(all)
}
fn run(
    b: &[u8],
    track: u32,
    usual: &Usual,
    time: &mut i64,
    after: Option<usize>,
    count: &mut usize,
) -> Read<Run> {
    let mut n = Numbers(b);
    let (version, flags) = n.kind()?;
    let many = n.four()? as usize;
    *count += many;
    if *count > SAMPLES {
        return Err(Broken("a part has too many samples"));
    }
    let at = match flags & 1 {
        0 => after,
        _ => usize::try_from(n.four()? as i32).ok(),
    };
    let at = at.ok_or(Broken("nobody says where the samples are"))?;
    let first = match flags & 4 {
        0 => None,
        _ => Some(n.four()?),
    };
    let mut samples = Vec::new();
    for i in 0..many {
        let own = |n: &mut Numbers, bit: u32, or: u32| match flags & bit {
            0 => Ok(or),
            _ => n.four(),
        };
        let lasts = own(&mut n, 0x100, usual.lasts)?;
        let size = own(&mut n, 0x200, usual.size)?;
        let what = own(&mut n, 0x400, usual.flags)?;
        let later = own(&mut n, 0x800, 0)?;
        let what = first.filter(|_| i == 0).unwrap_or(what);
        let later = match version {
            0 => i64::from(later),
            _ => i64::from(later as i32),
        };
        samples.push(Sample {
            decoded: *time,
            shown: time.saturating_add(later),
            lasts,
            size,
            key: what & NO_KEY == 0,
        });
        *time = time
            .checked_add(lasts.into())
            .ok_or(Broken("a time is too late"))?;
    }
    let r = Run {
        track,
        at,
        samples,
        locks: Vec::new(),
    };
    match r.at.checked_add(r.len()).is_some_and(|end| end <= HELD) {
        true => Ok(r),
        false => Err(Broken("a part is too large")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn named(name: &[u8; 4], inside: &[&[u8]]) -> Vec<u8> {
        let inside = inside.concat();
        let mut out = (inside.len() as u32 + 8).to_be_bytes().to_vec();
        out.extend(name);
        out.extend(inside);
        out
    }
    fn n(all: &[u32]) -> Vec<u8> {
        all.iter().flat_map(|x| x.to_be_bytes()).collect()
    }
    /// The beginning of a film: a track of pictures, 640 by 360, with 1000 units
    /// to the second, or one of sound.
    pub fn front(id: u32, sort: Sort) -> Vec<u8> {
        let entry = match sort {
            Sort::Picture => {
                let mut fixed = vec![7; 78];
                fixed[24..28].copy_from_slice(&[2, 128, 1, 104]);
                let own = named(b"avcC", &[&[1, 2, 3]]);
                let other = named(b"evil", &[&[9; 40]]);
                named(b"avc1", &[&fixed, &other, &own])
            }
            Sort::Sound => {
                let mut fixed = vec![0; 28];
                fixed[16..20].copy_from_slice(&[0, 2, 0, 16]);
                fixed[24..26].copy_from_slice(&[187, 128]);
                named(b"mp4a", &[&fixed, &named(b"esds", &[&[0; 4]])])
            }
        };
        let kind: &[u8; 4] = match sort {
            Sort::Picture => b"vide",
            Sort::Sound => b"soun",
        };
        front_of(id, kind, &entry)
    }
    fn front_of(id: u32, kind: &[u8; 4], entry: &[u8]) -> Vec<u8> {
        let stsd = named(b"stsd", &[&n(&[0, 1]), entry]);
        let mdia = named(
            b"mdia",
            &[
                &named(b"mdhd", &[&n(&[0, 0, 0, 1000, 0])]),
                &named(b"hdlr", &[&n(&[0, 0]), kind, &[0; 12]]),
                &named(b"minf", &[&named(b"stbl", &[&stsd])]),
            ],
        );
        let trak = named(b"trak", &[&named(b"tkhd", &[&n(&[0, 0, 0, id, 0])]), &mdia]);
        let trex = named(b"trex", &[&n(&[0, id, 1, 40, 5, NO_KEY])]);
        let moov = named(b"moov", &[&trak, &named(b"mvex", &[&trex])]);
        [named(b"ftyp", &[b"iso5", &[0; 4]]), moov].concat()
    }
    /// The same locked in this way, with a key whose name is all sixes.
    pub fn locked_front(how: &[u8; 4]) -> Vec<u8> {
        let mut fixed = vec![7; 78];
        fixed[24..28].copy_from_slice(&[2, 128, 1, 104]);
        let tenc = [&[1, 0, 0, 0, 0, 0x19, 1, 0][..], &[6; 16], &[16], &[8; 16]].concat();
        let sinf = named(
            b"sinf",
            &[
                &named(b"frma", &[b"avc1"]),
                &named(b"schm", &[&[0; 4], how, &[0, 1, 0, 0]]),
                &named(b"schi", &[&named(b"tenc", &[&tenc])]),
            ],
        );
        let own = named(b"avcC", &[&[1, 2, 3]]);
        let other = named(b"evil", &[&[9; 40]]);
        let entry = named(b"encv", &[&fixed, &other, &own, &sinf]);
        front_of(1, b"vide", &entry)
    }
    /// A part of [`part`]'s kind, whose samples are each open for three bytes
    /// and locked for two.
    pub fn locked_part(from: u32, many: u32) -> Vec<u8> {
        let parts = [0, 1, 0, 3, 0, 0, 0, 2].repeat(many as usize);
        let senc = named(b"senc", &[&n(&[2, many]), &parts]);
        part_with(1, from, many, &senc)
    }
    /// A part of 25 pictures to the second, with five bytes each, of which only
    /// the first stands for itself.
    pub fn part(id: u32, from: u32, many: u32) -> Vec<u8> {
        part_with(id, from, many, &[])
    }
    fn part_with(id: u32, from: u32, many: u32, more: &[u8]) -> Vec<u8> {
        let make = |at: u32| {
            named(
                b"moof",
                &[&named(
                    b"traf",
                    &[
                        &named(b"tfhd", &[&n(&[0x2_0000, id])]),
                        &named(b"tfdt", &[&n(&[0, from])]),
                        &named(b"trun", &[&n(&[5, many, at, 0])]),
                        more,
                    ],
                )],
            )
        };
        let at = make(0).len() as u32 + 8;
        let bytes: Vec<u8> = (0..many * 5).map(|b| b as u8).collect();
        [make(at), named(b"mdat", &[&bytes])].concat()
    }

    #[test]
    fn a_film_in_pieces_is_taken_apart_wherever_it_was_cut() {
        let all = [front(1, Sort::Picture), part(1, 80, 3), part(1, 200, 2)].concat();
        let mut whole = Reader::default();
        let parts = whole.feed(&all).unwrap();
        let [Part::Tracks(t), Part::Samples { samples, bytes, .. }, Part::Samples { .. }] =
            &parts[..]
        else {
            panic!("{parts:?}");
        };
        assert_eq!((t[0].size, t[0].scale), ([640, 360], 1000));
        assert!(!t[0].entry.windows(4).any(|w| w == b"evil"));
        assert!(t[0].entry.ends_with(&[1, 2, 3]));
        let times: Vec<_> = samples.iter().map(|s| (s.shown, s.key)).collect();
        assert_eq!(times, [(80, true), (120, false), (160, false)]);
        assert_eq!(bytes[..], (0..15).collect::<Vec<u8>>()[..]);

        for step in [1, 7, 100] {
            let mut r = Reader::default();
            let mut got = Vec::new();
            for piece in all.chunks(step) {
                got.extend(r.feed(piece).unwrap());
            }
            assert_eq!(got, parts, "in pieces of {step}");
            assert!(r.held.is_empty());
        }
    }

    #[test]
    fn what_is_broken_or_locked_is_refused_and_never_read_past_its_end() {
        let good = [front(1, Sort::Picture), part(1, 0, 3)].concat();
        // Every byte once with other values, which must not end in a panic.
        for at in 0..good.len() {
            for v in [0, 1, 127, 255] {
                let mut b = good.clone();
                b[at] = v;
                let _ = Reader::default().feed(&b);
            }
        }
        for end in 0..good.len() {
            let _ = Reader::default().feed(&good[..end]);
        }
        // It says that it is locked, and not how.
        let at = good.windows(4).position(|w| w == b"avc1").unwrap();
        let mut b = good.clone();
        b[at..at + 4].copy_from_slice(b"encv");
        let said = Reader::default().feed(&b);
        assert_eq!(said, Err(Broken("nothing says how it is locked")));

        let good = [locked_front(b"cbcs"), locked_part(0, 3)].concat();
        for at in 0..good.len() {
            for v in [0, 1, 127, 255] {
                let mut b = good.clone();
                b[at] = v;
                let _ = Reader::default().feed(&b);
            }
        }
        for end in 0..good.len() {
            let _ = Reader::default().feed(&good[..end]);
        }
    }

    #[test]
    fn a_locked_film_keeps_what_the_system_has_to_know_to_open_it() {
        let all = [locked_front(b"cbcs"), locked_part(80, 2)].concat();
        let parts = Reader::default().feed(&all).unwrap();
        let [Part::Tracks(t), Part::Samples { locks, bytes, .. }] = &parts[..] else {
            panic!("{parts:?}");
        };
        let lock = t[0].lock.as_ref().unwrap();
        assert_eq!((t[0].codec, lock.key), (*b"avc1", [6; 16]));
        // What describes it names the lock, and the kind that it is without.
        assert_eq!(&t[0].entry[4..8], b"encv");
        assert!(t[0].entry.ends_with(&lock.said));
        assert!(!t[0].entry.windows(4).any(|w| w == b"evil"));
        // One part of each, of which three bytes are open and two are not.
        let one = [&[0, 1][..], &[0, 3, 0, 0, 0, 2]].concat();
        assert_eq!((locks, bytes.len()), (&vec![one.clone(), one], 10));

        let other = Reader::default().feed(&locked_front(b"cenc"));
        let why = "it is locked in a way that nothing here can open";
        assert_eq!(other, Err(Broken(why)));
        // It has to say of every sample what of it is locked.
        let missing = [locked_front(b"cbcs"), part(1, 0, 2)].concat();
        assert!(Reader::default().feed(&missing).is_err());
    }
}

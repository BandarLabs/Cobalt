//! Reads what was packed with Brotli (RFC 7932), as the network and WOFF2
//! files are. It can be fed piece by piece: every step that runs out of input
//! is taken again from its beginning when there is more.

use std::rc::Rc;

/// The words every reader of the format knows, from appendix A of the RFC.
static WORDS: &[u8; 122_784] = include_bytes!("../../data/brotli-words.bin");
/// How many bits count the words of each length.
static WORD_BITS: [u8; 25] = [
    0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5,
];

/// How a word is changed between what goes before and after it.
#[derive(Clone, Copy)]
enum Twist {
    Same,
    /// The first letter becomes a capital, or all do.
    First,
    All,
    /// So many bytes at the start or at the end are left out.
    Skip(u8),
    Cut(u8),
}
use Twist::{All, Cut, First, Same, Skip};
/// Appendix B.
#[rustfmt::skip]
static TWISTS: [(&str, Twist, &str); 121] = [
    ("", Same, ""),
    ("", Same, " "),
    (" ", Same, " "),
    ("", Skip(1), ""),
    ("", First, " "),
    ("", Same, " the "),
    (" ", Same, ""),
    ("s ", Same, " "),
    ("", Same, " of "),
    ("", First, ""),
    ("", Same, " and "),
    ("", Skip(2), ""),
    ("", Cut(1), ""),
    (", ", Same, " "),
    ("", Same, ", "),
    (" ", First, " "),
    ("", Same, " in "),
    ("", Same, " to "),
    ("e ", Same, " "),
    ("", Same, "\""),
    ("", Same, "."),
    ("", Same, "\">"),
    ("", Same, "\n"),
    ("", Cut(3), ""),
    ("", Same, "]"),
    ("", Same, " for "),
    ("", Skip(3), ""),
    ("", Cut(2), ""),
    ("", Same, " a "),
    ("", Same, " that "),
    (" ", First, ""),
    ("", Same, ". "),
    (".", Same, ""),
    (" ", Same, ", "),
    ("", Skip(4), ""),
    ("", Same, " with "),
    ("", Same, "'"),
    ("", Same, " from "),
    ("", Same, " by "),
    ("", Skip(5), ""),
    ("", Skip(6), ""),
    (" the ", Same, ""),
    ("", Cut(4), ""),
    ("", Same, ". The "),
    ("", All, ""),
    ("", Same, " on "),
    ("", Same, " as "),
    ("", Same, " is "),
    ("", Cut(7), ""),
    ("", Cut(1), "ing "),
    ("", Same, "\n\t"),
    ("", Same, ":"),
    (" ", Same, ". "),
    ("", Same, "ed "),
    ("", Skip(9), ""),
    ("", Skip(7), ""),
    ("", Cut(6), ""),
    ("", Same, "("),
    ("", First, ", "),
    ("", Cut(8), ""),
    ("", Same, " at "),
    ("", Same, "ly "),
    (" the ", Same, " of "),
    ("", Cut(5), ""),
    ("", Cut(9), ""),
    (" ", First, ", "),
    ("", First, "\""),
    (".", Same, "("),
    ("", All, " "),
    ("", First, "\">"),
    ("", Same, "=\""),
    (" ", Same, "."),
    (".com/", Same, ""),
    (" the ", Same, " of the "),
    ("", First, "'"),
    ("", Same, ". This "),
    ("", Same, ","),
    (".", Same, " "),
    ("", First, "("),
    ("", First, "."),
    ("", Same, " not "),
    (" ", Same, "=\""),
    ("", Same, "er "),
    (" ", All, " "),
    ("", Same, "al "),
    (" ", All, ""),
    ("", Same, "='"),
    ("", All, "\""),
    ("", First, ". "),
    (" ", Same, "("),
    ("", Same, "ful "),
    (" ", First, ". "),
    ("", Same, "ive "),
    ("", Same, "less "),
    ("", All, "'"),
    ("", Same, "est "),
    (" ", First, "."),
    ("", All, "\">"),
    (" ", Same, "='"),
    ("", First, ","),
    ("", Same, "ize "),
    ("", All, "."),
    ("\u{a0}", Same, ""),
    (" ", Same, ","),
    ("", First, "=\""),
    ("", All, "=\""),
    ("", Same, "ous "),
    ("", All, ", "),
    ("", First, "='"),
    (" ", First, ","),
    (" ", All, "=\""),
    (" ", All, ", "),
    ("", All, ","),
    ("", All, "("),
    ("", All, ". "),
    (" ", All, "."),
    ("", All, "='"),
    (" ", All, ". "),
    (" ", First, "=\""),
    (" ", All, "='"),
    (" ", First, "='"),
];

const fn pairs<const N: usize>(extra: [u8; N], first: u32) -> [(u32, u8); N] {
    let mut out = [(0, 0); N];
    let (mut i, mut from) = (0, first);
    while i < N {
        out[i] = (from, extra[i]);
        from += 1 << extra[i];
        i += 1;
    }
    out
}
/// Each code stands for a least length and so many bits to add.
static INSERTS: [(u32, u8); 24] = pairs(
    [
        0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 12, 14, 24,
    ],
    0,
);
static COPIES: [(u32, u8); 24] = pairs(
    [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 24,
    ],
    2,
);
static COUNTS: [(u32, u8); 26] = pairs(
    [
        2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 7, 8, 9, 10, 11, 12, 13, 24,
    ],
    1,
);

/// Why reading stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    More,
    Bad,
}
type Take<T> = Result<T, Stop>;

/// The input as bits, the lowest of each byte first.
#[derive(Clone, Copy, Default)]
struct Bits {
    held: u64,
    count: u32,
    /// The next byte.
    at: usize,
}
impl Bits {
    #[inline]
    fn fill(&mut self, from: &[u8]) {
        while self.count <= 56 {
            let Some(&b) = from.get(self.at) else { return };
            self.held |= u64::from(b) << self.count;
            self.count += 8;
            self.at += 1;
        }
    }
    #[inline]
    fn take(&mut self, n: u32, from: &[u8]) -> Take<u32> {
        if self.count < n {
            self.fill(from);
            if self.count < n {
                return Err(Stop::More);
            }
        }
        let v = (self.held & ((1 << n) - 1)) as u32;
        self.held >>= n;
        self.count -= n;
        Ok(v)
    }
    fn flag(&mut self, from: &[u8]) -> Take<bool> {
        Ok(self.take(1, from)? != 0)
    }
    #[inline]
    fn symbol(&mut self, code: &Code, from: &[u8]) -> Take<usize> {
        if self.count < 15 {
            self.fill(from);
        }
        let mut entry = code.table[(self.held & FIRST_MASK) as usize];
        if entry & DEEPER != 0 {
            let bits = entry & 15;
            let more = (self.held >> FIRST) & ((1 << bits) - 1);
            entry = code.table[(entry >> 5) as usize + more as usize];
        }
        let long = entry & 15;
        if self.count < long {
            return Err(Stop::More);
        }
        self.held >>= long;
        self.count -= long;
        Ok((entry >> 5) as usize)
    }
}

/// So many bits are looked up at once. Longer codes need a second look.
const FIRST: u32 = 8;
const FIRST_MASK: u64 = (1 << FIRST) - 1;
const DEEPER: u32 = 16;
/// A prefix code. Each entry holds a symbol above five bits, and how many bits
/// it takes in the lowest four. With [`DEEPER`] it says where to look on, and
/// at how many bits.
struct Code {
    table: Vec<u32>,
}
impl Code {
    /// `lengths` says how many bits each symbol takes, 0 when it is not there.
    fn new(lengths: &[u8]) -> Code {
        let mut counts = [0_u32; 16];
        for &l in lengths {
            counts[usize::from(l)] += 1;
        }
        let there = lengths.len() as u32 - counts[0];
        let mut table = vec![0; 1 << FIRST];
        if there <= 1 {
            let one = lengths.iter().position(|&l| l > 0).unwrap_or(0) as u32;
            table.fill(one << 5);
            return Code { table };
        }
        counts[0] = 0;
        let mut next = [0_u32; 16];
        for i in 1..16 {
            next[i] = (next[i - 1] + counts[i - 1]) << 1;
        }
        // The first bits of codes come first, so they are turned around.
        let mut turned = |l: u8| {
            let code = &mut next[usize::from(l)];
            *code += 1;
            (*code - 1).reverse_bits() >> (32 - u32::from(l))
        };
        let codes: Vec<u32> = lengths
            .iter()
            .map(|&l| if l == 0 { 0 } else { turned(l) })
            .collect();
        // How deep each second table has to be.
        let mut deep = [0_u8; 1 << FIRST];
        for (&l, &code) in lengths.iter().zip(&codes) {
            if u32::from(l) > FIRST {
                let d = &mut deep[code as usize & FIRST_MASK as usize];
                *d = (*d).max(l - FIRST as u8);
            }
        }
        for (i, &d) in deep.iter().enumerate() {
            if d > 0 {
                table[i] = ((table.len() as u32) << 5) | DEEPER | u32::from(d);
                table.resize(table.len() + (1 << d), 0);
            }
        }
        for (symbol, (&l, &code)) in lengths.iter().zip(&codes).enumerate() {
            if l == 0 {
                continue;
            }
            let entry = ((symbol as u32) << 5) | u32::from(l);
            let (l, code) = (u32::from(l), code as usize);
            if l <= FIRST {
                for i in (code..1 << FIRST).step_by(1 << l) {
                    table[i] = entry;
                }
            } else {
                let first = table[code & FIRST_MASK as usize];
                let base = (first >> 5) as usize;
                for i in (code >> FIRST..1 << (first & 15)).step_by(1 << (l - FIRST)) {
                    table[base + i] = entry;
                }
            }
        }
        Code { table }
    }

    fn read(bits: &mut Bits, from: &[u8], symbols: usize) -> Take<Code> {
        let mut lengths = vec![0_u8; symbols];
        let skip = bits.take(2, from)? as usize;
        if skip == 1 {
            let count = bits.take(2, from)? as usize + 1;
            let width = usize::BITS - (symbols - 1).leading_zeros();
            let mut all = [0; 4];
            for i in 0..count {
                all[i] = bits.take(width, from)? as usize;
                if all[i] >= symbols || all[..i].contains(&all[i]) {
                    return Err(Stop::Bad);
                }
            }
            let long: [u8; 4] = match count {
                1 => [1, 0, 0, 0],
                2 => [1, 1, 0, 0],
                3 => [1, 2, 2, 0],
                _ if bits.flag(from)? => [1, 2, 3, 3],
                _ => [2; 4],
            };
            for (&s, l) in all[..count].iter().zip(long) {
                lengths[s] = l;
            }
            return Ok(Code::new(&lengths));
        }
        // The lengths are packed with a code of their own.
        const ORDER: [u8; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let (mut own, mut room, mut there) = ([0_u8; 18], 32_i32, 0);
        for &o in &ORDER[skip..] {
            if room <= 0 {
                break;
            }
            let l = match bits.take(2, from)? {
                0 => 0,
                1 => 4,
                2 => 3,
                _ => match bits.flag(from)? {
                    false => 2,
                    true => 1 + 4 * bits.take(1, from)? as u8,
                },
            };
            own[usize::from(o)] = l;
            if l > 0 {
                room -= 32 >> l;
                there += 1;
            }
        }
        if there != 1 && room != 0 {
            return Err(Stop::Bad);
        }
        let own = Code::new(&own);
        let (mut at, mut room, mut last) = (0, 32768_i32, 8_u8);
        let (mut repeat, mut repeated) = (0_usize, 0_u8);
        while at < symbols && room > 0 {
            let s = bits.symbol(&own, from)? as u8;
            if s < 16 {
                lengths[at] = s;
                at += 1;
                repeat = 0;
                if s > 0 {
                    last = s;
                    room -= 32768 >> s;
                }
                continue;
            }
            let extra = u32::from(s) - 14;
            let l = if s == 16 { last } else { 0 };
            if repeated != l {
                (repeat, repeated) = (0, l);
            }
            let before = repeat;
            if repeat > 0 {
                repeat = (repeat - 2) << extra;
            }
            repeat += bits.take(extra, from)? as usize + 3;
            let new = repeat - before;
            if at + new > symbols {
                return Err(Stop::Bad);
            }
            lengths[at..at + new].fill(l);
            at += new;
            if l > 0 {
                room -= (new as i32) << (15 - l);
            }
        }
        if room != 0 {
            return Err(Stop::Bad);
        }
        Ok(Code::new(&lengths))
    }
}

/// Literals, commands and distances each come in blocks of several kinds,
/// with codes of their own.
struct Blocks {
    types: usize,
    now: usize,
    before: usize,
    left: u32,
    codes: Option<(Code, Code)>,
}
fn count(bits: &mut Bits, from: &[u8], code: &Code) -> Take<u32> {
    let (least, extra) = COUNTS[bits.symbol(code, from)?.min(25)];
    Ok(least + bits.take(u32::from(extra), from)?)
}
/// A number from 1 to 256.
fn small(bits: &mut Bits, from: &[u8]) -> Take<usize> {
    if !bits.flag(from)? {
        return Ok(1);
    }
    let n = bits.take(3, from)?;
    Ok((1 << n) + bits.take(n, from)? as usize + 1)
}
impl Blocks {
    fn read(bits: &mut Bits, from: &[u8]) -> Take<Blocks> {
        let types = small(bits, from)?;
        let (mut left, mut codes) = (1 << 28, None);
        if types > 1 {
            let of_type = Code::read(bits, from, types + 2)?;
            let of_count = Code::read(bits, from, 26)?;
            left = count(bits, from, &of_count)?;
            codes = Some((of_type, of_count));
        }
        Ok(Blocks {
            types,
            now: 0,
            before: 1,
            left,
            codes,
        })
    }
    /// The block is over, and another kind begins.
    #[cold]
    fn turn(&mut self, bits: &mut Bits, from: &[u8]) -> Take<()> {
        let Some((of_type, of_count)) = &self.codes else {
            self.left = 1 << 28;
            return Ok(());
        };
        let mut b = *bits;
        let next = match b.symbol(of_type, from)? {
            0 => self.before,
            1 => (self.now + 1) % self.types,
            n => n - 2,
        };
        let left = count(&mut b, from, of_count)?;
        *bits = b;
        self.left = left;
        (self.before, self.now) = (self.now, next.min(self.types - 1));
        Ok(())
    }
}

/// Which code goes with which context, and how many codes there are.
fn map(bits: &mut Bits, from: &[u8], size: usize) -> Take<(Vec<u8>, usize)> {
    let trees = small(bits, from)?;
    let mut out = vec![0; size];
    if trees == 1 {
        return Ok((out, 1));
    }
    let runs = if bits.flag(from)? {
        bits.take(4, from)? as usize + 1
    } else {
        0
    };
    let code = Code::read(bits, from, trees + runs)?;
    let mut at = 0;
    while at < size {
        let s = bits.symbol(&code, from)?;
        if s > 0 && s <= runs {
            at += (1 << s) + bits.take(s as u32, from)? as usize;
            if at > size {
                return Err(Stop::Bad);
            }
        } else {
            out[at] = s.saturating_sub(runs) as u8;
            at += 1;
        }
    }
    if bits.flag(from)? {
        let mut order: Vec<u8> = (0..=255).collect();
        for v in &mut out {
            let at = usize::from(*v);
            *v = order[at];
            order[..=at].rotate_right(1);
        }
    }
    Ok((out, trees))
}

/// Which of 64 contexts a literal is in, by the two bytes before it.
#[inline]
fn context(mode: u8, last: u8, before: u8) -> usize {
    #[rustfmt::skip]
    static LAST: [u8; 128] = [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 0, 0, 4, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        8, 12, 16, 12, 12, 20, 12, 16, 24, 28, 12, 12, 32, 12, 36, 12,
        44, 44, 44, 44, 44, 44, 44, 44, 44, 44, 32, 32, 24, 40, 28, 12,
        12, 48, 52, 52, 52, 48, 52, 52, 52, 48, 52, 52, 52, 52, 52, 48,
        52, 52, 52, 52, 52, 48, 52, 52, 52, 52, 52, 24, 12, 28, 12, 12,
        12, 56, 60, 60, 60, 56, 60, 60, 60, 56, 60, 60, 60, 60, 60, 56,
        60, 60, 60, 60, 60, 56, 60, 60, 60, 60, 60, 24, 12, 28, 12, 0,
    ];
    let c = match mode {
        0 => last & 63,
        1 => last >> 2,
        2 => {
            let a = match last {
                0..=127 => LAST[usize::from(last)],
                128..=191 => last & 1,
                _ => 2 | last & 1,
            };
            a | match before {
                0..=32 | 127..=223 => 0,
                b'0'..=b'9' | b'A'..=b'Z' | 224..=255 => 2,
                b'a'..=b'z' => 3,
                _ => 1,
            }
        }
        _ => {
            let level = |b: u8| match b {
                0 => 0,
                1..=15 => 1,
                16..=63 => 2,
                64..=127 => 3,
                128..=191 => 4,
                192..=239 => 5,
                240..=254 => 6,
                255 => 7,
            };
            (level(last) << 3) | level(before)
        }
    };
    usize::from(c)
}

/// What is in force until a part ends.
struct Part {
    literals: Blocks,
    commands: Blocks,
    distances: Blocks,
    postfix: u32,
    direct: usize,
    modes: Vec<u8>,
    literal_map: Vec<u8>,
    distance_map: Vec<u8>,
    literal_codes: Vec<Code>,
    command_codes: Vec<Code>,
    distance_codes: Vec<Code>,
}
impl Part {
    fn read(bits: &mut Bits, from: &[u8]) -> Take<Part> {
        let literals = Blocks::read(bits, from)?;
        let commands = Blocks::read(bits, from)?;
        let distances = Blocks::read(bits, from)?;
        let postfix = bits.take(2, from)?;
        let direct = (bits.take(4, from)? as usize) << postfix;
        let modes = (0..literals.types).map(|_| Ok(bits.take(2, from)? as u8));
        let modes = modes.collect::<Take<Vec<u8>>>()?;
        let (literal_map, a) = map(bits, from, 64 * literals.types)?;
        let (distance_map, b) = map(bits, from, 4 * distances.types)?;
        let mut codes = |n: usize, symbols| {
            (0..n)
                .map(|_| Code::read(bits, from, symbols))
                .collect::<Take<Vec<Code>>>()
        };
        Ok(Part {
            literal_codes: codes(a, 256)?,
            command_codes: codes(commands.types, 704)?,
            distance_codes: codes(b, 16 + direct + (48 << postfix))?,
            literals,
            commands,
            distances,
            postfix,
            direct,
            modes,
            literal_map,
            distance_map,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Start,
    /// Before a part.
    Head,
    /// Bytes that say nothing, and bytes as they are.
    Skip(usize),
    Plain(usize),
    /// The part has codes, which come first.
    Codes(usize),
    /// Before a command, with so many bytes of the part to come.
    Command(usize),
    /// So many literals, then a copy of so many bytes from the last distance
    /// or from another one.
    Literals {
        room: usize,
        literals: usize,
        copy: usize,
        same: bool,
    },
    End,
}

/// Unpacks a stream as it comes.
pub struct Decoder {
    input: Vec<u8>,
    bits: Bits,
    state: State,
    is_last: bool,
    part: Option<Rc<PartCell>>,
    /// The last four distances, the newest first.
    recent: [usize; 4],
    window: usize,
    /// What has come out, as far back as copies may reach.
    out: Vec<u8>,
    /// How much came out before that.
    gone: usize,
    /// How much of `out` has been handed over.
    given: usize,
    most: usize,
}
type PartCell = std::cell::RefCell<Part>;

/// The stream makes no sense, or gives more than was allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

impl Decoder {
    /// Gives up after so many bytes.
    pub fn new(most: usize) -> Decoder {
        Decoder {
            input: Vec::new(),
            bits: Bits::default(),
            state: State::Start,
            is_last: false,
            part: None,
            recent: [4, 11, 15, 16],
            window: 0,
            out: Vec::new(),
            gone: 0,
            given: 0,
            most,
        }
    }
    /// More of the stream came. Gives what can be told from it.
    pub fn read(&mut self, bytes: &[u8]) -> Result<Vec<u8>, Broken> {
        self.input.extend_from_slice(bytes);
        self.run()?;
        let new = self.out[self.given..].to_vec();
        self.given = self.out.len();
        self.input.drain(..self.bits.at);
        self.bits.at = 0;
        if self.out.len() > 2 * self.window {
            let old = self.out.len() - self.window;
            self.out.drain(..old);
            self.gone += old;
            self.given -= old;
        }
        Ok(new)
    }
    /// Whether the stream has come to its end.
    pub fn is_done(&self) -> bool {
        self.state == State::End
    }
    fn run(&mut self) -> Result<(), Broken> {
        let input = std::mem::take(&mut self.input);
        let result = loop {
            if self.state == State::End {
                break Ok(());
            }
            match self.step(&input) {
                Ok(()) => {}
                Err(Stop::More) => break Ok(()),
                Err(Stop::Bad) => break Err(Broken),
            }
        };
        self.input = input;
        result
    }
    fn allows(&self, more: usize) -> Take<()> {
        if self.gone + self.out.len() + more > self.most {
            return Err(Stop::Bad);
        }
        Ok(())
    }
    /// What comes after so many bytes of a part.
    fn after(&self, room: usize) -> State {
        match room {
            0 if self.is_last => State::End,
            0 => State::Head,
            n => State::Command(n),
        }
    }
    fn step(&mut self, from: &[u8]) -> Take<()> {
        let mut bits = self.bits;
        let b = &mut bits;
        self.state = match self.state {
            State::Start => {
                let wide = match b.flag(from)? {
                    false => 16,
                    true => match b.take(3, from)? {
                        0 => match b.take(3, from)? {
                            0 => 17,
                            1 => return Err(Stop::Bad),
                            n => 8 + n,
                        },
                        n => 17 + n,
                    },
                };
                self.window = (1 << wide) - 16;
                State::Head
            }
            State::Head => {
                let is_last = b.flag(from)?;
                if is_last && b.flag(from)? {
                    State::End
                } else {
                    let nibbles = b.take(2, from)?;
                    if nibbles == 3 {
                        if b.flag(from)? {
                            return Err(Stop::Bad);
                        }
                        let bytes = b.take(2, from)?;
                        let skip = b.take(8 * bytes, from)? as usize;
                        b.take(b.count % 8, from)?;
                        State::Skip(if bytes == 0 { 0 } else { skip + 1 })
                    } else {
                        let n = b.take(16 + 4 * nibbles, from)? as usize + 1;
                        self.allows(n)?;
                        self.is_last = is_last;
                        if !is_last && b.flag(from)? {
                            b.take(b.count % 8, from)?;
                            State::Plain(n)
                        } else {
                            State::Codes(n)
                        }
                    }
                }
            }
            State::Skip(0) | State::Plain(0) => State::Head,
            State::Skip(n) => {
                b.take(8, from)?;
                State::Skip(n - 1)
            }
            State::Plain(n) => {
                let byte = b.take(8, from)?;
                self.out.push(byte as u8);
                State::Plain(n - 1)
            }
            State::Codes(n) => {
                self.part = Some(Rc::new(PartCell::new(Part::read(b, from)?)));
                State::Command(n)
            }
            State::Command(room) => {
                let part = self.part.clone().expect("codes come first");
                let part = &mut *part.borrow_mut();
                if part.commands.left == 0 {
                    part.commands.turn(b, from)?;
                    // The turn has been taken, whatever comes after it.
                    self.bits = *b;
                    return Ok(());
                }
                let s = b.symbol(&part.command_codes[part.commands.now], from)?;
                // Rows of 64 are for lengths of three sizes each.
                const ROWS: [(usize, usize); 11] = [
                    (0, 0),
                    (0, 8),
                    (0, 0),
                    (0, 8),
                    (8, 0),
                    (8, 8),
                    (0, 16),
                    (16, 0),
                    (8, 16),
                    (16, 8),
                    (16, 16),
                ];
                let (i, c) = ROWS[s >> 6];
                let (literals, more) = INSERTS[i + ((s >> 3) & 7)];
                let literals = (literals + b.take(u32::from(more), from)?) as usize;
                let (copy, more) = COPIES[c + (s & 7)];
                let copy = (copy + b.take(u32::from(more), from)?) as usize;
                if literals > room {
                    return Err(Stop::Bad);
                }
                part.commands.left -= 1;
                State::Literals {
                    room,
                    literals,
                    copy,
                    same: s < 128,
                }
            }
            State::Literals {
                room,
                literals,
                copy,
                same,
            } => {
                let part = self.part.clone().expect("codes come first");
                let part = &mut *part.borrow_mut();
                let done = self.literals(part, literals, from);
                let room = room - done;
                // These are out, whatever is missing of what follows.
                self.state = State::Literals {
                    room,
                    literals: literals - done,
                    copy,
                    same,
                };
                if done < literals {
                    return Err(Stop::More);
                }
                bits = self.bits;
                if room == 0 {
                    self.after(0)
                } else {
                    let copied = self.copy(&mut bits, part, copy, same, room, from)?;
                    match copied {
                        None => return Ok(()),
                        Some(n) => self.after(room - n),
                    }
                }
            }
            State::End => State::End,
        };
        self.bits = bits;
        Ok(())
    }
    /// Reads literals and says how many there were.
    fn literals(&mut self, part: &mut Part, wanted: usize, from: &[u8]) -> usize {
        let mut last = [0; 2];
        for (i, l) in last.iter_mut().enumerate() {
            let at = self.out.len().checked_sub(i + 1);
            *l = at.map_or(0, |at| self.out[at]);
        }
        let mut bits = self.bits;
        let mut done = 0;
        while done < wanted {
            if part.literals.left == 0 && part.literals.turn(&mut bits, from).is_err() {
                break;
            }
            let now = part.literals.now;
            let run = (wanted - done).min(part.literals.left as usize);
            let mode = part.modes[now];
            let codes = &part.literal_map[64 * now..64 * now + 64];
            let mut n = 0;
            while n < run {
                let code = codes[context(mode, last[0], last[1])];
                let code = &part.literal_codes[usize::from(code)];
                let Ok(s) = bits.symbol(code, from) else {
                    break;
                };
                last = [s as u8, last[0]];
                self.out.push(s as u8);
                n += 1;
            }
            part.literals.left -= n as u32;
            done += n;
            if n < run {
                break;
            }
        }
        self.bits = bits;
        done
    }
    /// Copies from what has come before or from the known words, and says how
    /// many bytes. `None` when only the kind of distances has changed.
    fn copy(
        &mut self,
        b: &mut Bits,
        part: &mut Part,
        length: usize,
        same: bool,
        room: usize,
        from: &[u8],
    ) -> Take<Option<usize>> {
        let reach = self.window.min(self.gone + self.out.len());
        let (mut s, mut distance) = (0, self.recent[0]);
        if !same {
            if part.distances.left == 0 {
                part.distances.turn(&mut self.bits, from)?;
                return Ok(None);
            }
            let c = length.clamp(2, 5) - 2;
            let code = part.distance_map[4 * part.distances.now + c];
            s = b.symbol(&part.distance_codes[usize::from(code)], from)?;
            distance = match s {
                0..=3 => self.recent[s],
                4..=15 => {
                    let near = self.recent[usize::from(s >= 10)];
                    let step = (s - 4) % 6;
                    let by = step / 2 + 1;
                    if step % 2 == 0 {
                        near.checked_sub(by).filter(|&d| d > 0).ok_or(Stop::Bad)?
                    } else {
                        near + by
                    }
                }
                _ if s < 16 + part.direct => s - 15,
                _ => {
                    let n = s - part.direct - 16;
                    let (high, low) = (n >> part.postfix, n & ((1 << part.postfix) - 1));
                    let extra = 1 + (high as u32 >> 1);
                    let first = ((2 + (high & 1)) << extra) - 4;
                    let more = b.take(extra, from)? as usize;
                    ((first + more) << part.postfix) + low + part.direct + 1
                }
            };
        }
        let copied = if distance <= reach {
            if length > room {
                return Err(Stop::Bad);
            }
            let at = self.out.len() - distance;
            if distance >= length {
                self.out.extend_from_within(at..at + length);
            } else {
                for i in at..at + length {
                    self.out.push(self.out[i]);
                }
            }
            if s != 0 {
                self.recent.rotate_right(1);
                self.recent[0] = distance;
            }
            length
        } else {
            let n = self.word(length, distance - reach - 1).ok_or(Stop::Bad)?;
            if n > room {
                return Err(Stop::Bad);
            }
            n
        };
        if !same {
            part.distances.left -= 1;
        }
        Ok(Some(copied))
    }
    /// Puts out one of the known words, changed in one of the known ways.
    fn word(&mut self, length: usize, n: usize) -> Option<usize> {
        let bits = *WORD_BITS.get(length).filter(|&&b| b > 0)?;
        let first: usize = (4..length).map(|l| l << WORD_BITS[l]).sum();
        let at = first + length * (n & ((1 << bits) - 1));
        let (before, twist, after) = *TWISTS.get(n >> bits)?;
        let mut word = &WORDS[at..at + length];
        match twist {
            Skip(n) => word = word.get(usize::from(n)..).unwrap_or(&[]),
            Cut(n) => word = &word[..length.saturating_sub(usize::from(n))],
            _ => {}
        }
        let start = self.out.len();
        self.out.extend_from_slice(before.as_bytes());
        let from = self.out.len();
        self.out.extend_from_slice(word);
        let letters = &mut self.out[from..];
        let mut i = 0;
        while matches!(twist, First | All) && i < letters.len() {
            // Not quite how capitals are made, but how the format has it.
            let (at, flip, long) = match letters[i] {
                b'a'..=b'z' => (i, 32, 1),
                0..=0xbf => (i, 0, 1),
                0xc0..=0xdf => (i + 1, 32, 2),
                _ => (i + 2, 5, 3),
            };
            if let Some(b) = letters.get_mut(at) {
                *b ^= flip;
            }
            i += long;
            if matches!(twist, First) {
                break;
            }
        }
        self.out.extend_from_slice(after.as_bytes());
        Some(self.out.len() - start)
    }
}

/// Unpacks a whole stream, when it is whole and gives no more than `most`
/// bytes.
pub fn unpack(bytes: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut d = Decoder::new(most);
    d.input = bytes.to_vec();
    d.run().ok()?;
    d.is_done().then_some(d.out)
}

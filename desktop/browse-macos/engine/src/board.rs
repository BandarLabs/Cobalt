//! Memory that a page writes and the window reads.
//!
//! The pixels of a window are many megabytes. Through the pipes the system and
//! the broker copied each of them again and again, and only then could the
//! window begin. Here a tile is put down once, and the pipes only say where.
//!
//! The broker makes it and gives it to both. So a page can neither choose what
//! the window opens nor take any of it away while the window reads it, which
//! would end the window. What the page writes there are only ever pixels: what
//! they are of, and how many, is said and looked at as before.

use crate::wire::Msg;
use nix::cmsg_space;
use nix::sys::mman::{mmap, munmap, MapFlags, ProtFlags};
use nix::sys::socket::{recvmsg, sendmsg, ControlMessage, ControlMessageOwned, MsgFlags};
use std::ffi::c_void;
use std::io::{self, IoSlice, IoSliceMut};
use std::num::NonZeroUsize;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::ptr::NonNull;
#[cfg(not(test))]
use std::sync::OnceLock;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Between the window, the broker and a page: the first field says what of it.
pub const KIND: u8 = b'_';
/// While the window reads one the next is written.
pub const PLACES: usize = 2;
/// The largest that there is, in bytes.
pub const MOST: usize = 48 << 20;
/// What is smaller goes along with its message, which costs no more.
const LEAST: usize = 64 << 10;
/// For so long a tile waits for its place before it takes the other way.
const PATIENCE: Duration = Duration::from_millis(50);

/// As the broker has it, until the window and the page have it too.
pub struct Board {
    memory: OwnedFd,
    /// What the window opens it by.
    pub name: String,
}
impl Board {
    pub fn new(size: usize) -> io::Result<Board> {
        let board = Board::empty()?;
        nix::unistd::ftruncate(&board.memory, i64::try_from(size).unwrap_or(i64::MAX))?;
        board.stays_as_it_is()?;
        Ok(board)
    }
    /// A name that nobody can guess, which is gone as soon as it was opened.
    #[cfg(not(target_os = "linux"))]
    fn empty() -> io::Result<Board> {
        use nix::{fcntl::OFlag, sys::stat::Mode};
        let mut chance = [0; 11];
        io::Read::read_exact(&mut std::fs::File::open("/dev/urandom")?, &mut chance)?;
        let name = format!(
            "/smalt.{:022x}",
            chance.iter().fold(0, |n, b| (n << 8) | u128::from(*b))
        );
        let how = OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_RDWR;
        let memory = nix::sys::mman::shm_open(&*name, how, Mode::S_IRUSR | Mode::S_IWUSR)?;
        Ok(Board { memory, name })
    }
    /// It can be given its size only once here.
    #[cfg(not(target_os = "linux"))]
    #[allow(clippy::unused_self, clippy::unnecessary_wraps)]
    fn stays_as_it_is(&self) -> io::Result<()> {
        Ok(())
    }
    /// It has no name. The window finds it among what the broker has open.
    #[cfg(target_os = "linux")]
    fn empty() -> io::Result<Board> {
        use nix::sys::memfd::{memfd_create, MFdFlags};
        let how = MFdFlags::MFD_CLOEXEC | MFdFlags::MFD_ALLOW_SEALING;
        let memory = memfd_create("smalt", how)?;
        let name = format!("/proc/{}/fd/{}", std::process::id(), memory.as_raw_fd());
        Ok(Board { memory, name })
    }
    #[cfg(target_os = "linux")]
    fn stays_as_it_is(&self) -> io::Result<()> {
        use nix::fcntl::{fcntl, FcntlArg, SealFlag};
        let for_good = SealFlag::F_SEAL_SHRINK | SealFlag::F_SEAL_GROW | SealFlag::F_SEAL_SEAL;
        fcntl(&self.memory, FcntlArg::F_ADD_SEALS(for_good))?;
        Ok(())
    }
    /// Gives it to the page at the other end.
    pub fn goes_to(&self, page: &UnixStream) -> io::Result<()> {
        let all = [self.memory.as_raw_fd()];
        let with = [ControlMessage::ScmRights(&all)];
        let one = [IoSlice::new(&[1])];
        sendmsg::<()>(page.as_raw_fd(), &one, &with, MsgFlags::empty(), None)?;
        Ok(())
    }
}
#[cfg(not(target_os = "linux"))]
impl Drop for Board {
    fn drop(&mut self) {
        let _ = nix::sys::mman::shm_unlink(&*self.name);
    }
}

/// Takes what the broker has given.
#[allow(unsafe_code)]
fn taken(from: &UnixStream) -> io::Result<OwnedFd> {
    let (mut one, mut room) = ([0], cmsg_space!(RawFd));
    let mut to = [IoSliceMut::new(&mut one)];
    let m = recvmsg::<()>(
        from.as_raw_fd(),
        &mut to,
        Some(&mut room),
        MsgFlags::empty(),
    )?;
    for c in m.cmsgs()? {
        if let ControlMessageOwned::ScmRights(all) = c {
            if let Some(n) = all.first() {
                // SAFETY: the system has just opened it for us, and nothing
                // else in this program knows of it.
                return Ok(unsafe { OwnedFd::from_raw_fd(*n) });
            }
        }
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

/// It as the page has it.
struct Map {
    at: NonNull<c_void>,
    size: NonZeroUsize,
}
// SAFETY: it is memory like any other, and whoever has this has all of it.
#[allow(unsafe_code)]
unsafe impl Send for Map {}
impl Map {
    #[allow(unsafe_code)]
    fn of(memory: BorrowedFd<'_>, size: usize) -> io::Result<Map> {
        let size = NonZeroUsize::new(size).ok_or(io::ErrorKind::InvalidInput)?;
        let how = ProtFlags::PROT_READ | ProtFlags::PROT_WRITE;
        // SAFETY: it is put where there is nothing yet. The broker has made it
        // as large as this, and it stays so.
        let at = unsafe { mmap(None, size, how, MapFlags::MAP_SHARED, memory, 0) }?;
        Ok(Map { at, size })
    }
    /// False if there is no room for that.
    #[allow(unsafe_code)]
    fn write(&mut self, from: usize, what: &[u8]) -> bool {
        let fits = from
            .checked_add(what.len())
            .is_some_and(|end| end <= self.size.get());
        if fits {
            // SAFETY: that many bytes are there, as was just looked at. Nobody
            // in this program has a view of them, and whoever reads them in
            // another one takes them as they are.
            unsafe {
                let to = self.at.cast::<u8>().add(from).as_ptr();
                std::ptr::copy_nonoverlapping(what.as_ptr(), to, what.len());
            }
        }
        fits
    }
}
impl Drop for Map {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: nothing else points into it.
        let _ = unsafe { munmap(self.at, self.size.get()) };
    }
}

/// What a page has of it. Three of its threads do: the one that listens, the
/// one that speaks, and the page itself.
#[derive(Default)]
struct Mine {
    /// Where new ones come from.
    from: Option<UnixStream>,
    /// How much was asked for last, and how often that was or was not wanted
    /// any more.
    asked: usize,
    turn: u64,
    has: Option<(u64, Map)>,
    is_taken: [bool; PLACES],
}
type Shared = (Mutex<Mine>, Condvar);
#[cfg(not(test))]
fn shared() -> &'static Shared {
    static MINE: OnceLock<Shared> = OnceLock::new();
    MINE.get_or_init(Default::default)
}
/// Tests run side by side in one program, and each is a page of its own.
#[cfg(test)]
fn shared() -> &'static Shared {
    thread_local!(static MINE: &'static Shared = Box::leak(Box::default()));
    MINE.with(|m| *m)
}
fn mine() -> (MutexGuard<'static, Mine>, &'static Condvar) {
    let (mine, freed) = shared();
    (mine.lock().unwrap_or_else(PoisonError::into_inner), freed)
}

/// The end that the page was given to take them from.
pub fn comes_from(end: Option<UnixStream>) {
    mine().0.from = end;
}
/// What to say so that tiles of so many dots fit on it. `None` if that was
/// done, or if they are too large for any. What was there before is not used
/// any more, as the window gives it up when it hears this.
pub fn lacks(wide: usize, high: usize) -> Option<Msg> {
    let size = wide * high * 4 * PLACES;
    let is_new = mine().0.asked < size && size <= MOST;
    is_new.then(|| wants(size)).flatten()
}
/// What to say to give it up, if there is one.
pub fn goes() -> Option<Msg> {
    wants(0)
}
fn wants(size: usize) -> Option<Msg> {
    let (mut mine, freed) = mine();
    if mine.from.is_none() || mine.asked == size {
        return None;
    }
    (mine.asked, mine.has) = (size, None);
    mine.turn += 1;
    freed.notify_all();
    Some(Msg::new(KIND, 0).num(size).num(mine.turn))
}
/// What the broker says of it.
pub fn hears(m: &Msg) {
    let (mut mine, freed) = mine();
    let number = m.get::<u64>(1);
    match m.bytes(0) {
        b"new" => {
            let size = m.get::<usize>(2);
            // It lies there even if it is not wanted any more.
            let came = mine.from.as_ref().map(taken);
            if m.get::<u64>(3) != mine.turn {
                return;
            }
            let map = came
                .and_then(Result::ok)
                .and_then(|c| Map::of(c.as_fd(), size).ok());
            mine.has = map.map(|m| (number, m));
            mine.is_taken = [false; PLACES];
        }
        b"free" if mine.has.as_ref().is_some_and(|h| h.0 == number) => {
            if let Some(t) = mine.is_taken.get_mut(m.get::<usize>(2)) {
                *t = false;
            }
        }
        _ => {}
    }
    freed.notify_all();
}
/// Puts a tile down, and says where: on which, in which place, where that
/// begins and how long the tile is. `None` if it has to go another way.
pub fn put(pixels: &[u8]) -> Option<String> {
    if pixels.len() < LEAST {
        return None;
    }
    let (mine, freed) = mine();
    let is_full = |m: &mut Mine| m.has.is_some() && m.is_taken.iter().all(|t| *t);
    let waited = freed.wait_timeout_while(mine, PATIENCE, is_full);
    let mut mine = waited.unwrap_or_else(PoisonError::into_inner).0;
    let place = mine.is_taken.iter().position(|t| !t)?;
    let (number, map) = mine.has.as_mut()?;
    let (number, each) = (*number, map.size.get() / PLACES);
    if pixels.len() > each || !map.write(place * each, pixels) {
        return None;
    }
    mine.is_taken[place] = true;
    Some(format!(
        "{number} {place} {} {}",
        place * each,
        pixels.len()
    ))
}
/// The number and the place that a tile says it lies in.
pub fn place_of(m: &Msg) -> Option<(u64, usize)> {
    let said = m.fields.get(9).map(|_| m.text(9))?;
    let mut parts = said.split(' ');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nix::errno::Errno;

    /// What a window sees that opens it by its name.
    #[allow(unsafe_code)]
    fn opened(name: &str, size: usize) -> io::Result<Vec<u8>> {
        #[cfg(target_os = "linux")]
        let file = std::fs::File::open(name)?;
        #[cfg(not(target_os = "linux"))]
        let file = {
            use nix::{fcntl::OFlag, sys::stat::Mode};
            nix::sys::mman::shm_open(name, OFlag::O_RDONLY, Mode::empty())?
        };
        let (n, to_read) = (NonZeroUsize::new(size).unwrap(), ProtFlags::PROT_READ);
        // SAFETY: it is as large as that, and only read.
        unsafe {
            let at = mmap(None, n, to_read, MapFlags::MAP_SHARED, &file, 0)?;
            let all = std::slice::from_raw_parts(at.as_ptr().cast::<u8>(), size).to_vec();
            munmap(at, size)?;
            Ok(all)
        }
    }

    #[test]
    fn a_tile_that_a_page_puts_down_is_seen_by_the_window() {
        let (broker, page) = UnixStream::pair().unwrap();
        comes_from(Some(page));
        let tile = vec![7; 100 * 512 * 3];
        // There is none yet, so it goes through the pipe.
        assert_eq!(put(&tile), None);
        let asks = lacks(100, 512).unwrap();
        let (size, turn) = (asks.get::<usize>(0), asks.get::<u64>(1));
        assert_eq!(size, 100 * 512 * 4 * PLACES);
        // It asks for the same once and not again and again.
        assert!(lacks(100, 512).is_none() && lacks(1 << 16, 512).is_none());

        let board = Board::new(size).unwrap();
        assert!(!opened(&board.name, size).unwrap().iter().any(|b| *b != 0));
        board.goes_to(&broker).unwrap();
        let new = Msg::new(KIND, 0).with("new").num(5).num(size);
        hears(&new.num(turn));
        assert_eq!(put(&tile).as_deref(), Some("5 0 0 153600"));
        assert_eq!(put(&tile[1..]).as_deref(), Some("5 1 204800 153599"));
        let seen = opened(&board.name, size).unwrap();
        assert_eq!(seen[..tile.len()], tile[..]);
        assert_eq!(seen[tile.len()], 0);

        // Both places are taken, and the window reads none of them.
        assert_eq!(put(&tile), None);
        // Another one of that number has nothing to do with it.
        hears(&Msg::new(KIND, 0).with("free").num(4).num(1));
        assert_eq!(put(&tile), None);
        hears(&Msg::new(KIND, 0).with("free").num(5).num(1));
        assert_eq!(put(&tile).as_deref(), Some("5 1 204800 153600"));
        // What does not fit goes the other way, and so does what is small.
        hears(&Msg::new(KIND, 0).with("free").num(5).num(0));
        assert_eq!((put(&vec![1; size]), put(&[1; 10])), (None, None));

        // Nobody finds it by its name once the broker has let go of it.
        let name = board.name.clone();
        drop(board);
        assert!(opened(&name, size).is_err());
        assert!(put(&tile).is_some());
        assert!(goes().is_some() && goes().is_none());
        assert_eq!(put(&tile), None);

        // One that was on its way when the page gave it up is not taken for the
        // next one of the same size.
        let late = lacks(100, 512).unwrap().get::<u64>(1);
        goes().unwrap();
        let next = lacks(100, 512).unwrap().get::<u64>(1);
        for (number, turn) in [(6, late), (7, next)] {
            let board = Board::new(size).unwrap();
            board.goes_to(&broker).unwrap();
            let new = Msg::new(KIND, 0).with("new").num(number).num(size);
            hears(&new.num(turn));
            let is_there = (number == 7).then_some("7 0 0 153600");
            assert_eq!(put(&tile).as_deref(), is_there);
        }
    }
    #[test]
    fn a_page_cannot_make_it_smaller_while_the_window_reads_it() {
        let (broker, page) = UnixStream::pair().unwrap();
        let board = Board::new(1 << 16).unwrap();
        board.goes_to(&broker).unwrap();
        let has = taken(&page).unwrap();
        assert!(matches!(
            nix::unistd::ftruncate(&has, 0),
            Err(Errno::EINVAL | Errno::EPERM)
        ));
        assert_eq!(opened(&board.name, 1 << 16).unwrap().len(), 1 << 16);
    }
    #[test]
    fn a_tile_says_where_it_lies() {
        let mut m = Msg::new(b'i', 1);
        assert_eq!(place_of(&m), None);
        for f in ["", "", "", "", "", "", "", "rgb", ""] {
            m = m.with(f);
        }
        assert_eq!(place_of(&m), None);
        assert_eq!(place_of(&m.clone().with("7 1 9 99")), Some((7, 1)));
        assert_eq!(place_of(&m.with("what")), None);
    }
}

//! Memory that pages write and a window reads, as in the engine's `board.rs`.
//! A tile lies there, and only where it does comes through the pipe.

use crate::wire::Msg;
use nix::sys::mman::{mmap, munmap, MapFlags, ProtFlags};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::num::NonZeroUsize;
use std::ptr::NonNull;

pub const KIND: u8 = b'_';
/// None that the broker makes is larger.
const MOST: usize = 64 << 20;

struct Board {
    tab: u32,
    at: NonNull<c_void>,
    size: NonZeroUsize,
}
// SAFETY: it is memory that is only read, wherever that is done from.
#[allow(unsafe_code)]
unsafe impl Send for Board {}
impl Board {
    #[allow(unsafe_code)]
    fn open(name: &str, size: usize, tab: u32) -> io::Result<Board> {
        let wrong = || io::Error::from(io::ErrorKind::InvalidInput);
        let size = NonZeroUsize::new(size).filter(|s| s.get() <= MOST);
        let size = size.ok_or_else(wrong)?;
        let file = opened(name)?;
        // To read behind its end would end this program.
        if file.metadata()?.len() < size.get() as u64 {
            return Err(wrong());
        }
        // SAFETY: it is put where there is nothing yet, and the broker has made
        // it so that it cannot become smaller.
        let at = unsafe {
            mmap(
                None,
                size,
                ProtFlags::PROT_READ,
                MapFlags::MAP_SHARED,
                &file,
                0,
            )
        }?;
        Ok(Board { tab, at, size })
    }
    /// What lies there now. Its page may write at the same time, which makes a
    /// wrong picture of its own and nothing else.
    #[allow(unsafe_code)]
    fn read(&self, from: usize, length: usize) -> Option<Vec<u8>> {
        if length == 0 || from.checked_add(length)? > self.size.get() {
            return None;
        }
        let mut all: Vec<u8> = Vec::with_capacity(length);
        // SAFETY: all of it lies within what was opened, there is room for as
        // much, and any byte is one.
        unsafe {
            let at = self.at.as_ptr().cast::<u8>().add(from);
            std::ptr::copy_nonoverlapping(at, all.as_mut_ptr(), length);
            all.set_len(length);
        }
        Some(all)
    }
}
impl Drop for Board {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: nobody has anything of it any more, as all that is read is
        // copied.
        let _ = unsafe { munmap(self.at, self.size.get()) };
    }
}
/// The broker tells where it has it open.
#[cfg(target_os = "linux")]
fn opened(name: &str) -> io::Result<File> {
    match name.starts_with("/proc/") {
        true => File::open(name),
        false => Err(io::ErrorKind::InvalidInput.into()),
    }
}
#[cfg(not(target_os = "linux"))]
fn opened(name: &str) -> io::Result<File> {
    use nix::{fcntl::OFlag, sys::mman::shm_open, sys::stat::Mode};
    Ok(shm_open(name, OFlag::O_RDONLY, Mode::empty())?.into())
}

/// Those that are open now, for the one thread that listens to the engine.
#[derive(Default)]
pub struct Boards(HashMap<u32, Board>);
impl Boards {
    /// What the broker says of them, and what it is to be answered.
    pub fn hears(&mut self, m: &Msg) -> Option<Msg> {
        let number: u32 = m.text(1).parse().ok()?;
        match m.bytes(0) {
            b"new" => {
                let b = Board::open(&m.text(3), m.get(2), m.tab).ok()?;
                self.0.insert(number, b);
                Some(Msg::new(KIND, m.tab).with("yes").num(number))
            }
            _ => {
                self.0.remove(&number);
                None
            }
        }
    }
    /// The pixels of a tile that lies on one of them, and what the page is to
    /// be told so that it writes there again. A tab gets at its own only.
    pub fn read(&self, m: &Msg) -> Option<(Option<Vec<u8>>, Msg)> {
        let text = m.text(9);
        let n: Vec<usize> = text.split(' ').map_while(|n| n.parse().ok()).collect();
        let &[number, place, from, length] = n.as_slice() else {
            return None;
        };
        let board = self.0.get(&u32::try_from(number).ok()?)?;
        if board.tab != m.tab {
            return None;
        }
        let free = Msg::new(KIND, m.tab).with("free").num(number).num(place);
        Some((board.read(from, length), free))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the broker makes one.
    #[cfg(target_os = "linux")]
    fn made(size: usize) -> (File, String) {
        static ALL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = ALL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = std::env::temp_dir().join(format!("smalt-board-{}-{n}", std::process::id()));
        let how = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&name);
        let file = how.expect("there is room");
        std::fs::remove_file(&name).unwrap();
        file.set_len(size as u64).unwrap();
        use std::os::fd::AsRawFd;
        let name = format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd());
        (file, name)
    }
    #[cfg(target_os = "linux")]
    fn new(tab: u32, number: u32, size: usize, name: &str) -> Msg {
        let m = Msg::new(KIND, tab).with("new").num(number);
        m.num(size).with(name)
    }
    fn tile(tab: u32, lies: &str) -> Msg {
        let mut m = Msg::new(b'i', tab);
        m.fields.resize(9, Vec::new());
        m.with(lies)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tile_is_read_where_its_page_has_put_it() {
        use std::os::unix::fs::FileExt;
        let (file, name) = made(5000);
        file.write_at(&[1, 2, 3, 4], 4096).unwrap();
        let mut all = Boards::default();
        let yes = all.hears(&new(7, 3, 5000, &name)).unwrap();
        assert_eq!(
            (yes.tab, yes.text(0), yes.text(1)),
            (7, "yes".into(), "3".into())
        );
        let (pixels, free) = all.read(&tile(7, "3 1 4096 4")).unwrap();
        assert_eq!(pixels, Some(vec![1, 2, 3, 4]));
        assert_eq!((free.text(0), free.text(2)), ("free".into(), "1".into()));
        // Another tab does not get at it, and nobody behind its end.
        assert!(all.read(&tile(8, "3 1 4096 4")).is_none());
        for lies in ["3 1 4999 2", "3 1 0 0", "3 1 18446744073709551615 2"] {
            assert_eq!(all.read(&tile(7, lies)).unwrap().0, None, "{lies}");
        }
        assert!(all.hears(&Msg::new(KIND, 7).with("gone").num(3)).is_none());
        assert!(all.read(&tile(7, "3 1 4096 4")).is_none());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn one_that_is_smaller_than_it_is_said_to_be_is_not_opened() {
        let (_file, name) = made(5000);
        let mut all = Boards::default();
        for size in [5001, 0, MOST + 1] {
            assert!(all.hears(&new(7, 3, size, &name)).is_none());
        }
        assert!(all.hears(&new(7, 3, 5000, "/etc/passwd")).is_none());
    }
    #[test]
    fn words_that_make_no_sense_are_passed_over() {
        let mut all = Boards::default();
        for m in [Msg::new(KIND, 1), Msg::new(KIND, 1).with("new").with("x")] {
            assert!(all.hears(&m).is_none());
        }
        for lies in ["", "1 2 3", "a b c d", "9 9 9 9"] {
            assert!(all.read(&tile(1, lies)).is_none());
        }
    }
}

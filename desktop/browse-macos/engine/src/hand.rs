//! What a page and the one who draws for it have between them.
//!
//! The page has it from its first moment on, since a process that is shut in
//! can be given nothing any more. Neither can open anything with it: it leads
//! only to the other one.

use nix::fcntl::{fcntl, FcntlArg, FdFlag};
use std::io::{Read, Result, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// A picture of a screen goes through in few parts.
const ROOM: i32 = 4 << 20;
/// Whoever says nothing for so long has something to draw that never ends.
const PATIENCE: Duration = Duration::from_secs(20);

pub fn pair() -> Result<(UnixStream, UnixStream)> {
    let (a, b) = UnixStream::pair()?;
    widen(&a);
    widen(&b);
    Ok((a, b))
}
/// Makes room for more to be on its way. It works with less, only slower.
#[allow(unsafe_code)]
fn widen(end: &UnixStream) {
    extern "C" {
        fn setsockopt(end: i32, level: i32, what: i32, value: *const i32, size: u32) -> i32;
    }
    // The level of sockets, and there the room for what is sent and received.
    for what in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
        // SAFETY: it reads four bytes, which are there.
        unsafe { setsockopt(end.as_raw_fd(), libc::SOL_SOCKET, what, &ROOM, 4) };
    }
}
/// Starts a program that keeps one end, and is told its number.
pub fn over<T>(end: &UnixStream, start: impl FnOnce(i32) -> Result<T>) -> Result<T> {
    fcntl(end, FcntlArg::F_SETFD(FdFlag::empty()))?;
    let made = start(end.as_raw_fd());
    fcntl(end, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))?;
    made
}
/// The end that this program was given.
#[allow(unsafe_code)]
pub fn taken(number: Option<String>) -> Option<UnixStream> {
    let n: i32 = number?.parse().ok().filter(|n| *n > 2)?;
    // SAFETY: whoever started us opened this one for us, and nothing else in
    // this program knows of it. This is called once.
    let end = unsafe { UnixStream::from_raw_fd(n) };
    end.set_read_timeout(Some(PATIENCE)).ok()?;
    end.set_write_timeout(Some(PATIENCE)).ok()?;
    Some(end)
}
/// Has commands done, and waits for the answer if there is one.
pub fn asks(to: &mut UnixStream, commands: &[u8], is_question: bool) -> Option<Vec<u8>> {
    let [a, b, c, d] = u32::try_from(commands.len()).ok()?.to_le_bytes();
    to.write_all(&[a, b, c, d, is_question.into()]).ok()?;
    to.write_all(commands).ok()?;
    if !is_question {
        return Some(Vec::new());
    }
    let mut size = [0; 4];
    to.read_exact(&mut size).ok()?;
    let mut answer = Vec::new();
    let size = u64::from(u32::from_le_bytes(size));
    to.take(size).read_to_end(&mut answer).ok()?;
    (answer.len() as u64 == size).then_some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_is_answered_and_silence_is_noticed() {
        let (mut a, mut b) = pair().unwrap();
        let other = std::thread::spawn(move || {
            let mut all = [0; 8];
            b.read_exact(&mut all).unwrap();
            b.write_all(&[2, 0, 0, 0, 9, 8]).unwrap();
            all
        });
        assert_eq!(asks(&mut a, b"abc", true), Some(vec![9, 8]));
        assert_eq!(other.join().unwrap(), *b"\x03\0\0\0\x01abc");
        // Nobody is there any more.
        assert_eq!(asks(&mut a, b"abc", true), None);
    }
}

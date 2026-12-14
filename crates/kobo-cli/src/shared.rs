//! One connection to a saved reader on a network, shared by its commands.
//!
//! A login costs a reader's one core about two seconds of key exchange, and
//! most commands are two logins: one to see who answers at the address and
//! one to do the work. Something that asks a reader many things in a row,
//! the window refreshing or a script tapping and looking, spends nearly all
//! of its time signing in.
//!
//! The cable already has the answer, for a reason of its own: see
//! [`crate::cable`]. The commands for one reader share one SSH connection,
//! kept by `ssh` itself for a while after the last of them, and each command
//! is a channel inside it. This is the same arrangement for a reader on a
//! network, offered only where it cannot weaken anything:
//!
//! - Only to a saved reader whose key this computer keeps. The shared
//!   connection is held to that key from its first byte, so whatever answers
//!   through it later is that reader and no other, even if the address has
//!   since been leased to something else.
//! - Only when the reader is answering now. A reader that is asleep is left
//!   to the ordinary login, which says so in the ordinary time.
//! - Never where `ssh` cannot share a connection, which is Windows.
//!
//! A connection kept open can go quiet without closing: a reader that sleeps
//! takes its Wi-Fi down and says nothing. The shared connection therefore
//! asks after the reader every few seconds and ends itself when it gets no
//! answer, and the one caller that depends on an answer, the login that
//! identifies a reader, gives a quiet connection a few seconds and then
//! drops it and signs in afresh.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::Command;

use crate::cable::{self, Sharing};

/// How often the shared connection asks whether the reader is still there,
/// in seconds, and how many silences end it. Shorter than the cable's,
/// because a cable that is pulled says so and Wi-Fi that drops does not.
const ALIVE: (u32, u32) = (5, 2);

/// Where the shared connection to the saved reader at `host` is found, or
/// nothing when no saved reader with a kept key is expected there.
///
/// Named for the reader and for the address both. The same reader at a new
/// address is a new connection, and the same address in another reader's
/// hands never finds the old one.
fn socket_for(host: &str) -> Option<PathBuf> {
    if !cfg!(unix) || cable::is_host(host) {
        return None;
    }
    let serial = crate::reader_keys::pinned_at(host)?;
    Some(cable::socket_named(
        &crate::clip_delivery::config_root(),
        &socket_name(&serial, host),
    ))
}

/// The name of the shared connection to the reader `serial` at `host`.
///
/// The address is folded to a few characters because a socket's whole path
/// has to fit in about a hundred bytes, and an address may be a long name.
fn socket_name(serial: &str, host: &str) -> String {
    let folded = host
        .to_ascii_lowercase()
        .bytes()
        .fold(0x811c_9dc5_u32, |sum, byte| {
            (sum ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
    format!("net-{serial}-{folded:08x}")
}

/// The `ssh` options that make a command for `host` a channel of its shared
/// connection, starting that connection when it is not there.
///
/// Nothing for a host that is not a saved reader with a kept key, and
/// nothing when the shared connection could not be had: the command then
/// signs in by itself, exactly as it did before there was one.
///
/// `keeper` builds the `ssh` command for the shared connection from the
/// options it is given. The caller knows the key and the host key to hold it
/// to, and this module knows nothing about either.
pub fn prepare(host: &str, keeper: impl FnOnce(Vec<String>) -> Command) -> Option<Vec<String>> {
    let socket = socket_for(host)?;
    if !cable::sharing_now(host, &socket) {
        // A reader that does not answer is not waited for twice, once here
        // and once by the command.
        if !answers(host) {
            return None;
        }
        cable::share(host, &socket, || {
            keeper(cable::sharing_options(&socket, Sharing::Keeper, ALIVE))
        });
        if !cable::sharing_now(host, &socket) {
            return None;
        }
    }
    Some(cable::sharing_options(&socket, Sharing::Shared, ALIVE))
}

/// Whether a shared connection to the saved reader at `host` is running.
#[must_use]
pub fn live(host: &str) -> bool {
    socket_for(host).is_some_and(|socket| cable::sharing_now(host, &socket))
}

/// Ends the shared connection to `host`, for when it has stopped answering
/// and the next login should be one of its own.
pub fn drop_connection(host: &str) {
    if let Some(socket) = socket_for(host) {
        cable::stop_sharing(host, &socket);
    }
}

/// Whether anything takes a connection on the SSH port at `host` just now.
fn answers(host: &str) -> bool {
    let Ok(addresses) = (host, crate::connect::SSH_PORT).to_socket_addrs() else {
        return false;
    };
    addresses.into_iter().any(|address| {
        TcpStream::connect_timeout(&address, crate::connect::PROBE_TIMEOUT)
            .map(|stream| {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            })
            .is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_shared_connection_is_named_for_its_reader_and_its_address_both() {
        let here = socket_name("N1", "192.168.1.23");
        assert!(here.starts_with("net-N1-"), "{here}");
        assert_eq!(here, socket_name("N1", "192.168.1.23"));
        assert_ne!(here, socket_name("N1", "192.168.1.24"));
        assert_ne!(here, socket_name("N2", "192.168.1.23"));
        // A name is one host however it is typed.
        assert_eq!(
            socket_name("N1", "Reader.Example"),
            socket_name("N1", "reader.example")
        );
    }

    #[test]
    fn the_name_stays_short_however_long_the_address_is() {
        let long = format!("{}.example", "reader".repeat(40));
        assert_eq!(socket_name("N1", &long).len(), socket_name("N1", "a").len());
    }

    #[test]
    fn a_command_is_a_channel_and_the_keeper_gives_up_a_silent_reader_in_seconds() {
        let socket = Path::new("/Users/someone/.config/kobo/net-N1-0badcafe");
        assert_eq!(
            cable::sharing_options(socket, Sharing::Shared, ALIVE),
            [
                "-o",
                "ControlPath=/Users/someone/.config/kobo/net-N1-0badcafe",
                "-o",
                "ControlMaster=no",
            ]
        );
        let keeper = cable::sharing_options(socket, Sharing::Keeper, ALIVE);
        assert!(keeper.contains(&"ControlMaster=yes".to_owned()));
        assert!(keeper.contains(&"ServerAliveInterval=5".to_owned()));
        assert!(keeper.contains(&"ServerAliveCountMax=2".to_owned()));
        assert_eq!(keeper[keeper.len() - 2..], ["-N", "-f"]);
        // Nothing here sends the connection anywhere but the network.
        assert!(!keeper.iter().any(|word| word.contains("ProxyCommand")));
    }

    #[test]
    fn a_reader_on_the_cable_is_left_to_the_cable() {
        assert!(socket_for("usb-clara-bw").is_none());
    }
}

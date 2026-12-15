//! Finding a device on the network, and installing onto it over Wi-Fi.
//!
//! A Kobo is an awkward thing to reach. It powers Wi-Fi down when it sleeps,
//! it takes a new address from DHCP every time it comes back, and it never
//! says any of that out loud, the symptom is always the same connection
//! timeout. Most of the time lost to this project has been lost to guessing
//! which of those is happening.
//!
//! So the two commands built on this module are deliberately unglamorous.
//! `kobo devices` sweeps the local network and names what it finds, which
//! answers "what is its address now". [`OFFLINE_HELP`] is printed by every
//! command that fails to reach a device, which answers "why can I not reach
//! it". Neither needs an argument, because someone who knew the argument would
//! not be reading either message.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Where an installed Cobalt lives, as an absolute path on the device.
///
/// The archive stores the same location as a relative path so it can be
/// extracted from `/`; this is that path as the device sees it.
pub const INSTALL_DIRECTORY: &str = "/mnt/onboard/.adds/cobalt";

/// The port a device answers on, and the only one this tool ever knocks on.
pub const SSH_PORT: u16 = 22;

/// How long a single address is given to accept a connection during a sweep.
///
/// A device on the same wireless network answers in a few milliseconds. This
/// is far longer than that, because a sleeping radio can take a moment to get
/// a packet out, and short enough that a whole /24 finishes in seconds.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(600);

/// How long the second look at a silent address is given.
///
/// A reader's radio spends its idle time in Wi-Fi power save, where the
/// access point holds a packet until the radio's next scheduled wake. When
/// that hold outlives the first timeout, the kernel does not send the opening
/// packet again for about a second, so the first probe can pass a healthy,
/// awake reader over. The retry has to be long enough to cover that
/// retransmission, and it costs nothing on the empty addresses: those fail
/// fast in the first round and are the only ones retried in bulk.
pub const PROBE_RETRY_TIMEOUT: Duration = Duration::from_millis(2500);

/// How many addresses are probed at once.
///
/// A sweep is entirely waiting, so the limit is file descriptors rather than
/// processors. Sixty-four keeps a /24 to four rounds of the two timeouts
/// above.
pub const PROBE_CONCURRENCY: usize = 64;

/// What to try when a device does not answer.
///
/// Printed verbatim by every command that fails to reach one. The order is the
/// order the causes actually occur in: the radio is off far more often than
/// anything is wrong.
pub const OFFLINE_HELP: &str = "\
The device did not answer. In order of how often each one is the cause:

  1. The reader is asleep, so its Wi-Fi is off. Press the power button, wait
     for the home screen, and try again. Nothing on a Kobo keeps Wi-Fi up
     through sleep by default.
  2. Wi-Fi is off while awake. On the reader: the top bar, then the Wi-Fi
     icon, then join the network. Toggling airplane mode on and back off
     reconnects it faster than anything else when it is being stubborn.
  3. Its address changed. A Kobo takes a new one from DHCP on every
     reconnection, so the address that worked yesterday is often somebody
     else's today. Run 'kobo devices' to find it.
  4. SSH is not running on it. Cobalt does not install an SSH server, but the
     firmware ships one, switched off. Connect the reader by USB and run
     'kobo setup': it enables that server, installs Cobalt, and ejects. The
     server starts at the next restart, so restart the reader afterwards.

Cobalt does not need the reader kept awake: what this computer sends waits
until the reader answers. To reach it without touching it, 'kobo session
--device <ip> --wifi-always-on on' keeps its Wi-Fi on while it is awake, which
costs battery and stays until you turn it off, and 'kobo session --device <ip>
--keep-awake on' stops it sleeping for two minutes.";

/// This computer's own address on the network the reader is on.
///
/// A certificate for Paperterm has to name an address the reader can reach,
/// and "your-computer" is what the pairing screen used to say when nobody had
/// passed --host: an instruction to go and find something the companion
/// already knows.
#[must_use]
pub fn local_address() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let IpAddr::V4(address) = socket.local_addr().ok()?.ip() else {
        return None;
    };
    Some(address.to_string())
}

/// Guesses the /24 this machine is on, as the first three octets.
///
/// Opening a UDP socket and asking it for its own address is the shortest way
/// to learn which interface has a route out, and sends nothing: a connected UDP
/// socket only records the peer. A machine with no route at all has no subnet
/// to sweep, which is itself the answer.
#[must_use]
pub fn local_subnet() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let IpAddr::V4(address) = socket.local_addr().ok()?.ip() else {
        return None;
    };
    let [a, b, c, _] = address.octets();
    Some(format!("{a}.{b}.{c}"))
}

/// True when `subnet` is three dotted decimal octets and nothing else.
///
/// The sweep builds addresses by appending a host part, so anything else here
/// would produce addresses that were never asked for.
#[must_use]
pub fn valid_subnet(subnet: &str) -> bool {
    let mut octets = 0;
    for part in subnet.split('.') {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        if part.parse::<u8>().is_err() {
            return false;
        }
        octets += 1;
    }
    octets == 3
}

/// Every address in `subnet` that accepts a connection on [`SSH_PORT`].
///
/// Only a completed TCP handshake counts, and the connection is dropped
/// immediately without a byte being sent, so this cannot disturb whatever is
/// listening. Addresses are returned in numerical order however the threads
/// happen to finish.
#[must_use]
pub fn sweep(subnet: &str, timeout: Duration) -> Vec<Ipv4Addr> {
    sweep_by(subnet, move |address| answers(address, timeout))
}

/// [`sweep`] with one look at each address and no second.
///
/// The second look is what finds a reader whose radio is dozing, and it is
/// also most of what a sweep costs: every empty address waits it out. A
/// command with somebody waiting on it for a yes or no, where "no" only
/// means the thing is kept for later, would rather be told in two seconds
/// that nothing is plainly awake than in twelve that nothing is there at all.
#[must_use]
pub fn sweep_once(subnet: &str, timeout: Duration) -> Vec<Ipv4Addr> {
    sweep_by(subnet, move |address| attempt(address, timeout).is_ok())
}

fn sweep_by(
    subnet: &str,
    answers: impl Fn(Ipv4Addr) -> bool + Copy + Send + 'static,
) -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    let hosts: Vec<u8> = (1..=254).collect();
    for chunk in hosts.chunks(PROBE_CONCURRENCY) {
        let (sender, receiver) = mpsc::channel();
        let mut workers = Vec::new();
        for host in chunk {
            let Ok(address) = format!("{subnet}.{host}").parse::<Ipv4Addr>() else {
                continue;
            };
            let sender = sender.clone();
            workers.push(thread::spawn(move || {
                if answers(address) {
                    let _ = sender.send(address);
                }
            }));
        }
        drop(sender);
        found.extend(receiver.iter());
        for worker in workers {
            let _ = worker.join();
        }
    }
    found.sort_unstable();
    found
}

/// Which of `hosts` accept a connection on [`SSH_PORT`], all asked at once.
///
/// A saved reader has a handful of addresses and is at one of them at most.
/// Asked one after another, each silent one costs its whole wait; asked
/// together they cost one.
#[must_use]
pub fn knock_all(hosts: &[String], timeout: Duration) -> Vec<String> {
    let workers: Vec<_> = hosts
        .iter()
        .cloned()
        .map(|host| thread::spawn(move || knock(&host, timeout).then_some(host)))
        .collect();
    workers
        .into_iter()
        .filter_map(|worker| worker.join().ok().flatten())
        .collect()
}

/// True when `address` completes a TCP handshake on [`SSH_PORT`] within
/// `timeout`, looking twice at an address that stays silent.
///
/// A refusal comes back in milliseconds and is final: a machine is there with
/// nothing on this port. Silence is not final. A reader whose radio is dozing
/// in power save misses the opening packet, and the second look waits out the
/// kernel's retransmission of it (see [`PROBE_RETRY_TIMEOUT`]). Truly empty
/// addresses stay silent both times; they cost the retry and nothing else.
fn answers(address: Ipv4Addr, timeout: Duration) -> bool {
    match attempt(address, timeout) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
            attempt(address, PROBE_RETRY_TIMEOUT).is_ok()
        }
        Err(_) => false,
    }
}

/// True when the reader at `host` accepts a connection on [`SSH_PORT`].
///
/// The cheapest question there is to ask a reader: a handshake, dropped
/// before a byte is sent. `host` is an address or a name, because a reader
/// on a tailnet is saved under its name there, and a name that does not
/// resolve is a reader that is not answering. For something that asks every
/// half minute for as long as a book is waiting, where a login would be an
/// SSH session every half minute against whatever now holds the address.
#[must_use]
pub fn knock(host: &str, timeout: Duration) -> bool {
    use std::net::ToSocketAddrs as _;
    // A reader on the cable has no port to knock on. Being plugged in is
    // the same answer, and costs less.
    if crate::cable::is_host(host) {
        return crate::cable::serial_of(host)
            .is_some_and(|serial| crate::cable::line_of(&serial).is_some());
    }
    let Ok(mut addresses) = (host, SSH_PORT).to_socket_addrs() else {
        return false;
    };
    addresses.any(|address| {
        let knocked = |timeout| {
            TcpStream::connect_timeout(&address, timeout).map(|stream| {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            })
        };
        match knocked(timeout) {
            Ok(()) => true,
            // Silence may be a radio dozing in power save; see
            // [`PROBE_RETRY_TIMEOUT`].
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                knocked(PROBE_RETRY_TIMEOUT).is_ok()
            }
            Err(_) => false,
        }
    })
}

/// Which of `hosts` accept a connection on [`SSH_PORT`] at the first asking,
/// all asked at once and none asked twice.
///
/// For a caller with somewhere else to go. [`knock`] looks a second time at
/// silence, because for most callers a dozing radio is still the only way
/// to the reader and is worth three seconds. With a cable in, it is not.
#[must_use]
pub fn answering_at_once(hosts: &[String], timeout: Duration) -> Vec<String> {
    use std::net::ToSocketAddrs as _;
    let workers: Vec<_> = hosts
        .iter()
        .cloned()
        .map(|host| {
            thread::spawn(move || {
                let open =
                    (host.as_str(), SSH_PORT)
                        .to_socket_addrs()
                        .is_ok_and(|mut addresses| {
                            addresses.any(|address| {
                                TcpStream::connect_timeout(&address, timeout).is_ok()
                            })
                        });
                open.then_some(host)
            })
        })
        .collect();
    workers
        .into_iter()
        .filter_map(|worker| worker.join().ok().flatten())
        .collect()
}

/// One connection attempt on [`SSH_PORT`], dropped as soon as it completes.
fn attempt(address: Ipv4Addr, timeout: Duration) -> std::io::Result<()> {
    let stream = TcpStream::connect_timeout(&SocketAddr::from((address, SSH_PORT)), timeout)?;
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Ok(())
}

/// A script that prints one `key=value` line per fact identifying a device.
///
/// Reads only. A machine that is not a Kobo prints empty values rather than
/// failing, because the point is to tell them apart, not to refuse one.
#[must_use]
pub fn identity_script() -> String {
    format!(
        "version=$(cat /mnt/onboard/.kobo/version 2>/dev/null || true)\n\
         echo \"serial=${{version%%,*}}\"\n\
         echo \"firmware=$(echo \"$version\" | cut -d, -f3)\"\n\
         echo \"model=$(cat /sys/devices/soc0/machine 2>/dev/null || true)\"\n\
         if [ -d '{INSTALL_DIRECTORY}' ]; then\n\
           echo \"cobalt=$(cat '{INSTALL_DIRECTORY}/VERSION' 2>/dev/null || echo present)\"\n\
         else\n\
           echo 'cobalt='\n\
         fi\n\
         {}\
         exit\n",
        battery_script(POWER_SUPPLIES)
    )
}

/// Where Linux publishes a device's power supplies.
const POWER_SUPPLIES: &str = "/sys/class/power_supply";

/// The lines of [`identity_script`] that read the battery, from `supplies`.
///
/// They are part of the login that reads the serial, so knowing the battery
/// costs no second login and no wait. The battery is the first supply whose
/// `type` says it is one, never a supply known by name: the Clara BW calls
/// its gauge `bd71827_bat` and other firmware calls it `battery`. Every
/// supply that carries a cable is reported too, because the battery's own
/// status lags the cable and says `Full` with nothing plugged in. What the
/// lines print is read by [`Identity::parse`], which decides; the reader's
/// own driver reads the same files by the same rules.
fn battery_script(supplies: &str) -> String {
    format!(
        "battery=\n\
         for supply in '{supplies}'/*; do\n\
           case \"$(cat \"$supply/type\" 2>/dev/null)\" in\n\
             Battery) [ -n \"$battery\" ] || battery=$supply ;;\n\
             USB|USB_*|Mains|Wireless) echo \"cable=$(cat \"$supply/online\" 2>/dev/null)\" ;;\n\
           esac\n\
         done\n\
         if [ -n \"$battery\" ]; then\n\
           echo \"battery=$(cat \"$battery/capacity\" 2>/dev/null)\"\n\
           echo \"battery_status=$(cat \"$battery/status\" 2>/dev/null)\"\n\
         fi\n"
    )
}

/// What a reader's battery said when it was asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Battery {
    /// Charge remaining, 0 to 100.
    pub percent: u8,
    /// Taking power from a cable, which a full battery on one still is.
    pub charging: bool,
}

impl Battery {
    /// "64%", or "64%, charging": the words the window and a terminal use.
    #[must_use]
    pub fn describe(self) -> String {
        if self.charging {
            format!("{}%, charging", self.percent)
        } else {
            format!("{}%", self.percent)
        }
    }

    /// The reading as the window and `--json` are given it.
    #[must_use]
    pub fn json(self) -> serde_json::Value {
        serde_json::json!({ "percent": self.percent, "charging": self.charging })
    }

    /// The battery from what [`battery_script`] printed, or none when the
    /// device reports none or its level cannot be read.
    ///
    /// A level is clamped rather than refused above 100, which some gauges
    /// say while they calibrate. One that is not a number is no reading at
    /// all, never zero, which would read as a reader about to die. Whether
    /// it charges is the cable's answer when any cable supply says it
    /// carries power or every one says it does not, and the battery's own
    /// status when one of them cannot be read or there is none.
    fn from_lines(percent: Option<&str>, status: &str, cables: &[String]) -> Option<Self> {
        let percent = percent?.parse::<i64>().ok()?.clamp(0, 100);
        let cable = if cables.iter().any(|online| online == "1") {
            Some(true)
        } else if !cables.is_empty() && cables.iter().all(|online| online == "0") {
            Some(false)
        } else {
            None
        };
        let charging = cable.unwrap_or_else(|| {
            status.eq_ignore_ascii_case("Charging") || status.eq_ignore_ascii_case("Full")
        });
        Some(Self {
            percent: u8::try_from(percent).unwrap_or(0),
            charging,
        })
    }
}

/// One identified device, as far as a read-only look can tell.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Identity {
    /// Full serial, whose first four characters are the model code.
    pub serial: String,
    /// Firmware version string.
    pub firmware: String,
    /// Installed Cobalt version, empty when nothing is installed.
    pub cobalt: String,
    /// The battery as the same login read it; none when the device does
    /// not report one.
    pub battery: Option<Battery>,
    /// The SSH host key the device proved itself with in the login that
    /// read the rest, as `type base64`. None when the login could not say.
    /// It is what [`crate::reader_keys`] holds a saved reader to.
    pub host_key: Option<String>,
}

impl Identity {
    /// Reads an [`identity_script`] answer.
    ///
    /// Unknown keys are ignored so the script can gain lines without this
    /// having to be changed in step.
    #[must_use]
    pub fn parse(output: &str) -> Self {
        let mut identity = Self::default();
        let mut percent = None;
        let mut status = String::new();
        let mut cables = Vec::new();
        for line in output.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().to_owned();
            match key.trim() {
                "serial" => identity.serial = value,
                "firmware" => identity.firmware = value,
                "cobalt" => identity.cobalt = value,
                "battery" => percent = Some(value),
                "battery_status" => status = value,
                "cable" => cables.push(value),
                _ => {}
            }
        }
        identity.battery = Battery::from_lines(percent.as_deref(), &status, &cables);
        identity
    }

    /// True when this answer's serial is shaped like a Kobo identity, or is
    /// the converted Tolino Shine 5's exact `T302` prefix.
    ///
    /// Kobo serials begin with `N` or `P` and three digits. Any such prefix
    /// passes here, including model codes with no profile, because profile
    /// support is checked separately once the device is matched. The
    /// converted Tolino Shine 5 keeps its `T302` prefix in `.kobo/version`
    /// and is the one non-Kobo shape accepted.
    #[must_use]
    pub fn is_kobo(&self) -> bool {
        kobo_profile::is_matchable_serial(&self.serial)
    }

    /// The four-character model code, which is what a device profile matches.
    #[must_use]
    pub fn model_code(&self) -> &str {
        self.serial.get(..4).unwrap_or_default()
    }

    /// A one-line description for a list of found devices.
    #[must_use]
    pub fn summary(&self) -> String {
        let firmware = if self.firmware.is_empty() {
            "unknown firmware".to_owned()
        } else {
            format!("firmware {}", self.firmware)
        };
        let cobalt = if self.cobalt.is_empty() {
            "Cobalt not installed".to_owned()
        } else {
            format!("Cobalt {}", self.cobalt.trim())
        };
        format!("{} · {firmware} · {cobalt}", self.model_code())
    }
}

/// A script that installs an uploaded archive into place, without a reboot.
///
/// The archive is written to `/tmp`, checked against the checksum of the bytes
/// this machine sent, checked again by gzip, and only then extracted. Every
/// path it contains is listed first and the extraction is refused outright if
/// any of them fall outside [`INSTALL_DIRECTORY`], the same rule the packager
/// applies when building, applied again on the device, because this one runs
/// as root.
///
/// A running panel session is refused rather than worked around: the files
/// being replaced are the ones it is executing.
#[must_use]
pub fn install_script(encoded_archive: &str, checksum: &str) -> String {
    let root = INSTALL_DIRECTORY.trim_start_matches('/');
    format!(
        "set -eu\n\
         umask 022\n\
         archive=/tmp/kobo-deploy.tgz\n\
         listing=/tmp/kobo-deploy.list\n\
         cleanup() {{ rm -f \"$archive\" \"$listing\"; }}\n\
         trap cleanup EXIT HUP INT TERM\n\
         if [ -n \"$(ps | grep '[k]obod' || true)\" ]; then\n\
           echo 'a Cobalt session is running on the device; exit it first' >&2\n\
           exit 1\n\
         fi\n\
         base64 -d > \"$archive\" <<'KOBO_PACKAGE_BASE64'\n\
         {encoded_archive}\n\
         KOBO_PACKAGE_BASE64\n\
         set -- $(sha256sum \"$archive\")\n\
         if [ \"$1\" != '{checksum}' ]; then\n\
           echo 'uploaded package checksum does not match' >&2\n\
           exit 1\n\
         fi\n\
         gzip -t \"$archive\"\n\
         tar ztf \"$archive\" > \"$listing\"\n\
         while IFS= read -r path; do\n\
           case \"$path\" in\n\
             /*|../*|*/../*|*/..|./*|*/./*|*/.|*//*) echo \"unsafe package path: $path\" >&2; exit 1 ;;\n\
             {root}/*) ;;\n\
             mnt/|mnt/onboard/|mnt/onboard/.adds/|{root}/) ;;\n\
             *) echo \"package would write outside {INSTALL_DIRECTORY}: $path\" >&2; exit 1 ;;\n\
           esac\n\
         done < \"$listing\"\n\
         tar zxf \"$archive\" -C /\n\
         sync\n\
         echo \"installed=$(cat '{INSTALL_DIRECTORY}/VERSION' 2>/dev/null || echo unknown)\"\n\
         echo \"binaries=$(ls '{INSTALL_DIRECTORY}/bin' | wc -l)\"\n\
         exit\n"
    )
}

#[cfg(test)]
mod tests {
    use super::{
        install_script, valid_subnet, Battery, Identity, INSTALL_DIRECTORY, OFFLINE_HELP,
        PROBE_CONCURRENCY,
    };

    #[test]
    fn a_subnet_is_three_octets_and_nothing_else() {
        assert!(valid_subnet("192.168.1"));
        assert!(valid_subnet("10.0.0"));
        assert!(
            !valid_subnet("192.168.1.10"),
            "that is a host, not a subnet"
        );
        assert!(!valid_subnet("192.168"));
        assert!(!valid_subnet("192.168.300"));
        assert!(!valid_subnet("192.168.one"));
        assert!(!valid_subnet(""));
        assert!(!valid_subnet("192.168.1;reboot"));
    }

    #[test]
    fn an_identity_answer_is_read_key_by_key() {
        let identity = Identity::parse(
            "serial=N365410043013\nfirmware=4.45.23697\nmodel=\ncobalt=0.1.0\nnoise\n",
        );
        assert_eq!(identity.serial, "N365410043013");
        assert_eq!(identity.model_code(), "N365");
        assert_eq!(identity.firmware, "4.45.23697");
        assert!(identity.is_kobo());
        assert!(identity.summary().contains("Cobalt 0.1.0"));
    }

    #[test]
    fn a_p_prefixed_reader_is_recognised_over_the_network() {
        let identity =
            Identity::parse("serial=P365410043013\nfirmware=4.45.23697\nmodel=\ncobalt=\n");
        assert!(identity.is_kobo());
        assert_eq!(identity.model_code(), "P365");
    }

    #[test]
    fn only_the_reviewed_tolino_prefix_is_recognised_over_the_network() {
        let tolino = Identity::parse("serial=T302000000000\nfirmware=4.45.23697\n");
        assert!(tolino.is_kobo());
        assert_eq!(tolino.model_code(), "T302");
        let other = Identity::parse("serial=T303000000000\nfirmware=4.45.23697\n");
        assert!(!other.is_kobo());
    }

    #[test]
    fn a_machine_that_is_not_a_reader_is_not_reported_as_one() {
        let identity = Identity::parse("serial=\nfirmware=\ncobalt=\n");
        assert!(!identity.is_kobo());
        assert!(identity.summary().contains("Cobalt not installed"));
    }

    /// The whole point of the command is to be readable by somebody who has
    /// just been told nothing answered, so the four causes have to be in it.
    #[test]
    fn the_offline_help_names_every_cause_in_order() {
        let sleep = OFFLINE_HELP.find("asleep").expect("sleep is first");
        let wifi = OFFLINE_HELP.find("airplane mode").expect("wifi is second");
        let address = OFFLINE_HELP.find("kobo devices").expect("address is third");
        let ssh = OFFLINE_HELP.find("kobo setup").expect("ssh is last");
        assert!(sleep < wifi && wifi < address && address < ssh);
    }

    #[test]
    fn the_install_script_refuses_a_path_outside_the_install_directory() {
        let script = install_script("QQ==", "abc");
        assert!(script.contains("mnt/onboard/.adds/cobalt/*)"));
        assert!(script.contains(&format!("would write outside {INSTALL_DIRECTORY}")));
    }

    /// Overwriting the binaries a running session is executing is the one way
    /// this command could leave a device in a state a reboot has to fix.
    #[test]
    fn the_install_script_refuses_while_a_session_is_running() {
        let script = install_script("QQ==", "abc");
        let refusal = script
            .find("a Cobalt session is running")
            .expect("refuses a running session");
        let extract = script.find("tar zxf").expect("extracts");
        assert!(refusal < extract, "the check has to come first");
    }

    #[test]
    fn the_install_script_verifies_before_it_extracts() {
        let script = install_script("QQ==", "deadbeef");
        let checksum = script.find("sha256sum").expect("checksums");
        let gzip = script.find("gzip -t").expect("tests the archive");
        let extract = script.find("tar zxf").expect("extracts");
        assert!(checksum < gzip && gzip < extract);
    }

    #[test]
    fn a_sweep_round_is_bounded() {
        const { assert!(PROBE_CONCURRENCY > 0 && PROBE_CONCURRENCY <= 128) };
    }

    fn battery_of(answer: &str) -> Option<Battery> {
        Identity::parse(&format!("serial=N365410043013\n{answer}")).battery
    }

    #[test]
    fn the_battery_is_read_in_the_same_answer_as_the_serial() {
        // What the owner's Clara BW answers: its gauge, and a mains supply
        // with nothing plugged in.
        assert_eq!(
            battery_of("cable=0\nbattery=20\nbattery_status=Discharging\n"),
            Some(Battery {
                percent: 20,
                charging: false
            })
        );
        assert_eq!(
            battery_of("battery=64\nbattery_status=Charging\n"),
            Some(Battery {
                percent: 64,
                charging: true
            })
        );
    }

    #[test]
    fn a_full_battery_charges_only_while_a_cable_carries_power() {
        let full = "battery=100\nbattery_status=Full\n";
        assert!(!battery_of(&format!("cable=0\n{full}")).unwrap().charging);
        assert!(
            battery_of(&format!("cable=0\ncable=1\n{full}"))
                .unwrap()
                .charging
        );
        // A cable supply that cannot be read may be the live one, so the
        // battery's own word stands.
        assert!(
            battery_of(&format!("cable=0\ncable=\n{full}"))
                .unwrap()
                .charging
        );
        assert!(battery_of(full).unwrap().charging);
    }

    #[test]
    fn a_reader_with_no_battery_or_an_unreadable_level_reports_none_rather_than_zero() {
        assert_eq!(battery_of(""), None);
        assert_eq!(battery_of("cable=1\n"), None);
        assert_eq!(battery_of("battery=\nbattery_status=Discharging\n"), None);
        assert_eq!(battery_of("battery=N/A\n"), None);
        assert_eq!(
            battery_of("battery=101\nbattery_status=Charging\n").map(|b| b.percent),
            Some(100)
        );
        assert_eq!(
            Identity::parse("serial=\nfirmware=\ncobalt=\n").battery,
            None
        );
    }

    #[test]
    fn a_battery_is_described_in_the_words_the_window_uses() {
        let low = Battery {
            percent: 7,
            charging: false,
        };
        assert_eq!(low.describe(), "7%");
        assert_eq!(
            Battery {
                percent: 64,
                charging: true
            }
            .describe(),
            "64%, charging"
        );
        assert_eq!(
            low.json(),
            serde_json::json!({"percent": 7, "charging": false})
        );
    }

    /// The lines the reader runs, run here by the system shell against
    /// supplies laid out the way two kinds of reader lay them out.
    #[cfg(unix)]
    #[test]
    fn the_battery_lines_find_the_gauge_by_its_type_and_not_its_name() {
        use std::fs;
        use std::path::Path;
        let supply = |root: &Path, name: &str, kind: &str, files: &[(&str, &str)]| {
            let path = root.join(name);
            fs::create_dir_all(&path).expect("a supply");
            fs::write(path.join("type"), format!("{kind}\n")).expect("a type");
            for (file, value) in files {
                fs::write(path.join(file), format!("{value}\n")).expect("a file");
            }
        };
        let run = |root: &Path| {
            let output = std::process::Command::new("sh")
                .arg("-c")
                .arg(super::battery_script(&root.display().to_string()))
                .output()
                .expect("sh runs");
            Identity::parse(&String::from_utf8_lossy(&output.stdout)).battery
        };
        let base = std::env::temp_dir().join(format!("kobo-battery-lines-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        let clara = base.join("clara");
        supply(&clara, "bd71827_ac", "Mains", &[("online", "0")]);
        supply(
            &clara,
            "bd71827_bat",
            "Battery",
            &[("capacity", "20"), ("status", "Discharging")],
        );
        assert_eq!(
            run(&clara),
            Some(Battery {
                percent: 20,
                charging: false
            })
        );

        let other = base.join("other");
        supply(&other, "usb", "USB", &[("online", "1")]);
        supply(
            &other,
            "battery",
            "Battery",
            &[("capacity", "87"), ("status", "Not charging")],
        );
        assert_eq!(
            run(&other),
            Some(Battery {
                percent: 87,
                charging: true
            })
        );

        let none = base.join("none");
        supply(&none, "ac", "Mains", &[("online", "1")]);
        assert_eq!(run(&none), None);
        assert_eq!(run(&base.join("missing")), None);
        // The whole identity script, battery lines and all, still runs to
        // its end on a machine with none of a reader's files.
        let whole = std::process::Command::new("sh")
            .arg("-c")
            .arg(super::identity_script())
            .output()
            .expect("sh runs");
        assert!(whole.status.success(), "{whole:?}");
        assert!(String::from_utf8_lossy(&whole.stdout).contains("cobalt="));
        let _ = fs::remove_dir_all(&base);
    }
}

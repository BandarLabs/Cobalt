//! Kobo's MT8113 `f_hid` ignores `report_desc` and binds a dummy HID interface.
//! Use `FunctionFS` for the control endpoint and one interrupt IN endpoint.
use super::{fs, io, polled, thread, Duration, Mutex, Path, PathBuf, Read, Write};
use std::process::Command;
use std::sync::mpsc;

// Boot keyboard, one modifier byte, one reserved byte and six key usages.
// The output report is the host's five keyboard LEDs and three padding bits.
const KEYBOARD: &[u8] = &[
    0x05, 1, 0x09, 6, 0xa1, 1, 0x05, 7, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 8,
    0x81, 2, 0x95, 1, 0x75, 8, 0x81, 1, 0x95, 5, 0x75, 1, 0x05, 8, 0x19, 1, 0x29, 5, 0x91, 2, 0x95,
    1, 0x75, 3, 0x91, 1, 0x95, 6, 0x75, 8, 0x15, 0, 0x25, 0x65, 0x05, 7, 0x19, 0, 0x29, 0x65, 0x81,
    0, 0xc0,
];

const HID_DESCRIPTOR: [u8; 9] = [9, 0x21, 0x11, 1, 0, 1, 0x22, 63, 0];

fn descriptors() -> Vec<u8> {
    // FunctionFS v2. One boot keyboard, three descriptors per speed.
    let mut bytes: Vec<_> = [3u32, 70, 3, 3, 3]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    for interval in [8, 7] {
        bytes.extend([9, 4, 0, 0, 1, 3, 1, 1, 0]);
        bytes.extend(HID_DESCRIPTOR);
        bytes.extend([7, 5, 0x81, 3, 8, 0, interval]);
    }
    bytes
}

#[derive(Default)]
struct Control {
    idle: u8,
    boot: bool,
}
impl Control {
    fn setup(&mut self, port: &mut fs::File, event: &[u8; 12]) -> io::Result<usize> {
        let len = usize::from(u16::from_le_bytes([event[6], event[7]]));
        let answer: &[u8] = match (event[0], event[1], event[3]) {
            (0x81, 6, 0x22) => KEYBOARD,
            (0x81, 6, 0x21) => &HID_DESCRIPTOR,
            (0xa1, 1, 1) => &[0; 8], // No key is held between taps.
            (0xa1, 1, 2) => &[0],
            (0xa1, 2, _) => &[self.idle],
            (0xa1, 3, _) => &[u8::from(!self.boot)],
            (0x21, 9, 2) if len == 1 => return port.read(&mut [0]), // LEDs
            (0x21, 10, rate) if len == 0 => {
                self.idle = rate;
                return port.read(&mut []);
            }
            (0x21, 11, 0) if len == 0 && event[2] <= 1 => {
                self.boot = event[2] == 0;
                return port.read(&mut []);
            }
            // FunctionFS stalls a setup request on a transfer in the wrong direction.
            (kind, _, _) if kind & 0x80 != 0 => return port.read(&mut [0]),
            _ => return port.write(&[0]),
        };
        port.write(&answer[..answer.len().min(len)])
    }
}

fn run(mut ep: fs::File, quit: &mpsc::Receiver<()>) {
    let mut ctrl = Control::default();
    let mut event = [0; 12];
    while matches!(quit.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        if polled(&ep, libc::POLLIN, Duration::from_millis(250)) == 0 {
            continue;
        }
        match ep.read_exact(&mut event) {
            Ok(()) if event[8] == 4 => {
                let _ = ctrl.setup(&mut ep, &event);
            }
            Ok(()) if event[8] == 2 => ctrl = Control::default(),
            Ok(()) => (),
            Err(_) => break,
        }
    }
}

struct Endpoint {
    folder: PathBuf,
    quit: mpsc::Sender<()>,
    worker: thread::JoinHandle<()>,
}
static ACTIVE: Mutex<Option<Endpoint>> = Mutex::new(None);

fn unmount(folder: &Path) {
    let _ = Command::new("/bin/umount").arg("-l").arg(folder).status();
    let _ = fs::remove_dir(folder);
}

pub(super) fn start() -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut active = ACTIVE
        .lock()
        .map_err(|_| io::Error::other("keyboard busy"))?;
    if active.is_some() {
        return Ok(());
    }
    let folder = PathBuf::from(format!("/tmp/cobalt-keys-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&folder)?;
    let mounted = Command::new("/bin/mount")
        .args(["-t", "functionfs", "cobalt-keys"])
        .arg(&folder)
        .status();
    if !mounted.is_ok_and(|status| status.success()) {
        let _ = fs::remove_dir(folder);
        return Err(io::Error::other("cannot mount FunctionFS"));
    }
    let (quit, stop) = mpsc::channel();
    let ready = || {
        let mut ep = fs::File::options()
            .read(true)
            .write(true)
            .open(folder.join("ep0"))?;
        ep.write_all(&descriptors())?;
        ep.write_all(&[2, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
        thread::Builder::new()
            .name("keyboard-usb".into())
            .spawn(move || run(ep, &stop))
    };
    match ready() {
        Ok(worker) => {
            *active = Some(Endpoint {
                folder,
                quit,
                worker,
            });
            Ok(())
        }
        Err(error) => {
            unmount(&folder);
            Err(error)
        }
    }
}

pub(super) fn stop() {
    if let Ok(mut active) = ACTIVE.lock() {
        if let Some(endpoint) = active.take() {
            drop(endpoint.quit);
            let _ = endpoint.worker.join();
            unmount(&endpoint.folder);
        }
    }
}

pub(super) fn open() -> io::Result<fs::File> {
    let active = ACTIVE
        .lock()
        .map_err(|_| io::Error::other("keyboard busy"))?;
    let endpoint = active.as_ref().ok_or(io::ErrorKind::NotConnected)?;
    fs::File::options()
        .write(true)
        .open(endpoint.folder.join("ep1"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_speeds_advertise_the_boot_keyboard_and_its_full_report() {
        let d = descriptors();
        assert_eq!(usize::from(HID_DESCRIPTOR[7]), KEYBOARD.len());
        assert_eq!(d.len(), usize::from(d[4]));
        for speed in d[20..].chunks_exact(25) {
            assert_eq!(&speed[5..8], &[3, 1, 1]);
            assert_eq!(&speed[9..18], &HID_DESCRIPTOR);
            assert_eq!(&speed[18..24], &[7, 5, 0x81, 3, 8, 0]);
        }
    }
}

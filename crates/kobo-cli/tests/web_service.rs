//! Exercise the same binary a user opens, without a device or login changes.
use std::{fs, path::PathBuf, process::Command};

struct Home(PathBuf);

impl Home {
    fn run(&self, arguments: &[&str]) -> String {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kobo"));
        command
            .env("KOBO_CONFIG_DIR", &self.0)
            .env("KOBO_SIDEKICK_CONFIG_DIR", self.0.join("sidekick"))
            .arg("daemon")
            .args(arguments);
        // A daemon that inherits either output pipe keeps output() waiting
        // for EOF until the daemon stops, even after the launcher exits.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(command.output());
        });
        let result = rx
            .recv_timeout(std::time::Duration::from_secs(40))
            .expect("daemon command did not close its output pipes")
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    }

    fn open(&self) -> String {
        self.run(&["open", "--no-open"])
            .split_whitespace()
            .find(|word| word.starts_with("http://127.0.0.1:"))
            .unwrap()
            .to_owned()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = Command::new(env!("CARGO_BIN_EXE_kobo"))
            .env("KOBO_CONFIG_DIR", &self.0)
            .args(["daemon", "stop"])
            .output();
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn simultaneous_windows_share_a_service_and_stopping_twice_is_safe() {
    let root = std::env::temp_dir().join(format!("cobalt-web-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let home = Home(root);
    assert!(home.run(&["status"]).contains("stopped"));
    let (first, second) = std::thread::scope(|scope| {
        let one = scope.spawn(|| home.open());
        let two = home.open();
        (one.join().unwrap(), two)
    });
    assert_ne!(first, second);
    assert_eq!(first.split('?').next(), second.split('?').next());
    assert_eq!(home.run(&["status"]), home.run(&["start"]));
    std::thread::scope(|scope| {
        let one = scope.spawn(|| home.run(&["stop"]));
        assert!(home.run(&["stop"]).contains("stopped"));
        assert!(one.join().unwrap().contains("stopped"));
    });
    assert!(home.run(&["status"]).contains("stopped"));
    assert!(home.run(&["start"]).contains("running"));
}

//! Carries the reader-side doctor inside a released `kobo`.
//!
//! `kobo doctor --reader`, `shot --reader`, `record` and `touch-probe` upload a
//! small ARM program, `kobo-doctor`, to the reader and run it there. A
//! development build makes that program on the spot from its own workspace.
//! A released `kobo` runs on a computer with no Rust toolchain and no Cobalt
//! checkout, so it cannot, and the release does not ship the program anywhere
//! else: the host archive's file list is fixed by every installed updater, and
//! the device package deliberately leaves development tools out.
//!
//! So the release cross-compiles the doctor from the same commit and names it
//! in `KOBO_BUNDLED_DOCTOR`, and this script hands its bytes to the binary.
//! Without the variable the bundle is empty and the CLI builds from the
//! workspace as it always has.

use std::{env, fs, path::PathBuf};

const VARIABLE: &str = "KOBO_BUNDLED_DOCTOR";

fn main() {
    println!("cargo:rerun-if-env-changed={VARIABLE}");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"))
        .join("bundled-kobo-doctor");
    let bytes = match env::var_os(VARIABLE) {
        Some(path) if !path.is_empty() => {
            let path = PathBuf::from(path);
            println!("cargo:rerun-if-changed={}", path.display());
            let bytes = fs::read(&path)
                .unwrap_or_else(|error| panic!("{VARIABLE}={}: {error}", path.display()));
            // A cheap check that the release was handed the right file. The
            // CLI checks the whole header again before it uploads anything.
            let arm_elf32 = bytes.len() > 20
                && bytes.starts_with(b"\x7fELF")
                && bytes[4] == 1
                && bytes[5] == 1
                && u16::from_le_bytes([bytes[18], bytes[19]]) == 40;
            assert!(
                arm_elf32,
                "{VARIABLE}={} is not a 32-bit little-endian ARM ELF binary",
                path.display()
            );
            bytes
        }
        _ => Vec::new(),
    };
    fs::write(&output, bytes).unwrap_or_else(|error| panic!("write {}: {error}", output.display()));
}

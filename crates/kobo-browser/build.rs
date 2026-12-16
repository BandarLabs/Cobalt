fn main() {
    // The independent verification build enables this cfg through Kani.
    println!("cargo::rustc-check-cfg=cfg(kani)");
    println!("cargo::rerun-if-changed=build.rs");
}

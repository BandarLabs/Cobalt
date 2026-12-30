use std::{env, path::PathBuf, process::Command};

fn main() {
    let src = PathBuf::from("../../third_party/stockfish/src");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed={}", src.display());
    println!("cargo:rerun-if-changed=generate.cpp");
    println!("cargo:rerun-if-changed=bridge.cpp");

    // Do the expensive KPK solve and magic-number search on the build host.
    // Both builds deliberately use Stockfish's 32-bit indexing.
    let compiler = cc::Build::new()
        .cpp(true)
        .target(&env::var("HOST").unwrap())
        .get_compiler();
    let generator = out.join(format!("tables{}", env::consts::EXE_SUFFIX));
    let mut command = compiler.to_command();
    if compiler.is_like_msvc() {
        command
            .args(["/O2", "/EHsc", "/std:c++14"])
            .arg(format!("/Fe:{}", generator.display()))
            .arg(format!("/Fo:{}/", out.display()));
    } else {
        command.args(["-O2", "-std=c++14", "-o"]).arg(&generator);
    }
    assert!(command.arg("generate.cpp").status().unwrap().success());
    assert!(Command::new(generator)
        .current_dir(&out)
        .status()
        .unwrap()
        .success());

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++14")
        .warnings(false)
        .opt_level(3)
        .include(&src)
        .include(out)
        .define("COBALT_EMBEDDED", None)
        .define("COBALT_32BIT_TABLES", None)
        .define("NDEBUG", None)
        .file("bridge.cpp");
    for unit in [
        "bitbase",
        "bitboard",
        "endgame",
        "evaluate",
        "material",
        "misc",
        "movegen",
        "movepick",
        "pawns",
        "position",
        "psqt",
        "search",
        "thread",
        "timeman",
        "tt",
        "uci",
        "ucioption",
        "syzygy/tbprobe",
    ] {
        build.file(src.join(format!("{unit}.cpp")));
    }
    if env::var("TARGET").unwrap() == "armv7-unknown-linux-musleabihf" {
        // rust-lld doesn't know the cross-compiler's static C++ library paths.
        if env::var_os("CXX_armv7_unknown_linux_musleabihf").is_none() {
            build.compiler("armv7-unknown-linux-musleabihf-g++");
        }
        build
            .cpp_link_stdlib(None)
            .flag("-Wno-psabi")
            .flag("-march=armv7-a")
            .flag("-mfpu=vfpv3-d16")
            .flag("-mfloat-abi=hard");
        build.compile("stockfish");
        for lib in ["stdc++", "gcc_eh", "gcc", "atomic"] {
            let path = build
                .get_compiler()
                .to_command()
                .arg(format!("-print-file-name=lib{lib}.a"))
                .output()
                .unwrap();
            let path = PathBuf::from(String::from_utf8(path.stdout).unwrap().trim());
            assert!(path.is_file(), "Missing static ARM musl lib{lib}.a");
            println!(
                "cargo:rustc-link-search=native={}",
                path.parent().unwrap().display()
            );
            println!("cargo:rustc-link-lib=static={lib}");
        }
    } else {
        build.compile("stockfish");
    }
}

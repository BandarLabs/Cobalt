# Stockfish 10 for Cobalt

This directory contains the engine from [Stockfish 10](https://github.com/official-stockfish/Stockfish/tree/b4c239b625285307c5871f1104dc3fb80aa6d5d2), tag `sf_10`.
Copyright 2004–2019 the [Stockfish contributors](AUTHORS). The source files
retain the individual copyright notices. The engine and its modifications
are free software under the [GNU GPL version 3 or later](../../licenses/LICENSE-Stockfish.txt),
without warranty. Cobalt remains under the [GNU AGPL version 3](../../LICENSE).
Section 13 of each licence permits this combination.

## Changes made on 16 December 2026

Cobalt omits the standalone main program, benchmark and Makefile. The adapter
in [kobo-stockfish](../../crates/kobo-stockfish) replaces the UCI command loop
and worker threads with one synchronous search. It suppresses console output,
limits the hash to 1 MiB, reduces the pawn and material caches and releases
the search context after every move. The host generates the king-and-pawn
endgame table and sliding-piece magic numbers from the original algorithms
at build time. Both builds use 32-bit indexing. No external data is required.

## Corresponding source

In the Store build, open **Play the computer → Licences and source** and
scan the code. Download the linked revision with **Code → Download ZIP**.
It includes the engine, modifications, application, dependency lockfile,
build scripts and both licences. The executable also prints the notices,
authors and licence texts with `--licenses`.

Build the full checkout with the pinned Rust toolchain, a host C++14 compiler
and an ARMv7 hard-float **musl** C++ toolchain with static libstdc++, libgcc
and libatomic. See [the CI toolchain setup](../../.github/actions/stockfish-cxx/action.yml)
for Linux. On macOS the Homebrew armv7-unknown-linux-musleabihf toolchain
includes g++. Set `CXX_armv7_unknown_linux_musleabihf` if the cross compiler
is not named `armv7-unknown-linux-musleabihf-g++`. From the repository root run

```sh
cargo test --locked -p kobo-stockfish -p kobo-lichess
cargo build --locked --release --target armv7-unknown-linux-musleabihf -p kobo-lichess
```

Distributors must retain the notices and licences and provide the complete
corresponding source for their build. A link to upstream Stockfish alone
does not include the changes made here.

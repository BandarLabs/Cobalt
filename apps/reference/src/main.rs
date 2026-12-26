//! Reference: libraries and manuals, read without a network.
//!
//! The computer turns a Kiwix ZIM file or a folder of built documentation into
//! a pack, and the pack is read here a slice at a time. Everything but the
//! words below is in `kobo-library-host`.

use kobo_library_host::pack::Kind;
use kobo_library_host::reader::{App, Sample, Way, Words};
use std::process::ExitCode;

/// Fifty-one articles about knots. `make/library.py` says where from and how.
const KNOTS: Sample = Sample {
    bytes: include_bytes!("../sample/knots.pack"),
    title: "Knots",
    kind: Kind::Library,
    line: "Library of 51 articles from Wikipedia, as text",
};

/// This platform's own manual for people who write apps, from `SDK.md`.
const SDK: Sample = Sample {
    bytes: include_bytes!("../sample/sdk.manual"),
    title: "The Kobo application SDK",
    kind: Kind::Manual,
    line: "Manual for writing an app for this reader",
};

const WORDS: Words = Words {
    id: "reference",
    name: "Reference",
    ways: &[
        Way {
            words:
                "For a library, download a ZIM file from library.kiwix.org on your computer and \
                    send it:",
            command: "kobo send FILE --to reference",
        },
        Way {
            words: "For a manual, build it as HTML with mdBook, Sphinx or a tool like them and \
                    send its folder:",
            command: "kobo send FOLDER --to reference",
        },
    ],
    another: Way {
        words: "From your computer, send a ZIM file or a folder of HTML pages:",
        command: "kobo send FILE --to reference",
    },
    samples: &[KNOTS, SDK],
};

fn main() -> ExitCode {
    match kobo_sdk::run(WORDS.id, App::new(&WORDS)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-reference: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;

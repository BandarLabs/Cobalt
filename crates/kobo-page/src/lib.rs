//! A web page whose scripts run.
//!
//! [`LivePage`] is what a program uses: it is given the page's address, its
//! HTML and a way to fetch more, runs the scripts, and says what the document
//! looks like after. Everything a script sees is described by the tables in the
//! other modules, one [`idl::Interface`] for each interface of the standards.
//!
//! See [`LivePage::paint_window`] to render into a buffer without a shell.
//!
//! [`page::Page`] holds the state and lives inside the engine, where native
//! functions reach it with [`page::page`].

pub mod abort;
mod across;
pub mod ahead;
mod allow;
pub mod aloud;
pub mod ask;
#[cfg(test)]
mod asked_tests;
pub mod asker;
#[cfg(feature = "sound")]
pub mod audio;
pub mod blob;
pub mod boxes;
pub mod budget;
pub mod calm;
pub mod caret_at;
mod cased;
pub mod changes;
pub mod charset;
mod clearing;
pub mod clipboard;
pub mod cloning;
pub mod commands;
pub mod console;
pub mod control;
#[cfg(test)]
mod control_tests;
pub mod conv;
mod cookie_store;
pub mod cookies;
pub mod csp;
pub mod css;
pub mod custom;
mod cut;
#[cfg(test)]
mod cut_tests;
#[cfg(test)]
mod deep_tests;
pub mod digest;
pub mod document;
mod document_policy;
#[cfg(test)]
mod dom_tests;
pub mod driven;
#[cfg(test)]
mod driven_tests;
pub mod editing;
pub mod element;
#[cfg(test)]
mod element_tests;
mod embedding;
pub mod encoding;
pub mod error;
pub mod event;
pub mod fetch;
pub mod field;
mod files;
pub mod fill;
pub mod film;
mod finding;
pub mod first;
pub mod flow;
pub mod focus;
pub mod forms;
#[cfg(test)]
mod frame_tests;
mod geolocation;
#[cfg(test)]
mod glide_tests;
pub mod handler;
pub mod held;
pub mod highlights;
pub mod html;
pub mod idb;
pub mod idl;
pub mod idna;
pub mod import_map;
pub mod internals;
pub mod intersection;
mod isolation;
pub mod keeping;
mod kept;
mod keys;
pub mod kinds;
pub mod layout;
#[cfg(test)]
mod layout_tests;
pub mod lists;
pub mod live;
pub mod location;
#[cfg(feature = "locked")]
pub mod locked;
mod locks;
#[cfg(test)]
mod marker_tests;
pub mod memo;
mod mending;
pub mod messaging;
pub mod misc;
pub mod modules;
mod mouse;
#[cfg(test)]
mod mouse_tests;
mod navigation;
pub mod net;
pub mod node;
mod notifications;
pub mod observable;
pub mod observer;
#[cfg(feature = "offline")]
pub mod offline;
pub mod origin;
pub mod page;
pub mod pairs;
pub mod pan;
pub mod parsing;
mod passing;
mod patches;
pub mod performance;
mod permissions;
pub mod quads;
pub mod range;
pub mod reader;
pub mod rect;
pub mod reflect;
pub mod reporting;
pub mod resize;
#[cfg(test)]
mod rest_tests;
pub mod safe;
pub mod sanitizer;
pub mod scene;
pub mod scheduler;
pub mod script;
pub mod select;
#[cfg(test)]
mod select_tests;
pub mod selected;
pub mod selection;
pub mod shadow;
pub mod shell;
pub mod snapshot;
pub mod sockets;
pub mod sound;
pub mod speculation;
pub mod storage;
#[cfg(feature = "streams")]
pub mod stream;
#[cfg(not(feature = "streams"))]
#[path = "stream/none.rs"]
mod stream;
pub mod streaming;
pub mod streams;
pub mod suffixes;
pub mod task;
pub mod timelines;
pub mod tokens;
pub mod transfer;
pub mod traversal;
mod trusted;
pub mod typing;
pub mod ui;
pub mod uncovered;
pub mod undo;
pub mod url;
pub mod url_class;
mod url_pattern;
#[cfg(test)]
mod use_tests;
#[cfg(test)]
mod view_tests;
pub mod viewport;
#[cfg(all(feature = "wasm-memory", not(feature = "wasm")))]
mod wasm_memory;
pub mod window;
pub mod windows;
pub mod workers;
pub mod xhr;
pub mod xpath;

pub use kobo_dom::Text;
pub use live::{Cut, LivePage, Loading, Options, Status};
pub mod animation;
pub mod canvas;
pub mod choice;
mod closing;
pub mod color;
pub mod cues;
pub mod dates;
pub mod dialog;
pub mod fonts;
pub mod frame;
pub mod geometry;
pub mod global;
pub mod image;
pub mod legacy;
pub mod links;
mod listed;
pub mod maps;
pub mod matrix;
pub mod media;
pub mod media_session;
pub mod named;
pub mod names;
pub mod number;
pub mod picker;
pub mod picture_size;
pub mod pointer_lock;
pub mod popover;
mod preload;
pub mod refresh;
pub mod render;
pub mod rendered;
pub mod rest;
pub mod reveal;
pub mod srcset;
mod structured;
pub mod submit;
pub mod svg;
pub mod tables;
pub mod tracks;
pub mod validity;
pub mod value_range;
#[cfg(feature = "wasm")]
mod wasm;
#[cfg(feature = "gl")]
pub mod webgl;
pub mod whole;
#[cfg(test)]
mod whole_tests;

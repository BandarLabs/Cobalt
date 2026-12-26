//! Files sent from the computer with `kobo send`, read one at a time.
//!
//! Recipes are only gathered here. The sent files stay on the reader until
//! the app has saved its own copy of what was in them and read it back.

use crate::recipe::{Recipe, MOST_RECIPES};
use crate::{cooklang, paprika, webpage};
use kobo_doc::zip::Archive;
use kobo_inbox::Sent;
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, StoreError, StoreResult};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Matches `max_kb` in the manifest.
const MAX_FILE: usize = 32 * 1024 * 1024;
/// How long to read out of an archive before letting a tap through.
const TURN: Duration = Duration::from_millis(60);

/// An archive of recipes, partly read.
struct Unpacking {
    bytes: Vec<u8>,
    names: Vec<String>,
    /// How many of the names have been read.
    at: usize,
    found: usize,
    unreadable: usize,
}

enum Phase {
    Idle,
    Listing(ShelfDownload),
    Fetching(Sent, ShelfDownload),
    Reading(Sent, Unpacking),
}

/// What was in the files.
#[derive(Default)]
pub struct Haul {
    pub recipes: Vec<Recipe>,
    /// The files these recipes came from, to be deleted once they are safe.
    pub files: Vec<String>,
    /// What could not be read, a sentence for each.
    pub refused: Vec<String>,
}

pub enum News {
    /// A file is being read, with how far it has got out of a hundred.
    Reading(String, u8),
    /// Every file has been read.
    Finished(Haul),
}

pub struct Arrivals {
    phase: Phase,
    waiting: VecDeque<Sent>,
    haul: Haul,
}

impl Default for Arrivals {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            waiting: VecDeque::new(),
            haul: Haul::default(),
        }
    }
}

impl Arrivals {
    /// Reads the list of sent files, unless files are being read already.
    pub fn look(&mut self, context: &mut Context) {
        if matches!(self.phase, Phase::Idle) {
            let mut list =
                ShelfDownload::new(kobo_inbox::MANIFEST).at_most(kobo_inbox::MAX_MANIFEST);
            list.start(context);
            self.phase = Phase::Listing(list);
        }
    }

    /// Whether an answer about this shelf file is for here.
    pub fn owns(&self, name: &str) -> bool {
        match &self.phase {
            Phase::Idle => false,
            Phase::Listing(_) => name == kobo_inbox::MANIFEST,
            Phase::Fetching(sent, _) | Phase::Reading(sent, _) => name == sent.file,
        }
    }

    pub fn advance(&mut self, context: &mut Context, result: &StoreResult) -> Option<News> {
        match std::mem::replace(&mut self.phase, Phase::Idle) {
            Phase::Idle => None,
            Phase::Listing(mut list) => match list.advance(context, result) {
                ShelfProgress::Done => {
                    // A damaged list is written whole again by the next send,
                    // so there is nothing for the owner to do.
                    self.waiting = kobo_inbox::decode(&list.take()).unwrap_or_default().into();
                    self.next(context)
                }
                ShelfProgress::Failed(_) => None,
                _ => {
                    self.phase = Phase::Listing(list);
                    None
                }
            },
            Phase::Fetching(sent, mut fetch) => match fetch.advance(context, result) {
                ShelfProgress::Done => self.open(context, sent, fetch.take()),
                // The list outlives the files it names: this one was read
                // before, or taken off the list since.
                ShelfProgress::Failed(StoreError::Missing) => self.next(context),
                ShelfProgress::Failed(_) => {
                    self.haul.refused.push(format!(
                        "{} could not be read. Send it again.",
                        named(&sent.title)
                    ));
                    self.next(context)
                }
                _ => {
                    self.phase = Phase::Fetching(sent, fetch);
                    None
                }
            },
            Phase::Reading(sent, unpacking) => self.unpack(context, sent, unpacking),
        }
    }

    fn next(&mut self, context: &mut Context) -> Option<News> {
        if let Some(sent) = self.waiting.pop_front() {
            let mut fetch = ShelfDownload::new(&sent.file).at_most(MAX_FILE);
            fetch.start(context);
            self.phase = Phase::Fetching(sent, fetch);
            return None;
        }
        let haul = std::mem::take(&mut self.haul);
        (!haul.files.is_empty() || !haul.refused.is_empty()).then_some(News::Finished(haul))
    }

    fn open(&mut self, context: &mut Context, sent: Sent, bytes: Vec<u8>) -> Option<News> {
        if !paprika::is_archive(&bytes) {
            let found = read(&bytes, &sent.kind, &sent.title);
            let count = found.len();
            self.haul.recipes.extend(found);
            return self.close(context, sent, count, 0);
        }
        let names = match Archive::open(&bytes) {
            Ok(archive) => archive
                .names()
                .filter(|name| is_recipe_file(name))
                .map(str::to_owned)
                .collect(),
            Err(_) => Vec::new(),
        };
        let title = sent.title.clone();
        turn(context, &sent);
        self.phase = Phase::Reading(
            sent,
            Unpacking {
                bytes,
                names,
                at: 0,
                found: 0,
                unreadable: 0,
            },
        );
        Some(News::Reading(title, 0))
    }

    /// Reads as many recipes as there is time for.
    fn unpack(
        &mut self,
        context: &mut Context,
        sent: Sent,
        mut unpacking: Unpacking,
    ) -> Option<News> {
        let started = Instant::now();
        if let Ok(archive) = Archive::open(&unpacking.bytes) {
            while let Some(name) = unpacking.names.get(unpacking.at) {
                unpacking.at += 1;
                let file = name.rsplit('/').next().unwrap_or(name);
                let (stem, kind) = file.rsplit_once('.').unwrap_or((file, ""));
                let found = archive
                    .read(name)
                    .map(|bytes| read(&bytes, kind, &titled(stem)))
                    .unwrap_or_default();
                if found.is_empty() {
                    unpacking.unreadable += 1;
                }
                unpacking.found += found.len();
                self.haul.recipes.extend(found);
                if started.elapsed() > TURN {
                    break;
                }
            }
        }
        let count = unpacking.names.len();
        if unpacking.at >= count || self.haul.recipes.len() > MOST_RECIPES {
            return self.close(context, sent, unpacking.found, unpacking.unreadable);
        }
        let percent = u8::try_from(unpacking.at * 100 / count.max(1)).unwrap_or(100);
        let title = sent.title.clone();
        turn(context, &sent);
        self.phase = Phase::Reading(sent, unpacking);
        Some(News::Reading(title, percent))
    }

    /// Ends one file and goes on to the next.
    fn close(
        &mut self,
        context: &mut Context,
        sent: Sent,
        found: usize,
        unreadable: usize,
    ) -> Option<News> {
        if found == 0 {
            self.haul
                .refused
                .push(format!("{} {}", named(&sent.title), nothing_in(&sent.kind)));
        } else if unreadable > 0 {
            self.haul.refused.push(format!(
                "{unreadable} {} in {} could not be read.",
                if unreadable == 1 { "file" } else { "files" },
                named(&sent.title)
            ));
        }
        self.haul.files.push(sent.file);
        self.next(context)
    }
}

/// Asks for one byte of the sent file, only to be called again once the
/// reader has dealt with any tap that came in the meantime.
fn turn(context: &mut Context, sent: &Sent) {
    context.shelf().read(&sent.file, 0, 1);
}

/// Whether a file inside an archive is one to read. Pictures and the notes
/// some computers leave beside every file are passed over in silence.
fn is_recipe_file(name: &str) -> bool {
    !name.starts_with("__macosx")
        && [".paprikarecipe", ".cook", ".html", ".htm", ".json"]
            .iter()
            .any(|kind| name.ends_with(kind))
}

fn named(title: &str) -> String {
    let short: String = title.chars().take(60).collect();
    kobo_sdk::drawable(&short).into_owned()
}

/// Why a file gave no recipe, by what it is, to follow its name.
fn nothing_in(kind: &str) -> &'static str {
    match kind {
        "html" | "htm" => {
            "has no recipe data in it. Many sites leave it out of their short or printing pages, \
             so save the full recipe page."
        }
        "cook" => "has no ingredients or steps in it.",
        _ => "has no recipe in it that Recipe Box can read.",
    }
}

/// A file name as a title: `leek_soup` as `Leek soup`.
fn titled(stem: &str) -> String {
    let plain = stem.replace(['_', '-'], " ");
    let mut letters = plain.trim().chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Reads one file that is not an archive, whatever it holds.
pub fn read(bytes: &[u8], kind: &str, title: &str) -> Vec<Recipe> {
    if paprika::is_squeezed(bytes) {
        return paprika::read(bytes).map(Recipe::tidy).into_iter().collect();
    }
    let text = String::from_utf8_lossy(bytes);
    let found = match kind {
        "cook" => vec![cooklang::read(&text, title)],
        "html" | "htm" => webpage::read(&text),
        "json" => kobo_json::parse(text.trim_start_matches('\u{feff}'))
            .map(|value| {
                let mut found = Vec::new();
                if let Some(list) = value.as_array() {
                    found.extend(
                        list.iter()
                            .filter(|one| paprika::looks_like(one))
                            .filter_map(paprika::recipe),
                    );
                } else if paprika::looks_like(&value) {
                    found.extend(paprika::recipe(&value));
                }
                if found.is_empty() {
                    webpage::recipes(&value, 0, &mut found);
                }
                found
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    found
        .into_iter()
        .map(Recipe::tidy)
        .filter(Recipe::is_worth_keeping)
        .collect()
}

//! Covers for the page of a catalogue on screen.
//!
//! A catalogue names its covers rather than carrying them, and a page of them
//! arrives one at a time over a slow radio. [`Covers`] asks for the ones on
//! screen, gives up those that are not, and sets a cover from the title where
//! a server has none, so a shelf never keeps a hole that nothing will fill.
use kobo_sdk::{Context, PictureHandle, Task, TaskId, TaskOutcome, TilePicture, TileShape};
use std::collections::BTreeMap;

/// Requests open at once. An older Cobalt allows an application four, and the
/// catalogue or a download needs its own.
const AT_ONCE: usize = 2;
/// Anything smaller once decoded is a marker and not a cover.
const SMALLEST: u32 = 32;

/// Where a cover comes from.
#[derive(Clone, Debug)]
pub enum Source {
    Bytes(Vec<u8>),
    Fetch(Task),
}

/// One book on the page.
#[derive(Clone, Debug)]
pub struct Cover {
    pub title: String,
    pub author: Option<String>,
    pub source: Option<Source>,
}

#[derive(Default)]
enum State {
    #[default]
    Waiting,
    Asked(TaskId),
    Held(TilePicture),
}

struct Entry {
    handle: PictureHandle,
    cover: Cover,
    state: State,
}

/// The covers of one page, by whatever the application knows each book as.
pub struct Covers {
    first: u32,
    entries: BTreeMap<String, Entry>,
}

impl Covers {
    /// Covers held in picture handles from `first` up, as many as a page has
    /// books.
    #[must_use]
    pub const fn new(first: u32) -> Self {
        Self {
            first,
            entries: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn picture(&self, key: &str) -> Option<TilePicture> {
        match self.entries.get(key)?.state {
            State::Held(picture) => Some(picture),
            _ => None,
        }
    }

    /// The page now on screen. Covers already here stay, the rest of the page
    /// is asked for through `describe`, and whatever has left the page is
    /// given back. An empty page gives everything back.
    pub fn show(
        &mut self,
        context: &mut Context,
        page: &[String],
        describe: impl Fn(usize) -> Option<Cover>,
    ) {
        self.entries.retain(|key, entry| {
            let kept = page.contains(key);
            match (kept, &entry.state) {
                (false, State::Asked(task)) => context.cancel(*task),
                (false, State::Held(_)) => context.drop_picture(entry.handle),
                _ => {}
            }
            kept
        });
        for (index, key) in page.iter().enumerate() {
            if self.entries.contains_key(key) {
                continue;
            }
            let Some(cover) = describe(index) else {
                continue;
            };
            // One more handle than there are covers, so one is always free.
            let last = self.first + u32::try_from(self.entries.len()).unwrap_or(0);
            let Some(handle) = (self.first..=last)
                .map(PictureHandle)
                .find(|handle| self.entries.values().all(|entry| entry.handle != *handle))
            else {
                continue;
            };
            let mut entry = Entry {
                handle,
                cover,
                state: State::Waiting,
            };
            match entry.cover.source.take() {
                Some(Source::Bytes(bytes)) => entry.draw(context, Some(&bytes)),
                None => entry.draw(context, None),
                fetch => entry.cover.source = fetch,
            }
            self.entries.insert(key.clone(), entry);
        }
        self.ask(context, page);
    }

    /// Asks in the order of the page, so covers fill in from the top.
    fn ask(&mut self, context: &mut Context, page: &[String]) {
        let asked = |entry: &&Entry| matches!(entry.state, State::Asked(_));
        let mut open = self.entries.values().filter(asked).count();
        for key in page {
            if open >= AT_ONCE {
                return;
            }
            let Some(entry) = self.entries.get_mut(key) else {
                continue;
            };
            let (State::Waiting, Some(Source::Fetch(task))) = (&entry.state, &entry.cover.source)
            else {
                continue;
            };
            let Some(task) = context.spawn(task.clone()) else {
                return;
            };
            entry.state = State::Asked(task);
            open += 1;
        }
    }

    /// Whether `task` was a cover. The application draws its page again when
    /// it was, which is also what asks for the next one.
    pub fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: &TaskOutcome) -> bool {
        let Some(entry) = self
            .entries
            .values_mut()
            .find(|entry| matches!(entry.state, State::Asked(asked) if asked == task))
        else {
            return false;
        };
        entry.cover.source = None;
        entry.draw(
            context,
            match outcome {
                TaskOutcome::Completed(bytes) => Some(bytes),
                _ => None,
            },
        );
        true
    }
}

impl Entry {
    /// Draws the cover these bytes are, or one set from the title.
    fn draw(&mut self, context: &mut Context, bytes: Option<&[u8]>) {
        let (width, height) = context.metrics().tile_body(TileShape::Portrait);
        let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
            return;
        };
        let served = bytes
            .and_then(|bytes| {
                kobo_image::decode_for_panel(bytes, context.panel_shows_colour()).ok()
            })
            .filter(|picture| picture.width() >= SMALLEST && picture.height() >= SMALLEST)
            .and_then(|picture| picture.fit_enlarging(width, height).ok());
        let picture = if let Some(mut picture) = served {
            picture.dither(kobo_image::PANEL_GREYS);
            let (width, height) = (picture.width(), picture.height());
            let (grey, colour) = picture.into_planes();
            context.put_picture_shown(self.handle, width, height, grey, colour)
        } else {
            let author = self.cover.author.as_deref();
            let grey = kobo_sdk::typographic_cover(&self.cover.title, author, width, height);
            context.put_picture(self.handle, width, height, grey)
        };
        // A picture that could not be sent is not asked for again on every
        // draw of the page: the tile keeps its mark.
        self.state = picture.map_or(State::Waiting, State::Held);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{Command, TaskError};

    fn cover(title: &str) -> Cover {
        Cover {
            title: title.into(),
            author: None,
            source: Some(Source::Fetch(Task::Fetch {
                url: format!("https://books.example/{title}"),
                offset: 0,
                max_bytes: 1024,
                credential: None,
                headers: Vec::new(),
            })),
        }
    }

    fn page(titles: &[&str]) -> Vec<String> {
        titles.iter().map(|title| (*title).to_owned()).collect()
    }

    fn asked(covers: &Covers, key: &str) -> Option<TaskId> {
        match covers.entries.get(key)?.state {
            State::Asked(task) => Some(task),
            _ => None,
        }
    }

    fn png() -> Vec<u8> {
        kobo_image::encode_png_grey(40, 60, &[90; 40 * 60]).unwrap()
    }

    #[test]
    fn covers_are_asked_for_two_at_a_time_from_the_top_and_a_failure_is_lettered() {
        let mut context = Context::default();
        let mut covers = Covers::new(500);
        let shown = page(&["Cranford", "Emma", "Adam Bede"]);
        let describe = |index: usize| Some(cover(&shown[index]));
        covers.show(&mut context, &shown, describe);
        covers.show(&mut context, &shown, describe);
        let first = asked(&covers, "Cranford").expect("the first book");
        let second = asked(&covers, "Emma").expect("the second book");
        assert!(asked(&covers, "Adam Bede").is_none());

        assert!(covers.on_task(&mut context, first, &TaskOutcome::Completed(png())));
        assert!(!covers.on_task(&mut context, first, &TaskOutcome::Completed(png())));
        assert!(covers.picture("Cranford").is_some());
        covers.show(&mut context, &shown, describe);
        assert!(asked(&covers, "Adam Bede").is_some());

        let failed = TaskOutcome::Failed(TaskError::TimedOut);
        assert!(covers.on_task(&mut context, second, &failed));
        assert!(covers.picture("Emma").is_some(), "set from its title");
        assert!(covers.picture("Adam Bede").is_none());
    }

    #[test]
    fn a_page_that_is_left_gives_back_its_pictures_and_its_requests() {
        let mut context = Context::default();
        let mut covers = Covers::new(500);
        let shown = page(&["Emma", "Persuasion"]);
        covers.show(&mut context, &shown, |index| {
            Some(Cover {
                source: (index == 0).then(|| cover("Emma").source).flatten(),
                ..cover(&shown[index])
            })
        });
        assert!(covers.picture("Persuasion").is_some(), "no cover to fetch");
        let task = asked(&covers, "Emma").expect("a request");
        let _ = context.take_commands();
        covers.show(&mut context, &[], |_| None);
        let commands = context.take_commands();
        assert!(commands
            .iter()
            .any(|command| matches!(command, Command::DropPicture(_))));
        assert!(!covers.on_task(&mut context, task, &TaskOutcome::Completed(png())));
        assert!(covers.entries.is_empty());
    }

    #[test]
    fn bytes_in_the_catalogue_need_no_request_and_a_marker_is_not_a_cover() {
        let mut context = Context::default();
        let mut covers = Covers::new(500);
        let marker = kobo_image::encode_png_grey(1, 1, &[0]).unwrap();
        for (key, bytes) in [("real", png()), ("marker", marker)] {
            covers.show(&mut context, &page(&[key]), |_| {
                Some(Cover {
                    source: Some(Source::Bytes(bytes.clone())),
                    ..cover(key)
                })
            });
            assert!(covers.picture(key).is_some(), "{key}");
            assert!(asked(&covers, key).is_none());
        }
    }
}

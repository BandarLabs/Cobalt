//! The owner's own photos: bringing them in, and having them ready to draw.
//!
//! A photo arrives through `kobo send` at whatever size it was taken. What is
//! kept is a grey copy of the size a page can show, because decoding a full
//! photo costs a reader seconds and this page is drawn on every tap.

use crate::canvas::scaled;
use crate::day::{tidy_words, Photo};
use kobo_image::{ImageError, Picture};
use kobo_inbox::{Sent, MANIFEST, MAX_MANIFEST};
use kobo_sdk::{Context, ShelfDownload, ShelfProgress, ShelfUpload, StoreError, StoreResult};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The room the large picture has on a six inch panel.
const WIDE: u32 = 800;
const HIGH: u32 = 640;
const MOST_KEPT_BYTES: usize = 1024 * 1024;
const LETTERS_OF_THE_ID: usize = 16;

/// The name a photo's picture has on the shelf.
fn file(id: &str) -> String {
    format!("photo-{id}.png")
}

/// The photos whose pictures have been read from the shelf.
#[derive(Debug, Default)]
pub struct Album {
    ready: BTreeMap<String, Vec<u8>>,
    waiting: VecDeque<String>,
    loading: Option<(String, ShelfDownload)>,
}

impl Album {
    /// Reads every photo the owner has, one after another.
    pub fn read_all(&mut self, context: &mut Context, photos: &[Photo]) {
        self.waiting = photos
            .iter()
            .filter(|photo| !self.ready.contains_key(&photo.id))
            .map(|photo| photo.id.clone())
            .collect();
        if self.loading.is_none() {
            self.next(context);
        }
    }

    fn next(&mut self, context: &mut Context) {
        self.loading = self.waiting.pop_front().map(|id| {
            let mut load = ShelfDownload::new(file(&id)).at_most(MOST_KEPT_BYTES);
            load.start(context);
            (id, load)
        });
    }

    /// Feeds it one answer from the shelf. Says which photo became ready.
    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> Option<String> {
        let (id, load) = self.loading.as_mut()?;
        if name != file(id) {
            return None;
        }
        match load.advance(context, result) {
            ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => None,
            ShelfProgress::Done => {
                let (id, load) = self.loading.take()?;
                self.ready.insert(id.clone(), load.take());
                self.next(context);
                Some(id)
            }
            // A photo that is gone leaves its words, which still say what
            // the activity is.
            ShelfProgress::Failed(_) => {
                self.next(context);
                None
            }
        }
    }

    pub fn add(&mut self, id: String, bytes: Vec<u8>) {
        self.ready.insert(id, bytes);
    }

    pub fn remove(&mut self, context: &mut Context, id: &str) {
        self.ready.remove(id);
        self.waiting.retain(|waiting| waiting != id);
        context.shelf().remove(file(id));
    }

    pub fn picture(&self, id: &str) -> Option<Picture> {
        kobo_image::decode(self.ready.get(id)?).ok()
    }
}

/// What came of a file that was sent.
#[derive(Debug, Eq, PartialEq)]
pub enum News {
    /// A photo whose picture is safely on the shelf.
    Photo(Photo, Vec<u8>),
    /// A file that could not become one, and why.
    Problem(String),
}

#[derive(Debug, Default)]
enum Stage {
    #[default]
    Idle,
    List(ShelfDownload),
    File(Sent, ShelfDownload),
    Writing(Sent, ShelfUpload),
    /// Reading back what was written, before the sent file is let go.
    Checking(Sent, Vec<u8>, ShelfDownload),
    /// Handed over, and waiting for the list of photos to be saved.
    Saving(Sent),
}

/// Files waiting from the computer, taken in one at a time.
#[derive(Debug, Default)]
pub struct Inbox {
    stage: Stage,
    files: VecDeque<Sent>,
    /// The photos the owner has already. One sent again is only let go.
    known: BTreeSet<String>,
}

impl Inbox {
    /// Reads the list of sent files again, unless one is being worked on.
    pub fn look(&mut self, context: &mut Context, photos: &[Photo]) {
        if matches!(self.stage, Stage::Idle) {
            self.known = photos.iter().map(|photo| photo.id.clone()).collect();
            let mut load = ShelfDownload::new(MANIFEST).at_most(MAX_MANIFEST);
            load.start(context);
            self.stage = Stage::List(load);
        }
    }

    fn next(&mut self, context: &mut Context) {
        while let Some(sent) = self.files.pop_front() {
            if self.known.contains(id(&sent)) {
                context.shelf().remove(&sent.file);
                continue;
            }
            let mut load = ShelfDownload::new(&sent.file).at_most(kobo_image::MAX_SOURCE_BYTES);
            load.start(context);
            self.stage = Stage::File(sent, load);
            return;
        }
        self.stage = Stage::Idle;
    }

    /// Finishes with a file that will never become a photo. It goes, because
    /// the owner has the original, and keeping it would only bring the same
    /// message back every time the app is opened.
    fn give_up(&mut self, context: &mut Context, sent: &Sent, why: String) -> News {
        context.shelf().remove(&sent.file);
        self.next(context);
        News::Problem(why)
    }

    /// Feeds it one answer from the shelf.
    pub fn on_shelf(
        &mut self,
        context: &mut Context,
        name: &str,
        result: &StoreResult,
    ) -> Option<News> {
        match std::mem::take(&mut self.stage) {
            Stage::List(mut load) if name == MANIFEST => match load.advance(context, result) {
                ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                    self.stage = Stage::List(load);
                }
                ShelfProgress::Done => {
                    // A damaged list is set aside without a word: the next
                    // send writes a whole one.
                    self.files = kobo_inbox::decode(&load.take()).unwrap_or_default().into();
                    self.next(context);
                }
                ShelfProgress::Failed(_) => {}
            },
            Stage::File(sent, mut load) if name == sent.file => {
                match load.advance(context, result) {
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.stage = Stage::File(sent, load);
                    }
                    ShelfProgress::Done => match prepare(&load.take()) {
                        Ok(bytes) => {
                            let mut save = ShelfUpload::new(file(id(&sent)), bytes);
                            save.start(context);
                            self.stage = Stage::Writing(sent, save);
                        }
                        Err(error) => {
                            let why = refusal(&sent.title, &error);
                            return Some(self.give_up(context, &sent, why));
                        }
                    },
                    // The list goes on naming a file after it has been taken
                    // in and removed, so a file that is not there is one that
                    // was finished with.
                    ShelfProgress::Failed(_) => self.next(context),
                }
            }
            Stage::Writing(sent, mut save) if name == save.name() => {
                match save.advance(context, result) {
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.stage = Stage::Writing(sent, save);
                    }
                    ShelfProgress::Done => {
                        let mut load = ShelfDownload::new(file(id(&sent))).at_most(MOST_KEPT_BYTES);
                        load.start(context);
                        self.stage = Stage::Checking(sent, save.take(), load);
                    }
                    ShelfProgress::Failed(error) => return Some(self.stop(&sent, error)),
                }
            }
            Stage::Checking(sent, bytes, mut load) if name == file(id(&sent)) => {
                match load.advance(context, result) {
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {
                        self.stage = Stage::Checking(sent, bytes, load);
                    }
                    ShelfProgress::Done if load.bytes() == bytes.as_slice() => {
                        let photo = Photo {
                            id: id(&sent).to_owned(),
                            words: title_words(&sent.title),
                        };
                        self.stage = Stage::Saving(sent);
                        return Some(News::Photo(photo, bytes));
                    }
                    ShelfProgress::Done => return Some(self.stop(&sent, StoreError::Unwritable)),
                    ShelfProgress::Failed(error) => return Some(self.stop(&sent, error)),
                }
            }
            other => self.stage = other,
        }
        None
    }

    /// Stops when the reader will not hold a photo. The sent file stays, so
    /// that it is tried again the next time the app is opened.
    fn stop(&mut self, sent: &Sent, error: StoreError) -> News {
        self.files.clear();
        News::Problem(match error {
            StoreError::NoRoom | StoreError::TooFull => format!(
                "There is no room on the reader for {}. Remove a photo, then open this app again.",
                sent.title
            ),
            _ => format!(
                "{} could not be saved on the reader. It is tried again the next time you open this app.",
                sent.title
            ),
        })
    }

    /// Removes the sent file now that the photo and the list naming it are
    /// both saved, and goes on to the next.
    pub fn saved(&mut self, context: &mut Context) {
        if let Stage::Saving(sent) = &self.stage {
            let name = sent.file.clone();
            context.shelf().remove(&name);
            self.next(context);
        }
    }
}

/// The name a photo is kept under, from its content, so that the same photo
/// sent twice is one photo.
fn id(sent: &Sent) -> &str {
    &sent.sha256[..LETTERS_OF_THE_ID.min(sent.sha256.len())]
}

/// "brushing-teeth" is a file name. The words under a picture begin with a
/// capital, as the symbols' do.
fn title_words(title: &str) -> String {
    let words = tidy_words(&title.replace(['_', '-'], " "));
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "Photo".to_owned(),
    }
}

fn prepare(bytes: &[u8]) -> Result<Vec<u8>, ImageError> {
    let picture = kobo_image::decode(bytes)?;
    let (width, height) = kobo_image::fitted_size((picture.width(), picture.height()), WIDE, HIGH);
    let grey = scaled(
        picture.grey(),
        (picture.width(), picture.height()),
        (width as usize, height as usize),
    );
    kobo_image::encode_png_grey(width, height, &grey)
}

fn refusal(title: &str, error: &ImageError) -> String {
    match error {
        ImageError::TooManyPixels { .. } | ImageError::TooManyBytes { .. } => {
            format!("{title} is too large. Make a copy about 1600 pixels wide and send that.")
        }
        _ => format!("{title} is not a JPEG or PNG picture this app can read."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(title: &str) -> Sent {
        let sha256 = "0123456789abcdef".repeat(4);
        Sent {
            file: kobo_inbox::file_name(&sha256, "jpg"),
            title: title.to_owned(),
            kind: "jpg".to_owned(),
            bytes: 3,
            sha256,
        }
    }

    #[test]
    fn a_photo_is_kept_at_the_size_of_the_page_and_in_its_own_shape() {
        let grey: Vec<u8> = (0..1600 * 900).map(|place| (place % 251) as u8).collect();
        let source = kobo_image::encode_png_grey(1600, 900, &grey).expect("a photo");
        let kept = prepare(&source).expect("a kept photo");
        assert_eq!(kobo_image::size(&kept), Ok((800, 450)));
        assert!(kept.len() < MOST_KEPT_BYTES);
    }

    #[test]
    fn a_small_picture_is_kept_as_it_is() {
        let source = kobo_image::encode_png_grey(40, 30, &[90; 1200]).expect("a picture");
        let kept = prepare(&source).expect("a kept picture");
        assert_eq!(kobo_image::decode(&kept).expect("whole").grey(), [90; 1200]);
    }

    #[test]
    fn a_file_that_cannot_be_used_says_what_to_do() {
        let error = prepare(b"not a picture").expect_err("refused");
        assert!(refusal("Notes", &error).contains("JPEG or PNG"));
        let error = ImageError::TooManyPixels { pixels: 12_000_000 };
        assert!(refusal("Beach", &error).contains("1600 pixels wide"));
    }

    #[test]
    fn a_file_name_becomes_words() {
        assert_eq!(title_words("grandmas_house"), "Grandmas house");
        assert_eq!(title_words("Swimming-pool "), "Swimming pool");
        assert_eq!(title_words("__"), "Photo");
    }

    #[test]
    fn one_photo_sent_twice_has_one_name() {
        assert_eq!(id(&sent("One")), id(&sent("Two")));
        assert_eq!(id(&sent("One")).len(), LETTERS_OF_THE_ID);
    }
}

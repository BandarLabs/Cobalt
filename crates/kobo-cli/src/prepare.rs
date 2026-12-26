//! Files that are made ready on this computer before they are sent.
//!
//! Three apps read something the owner does not have: a pack of articles or of
//! a manual's pages, two books lined up by paragraph, a stitching chart. What the owner has is the archive, the folder, the two books and
//! the picture those are made from. Making one from the other needs far more
//! memory than the reader has, so it is done here, inside the same command
//! that sends it, and the owner is never asked to run a converter first. A
//! photo off a phone is larger than the reader decodes, and is made smaller
//! here for the same reason.
//!
//! The making itself is in three crates of its own. This module only decides
//! which of them a send needs, and holds what they make until it has gone.

use std::fs;
use std::path::{Path, PathBuf};

use super::console;

/// How wide a chart is made, in stitches, when the owner does not say.
pub(crate) const STITCHES: u16 = 120;
/// How many thread colours a chart uses at most when the owner does not say.
pub(crate) const COLOURS: u8 = 24;
/// The longer side of a photo made smaller, which is still more than the
/// widest screen it is shown on.
const PHOTO_SIDE: u32 = 1600;

/// What the owner chose about how a file is made ready.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Choices {
    pub stitches: Option<u16>,
    pub colours: Option<u8>,
}

impl Choices {
    /// Reads the number after `--stitches` or `--colours`.
    pub(crate) fn number<T: std::str::FromStr + PartialOrd + From<u8>>(
        flag: &str,
        value: Option<&String>,
    ) -> Result<T, String> {
        value
            .and_then(|value| value.parse::<T>().ok())
            .filter(|number| *number > T::from(0))
            .ok_or_else(|| console::usage(format!("{flag} takes a whole number above 0")))
    }
}

/// How one thing on the command line gets to the app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Step {
    /// The app reads the file as it is.
    AsIs(PathBuf),
    /// A ZIM archive of articles, for Reference.
    Archive(PathBuf),
    /// A folder of web pages, a manual for Reference.
    Pages(PathBuf),
    /// The same book in two languages, for Two Languages.
    Pair(PathBuf, PathBuf),
    /// A picture, for Cross Stitch.
    Chart(PathBuf),
    /// A photo, for Picture Schedule. It goes as it is when the reader can
    /// decode it, and smaller when it cannot.
    Photo(PathBuf),
}

impl Step {
    /// Whether this one has to be made first, which can take minutes. A photo
    /// takes no time worth asking anything about beforehand.
    pub(crate) fn makes(&self) -> bool {
        !matches!(self, Self::AsIs(_) | Self::Photo(_))
    }
}

/// The types an app takes only once this computer has made them into
/// something else, in the words its help uses for them.
pub(crate) const MADE_HERE: &[(&str, &str, &[&str])] = &[
    ("reference", "a ZIM archive (.zim)", &["zim"]),
    (
        "reference",
        "a folder of HTML pages, such as a built manual",
        &[],
    ),
    (
        "parallel",
        "two EPUB books, the same work in two languages",
        &[],
    ),
    (
        "crossstitch",
        "a picture (.png, .jpg)",
        &["png", "jpg", "jpeg"],
    ),
    ("pictureschedule", "a larger photo", &[]),
];

/// The extension of `path` in lowercase, or nothing when it has none.
pub(crate) fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// How each of `files` gets to the app called `id`.
///
/// Decided from the names alone, before any reader is looked for, so a send
/// that could never work says so at once.
pub(crate) fn steps(id: &str, title: &str, files: &[PathBuf]) -> Result<Vec<Step>, String> {
    let books = files
        .iter()
        .filter(|file| extension(file) == "epub")
        .count();
    if id == "parallel" && books > 0 {
        return match files {
            [first, second] if books == 2 => Ok(vec![Step::Pair(first.clone(), second.clone())]),
            _ => Err(console::usage(format!(
                "{title} lines up two EPUB books, the same work in two languages. Name both: \
                 kobo send FIRST.epub SECOND.epub --to {id}"
            ))),
        };
    }
    files
        .iter()
        .map(|file| {
            if file.is_dir() {
                return if id == "reference" {
                    Ok(Step::Pages(file.clone()))
                } else {
                    Err(console::usage(format!(
                        "{title} takes files and not a folder: kobo send FILE... --to {id}"
                    )))
                };
            }
            let kind = extension(file);
            let made = MADE_HERE
                .iter()
                .any(|(app, _, types)| *app == id && types.contains(&kind.as_str()));
            Ok(match (id, made) {
                ("reference", true) => Step::Archive(file.clone()),
                ("crossstitch", true) => Step::Chart(file.clone()),
                ("pictureschedule", _) if ["jpg", "jpeg", "png"].contains(&kind.as_str()) => {
                    Step::Photo(file.clone())
                }
                _ => Step::AsIs(file.clone()),
            })
        })
        .collect()
}

/// The apps that take files of this type once they are made ready here.
pub(crate) fn makers(extension: &str) -> impl Iterator<Item = &'static str> + '_ {
    MADE_HERE
        .iter()
        .filter(move |(_, _, types)| types.contains(&extension))
        .map(|(app, _, _)| *app)
}

/// A file ready to be sent, and what the app should call it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Ready {
    pub path: PathBuf,
    pub title: String,
    /// The name the owner typed, for what is said about it.
    pub from: String,
    /// Whether it was made here, so its size is not the size of `from`.
    pub made: bool,
}

/// A folder for what is made, gone again when the send is over.
///
/// A pack can be two hundred megabytes. What is kept for a sleeping reader is
/// copied into the queue, so nothing here is needed once the command ends.
#[derive(Debug)]
pub(crate) struct Workshop {
    folder: PathBuf,
    next: usize,
}

impl Workshop {
    pub(crate) fn new() -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let folder = std::env::temp_dir().join(format!(
            "kobo-prepare-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        super::clip_delivery::make_private_folder(&folder)
            .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
        Ok(Self { folder, next: 0 })
    }

    /// An empty folder of its own for each thing made, so two files of one
    /// name never meet.
    fn bench(&mut self) -> Result<PathBuf, String> {
        self.next += 1;
        let bench = self.folder.join(self.next.to_string());
        fs::create_dir(&bench)
            .map_err(|error| format!("could not make {}: {error}", bench.display()))?;
        Ok(bench)
    }

    /// Takes one step, making the file when it has to be made.
    pub(crate) fn take(&mut self, step: &Step, choices: Choices) -> Result<Ready, String> {
        let name = |path: &Path| path.display().to_string();
        let (from, made) = match step {
            Step::AsIs(path) => {
                return Ok(Ready {
                    title: stem(path),
                    path: path.clone(),
                    from: name(path),
                    made: false,
                })
            }
            Step::Photo(path) => {
                let smaller = smaller_photo(path)
                    .map_err(|error| format!("{} could not be prepared. {error}", name(path)))?;
                let Some(bytes) = smaller else {
                    return self.take(&Step::AsIs(path.clone()), choices);
                };
                let file = self.bench()?.join("photo.jpg");
                fs::write(&file, bytes)
                    .map_err(|error| format!("could not write {}: {error}", file.display()))?;
                (name(path), Ok((file, stem(path))))
            }
            Step::Archive(path) => {
                begun(&name(path));
                (
                    name(path),
                    kobo_library_host::convert_zim(path, &self.bench()?)
                        .map(|made| (made.file, made.title)),
                )
            }
            Step::Pages(path) => {
                begun(&name(path));
                (
                    name(path),
                    kobo_library_host::convert_html_folder(path, &self.bench()?)
                        .map(|made| (made.file, made.title)),
                )
            }
            Step::Pair(first, second) => {
                let both = format!("{} and {}", name(first), name(second));
                begun(&both);
                let made = kobo_parallel_host::align(first, second, &self.bench()?)
                    .map(|made| (made.file, made.title));
                (both, made)
            }
            Step::Chart(path) => {
                begun(&name(path));
                (
                    name(path),
                    kobo_stitch_host::chart(
                        path,
                        &self.bench()?,
                        choices.stitches.unwrap_or(STITCHES),
                        choices.colours.unwrap_or(COLOURS),
                    )
                    .map(|made| (made.file, made.title)),
                )
            }
        };
        let (file, title) =
            made.map_err(|error| format!("{from} could not be prepared. {error}"))?;
        finished(&file, &title, from)
    }
}

/// A photo made small enough for the reader, or nothing when it already is.
///
/// Grey, because the app that takes it keeps it grey, and upright, because
/// the smaller copy has no tag left to say which way up it goes.
fn smaller_photo(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let failed = |error: image::ImageError| match error {
        image::ImageError::Limits(_) => "It is too large to open. Send a smaller copy.".to_owned(),
        _ => "It is not a JPEG or PNG picture, or it is damaged.".to_owned(),
    };
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut decoder = reader.into_decoder().map_err(failed)?;
    let (width, height) = image::ImageDecoder::dimensions(&decoder);
    if bytes.len() <= kobo_image::MAX_SOURCE_BYTES
        && u64::from(width) * u64::from(height) <= kobo_image::MAX_PIXELS
    {
        return Ok(None);
    }
    let orientation = image::ImageDecoder::orientation(&mut decoder).map_err(failed)?;
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(failed)?;
    if width.max(height) > PHOTO_SIDE {
        picture = picture.resize(
            PHOTO_SIDE,
            PHOTO_SIDE,
            image::imageops::FilterType::Triangle,
        );
    }
    picture.apply_orientation(orientation);
    // A JPEG has no transparency, and what shows through is paper.
    let seen = picture.to_luma_alpha8();
    let grey = image::GrayImage::from_fn(seen.width(), seen.height(), |x, y| {
        let image::LumaA([ink, alpha]) = *seen.get_pixel(x, y);
        let (ink, alpha) = (u32::from(ink), u32::from(alpha));
        let shown = (ink * alpha + 255 * (255 - alpha)) / 255;
        image::Luma([u8::try_from(shown).unwrap_or(u8::MAX)])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&grey)
        .map_err(failed)?;
    Ok(Some(out))
}

impl Drop for Workshop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn begun(what: &str) {
    console::Console::progress(&format!(
        "preparing {what} on this computer; a large one takes a few minutes"
    ));
}

/// Gives what was made the name of its title.
///
/// The queue keeps a file under its name and nothing else, so the name is
/// what carries the title to the reader when the send has to wait.
fn finished(file: &Path, title: &str, from: String) -> Result<Ready, String> {
    let title = if title.trim().is_empty() {
        stem(file)
    } else {
        title.trim().to_owned()
    };
    let folder = file.parent().ok_or("what was made has no folder")?;
    let named = folder.join(format!("{}.{}", file_stem_for(&title), extension(file)));
    if named != file {
        fs::rename(file, &named)
            .map_err(|error| format!("could not name {}: {error}", named.display()))?;
    }
    Ok(Ready {
        path: named,
        title,
        from,
        made: true,
    })
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A title as a file name every system here can hold.
fn file_stem_for(title: &str) -> String {
    let mut name: String = title
        .chars()
        .map(|character| {
            if character.is_control() || "/\\:*?\"<>|".contains(character) {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    while name.len() > 120 {
        name.pop();
    }
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() {
        "Untitled".to_owned()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn two_books_become_one_pair_and_one_book_is_asked_for_the_other() {
        assert_eq!(
            steps(
                "parallel",
                "Two Languages",
                &paths(&["Candide.EPUB", "candide-en.epub"])
            ),
            Ok(vec![Step::Pair(
                "Candide.EPUB".into(),
                "candide-en.epub".into()
            )])
        );
        for wrong in [
            paths(&["one.epub"]),
            paths(&["one.epub", "two.epub", "three.epub"]),
            paths(&["one.epub", "two.txt"]),
        ] {
            let error = steps("parallel", "Two Languages", &wrong).unwrap_err();
            assert!(error.contains("Name both"), "{error}");
        }
    }

    #[test]
    fn a_file_the_app_already_reads_is_sent_as_it_is() {
        let steps = steps(
            "crossstitch",
            "Cross Stitch",
            &paths(&["rose.oxs", "rose.PNG"]),
        )
        .expect("both");
        assert_eq!(
            steps,
            [
                Step::AsIs("rose.oxs".into()),
                Step::Chart("rose.PNG".into())
            ]
        );
        assert!(!steps[0].makes() && steps[1].makes());
        // The same picture sent to an app that charts nothing is a photo.
        assert_eq!(
            super::steps("pictureschedule", "Picture Schedule", &paths(&["bus.png"])),
            Ok(vec![Step::Photo("bus.png".into())])
        );
    }

    #[test]
    fn a_photo_past_what_the_reader_opens_is_made_smaller_and_keeps_its_name() {
        let mut workshop = Workshop::new().expect("a folder");
        let bench = workshop.bench().expect("a bench");
        // Half of it clear, as a drawing cut out of its background is.
        let large = bench.join("Swimming pool.PNG");
        image::RgbaImage::from_fn(4000, 3000, |x, _| {
            image::Rgba([0, 0, 0, if x < 2000 { 255 } else { 0 }])
        })
        .save_with_format(&large, image::ImageFormat::Png)
        .expect("saved");
        let ready = workshop
            .take(&Step::Photo(large), Choices::default())
            .expect("made smaller");
        assert_eq!(ready.title, "Swimming pool");
        assert!(ready.made && ready.path.ends_with("Swimming pool.jpg"));
        let picture =
            kobo_image::decode(&fs::read(&ready.path).expect("read")).expect("the reader opens it");
        assert_eq!((picture.width(), picture.height()), (1600, 1200));
        let row = &picture.grey()[..1600];
        assert!(
            row[100] < 10 && row[1500] > 245,
            "ink stays, clear is paper"
        );

        let small = bench.join("Bus.png");
        image::GrayImage::new(800, 600)
            .save_with_format(&small, image::ImageFormat::Png)
            .expect("saved");
        let ready = workshop
            .take(&Step::Photo(small.clone()), Choices::default())
            .expect("as it is");
        assert!(ready.path == small && !ready.made);

        let not_one = bench.join("notes.jpg");
        fs::write(&not_one, b"words").expect("written");
        let error = workshop
            .take(&Step::Photo(not_one), Choices::default())
            .unwrap_err();
        assert!(error.contains("not a JPEG or PNG picture"), "{error}");
    }

    #[test]
    fn a_folder_is_a_manual_and_nothing_else() {
        let folder = std::env::temp_dir();
        assert_eq!(
            steps("reference", "Reference", std::slice::from_ref(&folder)),
            Ok(vec![Step::Pages(folder.clone())])
        );
        let error = steps("chessbooks", "Chess Books", &[folder]).unwrap_err();
        assert!(error.contains("takes files and not a folder"), "{error}");
    }

    #[test]
    fn reference_takes_an_archive_a_folder_and_what_was_made_of_either() {
        let folder = std::env::temp_dir();
        let files = [
            "wiki.ZIM".into(),
            folder.clone(),
            "knots.pack".into(),
            "sdk.manual".into(),
        ];
        assert_eq!(
            steps("reference", "Reference", &files),
            Ok(vec![
                Step::Archive("wiki.ZIM".into()),
                Step::Pages(folder),
                Step::AsIs("knots.pack".into()),
                Step::AsIs("sdk.manual".into()),
            ])
        );
        assert_eq!(makers("zim").collect::<Vec<_>>(), ["reference"]);
    }

    #[test]
    fn a_folder_of_pages_is_made_into_a_manual_reference_takes() {
        let mut workshop = Workshop::new().expect("a folder");
        let book = workshop.bench().expect("a bench");
        fs::write(
            book.join("index.html"),
            "<title>Handbook</title><h1>Start</h1><p>Words.</p>",
        )
        .expect("written");
        let ready = workshop
            .take(&Step::Pages(book), Choices::default())
            .expect("made");
        assert_eq!(ready.title, "Handbook");
        let kind = extension(&ready.path);
        let app = kobo_catalog::bundled()
            .expect("the manifests read")
            .into_iter()
            .find(|app| app.id == "reference")
            .expect("Reference is there");
        let receives = app.receiving(&kind).expect("it takes what is made");
        assert_eq!(receives.one, "manual");
    }

    #[test]
    fn what_is_made_is_named_for_its_title_and_gone_afterwards() {
        let mut workshop = Workshop::new().expect("a folder");
        let bench = workshop.bench().expect("a bench");
        let made = bench.join("out.pack");
        fs::write(&made, b"pack").expect("made");
        let ready = finished(&made, "Birds: a guide / 2", "birds.zim".to_owned()).expect("named");
        assert_eq!(ready.title, "Birds: a guide / 2");
        assert_eq!(ready.path, bench.join("Birds a guide 2.pack"));
        assert!(ready.path.is_file() && ready.made);
        drop(workshop);
        assert!(!ready.path.exists());
    }

    #[test]
    fn a_name_is_never_empty_or_a_way_out_of_its_folder() {
        assert_eq!(file_stem_for("../.."), "Untitled");
        assert_eq!(file_stem_for(" \n "), "Untitled");
        assert!(file_stem_for(&"\u{e9}".repeat(200)).len() <= 120);
    }

    #[test]
    fn a_choice_that_is_not_a_whole_number_is_refused() {
        let read = |value: &str| Choices::number::<u8>("--colours", Some(&value.to_owned()));
        assert_eq!(read("12"), Ok(12));
        for wrong in ["0", "-3", "many", "300"] {
            assert!(read(wrong).unwrap_err().contains("--colours"), "{wrong}");
        }
        assert!(Choices::number::<u16>("--stitches", None).is_err());
    }
}

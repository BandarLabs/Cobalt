//! What happens as each part of a pack arrives.
//!
//! Nothing here waits. Something is asked for, the callback returns, and the
//! answer is taken from there when it comes, which is why each of the longer
//! jobs keeps what it has so far in a value of its own.

use super::article::{Article, Target};
use super::files::{Source, Want};
use super::library::{has_word, Library};
use super::saved::{Here, MAX_TRAIL};
use super::{is_needed, screens, App, Finding, Going, How, Reading, Tab, View, Wide};
use crate::pack::{
    self, chunk_slice, fold, picture_slice, unpack, Article as Record, Block, Entry, Header, Meta,
    Section, Slice, HEADER, MAX_CHUNK, MAX_CONTENTS, MAX_INDEX, MAX_META, MAX_TITLE_BLOCK,
};
use kobo_bookview::BookView;
use kobo_read::Memory;
use kobo_sdk::Context;

/// How many titles are in memory for a page of them, which is more than fits
/// on any panel.
pub(super) const WINDOW: u32 = 32;
/// How many titles a search through all of them stops at.
pub(super) const MAX_FOUND: usize = 100;
/// How many parts of one article are gone through to look for a heading.
const MAX_PARTS: usize = 64;
/// How many pictures come before the page is measured again for the first
/// time, so that the ones on the first page are not waited for by the last.
const FIRST_PICTURES: usize = 3;
/// The largest picture the converter writes is well under this.
const MAX_PICTURE: u32 = 4 * 1024 * 1024;

/// A pack that is being opened.
#[derive(Debug)]
pub(crate) struct Opening {
    source: Source,
    /// Where to be once it is open.
    here: Option<Here>,
    header: Option<Header>,
    meta: Option<Meta>,
    index: Option<Vec<Block>>,
    contents: Option<Vec<Entry>>,
}

impl App {
    /// Opens a pack, and goes to `here` in it.
    pub(super) fn open(&mut self, context: &mut Context, source: Source, here: Option<Here>) {
        self.close_article(context);
        self.library = None;
        self.going = None;
        self.finding = None;
        self.trail.clear();
        self.files.turn_to(Some(source.clone()));
        self.opening = Some(Opening {
            source,
            here,
            header: None,
            meta: None,
            index: None,
            contents: None,
        });
        let header = Slice {
            offset: 0,
            length: u32::try_from(HEADER).unwrap_or(u32::MAX),
        };
        self.ask(context, Want::Header, header);
    }

    fn ask(&mut self, context: &mut Context, want: Want, slice: Slice) {
        self.files.ask(context, want, slice);
        while let Some((want, bytes)) = self.files.at_hand() {
            self.got(context, want, &bytes);
        }
    }

    /// Takes a part that has come. No bytes at all is a part that could not
    /// be read, and is found out here like any other damage.
    pub(super) fn got(&mut self, context: &mut Context, want: Want, bytes: &[u8]) {
        let taken = match want {
            Want::Header | Want::Facts | Want::Index | Want::Contents => {
                self.opened(context, want, bytes)
            }
            Want::Record(_) | Want::ChunkPlace(_) | Want::Chunk(_) => {
                self.nearer(context, want, bytes)
            }
            Want::Titles(block) => self.titled(context, block, bytes),
            Want::PictureRecord(number) => {
                self.placed(context, number, bytes);
                Ok(())
            }
            Want::Picture(number) => {
                self.pictured(context, number, bytes);
                Ok(())
            }
        };
        if taken.is_err() && is_needed(want) {
            self.failed(context);
        }
    }

    /// Says that something could not be read, on a screen that still works.
    fn failed(&mut self, context: &mut Context) {
        self.files.forget();
        self.going = None;
        self.finding = None;
        let one = self.kind().one();
        if let Some(opening) = self.opening.take() {
            let title = screens::opening(&self.title_of(&opening.source), 60);
            self.close(context);
            self.notice = Some(match opening.source {
                Source::Shelf(..) => format!(
                    "\u{201c}{title}\u{201d} could not be opened. The file is damaged or incomplete. \
                     Send it again."
                ),
                Source::Built(_) => format!(
                    "The sample could not be opened. Remove {name} and install it again from \
                     the Store.",
                    name = self.words.name
                ),
            });
        } else {
            let message = format!(
                "Part of this {one} could not be read. Send the {one} again if it keeps happening."
            );
            // Said over the article when the tap was on a link in it.
            let reader = (self.view == View::Article)
                .then_some(self.reading.as_mut())
                .flatten()
                .and_then(|reading| reading.view.reader_mut());
            if let Some(reader) = reader {
                reader.report(message);
            } else {
                self.notice = Some(message);
            }
            match &mut self.view {
                View::Wide(wide) => wide.done = true,
                // Drawn again, the list would ask for the same part again.
                View::Run(_) => self.view = self.under.pop().unwrap_or_else(screens::home),
                _ => {}
            }
        }
        self.show(context);
    }

    fn title_of(&self, source: &Source) -> String {
        self.packs
            .iter()
            .flatten()
            .find(|pack| pack.source == *source)
            .map(|pack| pack.title.clone())
            .or_else(|| {
                let mut samples = self.words.samples.iter();
                let sample = samples.find(|sample| Source::Built(sample.bytes) == *source)?;
                Some(sample.title.to_owned())
            })
            .unwrap_or_default()
    }

    fn opened(&mut self, context: &mut Context, want: Want, bytes: &[u8]) -> Result<(), String> {
        let Some(opening) = &mut self.opening else {
            return Ok(());
        };
        if want == Want::Header {
            let header = Header::decode(bytes, opening.source.size())?;
            opening.header = Some(header);
            let contents = header.section(Section::Contents);
            if contents.length == 0 {
                opening.contents = Some(Vec::new());
            }
            for (want, section) in [
                (Want::Facts, Section::Meta),
                (Want::Index, Section::Index),
                (Want::Contents, Section::Contents),
            ] {
                let slice = header.section(section);
                if want != Want::Contents || slice.length > 0 {
                    self.ask(context, want, slice);
                }
            }
            return Ok(());
        }
        let Some(header) = opening.header else {
            return Ok(());
        };
        match want {
            Want::Facts => opening.meta = Some(Meta::decode(&unpack(bytes, MAX_META)?)?),
            Want::Index => {
                opening.index = Some(pack::decode_index(&unpack(bytes, MAX_INDEX)?, &header)?);
            }
            _ => {
                opening.contents = Some(pack::decode_contents(&unpack(bytes, MAX_CONTENTS)?)?);
            }
        }
        if opening.meta.is_none() || opening.index.is_none() || opening.contents.is_none() {
            return Ok(());
        }
        let Some(Opening {
            source,
            here,
            meta: Some(meta),
            index: Some(index),
            contents: Some(contents),
            ..
        }) = self.opening.take()
        else {
            return Ok(());
        };
        self.library = Some(Library::new(source, header, meta, index, contents));
        self.arrive(context, here);
        Ok(())
    }

    /// Shows a pack that has just been opened, where the owner left it.
    fn arrive(&mut self, context: &mut Context, here: Option<Here>) {
        let here = here.unwrap_or_default();
        let tab = Tab::ALL
            .get(usize::from(here.tab))
            .copied()
            .unwrap_or_default();
        self.under = vec![View::Packs { page: 0 }];
        self.view = View::Home {
            tab,
            branch: None,
            page: 0,
        };
        self.trail = here.trail;
        if let Some(stop) = here.reading {
            // The list is not shown on the way to the article: on this panel
            // it would be a second full screen drawn for nothing.
            let target = Target {
                article: stop.article,
                fragment: String::new(),
            };
            self.go(
                context,
                Going {
                    memory: Some(stop.memory),
                    title: Some(stop.title),
                    ..Going::to(target, How::Resumed)
                },
            );
            return;
        }
        self.save_here(context);
        self.show(context);
    }

    /// Sets out for an article.
    pub(super) fn go(&mut self, context: &mut Context, going: Going) {
        self.files.forget();
        self.finding = None;
        let record = self
            .library
            .as_ref()
            .and_then(|library| library.header.article(going.target.article));
        let number = going.target.article;
        self.going = Some(going);
        match record {
            Some(slice) => self.ask(context, Want::Record(number), slice),
            None => self.gone(context),
        }
    }

    /// Looks by its title for an article whose number is no longer its own.
    fn gone(&mut self, context: &mut Context) {
        match self.going.take() {
            Some(mut going) if going.title.is_some() => {
                let title = going.title.take().unwrap_or_default();
                self.find(context, Finding::Open { title, going });
            }
            _ => self.failed(context),
        }
    }

    /// Takes one more step towards the article.
    fn nearer(&mut self, context: &mut Context, want: Want, bytes: &[u8]) -> Result<(), String> {
        let (Some(going), Some(library)) = (&mut self.going, &mut self.library) else {
            return Ok(());
        };
        let next = match want {
            Want::Record(number) if number == going.target.article => {
                let record = Record::decode(bytes)?;
                going.record = Some(record);
                if matches!(&library.chunk, Some((held, _)) if *held == record.chunk) {
                    None
                } else {
                    let slice = library.header.chunk(record.chunk);
                    Some((Want::ChunkPlace(record.chunk), slice.ok_or("no chunk")?))
                }
            }
            Want::ChunkPlace(chunk) => {
                Some((Want::Chunk(chunk), chunk_slice(bytes, &library.header)?))
            }
            Want::Chunk(chunk) => {
                library.chunk = Some((chunk, unpack(bytes, MAX_CHUNK)?));
                None
            }
            _ => return Ok(()),
        };
        match next {
            Some((want, slice)) => {
                self.ask(context, want, slice);
                Ok(())
            }
            None => self.there(context),
        }
    }

    /// Opens the article, whose text is now in memory.
    fn there(&mut self, context: &mut Context) -> Result<(), String> {
        let (Some(mut going), Some(library)) = (self.going.take(), &self.library) else {
            return Ok(());
        };
        let (Some(record), Some((_, chunk))) = (going.record, &library.chunk) else {
            return Ok(());
        };
        let (title, html) = record.body(chunk)?;
        if going.title.as_ref().is_some_and(|wanted| wanted != title) {
            self.going = Some(going);
            self.gone(context);
            return Ok(());
        }
        let title = title.to_owned();
        let number = going.target.article;
        let metrics = context.metrics();
        let made = super::article::article(
            &title,
            html,
            number,
            record.next != 0 || !going.earlier.is_empty(),
            &metrics,
        );
        let fragment = std::mem::take(&mut going.target.fragment);
        let block = made.document.anchors.get(&fragment).copied();
        if !fragment.is_empty()
            && block.is_none()
            && record.next != 0
            && going.earlier.len() < MAX_PARTS
        {
            // The heading is further on, in the next part of the article.
            going.earlier.push(number);
            going.target = Target {
                article: record.next,
                fragment,
            };
            going.record = None;
            self.go(context, going);
            return Ok(());
        }

        if !fragment.is_empty() && block.is_none() && !going.earlier.is_empty() {
            // It is in none of them. The beginning is the honest place then.
            let first = Target {
                article: going.earlier[0],
                fragment: String::new(),
            };
            self.go(context, Going::to(first, going.how));
            return Ok(());
        }

        self.show_article(context, going, &title, record, made, block);
        Ok(())
    }

    /// Puts an article on the screen in the place of whatever was there.
    fn show_article(
        &mut self,
        context: &mut Context,
        going: Going,
        title: &str,
        record: Record,
        made: Article,
        block: Option<usize>,
    ) {
        self.leave_place(context);
        match going.how {
            How::Listed => self.trail.clear(),
            How::Linked => {
                let stop = self.stop();
                self.trail.extend(stop);
                if self.trail.len() > MAX_TRAIL {
                    self.trail.remove(0);
                }
            }
            How::Turned | How::Returned | How::Resumed => {}
        }
        self.close_article(context);
        let kept = self.kept(title);
        let mut memory = remembered(going.how, kept, going.memory);
        if let Some(block) = block {
            memory.at = u32::try_from(block).unwrap_or(0);
            memory.within = 0;
        }
        memory.scale = self.here.scale;
        memory.full_page = self.here.full_page;
        memory.light = None;
        self.reading = Some(Reading {
            view: BookView::new().sweeping().keeping_copies(),
            number: going.target.article,
            title: title.to_owned(),
            links: made.links,
            record,
            earlier: going.earlier,
            pictures: 0,
            unmeasured: 0,
        });
        self.start_reading(context, made.document, memory);
        self.enter(View::Article);
        self.save_here(context);
        self.show(context);
        // After the page is drawn: the runtime puts its question over it.
        self.stay_awake(context);
        self.ask_for_pictures(context);
    }

    /// The place reached in an article when it was last read.
    fn kept(&self, title: &str) -> Option<Memory> {
        let library = self.library.as_ref()?.kept_as();
        self.places
            .iter()
            .flatten()
            .find(|place| place.library == library && place.stop.title == title)
            .map(|place| place.stop.memory.clone())
    }

    fn start_reading(
        &mut self,
        context: &mut Context,
        document: kobo_doc::Document,
        memory: Memory,
    ) {
        if let Some(reading) = &mut self.reading {
            reading.view.set_line_ends(self.here.ends);
            reading.view.open_incremental(context, document, memory);
        }
    }

    fn ask_for_pictures(&mut self, context: &mut Context) {
        let (Some(reading), Some(library)) = (&mut self.reading, &self.library) else {
            return;
        };
        let records: Vec<(u32, Slice)> = reading
            .view
            .missing_pictures()
            .iter()
            .filter_map(|name| {
                let (number, _) = pack::link_target(name)?;
                Some((number, library.header.picture(number)?))
            })
            .collect();
        reading.pictures = records.len();
        reading.unmeasured = 0;
        for (number, slice) in records {
            self.ask(context, Want::PictureRecord(number), slice);
        }
    }

    fn placed(&mut self, context: &mut Context, number: u32, bytes: &[u8]) {
        let Some(library) = &self.library else {
            return;
        };
        let slice = picture_slice(bytes, &library.header)
            .ok()
            .filter(|slice| slice.length > 0 && slice.length <= MAX_PICTURE);
        match slice {
            Some(slice) => self.ask(context, Want::Picture(number), slice),
            None => self.pictured(context, number, &[]),
        }
    }

    /// Gives the page a picture, and measures it again when enough have come.
    fn pictured(&mut self, context: &mut Context, number: u32, bytes: &[u8]) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        let took = reading
            .view
            .provide_picture(&format!("@{number}"), bytes.to_vec());
        reading.unmeasured += usize::from(took);
        reading.pictures = reading.pictures.saturating_sub(1);
        let done = reading.pictures == 0;
        if (done || reading.unmeasured == FIRST_PICTURES)
            && reading.view.settle_pictures(context)
            && self.view == View::Article
        {
            self.show(context);
        }
    }

    /// Looks a title up.
    pub(super) fn find(&mut self, context: &mut Context, finding: Finding) {
        self.files.forget();
        self.going = None;
        self.finding = Some(finding);
        self.seek(context);
    }

    /// Goes on with looking a title up, as far as the titles in memory reach.
    fn seek(&mut self, context: &mut Context) {
        let (Some(finding), Some(library)) = (&self.finding, &self.library) else {
            return;
        };
        let asked = match finding {
            Finding::Show { asked } => asked,
            Finding::Open { title, .. } => title,
        };
        let key = fold(asked);
        let block = library.block_for(&key);
        if library.meta.titles > 0 && !library.holds(block) {
            self.ask_for_titles(context, block);
            return;
        }
        let place = library.place_for(&key);
        if let Some(block) = library.missing(place, place.saturating_add(WINDOW)) {
            self.ask_for_titles(context, block);
            return;
        }
        match self.finding.take() {
            Some(Finding::Show { asked }) => self.found(context, asked, key, place),
            Some(Finding::Open { title, mut going }) => {
                let article = (place..place.saturating_add(WINDOW))
                    .map_while(|place| library.title(place))
                    .find(|known| known.fragment.is_empty() && known.title == title)
                    .map(|known| known.article);
                if let Some(article) = article {
                    going.target.article = article;
                    going.record = None;
                    self.go(context, going);
                } else {
                    self.missing(context, &title);
                }
            }
            None => {}
        }
    }

    /// Says that an article is no longer in the pack, on the list it would
    /// have been opened from.
    fn missing(&mut self, context: &mut Context, title: &str) {
        self.close_article(context);
        self.trail.clear();
        if self.view == View::Article {
            self.view = self.under.pop().unwrap_or_else(screens::home);
        }
        self.notice = Some(format!(
            "\u{201c}{title}\u{201d} is not in this copy of the {one}.",
            one = self.kind().one()
        ));
        self.save_here(context);
        self.show(context);
    }

    /// Shows the titles that begin as asked, or looks inside every title when
    /// none does.
    fn found(&mut self, context: &mut Context, asked: String, key: String, place: u32) {
        let begins = self
            .library
            .as_ref()
            .and_then(|library| library.title(place))
            .is_some_and(|title| fold(&title.title).starts_with(&key));
        // A second search takes the place of the first rather than going on
        // top of it, so that Back leaves searching in one step.
        if matches!(self.view, View::Run(_) | View::Wide(_)) {
            self.view = self.under.pop().unwrap_or_else(screens::home);
        }
        if begins {
            self.enter(View::Run(super::Run {
                heading: asked,
                key: Some(key),
                starts: vec![place],
            }));
            self.show(context);
        } else {
            self.look_inside(context, asked);
        }
    }

    /// Begins looking for a word inside every title.
    pub(super) fn look_inside(&mut self, context: &mut Context, asked: String) {
        self.files.forget();
        self.enter(View::Wide(Wide {
            key: fold(&asked),
            asked,
            ..Wide::default()
        }));
        self.show(context);
        self.look_on(context);
    }

    /// Asks for the next block of titles to look through.
    fn look_on(&mut self, context: &mut Context) {
        let (View::Wide(wide), Some(library)) = (&mut self.view, &self.library) else {
            return;
        };
        match library.index.get(wide.block) {
            Some(block) if wide.found.len() < MAX_FOUND => {
                let (at, slice) = (wide.block, block.slice);
                self.ask(context, Want::Titles(at), slice);
            }
            _ => {
                wide.done = true;
                self.show(context);
            }
        }
    }

    /// Takes a block of titles.
    fn titled(&mut self, context: &mut Context, block: usize, bytes: &[u8]) -> Result<(), String> {
        let titles = pack::titles(&unpack(bytes, MAX_TITLE_BLOCK)?)?;
        let Some(library) = &mut self.library else {
            return Ok(());
        };
        if let View::Wide(wide) = &mut self.view {
            if !wide.done && wide.block == block {
                let count = library.index.len();
                wide.found.extend(
                    titles
                        .into_iter()
                        .filter(|title| has_word(&title.title, &wide.key)),
                );
                wide.found.truncate(MAX_FOUND);
                wide.block += 1;
                // Drawn a tenth at a time: a panel that is redrawn for every
                // block spends longer drawing than looking.
                let tenth = |block: usize| block * 10 / count.max(1);
                let moved = tenth(wide.block) != tenth(block);
                if moved && wide.block < count {
                    self.show(context);
                }
                self.look_on(context);
                return Ok(());
            }
        }
        library.keep(block, titles);
        if self.finding.is_some() {
            self.seek(context);
        } else {
            self.show(context);
        }
        Ok(())
    }

    fn ask_for_titles(&mut self, context: &mut Context, block: usize) {
        let slice = self
            .library
            .as_ref()
            .and_then(|library| library.index.get(block))
            .map(|block| block.slice);
        if let Some(slice) = slice {
            self.ask(context, Want::Titles(block), slice);
        }
    }

    /// Asks for the titles the list on the screen needs. Returns whether they
    /// are still to come, and so whether to leave the last screen up.
    pub(super) fn awaits_titles(&mut self, context: &mut Context) -> bool {
        let (View::Run(run), Some(library)) = (&self.view, &self.library) else {
            return false;
        };
        let start = run.starts.last().copied().unwrap_or(0);
        match library.missing(start, start.saturating_add(WINDOW)) {
            Some(block) => {
                self.ask_for_titles(context, block);
                true
            }
            None => false,
        }
    }
}

/// Where to be in an article, from what is known of the last time it was read
/// and from how it is being opened now.
///
/// Its marks are always the ones kept last. A trail holds an article as it
/// was when it was left, and a highlight made since would be lost with it.
fn remembered(how: How, kept: Option<Memory>, asked: Option<Memory>) -> Memory {
    if how == How::Resumed {
        return asked.or(kept).unwrap_or_default();
    }
    let mut memory = kept.unwrap_or_default();
    match asked {
        Some(asked) => (memory.at, memory.within) = (asked.at, asked.within),
        // Picked from a list, an article goes on where it was left. Followed
        // from a link or a page before it, it starts at its beginning.
        None if how == How::Listed => {}
        None => (memory.at, memory.within) = (0, 0),
    }
    memory
}

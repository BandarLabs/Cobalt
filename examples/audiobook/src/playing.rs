//! The player as a drawn page: the cover with room around it, the controls
//! under that, one thin line for the whole book, and what is being heard on
//! what along the foot.
//!
//! The player itself belongs to the platform and says everything there is to
//! say in the screen it lays out. What is drawn here is read off that screen,
//! so a word is the same word on both and there is one place that decides
//! it, and a tap does here what it does there. A reader held sideways or read
//! at a large text size has that screen as it is, and so does everything the
//! player opens: the chapters, the speed, the sleep timer and the headphones.

use super::plan::EDGE;
use super::shelf::{accent, seek_action, thousandths, BLACK, QUIET};
use super::{action_id, Audiobook, Stage};
use kobo_sdk::audio::{clock, speed_label};
use kobo_sdk::{
    ActionId, Context, Drawing, Glyph, Letters, Node, Part, Room, Screen, ScreenBuilder, SEEK_STEPS,
};

/// The controls of the player, by the names it gives them.
const PLAY: &str = "audio-play";
const BACK: &str = "audio-back-30";
const FORWARD: &str = "audio-forward-30";
const CHAPTER_BACK: &str = "audio-chapter-back";
const CHAPTER_FORWARD: &str = "audio-chapter-forward";
const QUIETER: &str = "audio-volume-down";
const LOUDER: &str = "audio-volume-up";
const OUTPUT: &str = "audio-output";
const CHAPTERS: &str = "audio-chapters";
const SPEED: &str = "audio-speed";
const SLEEP: &str = "audio-sleep";

/// What the player says, as its own screen has it.
#[derive(Debug, Default, Eq, PartialEq)]
struct Said {
    /// What went wrong, or came to an end.
    notice: Option<String>,
    title: String,
    author: String,
    chapter: Option<String>,
    sleep: Option<String>,
    position: String,
    /// None where there is nothing to play on, and so no controls.
    volume: Option<String>,
    output: String,
}

impl Said {
    /// `None` for a screen that is not the player's own, or that no longer
    /// says what this looks for, which is then shown as it is.
    fn on(screen: &Screen) -> Option<Self> {
        let named = ScreenBuilder::new("audio-player").build().id;
        if screen.id != named {
            return None;
        }
        let mut said = Self::default();
        said.read(&screen.nodes);
        (!said.title.is_empty() && !said.position.is_empty() && !said.output.is_empty())
            .then_some(said)
    }

    fn read(&mut self, nodes: &[Node]) {
        for node in nodes {
            match node {
                Node::Banner { text, .. } => self.notice = Some(text.clone()),
                Node::Heading { text, .. } => self.title.clone_from(text),
                Node::Secondary { text, .. } => self.author.clone_from(text),
                Node::Facts { entries, .. } => {
                    for (label, value) in entries {
                        match label.as_str() {
                            "Chapter" => self.chapter = Some(value.clone()),
                            "Sleep" => self.sleep = Some(value.clone()),
                            _ => {}
                        }
                    }
                }
                Node::Section { title, value, .. } => match (title.as_str(), value) {
                    ("Position", Some(value)) => self.position.clone_from(value),
                    ("Volume", value) => self.volume.clone_from(value),
                    _ => {}
                },
                Node::Rows { rows, .. } => {
                    for row in rows {
                        if row.action == action_id(OUTPUT) {
                            self.output.clone_from(&row.summary);
                        }
                    }
                }
                Node::Band { slots, .. } => {
                    for slot in slots {
                        self.read(&slot.nodes);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Everything the page is drawn from but the cover.
#[derive(Debug)]
struct Sheet {
    said: Said,
    /// Where it is and how long it is, once that is known.
    place: Option<(u32, u32)>,
    playing: bool,
    /// Whether there are chapters to go between.
    chapters: bool,
    speed: String,
}

/// Where everything on the page is, from the cover down.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Layout {
    cover: Part,
    words: i32,
    /// The middle of the controls, the line, the row under it and the foot.
    controls: i32,
    line: i32,
    more: i32,
    foot: i32,
}

/// As tall as the title over the author may be, with what may have gone wrong
/// under them.
const WORDS: i32 = 172;
const NOTICE: i32 = 80;
/// Half as tall as each row of controls is to a finger.
const REACH: i32 = 60;
/// As wide as the ring on the line.
const RING: i32 = 30;

impl Layout {
    fn of(room: Room, notice: bool) -> Self {
        let words = WORDS + if notice { NOTICE } else { 0 };
        let rows = 2 * REACH + 96 + 2 * REACH + 2 * REACH;
        let down = room.down();
        // The cover has what the rest leaves, and what it does not need goes
        // between things, evenly.
        let side = (down - words - rows - 6 * 24).clamp(260, room.across * 54 / 100);
        let gap = ((down - side - words - rows) / 6).clamp(8, 90);
        let words_at = gap + side + gap;
        let controls = words_at + words + REACH;
        let line = controls + REACH + gap;
        let more = line + 96 + gap / 2 + REACH;
        Self {
            cover: Part::new((room.across - side) / 2, gap, side, side),
            words: words_at,
            controls,
            line,
            more,
            foot: down - gap.min(24) - REACH,
        }
    }
}

/// How far down a tap counts. A control that reaches into the margin along the
/// foot of the panel is not one: a thumb holding the reader rests there.
fn deepest(context: &Context, room: Room) -> i32 {
    let metrics = context.metrics();
    room.down() - metrics.screen_margin() * room.across / metrics.width.max(1) - 1
}

/// Where each control is and what a tap on it does, as far down as `deepest`.
fn controls(room: Room, deepest: i32, at: &Layout, sheet: &Sheet) -> Vec<(Part, String)> {
    let middle = room.across / 2;
    let around = |x: i32, y: i32, half: i32| Part::new(x - half, y - REACH, half * 2, REACH * 2);
    let mut all = Vec::new();
    if sheet.said.volume.is_some() {
        for (part, name) in transport(sheet.chapters) {
            all.push((around(middle + part, at.controls, 84), name.to_owned()));
        }
        all.push((
            Part::new(EDGE - 24, at.more - REACH, 108, 2 * REACH),
            QUIETER.to_owned(),
        ));
        all.push((
            Part::new(EDGE + 168, at.more - REACH, 108, 2 * REACH),
            LOUDER.to_owned(),
        ));
        all.push((around(middle, at.more, 90), SPEED.to_owned()));
        let sleep = middle + 110;
        all.push((
            Part::new(sleep, at.more - REACH, room.across - sleep, 2 * REACH),
            SLEEP.to_owned(),
        ));
    }
    if sheet.place.is_some() {
        let wide = room.across - 2 * EDGE;
        for step in 0..SEEK_STEPS {
            let (from, to) = (wide * step / SEEK_STEPS, wide * (step + 1) / SEEK_STEPS);
            all.push((
                Part::new(EDGE + from, at.line - 20, to - from, RING + 40),
                seek_action(step),
            ));
        }
    }
    let half = foot_split(room.across);
    let top = at.foot - REACH;
    let tall = (2 * REACH).min(deepest - top);
    all.push((Part::new(0, top, half, tall), CHAPTERS.to_owned()));
    all.push((
        Part::new(half, top, room.across - half, tall),
        OUTPUT.to_owned(),
    ));
    all
}

/// Where the foot is shared between the chapter and the headphones.
const fn foot_split(across: i32) -> i32 {
    across * 56 / 100
}

/// The controls of a row, each by how far it is from the middle of the page.
fn transport(chapters: bool) -> Vec<(i32, &'static str)> {
    if chapters {
        vec![
            (-376, CHAPTER_BACK),
            (-188, BACK),
            (0, PLAY),
            (188, FORWARD),
            (376, CHAPTER_FORWARD),
        ]
    } else {
        vec![(-240, BACK), (0, PLAY), (240, FORWARD)]
    }
}

/// Sets up to `most` lines of `words` about the middle of the page. Gives
/// back where the next line would go.
fn centred(
    page: &mut Drawing,
    mut y: i32,
    words: &str,
    (letters, size): (Letters, i32),
    most: usize,
    ink: [u8; 3],
) -> i32 {
    let room = page.across() - 2 * EDGE - 40;
    let mut lines: Vec<String> = Vec::new();
    for word in words.split_whitespace() {
        let full = lines.len() == most;
        match lines.last_mut() {
            // The last line there is room for takes the rest, and is cut.
            Some(line) if full || page.width(&format!("{line} {word}"), letters, size) <= room => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    for line in lines {
        let line = page.shortened(&line, letters, size, room);
        let x = (page.across() - page.width(&line, letters, size)) / 2;
        page.words((x, y), &line, letters, size, ink);
        y += size * 124 / 100;
    }
    y
}

/// Three short lines, each after a dot: a list, which is what a tap on the
/// chapter brings up.
fn list_mark(page: &mut Drawing, (x, middle): (i32, i32)) {
    for y in [middle - 12, middle - 2, middle + 8] {
        page.fill(Part::new(x, y, 3, 3), BLACK);
        page.fill(Part::new(x + 9, y, 24, 3), BLACK);
    }
}

impl Audiobook {
    /// The player as a drawn page, or `None` to have it laid out.
    pub(super) fn drawn_player(&mut self, context: &mut Context) -> Option<Screen> {
        if self.stage != Stage::Player || self.unplayable.is_some() || !self.draws_library(context)
        {
            return None;
        }
        let player = self.player.as_ref()?;
        let mut said = Said::on(&player.screen())?;
        let id = self.playing.clone()?;
        // The library, Home and this page call a book by one name.
        if let Some(book) = self.library.iter().flatten().find(|book| book.id == id) {
            said.title = self.title_of(book);
        }
        let place = self.where_in(&id).filter(|_| !player.duration().is_zero());
        if place.is_some() && player.playback() != kobo_sdk::AudioPlaybackState::Loading {
            // Said by the two ends of the line, which change less often.
            said.position.clear();
        }
        let sheet = Sheet {
            place,
            playing: player.is_running(),
            chapters: !player.chapters().is_empty(),
            speed: speed_label(player.speed_percent()),
            said,
        };
        self.say(
            place
                .filter(|_| sheet.playing)
                .map(|(at, _)| (id.clone(), at)),
        );
        let size = context.page_room(true, false);
        let colour = context.panel_shows_colour();
        self.lend(std::iter::once(id.as_str()), colour);
        let at = Layout::of(size, sheet.said.notice.is_some());
        let art = self.art_kept(&id).is_some();
        let key = format!("{size:?}{colour}{id}{art}{sheet:?}");
        let picture = if let Some(picture) = self.placed(&key) {
            picture
        } else {
            let mut page = Drawing::new(size, colour)?;
            self.draw_player(&mut page, &id, &sheet, &at);
            self.put_down(context, key, page)?
        };
        let mut links = self.turning();
        links.extend(
            controls(size, deepest(context, size), &at, &sheet)
                .iter()
                .map(|(part, name)| Drawing::link(size, *part, action_id(name))),
        );
        Some(
            ScreenBuilder::new("audio-player")
                .top_bar("Now playing")
                .owns_back(!self.sent)
                .full_bleed_picture(picture, 500)
                .picture_links(links)
                .build(),
        )
    }

    fn draw_player(&self, page: &mut Drawing, id: &str, sheet: &Sheet, at: &Layout) {
        let ink = accent(page.shows_colour());
        let (said, middle, right) = (&sheet.said, page.across() / 2, page.across() - EDGE);
        self.cover_in(page, at.cover, id, (&said.title, &said.author));

        let y = centred(page, at.words, &said.title, (Letters::Title, 46), 2, BLACK);
        let y = centred(page, y + 10, &said.author, (Letters::Plain, 29), 1, QUIET);
        if let Some(notice) = &said.notice {
            centred(page, y + 10, notice, (Letters::Plain, 29), 2, BLACK);
        }

        if said.volume.is_some() {
            for (aside, name) in transport(sheet.chapters) {
                let x = middle + aside;
                let (glyph, size) = match name {
                    PLAY => {
                        page.play_mark((x, at.controls), 76, sheet.playing, ink);
                        continue;
                    }
                    CHAPTER_BACK => (Glyph::Previous, 68),
                    CHAPTER_FORWARD => (Glyph::Next, 68),
                    BACK => (Glyph::Rewind30, 80),
                    _ => (Glyph::Forward30, 80),
                };
                page.glyph((x - size / 2, at.controls - size / 2), glyph, size, BLACK);
            }
        }

        let read = sheet.place.map_or(0, |(at, of)| thousandths(at, of));
        let line = Part::new(EDGE, at.line, page.across() - 2 * EDGE, RING);
        page.listened(line, read, ink);
        let y = at.line + RING + 16;
        let from = match sheet.place {
            Some((heard, _)) if said.position.is_empty() => clock(heard),
            _ => said.position.clone(),
        };
        page.words((EDGE, y), &from, Letters::Plain, 27, QUIET);
        if let Some((_, of)) = sheet.place {
            page.words_to((right, y), &clock(of), Letters::Plain, 27, QUIET);
        }

        if let Some(volume) = &said.volume {
            let y = at.more - 17;
            page.glyph((EDGE, at.more - 26), Glyph::VolumeDown, 52, BLACK);
            let wide = page.width(volume, Letters::Plain, 29);
            let x = EDGE + 126 - wide / 2;
            page.words((x, y), volume, Letters::Plain, 29, BLACK);
            page.glyph((EDGE + 200, at.more - 26), Glyph::VolumeUp, 52, BLACK);
            let wide = page.width(&sheet.speed, Letters::Plain, 29);
            page.words(
                (middle - wide / 2, y),
                &sheet.speed,
                Letters::Plain,
                29,
                BLACK,
            );
            let sleep = said.sleep.as_deref().unwrap_or("Sleep");
            let sleep = page.shortened(sleep, Letters::Plain, 29, right - middle - 100);
            page.words_to((right, y), &sleep, Letters::Plain, 29, BLACK);
        }

        let y = at.foot - 17;
        let split = foot_split(page.across());
        list_mark(page, (EDGE, at.foot));
        let chapter = said.chapter.as_deref().unwrap_or("Chapters");
        let chapter = page.shortened(chapter, Letters::Plain, 27, split - EDGE - 56 - 20);
        page.words((EDGE + 56, y), &chapter, Letters::Plain, 27, QUIET);
        let output = page.shortened(&said.output, Letters::Plain, 27, right - split - 20 - 48);
        let x = page.words_to((right, y), &output, Letters::Plain, 27, QUIET);
        page.glyph((x - 46, at.foot - 18), Glyph::Bluetooth, 36, BLACK);
    }

    /// A tap on the line of the player. Says whether it was one.
    pub(super) fn on_player_line(&mut self, context: &mut Context, action: ActionId) -> bool {
        let Some(step) = Self::step_of(action).filter(|_| self.stage == Stage::Player) else {
            return false;
        };
        self.moved();
        if let Some(player) = self.player.as_mut() {
            player.seek_to(context, Self::stepped(player.duration(), step));
        }
        self.show(context);
        true
    }
}

#[cfg(test)]
#[path = "playing_tests.rs"]
mod tests;

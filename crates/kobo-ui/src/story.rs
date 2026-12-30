//! Articles shown as a magazine shows them: one with its picture filling the
//! panel and its headline over the foot of it, or two, three or four sharing
//! a page, each set the way its own picture allows.
//!
//! Drawn as one picture rather than laid out as a screen, because nothing in
//! a screen may sit on a photograph: the interface keeps its words on paper,
//! where they can always be read. Here the picture is darkened under the
//! words first, by the same amount whatever was photographed, so white
//! letters read as well over snow as over night.
//!
//! What goes where is the caller's to decide. This knows how a story is set
//! in the space it was given, and says beforehand how large a picture that
//! space wants, so nothing is decoded larger than it is shown.

use super::lettering::{Cut, Style};
use super::wallpaper::{ground, put};
use super::{luma, typesetter, Face, FontSize, Surface};
use kobo_image::Picture;

/// What is set for one article. Anything empty is left out with its space.
#[derive(Clone, Copy, Debug, Default)]
pub struct Story<'a> {
    /// Where it was published, set small above the title.
    pub site: &'a str,
    pub title: &'a str,
    /// How it begins, as much of it as there is room for.
    pub opening: &'a str,
    /// When it was saved, at the foot of a page the article has to itself.
    pub when: &'a str,
}

/// How an article is set in its part of the page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoryLook {
    /// The picture fills the space and the words are over its foot.
    Over,
    /// The picture across the top and the words on paper below it.
    Above,
    /// The words on paper with the picture to the right of them.
    Beside,
    /// Words alone.
    Words,
}

/// Part of a page, in pixels.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StoryArea {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// One article and the part of the page it has.
#[derive(Clone, Debug)]
pub struct StoryCell<'a> {
    pub area: StoryArea,
    pub look: StoryLook,
    /// Its picture, already the size [`StoryArea::art`] gives.
    pub art: Option<Picture>,
    /// What words with no picture are set on. White when there is none, and
    /// the letters are white in their turn on a dark one.
    pub ground: Option<[u8; 3]>,
    pub story: Story<'a>,
}

impl StoryArea {
    /// Where a picture of `shape` goes when this area is set as `look`, on a
    /// page `page` across, or `None` where no picture goes.
    ///
    /// Above and beside the words the space follows the picture, within what
    /// still leaves the words theirs, so little of it is cropped away.
    #[must_use]
    pub fn art(self, look: StoryLook, page: u32, shape: (u32, u32)) -> Option<Self> {
        let (wide, tall) = (shape.0.max(1), shape.1.max(1));
        match look {
            StoryLook::Words => None,
            StoryLook::Over => Some(self),
            StoryLook::Above => {
                let height =
                    u32::try_from(u64::from(self.width) * u64::from(tall) / u64::from(wide))
                        .unwrap_or(u32::MAX);
                let least = self.height * 30 / 100;
                Some(Self {
                    height: height.clamp(least, self.height * 54 / 100),
                    ..self
                })
            }
            StoryLook::Beside => {
                let edge = page * 60 / 1000;
                let pad = (self.height / 9).min(page * 42 / 1000);
                let height = self.height.saturating_sub(2 * pad).max(1);
                let width = u32::try_from(u64::from(height) * u64::from(wide) / u64::from(tall))
                    .unwrap_or(u32::MAX);
                let width = width.clamp(self.width * 24 / 100, self.width * 42 / 100);
                Some(Self {
                    x: (self.x + self.width).saturating_sub(edge + width),
                    y: self.y + pad,
                    width,
                    height,
                })
            }
        }
    }
}

const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];
/// The site and the opening, a step back from the title in both papers.
const PALE: [u8; 3] = [238; 3];
const DIM: [u8; 3] = [221; 3];
const DARK: [u8; 3] = [34; 3];
const QUIET: [u8; 3] = [85; 3];
const HAIR: [u8; 3] = [170; 3];

/// The three tones of words on one ground: the title, the opening, the site.
type Inks = [[u8; 3]; 3];
const ON_PAPER: Inks = [BLACK, DARK, QUIET];
/// A tint takes contrast from the paper, so the quiet tones give up less.
const ON_TINT: Inks = [BLACK, [17; 3], [51; 3]];
const ON_DARK: Inks = [WHITE, PALE, DIM];

fn inks(ground: Option<[u8; 3]>) -> Inks {
    match ground.map(luma) {
        None => ON_PAPER,
        Some(light) if light < 128 => ON_DARK,
        Some(_) => ON_TINT,
    }
}

/// Title capitals, largest first, in thousandths of the page's width. Each
/// part of a page starts as far down this list as its size allows.
const TITLES: [i32; 12] = [98, 86, 75, 68, 60, 52, 45, 38, 33, 29, 25, 22];

/// How dark the picture is made under the words, of one. Short of black, so
/// the picture carries on down to the edge instead of stopping at a panel.
const SHADE: f32 = 0.86;

/// The sizes of the small lines, which follow the text size the owner reads
/// at. The title does not: it is as large as the page allows already.
fn cap(size: FontSize, face: Face) -> i32 {
    typesetter()
        .and_then(|type_| type_.cap_height(size, face))
        .unwrap_or(20)
        .max(8)
}

/// Draws the page. `place` says where in the shelf it is and goes at the foot
/// on the right.
///
/// `None` only when the size is one no picture can have.
#[must_use]
pub fn draw_stories(
    (width, height): (u32, u32),
    colour: bool,
    cells: Vec<StoryCell>,
    place: &str,
) -> Option<Picture> {
    let across = i32::try_from(width).ok()?;
    let down = i32::try_from(height).ok()?;
    let mut surface = Surface::new(width as usize, height as usize);
    ground(&mut surface, colour, WHITE);
    // A page wider than it is tall sets its type by its height, as every
    // drawn wallpaper does, or a headline alone would fill it.
    let page = across.min(down * 76 / 100);
    let margin = page * 60 / 1000;
    let foot = Style::new(Face::Text, Cut::Regular, cap(FontSize::Caption, Face::Text));
    let alone = cells.len() == 1;
    // A page several share leaves a strip for this line, and it goes in the
    // middle of that, clear of a tint that ends where the strip begins.
    let ends = cells
        .iter()
        .map(|cell| cell.area.y + cell.area.height)
        .max();
    let strip = down - i32::try_from(ends.unwrap_or(0)).unwrap_or(down);
    let base = if alone {
        down - margin * 85 / 100
    } else {
        down - (strip - foot.cap) / 2
    };
    let tone = if alone && cells[0].look == StoryLook::Over && cells[0].art.is_some() {
        DIM
    } else if alone {
        inks(cells[0].ground)[2]
    } else {
        QUIET
    };
    let dates = if alone {
        cells[0].story.when.to_owned()
    } else {
        String::new()
    };
    rules(&mut surface, &cells, margin);
    for cell in cells {
        let mut set = Setting {
            surface: &mut surface,
            page,
            margin,
            alone,
            until: base - foot.cap * 3,
        };
        set.cell(cell);
    }
    let right = across - margin - foot.width(place);
    foot.draw(&mut surface, place, (right, base), tone);
    let when = foot.shortened(&dates, right - margin - foot.cap * 2, false);
    foot.draw(&mut surface, &when, (margin, base), tone);
    match surface.chroma {
        Some(rgb) => Picture::from_rgb(width, height, rgb),
        None => Picture::from_grey(width, height, surface.pixels),
    }
    .ok()
}

/// How far apart, in pixels, two parts of a page still count as touching.
const NEAR: u32 = 24;

/// A hairline between parts of the page that are both words on paper. Where
/// a picture ends the space already ends with it.
fn rules(surface: &mut Surface, cells: &[StoryCell], margin: i32) {
    let paper = |cell: &StoryCell| {
        matches!(cell.look, StoryLook::Words | StoryLook::Beside) && cell.ground.is_none()
    };
    let edge = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    for cell in cells.iter().filter(|cell| paper(cell)) {
        let area = cell.area;
        let above = cells.iter().any(|other| {
            other.look != StoryLook::Over
                && other.ground.is_none()
                && area.y > other.area.y
                && area.y.abs_diff(other.area.y + other.area.height) <= NEAR
                && other.area.x < area.x + area.width
                && area.x < other.area.x + other.area.width
        });
        if above {
            let from = edge(area.x) + margin;
            for x in from..edge(area.x + area.width) - margin {
                put(surface, x, edge(area.y), HAIR, 255);
                put(surface, x, edge(area.y) + 1, HAIR, 255);
            }
        }
        let beside = cells.iter().any(|other| {
            paper(other)
                && area.x > other.area.x
                && area.x.abs_diff(other.area.x + other.area.width) <= NEAR
                && other.area.y == area.y
        });
        if beside {
            for y in edge(area.y) + margin..edge(area.y + area.height) - margin {
                put(surface, edge(area.x), y, HAIR, 255);
                put(surface, edge(area.x) + 1, y, HAIR, 255);
            }
        }
    }
}

struct Set {
    title: Style,
    lines: Vec<String>,
    opening: Vec<String>,
}

/// The room words have: where they start, how wide a line is, how far down.
#[derive(Clone, Copy)]
struct Room {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// The largest title a part of the page starts from, and how many lines of
/// it and of the opening there may be.
#[derive(Clone, Copy)]
struct Measure {
    largest: i32,
    title: usize,
    opening: usize,
}

struct Setting<'a> {
    surface: &'a mut Surface,
    page: i32,
    margin: i32,
    alone: bool,
    /// Where the page's own foot begins, on a page with one article.
    until: i32,
}

impl Setting<'_> {
    fn small(&self) -> Style {
        let size = if self.alone {
            FontSize::Note
        } else {
            FontSize::Caption
        };
        Style::new(Face::Text, Cut::Heavy, cap(size, Face::Text))
    }

    fn body(narrow: bool) -> Style {
        let size = if narrow {
            FontSize::Note
        } else {
            FontSize::Body
        };
        Style::new(Face::Reading, Cut::Regular, cap(size, Face::Reading))
    }

    fn cell(&mut self, cell: StoryCell) {
        let StoryCell {
            area,
            look,
            art,
            ground,
            story,
        } = cell;
        let page = u32::try_from(self.page).unwrap_or(1);
        let place = art
            .as_ref()
            .and_then(|art| area.art(look, page, (art.width(), art.height())))
            .filter(|place| {
                art.as_ref()
                    .is_some_and(|art| (art.width(), art.height()) == (place.width, place.height))
            });
        let edge = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
        let (x, y) = (edge(area.x), edge(area.y));
        let (width, height) = (edge(area.width), edge(area.height));
        let narrow = width < self.page * 7 / 10;
        // A column's own margins are narrower: the space between two of them
        // is both of theirs together.
        let pad = if narrow {
            self.margin * 7 / 10
        } else {
            self.margin
        };
        match (look, art.zip(place)) {
            (StoryLook::Over, Some((art, _))) => {
                let measure = Measure {
                    largest: match (self.alone, narrow) {
                        (true, _) => 68,
                        (_, true) => 38,
                        _ => 52,
                    },
                    title: 4,
                    opening: match height * 100 / self.page {
                        86.. => 3,
                        70..=85 => 2,
                        // Any more, and it is a caption with a picture
                        // behind it.
                        _ => 1,
                    },
                };
                let foot = if self.alone {
                    height + y - self.until
                } else {
                    pad
                };
                self.over(art, story, (x, y, width, height), (pad, foot), measure);
            }
            (StoryLook::Above, Some((art, place))) => {
                let shown = edge(place.height);
                self.blit(art, (x, y));
                let room = Room {
                    x: x + pad,
                    y: y + shown + self.margin / 2,
                    width: width - 2 * pad,
                    height: height - shown - self.margin / 2,
                };
                let measure = Measure {
                    largest: if narrow { 33 } else { 52 },
                    title: 5,
                    opening: 9,
                };
                self.words(story, room, measure, Self::body(narrow), ON_PAPER, false);
            }
            (StoryLook::Beside, Some((art, place))) => {
                let at = (edge(place.x), edge(place.y));
                self.blit(art, at);
                let room = Room {
                    x: x + pad,
                    y: at.1,
                    width: at.0 - x - pad - self.margin * 7 / 10,
                    height: edge(place.height),
                };
                let measure = Measure {
                    largest: if height > self.page / 2 { 45 } else { 33 },
                    title: 5,
                    opening: 7,
                };
                self.words(story, room, measure, Self::body(true), ON_PAPER, false);
            }
            _ if self.alone => {
                let top = height * 15 / 100;
                let room = Room {
                    x: x + pad,
                    y: y + top,
                    width: width - 2 * pad,
                    height: self.until - top,
                };
                let measure = Measure {
                    largest: 98,
                    title: 5,
                    opening: 12,
                };
                self.fill((x, y, width, height), ground);
                self.words(story, room, measure, Self::body(false), inks(ground), true);
            }
            _ => {
                let lead = self.margin * 8 / 10;
                let room = Room {
                    x: x + pad,
                    y: y + lead,
                    width: width - 2 * pad,
                    height: height - lead - self.margin / 3,
                };
                let measure = Measure {
                    largest: match (narrow, height > self.page / 2) {
                        (true, _) => 45,
                        (_, true) => 60,
                        _ => 38,
                    },
                    title: 6,
                    opening: 14,
                };
                self.fill((x, y, width, height), ground);
                self.words(story, room, measure, Self::body(narrow), inks(ground), true);
            }
        }
    }

    fn over(
        &mut self,
        art: Picture,
        story: Story,
        (x, y, width, height): (i32, i32, i32, i32),
        (pad, foot): (i32, i32),
        measure: Measure,
    ) {
        let small = self.small();
        let body = Self::body(width < self.page * 7 / 10);
        let between = body.cap * 15 / 10;
        let head = if story.site.is_empty() {
            0
        } else {
            small.cap * 26 / 10
        };
        let tall = |set: &Set| {
            head + block(&set.lines, set.title, 17)
                + if set.opening.is_empty() { 0 } else { between }
                + block(&set.opening, body, 21)
        };
        // The words may have the lower three fifths; a picture with less
        // than that left of it is a background, not a picture.
        let room = width - 2 * pad;
        let most = height * 58 / 100 - foot;
        let set = arrange(story, self.page, room, most, measure, body, tall);
        let first = height - foot - tall(&set);
        if let Some(art) = shaded(art, first - height * 12 / 100, first + height * 5 / 100) {
            self.blit(art, (x, y));
        }
        let mut pen = y + first;
        if !story.site.is_empty() {
            site(
                self.surface,
                story.site,
                small,
                (x + pad, pen + small.cap),
                room,
                PALE,
            );
        }
        pen += head;
        pen = lines(
            self.surface,
            &set.lines,
            set.title,
            17,
            (x + pad, pen),
            WHITE,
        );
        pen += between;
        lines(self.surface, &set.opening, body, 21, (x + pad, pen), PALE);
    }

    /// Words on paper from the top of `room` down. With `rule` a short bar
    /// under the site stands in for the picture there is not.
    fn words(
        &mut self,
        story: Story,
        room: Room,
        measure: Measure,
        body: Style,
        [title, opening, quiet]: Inks,
        rule: bool,
    ) {
        let small = self.small();
        let bar = (self.page * if self.alone { 7 } else { 5 } / 1000).max(3);
        let under = if rule { small.cap * 3 + bar } else { 0 };
        let head = if story.site.is_empty() {
            small.cap + under
        } else {
            small.cap * 24 / 10 + under
        };
        let between = if self.alone {
            body.cap * 2
        } else {
            body.cap * 13 / 10
        };
        let tall = |set: &Set| {
            head + block(&set.lines, set.title, 16)
                + if set.opening.is_empty() { 0 } else { between }
                + block(&set.opening, body, 22)
        };
        let set = arrange(
            story,
            self.page,
            room.width,
            room.height,
            measure,
            body,
            tall,
        );
        let mut pen = room.y + small.cap;
        site(
            self.surface,
            story.site,
            small,
            (room.x, pen),
            room.width,
            quiet,
        );
        if rule {
            pen += small.cap * 3 / 2;
            for y in pen..pen + bar {
                for x in room.x..room.x + self.page / 9 {
                    put(self.surface, x, y, title, 255);
                }
            }
        }
        pen = room.y + head - small.cap / 2;
        pen = lines(
            self.surface,
            &set.lines,
            set.title,
            16,
            (room.x, pen),
            title,
        );
        pen += between;
        lines(self.surface, &set.opening, body, 22, (room.x, pen), opening);
    }

    fn fill(&mut self, (x, y, width, height): (i32, i32, i32, i32), rgb: Option<[u8; 3]>) {
        let Some(rgb) = rgb else { return };
        for y in y..y + height {
            for x in x..x + width {
                put(self.surface, x, y, rgb, 255);
            }
        }
    }

    fn blit(&mut self, mut art: Picture, (x, y): (i32, i32)) {
        // Reduced to the panel's greys here and not with the words on it, so
        // the letters keep clean edges instead of a photograph's grain.
        art.dither(kobo_image::PANEL_GREYS);
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        let across = self.surface.width;
        let row = (art.width() as usize).min(across.saturating_sub(x));
        let source = art.width() as usize;
        for line in 0..(art.height() as usize).min(self.surface.height.saturating_sub(y)) {
            let to = (y + line) * across + x;
            let from = line * source;
            self.surface.pixels[to..to + row].copy_from_slice(&art.grey()[from..from + row]);
            let Some(plane) = self.surface.chroma.as_mut() else {
                continue;
            };
            let target = &mut plane[to * 3..(to + row) * 3];
            if let Some(rgb) = art.colour() {
                target.copy_from_slice(&rgb[from * 3..(from + row) * 3]);
            } else {
                for (pixel, grey) in target
                    .chunks_exact_mut(3)
                    .zip(&art.grey()[from..from + row])
                {
                    pixel.fill(*grey);
                }
            }
        }
    }
}

fn block(lines: &[String], style: Style, tenths: i32) -> i32 {
    i32::try_from(lines.len()).unwrap_or(0) * (style.cap * tenths / 10)
}

/// Picks the largest title that fits the lines it may have, then gives up
/// lines of the opening, and last of all the end of the title, until
/// everything fits `most`.
fn arrange(
    story: Story,
    page: i32,
    room: i32,
    most: i32,
    measure: Measure,
    body: Style,
    tall: impl Fn(&Set) -> i32,
) -> Set {
    let title = |size: i32| Style::new(Face::Reading, Cut::Heavy, (page * size / 1000).max(12));
    // A word broken in two is worse than smaller letters, so a size at which
    // the longest word does not fit is passed over with the ones too tall.
    let whole = |style: Style| {
        story
            .title
            .split_whitespace()
            .all(|word| style.width(word) <= room)
    };
    // Two lines of how it begins are worth a smaller title, where there is
    // anything to say: a headline that fills its space tells less.
    let kept = if story.opening.is_empty() {
        0
    } else {
        body.cap * 21 / 10 * 2
    };
    let sizes = || TITLES.into_iter().filter(|size| *size <= measure.largest);
    let fits = |size: i32, spare: i32| {
        let style = title(size);
        if !whole(style) {
            return false;
        }
        let set = Set {
            title: style,
            lines: style.wrap(story.title, room),
            opening: Vec::new(),
        };
        set.lines.len() <= measure.title && tall(&set) + spare <= most
    };
    let last = TITLES[TITLES.len() - 1];
    // At the largest text sizes those two lines pushed the title below the
    // size of the words under it, and it stopped looking like one.
    let leads = |size: i32| title(size).cap * 10 >= body.cap * 13;
    let size = sizes()
        .find(|&size| leads(size) && fits(size, kept))
        .or_else(|| sizes().find(|&size| fits(size, 0)))
        .unwrap_or(last);
    let style = title(size);
    let mut set = Set {
        title: style,
        lines: style.opening(story.title, room, measure.title),
        opening: Vec::new(),
    };
    if !story.opening.is_empty() {
        let all = body.wrap(story.opening, room);
        for allowed in (1..=measure.opening.min(all.len())).rev() {
            set.opening = body.opening(story.opening, room, allowed);
            if tall(&set) <= most {
                return set;
            }
        }
        set.opening.clear();
    }
    while set.lines.len() > 1 && tall(&set) > most {
        let shorter = set.lines.len() - 1;
        set.lines = style.opening(story.title, room, shorter);
    }
    set
}

fn site(surface: &mut Surface, words: &str, style: Style, at: (i32, i32), room: i32, rgb: [u8; 3]) {
    let air = (style.cap / 5).max(1);
    if Style::may_be_spaced(words) && style.spaced_width(words, air) <= room {
        style.spaced(surface, words, at, air, rgb);
    } else {
        style.draw(surface, &style.shortened(words, room, false), at, rgb);
    }
}

fn lines(
    surface: &mut Surface,
    lines: &[String],
    style: Style,
    tenths: i32,
    (x, mut pen): (i32, i32),
    rgb: [u8; 3],
) -> i32 {
    for line in lines {
        pen += style.cap * tenths / 10;
        style.draw(surface, line, (x, pen), rgb);
    }
    pen
}

/// The picture with its foot darkened, from nothing at `from` to the full
/// shade at `until`, eased at both ends so no edge shows where it starts.
#[allow(
    clippy::cast_precision_loss,
    reason = "rows of a panel, far below where a float counts wrong"
)]
fn shaded(art: Picture, from: i32, until: i32) -> Option<Picture> {
    let (width, height) = (art.width(), art.height());
    let span = (until - from).max(1) as f32;
    let light: Vec<u32> = (0..height)
        .map(|y| {
            let along = ((y as f32 - from as f32) / span).clamp(0.0, 1.0);
            let eased = along * along * (3.0 - 2.0 * along);
            ((1.0 - eased * SHADE) * 256.0) as u32
        })
        .collect();
    let dim = |plane: &mut [u8], depth: usize| {
        for (row, light) in plane
            .chunks_exact_mut(width as usize * depth)
            .zip(&light)
            .filter(|(_, light)| **light < 256)
        {
            for value in row {
                *value = (u32::from(*value) * light / 256) as u8;
            }
        }
    };
    if art.colour().is_some() {
        let mut rgb = art.into_colour()?;
        dim(&mut rgb, 3);
        Picture::from_rgb(width, height, rgb).ok()
    } else {
        let mut grey = art.into_grey();
        dim(&mut grey, 1);
        Picture::from_grey(width, height, grey).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(
        area: StoryArea,
        look: StoryLook,
        ground: Option<[u8; 3]>,
        page: u32,
    ) -> StoryCell<'static> {
        let art = area.art(look, page, (900, 700)).map(|place| {
            let pixels = [200, 90, 40].repeat((place.width * place.height) as usize);
            Picture::from_rgb(place.width, place.height, pixels).unwrap()
        });
        StoryCell {
            area,
            look,
            art,
            ground,
            story: Story {
                site: "The Harbour Gazette",
                title: "How one wave travelled around the world, and why we keep painting it",
                opening: "The boats are easy to miss. Most people see the wave first.",
                when: "30 Dec",
            },
        }
    }

    #[test]
    fn a_page_is_the_size_of_the_panel_in_grey_and_in_colour_whatever_is_on_it() {
        for size in [(1072, 1448), (1264, 1680), (1448, 1072), (600, 800)] {
            let half = size.1 / 2;
            for look in [
                StoryLook::Over,
                StoryLook::Above,
                StoryLook::Beside,
                StoryLook::Words,
            ] {
                for colour in [false, true] {
                    let area = |y| StoryArea {
                        x: 0,
                        y,
                        width: size.0,
                        height: half - 40,
                    };
                    let cells = vec![
                        cell(area(0), look, None, size.0),
                        cell(area(half), StoryLook::Words, Some([51; 3]), size.0),
                    ];
                    let page = draw_stories(size, colour, cells, "1\u{2013}2 of 9").unwrap();
                    assert_eq!((page.width(), page.height()), size);
                    assert_eq!(page.colour().is_some(), colour);
                }
            }
        }
    }

    #[test]
    fn a_picture_with_words_over_it_is_dark_enough_at_the_foot_to_read_them() {
        let size = (1072, 1448);
        let snow =
            Picture::from_grey(size.0, size.1, vec![255; (size.0 * size.1) as usize]).unwrap();
        let dark = shaded(snow, 800, 1100).unwrap();
        let at = |y: u32| dark.grey()[(y * size.0 + 5) as usize];
        assert_eq!(at(700), 255, "above the words it is as it was");
        assert!(at(1200) < 50, "{} under them", at(1200));
        assert!(
            (800..1099).all(|y| at(y) >= at(y + 1)),
            "no edge on the way"
        );
    }

    #[test]
    fn a_title_is_set_larger_than_the_words_under_it_even_where_the_reader_likes_large_text() {
        let body = Style::new(Face::Reading, Cut::Regular, 25);
        let story = Story {
            site: "",
            title: "Under the cypresses",
            opening: "The wind in the picture is real. It blows for two days at a time.",
            when: "",
        };
        let measure = Measure {
            largest: 33,
            title: 5,
            opening: 9,
        };
        let tall = |set: &Set| block(&set.lines, set.title, 16) + block(&set.opening, body, 22);
        let mut led = 0;
        for most in 120..260 {
            let set = arrange(story, 1072, 400, most, measure, body, tall);
            if tall(&set) <= most && set.title.cap * 10 >= body.cap * 13 {
                led += 1;
            }
        }
        assert_eq!(led, 140, "a title gave way to the opening");
    }

    #[test]
    fn a_picture_above_the_words_leaves_them_nearly_half_the_space() {
        let area = StoryArea {
            x: 0,
            y: 0,
            width: 536,
            height: 690,
        };
        for shape in [(400, 4000), (900, 900), (4000, 300)] {
            let place = area.art(StoryLook::Above, 1072, shape).unwrap();
            assert!(
                place.height * 100 <= area.height * 54 && place.height * 100 >= area.height * 29
            );
        }
        assert_eq!(area.art(StoryLook::Words, 1072, (900, 900)), None);
    }
}

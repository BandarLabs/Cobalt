//! Desk editions. All measures use a 1000 × 1350 page; bitmaps go through
//! the same bounded decoder and panel dithering as static wallpapers.
#![allow(
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    reason = "x, y, w, h and r are short panel coordinates and dimensions."
)]
use super::scene::{day_number, day_of, ground, put, text, text_width, weekday, MONTHS, WEEKDAYS};
use super::{SleepMoment, SleepScene};
use crate::{Face, Surface};

type Rgb = [u8; 3];
pub(super) const PAPER: Rgb = [255; 3];
pub(super) const INK: Rgb = [17, 34, 51];
pub(super) const RUST: Rgb = [170, 51, 17];
pub(super) const TEAL: Rgb = [0, 102, 102];
const GOLD: Rgb = [255, 187, 85];
const TIMES: &[u8] = include_bytes!("plates/cobalt-times.png");
const TETONS: &[u8] = include_bytes!("plates/tetons.jpg");
const CLOUDS: &[u8] = include_bytes!("plates/ast-01-042.jpg");
const BLUE: &[u8] = include_bytes!("plates/as07-07-1825.jpg");
const ORION: &[u8] = include_bytes!("plates/orion.jpg");
const WING: &[u8] = include_bytes!("plates/wing.jpg");
const EARTH: &[u8] = include_bytes!("plates/earth.jpg");
const APOLLO: &[u8] = include_bytes!("plates/apollo.jpg");
const WAVE: &[u8] = include_bytes!("plates/wave.jpg");
const CYPRESS: &[u8] = include_bytes!("plates/cypress.jpg");
const DANCE: &[u8] = include_bytes!("plates/dance.jpg");
const SUNFLOWER: &[u8] = include_bytes!("plates/sunflower.jpg");
const IRIS: &[u8] = include_bytes!("plates/436528.jpg");
const ROSE: &[u8] = include_bytes!("plates/436534.jpg");
const TOLEDO: &[u8] = include_bytes!("plates/436575.jpg");
const ORCHARD: &[u8] = include_bytes!("plates/436527.jpg");

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl Place {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.trim().splitn(3, ',');
        let latitude = parts.next()?.trim().parse().ok()?;
        let longitude = parts.next()?.trim().parse().ok()?;
        let name = parts.next()?.trim();
        ((-90.0..=90.0).contains(&latitude)
            && (-180.0..=180.0).contains(&longitude)
            && !name.is_empty()
            && name.len() <= 80
            && !name.chars().any(char::is_control))
        .then(|| Self {
            name: name.into(),
            latitude,
            longitude,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Weather {
    pub temperature: i16,
    pub high: i16,
    pub low: i16,
    pub code: u16,
    pub time: String,
    pub rain: Option<u8>,
}

/// A snapshot owned by the caller. Absent data gets a real empty state,
/// never example appointments, a guessed location or a made-up temperature.
#[derive(Clone, Default)]
pub struct DeskData {
    pub place: Option<Place>,
    pub weather: Option<Weather>,
    pub events: Vec<(String, String)>,
    pub headlines: Vec<String>,
    /// Section and publisher of each regional headline in reading order.
    pub sources: Vec<(String, String)>,
    pub history: Option<(String, String)>,
    pub book: Option<(String, u32, u32)>,
    pub streak: u32,
    pub highlight: String,
    pub image: Option<Vec<u8>>,
    pub caption: String,
    pub credit: String,
    /// The licence `image` is shown under, for a scene that names it beside
    /// `credit` because the licence asks for the author's name. Empty when
    /// the source does not say, and then the scene credits only the source.
    pub licence: String,
    /// The page an application wrote for today, for [`SleepScene::App`].
    pub app: Option<super::OfferedWallpaper>,
    pub sample: bool,
}

impl DeskData {
    fn ready(&self, scene: SleepScene) -> bool {
        use SleepScene as S;
        match scene {
            S::Weather => self.weather.is_some() && self.place.is_some(),
            S::Daylight | S::Sky => self.place.is_some(),
            S::News => self.headlines.len() >= 3,
            S::Newspaper => self.headlines.len() >= 3 && self.sources.len() >= 3,
            S::History => self.history.is_some(),
            S::Reading => self.book.is_some(),
            S::Family => self.image.is_some(),
            // The photo editions have a complete, credited local set.
            _ => true,
        }
    }

    /// Sample data only for selection thumbnails and the preview command.
    #[must_use]
    pub fn preview(scene: SleepScene) -> Self {
        let family = scene == SleepScene::Family;
        let image = match scene {
            SleepScene::Family => Some(TETONS.to_vec()),
            SleepScene::History => Some(include_bytes!("plates/austen.jpg").to_vec()),
            _ => None,
        };
        Self {
            sample: true,
            place: Place::parse("12.97,77.59,Bengaluru"),
            weather: Some(Weather {
                temperature: 23,
                high: 26,
                low: 18,
                code: 2,
                time: "09:00".into(),
                rain: Some(16),
            }),
            events: [
                ("10:30", "Design review"),
                ("13:00", "Lunch with Mira"),
                ("18:15", "Pick up flowers"),
            ]
            .map(|(a, b)| (a.into(), b.into()))
            .to_vec(),
            headlines: if scene == SleepScene::News {
                [
                    "A new eye on the southern sky",
                    "Mapping the ice beneath the surface of Mars",
                    "A lunar rover takes its first steps",
                ]
            } else {
                [
                    "A new eye on the southern sky",
                    "The long return of the river otter",
                    "Inside the library that travels by boat",
                ]
            }
            .map(String::from)
            .to_vec(),
            sources: if scene == SleepScene::Newspaper {
                [
                    ("Science", "Observatory"),
                    ("World", "River Journal"),
                    ("Top", "The Gazette"),
                ]
                .map(|(section, source)| (section.into(), source.into()))
                .to_vec()
            } else {
                Vec::new()
            },
            history: Some((
                "1775".into(),
                concat!(
                    "Jane Austen was born in Steventon, Hampshire. ",
                    "Her six novels would change English literature."
                )
                .into(),
            )),
            streak: 8,
            highlight: "I declare after all there is no enjoyment like reading!".into(),
            book: Some(("Pride and Prejudice".into(), 162, 432)),
            image,
            caption: if family {
                "The Tetons and the Snake River".into()
            } else {
                String::new()
            },
            credit: if family {
                "Ansel Adams, 1942".into()
            } else {
                String::new()
            },
            licence: String::new(),
            app: None,
        }
    }
}

/// The source line under an illustrated anniversary. The excerpt is always
/// Wikipedia's; the photograph is named with its author and licence, which
/// CC BY and CC BY-SA require. A name too long for the line gives up its
/// end to an ellipsis, so the licence and the type size never change.
/// `fits` measures a candidate line as it will be drawn.
fn history_credit(artist: &str, licence: &str, fits: impl Fn(&str) -> bool) -> String {
    const TEXT: &str = "     Wikipedia CC BY-SA 4.0";
    if licence.is_empty() {
        return format!("Wikimedia Commons{TEXT}");
    }
    let mut name = artist.trim().to_owned();
    let mut cut = false;
    loop {
        let line = match (name.is_empty(), cut) {
            (true, false) => format!("Photo: {licence}{TEXT}"),
            (true, true) => format!("Photo: …, {licence}{TEXT}"),
            (false, false) => format!("Photo: {name}, {licence}{TEXT}"),
            (false, true) => format!("Photo: {name}…, {licence}{TEXT}"),
        };
        if name.is_empty() || fits(&line) {
            return line;
        }
        name.pop();
        name.truncate(name.trim_end_matches([' ', ',', ';', '.', '-']).len());
        cut = true;
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

pub(super) struct Page<'a> {
    surface: &'a mut Surface,
    scale: f32,
    x0: i32,
    y0: i32,
}
impl Page<'_> {
    fn px(&self, v: i32) -> i32 {
        (v as f32 * self.scale).round() as i32
    }
    pub(super) fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for row in self.y0 + self.px(y)..self.y0 + self.px(y + h) {
            for col in self.x0 + self.px(x)..self.x0 + self.px(x + w) {
                put(self.surface, col, row, c, 255);
            }
        }
    }
    pub(super) fn dot(&mut self, x: i32, y: i32, r: i32, c: Rgb) {
        let (cx, cy, r) = (
            self.x0 + self.px(x),
            self.y0 + self.px(y),
            self.px(r).max(1),
        );
        for j in -r..=r {
            for i in -r..=r {
                let d = ((i * i + j * j) as f32).sqrt();
                if d <= r as f32 {
                    put(
                        self.surface,
                        cx + i,
                        cy + j,
                        c,
                        ((r as f32 - d).min(1.) * 255.) as u8,
                    );
                }
            }
        }
    }
    pub(super) fn line(&mut self, a: (i32, i32), b: (i32, i32), c: Rgb) {
        let n = (a.0 - b.0).abs().max((a.1 - b.1).abs()).max(1);
        for t in 0..=n {
            self.dot(a.0 + (b.0 - a.0) * t / n, a.1 + (b.1 - a.1) * t / n, 2, c);
        }
    }
    pub(super) fn type_at(
        &mut self,
        words: &str,
        span: (i32, i32),
        base: i32,
        size: i32,
        face: Face,
        c: Rgb,
    ) {
        self.typeset(words, span, base, (size, face, c), Align::Center);
    }
    fn typeset(
        &mut self,
        words: &str,
        span: (i32, i32),
        base: i32,
        style: (i32, Face, Rgb),
        align: Align,
    ) {
        let (size, face, c) = style;
        let (x, w) = span;
        let mut cap = self.px(size).max(1);
        let room = self.px(w);
        let width = text_width(words, face, cap);
        if width > room {
            cap = (cap * room / width).max(self.px(16));
        }
        let mut label = words.to_owned();
        if text_width(&label, face, cap) > room {
            while !label.is_empty()
                && text_width(&label, face, cap) + text_width("…", face, cap) > room
            {
                label.pop();
            }
            label.push('…');
        }
        let spare = room - text_width(&label, face, cap);
        let left = self.x0
            + self.px(x)
            + match align {
                Align::Left => 0,
                Align::Center => spare / 2,
                Align::Right => spare,
            };
        text(
            self.surface,
            &label,
            (left, self.y0 + self.px(base)),
            face,
            cap,
            c,
        );
    }
    pub(super) fn pair(&mut self, left: &str, right: &str, base: i32, c: Rgb) {
        self.typeset(left, (62, 496), base, (24, Face::Text, c), Align::Left);
        self.typeset(right, (562, 376), base, (24, Face::Text, c), Align::Right);
    }

    fn caption(&mut self, title: &str, detail: &str, base: i32, c: Rgb, accent: Rgb) {
        self.typeset(title, (62, 876), base, (46, Face::Reading, c), Align::Left);
        self.typeset(
            detail,
            (63, 874),
            base + 69,
            (25, Face::Text, accent),
            Align::Left,
        );
    }

    pub(super) fn center(&mut self, words: &str, y: i32, size: i32, c: Rgb) {
        self.type_at(words, (56, 888), y, size, Face::Reading, c);
    }
    pub(super) fn label(&mut self, words: &str, y: i32, size: i32, c: Rgb) {
        self.type_at(&words.to_uppercase(), (52, 896), y, size, Face::Text, c);
    }
    // Fit each headline independently, preserving the hierarchy between
    // the lead and the two narrower columns. Shrink before dropping words.
    fn headline(&mut self, words: &str, bounds: (i32, i32, i32, i32), max: i32) {
        let (x, y, width, height) = bounds;
        let mut size = max;
        loop {
            let mut rows = vec![String::new()];
            let pitch = size * 3 / 2;
            let mut full = false;
            for word in words.split_whitespace() {
                let row = rows.len() - 1;
                let next = format!("{} {word}", rows[row]);
                if rows[row].is_empty()
                    || text_width(&next, Face::Reading, self.px(size)) <= self.px(width)
                {
                    rows[row] = next.trim_start().to_owned();
                } else if (row as i32 + 2) * pitch <= height {
                    rows.push(word.to_owned());
                } else {
                    full = true;
                    rows[row].push('…');
                    break;
                }
            }
            if full && size > 24 {
                size -= 2;
                continue;
            }
            let base = y + (height - rows.len() as i32 * pitch) / 2 + size;
            for (n, row) in rows.iter().enumerate() {
                self.type_at(
                    row,
                    (x, width),
                    base + n as i32 * pitch,
                    size,
                    Face::Reading,
                    INK,
                );
            }
            break;
        }
    }

    fn masthead(&mut self, edition: &str, dateline: &str) {
        // Fit the entire wordmark, including the flourishes on both ends.
        if !self.picture(
            TIMES,
            (68, 38, 864, 110),
            kobo_image::sleep::Border::White(0),
        ) {
            self.center("The Cobalt Times", 137, 92, INK);
        }
        self.rect(48, 175, 904, 6, INK);
        self.rect(48, 187, 904, 2, INK);
        self.typeset(
            &format!("{} EDITION", edition.to_uppercase()),
            (49, 342),
            237,
            (25, Face::Text, TEAL),
            Align::Left,
        );
        self.typeset(
            dateline,
            (402, 549),
            237,
            (28, Face::Reading, INK),
            Align::Right,
        );
        self.rect(48, 262, 904, 2, INK);
        self.rect(48, 1251, 904, 2, INK);
        self.rect(48, 1259, 904, 5, INK);
    }

    // A complete local page, even on the first sleep with no Wi-Fi. Keep
    // the masthead, date and rules in place when live headlines arrive.
    fn almanac(&mut self, day: i64, dateline: &str) {
        self.masthead("Almanac", dateline);
        let date = day_of(day);
        let plates = [
            (CYPRESS, "Wheat Field with Cypresses", "Vincent van Gogh"),
            (WAVE, "Under the Wave off Kanagawa", "Katsushika Hokusai"),
            (TOLEDO, "View of Toledo", "El Greco"),
            (ORCHARD, "The Flowering Orchard", "Vincent van Gogh"),
        ];
        let (art, title, artist) = plates[day.unsigned_abs() as usize % plates.len()];
        self.image(art, (48, 302, 904, 355));
        self.pair(title, artist, 703, INK);
        self.rect(48, 738, 904, 3, INK);
        let start = day_number(date.year, date.month, 1);
        let first = weekday(start) as i32;
        for (n, name) in WEEKDAYS.iter().enumerate() {
            self.type_at(
                &name[..3].to_uppercase(),
                (59 + n as i32 * 126, 126),
                797,
                22,
                Face::Text,
                TEAL,
            );
        }
        for n in 0..31 {
            if day_of(start + i64::from(n)).month != date.month {
                break;
            }
            let slot = first + n;
            let x = 59 + (slot % 7) * 126;
            let y = 865 + (slot / 7) * 68;
            let today = n + 1 == i32::from(date.date);
            if today {
                self.dot(x + 63, y - 13, 32, RUST);
            }
            self.type_at(
                &(n + 1).to_string(),
                (x, 126),
                y,
                36,
                Face::Reading,
                if today { PAPER } else { INK },
            );
        }
        self.label("Art from The Met", 1315, 19, INK);
    }

    fn newspaper(&mut self, data: &DeskData, dateline: &str) {
        let edition = if data.sample { "Sample" } else { &data.caption };
        self.masthead(edition, dateline);
        // The first selected section leads. The remaining two follow
        // left to right, with the publisher directly under each story.
        for (i, (section, source)) in data.sources.iter().take(3).enumerate() {
            let (x, width, top, height, size) = match i {
                0 => (58, 884, 328, 300, 54),
                1 => (50, 415, 803, 336, 36),
                _ => (535, 415, 803, 336, 36),
            };
            let span = (x, width);
            self.type_at(&section.to_uppercase(), span, top, 23, Face::Text, RUST);
            self.headline(&data.headlines[i], (x, top + 24, width, height), size);
            self.type_at(source, span, top + height + 68, 22, Face::Text, TEAL);
        }
        self.rect(48, 739, 904, 3, INK);
        self.rect(499, 772, 2, 452, INK);
        self.label(
            if data.sample {
                "Sample headlines"
            } else {
                "Via Google News"
            },
            1315,
            19,
            INK,
        );
    }

    fn paragraph(&mut self, s: &str, base: i32, size: i32, lines: usize, c: Rgb) {
        let mut rows = vec![String::new()];
        for word in s.split_whitespace() {
            let i = rows.len() - 1;
            if !rows[i].is_empty()
                && text_width(&format!("{} {word}", rows[i]), Face::Reading, self.px(size))
                    > self.px(865)
            {
                if rows.len() == lines {
                    rows[i].push('…');
                    break;
                }
                rows.push(String::new());
            }
            let row = rows.last_mut().expect("one row");
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
        }
        for (i, row) in rows.iter().enumerate() {
            self.center(row, base + i as i32 * size * 17 / 10, size, c);
        }
    }
    fn image(&mut self, bytes: &[u8], bounds: (i32, i32, i32, i32)) -> bool {
        self.picture(bytes, bounds, kobo_image::sleep::Border::None)
    }
    fn print(&mut self, bytes: &[u8], height: i32) -> bool {
        // Keep every edge of the original. The mat absorbs the difference
        // between the aspect ratio of a portrait and a landscape.
        self.picture(
            bytes,
            (0, 0, 1000, height),
            kobo_image::sleep::Border::White(0),
        )
    }
    fn picture(
        &mut self,
        bytes: &[u8],
        (x, y, w, h): (i32, i32, i32, i32),
        border: kobo_image::sleep::Border,
    ) -> bool {
        let (left, top) = (self.x0 + self.px(x), self.y0 + self.px(y));
        let (width, height) = (self.px(x + w) - self.px(x), self.px(y + h) - self.px(y));
        let Ok(pic) = kobo_image::sleep::prepare(
            bytes,
            (width as u32, height as u32),
            self.surface.chroma.is_some(),
            border,
        ) else {
            return false;
        };
        for row in 0..height as usize {
            let dest = (top as usize + row) * self.surface.width + left as usize;
            let src = row * width as usize;
            let n = width as usize;
            self.surface.pixels[dest..dest + n].copy_from_slice(&pic.grey()[src..src + n]);
            if let (Some(d), Some(s)) = (&mut self.surface.chroma, pic.colour()) {
                d[dest * 3..(dest + n) * 3].copy_from_slice(&s[src * 3..(src + n) * 3]);
            }
        }
        true
    }
    fn plate(&mut self, data: &DeskData, fallback: &[u8], bounds: (i32, i32, i32, i32)) -> bool {
        if data
            .image
            .as_ref()
            .is_some_and(|bytes| self.image(bytes, bounds))
        {
            return true;
        }
        self.image(fallback, bounds);
        false
    }
}

pub(super) fn draw(
    scene: SleepScene,
    surface: &mut Surface,
    colour: bool,
    at: SleepMoment,
    note: Option<&str>,
    data: &DeskData,
) {
    use SleepScene as S;
    let rotation = scene;
    let scene = scene.resolve(at, false);
    // Settings may explain how to configure a scene. The sleeping panel
    // only ever gets a complete composition, even on its very first sleep.
    if scene != S::Newspaper && !data.ready(scene) {
        S::MoonsPaper.draw(surface, colour, at, note);
        return;
    }
    let dark = matches!(scene, S::Sky | S::Earth | S::Archive | S::Astronomy);
    ground(surface, colour, if dark { INK } else { PAPER });
    if surface.width < 100 || surface.height < 135 {
        return;
    }
    let scale = (surface.width as f32 / 1000.).min(surface.height as f32 / 1350.);
    let mut p = Page {
        scale,
        x0: ((surface.width as f32 - 1000. * scale) / 2.).floor() as i32,
        y0: ((surface.height as f32 - 1350. * scale) / 2.).floor() as i32,
        surface,
    };
    if data.sample && matches!(rotation, S::Random | S::StaticRandom | S::Schedule) {
        p.rect(0, 0, 1000, 1350, PAPER);
        let stack = match rotation {
            S::Schedule => [CLOUDS, CYPRESS, WING],
            S::Random => [WAVE, EARTH, IRIS],
            _ => [CYPRESS, WAVE, TETONS],
        };
        for (i, photo) in stack.into_iter().enumerate() {
            let x = 62 + i as i32 * 123;
            let y = 110 + i as i32 * 120;
            p.rect(x - 10, y - 10, 640, 720, PAPER);
            p.image(photo, (x, y, 620, 700));
        }
        p.center(rotation.title(), 1206, 76, INK);
        p.label(
            match rotation {
                S::Random => "Shuffle through the day",
                S::Schedule => "Morning to night",
                _ => "A picture per sleep",
            },
            1290,
            28,
            TEAL,
        );
        return;
    }
    let day = at.day_number();
    let d = day_of(day);
    let ordinal = day - day_number(d.year, 1, 1);
    let total = day_number(d.year + 1, 1, 1) - day_number(d.year, 1, 1);
    let month = MONTHS[usize::from(d.month) - 1];
    let day_index = weekday(day);
    let weekday = WEEKDAYS[day_index];
    let dateline = format!("{weekday}, {} {month}", d.date);
    let index = day.unsigned_abs() as usize;
    let place = data
        .place
        .as_ref()
        .map_or("Set your city", |v| v.name.as_str());
    match scene {
        S::Daylight => super::sky::daylight(&mut p, at, &dateline, data.place.as_ref()),
        S::Sky => super::sky::stars(&mut p, at, &dateline, data.place.as_ref()),
        S::Weather => {
            let photo = match data.weather.as_ref().map(|w| w.code) {
                Some(0..=1) => BLUE,
                Some(2..=48) => CLOUDS,
                _ => TETONS,
            };
            p.image(photo, (0, 0, 1000, 908));
            if let Some(w) = &data.weather {
                p.typeset(
                    &format!("{}°", w.temperature),
                    (54, 365),
                    1150,
                    (166, Face::Reading, INK),
                    Align::Left,
                );
                let condition = match w.code {
                    0 => "Clear",
                    1 => "Mostly clear",
                    2 => "Partly cloudy",
                    3 => "Overcast",
                    45 | 48 => "Fog",
                    51..=57 => "Drizzle",
                    71..=77 | 85 | 86 => "Snow",
                    95.. => "Storms",
                    _ => "Rain",
                };
                p.typeset(
                    place,
                    (430, 510),
                    1028,
                    (47, Face::Reading, INK),
                    Align::Left,
                );
                p.typeset(
                    condition,
                    (430, 510),
                    1106,
                    (33, Face::Text, TEAL),
                    Align::Left,
                );
                let rain = w.rain.map_or_else(String::new, |h| {
                    format!("    Rain from {}", at.time_format.time(h, 0))
                });
                p.typeset(
                    &format!("High {}°    Low {}°{rain}", w.high, w.low),
                    (430, 510),
                    1165,
                    (25, Face::Text, INK),
                    Align::Left,
                );
                p.pair(
                    &dateline,
                    &format!("Open-Meteo    {}", at.time_format.rewrite(&w.time)),
                    1283,
                    INK,
                );
            }
        }
        S::Museum | S::StaticRandom => {
            let art = [
                (
                    WAVE,
                    "Hokusai",
                    "Under the Wave off Kanagawa",
                    "Woodblock print, ca. 1830–32",
                ),
                (
                    CYPRESS,
                    "Van Gogh",
                    "Wheat Field with Cypresses",
                    "Oil on canvas, 1889",
                ),
                (DANCE, "Degas", "The Dance Class", "Oil on canvas, 1874"),
                (
                    TOLEDO,
                    "El Greco",
                    "View of Toledo",
                    "Oil on canvas, ca. 1599–1600",
                ),
                (
                    ORCHARD,
                    "Van Gogh",
                    "The Flowering Orchard",
                    "Oil on canvas, 1888",
                ),
            ];
            let (photo, artist, title, medium) = art[(index + 2) % art.len()];
            let live = data
                .image
                .as_ref()
                .is_some_and(|bytes| p.print(bytes, 1080));
            if !live {
                p.print(photo, 1080);
            }
            let by = if live { &data.credit } else { artist };
            let detail = if live {
                format!("{by}     The Met")
            } else {
                format!("{by}     {medium}     The Met")
            };
            p.caption(
                if live { &data.caption } else { title },
                &detail,
                1170,
                INK,
                TEAL,
            );
        }
        S::Archive | S::Astronomy => {
            let archive = scene == S::Archive;
            let plates = [
                (
                    APOLLO,
                    "Apollo 11",
                    "Lift-off at Kennedy Space Center, 16 July 1969",
                ),
                (
                    ORION,
                    "The Orion Nebula",
                    "Young stars light a vast nursery of gas and dust.",
                ),
                (
                    WING,
                    "The Small Magellanic Cloud",
                    "This neighbouring galaxy orbits the Milky Way.",
                ),
                (
                    BLUE,
                    "Apollo 7",
                    "Clouds over Earth, photographed in October 1968.",
                ),
            ];
            let (photo, title, fact) = plates[if archive {
                (index + 1) % 4
            } else {
                1 + index % 2
            }];
            let live = if data.image.is_none() && std::ptr::eq(photo, APOLLO) {
                p.image(photo, (109, 59, 782, 1058));
                false
            } else {
                p.plate(data, photo, (0, 0, 1000, 1090))
            };
            let detail = if live {
                data.credit.clone()
            } else {
                format!("NASA     {fact}")
            };
            p.caption(
                if live { &data.caption } else { title },
                &detail,
                1201,
                PAPER,
                GOLD,
            );
        }
        S::Earth => {
            let live = p.plate(data, EARTH, (0, 130, 1000, 1000));
            p.pair("DSCOVR", "EPIC", 83, PAPER);
            p.caption(
                "Earth from space",
                if live {
                    &data.caption
                } else {
                    "NASA     13 Dec 2026 at 00:59 UTC"
                },
                1200,
                PAPER,
                GOLD,
            );
        }
        S::Family => {
            if p.plate(data, TETONS, (0, 0, 1000, 1080)) {
                p.caption(&data.caption, &data.credit, 1192, INK, TEAL);
            } else {
                S::MoonsPaper.draw(p.surface, colour, at, note);
                return;
            }
        }
        S::Agenda => {
            let detail = [CYPRESS, WAVE, ORCHARD, TOLEDO, IRIS, ROSE, SUNFLOWER];
            p.image(detail[index % detail.len()], (0, 0, 1000, 520));
            p.typeset(
                weekday,
                (58, 502),
                657,
                (66, Face::Reading, INK),
                Align::Left,
            );
            p.typeset(
                &format!("{} {month}", d.date),
                (575, 363),
                654,
                (41, Face::Reading, TEAL),
                Align::Right,
            );
            for col in 0..7 {
                let x = 110 + col * 130;
                let cell = day_of(day - day_index as i64 + i64::from(col));
                p.type_at(
                    &WEEKDAYS[col as usize][..3],
                    (x - 49, 98),
                    736,
                    20,
                    Face::Text,
                    TEAL,
                );
                if col as usize == day_index {
                    p.dot(x, 805, 49, RUST);
                    p.dot(x, 805, 45, PAPER);
                }
                p.type_at(
                    &cell.date.to_string(),
                    (x - 49, 98),
                    821,
                    34,
                    Face::Reading,
                    INK,
                );
            }
            if data.events.is_empty() {
                p.center("No events for today", 1029, 40, INK);
            }
            // "10:30 AM" takes more of the line than "10:30".
            let (times, events) = match at.time_format {
                crate::TimeFormat::Hours24 => ((62, 183), (260, 679)),
                crate::TimeFormat::Hours12 => ((62, 213), (290, 649)),
            };
            for (i, (time, event)) in data.events.iter().take(3).enumerate() {
                let base = 940 + i as i32 * 112;
                let time = at.time_format.rewrite(time);
                p.typeset(&time, times, base, (32, Face::Text, TEAL), Align::Left);
                p.typeset(event, events, base, (43, Face::Reading, INK), Align::Left);
            }
            let footer = data.weather.as_ref().map_or_else(
                || format!("Day {} of {total}", ordinal + 1),
                |w| {
                    format!(
                        "{place}   {}°C    High {}°   Low {}°",
                        w.temperature, w.high, w.low
                    )
                },
            );
            p.pair(&footer, "The Met", 1292, TEAL);
        }
        S::Year => {
            p.typeset(
                &d.year.to_string(),
                (56, 397),
                146,
                (101, Face::Reading, INK),
                Align::Left,
            );
            p.typeset(
                &dateline,
                (457, 481),
                143,
                (33, Face::Reading, INK),
                Align::Right,
            );
            for (m, name) in MONTHS.iter().enumerate() {
                let start = day_number(d.year, m as u8 + 1, 1);
                let end = if m == 11 {
                    day_number(d.year + 1, 1, 1)
                } else {
                    day_number(d.year, m as u8 + 2, 1)
                };
                let x = 88 + m as i32 % 3 * 316;
                let y = 251 + m as i32 / 3 * 254;
                let active = (start..end).contains(&day);
                p.type_at(
                    name,
                    (x - 24, 240),
                    y,
                    28,
                    Face::Reading,
                    if active { RUST } else { INK },
                );
                for n in start..end {
                    let slot = super::scene::weekday(start) as i32 + (n - start) as i32;
                    let (cx, cy) = (x + slot % 7 * 32, y + 44 + slot / 7 * 29);
                    if n == day {
                        p.dot(cx, cy, 15, RUST);
                        p.dot(cx, cy, 11, PAPER);
                        p.dot(cx, cy, 7, RUST);
                    } else {
                        p.dot(cx, cy, 10, if n < day { TEAL } else { [204; 3] });
                    }
                }
            }
            p.pair(
                &format!("Day {} of {total}", ordinal + 1),
                &format!("{} days left", total - ordinal - 1),
                1291,
                INK,
            );
        }
        S::Postcards => {
            let places = [
                (TETONS, "Wyoming", "Grand Teton National Park, USA"),
                (WAVE, "Kanagawa", "Sagami Bay, Japan"),
                (CYPRESS, "Provence", "Saint-Rémy, France"),
                (TOLEDO, "Toledo", "Castile-La Mancha, Spain"),
                (ORCHARD, "Arles", "Bouches-du-Rhône, France"),
            ];
            let (photo, title, where_) = places[index % places.len()];
            p.image(photo, (42, 42, 916, 1030));
            p.caption(title, where_, 1192, INK, TEAL);
            // A circular postmark, with the local day and month.
            for r in [86, 77] {
                p.dot(843, 1196, r, RUST);
                p.dot(843, 1196, r - 3, PAPER);
            }
            p.type_at(
                &d.date.to_string(),
                (782, 122),
                1200,
                41,
                Face::Reading,
                RUST,
            );
            p.type_at(
                &month[..3].to_uppercase(),
                (782, 122),
                1240,
                19,
                Face::Text,
                RUST,
            );
        }
        S::Botanical => {
            let list = [
                (IRIS, "Irises", "Iris", "Spring"),
                (SUNFLOWER, "Sunflowers", "Helianthus annuus", "Summer"),
                (ROSE, "Roses", "Rosa", "Summer"),
                (ORCHARD, "Orchard blossom", "Rosaceae", "Spring"),
            ];
            let (photo, title, latin, season) = list[index % list.len()];
            p.image(photo, (0, 0, 1000, 1014));
            p.caption(
                title,
                &format!("{latin}     {season} flowering"),
                1132,
                INK,
                TEAL,
            );
            p.pair(
                "Vincent van Gogh, The Met",
                &format!("Plate {:02}", index % list.len() + 1),
                1296,
                INK,
            );
        }
        S::Reading => {
            let mut title_line = "Reading life".to_owned();
            if data.streak > 0 {
                title_line = format!("Reading life     {} day streak", data.streak);
            }
            p.label(&title_line, 96, 35, TEAL);
            if let Some((title, page, pages)) = &data.book {
                if !data
                    .image
                    .as_ref()
                    .is_some_and(|pic| p.image(pic, (218, 170, 564, 730)))
                {
                    p.image(ROSE, (214, 153, 572, 752));
                    p.rect(258, 324, 484, 243, INK);
                    p.rect(263, 329, 474, 233, PAPER);
                    p.rect(273, 339, 454, 213, INK);
                    p.rect(275, 341, 450, 209, PAPER);
                    p.headline(title, (297, 352, 406, 185), 42);
                }
                p.center(title, 990, 58, INK);
                // Books keeps page zero for a book it has opened but not yet
                // counted the pages of. There is no page to name then, and
                // "Page 0 of 1" would be a number the reader never showed,
                // so the bar and the page line are left out and the title
                // and cover stand alone.
                if *page > 0 {
                    let percent = (u64::from(*page) * 100 / u64::from((*pages).max(1))).min(100);
                    p.rect(75, 1044, 850, 18, [204; 3]);
                    p.rect(75, 1044, (percent * 850 / 100) as i32, 18, TEAL);
                    p.label(
                        &format!("Page {page} of {pages}     {percent}%"),
                        1133,
                        33,
                        INK,
                    );
                }
                if !data.highlight.is_empty() {
                    p.paragraph(&format!("“{}”", data.highlight), 1211, 30, 2, TEAL);
                }
            }
        }
        S::Newspaper => {
            let dated = format!("{dateline} {}", d.year);
            if data.ready(scene) {
                p.newspaper(data, &dated);
            } else {
                p.almanac(day, &dated);
            }
        }
        S::News => {
            let photos = [WING, ORION, BLUE];
            let edition = if data.sample { "Sample" } else { weekday };
            p.type_at("NASA News", (27, 590), 78, 48, Face::Reading, INK);
            p.type_at(
                &format!("{edition}, {} {month}", d.date).to_uppercase(),
                (645, 320),
                70,
                21,
                Face::Text,
                TEAL,
            );
            p.image(photos[index % photos.len()], (0, 111, 1000, 801));
            for (i, headline) in data.headlines.iter().take(3).enumerate() {
                let top = 912 + i as i32 * 144;
                if i > 0 {
                    p.rect(53, top, 894, 1, INK);
                }
                p.headline(headline, (56, top, 888, 144), if i == 0 { 31 } else { 28 });
            }
        }
        S::History => {
            if let Some((year, event)) = &data.history {
                let illustrated = data.image.as_ref().is_some_and(|bytes| p.print(bytes, 806));
                let anniversary = if data.sample {
                    "16 December".to_owned()
                } else {
                    format!("{} {month}", d.date)
                };
                if illustrated {
                    p.center(&format!("{anniversary} {year}"), 900, 54, INK);
                    p.paragraph(event, 986, 30, 6, INK);
                } else {
                    p.label("On this day", 103, 34, RUST);
                    p.center(&anniversary, 294, 99, INK);
                    p.rect(66, 363, 868, 5, INK);
                    p.center(year, 620, 171, TEAL);
                    p.paragraph(event, 761, 43, 7, INK);
                }
                let credit = if data.sample {
                    "Portrait by Cassandra Austen".to_owned()
                } else if illustrated {
                    let (cap, room) = (p.px(19).max(1), p.px(896));
                    history_credit(&data.credit, &data.licence, |line| {
                        text_width(&line.to_uppercase(), Face::Text, cap) <= room
                    })
                } else {
                    "Wikipedia CC BY-SA 4.0".to_owned()
                };
                p.label(&credit, 1312, 19, TEAL);
            }
        }
        S::MoonsNight | S::MoonsPaper | S::App => scene.draw(p.surface, colour, at, None),
        S::Schedule | S::Random => unreachable!("a rotation resolves to a scene"),
    }
    if let Some(note) = note {
        p.rect(0, 1250, 1000, 100, INK);
        p.label(note, 1317, 30, PAPER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_credit_keeps_its_licence_and_shortens_only_a_long_author_to_fit() {
        // One unit per letter, so where each cut falls can be read off the
        // expected lines. The real face is measured in the drawing itself.
        let fits = |line: &str| line.chars().count() <= 70;
        assert_eq!(
            history_credit("Djuradj Vujcic", "CC BY 2.0", fits),
            "Photo: Djuradj Vujcic, CC BY 2.0     Wikipedia CC BY-SA 4.0"
        );
        assert_eq!(
            history_credit("", "Public domain", fits),
            "Photo: Public domain     Wikipedia CC BY-SA 4.0"
        );
        let author = "Tomoaki INABA from Brussels, Belgium";
        assert_eq!(
            history_credit(author, "CC BY-SA 3.0 nl", fits),
            "Photo: Tomoaki INABA from…, CC BY-SA 3.0 nl     Wikipedia CC BY-SA 4.0"
        );
        // A cut that lands after a comma does not leave it dangling.
        assert_eq!(
            history_credit(author, "CC BY-SA 3.0 nl", |line| line.chars().count() <= 80),
            "Photo: Tomoaki INABA from Brussels…, CC BY-SA 3.0 nl     Wikipedia CC BY-SA 4.0"
        );
        assert_eq!(
            history_credit("Anyone", "", fits),
            "Wikimedia Commons     Wikipedia CC BY-SA 4.0"
        );
    }

    #[test]
    fn incomplete_paper_uses_the_same_local_edition_without_moons_or_partial_news() {
        let scene = SleepScene::Newspaper;
        let mut partial = DeskData::preview(scene);
        partial.sources.pop();
        for colour in [false, true] {
            let at = SleepMoment {
                unix: 1_798_741_800,
                offset_minutes: 330,
                time_format: crate::TimeFormat::Hours24,
            };
            let draw = |scene: SleepScene, data: &DeskData| {
                let mut panel = Surface::new(400, 540);
                scene.draw_with(&mut panel, colour, at, None, data);
                (panel.pixels, panel.chroma)
            };
            let local = draw(scene, &DeskData::default());
            assert!(local == draw(scene, &partial));
            assert!(local != draw(SleepScene::MoonsPaper, &DeskData::default()));
            assert!(local != draw(scene, &DeskData::preview(scene)));
        }
    }

    #[test]
    fn a_book_whose_pages_are_not_counted_yet_sleeps_without_a_page_line() {
        let at = SleepMoment {
            unix: 1_798_741_800,
            offset_minutes: 330,
            time_format: crate::TimeFormat::Hours24,
        };
        let draw = |page: u32, pages: u32| {
            let mut data = DeskData::preview(SleepScene::Reading);
            data.book = Some(("A Letter Home".into(), page, pages));
            let mut panel = Surface::new(400, 540);
            SleepScene::Reading.draw_with(&mut panel, false, at, None, &data);
            panel.pixels
        };
        // With no line, a count that is not a page count changes nothing.
        assert!(draw(0, 1) == draw(0, 1000));
        assert!(draw(0, 1) != draw(12, 40));
        assert!(draw(12, 40) != draw(12, 41));
    }

    #[test]
    fn missing_content_draws_the_actual_calendar_instead_of_a_setup_message() {
        let at = SleepMoment {
            unix: 1_798_741_800,
            offset_minutes: 330,
            time_format: crate::TimeFormat::Hours24,
        };
        let mut calendar = Surface::new(400, 540);
        SleepScene::MoonsPaper.draw(&mut calendar, false, at, None);
        for scene in [
            SleepScene::Weather,
            SleepScene::News,
            SleepScene::History,
            SleepScene::Reading,
            SleepScene::Family,
            SleepScene::Daylight,
            SleepScene::Sky,
        ] {
            let mut panel = Surface::new(400, 540);
            scene.draw(&mut panel, false, at, None);
            assert!(panel.pixels == calendar.pixels, "{scene:?}");
            assert!(DeskData::preview(scene).ready(scene));
        }
    }
}

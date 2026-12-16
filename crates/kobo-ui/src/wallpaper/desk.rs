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
pub(super) const PAPER: Rgb = [255, 255, 238];
pub(super) const INK: Rgb = [17, 34, 51];
pub(super) const RUST: Rgb = [170, 51, 17];
pub(super) const TEAL: Rgb = [0, 102, 102];
const GOLD: Rgb = [255, 187, 85];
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
    pub history: Option<(String, String)>,
    pub book: Option<(String, u32, u32)>,
    pub streak: u32,
    pub highlight: String,
    pub image: Option<Vec<u8>>,
    pub caption: String,
    pub credit: String,
    pub sample: bool,
}

impl DeskData {
    fn ready(&self, scene: SleepScene) -> bool {
        use SleepScene as S;
        match scene {
            S::Weather => self.weather.is_some() && self.place.is_some(),
            S::Daylight | S::Sky => self.place.is_some(),
            S::News => !self.headlines.is_empty(),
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
            headlines: [
                "A new eye on the southern sky",
                "The long return of the river otter",
                "Inside the library that travels by boat",
            ]
            .map(String::from)
            .to_vec(),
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
                "Ansel Adams  /  1942".into()
            } else {
                String::new()
            },
        }
    }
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
    fn type_at(&mut self, words: &str, span: (i32, i32), base: i32, size: i32, face: Face, c: Rgb) {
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
        let left = self.x0 + self.px(x) + (room - text_width(&label, face, cap)) / 2;
        text(
            self.surface,
            &label,
            (left, self.y0 + self.px(base)),
            face,
            cap,
            c,
        );
    }
    pub(super) fn center(&mut self, words: &str, y: i32, size: i32, c: Rgb) {
        self.type_at(words, (56, 888), y, size, Face::Reading, c);
    }
    pub(super) fn label(&mut self, words: &str, y: i32, size: i32, c: Rgb) {
        self.type_at(&words.to_uppercase(), (52, 896), y, size, Face::Text, c);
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
    fn image(&mut self, bytes: &[u8], (x, y, w, h): (i32, i32, i32, i32)) -> bool {
        let (left, top) = (self.x0 + self.px(x), self.y0 + self.px(y));
        let (width, height) = (self.px(x + w) - self.px(x), self.px(y + h) - self.px(y));
        let Ok(pic) = kobo_image::sleep::prepare(
            bytes,
            (width as u32, height as u32),
            self.surface.chroma.is_some(),
            kobo_image::sleep::Border::None,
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
    if !data.ready(scene) {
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
    let weekday = WEEKDAYS[weekday(day)];
    let dateline = format!("{weekday}    /    {} {month}", d.date);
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
            p.image(photo, (0, 0, 1000, 864));
            p.label(&format!("{place}     /     {dateline}"), 944, 30, TEAL);
            p.rect(58, 980, 884, 4, INK);
            if let Some(w) = &data.weather {
                p.type_at(
                    &format!("{}°", w.temperature),
                    (38, 392),
                    1202,
                    177,
                    Face::Reading,
                    INK,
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
                let message = w
                    .rain
                    .map_or_else(|| condition.to_owned(), |h| format!("Rain from {h:02}:00"));
                p.type_at(&message, (420, 528), 1093, 53, Face::Reading, INK);
                p.type_at(
                    &format!("HIGH {}°     LOW {}°", w.high, w.low),
                    (420, 528),
                    1185,
                    33,
                    Face::Text,
                    RUST,
                );
                p.label(
                    &format!("{condition}    /    Open-Meteo    /    {}", w.time),
                    1300,
                    22,
                    TEAL,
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
            p.label(
                &format!("The daily print    /    {} {month}", d.date),
                81,
                31,
                TEAL,
            );
            let live = p.plate(data, photo, (60, 387, 880, 615));
            p.rect(60, 119, 880, 4, INK);
            p.center(if live { &data.credit } else { artist }, 321, 144, INK);
            p.center(if live { &data.caption } else { title }, 1094, 44, INK);
            p.label(
                if live {
                    "Open access collection"
                } else {
                    medium
                },
                1169,
                25,
                RUST,
            );
            p.rect(60, 1225, 880, 3, INK);
            p.label("The Metropolitan Museum of Art", 1297, 26, INK);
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
            p.label(
                if archive {
                    "NASA    /    Space archive"
                } else {
                    "Astronomy    /    NASA"
                },
                76,
                32,
                GOLD,
            );
            let live = if data.image.is_none() && std::ptr::eq(photo, APOLLO) {
                p.image(photo, (180, 123, 640, 866));
                false
            } else {
                p.plate(data, photo, (0, 123, 1000, 866))
            };
            p.center(if live { &data.caption } else { title }, 1125, 85, PAPER);
            p.paragraph(if live { &data.credit } else { fact }, 1220, 32, 2, GOLD);
        }
        S::Earth => {
            p.label("DSCOVR     /     EPIC", 93, 36, GOLD);
            let live = p.plate(data, EARTH, (18, 138, 964, 964));
            p.center("Earth from space", 1190, 64, PAPER);
            p.label(
                if live {
                    &data.caption
                } else {
                    "NASA    /    13 Dec 2026    /    00:59 UTC"
                },
                1287,
                27,
                GOLD,
            );
        }
        S::Family => {
            if p.plate(data, TETONS, (0, 0, 1000, 1080)) {
                p.center(&data.caption, 1192, 55, INK);
                p.label(&data.credit, 1283, 29, TEAL);
            } else {
                S::MoonsPaper.draw(p.surface, colour, at, note);
                return;
            }
        }
        S::Agenda => {
            p.label(&format!("{month}    /    {}", d.year), 92, 41, TEAL);
            p.center(&d.date.to_string(), 532, 351, INK);
            p.center(weekday, 696, 96, RUST);
            p.rect(62, 765, 876, 5, INK);
            if data.events.is_empty() {
                p.center("No events for today", 964, 54, INK);
            }
            for (i, (time, event)) in data.events.iter().take(3).enumerate() {
                let base = 881 + i as i32 * 111;
                p.type_at(time, (50, 218), base, 38, Face::Mono, TEAL);
                p.type_at(event, (275, 655), base, 50, Face::Reading, INK);
            }
            p.rect(62, 1173, 876, 5, INK);
            p.label(
                &data.weather.as_ref().map_or_else(
                    || format!("Day {} of {total}", ordinal + 1),
                    |w| {
                        format!(
                            "{place}   /   {}°C   ·   High {}°   Low {}°",
                            w.temperature, w.high, w.low
                        )
                    },
                ),
                1280,
                32,
                TEAL,
            );
        }
        S::Year => {
            p.center(&d.year.to_string(), 213, 141, INK);
            p.label(&dateline, 310, 34, TEAL);
            for i in 0..total {
                let x = 82 + (i % 20) as i32 * 44;
                let y = 402 + (i / 20) as i32 * 43;
                if i == ordinal {
                    p.dot(x, y, 21, RUST);
                    p.dot(x, y, 11, PAPER);
                    p.dot(x, y, 6, INK);
                } else {
                    p.dot(x, y, 15, if i < ordinal { TEAL } else { [204, 204, 187] });
                }
            }
            p.label(
                &format!(
                    "Day {} of {total}    /    {} days left",
                    ordinal + 1,
                    total - ordinal - 1
                ),
                1294,
                31,
                INK,
            );
        }
        S::Postcards => {
            let places = [
                (TETONS, "Wyoming", "Grand Teton National Park  /  USA"),
                (WAVE, "Kanagawa", "Sagami Bay  /  Japan"),
                (CYPRESS, "Provence", "Saint-Rémy  /  France"),
                (TOLEDO, "Toledo", "Castile-La Mancha  /  Spain"),
                (ORCHARD, "Arles", "Bouches-du-Rhône  /  France"),
            ];
            let (photo, title, where_) = places[index % places.len()];
            p.image(photo, (43, 45, 914, 862));
            p.label("Greetings from", 988, 34, RUST);
            p.center(title, 1177, 128, INK);
            p.label(where_, 1282, 28, TEAL);
        }
        S::Botanical => {
            let list = [
                (IRIS, "Irises", "Iris", "Spring"),
                (SUNFLOWER, "Sunflowers", "Helianthus annuus", "Summer"),
                (ROSE, "Roses", "Rosa", "Summer"),
                (ORCHARD, "Orchard blossom", "Rosaceae", "Spring"),
            ];
            let (photo, title, latin, season) = list[index % list.len()];
            p.label(
                &format!(
                    "Botanical almanac    /    Plate {:02}",
                    index % list.len() + 1
                ),
                83,
                29,
                TEAL,
            );
            p.image(photo, (74, 141, 852, 794));
            p.center(title, 1080, 104, INK);
            p.center(latin, 1172, 48, TEAL);
            p.label(
                &format!("{season} flowering    /    Van Gogh    /    The Met"),
                1282,
                25,
                RUST,
            );
        }
        S::Reading => {
            let mut title_line = "Reading life".to_owned();
            if data.streak > 0 {
                title_line = format!("Reading life    /    {} day streak", data.streak);
            }
            p.label(&title_line, 96, 35, TEAL);
            if let Some((title, page, pages)) = &data.book {
                if !data
                    .image
                    .as_ref()
                    .is_some_and(|pic| p.image(pic, (218, 170, 564, 730)))
                {
                    p.rect(202, 174, 596, 728, TEAL);
                    p.rect(222, 194, 556, 688, GOLD);
                    p.rect(226, 198, 548, 680, INK);
                    p.center("§", 450, 141, GOLD);
                    p.type_at(title, (253, 494), 605, 54, Face::Reading, PAPER);
                }
                p.center(title, 990, 58, INK);
                let percent = (u64::from(*page) * 100 / u64::from((*pages).max(1))).min(100);
                p.rect(75, 1044, 850, 18, [204; 3]);
                p.rect(75, 1044, (percent * 850 / 100) as i32, 18, TEAL);
                p.label(
                    &format!("Page {page} of {pages}     /     {percent}%"),
                    1133,
                    33,
                    INK,
                );
                if !data.highlight.is_empty() {
                    p.paragraph(&format!("“{}”", data.highlight), 1211, 30, 2, TEAL);
                }
            }
        }
        S::News => {
            p.label(&dateline, 82, 30, TEAL);
            p.rect(50, 123, 900, 6, INK);
            p.center("The Morning Paper", 270, 95, INK);
            p.rect(50, 325, 900, 3, INK);
            for (i, s) in data.headlines.iter().take(3).enumerate() {
                let y = 400 + i as i32 * 280;
                p.label(&format!("0{}", i + 1), y, 30, RUST);
                p.paragraph(s, y + 79, 39, 3, INK);
            }
            p.rect(50, 1214, 900, 4, INK);
            p.label(
                &if data.sample {
                    "Sample edition".to_owned()
                } else if data.credit.is_empty() {
                    "NASA News".to_owned()
                } else {
                    format!("NASA News    /    {}", data.credit)
                },
                1290,
                25,
                TEAL,
            );
        }
        S::History => {
            p.label("On this day", 103, 34, RUST);
            p.center(
                &if data.sample {
                    "16 December".to_owned()
                } else {
                    format!("{} {month}", d.date)
                },
                294,
                99,
                INK,
            );
            p.rect(66, 363, 868, 5, INK);
            if let Some((year, event)) = &data.history {
                if data
                    .image
                    .as_ref()
                    .is_some_and(|bytes| p.image(bytes, (72, 424, 336, 432)))
                {
                    p.type_at(year, (442, 496), 674, 128, Face::Reading, TEAL);
                    p.type_at(
                        if data.sample {
                            "CASSANDRA AUSTEN"
                        } else {
                            "WIKIMEDIA COMMONS"
                        },
                        (446, 488),
                        772,
                        23,
                        Face::Text,
                        RUST,
                    );
                    p.paragraph(event, 957, 34, 5, INK);
                } else {
                    p.center(year, 620, 171, TEAL);
                    p.paragraph(event, 761, 43, 7, INK);
                }
            }
            p.label(
                if data.sample {
                    "Sample edition"
                } else {
                    "Wikipedia    /    CC BY-SA 4.0"
                },
                1296,
                25,
                RUST,
            );
        }
        S::MoonsNight | S::MoonsPaper => scene.draw(p.surface, colour, at, None),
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
    fn missing_content_draws_the_actual_calendar_instead_of_a_setup_message() {
        let at = SleepMoment {
            unix: 1_798_741_800,
            offset_minutes: 330,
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

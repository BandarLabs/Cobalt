//! Fixed HTTPS sources. A feed cannot choose an arbitrary host for the
//! second request. Every download shares a cancellation flag and byte caps.
use super::prints;
use kobo_json::Value;
use kobo_ui::{DeskData, DeskPlace, DeskWeather, NewsEdition, SleepMoment, SleepScene as Scene};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const TEXT: u32 = 768 * 1024;
const IMAGE: u32 = 4 * 1024 * 1024;
/// The stories a front page has places for.
const STORIES: usize = 5;
type Get<'a> = dyn Fn(&str, u32) -> Option<Vec<u8>> + 'a;

fn json(get: &Get<'_>, url: &str) -> Option<Value> {
    let bytes = get(url, TEXT)?;
    kobo_json::parse(std::str::from_utf8(&bytes).ok()?).ok()
}
fn short(s: &str, n: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(n)
        .collect()
}
fn field(item: &Value, key: &str) -> Option<String> {
    let text = short(item.get(key)?.as_str()?, 120);
    (!text.is_empty()).then_some(text)
}
fn photo(get: &Get<'_>, url: &str) -> Option<Vec<u8>> {
    let image = get(url, IMAGE)?;
    kobo_image::decode(&image).ok()?;
    Some(image)
}
fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    Some(s.split_once(start)?.1.split_once(end)?.0)
}

fn weather(get: &Get<'_>, p: &DeskPlace, now: SleepMoment) -> Option<DeskWeather> {
    let url=format!("https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}&current=temperature_2m,weather_code&hourly=precipitation_probability&daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=1",p.latitude,p.longitude);
    let forecast = json(get, &url)?;
    let current = forecast.get("current")?;
    let (date, time) = current.get("time")?.as_str()?.split_once('T')?;
    if date != now.date() || time.len() != 5 {
        return None;
    }
    let hour = time.get(..2)?.parse::<usize>().ok()?;
    let rain = forecast
        .get("hourly")?
        .get("precipitation_probability")?
        .as_array()?
        .iter()
        .take(24)
        .enumerate()
        .skip(hour + 1)
        .find_map(|(i, prob)| {
            (prob.as_i64()? >= 60)
                .then(|| u8::try_from(i).ok())
                .flatten()
        });
    let daily = forecast.get("daily")?;
    let temp = |v: &Value| -> Option<i16> {
        let value = v.as_f64()?.round();
        if !(-100.0..=80.0).contains(&value) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, reason = "checked temperature range")]
        Some(value as i16)
    };
    Some(DeskWeather {
        temperature: temp(current.get("temperature_2m")?)?,
        code: u16::try_from(current.get("weather_code")?.as_i64()?).ok()?,
        high: temp(daily.get("temperature_2m_max")?.index(0)?)?,
        low: temp(daily.get("temperature_2m_min")?.index(0)?)?,
        time: time.into(),
        rain,
    })
}

fn earth(get: &Get<'_>, data: &mut DeskData) -> Option<()> {
    let list = json(get, "https://epic.gsfc.nasa.gov/api/natural")?;
    let capture = list
        .as_array()?
        .iter()
        .max_by_key(|item| item.get("date").and_then(Value::as_str))?;
    let stamp = capture.get("date")?.as_str()?;
    let day_path = stamp.get(..10)?;
    let id = capture.get("image")?.as_str()?;
    if !day_path.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    data.image = Some(photo(
        get,
        &format!(
            "https://epic.gsfc.nasa.gov/archive/natural/{}/jpg/{id}.jpg",
            day_path.replace('-', "/")
        ),
    )?);
    data.caption = format!("NASA     {} UTC", stamp.get(..16)?);
    Some(())
}

fn art(get: &Get<'_>, day: usize, data: &mut DeskData) -> Option<()> {
    // Vetted objects only, plus a fresh public-domain check at every lookup.
    let ids = [
        45434, 436_535, 438_817, 436_528, 436_575, 436_534, 436_527, 436_524, 436_525, 436_530,
        436_532, 437_984, 45431, 436_121,
    ];
    // Three prints and then a painting or a colour print, so that a reader
    // with a colour screen is not grey for a season.
    let print = (day % 4 != 0).then(|| prints::on(day / 4 * 3 + day % 4 - 1));
    let id = print.map_or(ids[day / 4 % ids.len()], |print| print.id);
    let item = json(
        get,
        &format!("https://collectionapi.metmuseum.org/public/collection/v1/objects/{id}"),
    )?;
    if !item.get("isPublicDomain")?.as_bool()? {
        return None;
    }
    let photograph = |name| {
        item.get(name)?
            .as_str()
            .filter(|url| url.starts_with("https://images.metmuseum.org/CRDImages/"))
    };
    let small = photograph("primaryImageSmall")?;
    if let Some(print) = print {
        data.caption = print.title.into();
        data.credit = format!("{}     {}, {}", print.artist, print.technique, print.date);
        // The lines of an engraving are lost in the small picture, so the
        // full one is read at the size of a panel. The small one stands in
        // where that cannot be had.
        data.image = Some(
            photograph("primaryImage")
                .and_then(|large| get(large, IMAGE))
                .and_then(|bytes| prints::hung(&bytes))
                .or_else(|| prints::hung(&get(small, IMAGE)?))?,
        );
        return Some(());
    }
    data.caption = field(&item, "title")?
        .split(['(', ','])
        .next()?
        .trim()
        .into();
    data.credit = field(&item, "artistDisplayName").unwrap_or_else(|| "Japan".into());
    if id == 45434 {
        data.credit = "Hokusai".into();
    }
    data.image = Some(photo(get, small)?);
    Some(())
}

fn rss_title(item: &str) -> Option<String> {
    let title = between(item, "<title>", "</title>")?.trim();
    let title = between(title, "<![CDATA[", "]]>").unwrap_or(title);
    let title = short(
        &title
            .replace("&#8217;", "’")
            .replace("&#8211;", "–")
            .replace("&#8216;", "‘")
            .replace("&#8220;", "“")
            .replace("&#8221;", "”")
            .replace("&#39;", "’")
            .replace("&apos;", "’")
            .replace("&quot;", "\"")
            .replace("&amp;", "&"),
        320,
    );
    (!title.is_empty()).then_some(title)
}

/// Both hosts Wikipedia serves Commons pictures from. Anything else is a
/// third-party or non-free local upload and is never asked about.
const COMMONS: [&str; 2] = [
    "https://upload.wikimedia.org/wikipedia/commons/",
    "https://thumb.wikimedia.org/wikipedia/commons/",
];
/// Enough pictures to cover every event seen so far, and a bound on the
/// length of the one Commons request that asks about all of them.
const MOST_PICTURES: usize = 8;
/// Longer credits are cut here and then shortened to the line on screen.
const LONGEST_ARTIST: usize = 80;

/// A Commons photograph with the credit its licence asks for.
#[derive(Debug, PartialEq)]
struct Credited {
    image: Vec<u8>,
    /// Empty only for a public-domain or CC0 picture with no usable name.
    artist: String,
    licence: String,
}

/// The Commons file name behind an article picture, still percent-encoded
/// as it is in the address. An original sits at `a/ab/Name.jpg` and a
/// scaled copy at `thumb/a/ab/Name.jpg/960px-Name.jpg`; both name the same
/// file, so both are looked up rather than skipping half the pictures.
fn commons_file(url: &str) -> Option<&str> {
    let url = url.split('?').next()?;
    let path = COMMONS.iter().find_map(|host| url.strip_prefix(host))?;
    let parts = path.split('/').collect::<Vec<_>>();
    let (["thumb", shard, folder, file, _] | [shard, folder, file]) = parts.as_slice() else {
        return None;
    };
    let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
    (shard.len() == 1
        && folder.len() == 2
        && folder.starts_with(shard)
        && hex(folder)
        && file.len() <= 240
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._()%".contains(&b))
        && std::path::Path::new(file)
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("jpg") || x.eq_ignore_ascii_case("jpeg")))
    .then_some(file)
}

/// The page title Commons answers with for a file named in an address.
fn commons_title(file: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(file.len());
    let mut rest = file.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(b);
            rest = tail;
        }
    }
    Some(format!(
        "File:{}",
        String::from_utf8(bytes).ok()?.replace('_', " ")
    ))
}

/// Whether the reader may grey, crop and dither the picture on a product
/// that is sold, and whether the licence asks for the author's name.
/// Only the exact Commons short names of public domain, CC0, CC BY and
/// CC BY-SA pass, with or without a version's jurisdiction such as `nl` or
/// `igo`. Non-commercial, no-derivatives, GFDL-only and anything
/// unrecognised are refused rather than guessed at.
fn needs_attribution(licence: &str) -> Option<bool> {
    if matches!(licence, "Public domain" | "CC0" | "CC0 1.0") {
        return Some(false);
    }
    let words = licence.split(' ').collect::<Vec<_>>();
    let (["CC", kind, version] | ["CC", kind, version, _]) = words.as_slice() else {
        return None;
    };
    let version_ok =
        matches!(version.as_bytes(), [a, b'.', b] if a.is_ascii_digit() && b.is_ascii_digit());
    let place_ok = words.get(3).is_none_or(|place| {
        (2..=3).contains(&place.len()) && place.bytes().all(|b| b.is_ascii_lowercase())
    });
    (matches!(*kind, "BY" | "BY-SA") && version_ok && place_ok).then_some(true)
}

/// Commons gives the author as a fragment of HTML, often a link to a user
/// page, sometimes with a hidden copy of the same words for screen readers.
/// Keep the visible words only, as one line of plain text.
fn plain_text(html: &str) -> String {
    let mut visible = String::new();
    // One entry per open element: whether it hides what it holds.
    let mut hidden: Vec<bool> = Vec::new();
    let mut rest = html;
    loop {
        let (words, tag) = match rest.split_once('<') {
            Some((words, tail)) => (words, Some(tail)),
            None => (rest, None),
        };
        if !hidden.contains(&true) {
            visible.push_str(words);
            visible.push(' ');
        }
        let Some((tag, tail)) = tag.and_then(|tail| tail.split_once('>')) else {
            break;
        };
        rest = tail;
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/')
            .find(|s| !s.is_empty())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if tag.starts_with('/') {
            hidden.pop();
        } else if !tag.ends_with('/')
            && !tag.starts_with('!')
            && !matches!(name.as_str(), "br" | "img" | "hr" | "wbr" | "meta" | "link")
        {
            let style = tag.replace(char::is_whitespace, "").to_ascii_lowercase();
            hidden.push(style.contains("display:none"));
        }
    }
    let text = short(&decode_entities(&visible), LONGEST_ARTIST + 1);
    if text.chars().count() > LONGEST_ARTIST {
        let cut: String = text.chars().take(LONGEST_ARTIST).collect();
        return format!("{}…", cut.trim_end());
    }
    text
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, tail)) = rest.split_once('&') {
        out.push_str(before);
        let entity = tail
            .split_once(';')
            .filter(|(name, _)| name.len() <= 8)
            .and_then(|(name, after)| {
                let c = match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => ' ',
                    _ => {
                        let code = name.strip_prefix('#')?;
                        let code = match code.strip_prefix(['x', 'X']) {
                            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                            None => code.parse().ok()?,
                        };
                        char::from_u32(code).filter(|c| !c.is_control())?
                    }
                };
                Some((c, after))
            });
        if let Some((c, after)) = entity {
            out.push(c);
            rest = after;
        } else {
            out.push('&');
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

/// A name that says nobody is known, often followed by a note on where
/// the picture came from, gives no attribution to show. A name the panel
/// cannot draw would show as boxes, which credits nobody either.
fn usable_artist(artist: &str) -> bool {
    let plain = artist.to_lowercase();
    let first = plain
        .split(|c: char| !c.is_alphanumeric())
        .find(|word| !word.is_empty());
    first.is_some_and(|word| !matches!(word, "unknown" | "anonymous" | "author" | "unidentified"))
        && kobo_ui::undrawable_in(&artist.to_uppercase(), kobo_ui::Face::Text).is_none()
}

/// Every Commons picture of the event, asked about in one request because
/// Commons limits how often it may be asked. The first one whose licence
/// allows a sold reader to show it altered, with its author where the
/// licence wants one, is the event's picture. Never use an article
/// thumbnail as evidence of permission, or accept a third-party image host.
fn historical_photo(get: &Get<'_>, event: &Value) -> Option<Credited> {
    let mut files = Vec::new();
    for page in event.get("pages")?.as_array()? {
        let file = page
            .get("originalimage")
            .and_then(|image| image.get("source")?.as_str())
            .and_then(commons_file);
        if let Some(file) = file.filter(|file| !files.contains(file)) {
            files.push(file);
        }
    }
    files.truncate(MOST_PICTURES);
    if files.is_empty() {
        return None;
    }
    let titles = files
        .iter()
        .map(|file| format!("File%3A{file}"))
        .collect::<Vec<_>>()
        .join("%7C");
    let item = json(get, &format!("https://commons.wikimedia.org/w/api.php?action=query&format=json&formatversion=2&prop=imageinfo&iiprop=extmetadata%7Curl&iiurlwidth=800&iiextmetadatafilter=LicenseShortName%7CArtist&titles={titles}"))?;
    let query = item.get("query")?;
    let pages = query.get("pages")?.as_array()?;
    let normalized = query
        .get("normalized")
        .and_then(Value::as_array)
        .unwrap_or_default();
    files.iter().find_map(|file| {
        let asked = commons_title(file)?;
        // Commons answers with its own spelling of each title and says
        // which spelling it made of each one asked for.
        let title = normalized
            .iter()
            .find(|n| {
                n.get("from").and_then(Value::as_str) == Some(asked.replace(' ', "_").as_str())
            })
            .and_then(|n| n.get("to")?.as_str())
            .unwrap_or(&asked);
        let page = pages
            .iter()
            .find(|page| page.get("title").and_then(Value::as_str) == Some(title))?;
        let info = page.get("imageinfo")?.index(0)?;
        let meta = info.get("extmetadata")?;
        let value = |key| meta.get(key)?.get("value")?.as_str();
        let licence = value("LicenseShortName")?;
        let attribution = needs_attribution(licence)?;
        let artist = value("Artist").map(plain_text).unwrap_or_default();
        let artist = if usable_artist(&artist) {
            artist
        } else if attribution {
            return None;
        } else {
            String::new()
        };
        let url = info.get("thumburl")?.as_str()?.split('?').next()?;
        if !COMMONS.iter().any(|prefix| url.starts_with(prefix)) {
            return None;
        }
        Some(Credited {
            image: photo(get, url)?,
            artist,
            licence: licence.to_owned(),
        })
    })
}

fn history(get: &Get<'_>, now: SleepMoment, day: usize, data: &mut DeskData) -> Option<()> {
    let today = now.date();
    let md = today.get(5..)?.replace('-', "/");
    let feed = json(
        get,
        &format!("https://api.wikimedia.org/feed/v1/wikipedia/en/onthisday/selected/{md}"),
    )?;
    let events = feed.get("selected")?.as_array()?;
    let event = events.get(day.checked_rem(events.len())?)?;
    data.history = Some((
        event.get("year")?.as_i64()?.to_string(),
        short(
            &event
                .get("text")?
                .as_str()?
                .replace(" (audio featured)", "")
                .replace(" (pictured)", ""),
            380,
        ),
    ));
    if let Some(photo) = historical_photo(get, event) {
        data.image = Some(photo.image);
        data.credit = photo.artist;
        data.licence = photo.licence;
    }
    Some(())
}

// Google News currently lists the publishers of related articles in
// escaped HTML. Count distinct labels only. These can include syndication,
// so this is a coverage hint, never a reliability or verification score.
// With no recognised markup every story ties and feed order wins.
fn coverage(item: &str) -> usize {
    let mut names = Vec::new();
    let description = between(item, "<description>", "</description>").unwrap_or_default();
    for entry in description.split("&lt;li&gt;").skip(1).take(12) {
        let Some(name) = entry
            .split_once("&lt;font ")
            .and_then(|(_, font)| between(font, "&gt;", "&lt;/font&gt;"))
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 160)
        else {
            continue;
        };
        if !names
            .iter()
            .any(|other: &&str| other.eq_ignore_ascii_case(name))
        {
            names.push(name);
        }
    }
    names.len().max(1)
}

// Titles and publisher names only. No article links, tracking redirects,
// publisher images or HTML from the description are loaded.
fn newspaper(edition: &NewsEdition, get: &Get<'_>) -> Option<DeskData> {
    let mut columns = Vec::new();
    for &topic in &edition.sections {
        let path = if topic == "top" {
            String::new()
        } else {
            format!("/headlines/section/topic/{}", topic.to_ascii_uppercase())
        };
        let country = edition.country;
        let url = format!(
            "https://news.google.com/rss{path}?hl=en-{country}&gl={country}&ceid={country}:en"
        );
        let rss = String::from_utf8(get(&url, TEXT)?).ok()?;
        let stories = rss
            .split("<item>")
            .skip(1)
            .filter_map(|item| {
                let item = item.split_once("</item>")?.0;
                let title = rss_title(item)?;
                let source = between(item, "<source ", "</source>")?.split_once('>')?.1;
                let publisher = short(&source.replace("&amp;", "&"), 45);
                if publisher.is_empty() {
                    return None;
                }
                let text = title
                    .strip_suffix(&format!(" - {publisher}"))
                    .unwrap_or(&title)
                    .trim();
                if text.is_empty() || text.chars().count() >= 320 {
                    return None;
                }
                let breadth = if edition.prefer_coverage {
                    coverage(item)
                } else {
                    1
                };
                Some((text.to_owned(), (topic.to_owned(), publisher), breadth))
            })
            .take(8)
            .collect::<Vec<_>>();
        columns.push(stories);
    }
    let mut data = DeskData {
        caption: edition.title().to_owned(),
        ..DeskData::default()
    };
    // One story from each section in turn, until the page is full or no
    // section has another. A quiet section gives its place to the next.
    let mut turn = 0;
    let mut quiet = 0;
    while data.headlines.len() < STORIES && quiet < columns.len() {
        // min_by_key keeps the first equal item. Never promote a short
        // headline just because it is easier to typeset.
        let next = columns[turn % columns.len()]
            .iter()
            .filter(|(title, _, _)| !data.headlines.iter().any(|s| s.eq_ignore_ascii_case(title)))
            .min_by_key(|(_, _, count)| std::cmp::Reverse(*count));
        turn += 1;
        if let Some((title, source, _)) = next {
            quiet = 0;
            data.headlines.push(title.clone());
            data.sources.push(source.clone());
        } else {
            quiet += 1;
        }
    }
    (!data.headlines.is_empty()).then_some(data)
}

fn update(
    scene: Scene,
    now: SleepMoment,
    place: Option<&DeskPlace>,
    get: &Get<'_>,
) -> Option<DeskData> {
    let mut data = DeskData::default();
    let day = usize::try_from(now.day_number()).ok()?;
    match scene {
        Scene::Weather => data.weather = Some(weather(get, place?, now)?),
        Scene::Museum => art(get, day, &mut data)?,
        Scene::Earth => earth(get, &mut data)?,
        Scene::Archive => {
            let rss =
                String::from_utf8(get("https://www.nasa.gov/feeds/iotd-feed/", TEXT)?).ok()?;
            let item = rss.split("<item>").nth(1)?;
            let url = between(item, "<enclosure url=\"", "\"")?;
            if !url.starts_with("https://www.nasa.gov/wp-content/uploads/")
                || !std::path::Path::new(url)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("jpg"))
                || url.contains(['?', '#'])
            {
                return None;
            }
            data.caption = rss_title(item)?;
            data.credit = format!(
                "NASA     {}",
                between(item, "<pubDate>", "</pubDate>")?.get(..16)?
            );
            data.image = Some(photo(get, &format!("{url}?w=1024"))?);
        }
        Scene::Astronomy => {
            // Museum-style rotation of agency archive plates. No API key
            // and no assumption that a guest APOD photographer waived rights.
            let objects = [
                (
                    "PIA01322",
                    "Orion",
                    "NASA/JPL-Caltech/STScI · Young stars in a stellar nursery",
                ),
                (
                    "PIA16884",
                    "The Small Magellanic Cloud",
                    "NASA/CXC/JPL-Caltech/STScI · A neighbouring galaxy",
                ),
                (
                    "PIA00506",
                    "Jupiter",
                    "NASA/JPL · Towering clouds in Jupiter’s atmosphere",
                ),
                (
                    "PIA01492",
                    "Neptune",
                    "NASA/JPL · Voyager 2 approaches the ice giant",
                ),
            ];
            let (id, title, credit) = objects[day % objects.len()];
            data.caption = title.into();
            data.credit = credit.into();
            data.image = Some(photo(
                get,
                &format!("https://images-assets.nasa.gov/image/{id}/{id}~medium.jpg"),
            )?);
        }
        Scene::News => {
            let rss = String::from_utf8(get("https://www.nasa.gov/feed/", TEXT)?).ok()?;
            data.headlines = rss
                .split("<item>")
                .skip(1)
                .filter_map(rss_title)
                .map(|title| {
                    if title.starts_with("APOD:") {
                        if let Some((_, subject)) = title.split_once(" – ") {
                            return subject.to_owned();
                        }
                    }
                    title
                })
                .take(3)
                .collect();
            if data.headlines.len() < 3 {
                return None;
            }
            data.credit = between(&rss, "<lastBuildDate>", "</lastBuildDate>")?
                .get(..16)?
                .into();
        }
        Scene::History => history(get, now, day, &mut data)?,
        _ => return None,
    }
    Some(data)
}

#[derive(Clone, PartialEq)]
pub struct Request {
    scene: Scene,
    edition: Option<NewsEdition>,
    place: Option<DeskPlace>,
    now: SleepMoment,
    until: i64,
}

static CACHE: Mutex<Option<(Request, DeskData)>> = Mutex::new(None);
impl Request {
    #[must_use]
    pub fn new(
        scene: Scene,
        now: SleepMoment,
        desk: bool,
        place: Option<DeskPlace>,
    ) -> Option<Self> {
        if !matches!(
            scene,
            Scene::Weather
                | Scene::Museum
                | Scene::Earth
                | Scene::Archive
                | Scene::Astronomy
                | Scene::News
                | Scene::History
        ) {
            return None;
        }
        let place = if scene == Scene::Weather {
            Some(place?)
        } else {
            None
        };
        Some(Self {
            scene,
            edition: None,
            place,
            now,
            until: scene.next_refresh(now, desk)?,
        })
    }
    #[must_use]
    pub fn newspaper(now: SleepMoment, desk: bool, edition: &str) -> Option<Self> {
        let scene = Scene::Newspaper;
        let edition = NewsEdition::parse(edition)?;
        Some(Self {
            scene,
            edition: Some(edition),
            place: None,
            now,
            until: scene.next_refresh(now, desk)?,
        })
    }
    /// A download started in Settings can serve the next sleep only for
    /// the same source, edition and local refresh window as a cached page.
    #[must_use]
    pub fn covers(&self, next: &Self) -> bool {
        self.scene == next.scene
            && self.place == next.place
            && self.edition == next.edition
            && self.now.offset_minutes == next.now.offset_minutes
            && (self.now.unix..self.until.min(next.until)).contains(&next.now.unix)
    }
    #[must_use]
    pub fn cached(&self) -> Option<DeskData> {
        let guard = CACHE.lock().ok()?;
        let (key, data) = guard.as_ref()?;
        key.covers(self).then(|| data.clone())
    }
    /// The caller owns the deadline. Never replace a good plate with a
    /// partial image, a failed request or a cancelled reply.
    #[must_use]
    pub fn fetch(&self, cancel: &AtomicBool) -> bool {
        let get = |url: &str, limit| {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            kobo_net::fetch_from_controlled(
                url,
                0,
                limit,
                None,
                &[],
                kobo_net::RequestOptions::default(),
                cancel,
            )
            .ok()
        };
        let response = match &self.edition {
            Some(edition) => newspaper(edition, &get),
            None => update(self.scene, self.now, self.place.as_ref(), &get),
        };
        let Some(data) = response else {
            return false;
        };
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        if let Ok(mut slot) = CACHE.lock() {
            *slot = Some((self.clone(), data));
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: SleepMoment = SleepMoment {
        unix: 1_797_413_400,
        offset_minutes: 330,
        time_format: kobo_ui::TimeFormat::Hours24,
    };
    #[test]
    fn saved_paper_only_serves_the_same_edition_and_refresh_window() {
        let make = |at, edition| Request::newspaper(at, false, edition).unwrap();
        let edition = "IN:top,technology,world";
        let saved = make(NOW, edition);
        let mut sleep = NOW;
        sleep.unix += 5;
        assert!(saved.covers(&make(sleep, edition)));
        for other in [
            "GB:top,technology,world",
            "IN:top,world,technology",
            "IN:top,technology,world:feed",
        ] {
            assert!(!saved.covers(&make(sleep, other)));
        }
        sleep.unix = saved.until;
        assert!(!saved.covers(&make(sleep, edition)));
    }

    #[test]
    fn regional_paper_requires_a_complete_attributed_edition() {
        let edition = NewsEdition::parse("IN:top,science").unwrap();
        let result = newspaper(&edition, &|url, _| {
            use std::fmt::Write as _;
            assert!(url.starts_with("https://news.google.com/rss"));
            assert!(url.ends_with("hl=en-IN&gl=IN&ceid=IN:en"));
            let long = "Long story ".repeat(12);
            let titles = if url.contains("/SCIENCE?") {
                ["Same", long.as_str(), "Space"]
            } else {
                ["Same", "Markets", "Travel"]
            };
            let mut rss = String::new();
            for title in titles {
                write!(rss, r#"<item><title>{title} - Daily</title><source url="https://invalid.example">Daily</source></item>"#).unwrap();
            }
            Some(rss.into_bytes())
        }).unwrap();
        assert_eq!(
            result.headlines,
            [
                "Same",
                "Long story ".repeat(12).trim(),
                "Markets",
                "Space",
                "Travel"
            ]
        );
        assert_eq!(result.sources[1], ("science".into(), "Daily".into()));
        assert_eq!(result.sources.len(), result.headlines.len());
        assert!(newspaper(&edition, &|_, _| Some(
            b"<item><title>Missing source</title></item>".to_vec()
        ))
        .is_none());
        assert!(Request::new(Scene::Newspaper, NOW, false, None).is_none());
        assert!(Request::newspaper(NOW, false, "IN:").is_none());
        assert!(Request::newspaper(NOW, false, "IN:business").is_some());
    }

    #[test]
    fn a_quiet_section_gives_its_place_away_and_one_story_is_still_a_paper() {
        let read = |science: &'static str| {
            let edition = NewsEdition::parse("GB:science,world").unwrap();
            newspaper(&edition, &|url, _| {
                let titles = if url.contains("/SCIENCE?") {
                    science
                } else {
                    "One Two Three"
                };
                let items = titles.split_whitespace().map(|title| {
                    format!(
                        r#"<item><title>{title}</title><source url="unused">Daily</source></item>"#
                    )
                });
                Some(items.collect::<String>().into_bytes())
            })
            .unwrap()
        };
        assert_eq!(read("Moss").headlines, ["Moss", "One", "Two", "Three"]);
        assert_eq!(read("").headlines, ["One", "Two", "Three"]);
        let edition = NewsEdition::parse("GB:top").unwrap();
        let one = r#"<item><title>Only</title><source url="unused">Daily</source></item>"#;
        let paper = newspaper(&edition, &|_, _| Some(one.into())).unwrap();
        assert_eq!(paper.headlines, ["Only"]);
        // Every section has to answer. Half an edition is not the one the
        // owner chose, and the almanac is a whole page.
        let edition = NewsEdition::parse("GB:top,science").unwrap();
        assert!(newspaper(&edition, &|url, _| {
            (!url.contains("/SCIENCE?")).then(|| one.into())
        })
        .is_none());
    }

    #[test]
    fn coverage_counts_distinct_publishers_and_keeps_feed_order_on_ties() {
        use std::fmt::Write as _;
        let mut rss = String::new();
        for (title, publishers) in [
            ("Brief", "A a A"),
            ("Original report", "B C D"),
            ("Follow-up", "B D C"),
        ] {
            write!(
                rss,
                "<item><title>{title}</title><source url='unused'>Daily</source><description>"
            )
            .unwrap();
            for name in publishers.split_whitespace() {
                rss.push_str("&lt;li&gt;&lt;font color='black'&gt;");
                rss.push_str(name);
                rss.push_str("&lt;/font&gt;&lt;/li&gt;");
            }
            rss.push_str("</description></item>");
        }
        let read = |selection| {
            newspaper(&NewsEdition::parse(selection).unwrap(), &|_, _| {
                Some(rss.as_bytes().to_vec())
            })
            .unwrap()
            .headlines
        };
        assert_eq!(read("NZ:top"), ["Original report", "Follow-up", "Brief"]);
        assert_eq!(
            read("NZ:top:feed"),
            ["Brief", "Original report", "Follow-up"]
        );
        assert_eq!(
            coverage("<description>Unrecognised layout</description>"),
            1
        );
    }

    #[test]
    fn reject_nonpublic_art_and_offsite_images_before_fetching_pixels() {
        for object in [
            r#"{"isPublicDomain":false}"#,
            r#"{"isPublicDomain":true,"primaryImageSmall":"https://invalid.example/","title":"x"}"#,
        ] {
            // Four days in a row, so that a painting and a print both come up.
            for later in 0..4 {
                let mut day = NOW;
                day.unix += later * 86_400;
                assert!(update(Scene::Museum, day, None, &|url, _| {
                    assert!(url.starts_with("https://collectionapi.metmuseum.org/"));
                    Some(object.as_bytes().to_vec())
                })
                .is_none());
            }
        }
    }
    #[test]
    fn a_print_is_shown_from_its_large_photograph_or_else_from_the_small_one() {
        const RECORD: &str = r#"{"isPublicDomain":true,"primaryImage":"https://images.metmuseum.org/CRDImages/dp/original/x.jpg","primaryImageSmall":"https://images.metmuseum.org/CRDImages/dp/web-large/x.jpg","title":"x"}"#;
        for large in [true, false] {
            let mut data = DeskData::default();
            art(
                &|url, _| {
                    if url.starts_with("https://collectionapi") {
                        return Some(RECORD.as_bytes().to_vec());
                    }
                    assert!(url.starts_with("https://images.metmuseum.org/CRDImages/"));
                    (large == url.contains("/original/")).then(|| PICTURE.to_vec())
                },
                1,
                &mut data,
            )
            .expect("a print");
            assert!(kobo_image::decode(&data.image.expect("a picture")).is_ok());
            assert!(!data.caption.is_empty() && data.credit.contains(", "));
        }
    }
    #[test]
    fn no_private_requests_or_location_leak() {
        for scene in [
            Scene::Agenda,
            Scene::Family,
            Scene::Reading,
            Scene::FrontPage,
            Scene::Chess,
            Scene::MoonsPaper,
            Scene::Random,
            Scene::Weather,
        ] {
            assert!(Request::new(scene, NOW, false, None).is_none());
        }
    }
    const PICTURE: &[u8] = include_bytes!("../../../kobo-ui/src/wallpaper/plates/436575.jpg");

    /// An event whose pages carry these article pictures, in this order.
    fn event_json(sources: &[&str]) -> String {
        let pages = sources
            .iter()
            .map(|source| format!(r#"{{"originalimage":{{"source":"{source}?utm_source=x"}}}}"#))
            .collect::<Vec<_>>()
            .join(",");
        format!(r#"{{"year":1983,"text":"An event.","pages":[{pages}]}}"#)
    }
    fn event(sources: &[&str]) -> Value {
        kobo_json::parse(&event_json(sources)).unwrap()
    }

    /// A Commons reply about files given as (title, licence, author as a
    /// JSON string of HTML), listed in an order of its own as Commons does.
    fn commons(files: &[(&str, &str, &str)]) -> String {
        let normalized = files
            .iter()
            .map(|(title, _, _)| {
                format!(
                    r#"{{"from":"File:{}","to":"File:{title}"}}"#,
                    title.replace(' ', "_")
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let pages = files
            .iter()
            .rev()
            .map(|(title, licence, artist)| {
                let file = title.replace(' ', "_");
                let artist = if artist.is_empty() {
                    String::new()
                } else {
                    format!(r#","Artist":{{"value":{artist}}}"#)
                };
                format!(
                    r#"{{"title":"File:{title}","imageinfo":[{{"thumburl":"https://thumb.wikimedia.org/wikipedia/commons/thumb/a/ab/{file}/960px-{file}?utm_source=x","extmetadata":{{"LicenseShortName":{{"value":"{licence}"}}{artist}}}}}]}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(r#"{{"query":{{"normalized":[{normalized}],"pages":[{pages}]}}}}"#)
    }

    /// Looks the event's pictures up against a canned Commons reply and
    /// says which picture was fetched, with its credit, and how many times
    /// Commons was asked.
    fn choose(event: &Value, reply: &str) -> (Option<(String, String)>, Vec<String>, usize) {
        let asked = std::cell::RefCell::new(Vec::new());
        let get = |url: &str, _| {
            asked.borrow_mut().push(url.to_owned());
            if url.starts_with("https://commons.wikimedia.org/w/api.php?") {
                Some(reply.as_bytes().to_vec())
            } else {
                assert!(url.starts_with("https://thumb.wikimedia.org/wikipedia/commons/thumb/"));
                Some(PICTURE.to_vec())
            }
        };
        let chosen = historical_photo(&get, event).map(|photo| {
            assert_eq!(photo.image, PICTURE);
            (photo.artist, photo.licence)
        });
        let asked = asked.into_inner();
        let lookups = asked
            .iter()
            .filter(|url| url.starts_with("https://commons.wikimedia.org/"))
            .count();
        let fetched = asked
            .into_iter()
            .filter(|url| !url.starts_with("https://commons.wikimedia.org/"))
            .collect();
        (chosen, fetched, lookups)
    }

    #[test]
    fn a_cc_by_photograph_is_shown_with_its_author_after_a_single_commons_request() {
        let event =
            event(&["https://upload.wikimedia.org/wikipedia/commons/c/ce/Trophy_photo.jpg"]);
        let reply = commons(&[(
            "Trophy photo.jpg",
            "CC BY 2.0",
            r#""<a href=\"//commons.wikimedia.org/wiki/User:Vujcic\" title=\"User:Vujcic\">Djuradj Vujcic</a>""#,
        )]);
        let (chosen, fetched, lookups) = choose(&event, &reply);
        assert_eq!(chosen, Some(("Djuradj Vujcic".into(), "CC BY 2.0".into())));
        assert_eq!(
            fetched,
            ["https://thumb.wikimedia.org/wikipedia/commons/thumb/a/ab/Trophy_photo.jpg/960px-Trophy_photo.jpg"]
        );
        assert_eq!(lookups, 1);
    }

    #[test]
    fn the_next_picture_of_the_same_event_is_used_when_the_first_ones_are_gfdl_or_non_commercial() {
        let event = event(&[
            "https://upload.wikimedia.org/wikipedia/commons/1/12/Free_documentation.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/3/34/Not_for_sale.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/5/56/Share_alike.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/7/78/Also_fine.jpg",
        ]);
        let reply = commons(&[
            ("Free documentation.jpg", "GFDL", r#""A. Author""#),
            ("Not for sale.jpg", "CC BY-NC-SA 2.0", r#""B. Author""#),
            ("Share alike.jpg", "CC BY-SA 3.0 nl", r#""C. Author""#),
            ("Also fine.jpg", "Public domain", r#""D. Author""#),
        ]);
        let (chosen, fetched, lookups) = choose(&event, &reply);
        assert_eq!(chosen, Some(("C. Author".into(), "CC BY-SA 3.0 nl".into())));
        assert_eq!(fetched.len(), 1);
        assert!(fetched[0].ends_with("/960px-Share_alike.jpg"));
        assert_eq!(lookups, 1);
    }

    #[test]
    fn a_jpeg_and_a_scaled_copy_on_the_thumbnail_host_are_both_asked_about_in_one_request() {
        assert_eq!(
            commons_file("https://upload.wikimedia.org/wikipedia/commons/4/49/Gaia_spacecraft.jpeg?utm_source=x"),
            Some("Gaia_spacecraft.jpeg")
        );
        assert_eq!(
            commons_file("https://thumb.wikimedia.org/wikipedia/commons/thumb/4/44/Ankara_from_bus_station.jpg/3840px-Ankara_from_bus_station.jpg"),
            Some("Ankara_from_bus_station.jpg")
        );
        for refused in [
            "https://thumb.wikimedia.org/wikipedia/commons/thumb/9/99/Logo.svg/250px-Logo.svg.png",
            "https://upload.wikimedia.org/wikipedia/en/1/18/Film_poster.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/4/49/Folder/Deeper.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/4/5x/Wrong_folder.jpg",
            "https://example.org/wikipedia/commons/4/49/Elsewhere.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/4/49/Quote%22d&x=.jpg",
        ] {
            assert_eq!(commons_file(refused), None, "{refused}");
        }
        let event = event(&[
            "https://upload.wikimedia.org/wikipedia/commons/4/49/Gaia_spacecraft.jpeg",
            "https://thumb.wikimedia.org/wikipedia/commons/thumb/4/44/Ankara_from_bus_station.jpg/3840px-Ankara_from_bus_station.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/4/49/Gaia_spacecraft.jpeg",
        ]);
        let reply = commons(&[
            (
                "Gaia spacecraft.jpeg",
                "CC BY-SA 3.0 igo",
                r#""European Space Agency""#,
            ),
            (
                "Ankara from bus station.jpg",
                "CC BY-SA 4.0",
                r#""Boubacar Amadou Cisse""#,
            ),
        ]);
        let asked = std::cell::RefCell::new(String::new());
        let get = |url: &str, _| {
            if url.starts_with("https://commons.wikimedia.org/") {
                *asked.borrow_mut() = url.to_owned();
                Some(reply.as_bytes().to_vec())
            } else {
                Some(PICTURE.to_vec())
            }
        };
        let photo = historical_photo(&get, &event).unwrap();
        assert_eq!(
            (photo.artist.as_str(), photo.licence.as_str()),
            ("European Space Agency", "CC BY-SA 3.0 igo")
        );
        assert!(asked
            .into_inner()
            .ends_with("&titles=File%3AGaia_spacecraft.jpeg%7CFile%3AAnkara_from_bus_station.jpg"));
    }

    #[test]
    fn an_author_given_as_html_is_shown_as_plain_text_without_its_hidden_copy() {
        assert_eq!(
            plain_text(
                r#"<bdi><a href="x" title="w:en:John Leech"><span title="Illustrator (1817–1864)">John Leech</span></a></bdi>"#
            ),
            "John Leech"
        );
        assert_eq!(
            plain_text(
                r#"<a rel="nofollow" href="x">Tomoaki INABA</a> from Brussels,&nbsp;Belgium"#
            ),
            "Tomoaki INABA from Brussels, Belgium"
        );
        assert_eq!(
            plain_text(r#"Unknown author<span style="display: none;">Unknown author</span>"#),
            "Unknown author"
        );
        assert_eq!(
            plain_text("Ben &amp; Jerry&#39;s &#x4E;ame<br/>  team"),
            "Ben & Jerry's Name team"
        );
        assert_eq!(plain_text("Broken &bogus; <b>tag"), "Broken &bogus; tag");
        let long = plain_text(&"Name ".repeat(40));
        assert_eq!(long.chars().count(), LONGEST_ARTIST);
        assert!(long.ends_with("Name…"));
    }

    #[test]
    fn a_cc_by_picture_with_no_named_author_is_skipped_but_public_domain_needs_no_name() {
        let event = event(&[
            "https://upload.wikimedia.org/wikipedia/commons/1/12/Nameless.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/3/34/Unknown.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/5/56/Old_print.jpg",
        ]);
        let reply = commons(&[
            ("Nameless.jpg", "CC BY 4.0", ""),
            (
                "Unknown.jpg",
                "CC BY-SA 3.0 nl",
                r#""Unknown author<span style=\"display: none;\">Unknown author</span>""#,
            ),
            ("Old print.jpg", "Public domain", r#""Anonymous""#),
        ]);
        let (chosen, fetched, _) = choose(&event, &reply);
        assert_eq!(chosen, Some((String::new(), "Public domain".into())));
        assert!(fetched[0].ends_with("/960px-Old_print.jpg"));
        for nobody in [
            "",
            " … ",
            "Unknown (Photograph taken for the Evening Post)",
            "Author unknown",
            "anonymous",
        ] {
            assert!(!usable_artist(nobody), "{nobody}");
        }
        for somebody in [
            "Djuradj Vujcic",
            "US Air Force",
            "C arango",
            "inbusiness.kz",
        ] {
            assert!(usable_artist(somebody), "{somebody}");
        }
    }

    #[test]
    fn only_public_domain_cc0_cc_by_and_cc_by_sa_may_be_shown_altered_on_a_sold_reader() {
        for (licence, attribution) in [
            ("Public domain", false),
            ("CC0", false),
            ("CC BY 2.0", true),
            ("CC BY 4.0", true),
            ("CC BY-SA 2.5", true),
            ("CC BY-SA 3.0 nl", true),
            ("CC BY-SA 3.0 igo", true),
        ] {
            assert_eq!(needs_attribution(licence), Some(attribution), "{licence}");
        }
        for licence in [
            "CC BY-NC 2.0",
            "CC BY-NC-SA 4.0",
            "CC BY-ND 4.0",
            "CC BY-NC-ND 3.0",
            "GFDL",
            "GFDL 1.2",
            "CC BY",
            "CC BY-SA 3.0 Netherlands",
            "CC BY 4.0 nl extra",
            "cc by 4.0",
            "Attribution",
            "Copyrighted free use",
            "",
        ] {
            assert_eq!(needs_attribution(licence), None, "{licence}");
        }
        let event = event(&[
            "https://upload.wikimedia.org/wikipedia/commons/1/12/A.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/3/34/B.jpg",
            "https://upload.wikimedia.org/wikipedia/commons/5/56/C.jpg",
        ]);
        let reply = commons(&[
            ("A.jpg", "CC BY-NC 2.0", r#""Ann""#),
            ("B.jpg", "CC BY-ND 4.0", r#""Bea""#),
            ("C.jpg", "GFDL", r#""Cy""#),
        ]);
        let (chosen, fetched, lookups) = choose(&event, &reply);
        assert_eq!((chosen, fetched.len(), lookups), (None, 0, 1));
    }

    #[test]
    fn the_day_s_event_carries_its_photograph_s_author_and_licence() {
        let feed = format!(
            r#"{{"selected":[{}]}}"#,
            event_json(&["https://upload.wikimedia.org/wikipedia/commons/c/ce/Trophy_photo.jpg"])
        );
        let reply = commons(&[("Trophy photo.jpg", "CC BY 2.0", r#""Djuradj Vujcic""#)]);
        let data = update(Scene::History, NOW, None, &|url, _| {
            Some(if url.starts_with("https://api.wikimedia.org/") {
                feed.as_bytes().to_vec()
            } else if url.starts_with("https://commons.wikimedia.org/") {
                reply.as_bytes().to_vec()
            } else {
                PICTURE.to_vec()
            })
        })
        .unwrap();
        assert_eq!(data.history, Some(("1983".into(), "An event.".into())));
        assert!(data.image.is_some());
        assert_eq!(
            (data.credit.as_str(), data.licence.as_str()),
            ("Djuradj Vujcic", "CC BY 2.0")
        );
    }

    #[test]
    fn weather_shows_future_rain_and_rejects_old_dates() {
        let forecast=br#"{"current":{"time":"2026-12-16T01:00","temperature_2m":23.5,"weather_code":2},"daily":{"temperature_2m_max":[27],"temperature_2m_min":[18]},"hourly":{"precipitation_probability":[70,80,4,72]}}"#;
        let get = |_: &str, _| Some(forecast.to_vec());
        let place = DeskPlace::parse("12,77,Home").unwrap();
        let w = weather(&get, &place, NOW).unwrap();
        assert_eq!((w.temperature, w.rain), (24, Some(3)));
        assert!(weather(
            &get,
            &place,
            SleepMoment {
                unix: NOW.unix + 86400,
                ..NOW
            }
        )
        .is_none());
    }
}

#[cfg(test)]
mod online {
    use super::*;

    /// Optional live smoke test. Fixed public city, no reader data.
    #[test]
    #[ignore = "uses public networks"]
    fn live_wallpaper_feeds() {
        let now = SleepMoment {
            unix: i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs(),
            )
            .unwrap(),
            offset_minutes: 330,
            time_format: kobo_ui::TimeFormat::Hours24,
        };
        let mut failed = Vec::new();
        for scene in [
            Scene::Weather,
            Scene::Museum,
            Scene::Earth,
            Scene::Archive,
            Scene::Astronomy,
            Scene::News,
            Scene::History,
        ] {
            let request =
                Request::new(scene, now, false, DeskPlace::parse("12.97,77.59,Bengaluru")).unwrap();
            let ok = request.fetch(&AtomicBool::new(false)) && request.cached().is_some();
            println!("{}: {ok}", scene.name());
            if !ok {
                failed.push(scene);
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }
}

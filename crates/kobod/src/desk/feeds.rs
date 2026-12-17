//! Fixed HTTPS sources. A feed cannot choose an arbitrary host for the
//! second request. Every download shares a cancellation flag and byte caps.
use kobo_json::Value;
use kobo_ui::{DeskData, DeskPlace, DeskWeather, NewsEdition, SleepMoment, SleepScene as Scene};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const TEXT: u32 = 768 * 1024;
const IMAGE: u32 = 4 * 1024 * 1024;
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
    let id = ids[day % ids.len()];
    let item = json(
        get,
        &format!("https://collectionapi.metmuseum.org/public/collection/v1/objects/{id}"),
    )?;
    if !item.get("isPublicDomain")?.as_bool()? {
        return None;
    }
    let url = item.get("primaryImageSmall")?.as_str()?;
    if !url.starts_with("https://images.metmuseum.org/CRDImages/") {
        return None;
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
    data.image = Some(photo(get, url)?);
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

/// Ask Commons about a single file. Never use an article thumbnail as
/// evidence of permission, or accept a third-party image host.
fn historical_photo(get: &Get<'_>, event: &Value) -> Option<Vec<u8>> {
    let name = event.get("pages")?.as_array()?.iter().find_map(|page| {
        let url = page.get("originalimage")?.get("source")?.as_str()?;
        let path = url
            .split('?')
            .next()?
            .strip_prefix("https://upload.wikimedia.org/wikipedia/commons/")?;
        let file = path.rsplit('/').next()?;
        (file.len() <= 240
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._()%".contains(&b))
            && std::path::Path::new(file)
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("jpg")))
        .then_some(file)
    })?;
    let item = json(get,&format!("https://commons.wikimedia.org/w/api.php?action=query&format=json&formatversion=2&prop=imageinfo&iiprop=extmetadata%7Curl&iiurlwidth=800&iiextmetadatafilter=LicenseShortName&titles=File%3A{name}"))?;
    let info = item
        .get("query")?
        .get("pages")?
        .index(0)?
        .get("imageinfo")?
        .index(0)?;
    let license = info
        .get("extmetadata")?
        .get("LicenseShortName")?
        .get("value")?
        .as_str()?;
    if !matches!(license, "Public domain" | "CC0") {
        return None;
    }
    let url = info.get("thumburl")?.as_str()?.split('?').next()?;
    if ![
        "https://upload.wikimedia.org/wikipedia/commons/thumb/",
        "https://thumb.wikimedia.org/wikipedia/commons/thumb/",
    ]
    .iter()
    .any(|prefix| url.starts_with(prefix))
    {
        return None;
    }
    photo(get, url)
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
    data.image = historical_photo(get, event);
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
    for n in 0..3 {
        // min_by_key keeps the first equal item. Never promote a short
        // headline just because it is easier to typeset.
        let (title, source, _) = columns
            .get(n % columns.len())?
            .iter()
            .filter(|(title, _, _)| !data.headlines.iter().any(|s| s.eq_ignore_ascii_case(title)))
            .min_by_key(|(_, _, count)| std::cmp::Reverse(*count))?;
        data.headlines.push(title.clone());
        data.sources.push(source.clone());
    }
    Some(data)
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
            ["Same", "Long story ".repeat(12).trim(), "Markets"]
        );
        assert_eq!(result.sources[1], ("science".into(), "Daily".into()));
        assert!(newspaper(&edition, &|_, _| Some(
            b"<item><title>Missing source</title></item>".to_vec()
        ))
        .is_none());
        assert!(Request::new(Scene::Newspaper, NOW, false, None).is_none());
        assert!(Request::newspaper(NOW, false, "IN:").is_none());
        assert!(Request::newspaper(NOW, false, "IN:business").is_some());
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
            assert!(update(Scene::Museum, NOW, None, &|url, _| {
                assert!(url.starts_with("https://collectionapi.metmuseum.org/"));
                Some(object.as_bytes().to_vec())
            })
            .is_none());
        }
    }
    #[test]
    fn no_private_requests_or_location_leak() {
        for scene in [
            Scene::Agenda,
            Scene::Family,
            Scene::Reading,
            Scene::MoonsPaper,
            Scene::Random,
            Scene::Weather,
        ] {
            assert!(Request::new(scene, NOW, false, None).is_none());
        }
    }
    #[test]
    fn an_article_image_requires_explicit_public_domain_metadata() {
        let event = kobo_json::parse(r#"{"pages":[{"originalimage":{"source":"https://upload.wikimedia.org/wikipedia/commons/1/12/Painting.jpg"}}]}"#).unwrap();
        let get = |url: &str, _| {
            assert!(url.starts_with("https://commons.wikimedia.org/w/api.php?"));
            Some(br#"{"query":{"pages":[{"imageinfo":[{"extmetadata":{"LicenseShortName":{"value":"CC BY"}},"thumburl":"https://thumb.wikimedia.org/wikipedia/commons/thumb/1/12/Painting.jpg"}]}]}}"#.to_vec())
        };
        assert!(historical_photo(&get, &event).is_none());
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

//! Sleep pictures never run application code. Keep private inputs local,
//! read only the chosen source, and keep the network off the paint path.
use kobo_ui::{
    AppWallpaper, DeskData, DeskPlace, OfferedWallpaper, SleepMoment, SleepScene as Scene,
};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};
pub mod feeds;
mod prints;
pub mod timer;

fn read(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}
fn record(path: &Path) -> Option<String> {
    String::from_utf8(read(path, 256 * 1024)?).ok()
}

/// One local day, time and event title from a tab-separated agenda.
#[must_use]
pub fn event(row: &str) -> Option<(&str, &str, &str)> {
    let mut fields = row.split('\t');
    let (date, time, title) = (fields.next()?, fields.next()?, fields.next()?.trim());
    if fields.next().is_some()
        || title.is_empty()
        || title.chars().count() > 140
        || title.chars().any(char::is_control)
    {
        return None;
    }
    let (y, md) = date.split_once('-')?;
    let (m, d) = md.split_once('-')?;
    let (h, min) = time.split_once(':')?;
    if [y, m, d, h, min]
        .iter()
        .any(|v| !v.bytes().all(|b| b.is_ascii_digit()))
        || y.len() != 4
        || [m, d, h, min].iter().any(|s| s.len() != 2)
    {
        return None;
    }
    let year = y.parse::<u16>().ok()?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let length = match m {
        "02" => 28 + u8::from(leap),
        "04" | "06" | "09" | "11" => 30,
        "01" | "03" | "05" | "07" | "08" | "10" | "12" => 31,
        _ => return None,
    };
    ((1..=length).contains(&d.parse::<u8>().ok()?) && h < "24" && min < "60")
        .then_some((date, time, title))
}

#[must_use]
pub fn place(root: &Path) -> Option<DeskPlace> {
    if let Some(value) = record(&root.join("state/settings/desk-location")) {
        return DeskPlace::parse(&value);
    }
    let zone = crate::time_zone::chosen(root)?;
    let (_, coords) = include_str!("desk/cities.txt")
        .lines()
        .filter_map(|row| row.split_once(' '))
        .find(|(id, _)| *id == zone.id)?;
    DeskPlace::parse(&format!("{coords},{}", zone.city))
}

/// Only the signed Browse app gets a suggestion, and only the rounded
/// coordinates of the city. Neither the private label nor the precise point
/// belongs in the application environment.
#[must_use]
pub fn browser_city(root: &Path, app: &str, verified: bool) -> Option<String> {
    if app != "browser" || !verified {
        return None;
    }
    let city = place(root)?;
    Some(format!("{:.1},{:.1}", city.latitude, city.longitude))
}

fn books(root: &Path, now: SleepMoment, data: &mut DeskData) {
    let dir = root.join("state/books");
    let Some(recent) = record(&dir.join("recent-v1")) else {
        return;
    };
    data.streak = recent
        .lines()
        .next()
        .and_then(|line| {
            let mut fields = line.split('\t').skip(3);
            let gap = now.day_number().checked_sub(fields.next()?.parse().ok()?)?;
            if !(0..=1).contains(&gap) {
                return None;
            }
            fields.next()?.parse().ok()
        })
        .unwrap_or_default();
    let Some((id, page, pages)) = recent.lines().find_map(|line| {
        let mut f = line.split('\t');
        let row = (
            f.next()?,
            f.next()?.parse::<u32>().ok()?,
            f.next()?.parse::<u32>().ok()?,
        );
        (row.2 > 0).then_some(row)
    }) else {
        return;
    };
    for i in 0..12 {
        let key = if i == 0 {
            "described-v1".into()
        } else {
            format!("described-v1.{i}")
        };
        let Some(entries) = record(&dir.join(key)) else {
            break;
        };
        for line in entries.lines() {
            let f: Vec<_> = line.split('\t').collect();
            if f.len() < 6 || f[0] != id {
                continue;
            }
            let title = if f[3].is_empty() { f[2] } else { f[3] };
            data.book = Some((title.chars().take(120).collect(), page, pages));
            if f[5].strip_prefix("cover-").is_some_and(|digest| {
                digest.len() == 32 && digest.bytes().all(|b| b.is_ascii_hexdigit())
            }) {
                data.image = read(&dir.join(f[5]), 256 * 1024);
            }
            return;
        }
    }
    data.book = Some(("Current book".into(), page, pages));
}

fn images(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|file| {
            let name = file.file_name();
            let s = name.to_string_lossy();
            s.starts_with(prefix)
                && !s.starts_with('.')
                && [".jpg", ".jpeg", ".png"]
                    .iter()
                    .any(|suffix| s.to_ascii_lowercase().ends_with(suffix))
        })
        .take(500)
        .map(|e| e.path())
        .collect();
    names.sort();
    names
}

static LAST_STATIC: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Static shuffle includes explicit wallpapers only. Frame remains a
/// separate opt-in, since its whole album may not be for public display.
#[must_use]
pub fn random_picture(
    root: &Path,
    seed: u64,
    size: (u32, u32),
    colour: bool,
) -> Option<kobo_ui::ChosenPicture> {
    let mut names = images(&root.join("wallpapers"), "");
    names.extend(images(&root.join("data/settings"), "picture-"));
    let mut previous = LAST_STATIC.lock().ok()?;
    if names.len() > 1 {
        names.retain(|path| Some(path) != previous.as_ref());
    }
    let n = names.len();
    if n == 0 {
        return None;
    }
    let offset = usize::try_from(seed % u64::try_from(n).ok()?).ok()?;
    names.rotate_left(offset);
    let border = if record(&root.join("state/settings/sleep-picture-fit"))
        .as_deref()
        .map(str::trim)
        == Some("whole")
    {
        kobo_image::sleep::Border::White(size.0 / 24)
    } else {
        kobo_image::sleep::Border::None
    };
    for path in names.into_iter().take(4) {
        let Some(bytes) = read(&path, 4 * 1024 * 1024) else {
            continue;
        };
        if let Ok(picture) = kobo_image::sleep::prepare(&bytes, size, colour, border) {
            *previous = Some(path);
            return Some(kobo_ui::ChosenPicture {
                width: size.0 as usize,
                height: size.1 as usize,
                colour: picture.colour().map(<[u8]>::to_vec),
                grey: picture.into_grey(),
            });
        }
    }
    None
}

fn family(root: &Path, now: SleepMoment, desk: bool, data: &mut DeskData) {
    let dir = root.join("data/frame");
    let mut photos = images(&dir, "");
    if photos.is_empty() {
        return;
    }
    let slot = now.day_number() * 24 + i64::from(now.clock().0);
    let index = usize::try_from(slot.div_euclid(if desk { 1 } else { 6 })).unwrap_or_default()
        % photos.len();
    photos.rotate_left(index);
    for path in photos.into_iter().take(4) {
        let Some(bytes) = read(&path, 4 * 1024 * 1024) else {
            continue;
        };
        data.image = Some(bytes);
        data.caption = "Family frame".into();
        data.credit = now.date();
        if let Some(manifest) = record(&dir.join("manifest.v1")) {
            for row in manifest.lines().skip(1) {
                let f: Vec<_> = row.split('\t').collect();
                if f.len() >= 5 && path.file_stem().and_then(|s| s.to_str()) == Some(f[0]) {
                    data.caption = f[4]
                        .rsplit_once('.')
                        .map_or(f[4], |(stem, _)| stem)
                        .chars()
                        .take(100)
                        .collect();
                    data.credit = f[2].parse().ok().map_or_else(
                        || f[3].to_owned(),
                        |unix| format!("{}     {}", f[3], SleepMoment { unix, ..now }.date()),
                    );
                    break;
                }
            }
        }
        break;
    }
}

/// Whether the application `id` is on this reader now.
///
/// Removing an application keeps what it stored, on purpose, so a record left
/// behind says nothing about whether its owner still wants it. The files are
/// looked at rather than the signatures checked: this runs at every sleep, and
/// nothing is launched on the strength of it.
fn installed(root: &Path, id: &str) -> bool {
    let file = |path: PathBuf| path.symlink_metadata().is_ok_and(|meta| meta.is_file());
    let (apps, name) = (root.join("apps"), format!("kobo-{id}"));
    !file(apps.join(format!("{id}.uninstalled")))
        && (file(apps.join(id).join("bin").join(&name)) || file(root.join("bin").join(&name)))
}

/// The page an application left in its own store. Whatever is wrong with it,
/// the scene is left without one and the calendar is drawn instead.
fn page(root: &Path, scene: Scene, now: SleepMoment, data: &mut DeskData) {
    let Some(app) = scene.page_app().filter(|app| installed(root, app)) else {
        return;
    };
    let path = root.join("state").join(app).join(Scene::PAGE_KEY);
    if let Some(text) = record(&path) {
        data.take_page(scene, &text, now);
    }
}

/// The wallpaper `id` offers for the day it is, from the record it keeps in
/// its own store under `state`.
#[must_use]
pub fn offered(state: &Path, id: &str, label: &str, now: SleepMoment) -> Option<OfferedWallpaper> {
    let record = read(&state.join(id).join(AppWallpaper::KEY), 256 * 1024)?;
    OfferedWallpaper::of(id, label, &record, now)
}

/// Every wallpaper an installed application offers, for Settings to list.
///
/// The records are looked for first, so a reader with fifty applications and
/// one of these checks one signature and not fifty.
#[must_use]
pub fn all_offered(root: &Path, now: SleepMoment) -> Vec<OfferedWallpaper> {
    let state = root.join("state");
    offering(&state)
        .into_iter()
        .filter_map(|id| {
            let label = crate::app_store::installed_label_of(root, &id)?;
            offered(&state, &id, &label, now)
        })
        .collect()
}

/// The applications with a wallpaper record under `state`, by id, installed
/// or not: a removed application's record stays with the rest of its data.
#[must_use]
pub fn offering(state: &Path) -> Vec<String> {
    let mut ids: Vec<String> = fs::read_dir(state)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|id| kobo_protocol::valid_app_id(id))
        .filter(|id| {
            state
                .join(id)
                .join(AppWallpaper::KEY)
                .symlink_metadata()
                .is_ok_and(|record| record.is_file())
        })
        .take(64)
        .collect();
    ids.sort();
    ids
}

/// The wallpaper of the application the owner chose one from. Nothing when
/// it has been removed or its record cannot be read.
fn chosen_app(root: &Path, now: SleepMoment) -> Option<OfferedWallpaper> {
    let choice = record(&root.join("state/settings/sleep-picture-choice"))?;
    let id = OfferedWallpaper::app_of(&choice)?;
    let label = crate::app_store::installed_label_of(root, id)?;
    offered(&root.join("state"), id, &label, now)
}

/// Choose an available offline alternative if the owner has no saved city.
#[must_use]
pub fn resolve(root: &Path, choice: Scene, now: SleepMoment, desk: bool) -> Scene {
    let scene = choice.resolve(now, desk);
    if matches!(choice, Scene::Random | Scene::Schedule)
        && matches!(scene, Scene::Daylight | Scene::Sky | Scene::Weather)
        && place(root).is_none()
    {
        return if now.clock().0 >= 18 {
            Scene::MoonsNight
        } else {
            Scene::Postcards
        };
    }
    scene
}

#[must_use]
pub fn local(root: &Path, scene: Scene, now: SleepMoment, desk: bool) -> DeskData {
    let mut data = DeskData::default();
    match scene {
        Scene::Family => family(root, now, desk, &mut data),
        Scene::Reading => {
            books(root, now, &mut data);
            data.highlight = record(&root.join("state/settings/desk-highlight"))
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect();
        }
        Scene::Agenda => {
            let today = now.date();
            if let Some(lines) = record(&root.join("state/settings/desk-agenda")) {
                data.events = lines
                    .lines()
                    .filter_map(event)
                    .filter(|(d, _, _)| *d == today)
                    .map(|(_, t, title)| (t.to_owned(), title.to_owned()))
                    .collect();
                data.events.sort();
                let (hour, minute) = now.clock();
                let time = format!("{hour:02}:{minute:02}");
                let next = data.events.partition_point(|(start, _)| start < &time);
                data.events
                    .drain(..next.min(data.events.len().saturating_sub(3)));
                data.events.truncate(3);
            }
        }
        Scene::Sky | Scene::Weather | Scene::Daylight | Scene::Newspaper => {
            data.place = place(root);
        }
        Scene::FrontPage | Scene::Chess => page(root, scene, now, &mut data),
        Scene::App => data.app = chosen_app(root, now),
        _ => {}
    }
    data
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_city_is_local_rounded_and_only_for_verified_browse() {
        let root = std::env::temp_dir().join(format!("desk-city-{}", std::process::id()));
        let settings = root.join("state/settings");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&settings).unwrap();
        let suggestion = || browser_city(&root, "browser", true);
        assert_eq!(suggestion(), None);
        fs::write(root.join("state/time-zone"), "Europe/London").unwrap();
        assert_eq!(suggestion().as_deref(), Some("51.5,-0.1"));
        let path = settings.join("desk-location");
        fs::write(&path, "-33.867,151.213,Private label").unwrap();
        assert_eq!(suggestion().as_deref(), Some("-33.9,151.2"));
        assert_eq!(browser_city(&root, "browser", false), None);
        assert_eq!(browser_city(&root, "another", true), None);
        fs::write(&path, "NaN,181,Wrong").unwrap();
        assert_eq!(suggestion(), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reading_and_appointments_stay_local_and_follow_the_clock() {
        let root = std::env::temp_dir().join(format!("desk-inputs-{}", std::process::id()));
        let settings = root.join("state/settings");
        let books = root.join("state/books");
        fs::create_dir_all(&settings).unwrap();
        fs::create_dir_all(&books).unwrap();
        let at = SleepMoment {
            unix: 1_797_413_400,
            offset_minutes: 330,
            time_format: kobo_ui::TimeFormat::Hours24,
        };
        fs::write(settings.join("desk-agenda"), "2026-12-16\t19:00\tTea\n2026-12-16\t09:00\tCoffee\n2026-12-16\t16:00\tMeet\n2026-12-16\t20:00\tDinner\n").unwrap();
        fs::write(settings.join("desk-highlight"), "A chosen line").unwrap();
        fs::write(
            books.join("recent-v1"),
            format!("id\t25\t100\t{}\t8\n", at.day_number()),
        )
        .unwrap();
        fs::write(
            books.join("described-v1"),
            "id\t100\tFile\tA book\tAuthor\t!\n",
        )
        .unwrap();
        let agenda = local(&root, Scene::Agenda, at, true);
        assert_eq!(agenda.events[0].1, "Meet");
        assert!(agenda.highlight.is_empty() && agenda.book.is_none());
        let reading = local(&root, Scene::Reading, at, true);
        assert_eq!(reading.streak, 8);
        assert_eq!(reading.book, Some(("A book".to_string(), 25, 100)));
        assert_eq!(reading.highlight, "A chosen line");
        let later = SleepMoment {
            unix: at.unix + 2 * 86400,
            ..at
        };
        assert_eq!(local(&root, Scene::Reading, later, true).streak, 0);
        assert!(local(&root, Scene::Agenda, later, true).events.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_applications_page_is_read_only_while_the_application_is_installed() {
        let root = std::env::temp_dir().join(format!("desk-pages-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let at = SleepMoment {
            unix: 1_797_413_400,
            offset_minutes: 330,
            time_format: kobo_ui::TimeFormat::Hours24,
        };
        let shown = |scene: Scene| local(&root, scene, at, false).page.is_some();
        let kept = root.join("state/readlater");
        fs::create_dir_all(&kept).unwrap();
        let path = kept.join(Scene::PAGE_KEY);
        let front = format!(
            "sleep-page-v1\nkind\tfront-page\nday\t{}\ntitle\tShort\nby\tA site\ntext\tOne line\n",
            at.day_number()
        );
        fs::write(&path, &front).unwrap();
        assert!(
            !shown(Scene::FrontPage),
            "a removed application keeps its state"
        );

        let bin = root.join("apps/readlater/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("kobo-readlater"), "").unwrap();
        assert!(shown(Scene::FrontPage));
        // Nothing but the scene that asked for it gets the page.
        for other in [Scene::Chess, Scene::Reading, Scene::Year] {
            assert!(!shown(other), "{other:?}");
        }

        let removed = root.join("apps/readlater.uninstalled");
        fs::write(&removed, "committed\n").unwrap();
        assert!(!shown(Scene::FrontPage));
        fs::remove_file(&removed).unwrap();

        for bad in ["", "sleep-page-v1\n", &front[..front.len() / 2]] {
            fs::write(&path, bad).unwrap();
            assert!(!shown(Scene::FrontPage), "{bad}");
        }
        fs::write(&path, [0xFF, 0xFE]).unwrap();
        assert!(!shown(Scene::FrontPage));
        fs::write(&path, vec![b'a'; 300 * 1024]).unwrap();
        assert!(!shown(Scene::FrontPage));
        fs::remove_file(&path).unwrap();
        assert!(!shown(Scene::FrontPage));
        #[cfg(unix)]
        {
            let elsewhere = root.join("elsewhere");
            fs::write(&elsewhere, &front).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
            assert!(!shown(Scene::FrontPage), "a link is not followed");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_newspaper_knows_the_place_for_its_sunrise_and_nothing_else_of_the_owners() {
        let root = std::env::temp_dir().join(format!("desk-paper-{}", std::process::id()));
        let settings = root.join("state/settings");
        fs::create_dir_all(&settings).unwrap();
        fs::write(settings.join("desk-location"), "12.97,77.59,Bengaluru").unwrap();
        fs::write(settings.join("desk-highlight"), "A chosen line").unwrap();
        let at = SleepMoment {
            unix: 1_797_413_400,
            offset_minutes: 330,
            time_format: kobo_ui::TimeFormat::Hours24,
        };
        let paper = local(&root, Scene::Newspaper, at, false);
        assert_eq!(paper.place.unwrap().name, "Bengaluru");
        assert!(paper.highlight.is_empty() && paper.headlines.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn agenda_rejects_bad_dates_and_ambiguous_fields() {
        assert!(event("2028-02-29\t08:45\tSwim").is_some());
        for row in [
            "2027-02-29\t08:45\tSwim",
            "2026-12-01\t29:30\tSwim",
            "2026-12-01\t08:45\t",
            "2026-12-01\t08:45\tA\tB",
        ] {
            assert!(event(row).is_none());
        }
    }

    #[test]
    fn a_wallpaper_is_read_from_its_own_application_and_only_while_that_is_installed() {
        let root = std::env::temp_dir().join(format!("desk-apps-{}", std::process::id()));
        let state = root.join("state");
        for app in ["verses", "todo", "settings"] {
            fs::create_dir_all(state.join(app)).unwrap();
        }
        let written = AppWallpaper {
            title: "Poem of the day".into(),
            hint: "A new poem each day.".into(),
            pages: vec![kobo_ui::AppPage {
                heading: "Hope".into(),
                lines: vec!["Hope is the thing with feathers".into()],
                ..kobo_ui::AppPage::default()
            }],
        };
        fs::write(
            state.join("verses").join(AppWallpaper::KEY),
            written.encode(),
        )
        .unwrap();
        fs::write(state.join("settings/sleep-picture-choice"), "app.verses").unwrap();
        let now = SleepMoment {
            unix: 1_797_413_400,
            offset_minutes: 0,
            time_format: kobo_ui::TimeFormat::Hours24,
        };
        assert_eq!(offering(&state), ["verses"]);
        let offer = offered(&state, "verses", "Verses", now).unwrap();
        assert_eq!(offer.page.heading, "Hope");
        // Nothing is installed under this root, so the record left behind is
        // neither listed nor shown.
        assert!(all_offered(&root, now).is_empty());
        assert_eq!(local(&root, Scene::App, now, false).app, None);
        fs::remove_dir_all(root).unwrap();
    }
}

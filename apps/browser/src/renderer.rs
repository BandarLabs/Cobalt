//! Each explicit request applies only to the current page. A failed
//! request leaves its local copy and reading position intact.
use kobo_browser_core::chromium::{self, Renderer};
use kobo_sdk::{Context, Task, TaskError, TaskId, TaskOutcome};
use kobo_web_document::Url;

#[derive(Default)]
pub struct Companion {
    renderer: Option<Renderer>,
    interactive: bool,
    active: Option<Attempt>,
    exporting: Option<Export>,
    monochrome: bool,
    pub help: bool,
    pub failure: Option<&'static str>,
    // Keep Try again on the failed URL when a snapshot request times out.
    pub failed_page: Option<kobo_browser_core::fetch::Failure>,
}

struct Attempt {
    task: TaskId,
    timer: TaskId,
    index: usize,
}

/// An Export to Reader the paired computer is making a book for.
struct Export {
    attempt: Attempt,
    url: Url,
    colour: bool,
}

/// How long Browse waits for the computer's book, over both addresses,
/// before it makes the book itself. The computer stops at 45 seconds.
const EXPORT_SECONDS: u32 = 60;

/// The largest book the computer may send: the most the runtime hands an
/// app from one request, and the most Browse keeps for an article.
const EXPORT_BYTES: u32 = 4 * 1024 * 1024;

/// What a finished task meant for an export.
pub enum Exported {
    /// Not an export's task; the outcome is handed back untouched.
    Elsewhere(TaskOutcome),
    /// The first address failed and the other is being tried.
    Waiting,
    /// The computer's book, or nothing, and Browse makes its own.
    Arrived(Option<Vec<u8>>),
}

pub enum Reply {
    Ignore,
    Rendered,
    Captured(Vec<u8>, Box<crate::page_mode::PageMode>),
    Retry(TaskId),
    Native,
}

impl Companion {
    pub fn configure(&mut self, record: Option<&[u8]>) {
        let enabled = record.and_then(|r| r.strip_suffix(b"\nlive"));
        self.interactive = enabled.is_some();
        self.renderer = enabled.or(record).and_then(Renderer::paired);
    }

    pub fn paired(&self) -> bool {
        self.renderer.is_some()
    }

    pub fn can_interact(&self, url: &Url) -> bool {
        self.interactive && self.paired() && url.fragment().is_none() && Renderer::eligible(url)
    }

    pub fn interact(
        &self,
        url: &Url,
        metrics: &kobo_sdk::DisplayMetrics,
    ) -> Option<crate::live::Session> {
        if !self.can_interact(url) {
            return None;
        }
        let renderer = self.renderer.as_ref()?;
        let (_, token, _) = renderer.request(url, 0)?;
        let routes = (0..2)
            .filter_map(|i| {
                let (endpoint, _, _) = renderer.request(url, i)?;
                Some(format!("{}/live", endpoint.strip_suffix("/render")?))
            })
            .collect();
        crate::live::Session::new(url, routes, token.to_owned(), metrics)
    }

    /// Whether Export to Reader may ask the computer for this page's book.
    /// The same pages as rendering, by the same rule.
    pub fn can_export(&self, url: &Url) -> bool {
        self.paired() && Renderer::eligible(url) && self.exporting.is_none()
    }

    /// Asks the paired computer for the book of `url`. False when no
    /// request could be sent, and Browse makes the book itself.
    pub fn export(&mut self, context: &mut Context, url: &Url, colour: bool) -> bool {
        self.can_export(url)
            && self
                .post_export(context, &url.without_fragment(), colour, 0, None)
                .is_some()
    }

    fn post_export(
        &mut self,
        context: &mut Context,
        url: &Url,
        colour: bool,
        index: usize,
        deadline: Option<TaskId>,
    ) -> Option<TaskId> {
        let (endpoint, token, page) = self.renderer.as_ref()?.request(url, index)?;
        let endpoint = format!("{}/export", endpoint.strip_suffix("/render")?);
        let body = kobo_json::ObjectBuilder::new()
            .set("token", token)
            .set("url", page.as_str())
            .set("colour", colour)
            .build()
            .to_json();
        let timer = match deadline {
            Some(timer) => timer,
            None => context.spawn(Task::Sleep {
                seconds: EXPORT_SECONDS,
            })?,
        };
        let Some(task) = context.spawn(Task::Post {
            url: endpoint,
            body,
            content_type: "application/json".into(),
            max_bytes: EXPORT_BYTES,
            headers: Vec::new(),
            credential: None,
        }) else {
            if deadline.is_none() {
                context.cancel(timer);
            }
            return None;
        };
        self.exporting = Some(Export {
            attempt: Attempt { task, timer, index },
            url: url.clone(),
            colour,
        });
        Some(task)
    }

    /// Reads a finished task as an export's, taking the outcome so a book
    /// is never copied.
    ///
    /// Only an address that did not answer is worth the other one. A
    /// computer that answered without a book has already tried, and would
    /// only try again over the second address while the reader waits.
    pub fn exported(
        &mut self,
        context: &mut Context,
        id: TaskId,
        outcome: TaskOutcome,
    ) -> Exported {
        let Some(export) = self
            .exporting
            .take_if(|e| id == e.attempt.task || id == e.attempt.timer)
        else {
            return Exported::Elsewhere(outcome);
        };
        let Attempt { task, timer, index } = export.attempt;
        if id == timer {
            context.cancel(task);
            return Exported::Arrived(None);
        }
        match outcome {
            TaskOutcome::Completed(book) => {
                context.cancel(timer);
                if let Some(renderer) = &mut self.renderer {
                    renderer.prefer(index);
                }
                Exported::Arrived(Some(book))
            }
            TaskOutcome::Failed(TaskError::Unreachable | TaskError::TimedOut)
                if self
                    .post_export(context, &export.url, export.colour, index + 1, Some(timer))
                    .is_some() =>
            {
                Exported::Waiting
            }
            _ => {
                context.cancel(timer);
                Exported::Arrived(None)
            }
        }
    }

    pub fn cancel(&mut self, context: &mut Context) {
        if let Some(attempt) = self.active.take() {
            context.cancel(attempt.timer);
        }
    }

    pub fn start(&mut self, context: &mut Context, url: &Url, monochrome: bool) -> Option<TaskId> {
        self.monochrome = monochrome;
        self.post(context, url, 0, None)
    }

    fn post(
        &mut self,
        context: &mut Context,
        url: &Url,
        index: usize,
        deadline: Option<TaskId>,
    ) -> Option<TaskId> {
        let (endpoint, token, page) = self.renderer.as_ref()?.request(url, index)?;
        let mut request = kobo_json::ObjectBuilder::new()
            .set("token", token)
            .set("url", page.as_str());
        if self.monochrome && url.fragment().is_none() {
            if let Some((width, height)) =
                crate::page_mode::PageMode::viewport(&context.metrics(), "", 100)
            {
                request = request.set("width", width).set("height", height);
            }
        }
        let body = request.build().to_json();
        // Wi-Fi and Tailscale are two routes to one computer. Give the
        // entire navigation one deadline, even when the first route fails.
        // Sidekick allows 12 seconds including browser startup and cleanup.
        let timer = match deadline {
            Some(timer) => timer,
            None => context.spawn(Task::Sleep { seconds: 13 })?,
        };
        let Some(task) = context.spawn(Task::Post {
            url: endpoint.into(),
            body,
            content_type: "application/json".into(),
            max_bytes: chromium::MAX_BYTES,
            headers: Vec::new(),
            credential: None,
        }) else {
            if deadline.is_none() {
                context.cancel(timer);
            }
            return None;
        };
        self.active = Some(Attempt { task, timer, index });
        Some(task)
    }

    pub fn reply(
        &mut self,
        context: &mut Context,
        url: &Url,
        id: TaskId,
        outcome: &TaskOutcome,
    ) -> Reply {
        let Some(attempt) = self.active.take_if(|a| id == a.timer || id == a.task) else {
            return Reply::Ignore;
        };
        self.failure = Some("Rendering timed out. Try again or keep reading the local page.");
        if id == attempt.task {
            if let TaskOutcome::Completed(bytes) = outcome {
                self.failure = Some("The computer replied without a usable page. Try a different page or continue in Reader.");
                context.cancel(attempt.timer);
                // A paired computer can answer without a usable snapshot.
                // Trying the same page over its other address wastes another
                // timeout, and the next page may still need JavaScript.
                if self.monochrome && url.fragment().is_none() && bytes.starts_with(b"CBP1") {
                    let Some((html, page)) = capture(bytes, context.metrics()) else {
                        return Reply::Native;
                    };
                    if let Some(renderer) = &mut self.renderer {
                        renderer.prefer(attempt.index);
                    }
                    return Reply::Captured(html, Box::new(page));
                }
                if !chromium::usable(bytes) {
                    return Reply::Native;
                }
                if let Some(renderer) = &mut self.renderer {
                    renderer.prefer(attempt.index);
                }
                return Reply::Rendered;
            }
            if let Some(next) = self.post(context, url, attempt.index + 1, Some(attempt.timer)) {
                return Reply::Retry(next);
            }
            self.failure = Some(match outcome {
                TaskOutcome::Failed(TaskError::TimedOut) => {
                    "Rendering timed out. Try again or keep reading the local page."
                }
                TaskOutcome::Failed(TaskError::TooLarge) => {
                    "The rendered page is too large. Continue in Reader."
                }
                TaskOutcome::Failed(TaskError::Unauthorized) => {
                    "Pair Browse again in Sidekick on your computer."
                }
                TaskOutcome::Failed(TaskError::Denied) => {
                    "Allow network access for Browse in Settings."
                }
                _ => "Check Wi-Fi and start Sidekick on your computer.",
            });
            context.cancel(attempt.timer);
        } else {
            context.cancel(attempt.task);
            if let Some(renderer) = &mut self.renderer {
                renderer.prefer(attempt.index + 1);
            }
        }
        Reply::Native
    }
}

// CBP1 stores a short JSON link map, deflated HTML, then length-prefixed
// deflated screens. Validate the reader's own viewport before inflating.
fn take<'a>(input: &mut &'a [u8], size: usize) -> Option<&'a [u8]> {
    let (part, rest) = input.split_at_checked(size)?;
    *input = rest;
    Some(part)
}
fn length(input: &mut &[u8]) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(take(input, 4)?.try_into().ok()?)).ok()
}

pub(crate) fn capture(
    bytes: &[u8],
    metrics: kobo_sdk::DisplayMetrics,
) -> Option<(Vec<u8>, crate::page_mode::PageMode)> {
    use crate::page_mode::PageMode;
    use kobo_web_document::display_list::Rect;
    use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit as inflate;
    if bytes.len() > chromium::MAX_BYTES as usize {
        return None;
    }
    let mut input = bytes.strip_prefix(b"CBP1")?;
    let meta_len = length(&mut input)?;
    let html_len = length(&mut input)?;
    if meta_len > 65536 {
        return None;
    }
    let meta = kobo_json::parse(std::str::from_utf8(take(&mut input, meta_len)?).ok()?).ok()?;
    let number = |n: &kobo_json::Value| u32::try_from(n.as_i64()?).ok();
    let w = number(meta.get("w")?)?;
    let h = number(meta.get("h")?)?;
    let count = number(meta.get("count")?)?;
    if (w, h) != PageMode::viewport(&metrics, "", 100)?
        || w % 2 != 0
        || !(1..=10).contains(&count)
        || u64::from(w) * u64::from(h) * u64::from(count) > 16 * 1024 * 1024
    {
        return None;
    }
    let html = inflate(take(&mut input, html_len)?, chromium::MAX_BYTES as usize).ok()?;
    if !chromium::usable(&html) {
        return None;
    }
    let boxes = meta.get("links")?.as_array()?;
    if boxes.len() > 512 {
        return None;
    }
    let mut links = Vec::new();
    let mut targets = Vec::new();
    for row in boxes {
        let [left, top, width, height, href] = row.as_array()? else {
            return None;
        };
        let x = number(left)?;
        let y = number(top)?;
        let width = number(width)?.min(w.checked_sub(x)?);
        let height = number(height)?.min((h * count).checked_sub(y)?);
        let href = href.as_str()?;
        if width == 0 || height == 0 || Url::parse(href).is_err() {
            continue;
        }
        let rect = Rect {
            x: i32::try_from(x).ok()?,
            y: i32::try_from(y).ok()?,
            width,
            height,
        };
        targets.push((rect, links.len()));
        links.push(href.to_owned());
    }
    let size = w as usize * h as usize / 2;
    let mut pixels = Vec::with_capacity(size * count as usize);
    for _ in 0..count {
        let len = length(&mut input)?;
        let tile = inflate(take(&mut input, len)?, size).ok()?;
        if tile.len() != size {
            return None;
        }
        pixels.extend_from_slice(&tile);
    }
    if !input.is_empty() {
        return None;
    }
    let view = crate::page_view::PageView::captured(w, h, count, pixels, links, targets);
    Some((html, PageMode::captured(view, metrics, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::deflate::compress_to_vec_zlib;

    fn packet(w: u32, h: u32, pixels: &[u8], href: &str) -> Vec<u8> {
        let meta = format!(r#"{{"w":{w},"h":{h},"count":1,"links":[[10,20,60,30,"{href}"]]}}"#);
        let html = compress_to_vec_zlib(b"<html><body>Story</body></html>", 1);
        let tile = compress_to_vec_zlib(pixels, 1);
        let mut data = b"CBP1".to_vec();
        for size in [meta.len(), html.len()] {
            data.extend(u32::try_from(size).unwrap().to_le_bytes());
        }
        data.extend(meta.as_bytes());
        data.extend(html);
        data.extend(u32::try_from(tile.len()).unwrap().to_le_bytes());
        data.extend(tile);
        data
    }

    #[test]
    fn captured_ink_and_links_stay_at_device_resolution() {
        let metrics = kobo_ui::CLARA_BW_METRICS;
        let (w, h) = crate::page_mode::PageMode::viewport(&metrics, "", 100).unwrap();
        let mut pixels = vec![0xff; w as usize * h as usize / 2];
        pixels[0] = 0x1e;
        let url = "https://example.org/one";
        let mut data = packet(w, h, &pixels, url);
        let (html, page) = capture(&data, metrics).unwrap();
        assert_eq!(html, b"<html><body>Story</body></html>");
        assert_eq!(page.view.links(), [url]);
        assert_eq!(page.view.screen_links(0), [0]);
        assert_eq!(
            &page.view.raster_page_rgb(0)[..6],
            &[17, 17, 17, 238, 238, 238]
        );
        assert!(capture(&data[..data.len() - 1], metrics).is_none());
        data.push(0);
        assert!(capture(&data, metrics).is_none());
        assert!(capture(&packet(w + 2, h, &pixels, url), metrics).is_none());
        assert!(capture(&packet(w, h, &pixels[1..], url), metrics).is_none());
        pixels.push(0);
        assert!(capture(&packet(w, h, &pixels, url), metrics).is_none());
        let unsafe_link = packet(w, h, &pixels[1..], "javascript:alert(1)");
        assert!(capture(&unsafe_link, metrics)
            .unwrap()
            .1
            .view
            .links()
            .is_empty());
    }
}

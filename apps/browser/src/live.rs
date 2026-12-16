//! Explicit, short-lived control of one tab on the paired computer.
//! The underlying page stays loaded. Live frames never enter history.
use super::{
    action_id, ActionId, Context, DisplayMetrics, InlineField, ScreenBuilder, Task, TaskId,
    TaskOutcome, Typing, Url,
};
use kobo_json::ObjectBuilder;
use kobo_sdk::{Glyph, PictureHandle, TilePicture};
use kobo_ui::{Chrome, LayoutKind, PictureLink};

const PREVIEW: PictureHandle = PictureHandle(0x7fff_0003);
const HANDLE: PictureHandle = PictureHandle(0x7fff_0002);
const MAX_BYTES: u32 = kobo_browser_core::chromium::MAX_BYTES;

pub(super) struct Session {
    url: Url,
    routes: Vec<String>,
    token: String,
    size: (u32, u32),
    id: String,
    revision: u32,
    pending: Option<(TaskId, TaskId)>,
    field: InlineField,
    pan: bool,
    menu: bool,
    search: bool,
    preview: Option<TilePicture>,
    address: String,
    pub download: Option<Url>,
}

fn canvas(address: &str, (width, height): (u32, u32), busy: bool) -> ScreenBuilder {
    let builder = ScreenBuilder::new("browser-live")
        .reading(true)
        .owns_back(true)
        .top_bar("Browse")
        .top_bar_glyph("browser-close", "Close browser", Glyph::Close)
        .field("edit-address", address, "Search or enter address")
        .field_kind(kobo_sdk::FieldKind::Address)
        .full_bleed_picture(TilePicture::new(HANDLE, width, height), 500)
        .picture_links(vec![PictureLink {
            action: ActionId::PICTURE_POINT,
            x: 0,
            y: 0,
            width,
            height,
        }]);
    if busy {
        builder.loading_browser_bar()
    } else {
        builder.compact_browser_bar()
    }
}

fn viewport(metrics: &DisplayMetrics) -> Option<(u32, u32)> {
    let w = u32::try_from(metrics.width).ok()?;
    if !(320..=2400).contains(&w) || w % 2 != 0 {
        return None;
    }
    // Fit above the controls using the same layout and text scale as the
    // reader. Never scale the pixels after Chrome has hit-tested the page.
    let mut low = 159;
    let mut high = (u32::try_from(metrics.height)
        .ok()?
        .min(2400)
        .min(3 * 1024 * 1024 / w))
        / 2;
    while low < high {
        let mid = (low + high).div_ceil(2);
        let h = mid * 2;
        let layout = canvas("Live", (w, h), false)
            .build()
            .layout_with(metrics, &Chrome::measuring(true));
        let fits = layout.nodes.iter().any(|n| {
            matches!(n.kind, LayoutKind::Picture(HANDLE))
                && n.rect.width == metrics.width
                && u32::try_from(n.rect.height) == Ok(h)
                && layout
                    .rect_of_action(action_id("browser-more"))
                    .is_some_and(|r| {
                        r.y >= n.rect.y + n.rect.height && r.y + r.height <= metrics.height
                    })
        });
        if fits {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    (low >= 160).then_some((w, low * 2))
}

impl Session {
    pub fn new(
        url: &Url,
        routes: Vec<String>,
        token: String,
        metrics: &DisplayMetrics,
    ) -> Option<Self> {
        Some(Self {
            url: url.clone(),
            routes,
            token,
            size: viewport(metrics)?,
            id: String::new(),
            revision: 0,
            pending: None,
            field: InlineField::new(kobo_ui::FieldKind::Text),
            pan: false,
            menu: false,
            search: false,
            preview: None,
            address: url.to_string(),
            download: None,
        })
    }
    pub fn show(&self, ctx: &mut Context, loading_step: u8) {
        let host = self.url.host();
        let screen = if self.revision == 0 {
            ScreenBuilder::new("browser-loading")
                .reading(true)
                .owns_back(true)
                .top_bar(host)
                .top_bar_glyph("browser-close", "Close browser", Glyph::Close)
                .field(
                    "edit-address",
                    self.url.to_string(),
                    "Search or enter address",
                )
                .field_kind(kobo_sdk::FieldKind::Address)
                .progress(loading_step)
                .loading_browser_bar()
        } else if self.field.is_open() {
            let mut editor = ScreenBuilder::new("browser-live-edit")
                .reading(true)
                .owns_back(true)
                .top_bar(host)
                .top_bar_glyph("cancel-edit", "Close keyboard", Glyph::Close);
            if !self.search {
                editor = editor.top_bar_action("live-enter", "Enter");
            }
            if let Some(picture) = self.preview {
                editor = editor.full_bleed_picture(picture, 500);
            }
            editor
                .fill()
                .field(
                    "live-field",
                    super::address_with_caret(&self.field),
                    "Type here",
                )
                .field_clear("live-clear")
                .keyboard(
                    self.field.keyboard(),
                    if self.search { "Search" } else { "Set" },
                )
        } else {
            let address = if self.pan {
                format!("Tap to centre · {host}")
            } else {
                self.address.clone()
            };
            let builder = canvas(&address, self.size, self.pending.is_some());
            if self.menu {
                builder.popover("browser-more", |m| {
                    if self.url.path().to_ascii_lowercase().ends_with(".pdf") {
                        return m
                            .button("live-up", "Scroll up")
                            .button("live-down", "Scroll down")
                            .button("leave-live", "Back to download");
                    }
                    m.button("live-pan", "Pan to point")
                        .button("live-up", "Scroll up")
                        .button("live-down", "Scroll down")
                        .button("live-out", "Zoom out")
                        .button("live-in", "Zoom in")
                        .button("leave-live", "Read on Kobo")
                })
            } else {
                builder
            }
        };
        ctx.set_screen(screen.build());
    }

    fn request(&self, op: &str, params: ObjectBuilder) -> Task {
        let body = params
            .set("token", self.token.as_str())
            .set("op", op)
            .set("session", self.id.as_str())
            .set("revision", self.revision)
            .build()
            .to_json();
        Task::Post {
            url: self.routes[0].clone(),
            body,
            content_type: "application/json".into(),
            headers: Vec::new(),
            credential: None,
            max_bytes: MAX_BYTES,
        }
    }

    fn send(&mut self, ctx: &mut Context, op: &str, params: ObjectBuilder) -> Option<()> {
        let timer = ctx.spawn(Task::Sleep {
            seconds: if op == "start" { 14 } else { 7 },
        })?;
        let Some(job) = ctx.spawn(self.request(op, params)) else {
            ctx.cancel(timer);
            return None;
        };
        self.pending = Some((job, timer));
        self.pan = false;
        Some(())
    }
    pub fn start(&mut self, ctx: &mut Context) -> Option<()> {
        let (w, h) = self.size;
        self.send(
            ctx,
            "start",
            ObjectBuilder::new()
                .set("url", self.url.to_string())
                .set("width", w)
                .set("height", h),
        )
    }

    pub fn close(mut self, ctx: &mut Context) {
        if let Some((job, timer)) = self.pending.take() {
            ctx.cancel(job);
            ctx.cancel(timer);
        }
        if self.revision > 0 {
            ctx.drop_picture(HANDLE);
            ctx.drop_picture(PREVIEW);
            let _ = ctx.spawn(self.request("close", ObjectBuilder::new()));
        }
    }

    fn edit(&mut self, ctx: &mut Context, a: ActionId) -> Option<()> {
        let (op, text) = if a == action_id("live-enter") {
            let text = self.field.text().to_owned();
            self.field.close();
            ("submit", text)
        } else if a == action_id("live-clear") {
            self.field.open_with("");
            return Some(());
        } else if a == ActionId::BACK || a == action_id("cancel-edit") {
            self.field.close();
            return Some(());
        } else if let Some(Typing::Submitted(text)) = self.field.press_verbatim(a) {
            (if self.search { "submit" } else { "type" }, text)
        } else {
            return Some(());
        };
        self.send(ctx, op, ObjectBuilder::new().set("text", text))
    }

    pub fn action(&mut self, ctx: &mut Context, a: ActionId) -> Option<()> {
        if self.pending.is_some() || self.revision == 0 {
            return Some(());
        }
        if self.field.is_open() {
            let result = self.edit(ctx, a);
            if !self.field.is_open() && self.preview.take().is_some() {
                ctx.drop_picture(PREVIEW);
            }
            return result;
        }
        if a == action_id("browser-more") || a == action_id("browser-zoom") {
            self.menu = !self.menu;
            return Some(());
        }
        if (self.menu || self.pan) && a == ActionId::BACK {
            self.pan = false;
            self.menu = false;
            return Some(());
        }
        self.menu = false;
        if a == action_id("live-pan") {
            self.pan = !self.pan;
            return Some(());
        }
        if let Some((x, y, zoom_in)) = a.picture_pinch() {
            if x < self.size.0 && y < self.size.1 {
                return self.send(
                    ctx,
                    if zoom_in { "in" } else { "out" },
                    ObjectBuilder::new().set("x", x).set("y", y),
                );
            }
            return Some(());
        }
        if let Some((x, y)) = a.picture_point() {
            if x < self.size.0 && y < self.size.1 {
                return self.send(
                    ctx,
                    if self.pan { "pan" } else { "tap" },
                    ObjectBuilder::new().set("x", x).set("y", y),
                );
            }
        }
        let op = if a == ActionId::BACK || a == action_id("back") {
            "back"
        } else if a == action_id("forward") {
            "forward"
        } else if a == action_id("reload") {
            "refresh"
        } else if let Some(op) = ["up", "down", "in", "out", "refresh"]
            .into_iter()
            .find(|op| a == action_id(&format!("live-{op}")))
        {
            op
        } else {
            return Some(());
        };
        self.send(ctx, op, ObjectBuilder::new())
    }

    pub fn starting(&self) -> bool {
        self.revision == 0
    }

    pub fn cancel_back(&self) -> bool {
        self.revision == 0 || self.pending.is_some()
    }

    pub fn handles(&self, task: TaskId) -> bool {
        self.pending
            .is_some_and(|(job, timer)| task == job || task == timer)
    }

    pub fn reply(&mut self, ctx: &mut Context, task: TaskId, result: &TaskOutcome) -> Option<()> {
        let (job, timer) = self.pending.take()?;
        if task == timer {
            ctx.cancel(job);
            return None;
        }
        ctx.cancel(timer);
        if let TaskOutcome::Completed(bytes) = result {
            return self.display(ctx, bytes);
        }
        // Starting a fresh tab can use the other paired route. Never send
        // a click or text a second time after losing its acknowledgement.
        if self.revision == 0 && self.routes.len() > 1 {
            self.routes.remove(0);
            return self.start(ctx);
        }
        None
    }

    fn display(&mut self, ctx: &mut Context, bytes: &[u8]) -> Option<()> {
        use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
        if bytes.len() > MAX_BYTES as usize {
            return None;
        }
        let n = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        if n > 8192 {
            return None;
        }
        let (meta, data) = bytes.get(4..)?.split_at_checked(n)?;
        let meta = kobo_json::parse(std::str::from_utf8(meta).ok()?).ok()?;
        let id = meta.get("session")?.as_str()?;
        let (w, h) = self.size;
        let rev = self.revision.checked_add(1)?;
        if id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || (self.revision != 0 && self.id != id)
            || meta.get("origin")?.as_str()? != format!("https://{}", self.url.host())
            || meta.get("revision")?.as_i64()? != i64::from(rev)
            || meta.get("width")?.as_i64()? != i64::from(w)
            || meta.get("height")?.as_i64()? != i64::from(h)
        {
            return None;
        }
        let count = (w * h / 2) as usize;
        let packed = decompress_to_vec_zlib_with_limit(data, count).ok()?;
        if packed.len() != count {
            return None;
        }
        let pixels: Vec<u8> = packed
            .into_iter()
            .flat_map(|byte| [(byte >> 4) * 17, (byte & 15) * 17])
            .collect();
        if let Some(value) = meta.get("value")?.as_str() {
            if value.len() > 4096 {
                return None;
            }
            self.field.open_with(value);
            self.search = meta
                .get("search")
                .and_then(kobo_json::Value::as_bool)
                .unwrap_or(false);
            // Keep site context above the keyboard. Crop whole physical rows,
            // with enough space for the controls on short screens.
            let rows = h / 4;
            let preview = pixels[..(rows * w) as usize].to_vec();
            self.preview = ctx
                .put_picture(PREVIEW, w, rows, preview)
                .map(|_| TilePicture::new(PREVIEW, w, rows));
        }
        ctx.put_picture(HANDLE, w, h, pixels)?;
        self.id = id.into();
        self.revision = rev;
        self.download = meta
            .get("download")
            .and_then(kobo_json::Value::as_str)
            .filter(|url| rev > 1 && url.len() <= 4096)
            .and_then(|url| Url::parse(url).ok())
            .filter(|url| url.origin() == self.url.origin() && super::downloads::supported(url));
        if let Some(address) = meta.get("address").and_then(kobo_json::Value::as_str) {
            if address.len() <= 4096 && Url::parse(address).ok()?.origin() == self.url.origin() {
                address.clone_into(&mut self.address);
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_panel_pixel_is_one_hit_test_unit() {
        let metrics = kobo_ui::CLARA_BW_METRICS;
        kobo_text::install(metrics).unwrap();
        let size = viewport(&metrics).unwrap();
        let layout = canvas("Live", size, false)
            .build()
            .layout_with(&metrics, &Chrome::measuring(true));
        let rect = layout.rect_of_action(ActionId::PICTURE_POINT).unwrap();
        for zoom_in in [true, false] {
            let pinch = layout.hit_pinch(763, rect.y + 314, zoom_in).unwrap();
            assert_eq!(pinch.picture_pinch(), Some((763, 314, zoom_in)));
            assert_eq!(pinch.picture_point(), None);
            assert_eq!(layout.hit_pinch(763, rect.y - 1, zoom_in), None);
            assert_eq!(layout.hit_pinch(763, rect.y + rect.height, zoom_in), None);
        }
        assert_eq!(rect.x, 0);
        assert_eq!(rect.width, metrics.width);
        assert_eq!(
            layout.hit_test(763, rect.y + 314).unwrap().picture_point(),
            Some((763, 314))
        );
        assert_eq!(
            layout.hit_test(0, rect.y).unwrap().picture_point(),
            Some((0, 0))
        );
        assert!(layout
            .hit_test(763, rect.y + rect.height)
            .and_then(ActionId::picture_point)
            .is_none());
    }
}

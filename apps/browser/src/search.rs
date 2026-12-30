//! Local presentation for search forms and image-labelled choices.
//! Sources, destinations and field values come from the parsed document.
//! No remote renderer or script execution is involved.
use super::{
    action_id, forms, page_mode, pictures, ActionId, Context, Document, Field, Loaded,
    ScreenBuilder, TaskId, TaskOutcome,
};
use crate::image_supply::ImageSupply;
use kobo_sdk::{PictureHandle, TilePicture};
use kobo_text::page_font_session::{PageCluster, PageFontSession};
use kobo_ui::PictureLink;
use kobo_web_document::{Block, Inline, Method};

const HANDLE: PictureHandle = PictureHandle(0x7fff_0004);
const FIELD: &str = "edit-search";
pub(super) const QUERY: &str = FIELD;

#[derive(Debug)]
enum Layout {
    Query {
        form: usize,
        field: usize,
    },
    Choices {
        form: usize,
        fields: Vec<usize>,
        prompt: String,
    },
}

pub(super) struct Panel {
    layout: Layout,
    supply: ImageSupply,
    links: Vec<PictureLink>,
    size: (u32, u32),
    dirty: bool,
}

fn plain(parts: &[Inline]) -> String {
    let mut s = String::new();
    for part in parts {
        match part {
            Inline::Formula { text: t, .. }
            | Inline::Text(t)
            | Inline::Code(t)
            | Inline::ColouredText { text: t, .. } => {
                s.push_str(t);
            }
            Inline::Emphasis(p)
            | Inline::Strong(p)
            | Inline::Inert(p)
            | Inline::Link { label: p, .. } => s.push_str(&plain(p)),
            Inline::LineBreak => s.push(' '),
        }
    }
    s
}

// A compact form may use the page's own query control, images, text and
// links. Fall back to the regular paginator for any unrepresented content.
fn query_field(doc: &Document, f: &kobo_web_document::Form) -> Option<usize> {
    if !f.urlencoded || doc.blocks.len() > 14 || doc.links.len() > 24 || doc.images().len() > 1 {
        return None;
    }
    let mut query = None;
    let mut buttons = 0;
    for (i, field) in f.fields.iter().enumerate() {
        match field {
            Field::Text {
                name,
                readonly: false,
                value,
                ..
            }
            | Field::TextArea {
                name,
                readonly: false,
                value,
                ..
            } if name == "q" && value.is_empty() && query.is_none() => query = Some(i),
            Field::Hidden { .. } => {}
            Field::Submit { .. } => buttons += 1,
            _ => return None,
        }
    }
    if !(1..=2).contains(&buttons) {
        return None;
    }
    query
}

/// Keep the editable query beside the keyboard. The page address is not
/// another field on this screen, so every key goes to the visible query.
pub(super) fn editor(entry: &super::InlineField) -> ScreenBuilder {
    let selected = entry.selection().is_some();
    let value = if entry.text().is_empty() {
        String::new()
    } else {
        super::address_with_caret(entry)
    };
    let builder = ScreenBuilder::new("browser-search-entry")
        .top_bar("Search")
        .top_bar_action("kb.cancel", "Cancel")
        .fill()
        .field(QUERY, value, "Search the web")
        .field_clear("query-clear");
    builder
        .grid(
            5,
            false,
            [
                (
                    "query-select",
                    if selected { "Selected" } else { "Select all" },
                ),
                ("kb.home", "|<"),
                ("kb.left", "<"),
                ("kb.right", ">"),
                ("kb.end", ">|"),
            ],
        )
        .keyboard(entry.keyboard(), "Search")
}

impl Panel {
    pub(super) fn new(loaded: &Loaded, context: &mut Context) -> Option<Self> {
        let doc = &loaded.document;
        let url = &loaded.url;
        if loaded.note.is_some() || url.fragment().is_some() || loaded.page != 0 {
            return None;
        }
        let forms = forms::forms(&doc.blocks);
        let mut sources = Vec::new();
        let layout = if let Some((form, fields)) = forms.iter().enumerate().find_map(|(i, f)| {
            if forms.len() != 1 || doc.blocks.len() > 16 {
                return None;
            }
            let mut images = Vec::new();
            for (n, field) in f.fields.iter().enumerate() {
                match field {
                    Field::Checkbox { image: Some(_), .. } => images.push(n),
                    Field::Hidden { .. } | Field::Submit { .. } => {}
                    _ => return None,
                }
            }
            (images.len() >= 2 && images.len() <= 9).then_some((i, images))
        }) {
            for &n in &fields {
                let Field::Checkbox {
                    image: Some(im), ..
                } = &forms[form].fields[n]
                else {
                    return None;
                };
                sources.push((n.to_string(), im.src.clone()));
            }
            let prompt = doc
                .blocks
                .iter()
                .take_while(|b| !matches!(b, Block::Form(_)))
                .filter_map(|b| {
                    let Block::Paragraph { content, .. } = b else {
                        return None;
                    };
                    let text = plain(content).trim().to_string();
                    (!text.contains('@') && !text.is_empty() && text.len() <= 140).then_some(text)
                })
                .last()
                .unwrap_or_else(|| "Choose images".to_owned());
            Layout::Choices {
                form,
                fields,
                prompt,
            }
        } else {
            let [f] = forms.as_slice() else {
                return None;
            };
            let field = query_field(doc, f)?;
            if let Some(image) = doc.images().first().filter(|image| image.local.is_none()) {
                sources.push(("logo".into(), image.src.clone()));
            } else if let Some(icon) = &doc.icon {
                sources.push(("logo".into(), icon.clone()));
            }
            Layout::Query { form: 0, field }
        };
        let mut supply = ImageSupply::default();
        supply.begin(context, &sources);
        Some(Self {
            layout,
            supply,
            links: vec![],
            size: (0, 0),
            dirty: true,
        })
    }

    pub(super) fn invalidate(&mut self) {
        self.dirty = true;
    }
    pub(super) fn clear(&mut self, ctx: &mut Context) {
        self.supply.clear(ctx);
        ctx.drop_picture(HANDLE);
    }

    pub(super) fn task(&mut self, ctx: &mut Context, id: TaskId, outcome: &TaskOutcome) -> bool {
        self.supply.pump(ctx);
        if !self.supply.on_task(ctx, id, outcome) {
            return false;
        }
        self.dirty = self.supply.outcome().is_some();
        true
    }

    pub(super) fn editor(&self) -> Option<(usize, usize)> {
        match self.layout {
            Layout::Query { form, field, .. } => Some((form, field)),
            Layout::Choices { .. } => None,
        }
    }
    pub(super) fn target(&self, loaded: &Loaded, submit: Option<usize>) -> Option<forms::Target> {
        let Layout::Query { form, field } = self.layout else {
            return None;
        };
        let f = *forms::forms(&loaded.document.blocks).get(form)?;
        let (Field::Text { value, .. } | Field::TextArea { value, .. }) = f.fields.get(field)?
        else {
            return None;
        };
        if value.trim().is_empty() {
            return None;
        }
        if f.method == Method::Get {
            forms::get_url(f, submit.or_else(|| forms::default_submit(f))).map(forms::Target::Get)
        } else {
            Some(forms::Target::Review(form, submit))
        }
    }

    pub(super) fn review(&self, action: ActionId) -> Option<usize> {
        match self.layout {
            Layout::Choices { form, .. } if action == action_id("review-choices") => Some(form),
            _ => None,
        }
    }

    pub(super) fn toggle(&mut self, loaded: &mut Loaded, action: ActionId) -> bool {
        let Layout::Choices {
            form, ref fields, ..
        } = self.layout
        else {
            return false;
        };
        let Some(&n) = fields
            .iter()
            .find(|n| action == action_id(&format!("choose-{n}")))
        else {
            return false;
        };
        if let Some(Field::Checkbox { checked, .. }) =
            forms::form_mut(&mut loaded.document.blocks, form).and_then(|f| f.fields.get_mut(n))
        {
            *checked = !*checked;
            self.dirty = true;
            return true;
        }
        false
    }

    pub(super) fn screen(&self, address: &str) -> ScreenBuilder {
        ScreenBuilder::new("browser-search-page")
            .reading(true)
            .top_bar("Browse")
            .field("edit-address", address, "Search or enter address")
            .field_kind(kobo_sdk::FieldKind::Address)
            .full_bleed_picture(TilePicture::new(HANDLE, self.size.0, self.size.1), 500)
            .picture_links(self.links.clone())
    }

    pub(super) fn publish(&mut self, ctx: &mut Context, loaded: &Loaded) -> Option<()> {
        let metrics = ctx.metrics();
        let size = page_mode::PageMode::viewport(&metrics, &loaded.title, 100)?;
        if !self.dirty && self.size == size {
            return Some(());
        }
        let mut canvas = Canvas::new(size, &loaded.document)?;
        match &self.layout {
            Layout::Query { form, field } => canvas.home(
                &loaded.document,
                *form,
                *field,
                self.supply.outcome().and_then(|m| m.get("logo")),
            )?,
            Layout::Choices {
                form,
                fields,
                prompt,
            } => canvas.choices(&loaded.document, *form, fields, prompt, &self.supply),
        }
        ctx.put_picture(HANDLE, size.0, size.1, canvas.pixels)?;
        self.size = size;
        self.links = canvas.links;
        self.dirty = false;
        Some(())
    }
}

struct Canvas {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
    font: PageFontSession,
    links: Vec<PictureLink>,
}

// Geometry is computed in signed device pixels so edges can be clipped.
// The viewport is bounded by MAX_PICTURE_BYTES, cell indices by the form
// limit, and image and mask dimensions by their decoders.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::many_single_char_names
)]
impl Canvas {
    fn new((w, h): (u32, u32), doc: &Document) -> Option<Self> {
        if w < 320 || h < 360 || w.checked_mul(h)? as usize > kobo_sdk::MAX_PICTURE_BYTES {
            return None;
        }
        let mut font =
            PageFontSession::from_bytes(kobo_text::TEXT_FONT, kobo_text::DISPLAY_FONT).ok()?;
        let text: String = doc.links.iter().take(64).map(|l| l.text.as_str()).collect();
        font.add_indic_fallbacks(&text);
        Some(Self {
            width: w as i32,
            height: h as i32,
            pixels: vec![255; (w * h) as usize],
            font,
            links: Vec::new(),
        })
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, ink: u8) {
        let r = r.min(w / 2).min(h / 2).max(0);
        for j in 0..h {
            let dy = (r - j).max(j + 1 - h + r).max(0);
            let dx = r - f64::from(r * r - dy * dy).sqrt().round() as i32;
            if (0..self.height).contains(&(y + j)) {
                let start = (y + j) * self.width;
                let a = start + (x + dx).clamp(0, self.width);
                let b = start + (x + w - dx).clamp(0, self.width);
                if a < b {
                    self.pixels[a as usize..b as usize].fill(ink);
                }
            }
        }
    }
    fn hit(&mut self, x: i32, y: i32, w: i32, h: i32, action: ActionId) {
        let (right, bottom) = ((x + w).min(self.width), (y + h).min(self.height));
        let (x, y) = (x.max(0), y.max(0));
        if right > x && bottom > y {
            self.links.push(PictureLink {
                action,
                x: x as u32,
                y: y as u32,
                width: (right - x) as u32,
                height: (bottom - y) as u32,
            });
        }
    }
    fn shape(&self, s: &str, px: i32, bold: bool) -> Vec<PageCluster> {
        self.font
            .shape(s, px.max(10) as u32, bold, false)
            .unwrap_or_default()
    }
    fn width_of(g: &[PageCluster]) -> i32 {
        g.iter().map(|c| c.glyph.advance as i32).sum()
    }
    fn draw(&mut self, g: &[PageCluster], mut x: i32, baseline: i32, ink: u8) {
        for c in g {
            let mask = &c.glyph;
            for (i, &a) in mask.coverage.iter().enumerate() {
                if a == 0 {
                    continue;
                }
                let x = x + mask.left + (i as u32 % mask.width) as i32;
                let y = baseline + mask.top + (i as u32 / mask.width) as i32;
                if (0..self.width).contains(&x) && (0..self.height).contains(&y) {
                    let p = &mut self.pixels[(y * self.width + x) as usize];
                    *p = ((u32::from(*p) * (255 - u32::from(a))
                        + u32::from(ink) * u32::from(a)
                        + 127)
                        / 255) as u8;
                }
            }
            x += mask.advance as i32;
        }
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "label bounds and ink live in device pixels"
    )]
    fn label(&mut self, text: &str, cx: i32, cy: i32, max: i32, px: i32, bold: bool, ink: u8) {
        let mut g = self.shape(text, px, bold);
        let mut width = Self::width_of(&g);
        if width > max {
            let tail = self.shape("…", px, bold);
            let end = Self::width_of(&tail);
            while width + end > max {
                let Some(last) = g.pop() else {
                    break;
                };
                width -= last.glyph.advance as i32;
            }
            g.extend(tail);
            width += end;
        }
        self.draw(&g, cx - width / 2, cy + px / 3, ink);
    }
    fn image(&mut self, bytes: &[u8], cx: i32, cy: i32, w: i32, h: i32) -> bool {
        let Some(p) = pictures::prepare_for(bytes, w as u32, h as u32, false) else {
            return false;
        };
        let x = cx - p.width as i32 / 2;
        let y = cy - p.height as i32 / 2;
        for (row, pixels) in p.pixels.chunks_exact(p.width as usize).enumerate() {
            let row = y + row as i32;
            if x >= 0 && x + p.width as i32 <= self.width && (0..self.height).contains(&row) {
                let start = (row * self.width + x) as usize;
                self.pixels[start..start + pixels.len()].copy_from_slice(pixels);
            }
        }
        true
    }

    // A row stays in document order. Its hit regions use the exact shaped widths.
    fn link_row(
        &mut self,
        doc: &Document,
        indices: &[usize],
        cy: i32,
        px: i32,
        gap: i32,
        height: i32,
    ) {
        if indices.is_empty() {
            return;
        }
        let glyphs: Vec<_> = indices
            .iter()
            .map(|&i| self.shape(doc.links[i].text.trim(), px, false))
            .collect();
        let total = glyphs.iter().map(|g| Self::width_of(g)).sum::<i32>()
            + gap * (indices.len() as i32 - 1);
        if total > self.width - 28 && px > 15 {
            self.link_row(doc, indices, cy, px - 2, (gap - 2).max(8), height);
            return;
        }
        let mut x = (self.width - total) / 2;
        for (&index, g) in indices.iter().zip(&glyphs) {
            let w = Self::width_of(g);
            self.draw(g, x, cy + px / 3, 30);
            self.hit(
                x - gap / 2,
                cy - height / 2,
                w + gap,
                height,
                action_id(&super::link_action(index)),
            );
            x += w + gap;
        }
    }
    fn home(
        &mut self,
        doc: &Document,
        form: usize,
        field: usize,
        logo: Option<&Vec<u8>>,
    ) -> Option<()> {
        let (w, h) = (self.width, self.height);
        let cx = w / 2;
        let f = forms::forms(&doc.blocks)[form];
        let mut rows = Vec::new();
        if doc.images().is_empty() && doc.icon.is_some() {
            rows.push(Row::Image(None));
        }
        for block in &doc.blocks {
            match block {
                Block::Image(im) => rows.push(Row::Image(Some(im))),
                Block::Form(_) => rows.push(Row::Controls),
                Block::Paragraph { content, .. } => add_rows(&mut rows, content)?,
                Block::List {
                    ordered: false,
                    items,
                    ..
                } => {
                    for item in items {
                        let [Block::Paragraph { content, .. }] = item.as_slice() else {
                            return None;
                        };
                        if !matches!(content.as_slice(), [Inline::Link { .. }]) {
                            return None;
                        }
                        add_rows(&mut rows, content)?;
                    }
                }
                _ => return None,
            }
        }
        let total: i32 = rows.iter().map(Row::height).sum();
        // Leave the input and submit buttons at full size. Allow modest
        // compression of surrounding navigation on link-heavy pages.
        if total > 1520 {
            return None;
        }
        let mut y = (h - total.min(1190) * h / 1200) / 2;
        for row in rows {
            let units = if matches!(row, Row::Controls) || total <= 1190 {
                row.height()
            } else {
                row.height() * (1190 - 270) / (total - 270)
            };
            let height = units * h / 1200;
            let middle = y + height / 2;
            match row {
                Row::Image(im) => {
                    let loaded =
                        logo.is_some_and(|b| self.image(b, cx, middle, w * 2 / 3, height * 4 / 5));
                    if let Some(im) = im {
                        if !loaded {
                            self.label(&im.alt, cx, middle, w - 30, w / 22, true, 45);
                        }
                        if let Some(index) = im.link {
                            self.hit(
                                w / 6,
                                y,
                                w * 2 / 3,
                                height,
                                action_id(&super::link_action(index)),
                            );
                        }
                    }
                }
                Row::Text(text) => self.label(text, cx, middle, w - 38, w / 35, false, 44),
                Row::Links(indices) => self.link_row(doc, &indices, middle, w / 32, w / 30, height),
                Row::Controls => self.search_controls(f, field, y + height / 4),
            }
            y += height;
        }
        Some(())
    }

    fn search_controls(&mut self, f: &kobo_web_document::Form, field: usize, bar_y: i32) {
        let (w, h) = (self.width, self.height);
        let unit = |d: i32| ((d * w.min(h * 10 / 9) + 536) / 1072).max(1);
        let cx = w / 2;
        let bh = unit(104).min(h / 8);
        let bw = w * 87 / 100;
        let left = cx - bw / 2;
        self.rect(left, bar_y - bh / 2, bw, bh, bh / 2, 70);
        let edge = unit(3).max(2);
        self.rect(
            left + edge,
            bar_y - bh / 2 + edge,
            bw - 2 * edge,
            bh - 2 * edge,
            bh / 2 - edge,
            255,
        );
        let r = bh / 7;
        let glass = left + bh / 2;
        self.rect(glass - r, bar_y - r - edge, 2 * r, 2 * r, r, 50);
        self.rect(
            glass - r + edge,
            bar_y - r,
            2 * (r - edge),
            2 * (r - edge),
            r - edge,
            255,
        );
        for i in 0..=r {
            self.rect(
                glass + r * 2 / 3 + i,
                bar_y + r / 2 + i,
                edge + 1,
                edge + 1,
                0,
                50,
            );
        }
        let text = match &f.fields[field] {
            Field::Text { value, .. } | Field::TextArea { value, .. } if !value.is_empty() => {
                value.as_str()
            }
            _ => "Search the web",
        };
        let g = self.shape(text, unit(34), false);
        if Self::width_of(&g) < bw - 2 * bh {
            self.draw(&g, left + bh, bar_y + unit(11), 88);
        } else {
            self.label(text, cx, bar_y, bw - 2 * bh, unit(34), false, 45);
        }
        self.hit(left, bar_y - bh / 2, bw, bh, action_id(FIELD));
        let buttons: Vec<_> = f
            .fields
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                if let Field::Submit { value, .. } = f {
                    Some((i, value.as_str()))
                } else {
                    None
                }
            })
            .take(2)
            .collect();
        let count = buttons.len() as i32;
        let b_w = unit(306);
        let gap = unit(22);
        let y = bar_y + bh + unit(23);
        for j in 0..count {
            let (n, text) = buttons.get(j as usize).copied().unwrap_or((0, "Search"));
            let x = cx + ((2 * j - count + 1) * (b_w + gap)) / 2;
            let bh = unit(84);
            self.rect(x - b_w / 2, y - bh / 2, b_w, bh, unit(13), 25);
            self.label(
                if text.is_empty() { "Search" } else { text },
                x,
                y,
                b_w - 14,
                unit(30),
                false,
                255,
            );
            self.hit(
                x - b_w / 2,
                y - bh / 2,
                b_w,
                bh,
                action_id(&format!("search-submit-{n}")),
            );
        }
    }

    fn checkmark(&mut self, left: i32, top: i32) {
        let w = self.width.min(self.height);
        let unit = |d: i32| (d * w / 1072).max(1);
        self.rect(left, top, unit(56), unit(56), unit(28), 255);
        self.rect(
            left + unit(7),
            top + unit(7),
            unit(42),
            unit(42),
            unit(21),
            0,
        );
        for k in 0..unit(26) {
            self.rect(
                left + unit(14) + k,
                top + unit(33) - (k - unit(9)).abs(),
                unit(5),
                unit(5),
                0,
                255,
            );
        }
    }

    fn choices(
        &mut self,
        doc: &Document,
        form: usize,
        fields: &[usize],
        prompt: &str,
        supply: &ImageSupply,
    ) {
        let (w, h) = (self.width, self.height);
        let f = forms::forms(&doc.blocks)[form];
        let cx = w / 2;
        let unit = |d: i32| (d * w.min(h) * 10 / 10720).max(1);
        self.label(
            doc.title.as_deref().unwrap_or("Images"),
            cx,
            h / 20,
            w - 40,
            unit(36),
            true,
            30,
        );
        self.label(prompt, cx, h * 13 / 100, w - 44, unit(40), false, 0);
        let columns = if fields.len() <= 4 { 2 } else { 3 };
        let rows = (fields.len() as i32 + columns - 1) / columns;
        let step = ((w - unit(72)) / columns).min(h * 70 / 100 / rows);
        let side = step - unit(12);
        let ox = (w - columns * step) / 2;
        let oy = h * 53 / 100 - rows * step / 2;
        for (i, &field) in fields.iter().enumerate() {
            let x = ox + (i as i32 % columns) * step + step / 2;
            let y = oy + (i as i32 / columns) * step + step / 2;
            let checked = matches!(f.fields[field], Field::Checkbox { checked: true, .. });
            self.rect(
                x - side / 2,
                y - side / 2,
                side,
                side,
                0,
                if checked { 0 } else { 218 },
            );
            let inset = if checked { unit(18) } else { 0 };
            let image_edge = side - 2 * inset;
            if !supply
                .outcome()
                .and_then(|m| m.get(&field.to_string()))
                .is_some_and(|b| self.image(b, x, y, image_edge, image_edge))
            {
                self.label(
                    if supply.outcome().is_some() {
                        "Unavailable"
                    } else {
                        "Loading…"
                    },
                    x,
                    y,
                    image_edge,
                    unit(25),
                    false,
                    42,
                );
            }
            if checked {
                self.checkmark(x - side / 2 + unit(9), y - side / 2 + unit(9));
            }
            self.hit(
                x - side / 2,
                y - side / 2,
                side,
                side,
                action_id(&format!("choose-{field}")),
            );
        }
        if f.method == Method::Post && f.urlencoded {
            let bh = (h / 12).min(unit(90));
            let y = h * 94 / 100;
            let bw = w / 2;
            self.rect(cx - bw / 2, y - bh / 2, bw, bh, unit(13), 12);
            self.label(
                "Review and submit",
                cx,
                y,
                bw - unit(12),
                unit(32),
                false,
                255,
            );
            self.hit(cx - bw / 2, y - bh / 2, bw, bh, action_id("review-choices"));
        } else {
            self.label(
                "Open Forms to review your selection.",
                cx,
                h * 95 / 100,
                w - 30,
                unit(28),
                false,
                49,
            );
        }
    }
}

enum Row<'a> {
    Image(Option<&'a kobo_web_document::ImageRef>),
    Controls,
    Links(Vec<usize>),
    Text(&'a str),
}

impl Row<'_> {
    fn height(&self) -> i32 {
        match self {
            Self::Image(_) => 225,
            Self::Controls => 270,
            Self::Links(_) => 80,
            Self::Text(_) => 56,
        }
    }
}

fn add_rows<'a>(rows: &mut Vec<Row<'a>>, content: &'a [Inline]) -> Option<()> {
    for item in content {
        match item {
            Inline::Link { index, .. } => {
                if let Some(Row::Links(row)) = rows
                    .last_mut()
                    .filter(|r| matches!(r,Row::Links(v) if v.len()<5))
                {
                    row.push(*index);
                } else {
                    rows.push(Row::Links(vec![*index]));
                }
            }
            Inline::Emphasis(inner) | Inline::Strong(inner) | Inline::Inert(inner) => {
                add_rows(rows, inner)?;
            }
            Inline::Formula { text: t, .. }
            | Inline::Text(t)
            | Inline::ColouredText { text: t, .. }
            | Inline::Code(t) => {
                let text = t.trim();
                if text.chars().count() > 70 {
                    return None;
                }
                if !text.is_empty() {
                    rows.push(Row::Text(text));
                }
            }
            Inline::LineBreak => {}
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_after_a_prompt_is_not_the_prompt() {
        let mut runner = kobo_sdk::AppRunner::with_metrics(
            super::super::Browser::default(),
            kobo_ui::CLARA_BW_METRICS,
        );
        kobo_text::install(kobo_ui::CLARA_BW_METRICS).unwrap();
        runner.start();
        runner.open_url("https://example.org/check");
        let task = runner.app().pending.as_ref().unwrap().task;
        let body = br#"<!doctype html><title>Check</title><form method=post>
          <p>Select two photos</p><p><br></p>
          <label><img src="/a.jpg"><input type=checkbox name=a></label>
          <label><img src="/b.jpg"><input type=checkbox name=b></label>
        </form>"#;
        runner.task_outcome(task, TaskOutcome::Completed(body.to_vec()));
        let panel = runner.app().panel.as_ref().unwrap();
        assert!(matches!(&panel.layout,Layout::Choices{prompt,..} if prompt=="Select two photos"));
    }
}

//! Fields, buttons and the like, as they look when a page leaves them alone,
//! and what is written in them either way.

use super::boxes::{self, plain, Frame};
use super::cuts::short_line;
use super::pictures::By;
use super::read::Shadow;
use super::skin::{id as number_of, Area, Skin, P};
use super::Painter;
use crate::boxes::markers;
use crate::boxes::sizes::file_button;
use crate::boxes::typed;
use crate::css::{cascade, compute, props};
use crate::flow::Source;
use crate::forms::{self, Type};
use crate::listed::{What, INDENT};
use crate::page::page;
use kobo_dom::select::PseudoElement;
use kobo_dom::{local_name, LocalName, NodeId};
use kobo_flow::style::{Font, Turned};
use kobo_flow::{Fonts, Id};
use kobo_js::Vm;
use kobo_paint::scene::{Brush, Color, Item, Layer, LineStyle, Rect, Shape};
use std::rc::Rc;

/// Whether a page took the looks that a control has by itself away from it.
fn is_bare(vm: &mut Vm, k: cascade::Key) -> bool {
    cascade::names(vm, k).has(number_of(P::Appearance))
        && &*super::skin::get(vm, k, P::Appearance) == "none"
}

const EDGE: Color = Color([118, 118, 118, 255]);
const FAINT: Color = Color([118, 118, 118, 77]);
const TRACK: Color = Color([239, 239, 239, 255]);
const TRACK_EDGE: Color = Color([178, 178, 178, 255]);
/// What is chosen or full. As dark as the blue it has on a screen with colors
/// would leave the tick in it hard to see.
const FULL: Color = Color([0, 117, 255, 255]);
const WHITE: Color = Color([255, 255, 255, 255]);
/// The ground of the bar of a sound, and what is drawn on it.
const BAR: Color = Color([238, 238, 238, 255]);
const INK: Color = Color([32, 32, 32, 255]);
const HINT: Color = Color([117, 117, 117, 255]);
const CHOSEN: Color = Color([206, 206, 206, 255]);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Field,
    Button,
    /// The flag says whether it is a list that shows several.
    Select(bool),
    Input(Type),
    Progress,
    Meter,
}
pub fn kind(p: &crate::page::Page, n: NodeId) -> Option<Kind> {
    let l = p.dom.local(n).filter(|_| {
        p.dom
            .element(n)
            .is_some_and(|e| e.name.ns == kobo_dom::ns!(html))
    })?;
    Some(match &**l {
        "textarea" => Kind::Field,
        "button" => Kind::Button,
        "progress" => Kind::Progress,
        "meter" => Kind::Meter,
        // One that the page draws is a box like any other.
        "select" if crate::picker::is_drawn_by_page(p, n) => return None,
        "select" => {
            let size = p
                .dom
                .attr(n, &local_name!("size"))
                .and_then(crate::number::integer);
            let several = p.dom.has_attr(n, &local_name!("multiple"));
            Kind::Select(size.map_or(several, |s| s > 1.0))
        }
        "input" => match forms::input_type(&p.dom, n) {
            Type::Submit | Type::Reset | Type::Button => Kind::Button,
            t @ (Type::Checkbox
            | Type::Radio
            | Type::Range
            | Type::Color
            | Type::File
            | Type::Image
            | Type::Hidden) => Kind::Input(t),
            _ => Kind::Field,
        },
        _ => return None,
    })
}

fn round(rect: Rect, r: f32) -> Shape {
    let r = r.min(rect.size[0] / 2.0).min(rect.size[1] / 2.0);
    Shape {
        rect,
        radii: [[r; 2]; 4],
        bends: Default::default(),
    }
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        at: [x, y],
        size: [w.max(0.0), h.max(0.0)],
    }
}
fn middle(r: Rect, w: f32, h: f32) -> Rect {
    rect(
        r.at[0] + (r.size[0] - w) / 2.0,
        r.at[1] + (r.size[1] - h) / 2.0,
        w,
        h,
    )
}

impl Painter<'_, '_> {
    fn fill(&mut self, shape: Shape, color: Color) {
        let brush = Brush::Solid(color);
        self.push(Item::Fill { shape, brush });
    }
    fn edge(&mut self, shape: Shape, width: f32, color: Color) {
        self.push(Item::Border {
            shape,
            widths: [width; 4],
            styles: [LineStyle::Solid; 4],
            colors: [color; 4],
        });
    }
    /// Strokes through points, for arrows and ticks.
    fn drawn(&mut self, at: Rect, frame: [f32; 2], path: &str, color: Color, width: f32) {
        let [r, g, b, a] = color.0;
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{0}\" height=\"{1}\" viewBox=\"0 0 {0} {1}\"><path d=\"{path}\" fill=\"none\" stroke=\"#{r:02x}{g:02x}{b:02x}\" stroke-opacity=\"{2}\" stroke-width=\"{width}\"/></svg>",
            frame[0],
            frame[1],
            f32::from(a) / 255.0
        );
        let svg = self.keep_text(svg);
        self.push(Item::Drawing {
            svg,
            to: at,
            shown: plain(at),
        });
    }

    /// Whether a control looks as it does by itself. One whose edges or ground
    /// a page has styled is a box like any other.
    fn is_plain(&mut self, n: NodeId, kind: Kind) -> bool {
        self.is_plain_one((n, 0), kind)
    }
    fn is_plain_one(&mut self, k: cascade::Key, kind: Kind) -> bool {
        let how = super::skin::get(self.vm, k, P::Appearance);
        let own = matches!(
            kind,
            Kind::Input(Type::Checkbox | Type::Radio | Type::Range)
        );
        // It is not said in the sheet that every page has.
        let names = cascade::names(self.vm, k);
        if names.has(number_of(P::Appearance)) && &*how == "none" {
            return false;
        }
        // A dropdown with menulist-button keeps its arrow over the
        // page's own background and border. Only none hides the arrow.
        if kind == Kind::Select(false) && &*how == "menulist-button" {
            return false;
        }
        if own {
            return true;
        }
        // CSS UI §7.2.1. Include the logical sides of each border as well.
        static STYLED: std::sync::LazyLock<Vec<u16>> = std::sync::LazyLock::new(|| {
            let mut ids = Vec::new();
            for prop in [
                P::BackgroundColor,
                P::BackgroundImage,
                P::BackgroundRepeat,
                P::BackgroundAttachment,
                P::BackgroundPositionX,
                P::BackgroundPositionY,
                P::BackgroundClip,
                P::BackgroundOrigin,
                P::BackgroundSize,
                P::BorderImageSource,
                P::BorderImageSlice,
                P::BorderImageWidth,
                P::BorderImageOutset,
                P::BorderImageRepeat,
                P::BorderTopWidth,
                P::BorderRightWidth,
                P::BorderBottomWidth,
                P::BorderLeftWidth,
                P::BorderTopColor,
                P::BorderRightColor,
                P::BorderBottomColor,
                P::BorderLeftColor,
                P::BorderTopStyle,
                P::BorderRightStyle,
                P::BorderBottomStyle,
                P::BorderLeftStyle,
                P::BorderTopLeft,
                P::BorderTopRight,
                P::BorderBottomRight,
                P::BorderBottomLeft,
            ] {
                ids.extend_from_slice(props::members(number_of(prop)));
            }
            ids.sort_unstable();
            ids.dedup();
            ids
        });
        !cascade::is_authored(self.vm, k, &STYLED)
    }
    /// The ground and edge of a control. False when it is a box like others.
    pub(super) fn control_back(&mut self, id: Id, skin: &Skin) -> bool {
        let (kind, off) = match self.d.source(id) {
            Some(Source::Element(n)) => {
                let Some(kind) = kind(page(self.vm), n) else {
                    return false;
                };
                if !self.is_plain(n, kind) {
                    return false;
                }
                (kind, forms::is_disabled(&page(self.vm).dom, n))
            }
            // A button that scrolls something looks like any other one.
            Some(Source::Part(n, i)) => {
                let Some(off) = markers::is_shut(page(self.vm), n, i) else {
                    return false;
                };
                let k = self.d.key(self.vm, id);
                if !k.is_some_and(|k| self.is_plain_one(k, Kind::Button)) {
                    return false;
                }
                (Kind::Button, off)
            }
            _ => return false,
        };
        let edge = if off { FAINT } else { EDGE };
        let f = self.frame(id);
        let r = f.border;
        let shape = round(r, 2.5);
        match kind {
            Kind::Field | Kind::Select(_) => {
                self.shades(shape, &skin.shadows);
                let ground = match off {
                    true => Color([239, 239, 239, 77]),
                    false => WHITE,
                };
                self.fill(shape, ground);
                self.edge(shape, 1.0, edge);
            }
            Kind::Button | Kind::Input(Type::Color) => {
                self.shades(shape, &skin.shadows);
                self.fill(shape, TRACK);
                self.edge(shape, 1.0, edge);
            }
            // The rest is drawn as a whole with what is in it.
            Kind::Input(Type::Checkbox | Type::Radio | Type::Range)
            | Kind::Progress
            | Kind::Meter => {}
            Kind::Input(_) => return false,
        }
        true
    }
    fn shades(&mut self, shape: Shape, all: &[Shadow]) {
        for s in all.iter().rev().filter(|s| !s.inset) {
            self.push(Item::Shadow {
                shape,
                offset: s.offset,
                blur: s.blur,
                spread: s.spread,
                color: s.color,
                inset: false,
            });
        }
    }

    /// What is in a control. One that lies along vertical lines is drawn as if
    /// it were level, and turned a quarter.
    pub(super) fn control(&mut self, id: Id, n: NodeId, skin: &Skin, f: &Frame) {
        let Some(kind) = kind(page(self.vm), n) else {
            return;
        };
        let look = self.d.look(id);
        let (mode, upward) = (look.mode, look.font.turned() == Turned::Upward);
        let has_no_way = matches!(
            kind,
            Kind::Input(Type::Checkbox | Type::Radio | Type::Color | Type::Image)
        );
        if !mode.vertical || has_no_way {
            return self.level_control(id, n, kind, skin, f);
        }
        let ([x, y], [w, h]) = (f.border.at, f.border.size);
        let (matrix, sides) = match upward {
            true => ([0.0, -1.0, 1.0, 0.0, x, y + h], [3, 0, 1, 2]),
            false => ([0.0, 1.0, -1.0, 0.0, x + w, y], [1, 2, 3, 0]),
        };
        let level = Frame {
            border: rect(0.0, 0.0, h, w),
            widths: sides.map(|i| f.widths[i]),
            padding: sides.map(|i| f.padding[i]),
            open: sides.map(|i| f.open[i]),
        };
        self.push(Item::layer(Layer {
            matrix: Some(matrix),
            ..Layer::default()
        }));
        self.level_control(id, n, kind, skin, &level);
        self.push(Item::Pop);
    }
    fn level_control(&mut self, id: Id, n: NodeId, kind: Kind, skin: &Skin, f: &Frame) {
        let plain_one = self.is_plain(n, kind);
        let off = forms::is_disabled(&page(self.vm).dom, n);
        match kind {
            Kind::Field => self.field(id, n, skin, f, off),
            Kind::Select(false) => self.select(id, n, skin, f),
            Kind::Select(true) => self.list(id, n, skin, f),
            Kind::Input(t @ (Type::Checkbox | Type::Radio)) if plain_one => {
                self.tick(n, t, f.border, off);
            }
            Kind::Input(Type::Range) if plain_one => self.range(n, f, off),
            Kind::Input(Type::Color) => {
                let v = forms::value_of(page(self.vm), n).to_str().to_string();
                let c = super::read::color(&v).unwrap_or(Color([0, 0, 0, 255]));
                let r = f.area(Area::Content);
                let r = rect(
                    r.at[0] + 1.0,
                    r.at[1] + 2.0,
                    r.size[0] - 2.0,
                    r.size[1] - 4.0,
                );
                self.fill(plain(r), c);
                self.edge(plain(r), 1.0, EDGE);
            }
            Kind::Input(Type::File) => self.file(id, n, skin, f),
            Kind::Progress | Kind::Meter if plain_one => self.gauge(n, kind, f.border),
            Kind::Progress | Kind::Meter => self.styled_gauge(n, kind, skin, f),
            Kind::Input(Type::Range) => self.styled_range(n, f),
            _ => {}
        }
    }

    /// The bar of a sound: a sign that says whether it is heard, and beside it
    /// what it is or how far it has come.
    pub(super) fn player(&mut self, id: Id, n: NodeId, r: Rect) {
        let Some(bar) = crate::media::bar(self.vm, n) else {
            return;
        };
        self.keep_whole(r);
        self.fill(round(r, 27.0), BAR);
        let sign = rect(
            r.at[0] + 16.0,
            r.at[1] + (r.size[1] - 24.0) / 2.0,
            24.0,
            24.0,
        );
        if bar.is_on {
            // Nothing stands for pausing here, as a tap leads to the player.
            for (i, high) in [10.0, 18.0, 13.0].into_iter().enumerate() {
                let x = sign.at[0] + 3.0 + 7.0 * i as f32;
                let line = rect(x, sign.at[1] + 21.0 - high, 4.0, high);
                self.fill(plain(line), INK);
            }
        } else {
            let ink = INK.0.map(|c| format!("{c:02x}"));
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\"><path d=\"M7 4v16l13-8z\" fill=\"#{}\"/></svg>",
                ink[..3].concat()
            );
            let svg = self.keep_text(svg);
            self.push(Item::Drawing {
                svg,
                to: sign,
                shown: plain(sign),
            });
        }
        let left = sign.at[0] + 36.0;
        let room = rect(left, r.at[1], r.at[0] + r.size[0] - 20.0 - left, r.size[1]);
        if room.size[0] > 20.0 {
            let words = self.shortened(id, &bar.words, room.size[0]);
            self.written(id, &words, room, INK, 0.0);
        }
    }

    // ---- Text ----

    fn font(&self, id: Id) -> Rc<Font> {
        self.d.look(id).font.clone()
    }
    /// How high a line is, and where in it its letters stand.
    fn line_of(&self, id: Id) -> (f32, f32) {
        let look = self.d.look(id);
        let m = self.fonts.metrics(&look.font);
        let line = kobo_flow::text::line_height(self.fonts, look);
        (line, (line - m.ascent - m.descent) / 2.0 + m.ascent)
    }
    /// As much of a line as there is room for, with dots where it breaks off.
    fn shortened(&self, id: Id, text: &str, room: f32) -> String {
        let font = self.font(id);
        if self.fonts.width(&font, text) <= room {
            return text.to_owned();
        }
        // More than this fits into no bar, and each try measures it all.
        let mut kept: String = text.chars().take(120).collect();
        while kept.pop().is_some() {
            let cut = format!("{}\u{2026}", kept.trim_end());
            if self.fonts.width(&font, &cut) <= room {
                return cut;
            }
        }
        String::new()
    }
    /// One line in the middle of a room, cut off at its edges.
    fn written(&mut self, id: Id, text: &str, room: Rect, color: Color, align: f32) {
        let font = self.font(id);
        self.written_in(id, &font, text, room, color, align);
    }
    /// The same for one that is too long and says what stands for the rest.
    /// False if nothing was written.
    fn written_short(&mut self, id: Id, text: &str, room: Rect, color: Color) -> bool {
        let Some(ends) = self.line_ends(id) else {
            return false;
        };
        let font = self.font(id);
        let (line, base) = self.line_of(id);
        let y = room.at[1] + (room.size[1] - line) / 2.0 + base;
        let back = self.d.look(id).mode.reversed;
        self.short_at(
            &font,
            text,
            [room.at[0], y],
            room.size[0],
            color,
            &ends,
            back,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn short_at(
        &mut self,
        font: &Font,
        text: &str,
        [x, y]: [f32; 2],
        room: f32,
        color: Color,
        ends: &[Option<Rc<str>>; 2],
        back: bool,
    ) -> bool {
        let Some((shown, at, mark, end)) = short_line(self.fonts, font, text, room, ends, back)
        else {
            return false;
        };
        let shown = text.get(shown).unwrap_or("");
        let runs = self
            .fonts
            .runs_along(font, shown, [x + at, y], color, Some(back));
        self.text_items(runs);
        let runs = self
            .fonts
            .runs_along(font, &mark, [x + end, y], color, None);
        self.text_items(runs);
        true
    }
    fn written_in(
        &mut self,
        id: Id,
        font: &Font,
        text: &str,
        room: Rect,
        color: Color,
        align: f32,
    ) {
        let (line, base) = self.line_of(id);
        let base = base + (font.size - self.d.look(id).font.size) * 0.35;
        let y = room.at[1] + (room.size[1] - line) / 2.0 + base;
        let width = self.fonts.width(font, text);
        let x = room.at[0] + ((room.size[0] - width) * align).max(0.0);
        let wide = width > room.size[0] + 0.5;
        if wide {
            self.push(Item::layer(Layer {
                clip: Some(plain(rect(
                    room.at[0],
                    room.at[1] - line,
                    room.size[0],
                    room.size[1] + 2.0 * line,
                ))),
                ..Layer::default()
            }));
        }
        let look = self.d.look(id);
        // Each line may go its own way.
        let way = (look.bidi != kobo_flow::style::Bidi::Plaintext).then_some(look.mode.reversed);
        let mut runs = self.fonts.runs_along(font, text, [x, y], color, way);
        if let Some(l) = self.lights.typed.take() {
            let at = rect(x, y - base, 0.0, line);
            runs = self.shine_typed(&l, font, text, 0, at, color, runs);
        }
        self.text_items(runs);
        if wide {
            self.push(Item::Pop);
        }
    }
    fn field(&mut self, id: Id, n: NodeId, skin: &Skin, f: &Frame, off: bool) {
        let p = page(self.vm);
        let area = p.dom.is_html(n, &local_name!("textarea"));
        let ty = if area {
            Type::Text
        } else {
            forms::input_type(&p.dom, n)
        };
        let (text, _, end) = crate::field::content(p, n);
        let value = text.to_str();
        let room = f.area(Area::Content);
        let look = self.d.look(id);
        let align = crate::boxes::typed::share_before(look.align, look.mode.reversed);
        let color = match off {
            true if self.is_plain(n, Kind::Field) => Color([84, 84, 84, 255]),
            _ => skin.color,
        };
        if ty.is_temporal() {
            return self.date(id, ty, &value, room, color);
        }
        let hidden =
            ty == Type::Password || &*super::skin::get(self.vm, (n, 0), P::TextSecurity) != "none";
        let shown = match hidden {
            true => "\u{2022}".repeat(value.chars().count()),
            _ => value.clone(),
        };
        let focused = self.is_focused(n);
        let caret = focused.then(|| {
            let before = text.slice(0, (end as usize).min(text.len())).to_str();
            match hidden {
                true => "\u{2022}".repeat(before.chars().count()),
                _ => before,
            }
        });
        let is_empty = shown.is_empty();
        let (text, color) = match is_empty {
            false => (shown, color),
            true => {
                let name = LocalName::from("placeholder");
                let t = page(self.vm)
                    .dom
                    .attr(n, &name)
                    .map(|t| t.to_str().to_string());
                (t.unwrap_or_default(), self.hint_color(n))
            }
        };
        if is_empty && !text.is_empty() {
            self.hint_ground(id, n, room, area);
        }
        let lit = match is_empty || hidden {
            true => None,
            false => self.lit_field(id, n),
        };
        self.lights.typed = lit;
        if !area {
            let text = text.replace(['\n', '\r'], " ");
            // The place that is typed at is always to be seen.
            let mut room = room;
            let scrolled = self.d.scrolled(n)[0];
            if caret.is_some() || scrolled > 0.0 {
                let font = self.font(id);
                let far = caret.as_ref().map(|c| self.fonts.width(&font, c));
                let whole = self.fonts.width(&font, &text);
                let slack = room.size[0] - 1.0;
                let shift = crate::boxes::query::typed::moved_by(scrolled, far, room.size[0]);
                if let Some(far) = far {
                    let x = room.at[0] + ((slack - whole) * align).max(0.0) + far - shift;
                    let (line, _) = self.line_of(id);
                    let y = room.at[1] + (room.size[1] - line) / 2.0;
                    self.caret(n, rect(x, y, 1.0, line), skin.color);
                }
                if shift > 0.0 {
                    self.push(Item::layer(Layer {
                        clip: Some(plain(room)),
                        ..Layer::default()
                    }));
                    room.at[0] -= shift;
                    room.size[0] = whole + 1.0;
                    self.written(id, &text, room, color, 0.0);
                    self.push(Item::Pop);
                    return;
                }
            }
            if caret.is_some() || !self.written_short(id, &text, room, color) {
                self.written(id, &text, room, color, align);
            }
            return;
        }
        self.area(
            id,
            n,
            &text,
            caret.as_deref(),
            (room, f.area(Area::Padding)),
            color,
            skin.color,
        );
        self.corner(n, f);
    }
    /// The line at the place that is typed at, unless whoever shows the page
    /// draws its own. Where that place is stays known either way: a field is
    /// moved along to keep it in view.
    fn caret(&mut self, n: NodeId, at: Rect, usual: Color) {
        if page(self.vm).options.carets {
            let ink = self.caret_color(n, usual);
            self.fill(plain(at), ink);
        }
    }
    fn caret_color(&mut self, n: NodeId, usual: Color) -> Color {
        let t = cascade::named(self.vm, (n, 0), "caret-color");
        super::read::color(&t).unwrap_or(usual)
    }
    /// The mark in the corner of a field that says it can be made larger.
    fn corner(&mut self, n: NodeId, f: &Frame) {
        let k = (n, 0);
        let set = cascade::names(self.vm, k).has(props::id("resize"));
        if set && &*cascade::named(self.vm, k, "resize") == "none" {
            return;
        }
        let r = f.area(Area::Padding);
        if r.size.iter().any(|x| *x < 16.0) {
            return;
        }
        let [x, y] = [0, 1].map(|i| r.at[i] + r.size[i] - 12.0);
        let at = rect(x, y, 10.0, 10.0);
        self.drawn(at, [10.0; 2], "M1 9 L9 1 M5.5 9 L9 5.5", EDGE, 1.0);
    }
    /// What the words that stand in an empty field are written on.
    fn hint_ground(&mut self, id: Id, n: NodeId, room: Rect, area: bool) {
        let grounds = [P::BackgroundColor, P::BackgroundImage].map(number_of);
        if !cascade::was_named(&grounds) {
            return;
        }
        let Some(k) = cascade::styled_part(self.vm, n, "placeholder") else {
            return;
        };
        let has = cascade::names(self.vm, k);
        if grounds.iter().any(|g| has.has(*g)) {
            let (line, _) = self.line_of(id);
            let mut r = middle(room, room.size[0], line);
            if area {
                r.at[1] = room.at[1];
            }
            self.piece(k, r);
        }
    }
    fn hint_color(&mut self, n: NodeId) -> Color {
        let Some(k) = cascade::styled_part(self.vm, n, "placeholder") else {
            return HINT;
        };
        if !cascade::names(self.vm, k).has(number_of(P::Color)) {
            return HINT;
        }
        let s = super::skin::skin(self.vm, k);
        let [r, g, b, a] = s.color.0;
        let seen = s.effects.as_ref().map_or(1.0, |e| e.opacity);
        Color([r, g, b, (f32::from(a) * seen) as u8])
    }
    #[allow(clippy::too_many_arguments)]
    fn area(
        &mut self,
        id: Id,
        n: NodeId,
        text: &str,
        caret: Option<&str>,
        (room, inner): (Rect, Rect),
        color: Color,
        ink: Color,
    ) {
        let font = self.font(id);
        let (line, base) = self.line_of(id);
        let [along, down] = self.d.scrolled(n);
        self.push(Item::layer(Layer {
            clip: Some(plain(inner)),
            ..Layer::default()
        }));
        let look = self.d.look(id);
        let (wraps, is_back) = (look.space.wrap, look.mode.reversed);
        // Each line may go its own way.
        let way = (look.bidi != kobo_flow::style::Bidi::Plaintext).then_some(is_back);
        let lit = self.lights.typed.take();
        let lines = match wraps {
            true => self.wrapped(&font, text, room.size[0]),
            false => self.wrapped(&font, text, f32::INFINITY),
        };
        // While somebody writes, or has moved it, all of a line is there.
        let ends = match caret.is_none() && lit.is_none() && along == 0.0 {
            true => self.line_ends(id).filter(|_| !is_back),
            false => None,
        };
        let left = room.at[0] - along;
        let mut y = room.at[1] - down;
        let mut at = None;
        for (from, to) in &lines {
            if y > inner.at[1] + inner.size[1] {
                break;
            }
            let free = room.size[0] - self.fonts.width(&font, &text[*from..*to]);
            let start = left + typed::start(look, free);
            if let Some(c) = caret.filter(|c| c.len() >= *from && c.len() <= *to) {
                let x = start + self.fonts.width(&font, &c[*from..]);
                at = Some([x, y]);
            }
            if y + line > inner.at[1] {
                let text = &text[*from..*to];
                let is_short = ends.as_ref().is_some_and(|e| {
                    let at = [start, y + base];
                    self.short_at(&font, text, at, room.size[0], color, e, false)
                });
                if !is_short {
                    let at = [start, y + base];
                    let mut runs = self.fonts.runs_along(&font, text, at, color, way);
                    if let Some(l) = &lit {
                        let at = rect(start, y, 0.0, line);
                        runs = self.shine_typed(l, &font, text, *from, at, color, runs);
                    }
                    self.text_items(runs);
                }
            }
            y += line;
        }
        if caret.is_some() && lines.is_empty() {
            at = Some([left + typed::start(look, room.size[0]), room.at[1]]);
        }
        if let Some([x, y]) = at {
            self.caret(n, rect(x, y, 1.0, line), ink);
        }
        self.push(Item::Pop);
    }
    /// The lines of a text that keeps its spaces and breaks.
    pub(super) fn wrapped(&self, font: &Font, text: &str, room: f32) -> Vec<(usize, usize)> {
        typed::wrapped(self.fonts, font, text, room)
    }

    // ---- Choices ----

    fn select(&mut self, id: Id, n: NodeId, skin: &Skin, f: &Frame) {
        let p = page(self.vm);
        let chosen = crate::choice::chosen(p, n).first().copied();
        let text = chosen.map(|o| {
            crate::choice::label_of(&p.dom, o)
                .to_str()
                .trim()
                .to_string()
        });
        let k = (n, 0);
        let case = crate::cased::of_control(self.vm, n);
        let bare = is_bare(self.vm, k);
        let mut room = f.area(Area::Content);
        let color = skin.color;
        let edge = f.area(Area::Padding);
        let back = self.d.look(id).mode.reversed;
        if !bare {
            room.size[0] -= 4.0;
            if !back {
                room.at[0] += 4.0;
            }
            let mark = rect(0.0, 0.0, 10.0, 6.0);
            let x = match back {
                true => edge.at[0] + 1.0,
                false => edge.at[0] + edge.size[0] - 11.0,
            };
            let to = rect(
                x,
                edge.at[1] + (edge.size[1] - 6.0) / 2.0,
                mark.size[0],
                mark.size[1],
            );
            self.drawn(to, mark.size, "M1 1 L5 5 L9 1", color, 1.2);
            // The text ends before the arrow.
            let end = if back {
                edge.at[0] + edge.size[0]
            } else {
                x - 2.0
            };
            room.size[0] = room.size[0].min(end - room.at[0]).max(0.0);
        }
        if let Some(t) = text {
            let t = case.of(&t);
            self.written(id, &t, room, color, if back { 1.0 } else { 0.0 });
        }
    }
    fn list(&mut self, id: Id, n: NodeId, skin: &Skin, f: &Frame) {
        let m = self.d.metrics(id);
        let line = m.ascent.round() + m.descent.round() + 2.0;
        let hidden = crate::listed::hidden(self.vm, n);
        let rows = crate::listed::rows(&page(self.vm).dom, n, line, &hidden);
        crate::listed::measured(page(self.vm), n, line, hidden);
        let case = crate::cased::of_control(self.vm, n);
        let room = f.area(Area::Padding);
        self.push(Item::layer(Layer {
            clip: Some(plain(room)),
            ..Layer::default()
        }));
        let from = room.at[1] - self.d.scrolled(n)[1];
        for row in rows {
            let y = from + row.top;
            if y > room.at[1] + room.size[1] {
                break;
            }
            if y + row.size < room.at[1] {
                continue;
            }
            let p = page(self.vm);
            let on = row.what == What::Option && crate::choice::is_selected(p, row.node);
            let text = crate::listed::text(&p.dom, &row);
            let r = rect(room.at[0], y, room.size[0], row.size);
            if row.what == What::Rule {
                let y = (y + row.size / 2.0).floor();
                self.fill(plain(rect(r.at[0] + 2.0, y, r.size[0] - 4.0, 1.0)), EDGE);
                continue;
            }
            if on {
                self.fill(plain(r), CHOSEN);
            }
            let left = 2.0 + if row.within { INDENT } else { 0.0 };
            let r = rect(r.at[0] + left, r.at[1], r.size[0] - left - 2.0, r.size[1]);
            self.written(id, &case.of(&text), r, skin.color, 0.0);
        }
        self.push(Item::Pop);
    }
    /// The color of what is chosen or full in a control, and one that can be
    /// told from it for what is drawn on that.
    fn accent(&mut self, n: NodeId) -> (Color, Color) {
        use crate::css::color::{Around, Color as Said};
        let Some(own) = crate::css::accent::of(self.vm, (n, 0)) else {
            return (FULL, WHITE);
        };
        let other = Said::Contrast(Box::new(Said::Known(own))).resolve(&Around::NOBODY);
        let other = other.and_then(|c| super::read::color(&c.write()));
        match super::read::color(&own.write()) {
            Some(own) => (own, other.unwrap_or(WHITE)),
            None => (FULL, WHITE),
        }
    }
    fn tick(&mut self, n: NodeId, t: Type, r: Rect, off: bool) {
        let on = forms::is_checked(page(self.vm), n);
        let side = r.size[0].min(r.size[1]);
        let r = middle(r, side, side);
        let faint = |c: Color| match off {
            true => FAINT,
            false => c,
        };
        let (full, ink) = match on {
            true => self.accent(n),
            false => (FULL, WHITE),
        };
        if t == Type::Radio {
            self.fill(round(r, side), WHITE);
            self.edge(round(r, side), 1.0, faint(if on { full } else { EDGE }));
            if on {
                let dot = middle(r, side * 0.62, side * 0.62);
                self.fill(round(dot, side), faint(full));
            }
            return;
        }
        let shape = round(r, 2.0 * side / 13.0);
        if on {
            self.fill(shape, faint(full));
            let ink = if off { WHITE } else { ink };
            self.drawn(r, [13.0; 2], "M2.7 6.8 L5.3 9.4 L10.2 3.6", ink, 2.0);
        } else {
            let ground = match off {
                true => Color([239, 239, 239, 77]),
                false => WHITE,
            };
            self.fill(shape, ground);
            self.edge(shape, 1.0, faint(EDGE));
        }
    }
    /// The key of a part of a control that pages can style by this name, if one
    /// does.
    fn part(&mut self, n: NodeId, name: &str) -> Option<(NodeId, u16)> {
        let name = format!("-webkit-{name}");
        let which = PseudoElement {
            name: name.as_str().into(),
            arg: None,
        };
        let k = (n, cascade::pseudo(self.vm, &Rc::new(which)));
        let set = cascade::names(self.vm, k);
        let styled = [
            P::BackgroundColor,
            P::BackgroundImage,
            P::Appearance,
            P::Width,
            P::Height,
        ];
        styled.iter().any(|p| set.has(number_of(*p))).then_some(k)
    }
    /// Such a part as a box of this size.
    fn piece(&mut self, k: (NodeId, u16), border: Rect) {
        let skin = super::skin::skin(self.vm, k);
        const WIDTHS: [P; 4] = [
            P::BorderTopWidth,
            P::BorderRightWidth,
            P::BorderBottomWidth,
            P::BorderLeftWidth,
        ];
        let f = Frame {
            border,
            widths: WIDTHS.map(|p| self.length(k, p).unwrap_or(0.0)),
            ..Frame::default()
        };
        let sink = &mut self.sinks[self.on];
        boxes::paint(sink, &skin, &f, None, &mut By(self.vm, Some(k)));
    }
    fn length(&mut self, k: (NodeId, u16), p: P) -> Option<f32> {
        let t = super::skin::get(self.vm, k, p);
        compute::pixels(&t).map(|x| x as f32)
    }
    /// How full a gauge is whose looks are the page's own.
    fn styled_gauge(&mut self, n: NodeId, kind: Kind, skin: &Skin, f: &Frame) {
        let (part, good) = self.reading(n, kind);
        let r = f.area(Area::Content);
        self.push(Item::layer(Layer {
            clip: Some(f.shape(skin, Area::Padding)),
            ..Layer::default()
        }));
        let (bar, done) = match (kind, good) {
            (Kind::Progress, _) => ("progress-bar", "progress-value"),
            (_, 0) => ("meter-bar", "meter-optimum-value"),
            (_, 1) => ("meter-bar", "meter-suboptimum-value"),
            _ => ("meter-bar", "meter-even-less-good-value"),
        };
        match self.part(n, bar) {
            Some(k) => self.piece(k, r),
            None => self.fill(plain(r), Color([128, 128, 128, 255])),
        }
        let full = rect(r.at[0], r.at[1], r.size[0] * part.unwrap_or(0.0), r.size[1]);
        if full.size[0] > 0.0 {
            match self.part(n, done) {
                Some(k) => self.piece(k, full),
                None => self.fill(plain(full), Color([0, 128, 0, 255])),
            }
        }
        self.push(Item::Pop);
    }
    fn styled_range(&mut self, n: NodeId, f: &Frame) {
        let part = self.reach(n);
        let r = f.area(Area::Content);
        if let Some(k) = self.part(n, "slider-runnable-track") {
            let h = self.length(k, P::Height).unwrap_or(r.size[1]);
            self.piece(k, middle(r, r.size[0], h));
        }
        let thumb = self.part(n, "slider-thumb");
        let mut size = [16.0; 2];
        if let Some(k) = thumb {
            for (s, p) in size.iter_mut().zip([P::Width, P::Height]) {
                *s = self.length(k, p).unwrap_or(*s);
            }
        }
        let knob = rect(
            r.at[0] + part * (r.size[0] - size[0]),
            r.at[1] + (r.size[1] - size[1]) / 2.0,
            size[0],
            size[1],
        );
        match thumb {
            Some(k) => self.piece(k, knob),
            None => {
                let (full, _) = self.accent(n);
                self.fill(round(knob, 8.0), full);
            }
        }
    }
    /// How far along a slider stands.
    fn reach(&mut self, n: NodeId) -> f32 {
        let p = page(self.vm);
        let v = forms::value_of(p, n);
        let limit = |name: &str, usual: f64| {
            let a = p.dom.attr(n, &LocalName::from(name));
            a.and_then(crate::number::valid_real).unwrap_or(usual)
        };
        let (least, most) = (limit("min", 0.0), limit("max", 100.0));
        let v = crate::number::valid_real(&v).unwrap_or(least);
        match most > least {
            true => ((v - least) / (most - least)).clamp(0.0, 1.0) as f32,
            false => 0.0,
        }
    }
    /// Where the values stand along a slider that its page suggests for it.
    fn marks(&mut self, n: NodeId) -> Vec<f32> {
        let p = page(self.vm);
        let Some(list) = forms::list_of(&p.dom, n) else {
            return Vec::new();
        };
        let limits = forms::Limits::of(&p.dom, n, Type::Range);
        let (least, most) = (limits.min.unwrap_or(0.0), limits.max.unwrap_or(100.0));
        if most <= least {
            return Vec::new();
        }
        let options = p.dom.descendants(list);
        // Only those that somebody can choose, and that it can stand at.
        let options = options.filter(|&o| {
            p.dom.is_html(o, &local_name!("option")) && !p.dom.has_attr(o, &local_name!("disabled"))
        });
        // More than these run into each other.
        let values = options.take(500).filter_map(|o| {
            let v = crate::choice::value_of(&p.dom, o);
            let v = crate::number::valid_real(&v)?;
            ((least..=most).contains(&v) && !limits.is_off(v)).then_some(v)
        });
        values
            .map(|v| ((v - least) / (most - least)) as f32)
            .collect()
    }
    fn range(&mut self, n: NodeId, f: &Frame, off: bool) {
        let part = self.reach(n);
        let r = f.area(Area::Content);
        let track = rect(r.at[0], r.at[1] + (r.size[1] - 8.0) / 2.0, r.size[0], 8.0);
        let full = if off {
            Color([203, 203, 203, 255])
        } else {
            self.accent(n).0
        };
        self.fill(round(track, 4.0), TRACK);
        self.edge(round(track, 4.0), 1.0, TRACK_EDGE);
        for at in self.marks(n) {
            let x = (r.at[0] + 8.0 + at * (r.size[0] - 16.0)).round();
            self.fill(plain(rect(x, track.at[1] + 10.0, 1.0, 5.0)), EDGE);
        }
        let x = r.at[0] + part * (r.size[0] - 16.0);
        let done = rect(track.at[0], track.at[1], x + 8.0 - r.at[0], 8.0);
        self.fill(round(done, 4.0), full);
        let knob = rect(x, r.at[1] + (r.size[1] - 16.0) / 2.0, 16.0, 16.0);
        self.fill(round(knob, 8.0), full);
    }
    /// How full a gauge is, if that is known, and how good that is: 0 for the
    /// best, 2 for the worst.
    fn reading(&mut self, n: NodeId, kind: Kind) -> (Option<f32>, u8) {
        let p = page(self.vm);
        let number = |name: &str| {
            let a = p.dom.attr(n, &LocalName::from(name));
            a.and_then(crate::number::real)
        };
        let least = if kind == Kind::Meter {
            number("min").unwrap_or(0.0)
        } else {
            0.0
        };
        let most = number("max").filter(|m| *m > least).unwrap_or(least + 1.0);
        let value = number("value");
        let part = value.map(|v| ((v - least) / (most - least)).clamp(0.0, 1.0) as f32);
        let low = number("low").unwrap_or(least).max(least).min(most);
        let high = number("high").unwrap_or(most).max(low).min(most);
        let best = number("optimum").unwrap_or((least + most) / 2.0);
        let v = value.unwrap_or(least);
        let region = |x: f64| u8::from(x >= low) + u8::from(x > high);
        // In the middle one, both others are as good as each other.
        (part, region(v).abs_diff(region(best)))
    }
    fn gauge(&mut self, n: NodeId, kind: Kind, r: Rect) {
        let (part, _) = self.reading(n, kind);
        let bar = middle(r, r.size[0], 8.0f32.min(r.size[1]));
        self.fill(round(bar, 4.0), TRACK);
        let tint = if kind == Kind::Meter {
            Color([16, 124, 16, 255])
        } else {
            self.accent(n).0
        };
        let done = match part {
            Some(p) => rect(bar.at[0], bar.at[1], bar.size[0] * p, bar.size[1]),
            // Nobody knows how far it is.
            None if kind == Kind::Progress => {
                rect(bar.at[0] + 2.0, bar.at[1], bar.size[0] / 5.0, bar.size[1])
            }
            None => rect(0.0, 0.0, 0.0, 0.0),
        };
        if done.size[0] > 0.0 {
            self.push(Item::layer(Layer {
                clip: Some(round(bar, 4.0)),
                ..Layer::default()
            }));
            self.fill(plain(done), tint);
            self.push(Item::Pop);
        }
        self.edge(round(bar, 4.0), 1.0, TRACK_EDGE);
    }
    fn file(&mut self, id: Id, n: NodeId, skin: &Skin, f: &Frame) {
        let font = self.font(id);
        let room = f.area(Area::Content);
        let (line, _) = self.line_of(id);
        let b = file_button(self.vm, self.fonts, n, &font, line);
        let [_, right, _, left] = b.around;
        let high = b.around[0] + b.size[1] + b.around[2];
        let button = rect(
            room.at[0] + left,
            room.at[1] + (room.size[1] - high) / 2.0 + b.around[0],
            b.size[0],
            b.size[1],
        );
        let mut color = Color([0, 0, 0, 255]);
        if let Some(k) = b.key {
            let skin = super::skin::skin(self.vm, k);
            if cascade::names(self.vm, k).has(number_of(P::Color)) {
                color = skin.color;
            }
            if b.is_styled {
                let f = Frame {
                    border: button,
                    widths: b.widths,
                    ..Frame::default()
                };
                let sink = &mut self.sinks[self.on];
                boxes::paint(sink, &skin, &f, None, &mut By(self.vm, b.key));
            }
        }
        if !b.is_styled {
            self.fill(round(button, 2.5), TRACK);
            self.edge(round(button, 2.5), 1.0, EDGE);
        }
        self.written_in(id, &b.font, b.label, button, color, 0.5);
        let width = left + b.size[0] + right;
        let name = forms::shown(self.vm, n)
            .value
            .map(|t| t.to_str().to_string());
        let name = name.unwrap_or_default();
        // Pages are not told where on the reader it is.
        let name = name.rsplit(['\\', '/']).next().unwrap_or("").to_string();
        let name = if name.is_empty() {
            "No file chosen".into()
        } else {
            name
        };
        let rest = rect(
            room.at[0] + width,
            room.at[1],
            room.size[0] - width,
            room.size[1],
        );
        self.written(id, &name, rest, skin.color, 0.0);
    }
    fn date(&mut self, id: Id, ty: Type, value: &str, room: Rect, color: Color) {
        let digits: Vec<&str> = value.split(['-', 'T', ':', ' ']).collect();
        let day = |y: &str, m: &str, d: &str| format!("{d}/{m}/{y}");
        let clock = |h: &str, m: &str| {
            let n: u32 = h.parse().unwrap_or(0);
            let (n, half) = ((n + 11) % 12 + 1, if n < 12 { "AM" } else { "PM" });
            format!("{n:02}:{m} {half}")
        };
        let text = match (ty, &digits[..]) {
            (Type::Date, [y, m, d]) => day(y, m, d),
            (Type::Date, _) => "dd/mm/yyyy".into(),
            (Type::Time, [h, m, ..]) => clock(h, m),
            (Type::Time, _) => "--:-- --".into(),
            (Type::DateTime, [y, mo, d, h, m, ..]) => format!("{}, {}", day(y, mo, d), clock(h, m)),
            (Type::DateTime, _) => "dd/mm/yyyy, --:-- --".into(),
            (Type::Month, [y, m]) => {
                let names = [
                    "January",
                    "February",
                    "March",
                    "April",
                    "May",
                    "June",
                    "July",
                    "August",
                    "September",
                    "October",
                    "November",
                    "December",
                ];
                let m: usize = m.parse().unwrap_or(1);
                format!("{} {y}", names[(m.max(1) - 1).min(11)])
            }
            (Type::Month, _) => "--------- ----".into(),
            (Type::Week, [y, w]) => format!("Week {}, {y}", w.trim_start_matches('W')),
            _ => "Week --, ----".into(),
        };
        let mark = rect(
            room.at[0] + room.size[0] - 17.0,
            room.at[1] + (room.size[1] - 14.0) / 2.0,
            14.0,
            14.0,
        );
        let room = rect(room.at[0], room.at[1], room.size[0] - 20.0, room.size[1]);
        self.written(id, &text, room, color, 0.0);
        let path = match ty {
            Type::Time => "M7 1.7 A5.3 5.3 0 1 0 7.01 1.7 M7 3.8 V7.3 L9.4 8.7",
            _ => "M2 3.3 H12 V12.3 H2 Z M2 4.3 H12 M4.3 1.2 V3.3 M9.7 1.2 V3.3",
        };
        self.drawn(mark, [14.0; 2], path, color, 1.3);
    }
}

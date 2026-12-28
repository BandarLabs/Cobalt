//! What stands for a film. None is ever played, so a page shows the picture
//! that goes with one and a button over it, as if it had not been started.
//!
//! That is for `video`, and for the players that other sites put into a frame:
//! their page is made here, with a link to the film, in place of a player that
//! would load for long to say that it cannot play.

use crate::page::page;
use crate::url::Url;
use kobo_dom::{local_name, Dom, LocalName, NodeId};
use kobo_js::Vm;
use kobo_paint::scene::{Brush, Color, Item, Rect};
use std::collections::BTreeMap;

/// Behind a film without a picture.
pub const DARK: Color = Color([0x22, 0x22, 0x22, 255]);
/// The button, 64 wide and high. It has a light rim, as pictures may be as dark
/// as it is.
pub const BUTTON: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\" \
     viewBox=\"0 0 64 64\"><circle cx=\"32\" cy=\"32\" r=\"30\" fill=\"#222\" stroke=\"#fff\" \
     stroke-width=\"3\"/><path d=\"M25 19v26l22-13z\" fill=\"#fff\"/></svg>";

/// How large the button is on a film of this size, if there is room for one.
pub fn button_on([w, h]: [f32; 2]) -> Option<f32> {
    let size = (w.min(h) * 0.6).min(64.0);
    (size >= 20.0).then_some(size)
}
/// Whether a film waits for somebody to start it. Those that go on for ever by
/// themselves without a sound are ornaments.
pub fn waits(dom: &Dom, n: NodeId) -> bool {
    let has = |a: &str| dom.has_attr(n, &LocalName::from(a));
    dom.is_html(n, &local_name!("video"))
        && (has("controls") || !(has("autoplay") || has("muted") && has("loop")))
}

// ---- The picture that a page names for its film ----

/// The first film of a document that waits and has no picture of its own, with
/// the one that the page names for whoever links to it.
pub fn named(vm: &mut Vm, doc: NodeId) -> Option<(NodeId, String)> {
    let dom = &page(vm).dom;
    let is_bare = |n: &NodeId| waits(dom, *n) && !dom.has_attr(*n, &LocalName::from("poster"));
    let film = dom.descendants(doc).find(is_bare)?;
    let address = in_head(dom, doc).or_else(|| in_data(dom, doc))?;
    let base = crate::document::base_url(vm, doc);
    let address = crate::url::resolve(&base, &address)?;
    address.starts_with("http").then_some((film, address))
}
/// What the head says for pages that show a link to this one, if this one is
/// about a film.
fn in_head(dom: &Dom, doc: NodeId) -> Option<String> {
    let (mut is_film, mut picture) = (false, None);
    for n in dom.descendants(doc) {
        if !dom.is_html(n, &local_name!("meta")) {
            continue;
        }
        let of = |a: &str| {
            dom.attr(n, &LocalName::from(a))
                .map(|t| t.to_str().to_string())
        };
        let Some(content) = of("content") else {
            continue;
        };
        match of("property").as_deref() {
            Some("og:type") => is_film |= content.starts_with("video"),
            Some("og:image") if picture.is_none() => picture = Some(content),
            _ => {}
        }
    }
    picture.filter(|_| is_film)
}
/// The same from what is there for search engines.
fn in_data(dom: &Dom, doc: NodeId) -> Option<String> {
    dom.descendants(doc).find_map(|n| {
        let kind = dom.attr(n, &local_name!("type"))?;
        if !dom.is_html(n, &local_name!("script")) || !kind.eq_ignore_case("application/ld+json") {
            return None;
        }
        thumbnail(&dom.text_of(n).to_str())
    })
}
/// The first address after `thumbnailUrl` in the description of a film.
fn thumbnail(json: &str) -> Option<String> {
    let film = json.split_once("\"VideoObject\"")?.1;
    let rest = film.split_once("\"thumbnailUrl\"")?.1;
    let value = rest.trim_start().strip_prefix(':')?.trim_start();
    // There may be several, for other sizes.
    let value = value.strip_prefix('[').unwrap_or(value).trim_start();
    let (text, _) = value.strip_prefix('"')?.split_once('"')?;
    let text = text
        .replace("\\/", "/")
        .replace("\\u0026", "&")
        .replace("\\u003d", "=");
    (!text.is_empty() && !text.contains('\\')).then_some(text)
}

// ---- Players in frames ----

/// A film that a frame would show a player for.
#[derive(Debug, PartialEq)]
pub struct Embedded {
    /// Where it is shown by itself.
    page: String,
    picture: Option<String>,
}
/// Reads the address of a player.
pub fn embedded(address: &str) -> Option<Embedded> {
    // Most frames show something else.
    if !address.contains("/embed/") && !address.contains("/video/") {
        return None;
    }
    let url = Url::parse(address, None)?;
    let origin = crate::url::origin(address);
    let path = address.split(['?', '#']).next()?;
    let after = |start: &str| path.split_once(start)?.1.split('/').next();
    match origin.strip_prefix("https://")? {
        "www.youtube.com"
        | "youtube.com"
        | "m.youtube.com"
        | "www.youtube-nocookie.com"
        | "youtube-nocookie.com" => {
            let id = after("/embed/")?;
            let is_id = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
            // Lists and what is on just now have a word there.
            let is_word = matches!(id, "videoseries" | "live_stream");
            (id.len() == 11 && id.chars().all(is_id) && !is_word).then(|| Embedded {
                page: format!("https://www.youtube.com/watch?v={id}"),
                picture: Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
            })
        }
        "player.vimeo.com" => {
            let id = after("/video/")?;
            let is_id = !id.is_empty() && id.chars().all(|c| c.is_ascii_digit());
            // One that is not listed is only found with its key.
            let query = url.query.as_deref().unwrap_or_default();
            let key = query.split('&').find_map(|x| x.strip_prefix("h="));
            let key = key.filter(|k| k.chars().all(|c| c.is_ascii_alphanumeric()));
            is_id.then(|| Embedded {
                page: match key {
                    Some(k) => format!("https://vimeo.com/{id}/{k}"),
                    None => format!("https://vimeo.com/{id}"),
                },
                picture: None,
            })
        }
        _ => None,
    }
}
impl Embedded {
    /// The page that is shown in the frame.
    pub fn html(&self) -> String {
        let picture = self.picture.as_ref();
        let picture = picture.map_or(String::new(), |p| format!("<img src=\"{p}\" alt=\"\">"));
        format!(
            "<!DOCTYPE html><style>* {{ margin: 0 }} html, body, a {{ height: 100% }}
             a {{ display: block; position: relative; background: #222 }}
             img {{ display: block; width: 100%; height: 100%; object-fit: cover }}
             svg {{ position: absolute; inset: 0; margin: auto; max-height: 60% }}</style>
             <a href=\"{}\" target=\"_top\" aria-label=\"Video\">{picture}{BUTTON}</a>",
            self.page
        )
    }
}

// ---- Buttons that pages draw themselves ----

/// A button that was painted: the numbers of the items it is made of, and where
/// it and the film are in the layer they are in.
pub struct Painted {
    pub items: Vec<usize>,
    pub button: Rect,
    pub film: Rect,
}
/// Buttons that nothing covers so far, by how far down the page they begin, as
/// a page may show thousands and each of them has only a few things near it.
#[derive(Default)]
struct Open {
    rows: BTreeMap<i64, Vec<(usize, Bounds, Bounds)>>,
    highest: f32,
}
impl Open {
    fn row(y: f32) -> i64 {
        (y / 256.0).floor() as i64
    }
    fn add(&mut self, k: usize, button: Bounds, film: Bounds) {
        self.highest = self.highest.max(button.0[3] - button.0[1]);
        let row = self.rows.entry(Self::row(button.0[1])).or_default();
        row.push((k, button, film));
    }
    /// Takes out those that something covers and tells which they are.
    fn cover(&mut self, at: Bounds, covered: &mut Vec<usize>) {
        let (from, to) = (Self::row(at.0[1] - self.highest), Self::row(at.0[3]));
        if from > to {
            return;
        }
        for (_, row) in self.rows.range_mut(from..=to) {
            row.retain(|(k, button, film)| {
                let covers = at.meets(button) && !at.holds(film);
                if covers {
                    covered.push(*k);
                }
                !covers
            });
        }
    }
}
/// Takes back the buttons under others that pages draw over their films. What
/// covers a whole film is not one.
pub fn give_way(items: &mut [Item], all: &[Painted]) {
    let Some(first) = all.iter().filter_map(|p| p.items.first()).min().copied() else {
        return;
    };
    let last = |k: usize| all[k].items.last().copied();
    let mut order: Vec<usize> = (0..all.len()).filter(|k| last(*k).is_some()).collect();
    order.sort_by_key(|k| last(*k));
    let mut order = order.into_iter().peekable();
    let mut layers: Vec<Layered> = vec![Layered::default()];
    let mut open = Open::default();
    let mut covered: Vec<usize> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let now = layers.last().copied().unwrap_or_default();
        match item {
            Item::Push(l) => layers.push(now.with(l)),
            Item::Pop if layers.len() > 1 => _ = layers.pop(),
            _ => {}
        }
        if i < first {
            continue;
        }
        if let Some(at) = extent(item).filter(|_| !open.rows.is_empty() && !now.is_unseen) {
            open.cover(now.seen(at), &mut covered);
        }
        // Where each one is on the page, once it is come by.
        while let Some(k) = order.next_if(|k| last(*k) <= Some(i)) {
            let p = &all[k];
            open.add(k, now.on_page(p.button), now.on_page(p.film));
        }
    }
    for i in covered
        .into_iter()
        .flat_map(|k| all[k].items.iter().copied())
    {
        // The places of the others are known to those who fetch pictures.
        items[i] = Item::Fill {
            shape: crate::scene::boxes::plain(Rect::default()),
            brush: Brush::Solid(Color([0; 4])),
        };
    }
}
/// Left, top, right and bottom.
#[derive(Clone, Copy)]
struct Bounds([f32; 4]);
impl Bounds {
    const ALL: Bounds = Bounds([f32::MIN, f32::MIN, f32::MAX, f32::MAX]);
    fn common(self, o: Bounds) -> Bounds {
        let ([a, b, c, d], [e, f, g, h]) = (self.0, o.0);
        Bounds([a.max(e), b.max(f), c.min(g), d.min(h)])
    }
    fn meets(&self, o: &Bounds) -> bool {
        let [a, b, c, d] = self.common(*o).0;
        a < c && b < d
    }
    /// Edges may be off by the part of a pixel.
    fn holds(&self, o: &Bounds) -> bool {
        let ([a, b, c, d], [e, f, g, h]) = (self.0, o.0);
        a <= e + 1.0 && b <= f + 1.0 && c >= g - 1.0 && d >= h - 1.0
    }
}
/// What the layers around an item make of it.
#[derive(Clone, Copy)]
struct Layered {
    matrix: [f32; 6],
    clip: Bounds,
    is_unseen: bool,
}
impl Default for Layered {
    fn default() -> Layered {
        Layered {
            matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            clip: Bounds::ALL,
            is_unseen: false,
        }
    }
}
impl Layered {
    fn with(mut self, l: &kobo_paint::scene::Layer) -> Layered {
        if let Some([a, b, c, d, e, f]) = l.matrix {
            let [p, q, r, s, t, u] = self.matrix;
            self.matrix = [
                p * a + r * b,
                q * a + s * b,
                p * c + r * d,
                q * c + s * d,
                p * e + r * f + t,
                q * e + s * f + u,
            ];
        }
        if let Some(c) = l.clip {
            self.clip = self.clip.common(self.on_page(c.rect));
        }
        self.is_unseen |= l.opacity.is_some_and(|o| o < 0.05);
        self
    }
    fn on_page(&self, r: Rect) -> Bounds {
        let [a, b, c, d, e, f] = self.matrix;
        let ([left, top], [w, h]) = (r.at, r.size);
        let (right, bottom) = (left + w, top + h);
        let corners = [(left, top), (right, top), (left, bottom), (right, bottom)];
        let start = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        Bounds(corners.iter().fold(start, |o, (x, y)| {
            let (x, y) = (a * x + c * y + e, b * x + d * y + f);
            [o[0].min(x), o[1].min(y), o[2].max(x), o[3].max(y)]
        }))
    }
    fn seen(&self, r: Rect) -> Bounds {
        self.on_page(r).common(self.clip)
    }
}
/// Where something is painted that could be a button or be on one. Words alone
/// are none.
fn extent(item: &Item) -> Option<Rect> {
    use crate::scene::boxes::common;
    match item {
        Item::Fill {
            brush: Brush::Solid(c),
            ..
        } if c.0[3] < 13 => None,
        Item::Fill { shape, .. } => Some(shape.rect),
        Item::Image { to, shown, .. } | Item::Drawing { to, shown, .. } => {
            Some(common(*to, shown.rect))
        }
        Item::Tiles { shown, .. } => Some(shown.rect),
        _ => None,
    }
}
/// Whether a request is for a film or a part of one. Players ask for those even
/// where nothing can be played, and they are far larger than the page.
pub fn is_part(address: &str) -> bool {
    let rest = address.strip_prefix("https://").unwrap_or_default();
    let (host, path) = rest.split_once('/').unwrap_or_default();
    host.ends_with(".googlevideo.com") && path.starts_with("videoplayback")
}

#[cfg(test)]
mod tests;

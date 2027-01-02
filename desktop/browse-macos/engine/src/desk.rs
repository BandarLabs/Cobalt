//! What a browser on a desk does with a page beside showing it: the menu for
//! the right button, finding words, films that the window plays, files that
//! are given to a page or saved from it, and its small picture in the tab.

use super::{say, under, View};
use crate::ico::Best;
use crate::wire::Msg;
use kobo_dom::{local_name, LocalName, NodeId};
use kobo_js::Vm;
use kobo_page::ask::{Ask, Frame, Navigation, Socket};
use kobo_page::control::Kind;
use kobo_page::fill::{Entry, Picked};
use kobo_page::locked::{Keys, Told};
use kobo_page::page::page;
use kobo_page::scene::pictures::Decoder;
use kobo_page::sockets::News;
use kobo_page::sound::{Heard, Now, Sound, Stream};
use kobo_page::ui::{self, Key, PointerKind};
use kobo_page::{selection, sockets};
use kobo_paint::scene::{Brush, Item, Scene};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Under which the picture for the tab is asked for. A page never counts as far.
pub const ICON: u64 = 1 << 60;
/// Its sides in pixels.
const SMALL: u32 = 64;
/// No more is found in one page.
const MOST_FOUND: usize = 10_000;
/// A click may be answered by a script that has to think first.
const MEANT: Duration = Duration::from_secs(1);

/// Text that is looked for.
#[derive(Default)]
pub struct Finding {
    words: String,
    all: Vec<[(NodeId, u32); 2]>,
    at: usize,
    version: u64,
}

/// Where the next page goes that a click asks for.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    /// A tab beside this one that comes to the front, or stays behind.
    Tab,
    Behind,
}

/// Whether a field of the page is another than it came. A click changes some of
/// them without a key.
const CHANGED: &str =
    "Array.from(document.querySelectorAll('input,textarea,select,[contenteditable]')).some(e => \
    e.isContentEditable ? e === document.activeElement : \
    e.type === 'hidden' ? false : \
    e.type === 'checkbox' || e.type === 'radio' ? e.checked !== e.defaultChecked : \
    e.options ? Array.from(e.options).some(o => o.selected !== o.defaultSelected) && \
        (e.multiple || e.selectedIndex > 0 || \
        Array.from(e.options).some(o => o.defaultSelected)) : \
    e.value !== e.defaultValue)";

impl View {
    /// Does what the window has sent of all this. False if it is not of this.
    pub(super) fn hears_of_desk(&mut self, m: &Msg) -> bool {
        match m.kind {
            b'M' => self.offers_menu((m.get(0), m.get(1))),
            b'n' => self.finds(&m.text(0), m.get(1)),
            b'a' => self.film_news(m),
            b'<' => self.line_news(m),
            b'~' => {
                let url = m.text(0);
                let (is_there, what) = match crate::reader::article(&self.p.html(), &url) {
                    Ok(page) => (1, page),
                    Err(why) => (0, why),
                };
                say(&Msg::new(b'~', 0).num(is_there).with(&*what).with(&*url));
            }
            b'&' => {
                let is_changed = self.p.eval(CHANGED);
                let is_as_it_came = is_changed.is_ok_and(|said| said == "false");
                say(&Msg::new(b'&', 0).num(u8::from(!is_as_it_came)));
            }
            b';' => {
                self.beat.hears(m);
                self.p.page().options.frame = self.beat.every;
            }
            b'Q' => {
                let is_hidden = m.get::<u8>(0) == 1;
                crate::haste::is_looked_at(!is_hidden);
                self.is_seen(!is_hidden);
                self.on_page(move |vm| ui::set_hidden(vm, is_hidden));
            }
            // Another page of a site has changed what the site keeps, or the
            // reader has cleared all of it.
            b'Y' if m.fields.len() < 2 => {
                self.on_page(|vm| {
                    kobo_page::storage::forget(vm);
                    Ok(())
                });
            }
            b'Y' => {
                let text = |i: usize| m.fields.get(i).map(|b| crate::page::units(b));
                let (key, value) = (text(2), text(3));
                let (origin, url) = (m.text(0), m.text(1));
                self.on_page(move |vm| {
                    let (key, value) = (key.as_ref(), value.as_ref());
                    kobo_page::storage::changed_elsewhere(vm, &origin, key, value, &url);
                    Ok(())
                });
            }
            b'=' => {
                self.p.close_window();
                self.touched = true;
            }
            b'F' => {
                self.p.leaves_whole_screen();
                self.touched = true;
            }
            // Back or forward, as far as that is within the page.
            b'V' => {
                let by: i32 = m.get(0);
                self.on_page(move |vm| kobo_page::location::travel(vm, by).map(|_| ()));
                self.touched = true;
            }
            b'j' => {
                let files = m.fields[1.min(m.fields.len())..].chunks_exact(4);
                let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
                let files = files.map(|f| Picked {
                    name: text(&f[0]),
                    kind: text(&f[1]),
                    modified: text(&f[2]).parse().unwrap_or(0.0),
                    data: f[3].clone().into(),
                });
                self.p.fill(m.get(0), &Entry::Files(files.collect()));
                self.touched = true;
            }
            b'J' => {
                self.p.fill(m.get(0), &Entry::Text(m.text(1)));
                self.touched = true;
            }
            _ => return false,
        }
        true
    }

    /// A button of the mouse goes down or up. What is held with it on the
    /// keyboard comes last: s, c, a and m.
    pub(super) fn button(&mut self, down: bool, at: (f64, f64), button: i32, held: &str) {
        if down {
            return;
        }
        let is_apart = held.contains('m') || button == 1;
        self.place = is_apart.then(|| {
            let place = if held.contains('s') {
                Place::Tab
            } else {
                Place::Behind
            };
            (place, Instant::now())
        });
        if button != 1 {
            return;
        }
        // Other buttons press no links by themselves.
        let to = self.p.act(move |vm| {
            let n = under(vm, at);
            Ok(n.and_then(|n| ui::link_from(vm, n)))
        });
        if let Some((to, _)) = to.flatten().filter(|t| t.0.starts_with("http")) {
            self.goes(Navigation::get(&to));
        }
    }
    /// Something that the page has made is to be kept as a file. Nobody else has
    /// it, so it goes to the window as it is.
    fn gives(&mut self, to: &Navigation) {
        let is_known = self
            .p
            .act(|vm| Ok(ui::activation(kobo_page::page::page(vm)).0));
        // A page that nobody has touched puts nothing on the disk.
        if is_known != Some(true) || to.body.is_empty() {
            return;
        }
        let name = to.download.clone().unwrap_or_default();
        let kind = to.content_type.clone().unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or("").trim().to_string();
        let m = Msg::new(b'w', 0)
            .with(self.p.address())
            .with(name)
            .with(kind);
        say(&m.with(&**to.body));
    }
    /// The page wants to be left for another, or for one beside it.
    pub(super) fn goes(&mut self, to: Navigation) {
        if to.is_made_here() {
            return self.gives(&to);
        }
        let mut r = to.request();
        if let Some(from) = self.p.referrer(&to) {
            r.headers.push(("Referer".into(), from));
        }
        if let Some(kind) = to.content_type.clone() {
            r.headers
                .retain(|h| !h.0.eq_ignore_ascii_case("content-type"));
            r.headers.push(("Content-Type".into(), kind));
        }
        let place = self.place.take().filter(|p| p.1.elapsed() < MEANT);
        let how = match (&to.download, place) {
            (Some(_), _) => "save",
            (_, Some((Place::Behind, _))) => "behind",
            (_, Some((Place::Tab, _))) => "tab",
            _ if !to.target.is_empty() => "tab",
            _ if to.replace => "replace",
            _ => "",
        };
        let name = to.download.clone().unwrap_or_default();
        let m = Msg::new(b'G', 0).with(how).with(name);
        say(&crate::broker::write_request(m, &r));
    }
    pub(super) fn wants(&mut self, ask: Ask) {
        match ask {
            Ask::Sound(s) => self.plays(s),
            Ask::Keys(k) => say(&keys(k)),
            Ask::Socket(s) => speaks(s),
            Ask::Print => say(&Msg::new(b'!', 0).with("print")),
            Ask::Close => say(&Msg::new(b'!', 0).with("close")),
            _ => {}
        }
    }
    /// A window that the page has opened lies over it.
    pub(super) fn tells_window(&mut self) {
        let now = self.p.window();
        if now != self.over {
            let (address, title) = now.clone().unwrap_or_default();
            say(&Msg::new(b'=', 0).with(address).with(title));
            self.over = now;
        }
    }

    // ---- The right button ----

    fn offers_menu(&mut self, at: (f64, f64)) {
        let found = self.p.act(move |vm| {
            let id = ui::new_pointer(vm, PointerKind::Mouse);
            let n = under(vm, at);
            ui::pointer_move(vm, id, n, at)?;
            ui::pointer_down(vm, id, 2)?;
            let has_own = ui::has_own_menu(vm);
            ui::pointer_up(vm, id, 2)?;
            let n = under(vm, at).or(n);
            Ok((has_own, n, n.and_then(|n| ui::link_from(vm, n))))
        });
        self.touched = true;
        let Some((has_own, Some(n), link)) = found else {
            return say(&Msg::new(b'M', 0).num(0));
        };
        let p = self.p.page();
        let around: Vec<NodeId> = std::iter::once(n).chain(p.dom.ancestors(n)).collect();
        let is = |n: NodeId, name: LocalName| p.dom.is_html(n, &name);
        let of = |name: LocalName| around.iter().copied().find(|&n| is(n, name.clone()));
        // A picture may have something clear over it, to keep people from it.
        let image = of(local_name!("img")).or_else(|| {
            let up = p.dom.parent(n)?;
            p.dom.descendants(up).find(|&n| is(n, local_name!("img")))
        });
        let image = image.and_then(|n| kobo_page::image::address(p, n));
        let image = image.map(str::to_string).unwrap_or_default();
        let film = of(local_name!("video")).or_else(|| of(local_name!("audio")));
        let is_entry = ui::takes_text(p, n) || kobo_page::focus::editing_host(p, n).is_some();
        let words = link.as_ref().and_then(|_| of(local_name!("a")));
        let words = words.map_or(String::new(), |a| {
            let texts = p.dom.descendants(a).filter_map(|n| p.dom.char_data(n));
            texts.map(|t| t.to_str().to_string()).collect()
        });
        let marked = self.marked_text();
        let m = Msg::new(b'M', 0)
            .num(u8::from(has_own))
            .with(link.map_or(String::new(), |l| l.0))
            .with(words.trim())
            .with(image)
            .with(marked)
            .num(u8::from(is_entry))
            .num(film.map_or(0, |n| n.raw()));
        say(&m);
    }
    pub(super) fn marked_text(&mut self) -> String {
        let text = self.p.act(|vm| Ok(selection::selected_text(vm)));
        text.map_or(String::new(), |t| t.to_str().to_string())
    }

    // ---- Finding words ----

    /// `by` is 0 for the first from where the reader is, and otherwise how many
    /// further on. Nothing to look for ends it.
    fn finds(&mut self, words: &str, by: i32) {
        let wanted = plain(words.trim());
        let version = self.p.page().dom.version;
        if wanted.is_empty() {
            self.finding = Finding::default();
            self.p.act(|vm| {
                selection::clear(vm);
                Ok(())
            });
            self.moved = true;
            return say(&Msg::new(b'n', 0).num(0).num(0));
        }
        let is_other = self.finding.words != wanted;
        if is_other || self.finding.version != version {
            let look = wanted.clone();
            let all = self.p.act(move |vm| Ok(places_of(vm, &look)));
            self.finding.all = all.unwrap_or_default();
            self.finding.words = wanted;
            self.finding.version = version;
        }
        let count = self.finding.all.len();
        if count == 0 {
            // What was found before is not this.
            self.p.act(|vm| {
                selection::clear(vm);
                Ok(())
            });
            self.moved = true;
            return say(&Msg::new(b'n', 0).num(0).num(0));
        }
        self.finding.at = if is_other || by == 0 {
            self.first_in_sight()
        } else {
            (self.finding.at as i64 + i64::from(by)).rem_euclid(count as i64) as usize
        };
        let [from, to] = self.finding.all[self.finding.at];
        let shown = self.p.act(move |vm| {
            selection::mark(vm, from, to);
            let up = page(vm).dom.parent(from.0);
            if let Some(n) = up.filter(|&n| page(vm).dom.is_element(n)) {
                kobo_page::reveal::reveal(vm, n)?;
                let rest = [kobo_page::boxes::scroll::Rest::CenterIfHidden; 2];
                let pace = kobo_page::boxes::glide::Pace::AtOnce;
                kobo_page::boxes::scroll::into_view(vm, n, rest, false, pace);
            }
            Ok(kobo_page::geometry::marked(vm).first().copied())
        });
        if let Some(r) = shown.flatten() {
            // Of a long piece of text the middle may still be far away.
            let high = f64::from(self.size[1]);
            if r.y < 60.0 || r.y + r.height > high - 40.0 {
                self.go_to(self.top + (r.y - high / 2.0) as f32);
            }
        }
        (self.touched, self.moved) = (true, true);
        say(&Msg::new(b'n', 0).num(self.finding.at + 1).num(count));
    }
    /// The first that is not above what the reader sees.
    fn first_in_sight(&mut self) -> usize {
        let all = self.finding.all.clone();
        let found = self.p.act(move |vm| {
            let see = |vm: &mut Vm, k: usize| {
                let up = page(vm).dom.parent(all[k][0].0);
                let r = kobo_page::geometry::box_of(vm, up?)?;
                Some(r.y + r.height > 0.0)
            };
            // They come in the order of the page, more or less.
            let (mut from, mut to) = (0, all.len());
            while from < to {
                let middle = (from + to) / 2;
                match see(vm, middle) {
                    Some(true) => to = middle,
                    _ => from = middle + 1,
                }
            }
            Ok(if from == all.len() { 0 } else { from })
        });
        found.unwrap_or(0)
    }

    // ---- Films and sound ----

    fn plays(&mut self, what: Sound) {
        let node = what.node();
        let m = Msg::new(b'a', 0).num(node.raw());
        say(&match what {
            Sound::Load { url, .. } => m.with("load").with(url).with("").num(0),
            Sound::Play {
                url, title, from, ..
            } => m.with("play").with(url).with(title).num(from),
            Sound::Pause(_) => m.with("pause"),
            Sound::GoOn(_) => m.with("go").with(""),
            Sound::Seek(_, to) => m.with("seek").num(to),
            Sound::Stop(_) => m.with("stop"),
            Sound::Open(_) => m.with("open"),
            Sound::Tone {
                volume,
                muted,
                rate,
                ..
            } => {
                let loud = if muted { 0.0 } else { volume };
                m.with("tone").num(loud).num(rate)
            }
            Sound::Stream { what, .. } => stream(m, what),
        });
    }
    fn film_news(&mut self, m: &Msg) {
        let node: u32 = m.get(0);
        let told = match m.bytes(1) {
            b"k-request" => Some(Told::Request(m.bytes(2).to_vec())),
            b"k-usable" => Some(Told::Status("usable")),
            b"k-restricted" => Some(Told::Status("output-restricted")),
            b"k-failed" => Some(Told::Failed(m.text(2))),
            _ => None,
        };
        if let Some(told) = told {
            return self.on_page(move |vm| {
                kobo_page::locked::told(vm, node, told);
                Ok(())
            });
        }
        if m.bytes(1) == b"k-found" {
            let address = m.bytes(2).to_vec();
            return self.on_page(move |vm| {
                if let Some(n) = NodeId::from_raw(node) {
                    kobo_page::locked::found_at(vm, n, address);
                }
                Ok(())
            });
        }
        let now = match m.bytes(1) {
            b"ready" => Now::Ready,
            b"waiting" => Now::Waiting,
            b"playing" => Now::Playing,
            b"paused" => Now::Paused,
            b"ended" => Now::Ended,
            b"lost" => Now::Lost,
            _ => Now::Unplayable,
        };
        let length = m.text(3).parse::<f64>().ok().filter(|l| *l > 0.0);
        let size = [m.get::<u32>(4), m.get::<u32>(5)];
        if size[0] > 0 && size[1] > 0 {
            self.p.film_is(node, size);
        }
        let at = m.get(2);
        self.p.heard(node, Heard { now, at, length });
        self.touched |= now == Now::Ready;
    }

    // ---- Connections ----

    fn line_news(&mut self, m: &Msg) {
        let news = match m.bytes(1) {
            b"o" => News::Opened {
                protocol: m.text(2),
                extensions: m.text(3),
            },
            b"t" => News::Message(Frame::Text(m.text(2))),
            b"b" => News::Message(Frame::Bytes(m.bytes(2).to_vec())),
            b"s" => News::Sent(m.get(2)),
            _ => News::Closed {
                clean: m.get::<u8>(2) == 1,
                code: m.get(3),
                reason: m.text(4),
            },
        };
        let id = m.get(0);
        self.on_page(move |vm| {
            sockets::tell(vm, id, news);
            Ok(())
        });
    }

    // ---- What is chosen in the window ----

    /// A list, a file, a color or a date is chosen in the window.
    pub(super) fn offers(&mut self, node: u32) {
        let Some(c) = self.p.control(node) else {
            return;
        };
        let what = match c.kind {
            Kind::Choice { .. } => {
                let mut m = Msg::new(b'O', 0);
                for o in c.options.iter().filter(|o| !o.disabled).take(1000) {
                    m = m.num(o.node).num(u8::from(o.chosen)).with(&*o.label);
                }
                return say(&m);
            }
            Kind::File => "file",
            Kind::Color => "color",
            Kind::Date => "date",
            Kind::Month => "month",
            Kind::Week => "week",
            Kind::Time => "time",
            Kind::DateTime => "datetime",
            _ => return,
        };
        let m = Msg::new(b'z', 0).num(node).with(what).with(&*c.value);
        say(&m
            .num(u8::from(c.several))
            .with(c.accepts.join(","))
            .with(&*c.label));
    }

    // ---- The picture for the tab ----

    /// Asks for it once the page is there.
    pub(super) fn wants_icon(&mut self) {
        if std::mem::replace(&mut self.has_icon, true) {
            return;
        }
        let address = self.p.act(|vm| {
            let doc = page(vm).doc();
            let base = kobo_page::document::base_url(vm, doc);
            let dom = &page(vm).dom;
            let mut best: Option<(u32, String)> = None;
            for n in dom.descendants(doc) {
                if !dom.is_html(n, &local_name!("link")) {
                    continue;
                }
                let of = |a: LocalName| dom.attr(n, &a).map(|t| t.to_str().to_ascii_lowercase());
                let rel = of(local_name!("rel")).unwrap_or_default();
                let has = |w: &str| rel.split_ascii_whitespace().any(|r| r == w);
                let kind = of(local_name!("type")).unwrap_or_default();
                let sizes = of(local_name!("sizes")).unwrap_or_default();
                let side = sizes.split('x').next().and_then(|s| s.trim().parse().ok());
                // As sharp as it is shown, and not much more.
                let worth = match side.unwrap_or(16u32) {
                    s if s >= 32 => 1000 - s.min(900),
                    s => s,
                };
                let worth = match (has("icon"), has("apple-touch-icon")) {
                    (true, _) if kind.contains("svg") => 2000,
                    (true, _) => 1000 + worth,
                    (_, true) => worth,
                    _ => continue,
                };
                let href = dom
                    .attr(n, &local_name!("href"))
                    .map(|t| t.to_str().to_string());
                if let Some(href) = href.filter(|_| best.as_ref().is_none_or(|b| worth > b.0)) {
                    best = Some((worth, href));
                }
            }
            let href = best.map_or("/favicon.ico".into(), |b| b.1);
            Ok(kobo_page::url::resolve(&base, href.trim()))
        });
        let Some(address) = address.flatten() else {
            return;
        };
        if address.starts_with("data:") {
            let url = kobo_page::url::Url::parse(&address, None);
            if let Some((_, bytes)) = url.and_then(|u| kobo_page::fetch::data::read(&u)) {
                show_icon(&bytes);
            }
            return;
        }
        let r = kobo_page::net::Request {
            method: "GET".into(),
            from: kobo_page::url::origin(&self.address),
            dest: "image",
            url: address,
            rank: kobo_page::net::Rank::Later,
            follow: true,
            credentials: true,
            ..kobo_page::net::Request::default()
        };
        say(&crate::broker::write_request(
            Msg::new(b'R', 0).num(ICON),
            &r,
        ));
    }

    /// Where films go that the window shows through holes in the page: the
    /// sheet, the element, its four sides on the sheet, and how the film is
    /// to fill them.
    pub(super) fn holes(&mut self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let mut found = Vec::new();
        for p in self.tiles.plates() {
            films_in(&p.scene, |node, sides| found.push((p.id, node, sides)));
        }
        for (sheet, node, [l, t, r, b]) in found.into_iter().take(100) {
            let Some(n) = NodeId::from_raw(node) else {
                continue;
            };
            let how = self.p.act(move |vm| {
                let controls = page(vm).dom.has_attr(n, &local_name!("controls"));
                let fit = kobo_page::css::value(vm, n, "object-fit");
                let is_canvas = page(vm).dom.is_html(n, &local_name!("canvas"));
                Ok((controls, if is_canvas { "fill".into() } else { fit }))
            });
            let (controls, fit) = how.unwrap_or_default();
            let fit = if fit.is_empty() { "contain" } else { &fit };
            let _ = writeln!(
                out,
                "{sheet} {node} {l} {t} {r} {b} {} {fit}",
                u8::from(controls)
            );
        }
        out
    }
}

/// What a page wants of the player for locked films.
fn keys(what: Keys) -> Msg {
    let m = |of: u32, what: &str| Msg::new(b'a', 0).num(of).with(what);
    match what {
        Keys::Seller { set, certificate } => m(set, "k-seller").with(certificate),
        Keys::Ask {
            set,
            session,
            name,
            data,
        } => m(session, "k-ask").num(set).with(name).with(data),
        Keys::Answer { session, bytes } => m(session, "k-answer").with(bytes),
        Keys::Close { session } => m(session, "k-close"),
        Keys::For { node, set } => m(node.raw(), "k-for").num(set),
    }
}
/// What is to be said of a film that a script puts together. The samples are a
/// table with 32 bytes for each, and then what is in them.
fn stream(m: Msg, what: Stream) -> Msg {
    match what {
        Stream::Begin => m.with("stream"),
        Stream::Play(from) => m.with("go").num(from),
        Stream::Track {
            lane,
            is_picture,
            codec,
            entry,
            scale,
            key,
            ..
        } => {
            let m = m.with("track").num(lane).num(u8::from(is_picture));
            let m = m.with(&codec[..]).with(entry).num(scale);
            m.with(key.map_or(Vec::new(), |k| k.to_vec()))
        }
        Stream::Samples {
            lane,
            samples,
            locks,
            bytes,
        } => {
            let mut table = Vec::with_capacity(samples.len() * 32);
            for (i, s) in samples.iter().enumerate() {
                for time in [s.decoded, s.shown, s.lasts] {
                    table.extend(time.to_be_bytes());
                }
                table.extend(s.size.to_be_bytes());
                // How long is what says which parts of it are locked.
                let lock = locks.get(i).map_or(0, Vec::len) as u32;
                table.extend(((lock << 1) | u32::from(s.key)).to_be_bytes());
            }
            let m = m.with("samples").num(lane).with(table).with(bytes);
            m.with(locks.concat())
        }
        Stream::Cut { lane, from, to } => m.with("cut").num(lane).num(from).num(to),
        Stream::Gone(lane) => m.with("gone").num(lane),
        Stream::Whole(yes) => m.with("whole").num(u8::from(yes)),
        Stream::Length(seconds) => m.with("length").num(seconds),
    }
}

/// Goes through the films of a scene, with where each one is seen.
fn films_in(scene: &Scene, mut each: impl FnMut(u32, [f32; 4])) {
    let mut layers = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0f32]];
    for item in &scene.items {
        let now = layers
            .last()
            .copied()
            .unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        match item {
            Item::Push(l) => {
                let [p, q, r, s, t, u] = now;
                layers.push(l.matrix.map_or(now, |[a, b, c, d, e, f]| {
                    [
                        p * a + r * b,
                        q * a + s * b,
                        p * c + r * d,
                        q * c + s * d,
                        p * e + r * f + t,
                        q * e + s * f + u,
                    ]
                }));
            }
            Item::Pop => _ = layers.pop(),
            Item::Fill {
                shape,
                brush: Brush::Film(node, _),
            } => {
                let ([x, y], [w, h]) = (shape.rect.at, shape.rect.size);
                let [a, b, c, d, e, f] = now;
                let corners = [(x, y), (x + w, y), (x, y + h), (x + w, y + h)];
                let start = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                let sides = corners.iter().fold(start, |o, (x, y)| {
                    let (x, y) = (a * x + c * y + e, b * x + d * y + f);
                    [o[0].min(x), o[1].min(y), o[2].max(x), o[3].max(y)]
                });
                each(*node, sides);
            }
            _ => {}
        }
    }
}

fn speaks(what: Socket) {
    say(&match what {
        Socket::Open {
            id,
            url,
            protocols,
            origin,
            front,
        } => Msg::new(b'(', 0)
            .num(id)
            .with(url)
            .with(protocols.join(", "))
            .with(origin)
            .with(front),
        Socket::Send { id, frame } => {
            let m = Msg::new(b'>', 0).num(id);
            match frame {
                Frame::Text(t) => m.with("t").with(t),
                Frame::Bytes(b) => m.with("b").with(b),
            }
        }
        Socket::Close { id, code, reason } => {
            let m = Msg::new(b')', 0).num(id).num(code.unwrap_or(0));
            m.with(reason)
        }
    });
}

/// The picture for the tab has come.
pub fn show_icon(file: &[u8]) {
    if let Some((w, h, rgba)) = icon_from(file) {
        say(&Msg::new(b'I', 0).num(w).num(h).with(rgba));
    }
}
fn icon_from(file: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let file = match crate::ico::best(file, SMALL as usize) {
        Some(Best::Dots(w, h, rgba)) => return Some((w, h, rgba)),
        Some(Best::Png(part)) => part,
        None => file,
    };
    if let Some(i) = crate::pictures::Files.decode("", Some(file), [SMALL; 2], false) {
        let [w, h] = i.size;
        let fits = i.each().is_some() && w <= 512 && h <= 512;
        return fits.then(|| (w, h, i.colors().flatten().collect()));
    }
    let text = String::from_utf8_lossy(file);
    let svg: Rc<str> = text.contains("<svg").then(|| text.into())?;
    let tree = kobo_paint::pens::read(&svg)?;
    let whole = kobo_paint::raster::Area::new(0, 0, SMALL as i32, SMALL as i32);
    let rgba = kobo_paint::pens::paint(&tree, [SMALL; 2], whole)?;
    Some((SMALL, SMALL, rgba))
}

/// Small letters, and one space for any number of them.
fn plain(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}
/// Elements that do not end a line. Words are found across them.
fn is_within_line(name: &str) -> bool {
    const ALL: &[&str] = &[
        "a", "abbr", "b", "bdi", "bdo", "cite", "code", "data", "del", "dfn", "em", "font", "i",
        "ins", "kbd", "label", "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup",
        "time", "tt", "u", "var", "wbr",
    ];
    ALL.contains(&name)
}

/// Every place of some words in the text that a page shows.
fn places_of(vm: &mut Vm, words: &str) -> Vec<[(NodeId, u32); 2]> {
    let doc = page(vm).main_doc();
    // The text of all nodes, and for each letter where it is from and where
    // it ends there.
    let mut text: Vec<char> = Vec::new();
    let mut from: Vec<(NodeId, u32, u32)> = Vec::new();
    let mut nodes = Vec::new();
    {
        let dom = &page(vm).dom;
        let mut at = dom.children(doc).next();
        while let Some(n) = at {
            if selection::is_unseen(dom, n) {
                at = dom.after(n, doc);
                continue;
            }
            if dom.is_text(n) {
                nodes.push(Some(n));
            } else if let Some(e) = dom.element(n) {
                if !is_within_line(&e.name.local) {
                    nodes.push(None);
                }
            }
            at = dom.following(n, doc);
        }
    }
    let is_shown: Vec<bool> = kobo_page::geometry::ask(vm, |b, p| {
        let of = |n: &Option<NodeId>| {
            let up = (*n).and_then(|n| p.dom.parent(n));
            up.is_none_or(|u| b.has_box(u))
        };
        nodes.iter().map(of).collect()
    })
    .unwrap_or_default();
    let dom = &page(vm).dom;
    for (n, _) in nodes.iter().zip(is_shown).filter(|n| n.1) {
        let Some(n) = *n else {
            // Nothing that is looked for has this in it.
            if text.last().is_some_and(|c| *c != '\n') {
                text.push('\n');
                from.push((doc, 0, 0));
            }
            continue;
        };
        let Some(t) = dom.char_data(n) else { continue };
        let mut at = 0;
        for c in char::decode_utf16(t.units()) {
            let c = c.unwrap_or('\u{FFFD}');
            let end = at + c.len_utf16() as u32;
            if c.is_whitespace() {
                if text.last().is_some_and(|l| !matches!(l, ' ' | '\n')) {
                    text.push(' ');
                    from.push((n, at, end));
                }
            } else {
                for l in c.to_lowercase() {
                    text.push(l);
                    from.push((n, at, end));
                }
            }
            at = end;
        }
    }
    let words: Vec<char> = words.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at + words.len() <= text.len() && found.len() < MOST_FOUND {
        if text[at] != words[0] || text[at..at + words.len()] != words[..] {
            at += 1;
            continue;
        }
        let (first, last) = (from[at], from[at + words.len() - 1]);
        found.push([(first.0, first.1), (last.0, last.2)]);
        at += words.len();
    }
    found
}

/// Keys that are held while a button is pressed.
pub fn held_keys(held: &str) -> Vec<Key> {
    let all = [
        ('s', "Shift"),
        ('c', "Control"),
        ('a', "Alt"),
        ('m', "Meta"),
    ];
    let is_held = all.iter().filter(|w| held.contains(w.0));
    is_held.map(|w| Key::named(w.1)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_will_do_for_the_picture_of_a_tab() {
        let svg = "<svg height=\"18\" viewBox=\"4 4 188 188\" width=\"18\" xmlns=\"http://www.w3.org/2000/svg\"><path d=\"m4 4h188v188h-188z\" fill=\"#f60\"/></svg>";
        let (w, h, rgba) = icon_from(svg.as_bytes()).expect("it is one");
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        let middle = (h / 2 * w + w / 2) as usize * 4;
        assert_eq!(rgba[middle..middle + 4], [255, 102, 0, 255]);
        assert!(icon_from(b"<html>no such page</html>").is_none());
    }
    #[test]
    fn what_was_changed_in_a_field_is_told_from_how_it_came() {
        use kobo_page::live::{LivePage, Options};
        let net = Box::new(kobo_page::net::Offline::new());
        let mut p = LivePage::new("https://front.example/", Options::default(), net);
        p.read(
            "<!doctype html><input id=w value=a><input id=b type=checkbox checked>\
            <input type=hidden id=h><select id=plain><option>1<option>2</select>\
            <select id=chosen><option>1<option selected>2</select>",
        );
        p.end();
        p.run(Duration::from_secs(1));
        let mut is_changed = |by: &str| {
            p.eval(by).unwrap();
            p.eval(CHANGED).unwrap() == "true"
        };
        assert!(!is_changed("h.value='set by the page'"));
        for (there, back) in [
            ("w.value='b'", "w.value='a'"),
            ("b.checked=false", "b.checked=true"),
            ("plain.selectedIndex=1", "plain.selectedIndex=0"),
            // The first one is not how this one came.
            ("chosen.selectedIndex=0", "chosen.selectedIndex=1"),
        ] {
            assert!(is_changed(there), "{there}");
            assert!(!is_changed(back), "{back}");
        }
    }
}

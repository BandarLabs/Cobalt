//! The bundles at the top of the Store, and the page each one opens.
//!
//! A bundle is a way into the list and not a thing of its own: its page
//! lists the same apps with the same buttons, and installing all of them is
//! the same installs one after another. One of them at a time stands over the
//! first page of the All list, and a different one the next time the Store is
//! opened. The list under it, its filters and its other pages are what they
//! were.

use super::{action_id, is_system_app, Filter, RowShape, Store, View};
use kobo_bundles::{bundle, described, may, Art, Bundle, Pick, BUNDLES};
use kobo_sdk::{
    ActionId, AppInfo, BandAlign, Context, DisplayMetrics, Glyph, PictureHandle, PictureLink,
    Screen, ScreenBuilder, SlotWidth, Space, TilePicture,
};

pub const INSTALL_BUNDLE: &str = "install-bundle";
pub const BUNDLE_PREVIOUS: &str = "bundle-previous";
pub const BUNDLE_NEXT: &str = "bundle-next";
/// Clear of the browser link's own picture.
const FIRST_PICTURE: u32 = 100;
/// The least a bundle page's picture may be, in tenths of a millimetre.
const LEAST_HERO: i32 = 160;

fn bundle_action(bundle: &Bundle) -> String {
    format!("bundle-{}", bundle.id)
}

fn bundle_glyph(bundle: &Bundle) -> Glyph {
    match bundle.id {
        "books" => Glyph::Headphones,
        "puzzles" => Glyph::Grid,
        "games" => Glyph::ChessBlackKing,
        "news" => Glyph::News,
        "habits" => Glyph::Check,
        "home" => Glyph::Wifi,
        _ => Glyph::App,
    }
}

/// What a finished bundle says.
pub fn installed(count: usize) -> String {
    if count == 1 {
        "1 app is installed.".to_owned()
    } else {
        format!("{count} apps are installed.")
    }
}

fn outline(art: Art, width: i32, height: i32) -> Option<TilePicture> {
    let place = u32::try_from(Art::ALL.iter().position(|other| *other == art)?).ok()?;
    Some(TilePicture::new(
        PictureHandle(FIRST_PICTURE + place),
        u32::try_from(width).ok().filter(|&width| width > 0)?,
        u32::try_from(height).ok().filter(|&height| height > 0)?,
    ))
}

/// Whether everything on `screen` is drawn, with no line cut short.
pub fn whole(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    kobo_ui::with_text_scale(metrics.text_scale, || {
        let report = screen.diagnostics(metrics, &kobo_ui::Chrome::measuring(true));
        report.issues.is_empty()
            && report
                .layout
                .nodes
                .iter()
                .flat_map(|node| &node.text_lines)
                .all(|line| !line.ends_with('\u{2026}'))
    })
}

/// Whether every drawing was drawn at the size it will be cut to. A band too
/// narrow for its columns stacks them, and stretches what is in them.
fn unstretched(screen: &Screen, pictures: &[TilePicture], metrics: &DisplayMetrics) -> bool {
    let layout = kobo_ui::with_text_scale(metrics.text_scale, || {
        screen.layout_with(metrics, &kobo_ui::Chrome::measuring(true))
    });
    pictures.iter().all(|picture| {
        layout.nodes.iter().any(|node| {
            matches!(node.kind, kobo_ui::LayoutKind::FramedPicture(handle) if handle == picture.handle)
                && u32::try_from(node.rect.width)
                    .is_ok_and(|width| width.abs_diff(picture.source.0) <= 2)
        })
    })
}

/// How many rows a screen draws.
fn rows_on(screen: &Screen, metrics: &DisplayMetrics) -> usize {
    kobo_ui::with_text_scale(metrics.text_scale, || {
        screen
            .layout_with(metrics, &kobo_ui::Chrome::measuring(true))
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, kobo_ui::LayoutKind::Row(..)))
            .count()
    })
}

/// What fills one side of a band.
type Slot<'a> = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder + 'a>;

/// How the leading bundle stands over the first page of the list.
#[derive(Clone, Copy, Debug)]
pub struct Top {
    bundle: &'static Bundle,
    /// `None` where the type leaves no room for a picture.
    picture: Option<TilePicture>,
    /// The picture is beside the name, on a panel held sideways.
    beside: bool,
}

impl Store {
    fn app(&self, pick: &Pick) -> Option<&AppInfo> {
        self.entries.iter().find(|entry| entry.id == pick.id)
    }

    /// The bundles this catalog can fill: two apps or more, because one app
    /// is an app.
    fn bundles(&self) -> Vec<&'static Bundle> {
        BUNDLES
            .iter()
            .filter(|bundle| {
                bundle
                    .picks
                    .iter()
                    .filter(|pick| self.app(pick).is_some())
                    .count()
                    > 1
            })
            .collect()
    }

    /// The bundle over the list. It stays the same until the Store is opened
    /// again or it has been installed, so nothing moves while somebody is
    /// reading. One with something left to install is chosen first.
    fn leading(&mut self) -> Option<&'static Bundle> {
        if self.filter != Filter::All {
            return None;
        }
        let bundles = self.bundles();
        let kept = self
            .lead
            .and_then(|id| bundles.iter().find(|bundle| bundle.id == id));
        if let Some(kept) = kept {
            return Some(kept);
        }
        let wanting: Vec<&'static Bundle> = bundles
            .iter()
            .copied()
            .filter(|bundle| !self.missing(bundle).is_empty())
            .collect();
        let choice = if wanting.is_empty() { bundles } else { wanting };
        let at = usize::try_from(self.turn % u64::try_from(choice.len().max(1)).ok()?).ok()?;
        let chosen = choice.get(at).copied()?;
        self.lead = Some(chosen.id);
        Some(chosen)
    }

    /// The apps of a bundle that can be installed here and are not.
    fn missing(&self, bundle: &Bundle) -> Vec<&AppInfo> {
        bundle
            .picks
            .iter()
            .filter_map(|pick| self.app(pick))
            .filter(|entry| {
                !entry.is_installed()
                    && !is_system_app(&entry.id)
                    && entry.is_compatible_with(env!("CARGO_PKG_VERSION"))
            })
            .collect()
    }

    /// The catalog, with a bundle over the first page of the All list. The
    /// picture and its row are about a third of the panel. The rest, and
    /// every later page, is the list.
    pub(crate) fn catalog_led(&mut self, context: &mut Context) -> Screen {
        self.top = None;
        let Some(bundle) = self.leading() else {
            return self.catalog(context);
        };
        let metrics = context.metrics();
        // How many apps the first page keeps depends on what is over them,
        // so that is settled on the first page whichever one is showing.
        let showing = (self.page, self.anchor.clone());
        let mut best: Option<(usize, Top, Screen)> = None;
        for top in Top::shapes(bundle, &metrics) {
            if best.is_some() && top.picture.is_none() {
                break;
            }
            self.top = Some(top);
            (self.page, self.anchor) = (0, None);
            let screen = self.catalog(context);
            let picture = top.picture.as_slice();
            if !whole(&screen, &metrics) || !unstretched(&screen, picture, &metrics) {
                continue;
            }
            // The tallest picture, unless a shorter one makes room for
            // another app under it.
            let apps = rows_on(&screen, &metrics);
            if best.as_ref().is_none_or(|(most, ..)| apps > *most) {
                best = Some((apps, top, screen));
            }
        }
        if let Some((_, top, screen)) = best {
            if top
                .picture
                .is_none_or(|picture| self.cut(context, bundle.art, picture))
            {
                self.top = Some(top);
                if showing.0 == 0 {
                    return screen;
                }
                (self.page, self.anchor) = showing;
                return self.catalog(context);
            }
        }
        // A banner over the largest type leaves room for the list alone.
        self.top = None;
        (self.page, self.anchor) = showing;
        self.catalog(context)
    }

    /// Puts the bundle over the list. Its name is a row as an app's is, so
    /// all of its width opens it, and the heading says where the list starts.
    pub(crate) fn led(&self, screen: ScreenBuilder, top: &Top) -> ScreenBuilder {
        let name = bundle_action(top.bundle);
        let titles: Vec<&str> = top
            .bundle
            .picks
            .iter()
            .filter_map(|pick| self.app(pick))
            .map(|entry| entry.title.as_str())
            .collect();
        let apps = match titles.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => titles.concat(),
        };
        // The heading is there before and after a refresh, so the picture and
        // the list keep their places when one ends.
        let apps_under = |screen: ScreenBuilder| {
            screen.section(if self.refreshing {
                "Apps · refreshing"
            } else {
                "Apps"
            })
        };
        let row = |slot: ScreenBuilder| {
            slot.rows([(&name, top.bundle.title, apps, bundle_glyph(top.bundle))])
        };
        let Some(picture) = top.picture else {
            return apps_under(row(screen));
        };
        let drawn = |slot: ScreenBuilder| {
            slot.picture(picture, 300).picture_links(vec![PictureLink {
                action: action_id(&name),
                x: 0,
                y: 0,
                width: picture.source.0,
                height: picture.source.1,
            }])
        };
        if !top.beside {
            return apps_under(row(drawn(screen)));
        }
        let slots: [(SlotWidth, Slot<'_>); 2] = [
            (SlotWidth::Fill, Box::new(drawn)),
            (SlotWidth::Fill, Box::new(row)),
        ];
        apps_under(screen.band(BandAlign::Middle, slots))
    }

    /// Where Back leads: an app opened from a bundle goes back to it.
    pub(crate) fn behind(&mut self) -> View {
        if let (View::Detail(_) | View::Working { .. }, Some(bundle)) =
            (&self.view, self.from_bundle)
        {
            return View::Bundle(bundle);
        }
        self.from_bundle = None;
        View::Catalog
    }

    fn cut(&mut self, context: &mut Context, art: Art, outline: TilePicture) -> bool {
        if self.pictures.contains(&(art, outline)) {
            return true;
        }
        let (width, height) = outline.source;
        let colour = context.panel_shows_colour();
        let placed = art.cut(width, height, colour).is_some_and(|cut| {
            context
                .put_picture_shown(outline.handle, cut.width, cut.height, cut.grey, cut.colour)
                .is_some()
        });
        self.pictures.retain(|(other, _)| *other != art);
        if placed {
            self.pictures.push((art, outline));
        }
        placed
    }

    /// One bundle's page: its picture and its apps, which say for themselves
    /// what they do.
    pub(crate) fn bundle(&mut self, context: &mut Context, id: &str) -> Screen {
        let Some(bundle) = bundle(id) else {
            return self.catalog_shaped(context, false);
        };
        let metrics = context.metrics();
        let count = bundle
            .picks
            .iter()
            .filter(|pick| self.app(pick).is_some())
            .count();
        // The drawing takes what the apps leave. Where they need the whole
        // panel it is given up before a single app is moved to a second page.
        let mut height = metrics.content_width() / 2;
        while height >= metrics.tenth_mm(LEAST_HERO) && metrics.height > metrics.width {
            let Some(picture) = outline(bundle.art, metrics.content_width(), height) else {
                break;
            };
            let screen = self.bundle_shaped(bundle, &metrics, Some(picture), (0, count), (0, 1));
            if whole(&screen, &metrics) && unstretched(&screen, &[picture], &metrics) {
                if self.cut(context, bundle.art, picture) {
                    return screen;
                }
                break;
            }
            height -= metrics.tenth_mm(10);
        }
        let mut folds = Vec::new();
        let mut from = 0;
        if whole(
            &self.bundle_shaped(bundle, &metrics, None, (0, count), (0, 1)),
            &metrics,
        ) {
            folds.push((0, count));
            from = count;
        }
        while from < count {
            let mut to = from + 1;
            while to < count
                && whole(
                    &self.bundle_shaped(bundle, &metrics, None, (from, to + 1), (folds.len(), 9)),
                    &metrics,
                )
            {
                to += 1;
            }
            folds.push((from, to));
            from = to;
        }
        let page = self.bundle_page.min(folds.len().saturating_sub(1));
        self.bundle_page = page;
        let rows = folds.get(page).copied().unwrap_or((0, 0));
        self.bundle_shaped(bundle, &metrics, None, rows, (page, folds.len()))
    }

    fn bundle_shaped(
        &self,
        bundle: &Bundle,
        metrics: &DisplayMetrics,
        picture: Option<TilePicture>,
        rows: (usize, usize),
        page: (usize, usize),
    ) -> Screen {
        let missing = self.missing(bundle);
        let mut screen = ScreenBuilder::new("store-bundle")
            .top_bar(bundle.title)
            .owns_back(true);
        if let Some(notice) = &self.notice {
            screen = notice.draw_with_action(screen, false);
        }
        if let Some(picture) = picture {
            screen = screen.picture(picture, 300);
        }
        // Install all takes the apps on every page, so what they may do is
        // on every page as well.
        if let (Some(may), true) = (
            may(missing.iter().flat_map(|entry| &entry.capabilities)),
            page.1 > 1 && missing.len() > 1,
        ) {
            screen = screen.secondary(format!("Together these apps can {may}."));
        }
        let shown: Vec<(&AppInfo, RowShape)> = bundle
            .picks
            .iter()
            .filter_map(|pick| Some((pick, self.app(pick)?)))
            .skip(rows.0)
            .take(rows.1 - rows.0)
            .map(|(pick, entry)| {
                let mut shape = RowShape::of(entry, self.updates_quietly(entry), metrics);
                shape.summary = described(pick, &entry.capabilities);
                (entry, shape)
            })
            .collect();
        let shown: Vec<(&AppInfo, &RowShape)> =
            shown.iter().map(|(entry, shape)| (*entry, shape)).collect();
        screen = super::catalog_rows(screen, &shown);
        if page.1 > 1 {
            screen = screen
                .page_turns(BUNDLE_PREVIOUS, BUNDLE_NEXT)
                .page_position(
                    u16::try_from(page.0 + 1).unwrap_or(1),
                    u16::try_from(page.1).unwrap_or(1),
                );
        }
        // One app left is one tap on its own row already.
        if missing.len() > 1 {
            screen =
                screen.bottom_action(INSTALL_BUNDLE, format!("Install {} apps", missing.len()));
        }
        screen.build()
    }

    pub(crate) fn bundle_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if let Some(bundle) = BUNDLES
            .iter()
            .find(|bundle| action == action_id(&bundle_action(bundle)))
        {
            self.notice = None;
            self.bundle_page = 0;
            self.from_bundle = Some(bundle.id);
            self.view = View::Bundle(bundle.id);
            self.show(context);
            return true;
        }
        let View::Bundle(id) = self.view else {
            return false;
        };
        if action == action_id(BUNDLE_NEXT) || action == action_id(BUNDLE_PREVIOUS) {
            self.notice = None;
            self.bundle_page = if action == action_id(BUNDLE_NEXT) {
                self.bundle_page + 1
            } else {
                self.bundle_page.saturating_sub(1)
            };
            self.show(context);
            return true;
        }
        if action == action_id(INSTALL_BUNDLE) {
            let mut ids: Vec<String> = bundle(id)
                .map(|bundle| self.missing(bundle))
                .unwrap_or_default()
                .into_iter()
                .map(|entry| entry.id.clone())
                .collect();
            if !ids.is_empty() {
                let first = ids.remove(0);
                self.batch_size = ids.len() + 1;
                self.batch = ids;
                self.request_install(context, &first);
            }
            return true;
        }
        false
    }
}

impl Top {
    /// The arrangements worth trying, the tallest picture first and the name
    /// alone last.
    fn shapes(bundle: &'static Bundle, metrics: &DisplayMetrics) -> Vec<Self> {
        let beside = metrics.width > metrics.height;
        let width = if beside {
            (metrics.content_width() - metrics.space(Space::Small)) / 2
        } else {
            metrics.content_width()
        };
        let mut shapes: Vec<Self> = [27, 25, 23, 21, 19]
            .into_iter()
            .map(|share| metrics.height * share / 100)
            // Flatter than this, a picture is a strip with nobody's face in it.
            .filter(|&height| height * 10 >= width * 3)
            .filter_map(|height| outline(bundle.art, width, height))
            .map(|picture| Self {
                bundle,
                picture: Some(picture),
                beside,
            })
            .collect();
        shapes.push(Self {
            bundle,
            picture: None,
            beside,
        });
        shapes
    }
}

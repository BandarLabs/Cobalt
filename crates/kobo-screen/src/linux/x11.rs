//! What is on the screen, from the server that draws it.

use crate::drawing::{drawn, grey, put, whole};
use crate::lighten::Greys;
use crate::piece::Rect;
use crate::policy::Standing;
use crate::scene::Scene;
use std::time::{Duration, Instant};
use x11rb::connection::Connection as _;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::screensaver::{self, ConnectionExt as _};
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    self, Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, ImageFormat,
    MapState, Window,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

x11rb::atom_manager! {
    /// Names the desktop's own programs have for what they say of a window.
    Names: NamesCookie {
        _NET_ACTIVE_WINDOW,
        _NET_CLIENT_LIST_STACKING,
        _NET_CURRENT_DESKTOP,
        _NET_WM_DESKTOP,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_DOCK,
        _GTK_FRAME_EXTENTS,
        UTF8_STRING,
    }
}

/// A window on every desktop there is says that it is on this one.
const EVERYWHERE: u32 = u32::MAX;

pub struct Screen {
    server: RustConnection,
    root: Window,
    names: Names,
    /// Whether windows are drawn each on its own before they are put on the
    /// screen, so that one can be had without what is over it.
    is_composed: bool,
    has_idle: bool,
}

/// Something done with a hand, or by a program that manages windows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Happening {
    Clicked(f64, f64),
    Scrolled,
    CameForward,
}

/// Whatever went wrong. Every one of them is dealt with the same way: what was
/// asked for is not to be had.
type Lost = Box<dyn std::error::Error + Send + Sync>;

impl Screen {
    /// # Errors
    ///
    /// When there is no such server, or it will not have this program.
    pub fn open() -> Result<Self, Lost> {
        let (server, number) = RustConnection::connect(None)?;
        let root = server.setup().roots[number].root;
        let names = Names::new(&server)?.reply()?;
        let is_composed = server
            .composite_query_version(0, 4)
            .ok()
            .and_then(|asked| asked.reply().ok())
            .is_some_and(|version| (version.major_version, version.minor_version) >= (0, 2));
        let has_idle = server
            .screensaver_query_version(1, 1)
            .ok()
            .is_some_and(|asked| asked.reply().is_ok());
        Ok(Self {
            server,
            root,
            names,
            is_composed,
            has_idle,
        })
    }

    fn numbers(&self, window: Window, name: Atom, kind: impl Into<Atom>) -> Vec<u32> {
        self.server
            .get_property(false, window, name, kind, 0, 4096)
            .ok()
            .and_then(|asked| asked.reply().ok())
            .and_then(|answer| answer.value32().map(Iterator::collect))
            .unwrap_or_default()
    }

    fn words(&self, window: Window, name: Atom, kind: impl Into<Atom>) -> String {
        self.server
            .get_property(false, window, name, kind, 0, 1024)
            .ok()
            .and_then(|asked| asked.reply().ok())
            .map(|answer| String::from_utf8_lossy(&answer.value).into_owned())
            .unwrap_or_default()
    }

    /// Every window there is something to see of, front to back.
    #[must_use]
    pub fn windows(&self) -> Vec<Standing> {
        let names = &self.names;
        let listed = self.numbers(self.root, names._NET_CLIENT_LIST_STACKING, AtomEnum::WINDOW);
        let here = self
            .numbers(self.root, names._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL)
            .first()
            .copied();
        listed
            .into_iter()
            .rev()
            .filter_map(|window| self.standing(window, here))
            .collect()
    }

    fn standing(&self, window: Window, here: Option<u32>) -> Option<Standing> {
        let names = &self.names;
        let state = self.numbers(window, names._NET_WM_STATE, AtomEnum::ATOM);
        let kind = self.numbers(window, names._NET_WM_WINDOW_TYPE, AtomEnum::ATOM);
        let place = self.numbers(window, names._NET_WM_DESKTOP, AtomEnum::CARDINAL);
        let is_elsewhere = match (place.first(), here) {
            (Some(place), Some(here)) => *place != here && *place != EVERYWHERE,
            _ => false,
        };
        let is_furniture = kind.iter().any(|kind| {
            [
                names._NET_WM_WINDOW_TYPE_DOCK,
                names._NET_WM_WINDOW_TYPE_DESKTOP,
            ]
            .contains(kind)
        });
        if is_elsewhere || is_furniture || state.contains(&names._NET_WM_STATE_HIDDEN) {
            return None;
        }
        let attributes = self.server.get_window_attributes(window).ok()?;
        if attributes.reply().ok()?.map_state != MapState::VIEWABLE {
            return None;
        }
        let frame = self.frame(window)?;
        if frame.width <= 80.0 || frame.height <= 80.0 {
            return None;
        }
        let title = self.words(window, names._NET_WM_NAME, names.UTF8_STRING);
        // Two names, each with an end of its own: the window's and the
        // program's.
        let class = self.words(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING);
        Some(Standing {
            id: u64::from(window),
            program: self
                .numbers(window, names._NET_WM_PID, AtomEnum::CARDINAL)
                .first()
                .copied()
                .unwrap_or(0),
            app: class
                .split('\0')
                .filter(|name| !name.is_empty())
                .last()
                .unwrap_or_default()
                .to_owned(),
            title,
            frame,
            share: 0.0,
        })
    }

    /// Where a window is on the screen, without the shadow a program that
    /// draws its own frame draws round it.
    fn frame(&self, window: Window) -> Option<Rect> {
        let size = self.server.get_geometry(window).ok()?.reply().ok()?;
        let corner = self
            .server
            .translate_coordinates(window, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let shadow: Vec<f64> = self
            .numbers(window, self.names._GTK_FRAME_EXTENTS, AtomEnum::CARDINAL)
            .into_iter()
            .map(f64::from)
            .collect();
        let [left, right, top, bottom] = *shadow.as_slice() else {
            return Some(Rect::new(
                corner.dst_x.into(),
                corner.dst_y.into(),
                size.width.into(),
                size.height.into(),
            ));
        };
        Some(Rect::new(
            f64::from(corner.dst_x) + left,
            f64::from(corner.dst_y) + top,
            f64::from(size.width) - left - right,
            f64::from(size.height) - top - bottom,
        ))
    }

    /// Where each screen is.
    #[must_use]
    pub fn screens(&self) -> Vec<Rect> {
        let monitors = self
            .server
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|asked| asked.reply().ok())
            .map(|answer| answer.monitors)
            .unwrap_or_default();
        if monitors.is_empty() {
            return self.frame(self.root).into_iter().collect();
        }
        monitors
            .iter()
            .map(|monitor| {
                Rect::new(
                    monitor.x.into(),
                    monitor.y.into(),
                    monitor.width.into(),
                    monitor.height.into(),
                )
            })
            .collect()
    }

    /// Seconds since anything was touched.
    #[must_use]
    pub fn idle(&self) -> Option<f64> {
        if !self.has_idle {
            return None;
        }
        let answer = self.server.screensaver_query_info(self.root).ok()?;
        Some(f64::from(answer.reply().ok()?.ms_since_user_input) / 1000.0)
    }

    /// Whether the screen is covered by whatever saves it, which the common
    /// lock screens say they are.
    #[must_use]
    pub fn is_saved(&self) -> bool {
        self.server
            .screensaver_query_info(self.root)
            .ok()
            .and_then(|asked| asked.reply().ok())
            .is_some_and(|answer| answer.state == u8::from(screensaver::State::ON))
    }

    /// Tells of every click, scroll and change of window until `tell` says to
    /// stop.
    ///
    /// # Errors
    ///
    /// When the server will not say.
    pub fn listen(&self, mut tell: impl FnMut(Happening) -> bool) -> Result<(), Lost> {
        // A connection of its own, so that nothing the engine asks waits
        // behind a click and no click behind the engine.
        let (server, _) = RustConnection::connect(None)?;
        let changes = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        server
            .change_window_attributes(self.root, &changes)?
            .check()?;
        server.xinput_xi_query_version(2, 2)?.reply()?;
        let mask = xinput::EventMask {
            deviceid: xinput::Device::ALL_MASTER.into(),
            mask: vec![
                xinput::XIEventMask::RAW_BUTTON_PRESS | xinput::XIEventMask::RAW_BUTTON_RELEASE,
            ],
        };
        server
            .xinput_xi_select_events(self.root, &[mask])?
            .check()?;
        server.flush()?;
        loop {
            let goes_on = match server.wait_for_event()? {
                Event::XinputRawButtonRelease(button) if button.detail == 1 => {
                    let at = server.query_pointer(self.root)?.reply()?;
                    tell(Happening::Clicked(at.root_x.into(), at.root_y.into()))
                }
                // A wheel is two buttons, one for each way it turns.
                Event::XinputRawButtonPress(button) if matches!(button.detail, 4 | 5) => {
                    tell(Happening::Scrolled)
                }
                Event::PropertyNotify(change) if change.atom == self.names._NET_ACTIVE_WINDOW => {
                    tell(Happening::CameForward)
                }
                _ => true,
            };
            if !goes_on {
                return Ok(());
            }
        }
    }

    fn active(&self) -> Option<Window> {
        let active = self.numbers(self.root, self.names._NET_ACTIVE_WINDOW, AtomEnum::WINDOW);
        active.first().copied().filter(|window| *window != 0)
    }

    /// Puts the window in front back there if another takes its place in the
    /// next while.
    ///
    /// A browser asked to open a page quietly may still come forward to show
    /// it, over whatever is being typed into. A click or a key that changes
    /// windows is somebody doing it, and is let be.
    pub fn keep_in_front(&self, time: Duration) {
        let Some(front) = self.active() else {
            return;
        };
        let began = Instant::now();
        while began.elapsed() < time {
            std::thread::sleep(Duration::from_millis(15));
            if self.active().is_none_or(|now| now == front) {
                continue;
            }
            if self.idle().is_none_or(|idle| idle < 0.4) {
                return;
            }
            // Asked as the bar with the windows in it asks, whose word is
            // taken for its owner's.
            let ask = xproto::ClientMessageEvent::new(
                32,
                front,
                self.names._NET_ACTIVE_WINDOW,
                [2, 0, 0, 0, 0],
            );
            let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
            let _ = self.server.send_event(false, self.root, to, ask);
            let _ = self.server.flush();
        }
    }

    // MARK: Pictures

    /// A part of the screen in greys, with only the windows of `scene` on it,
    /// on white, and `width` across.
    ///
    /// The windows that may be shown are drawn, and not the ones that may not
    /// taken out. A message that drops down over the corner of the screen, or
    /// a window opened a moment ago, is in nobody's list and so in no picture.
    #[must_use]
    pub fn picture(&self, scene: &Scene, area: Rect, width: usize) -> Option<Greys> {
        drawn(scene, area, width, |window| self.window(window))
    }

    /// One window in greys, whatever is over it.
    fn window(&self, window: &Standing) -> Option<Greys> {
        let id = Window::try_from(window.id).ok()?;
        if let Some(own) = self.composed(id, &window.frame) {
            return Some(own);
        }
        // Without anything that puts windows together, what is over a window
        // is all there is where it is, and is drawn over it here as well.
        self.greys(self.root, &window.frame)
    }

    fn composed(&self, window: Window, frame: &Rect) -> Option<Greys> {
        if !self.is_composed {
            return None;
        }
        // The window that is drawn is the one with the frame round it.
        let mut outer = window;
        loop {
            let tree = self.server.query_tree(outer).ok()?.reply().ok()?;
            if tree.parent == self.root || tree.parent == 0 {
                break;
            }
            outer = tree.parent;
        }
        let corner = self.server.get_geometry(outer).ok()?.reply().ok()?;
        let pixmap = self.server.generate_id().ok()?;
        self.server
            .composite_name_window_pixmap(outer, pixmap)
            .ok()?
            .check()
            .ok()?;
        let border = f64::from(corner.border_width);
        let within = Rect::new(
            frame.x - f64::from(corner.x) + border,
            frame.y - f64::from(corner.y) + border,
            frame.width,
            frame.height,
        );
        let greys = self.greys(pixmap, &within);
        let _ = self.server.free_pixmap(pixmap);
        greys
    }

    /// Part of something that can be drawn on. What is off its edges is
    /// white.
    fn greys(&self, drawable: xproto::Drawable, part: &Rect) -> Option<Greys> {
        let size = self.server.get_geometry(drawable).ok()?.reply().ok()?;
        let whole_of = Rect::new(0.0, 0.0, size.width.into(), size.height.into());
        let there = part.shared(&whole_of)?;
        let image = self
            .server
            .get_image(
                ImageFormat::Z_PIXMAP,
                drawable,
                number(there.x)?,
                number(there.y)?,
                number(there.width)?,
                number(there.height)?,
                !0,
            )
            .ok()?
            .reply()
            .ok()?;
        let (across, down) = (whole(there.width)?, whole(there.height)?);
        // Every screen of the last twenty years has four bytes to a dot.
        if image.data.len() != across * down * 4 {
            return None;
        }
        let is_little = self.server.setup().image_byte_order == xproto::ImageOrder::LSB_FIRST;
        let own = Greys {
            bytes: image
                .data
                .chunks_exact(4)
                .map(|dot| {
                    let (red, green, blue) = if is_little {
                        (dot[2], dot[1], dot[0])
                    } else {
                        (dot[1], dot[2], dot[3])
                    };
                    grey(red, green, blue)
                })
                .collect(),
            width: across,
            height: down,
        };
        let mut out = Greys {
            bytes: vec![255; whole(part.width)? * whole(part.height)?],
            width: whole(part.width)?,
            height: whole(part.height)?,
        };
        put(&mut out, Some(&own), &there, &there, part);
        Some(out)
    }
}

/// A length or a place as the server writes them.
#[allow(clippy::cast_possible_truncation)]
fn number<T: TryFrom<i64>>(length: f64) -> Option<T> {
    T::try_from(length.round() as i64).ok()
}

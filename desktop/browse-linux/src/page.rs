//! The part of a window that shows a page and hears the hands over it.

use crate::keys;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, prelude::*};
use smalt_host::frame::{Canvas, Picture};
use smalt_host::tab::{Deed, Tab};
use std::cell::{Cell, OnceCell, RefCell, RefMut};
use std::time::{Duration, Instant};

/// For so long the bar at the side is seen after something has moved.
const BAR: Duration = Duration::from_millis(900);
const BAR_WIDE: f64 = 14.0;

/// Pixels that GTK draws. It brings them to the graphics processor once.
pub struct Photo {
    texture: gdk::MemoryTexture,
    pixels: glib::Bytes,
}
impl Picture for Photo {
    fn new(wide: i32, high: i32, is_opaque: bool, pixels: Vec<u8>) -> Photo {
        let (form, each) = match is_opaque {
            true => (gdk::MemoryFormat::R8g8b8, 3),
            false => (gdk::MemoryFormat::R8g8b8a8Premultiplied, 4),
        };
        let pixels = glib::Bytes::from_owned(pixels);
        let texture = gdk::MemoryTexture::new(wide, high, form, &pixels, wide as usize * each);
        Photo { texture, pixels }
    }
    fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}
struct Brush<'a>(&'a gtk::Snapshot);
fn rect(r: [f64; 4]) -> graphene::Rect {
    let [x, y, w, h] = r.map(|v| v as f32);
    graphene::Rect::new(x, y, w, h)
}
impl Canvas<Photo> for Brush<'_> {
    fn within(&mut self, to: Option<[f64; 4]>) {
        match to {
            Some(r) => self.0.push_clip(&rect(r)),
            None => self.0.pop(),
        }
    }
    fn picture(&mut self, at: [f64; 4], p: &Photo) {
        self.0.append_texture(&p.texture, &rect(at));
    }
    fn color(&mut self, at: [f64; 4], [r, g, b, a]: [f32; 4]) {
        self.0.append_color(&gdk::RGBA::new(r, g, b, a), &rect(at));
    }
}

type Hears = Box<dyn Fn(&PageView, Vec<Deed>)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct PageView {
        pub tab: OnceCell<RefCell<Tab<Photo>>>,
        pub input: OnceCell<gtk::IMMulticontext>,
        pub bar: OnceCell<gtk::Scrollbar>,
        pub bar_hides: RefCell<Option<glib::SourceId>>,
        /// The bar is only put where the page is.
        pub is_placing: Cell<bool>,
        pub is_ticking: Cell<bool>,
        pub pointer: Cell<(f64, f64)>,
        /// How far down the page was when it last heard of the mouse.
        pub pointed_top: Cell<f64>,
        pub times: Cell<u32>,
        pub icon: RefCell<Option<gdk::Texture>>,
        pub hears: OnceCell<Hears>,
        pub drawn: Cell<u32>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for PageView {
        const NAME: &'static str = "SmaltPage";
        type Type = super::PageView;
        type ParentType = gtk::Widget;
        fn class_init(class: &mut Self::Class) {
            class.set_css_name("page");
            class.set_accessible_role(gtk::AccessibleRole::Document);
        }
    }
    impl ObjectImpl for PageView {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().begins();
        }
        fn dispose(&self) {
            if let Some(id) = self.bar_hides.take() {
                id.remove();
            }
            if let Some(bar) = self.bar.get() {
                bar.unparent();
            }
        }
    }
    impl WidgetImpl for PageView {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            // As much as it is given. The page is asked for what fits there.
            (0, 0, -1, -1)
        }
        fn size_allocate(&self, wide: i32, high: i32, _: i32) {
            if let Some(bar) = self.bar.get().filter(|b| b.is_visible()) {
                let own = bar.measure(gtk::Orientation::Horizontal, -1).1;
                let at = graphene::Point::new((wide - own) as f32, 0.0);
                bar.allocate(own, high, -1, Some(gsk::Transform::new().translate(&at)));
            }
            // Menus over the page are placed by whoever places the page.
            let mut child = self.obj().first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                c.downcast::<gtk::Popover>()
                    .iter()
                    .for_each(|p| p.present());
            }
            self.obj().is_sized();
        }
        fn realize(&self) {
            self.parent_realize();
            let view = self.obj();
            if let Some(surface) = view.native().and_then(|n| n.surface()) {
                let view = view.downgrade();
                surface.connect_scale_notify(move |_| {
                    if let Some(view) = view.upgrade() {
                        view.is_sized();
                        view.queue_draw();
                    }
                });
            }
            self.obj().is_sized();
        }
        fn snapshot(&self, to: &gtk::Snapshot) {
            let view = self.obj();
            let (dots, [x, y]) = view.dots();
            let size = [view.width(), view.height()].map(|v| (f64::from(v) * dots).ceil());
            self.drawn.set(self.drawn.get() + 1);
            to.save();
            // From here on one is one dot of the display, and begins on one.
            to.scale(1.0 / dots as f32, 1.0 / dots as f32);
            to.translate(&graphene::Point::new(x as f32, y as f32));
            if let Some(tab) = self.tab.get() {
                let tab = tab.borrow();
                tab.frame.draw(size, dots * tab.unit(), &mut Brush(to));
            }
            to.restore();
            if let Some(bar) = self.bar.get() {
                view.snapshot_child(bar, to);
            }
        }
    }
}
glib::wrapper! {
    pub struct PageView(ObjectSubclass<imp::PageView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}
impl PageView {
    /// `hears` is told what is to be done for the page.
    pub fn new(tab: Tab<Photo>, hears: impl Fn(&PageView, Vec<Deed>) + 'static) -> PageView {
        let view: PageView = glib::Object::new();
        let _ = view.imp().tab.set(RefCell::new(tab));
        let _ = view.imp().hears.set(Box::new(hears));
        view
    }
    pub fn tab(&self) -> RefMut<'_, Tab<Photo>> {
        self.imp()
            .tab
            .get()
            .expect("it has one from the beginning")
            .borrow_mut()
    }
    pub fn does(&self, deeds: Vec<Deed>) {
        if let Some(hears) = self.imp().hears.get() {
            hears(self, deeds);
        }
    }
    pub fn icon(&self) -> &RefCell<Option<gdk::Texture>> {
        &self.imp().icon
    }
    pub fn pointer(&self) -> gdk::Rectangle {
        let (x, y) = self.imp().pointer.get();
        gdk::Rectangle::new(x as i32, y as i32, 1, 1)
    }
    /// How often it was drawn. For checks.
    pub fn drawn(&self) -> u32 {
        self.imp().drawn.get()
    }

    fn begins(&self) {
        self.set_focusable(true);
        self.set_hexpand(true);
        self.set_vexpand(true);
        self.set_overflow(gtk::Overflow::Hidden);
        self.add_css_class("smalt-page");
        let place = gtk::Adjustment::default();
        let bar = gtk::Scrollbar::new(gtk::Orientation::Vertical, Some(&place));
        bar.set_visible(false);
        bar.set_parent(self);
        let _ = self.imp().bar.set(bar);
        let view = self.downgrade();
        place.connect_value_changed(move |a| {
            let Some(view) = view.upgrade() else { return };
            if !view.imp().is_placing.get() {
                view.tab().glide.ends();
                view.tab().scrolls_to(a.value(), Instant::now());
                view.moves();
            }
        });
        self.hears_mouse();
        self.hears_wheel();
        self.hears_keys();
    }

    // ---- How it is seen ----

    /// How many dots the display has for each of ours, and how far the next
    /// whole one is from our corner.
    fn dots(&self) -> (f64, [f64; 2]) {
        let native = self.native();
        let surface = native.as_ref().and_then(|n| n.surface());
        let dots = surface.map_or(1.0, |s| s.scale());
        let corner = native.and_then(|n| {
            let (x, y) = n.surface_transform();
            let at = self.compute_point(&n, &graphene::Point::zero())?;
            Some([f64::from(at.x()) + x, f64::from(at.y()) + y])
        });
        let off = corner
            .unwrap_or_default()
            .map(|v| (v * dots).round() - v * dots);
        (dots, off)
    }
    fn is_sized(&self) {
        if let Some(tab) = self.imp().tab.get() {
            let (wide, high) = (f64::from(self.width()), f64::from(self.height()));
            tab.borrow_mut().is_sized(wide, high, self.dots().0);
        }
    }
    /// There is something new to see.
    pub fn is_new(&self) {
        let was = self.imp().bar.get().map(|b| b.adjustment().value());
        self.queue_draw();
        let top = self.tab().frame.top;
        self.places_bar(was != Some(top));
        if let Some(clock) = self.frame_clock() {
            let (every, mut at) = clock.refresh_info(clock.frame_time());
            if at == 0 {
                at = clock.frame_time();
            }
            self.tab().beats(every * 1000, at * 1000, Instant::now());
        }
        // Where it stands has to be said for the first time too.
        self.goes_on();
    }
    fn places_bar(&self, is_shown: bool) {
        let imp = self.imp();
        let Some(bar) = imp.bar.get() else { return };
        let tab = self.tab();
        let Some(p) = &tab.frame.plan else { return };
        let (top, page, high) = (tab.frame.top, p.size[1], p.high.max(p.size[1]));
        let can_move = tab.frame.end() > 0.0 && !tab.frame.is_locked();
        drop(tab);
        imp.is_placing.set(true);
        bar.adjustment()
            .configure(top, 0.0, high, 40.0, page * 0.875, page);
        imp.is_placing.set(false);
        if !can_move {
            bar.set_visible(false);
        } else if is_shown {
            self.shows_bar();
        }
    }
    fn shows_bar(&self) {
        let imp = self.imp();
        let Some(bar) = imp.bar.get() else { return };
        bar.set_visible(true);
        if let Some(id) = imp.bar_hides.take() {
            id.remove();
        }
        let view = self.downgrade();
        let id = glib::timeout_add_local(BAR, move || {
            let Some(view) = view.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let bar = view.imp().bar.get().expect("it has one from the beginning");
            let held = gtk::StateFlags::PRELIGHT | gtk::StateFlags::ACTIVE;
            if bar.state_flags().intersects(held) {
                return glib::ControlFlow::Continue;
            }
            bar.set_visible(false);
            view.imp().bar_hides.take();
            glib::ControlFlow::Break
        });
        imp.bar_hides.replace(Some(id));
    }
    /// Somebody has scrolled.
    fn moves(&self) {
        self.queue_draw();
        self.places_bar(true);
        self.goes_on();
    }
    /// Goes on with each picture of the display for as long as there is need.
    fn goes_on(&self) {
        if self.imp().is_ticking.replace(true) {
            return;
        }
        self.add_tick_callback(|view, _| {
            let was = view.tab().frame.top;
            let goes_on = view.tab().goes_on(Instant::now());
            if view.tab().frame.top != was {
                view.queue_draw();
                view.places_bar(true);
            }
            if goes_on {
                return glib::ControlFlow::Continue;
            }
            view.imp().is_ticking.set(false);
            // The mouse may be over something else now.
            let (at, top) = (view.imp().pointer.get(), view.tab().frame.top);
            if view.imp().pointed_top.replace(top) != top && at != (0.0, 0.0) {
                view.tab().mouse_moves(at);
            }
            glib::ControlFlow::Break
        });
    }

    // ---- Hands ----

    fn hears_mouse(&self) {
        let motion = gtk::EventControllerMotion::new();
        let view = self.downgrade();
        motion.connect_motion(move |_, x, y| {
            let Some(view) = view.upgrade() else { return };
            if view.imp().pointer.replace((x, y)) != (x, y) {
                if x > f64::from(view.width()) - BAR_WIDE {
                    view.places_bar(true);
                }
                view.tab().mouse_moves((x, y));
                let top = view.tab().frame.top;
                view.imp().pointed_top.set(top);
            }
        });
        self.add_controller(motion);

        let click = gtk::GestureClick::builder().button(0).build();
        let view = self.downgrade();
        click.connect_pressed(move |g, times, x, y| {
            let Some(view) = view.upgrade() else { return };
            view.grab_focus();
            view.imp().pointer.set((x, y));
            view.imp().times.set(times.max(1) as u32);
            view.tab().glide.ends();
            match g.current_button() {
                gdk::BUTTON_SECONDARY => view.tab().wants_menu((x, y)),
                8 => view.tab().steps(-1),
                9 => view.tab().steps(1),
                n => view.presses(true, (x, y), n, g.current_event_state()),
            }
        });
        let view = self.downgrade();
        click.connect_released(move |g, _, x, y| {
            let Some(view) = view.upgrade() else { return };
            if let n @ 1..=2 = g.current_button() {
                view.presses(false, (x, y), n, g.current_event_state());
            }
        });
        self.add_controller(click);
    }
    fn presses(&self, is_down: bool, at: (f64, f64), button: u32, held: gdk::ModifierType) {
        let (times, held) = (self.imp().times.get(), keys::held(held));
        self.tab().presses(is_down, at, times, button - 1, &held);
    }
    fn hears_wheel(&self) {
        use gtk::EventControllerScrollFlags as Flags;
        let wheel = gtk::EventControllerScroll::new(Flags::BOTH_AXES | Flags::KINETIC);
        let view = self.downgrade();
        wheel.connect_scroll(move |c, x, y| {
            let Some(view) = view.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let has = |m| c.current_event_state().contains(m);
            if has(gdk::ModifierType::CONTROL_MASK) {
                let _ = view.activate_action(
                    if y < 0.0 {
                        "win.zoom-in"
                    } else {
                        "win.zoom-out"
                    },
                    None,
                );
                return glib::Propagation::Stop;
            }
            let is_wheel = c.unit() == gdk::ScrollUnit::Wheel;
            // As far as a turn goes elsewhere on the desktop.
            let each = match is_wheel {
                true => f64::from(view.height()).powf(2.0 / 3.0),
                false => 1.0,
            };
            let by = match has(gdk::ModifierType::SHIFT_MASK) && x == 0.0 {
                true => (y * each, 0.0),
                false => (x * each, y * each),
            };
            let is_still = gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations());
            let at = view.imp().pointer.get();
            view.tab()
                .wheel(at, by, is_wheel && !is_still, Instant::now());
            view.moves();
            glib::Propagation::Stop
        });
        let view = self.downgrade();
        wheel.connect_decelerate(move |_, x, y| {
            let Some(view) = view.upgrade() else { return };
            if y.abs() > x.abs() {
                view.tab().is_pushed(y * 1000.0, Instant::now());
                view.goes_on();
            }
        });
        self.add_controller(wheel);
    }
    fn hears_keys(&self) {
        let input = gtk::IMMulticontext::new();
        // A word that is still being put together is seen in the window of the
        // input method, as there is no place for it in the page yet.
        input.set_use_preedit(false);
        input.set_client_widget(Some(self));
        let view = self.downgrade();
        input.connect_commit(move |_, text| {
            if let Some(view) = view.upgrade() {
                view.tab().types(text);
            }
        });
        let key = gtk::EventControllerKey::new();
        key.set_im_context(Some(&input));
        let view = self.downgrade();
        key.connect_key_pressed(move |_, key, _, state| {
            let is_ours = view.upgrade().is_some_and(|v| v.key(key, state));
            is_ours.into()
        });
        self.add_controller(key);
        let focus = gtk::EventControllerFocus::new();
        let (i, view) = (input.clone(), self.downgrade());
        focus.connect_enter(move |_| {
            i.focus_in();
            if let Some(view) = view.upgrade() {
                i.set_cursor_location(&view.pointer());
            }
        });
        let i = input.clone();
        focus.connect_leave(move |_| i.focus_out());
        self.add_controller(focus);
        let _ = self.imp().input.set(input);
    }
    fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        self.tab().glide.ends();
        if let Some(name) = keys::name(key) {
            self.tab().key(name, &keys::held(state));
            return true;
        }
        let others = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK;
        if !state.intersects(others) {
            return false;
        }
        match keys::with_ctrl(key, state) {
            Some((letter, _))
                if letter == "v" && state.contains(gdk::ModifierType::CONTROL_MASK) =>
            {
                self.pastes()
            }
            Some((letter, held)) => self.tab().key(&letter, &held),
            None => return false,
        }
        true
    }
    pub fn pastes(&self) {
        let (view, from) = (self.clone(), self.clipboard());
        glib::spawn_future_local(async move {
            if let Ok(Some(text)) = from.read_text_future().await {
                view.tab().types(&text);
            }
        });
    }
    /// What the page does with the keys that somebody edits with.
    pub fn edits(&self, letter: char) {
        match letter {
            'v' => self.pastes(),
            _ => self.tab().key(&letter.to_string(), "m"),
        }
        self.grab_focus();
    }
}

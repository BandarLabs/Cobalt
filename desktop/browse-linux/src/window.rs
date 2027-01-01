//! A window: its bars, its tabs, and what it does for the page that is seen.

use crate::browser::{Browser, Download, Profile, State};
use crate::page::PageView;
use crate::{dialogs, picks};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use smalt_host::address::{address, host, Search};
use smalt_host::library::{rest_of, Entry, Tabs};
use smalt_host::menu::{Act, Where};
use smalt_host::tab::{Deed, Pointer};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How much larger or smaller each step makes a page.
const STEP: f64 = 1.1;

/// What can be done in a window, and the keys for it.
const ACTIONS: &[(&str, &[&str])] = &[
    ("new-tab", &["<Ctrl>t"]),
    ("new-window", &["<Ctrl>n"]),
    ("new-private-window", &["<Ctrl><Shift>n", "<Ctrl><Shift>p"]),
    ("reopen-tab", &["<Ctrl><Shift>t"]),
    ("close-tab", &["<Ctrl>w", "<Ctrl>F4"]),
    ("location", &["<Ctrl>l", "<Alt>d", "F6"]),
    ("back", &["<Alt>Left", "<Ctrl>bracketleft"]),
    ("forward", &["<Alt>Right", "<Ctrl>bracketright"]),
    ("reload", &["<Ctrl>r", "F5"]),
    ("stop", &["<Ctrl>period"]),
    ("find", &["<Ctrl>f"]),
    ("find-next", &["<Ctrl>g", "F3"]),
    ("find-previous", &["<Ctrl><Shift>g", "<Shift>F3"]),
    ("zoom-in", &["<Ctrl>plus", "<Ctrl>equal", "<Ctrl>KP_Add"]),
    ("zoom-out", &["<Ctrl>minus", "<Ctrl>KP_Subtract"]),
    ("zoom-reset", &["<Ctrl>0", "<Ctrl>KP_0"]),
    ("reader", &["<Ctrl><Shift>r"]),
    ("source", &["<Ctrl>u"]),
    ("bookmark", &["<Ctrl>d"]),
    ("bookmarks", &["<Ctrl><Shift>o"]),
    ("history", &["<Ctrl>h", "<Ctrl>y"]),
    ("downloads", &["<Ctrl>j"]),
    ("copy-address", &["<Ctrl><Shift>c"]),
    ("location-share", &[]),
    ("report", &["<Ctrl><Shift>i"]),
    ("fullscreen", &["F11"]),
    ("shortcuts", &["<Ctrl>question"]),
    ("about", &[]),
];
/// What the keys are for, in words, for whoever looks them up.
pub const KEYS: &[(&str, &[(&str, &str)])] = &[
    (
        "Tabs and Windows",
        &[
            ("new-tab", "New tab"),
            ("close-tab", "Close tab"),
            ("reopen-tab", "Reopen closed tab"),
            ("new-window", "New window"),
            ("new-private-window", "New private window"),
            ("fullscreen", "Full screen"),
        ],
    ),
    (
        "Pages",
        &[
            ("location", "Search or enter an address"),
            ("back", "Back"),
            ("forward", "Forward"),
            ("reload", "Reload"),
            ("stop", "Stop loading"),
            ("find", "Find in page"),
            ("find-next", "Find next"),
            ("find-previous", "Find previous"),
            ("zoom-in", "Zoom in"),
            ("zoom-out", "Zoom out"),
            ("zoom-reset", "Actual size"),
            ("reader", "Reader mode"),
            ("source", "View source"),
        ],
    ),
    (
        "Library",
        &[
            ("bookmark", "Bookmark this page"),
            ("bookmarks", "Bookmarks"),
            ("history", "History"),
            ("downloads", "Downloads"),
            ("copy-address", "Copy address"),
        ],
    ),
];
pub fn key_of(action: &str) -> &'static str {
    let found = ACTIONS.iter().find(|a| a.0 == action);
    found.and_then(|a| a.1.first()).copied().unwrap_or("")
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Window {
        pub profile: OnceCell<Rc<Profile>>,
        pub tabs: adw::TabView,
        pub bars: adw::ToolbarView,
        pub field: gtk::Entry,
        pub offers: gtk::Popover,
        pub offered: gtk::ListBox,
        pub entries: RefCell<Vec<Entry>>,
        /// What somebody has typed, without what was offered for the rest.
        pub typed: RefCell<String>,
        pub is_filling: Cell<bool>,
        pub reload: gtk::Button,
        pub star: gtk::Button,
        pub saved: gtk::MenuButton,
        pub downloads: gtk::ListBox,
        pub find_bar: gtk::SearchBar,
        pub find: gtk::SearchEntry,
        pub found: gtk::Label,
        pub over: gtk::Revealer,
        pub over_name: gtk::Label,
        pub stopped: adw::Banner,
        pub hint: gtk::Label,
        pub toasts: adw::ToastOverlay,
        pub toast: RefCell<Option<adw::Toast>>,
        /// The page has all of the screen, and not only the window.
        pub is_filled: Cell<bool>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Window {
        const NAME: &'static str = "SmaltWindow";
        type Type = super::Window;
        type ParentType = adw::ApplicationWindow;
    }
    impl ObjectImpl for Window {
        fn dispose(&self) {
            self.offers.unparent();
        }
    }
    impl WidgetImpl for Window {}
    impl WindowImpl for Window {
        fn close_request(&self) -> glib::Propagation {
            self.obj().is_left();
            self.parent_close_request()
        }
    }
    impl ApplicationWindowImpl for Window {}
    impl AdwApplicationWindowImpl for Window {}
}
glib::wrapper! {
    pub struct Window(ObjectSubclass<imp::Window>)
        @extends adw::ApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
                    gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

fn button(icon: &str, title: &str, action: &str) -> gtk::Button {
    let b = gtk::Button::builder().icon_name(icon).tooltip_text(title);
    b.action_name(action).focus_on_click(false).build()
}
fn menu(groups: &[&[(&str, &str)]]) -> gio::Menu {
    let all = gio::Menu::new();
    for group in groups {
        let part = gio::Menu::new();
        for (title, action) in *group {
            part.append(Some(title), Some(action));
        }
        all.append_section(None, &part);
    }
    all
}

impl Window {
    pub fn new(app: &adw::Application, profile: Rc<Profile>) -> Window {
        let w: Window = glib::Object::builder()
            .property("application", app)
            .property("title", "Smalt")
            .property("default-width", 1280)
            .property("default-height", 860)
            .property("width-request", 360)
            .property("height-request", 300)
            .build();
        if profile.is_private {
            w.add_css_class("smalt-private");
        }
        let _ = w.imp().profile.set(profile);
        for (name, keys) in ACTIONS {
            app.set_accels_for_action(&format!("win.{name}"), keys);
        }
        w.acts();
        w.builds();
        w.hears_tabs();
        w.hears_field();
        w
    }
    pub fn profile(&self) -> &Rc<Profile> {
        self.imp()
            .profile
            .get()
            .expect("it has one from the beginning")
    }
    /// The page that is seen.
    pub fn view(&self) -> Option<PageView> {
        let page = self.imp().tabs.selected_page()?;
        page.child().downcast().ok()
    }
    fn views(&self) -> Vec<PageView> {
        let tabs = &self.imp().tabs;
        let all = (0..tabs.n_pages()).map(|n| tabs.nth_page(n).child());
        all.filter_map(|c| c.downcast().ok()).collect()
    }

    // ---- How it is built ----

    fn builds(&self) {
        let imp = self.imp();
        let is_private = self.profile().is_private;
        let head = adw::HeaderBar::new();
        head.pack_start(&button("go-previous-symbolic", "Back", "win.back"));
        head.pack_start(&button("go-next-symbolic", "Forward", "win.forward"));
        imp.reload.set_icon_name("view-refresh-symbolic");
        imp.reload.set_focus_on_click(false);
        imp.reload.set_action_name(Some("win.reload"));
        head.pack_start(&imp.reload);

        let more = menu(&[
            &[
                ("New Tab", "win.new-tab"),
                ("New Window", "win.new-window"),
                ("New Private Window", "win.new-private-window"),
                ("Reopen Closed Tab", "win.reopen-tab"),
            ],
            &[
                ("Zoom In", "win.zoom-in"),
                ("Zoom Out", "win.zoom-out"),
                ("Actual Size", "win.zoom-reset"),
            ],
            &[("Find in Page…", "win.find"), ("Reader Mode", "win.reader")],
            &[("Bookmarks", "win.bookmarks"), ("History", "win.history")],
            &[
                ("Report a Problem…", "win.report"),
                ("Keyboard Shortcuts", "win.shortcuts"),
                ("About Smalt", "win.about"),
            ],
        ]);
        let burger = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text("Menu")
            .menu_model(&more)
            .primary(true)
            .build();
        head.pack_end(&burger);
        imp.saved.set_icon_name("folder-download-symbolic");
        imp.saved.set_tooltip_text(Some("Downloads"));
        imp.saved.set_popover(Some(&self.downloads_popover()));
        // There is nothing in it until something was saved.
        imp.saved
            .set_visible(!self.profile().downloads.borrow().is_empty());
        head.pack_end(&imp.saved);
        imp.star.set_focus_on_click(false);
        imp.star.set_action_name(Some("win.bookmark"));
        head.pack_end(&imp.star);

        let hint = match is_private {
            true => "Private window: search or enter an address",
            false => "Search or enter an address",
        };
        imp.field.set_placeholder_text(Some(hint));
        imp.field.add_css_class("smalt-address");
        imp.field.set_hexpand(true);
        imp.field.set_input_purpose(gtk::InputPurpose::Url);
        imp.field.set_max_length(8192);
        let middle = adw::Clamp::builder()
            .maximum_size(760)
            .tightening_threshold(560);
        let middle = middle.child(&imp.field).hexpand(true).build();
        head.set_title_widget(Some(&middle));
        imp.offered.add_css_class("navigation-sidebar");
        imp.offered.set_selection_mode(gtk::SelectionMode::Single);
        imp.offers.set_child(Some(&imp.offered));
        imp.offers.set_parent(&imp.field);
        imp.offers.set_autohide(false);
        imp.offers.set_has_arrow(false);
        imp.offers.set_position(gtk::PositionType::Bottom);

        let strip = adw::TabBar::builder().view(&imp.tabs).build();
        strip.set_end_action_widget(Some(&button("tab-new-symbolic", "New Tab", "win.new-tab")));
        self.builds_find();
        let over_row = gtk::Box::builder()
            .spacing(6)
            .margin_start(10)
            .margin_end(4)
            .build();
        imp.over_name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.over_name.set_hexpand(true);
        imp.over_name.set_xalign(0.0);
        let shut = button("window-close-symbolic", "Close This Window of the Page", "");
        shut.add_css_class("flat");
        let w = self.downgrade();
        shut.connect_clicked(move |_| {
            if let Some(view) = w.upgrade().and_then(|w| w.view()) {
                view.tab().closes_over();
            }
        });
        over_row.append(&imp.over_name);
        over_row.append(&shut);
        imp.over.set_child(Some(&over_row));
        imp.stopped.set_button_label(Some("Reload"));
        imp.stopped.set_action_name(Some("win.reload"));

        for bar in [
            head.upcast_ref::<gtk::Widget>(),
            strip.upcast_ref(),
            imp.find_bar.upcast_ref(),
            imp.over.upcast_ref(),
            imp.stopped.upcast_ref(),
        ] {
            imp.bars.add_top_bar(bar);
        }
        imp.hint.add_css_class("smalt-hint");
        imp.hint.set_halign(gtk::Align::Start);
        imp.hint.set_valign(gtk::Align::End);
        imp.hint.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        imp.hint.set_max_width_chars(100);
        imp.hint.set_can_target(false);
        imp.hint.set_visible(false);
        let page = gtk::Overlay::new();
        page.set_child(Some(&imp.tabs));
        page.add_overlay(&imp.hint);
        imp.toasts.set_child(Some(&page));
        imp.bars.set_content(Some(&imp.toasts));
        self.set_content(Some(&imp.bars));

        // On the whole screen the bars come when the mouse is at its edge.
        let edge = gtk::EventControllerMotion::new();
        edge.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = self.downgrade();
        edge.connect_motion(move |_, _, y| {
            let Some(w) = w.upgrade().filter(|w| w.is_fullscreen()) else {
                return;
            };
            let bars = &w.imp().bars;
            if y < 2.0 && !w.imp().is_filled.get() {
                bars.set_reveal_top_bars(true);
            } else if y > f64::from(bars.top_bar_height()) + 30.0
                && !w.imp().find_bar.is_search_mode()
            {
                bars.set_reveal_top_bars(false);
            }
        });
        self.add_controller(edge);
        self.connect_fullscreened_notify(|w| {
            let is_full = w.is_fullscreen();
            w.imp().bars.set_reveal_top_bars(!is_full);
            if !is_full && w.imp().is_filled.replace(false) {
                if let Some(view) = w.view() {
                    view.tab().leaves_whole_screen();
                }
            }
        });
        self.connect_suspended_notify(|w| w.looks_what_is_seen());
    }
    fn builds_find(&self) {
        let imp = self.imp();
        let row = gtk::Box::builder().spacing(6).build();
        imp.find.set_placeholder_text(Some("Find in page"));
        imp.find.set_search_delay(60);
        imp.find.set_width_chars(28);
        imp.found.add_css_class("smalt-found");
        imp.found.add_css_class("dim-label");
        row.append(&imp.find);
        row.append(&imp.found);
        row.append(&button("go-up-symbolic", "Previous", "win.find-previous"));
        row.append(&button("go-down-symbolic", "Next", "win.find-next"));
        imp.find_bar.set_child(Some(&row));
        imp.find_bar.connect_entry(&imp.find);
        imp.find_bar.set_show_close_button(true);
        let looks = |by| {
            let w = self.downgrade();
            move |_: &gtk::SearchEntry| _ = w.upgrade().map(|w| w.looks(by))
        };
        let w = self.downgrade();
        imp.find.connect_search_changed(move |_| {
            // It is also changed when the bar goes away.
            if let Some(w) = w.upgrade().filter(|w| w.imp().find_bar.is_search_mode()) {
                w.looks(0);
            }
        });
        imp.find.connect_activate(looks(1));
        imp.find.connect_next_match(looks(1));
        imp.find.connect_previous_match(looks(-1));
        let w = self.downgrade();
        imp.find_bar.connect_search_mode_enabled_notify(move |bar| {
            let Some(view) = w.upgrade().and_then(|w| w.view()) else {
                return;
            };
            if !bar.is_search_mode() {
                view.tab().finds("", 0);
                view.grab_focus();
            }
        });
    }
    fn looks(&self, by: i32) {
        let imp = self.imp();
        if !imp.find_bar.is_search_mode() {
            imp.find_bar.set_search_mode(true);
            imp.find.grab_focus();
        }
        if let Some(view) = self.view() {
            view.tab().finds(&imp.find.text(), by);
        }
    }

    // ---- Tabs ----

    fn hears_tabs(&self) {
        let imp = self.imp();
        let w = self.downgrade();
        imp.tabs.connect_selected_page_notify(move |_| {
            let Some(w) = w.upgrade() else { return };
            w.imp().find_bar.set_search_mode(false);
            w.imp().hint.set_visible(false);
            w.imp().over.set_reveal_child(false);
            w.imp().stopped.set_revealed(false);
            w.looks_what_is_seen();
            w.shows();
            Browser::get().notes_tabs(None);
        });
        let w = self.downgrade();
        imp.tabs.connect_close_page(move |tabs, page| {
            if let (Some(w), Ok(view)) = (w.upgrade(), page.child().downcast::<PageView>()) {
                w.profile().closes(&view);
            }
            tabs.close_page_finish(page, true);
            glib::Propagation::Stop
        });
        let w = self.downgrade();
        imp.tabs.connect_page_detached(move |tabs, _, _| {
            let Some(w) = w.upgrade().filter(|_| tabs.n_pages() == 0) else {
                return;
            };
            // Not while the tab is on its way to another window.
            glib::idle_add_local_once(move || {
                if w.imp().tabs.n_pages() == 0 {
                    w.close();
                }
            });
        });
        // One that was pulled out of the strip gets a window of its own.
        let w = self.downgrade();
        imp.tabs.connect_create_window(move |_| {
            let w = w.upgrade()?;
            let new = Browser::get().window(w.profile().is_private);
            new.present();
            Some(new.imp().tabs.clone())
        });
    }
    fn page_of(&self, view: &PageView) -> Option<adw::TabPage> {
        let tabs = &self.imp().tabs;
        let all = (0..tabs.n_pages()).map(|n| tabs.nth_page(n));
        all.into_iter()
            .find(|p| p.child() == *view.upcast_ref::<gtk::Widget>())
    }
    fn adds(&self, before: Option<(&str, &str)>, is_behind: bool) -> PageView {
        let view = self.profile().new_view(before, |view, deeds| {
            // It may be in another window by now.
            if let Some(w) = view.root().and_then(|r| r.downcast::<Window>().ok()) {
                w.does(view, deeds);
            }
        });
        let tabs = &self.imp().tabs;
        let page = match (self.view().is_some(), before) {
            (true, None) => tabs.add_page(&view, tabs.selected_page().as_ref()),
            _ => tabs.append(&view),
        };
        page.set_title(view.tab().title());
        if is_behind {
            view.tab().is_seen(false);
        } else {
            tabs.set_selected_page(&page);
        }
        view
    }
    /// Opens something in a tab of its own, or a tab with nothing in it yet.
    pub fn opens(&self, url: Option<&str>, ticket: &str, is_behind: bool) {
        let view = self.adds(None, is_behind);
        match url {
            Some(url) => {
                view.tab().goes(url, ticket);
                if !is_behind {
                    view.grab_focus();
                }
            }
            None => self.wants_address(),
        }
        self.shows();
    }
    pub fn restores(&self, all: &Tabs) {
        for url in &all.urls {
            let title = {
                let library = self.profile().library.borrow();
                let known = library.history.iter().find(|e| e.url == *url);
                known.map_or(String::new(), |e| e.title.clone())
            };
            self.adds(Some((url, &title)), true);
        }
        let tabs = &self.imp().tabs;
        let front = i32::try_from(all.front)
            .unwrap_or(0)
            .clamp(0, tabs.n_pages() - 1);
        tabs.set_selected_page(&tabs.nth_page(front));
        self.looks_what_is_seen();
    }
    pub fn open_tabs(&self) -> Tabs {
        let (mut urls, mut front) = (Vec::new(), 0);
        let seen = self.view();
        for view in self.views() {
            let url = view.tab().trail.url().to_string();
            if url.is_empty() {
                continue;
            }
            if Some(&view) == seen.as_ref() {
                front = urls.len();
            }
            urls.push(url);
        }
        Tabs { urls, front }
    }
    fn looks_what_is_seen(&self) {
        let seen = self.view().filter(|_| !self.is_suspended());
        for view in self.views() {
            view.tab().is_seen(Some(&view) == seen.as_ref());
        }
    }
    fn is_left(&self) {
        Browser::get().notes_tabs(Some(self));
        for view in self.views() {
            self.profile().closes(&view);
        }
    }

    // ---- The address ----

    fn hears_field(&self) {
        let imp = self.imp();
        let w = self.downgrade();
        imp.field
            .connect_changed(move |_| _ = w.upgrade().map(|w| w.is_typed()));
        let w = self.downgrade();
        imp.field
            .connect_activate(move |_| _ = w.upgrade().map(|w| w.goes_there()));
        let w = self.downgrade();
        imp.offered.connect_row_activated(move |_, row| {
            let Some(w) = w.upgrade() else { return };
            let url = w
                .imp()
                .entries
                .borrow()
                .get(row.index() as usize)
                .map(|e| e.url.clone());
            if let Some(url) = url {
                w.goes(&url);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let w = self.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(w) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::Down | gdk::Key::Up if w.imp().offers.is_visible() => {
                    w.chooses_offer(if key == gdk::Key::Down { 1 } else { -1 });
                }
                gdk::Key::Escape => w.leaves_field(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        imp.field.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        let w = self.downgrade();
        focus.connect_enter(move |_| {
            // All of it is marked once the click that came here is over.
            let w = w.clone();
            glib::idle_add_local_once(move || {
                if let Some(w) = w.upgrade() {
                    w.imp().field.select_region(0, -1);
                }
            });
        });
        let w = self.downgrade();
        focus.connect_leave(move |_| {
            if let Some(w) = w.upgrade() {
                w.imp().offers.popdown();
                w.shows();
            }
        });
        imp.field.add_controller(focus);
    }
    fn is_writing(&self) -> bool {
        let focus = gtk::prelude::GtkWindowExt::focus(self);
        focus.is_some_and(|f| f.is_ancestor(&self.imp().field))
    }
    fn fills(&self, text: &str) {
        let imp = self.imp();
        imp.is_filling.set(true);
        imp.field.set_text(text);
        imp.is_filling.set(false);
    }
    fn is_typed(&self) {
        let imp = self.imp();
        if imp.is_filling.get() || !self.is_writing() {
            return;
        }
        let text = imp.field.text().to_string();
        let was = imp.typed.replace(text.clone());
        let found = self.profile().library.borrow_mut().meant(&text);
        // The rest of a name is offered only to whoever goes on writing.
        let goes_on = text.len() > was.len() && text.starts_with(&was);
        let is_at_end = imp.field.position() + 1 >= text.chars().count() as i32;
        if let Some(rest) = rest_of(&text, &found).filter(|_| goes_on && is_at_end) {
            let w = self.downgrade();
            // Not before the field is done with the letter itself.
            glib::idle_add_local_once(move || {
                let Some(w) = w.upgrade() else { return };
                if w.imp().field.text() == text && w.is_writing() {
                    w.fills(&format!("{text}{rest}"));
                    w.imp().field.select_region(text.chars().count() as i32, -1);
                }
            });
        }
        self.offers(found);
    }
    fn offers(&self, found: Vec<Entry>) {
        let imp = self.imp();
        imp.offered.remove_all();
        for e in &found {
            let row = gtk::Box::builder().spacing(8).build();
            let title = if e.title.is_empty() {
                host(&e.url)
            } else {
                &e.title
            };
            let (title, url) = (
                gtk::Label::new(Some(title)),
                gtk::Label::new(Some(&short(&e.url))),
            );
            for (label, chars) in [(&title, 44), (&url, 40)] {
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                label.set_max_width_chars(chars);
                label.set_single_line_mode(true);
            }
            url.add_css_class("dim-label");
            url.add_css_class("caption");
            row.append(&title);
            row.append(&url);
            imp.offered.append(&row);
        }
        imp.offered.unselect_all();
        imp.offers.set_size_request(imp.field.width(), -1);
        let is_any = !found.is_empty();
        imp.entries.replace(found);
        if is_any {
            imp.offers.popup();
        } else {
            imp.offers.popdown();
        }
    }
    fn chooses_offer(&self, by: i32) {
        let imp = self.imp();
        let n = imp.entries.borrow().len() as i32;
        let now = imp.offered.selected_row().map_or(-1, |r| r.index());
        // One more than there are, which is what was typed.
        let to = (now + 1 + by).rem_euclid(n + 1) - 1;
        let row = imp.offered.row_at_index(to);
        imp.offered.select_row(row.as_ref());
        let url = imp.entries.borrow().get(to as usize).map(|e| e.url.clone());
        self.fills(&url.unwrap_or_else(|| imp.typed.borrow().clone()));
        imp.field.set_position(-1);
    }
    fn goes_there(&self) {
        match address(&self.imp().field.text(), Search::default()) {
            Some(url) => self.goes(&url),
            None => self.says_for_a_moment("Enter a web address or search term"),
        }
    }
    fn goes(&self, url: &str) {
        self.imp().offers.popdown();
        let Some(view) = self.view() else { return };
        view.tab().goes(url, "");
        view.grab_focus();
        self.fills(url);
    }
    fn leaves_field(&self) {
        if let Some(view) = self.view() {
            view.grab_focus();
        }
        self.shows();
    }
    fn wants_address(&self) {
        self.imp().typed.take();
        self.imp().field.grab_focus();
    }

    // ---- What is done for a page ----

    /// The name, the address and the buttons as they are now.
    pub fn shows(&self) {
        let imp = self.imp();
        let Some(view) = self.view() else { return };
        let (url, title, is_loading, back, on) = {
            let tab = view.tab();
            let t = &tab.trail;
            (
                t.url().to_string(),
                tab.title().to_string(),
                tab.is_loading,
                t.can_go_back(),
                t.can_go_on(),
            )
        };
        self.set_title(Some(&title));
        if !self.is_writing() {
            self.fills(&url);
        }
        let can = |name: &str, yes| {
            let action = self.lookup_action(name);
            let action = action.and_downcast::<gio::SimpleAction>();
            action.into_iter().for_each(|a| a.set_enabled(yes));
        };
        let is_any = !url.is_empty();
        can("back", back);
        can("forward", on);
        can("reload", is_any && !is_loading);
        can("stop", is_loading);
        can("reopen-tab", !self.profile().closed.borrow().is_empty());
        for name in ["bookmark", "reader", "copy-address", "report"] {
            can(name, is_any);
        }
        can("source", url.starts_with("https://"));
        let (icon, tip, action) = match is_loading {
            true => ("process-stop-symbolic", "Stop", "win.stop"),
            false => ("view-refresh-symbolic", "Reload", "win.reload"),
        };
        imp.reload.set_icon_name(icon);
        imp.reload.set_tooltip_text(Some(tip));
        imp.reload.set_action_name(Some(action));
        let (icon, tip) = match self.profile().library.borrow().is_marked(&url) {
            true => ("starred-symbolic", "Remove Bookmark"),
            false => ("non-starred-symbolic", "Bookmark This Page"),
        };
        imp.star.set_icon_name(icon);
        imp.star.set_tooltip_text(Some(tip));
    }
    fn says(&self, what: &str) {
        self.imp().hint.set_text(what);
        self.imp().hint.set_visible(!what.is_empty());
    }
    /// The same of something that nobody takes back.
    fn says_for_a_moment(&self, what: &str) {
        self.says(what);
        let (w, what) = (self.downgrade(), what.to_string());
        glib::timeout_add_local_once(Duration::from_secs(3), move || {
            if let Some(w) = w.upgrade().filter(|w| w.imp().hint.text() == what) {
                w.says("");
            }
        });
    }
    fn does(&self, view: &PageView, deeds: Vec<Deed>) {
        let is_seen = self.view().as_ref() == Some(view);
        for deed in deeds {
            match deed {
                Deed::Draw => view.is_new(),
                Deed::Show => self.is_changed(view, is_seen),
                Deed::Icon { size, pixels } => {
                    let icon = (!pixels.is_empty()).then(|| {
                        let form = gdk::MemoryFormat::R8g8b8a8;
                        let pixels = glib::Bytes::from_owned(pixels);
                        let t = gdk::MemoryTexture::new(
                            size.0,
                            size.1,
                            form,
                            &pixels,
                            size.0 as usize * 4,
                        );
                        t.upcast::<gdk::Texture>()
                    });
                    view.icon().replace(icon);
                    self.is_changed(view, false);
                }
                Deed::Fetch { wish, how } if how == "copy" => dialogs::copies_picture(self, wish),
                Deed::Fetch { wish, .. } => {
                    let w = self.downgrade();
                    self.profile().fetches(wish, move |d| {
                        if let Some(w) = w.upgrade() {
                            w.has_download(d);
                        }
                    });
                }
                Deed::Keep { name, kind, body } => {
                    let d = self.profile().keeps_file(&name, &kind, &body);
                    self.has_download(&d);
                }
                Deed::Open {
                    url,
                    ticket,
                    is_behind,
                } => self.opens(Some(&url), &ticket, is_behind),
                Deed::Close => {
                    if let Some(page) = self.page_of(view) {
                        self.imp().tabs.close_page(&page);
                    }
                }
                Deed::Answer(_, is_done) => self.says_for_a_moment(match is_done {
                    true => "The page has been told",
                    false => "Check the coordinates and the site's location policy",
                }),
                // One that is not seen gets an answer, as it stands still
                // without one.
                Deed::Ask { kind, .. } if !is_seen => {
                    if kind != "alert" {
                        view.tab().answers(false, "");
                    }
                }
                Deed::Fill(true) if !is_seen => view.tab().leaves_whole_screen(),
                _ if !is_seen => {}
                Deed::Say(what) => self.says(&what),
                Deed::Point(pointer) => view.set_cursor_from_name(Some(match pointer {
                    Pointer::Arrow => "default",
                    Pointer::Hand => "pointer",
                    Pointer::Text => "text",
                })),
                Deed::Found(n, all) => self.imp().found.set_text(&match all {
                    _ if self.imp().find.text().is_empty() => String::new(),
                    0 => "Not found".into(),
                    _ => format!("{n} of {all}"),
                }),
                Deed::Choose(all) => picks::chooses(view, all),
                Deed::Pick {
                    node,
                    what,
                    value,
                    is_several,
                    label,
                } => {
                    picks::picks(self, view, &node, &what, &value, is_several, &label);
                }
                Deed::Ask { kind, text, value } => dialogs::asks(self, view, &kind, &text, &value),
                Deed::Menu(under) => picks::offers(self, view, under),
                Deed::Over(name) => {
                    self.imp().over.set_reveal_child(name.is_some());
                    self.imp().over_name.set_text(&name.unwrap_or_default());
                }
                Deed::Fill(is_filled) => {
                    if self.imp().is_filled.get() != is_filled {
                        // First, or to leave it would be told to the page too.
                        self.imp().is_filled.set(is_filled);
                        self.set_fullscreened(is_filled);
                    }
                }
                Deed::Elsewhere(url) => dialogs::opens_elsewhere(self, &url),
                Deed::Copy(text) => self.clipboard().set_text(&text),
                Deed::Stopped(why) => {
                    self.imp()
                        .stopped
                        .set_title(&format!("This page has stopped. {why}"));
                    self.imp().stopped.set_revealed(true);
                }
            }
        }
    }
    fn is_changed(&self, view: &PageView, is_seen: bool) {
        if let Some(page) = self.page_of(view) {
            let tab = view.tab();
            page.set_title(tab.title());
            page.set_loading(tab.is_loading);
            page.set_tooltip(tab.trail.url());
            page.set_icon(view.icon().borrow().as_ref());
        }
        if is_seen {
            self.imp().stopped.set_revealed(false);
            self.shows();
        }
        Browser::get().notes_tabs(None);
    }
    /// Does what somebody has chosen in the menu of a page.
    pub fn acts_on(&self, view: &PageView, act: Act) {
        match act {
            Act::Open(url, Where::Tab) => self.opens(Some(&url), "", true),
            Act::Open(url, how) => {
                let is_private = how == Where::Private || self.profile().is_private;
                let w = Browser::get().window(is_private);
                w.opens(Some(&url), "", false);
                w.present();
            }
            Act::Save(url) => view.tab().saves(&url, "save"),
            Act::CopyImage(url) => view.tab().saves(&url, "copy"),
            Act::Copy(text) => self.clipboard().set_text(&text),
            Act::Edit(letter) => view.edits(letter),
            Act::Back => self.is_asked("back"),
            Act::Forward => self.is_asked("forward"),
            Act::Reload => self.is_asked("reload"),
            Act::Reader => self.is_asked("reader"),
            Act::Mark => self.is_asked("bookmark"),
            Act::Source => self.is_asked("source"),
            Act::Location => self.is_asked("location-share"),
            Act::Report => self.is_asked("report"),
        }
    }
    fn is_asked(&self, action: &str) {
        gio::prelude::ActionGroupExt::activate_action(self, action, None);
    }

    // ---- Files ----

    fn downloads_popover(&self) -> gtk::Popover {
        let list = &self.imp().downloads;
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("boxed-list");
        let scroll = gtk::ScrolledWindow::builder()
            .child(list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(360)
            .width_request(340)
            .build();
        let all = gtk::Box::new(gtk::Orientation::Vertical, 8);
        all.append(&scroll);
        let show = gtk::Button::with_label("Show Folder");
        show.add_css_class("flat");
        let w = self.downgrade();
        show.connect_clicked(move |_| {
            if let Some(w) = w.upgrade() {
                w.imp().saved.popdown();
                dialogs::shows_folder(&w, &crate::browser::folder());
            }
        });
        all.append(&show);
        let popover = gtk::Popover::builder().child(&all).build();
        let w = self.downgrade();
        popover.connect_show(move |_| _ = w.upgrade().map(|w| w.lists_downloads()));
        popover
    }
    fn lists_downloads(&self) {
        let list = &self.imp().downloads;
        list.remove_all();
        for d in self.profile().downloads.borrow().iter().take(30) {
            let state = d.state.borrow().clone();
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&*d.name.borrow())
                .build();
            row.set_title_lines(1);
            row.set_subtitle(&line_of(&state));
            let (icon, tip) = match &state {
                State::Runs(..) => ("process-stop-symbolic", "Stop"),
                State::Done(_) => ("folder-open-symbolic", "Show in Folder"),
                State::Failed(_) => {
                    list.append(&row);
                    continue;
                }
            };
            let b = button(icon, tip, "");
            b.add_css_class("flat");
            b.set_valign(gtk::Align::Center);
            let (w, d) = (self.downgrade(), d.clone());
            b.connect_clicked(move |_| match (&*d.state.borrow(), w.upgrade()) {
                (State::Done(file), Some(w)) => dialogs::shows_file(&w, file),
                _ => d.ends(),
            });
            row.add_suffix(&b);
            list.append(&row);
        }
    }
    fn has_download(&self, d: &Rc<Download>) {
        let imp = self.imp();
        imp.saved.set_visible(true);
        if imp.saved.popover().is_some_and(|p| p.is_visible()) {
            self.lists_downloads();
        }
        let name = d.name.borrow().clone();
        let toast = match &*d.state.borrow() {
            State::Runs(0, None) => adw::Toast::new(&format!("Downloading {name}")),
            State::Runs(..) => return,
            State::Failed(why) => adw::Toast::new(&format!("{name} could not be saved: {why}")),
            State::Done(file) => {
                let toast = adw::Toast::new(&format!("Saved {name}"));
                toast.set_button_label(Some("Show"));
                let (w, file) = (self.downgrade(), file.clone());
                toast.connect_button_clicked(move |_| {
                    if let Some(w) = w.upgrade() {
                        dialogs::shows_file(&w, &file);
                    }
                });
                toast
            }
        };
        toast.set_use_markup(false);
        toast.set_timeout(4);
        // What is said of a file takes the place of what was said before.
        if let Some(old) = imp.toast.replace(Some(toast.clone())) {
            old.dismiss();
        }
        imp.toasts.add_toast(toast);
    }

    // ---- What the keys and the menus do ----

    fn acts(&self) {
        for (name, _) in ACTIONS {
            let action = gio::SimpleAction::new(name, None);
            let w = self.downgrade();
            action.connect_activate(move |_, _| {
                if let Some(w) = w.upgrade() {
                    w.is_told(name);
                }
            });
            self.add_action(&action);
        }
    }
    fn is_told(&self, name: &str) {
        let profile = self.profile();
        match name {
            "new-tab" => return self.opens(None, "", false),
            "new-window" | "new-private-window" => {
                let w = Browser::get().window(name == "new-private-window");
                w.opens(None, "", false);
                return w.present();
            }
            "reopen-tab" => {
                let last = profile.closed.borrow_mut().pop();
                return last
                    .into_iter()
                    .for_each(|(url, _)| self.opens(Some(&url), "", false));
            }
            "location" => return self.wants_address(),
            "find" => {
                self.imp().find_bar.set_search_mode(true);
                self.imp().find.grab_focus();
                return self.imp().find.select_region(0, -1);
            }
            "find-next" => return self.looks(1),
            "find-previous" => return self.looks(-1),
            "fullscreen" => return self.set_fullscreened(!self.is_fullscreen()),
            "history" | "bookmarks" => return dialogs::lists_pages(self, name == "bookmarks"),
            "downloads" => {
                self.imp().saved.set_visible(true);
                return self.imp().saved.popup();
            }
            "shortcuts" => return dialogs::shows_keys(self),
            "about" => return dialogs::tells_about(self),
            _ => {}
        }
        let Some(view) = self.view() else { return };
        let url = view.tab().trail.url().to_string();
        match name {
            "close-tab" => {
                if let Some(page) = self.imp().tabs.selected_page() {
                    self.imp().tabs.close_page(&page);
                }
            }
            "back" => view.tab().steps(-1),
            "forward" => view.tab().steps(1),
            "reload" => view.tab().reloads(),
            "stop" => view.tab().stops(),
            "reader" => view.tab().reads(),
            "source" => self.opens(Some(&format!("view-source:{url}")), "", false),
            "copy-address" => self.clipboard().set_text(&url),
            "location-share" => dialogs::shares_location(self, &view),
            "report" => dialogs::reports(self, &view),
            "bookmark" => {
                let title = view
                    .tab()
                    .trail
                    .here()
                    .map_or(String::new(), |s| s.title.clone());
                profile.library.borrow_mut().mark(&url, &title);
                profile.keeps_soon();
                self.shows();
            }
            "zoom-in" | "zoom-out" | "zoom-reset" => {
                let now = view.tab().zoom;
                let to = match name {
                    "zoom-in" => now * STEP,
                    "zoom-out" => now / STEP,
                    _ => 1.0,
                };
                view.tab().zooms(to, &mut profile.library.borrow_mut());
                profile.keeps_soon();
                let now = view.tab().zoom * 100.0;
                self.says_for_a_moment(&format!("{now:.0} %"));
            }
            _ => {}
        }
        // A page that was asked for is on its way now.
        self.shows();
    }

    // ---- For checks ----

    /// Saves how the window looks once its page is there, and leaves.
    pub fn saves_picture(&self, file: PathBuf, waits: bool) {
        let (w, from) = (self.clone(), Instant::now());
        let mut there: Option<Instant> = None;
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let is_there = w.view().is_some_and(|v| {
                let tab = v.tab();
                !waits || (tab.frame.plan.is_some() && !tab.is_loading && tab.frame.holes() == 0)
            });
            let is_late = from.elapsed() > Duration::from_secs(30);
            there = there.or_else(|| is_there.then(Instant::now));
            if !is_late && there.is_none_or(|t| t.elapsed() < Duration::from_millis(600)) {
                return glib::ControlFlow::Continue;
            }
            match w.picture() {
                Some(p) => _ = p.save_to_png(&file).map_err(|why| eprintln!("{why}")),
                None => eprintln!("there is nothing to be seen"),
            }
            if let Some(v) = w.view() {
                let (n, bytes) = v.tab().frame.holds();
                let drawn = v.drawn();
                let how = w
                    .renderer()
                    .map_or("none".into(), |r| r.type_().name().to_string());
                println!(
                    "{} | {n} tiles of {bytes} bytes, drawn {drawn} times by {how}",
                    v.tab().title()
                );
            }
            if is_late {
                eprintln!("the page did not come in time");
            }
            w.close();
            glib::ControlFlow::Break
        });
    }
    fn picture(&self) -> Option<gdk::Texture> {
        let all = gtk::WidgetPaintable::new(Some(self));
        let (wide, high) = (self.width(), self.height());
        let to = gtk::Snapshot::new();
        all.snapshot(&to, f64::from(wide), f64::from(high));
        Some(self.renderer()?.render_texture(to.to_node()?, None))
    }
}

/// An address without what nobody reads.
pub fn short(url: &str) -> String {
    let bare = url.strip_prefix("https://").unwrap_or(url);
    let bare = bare.strip_prefix("www.").unwrap_or(bare);
    bare.strip_suffix('/').unwrap_or(bare).to_string()
}
fn line_of(state: &State) -> String {
    let size = |n: &u64| glib::format_size(*n).to_string();
    match state {
        State::Runs(have, Some(all)) => format!("{} of {}", size(have), size(all)),
        State::Runs(have, None) => size(have),
        State::Done(file) => match std::fs::metadata(file) {
            Ok(m) => size(&m.len()),
            Err(_) => "Not in its folder any more".into(),
        },
        State::Failed(why) => why.clone(),
    }
}

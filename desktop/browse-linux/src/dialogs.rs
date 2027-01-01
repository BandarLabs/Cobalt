//! What a window asks, and what it shows beside its page.

use crate::city::city;
use crate::page::PageView;
use crate::window::{key_of, short, Window, KEYS};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use smalt_host::address::host;
use smalt_host::fetch;
use smalt_host::library::Entry;
use smalt_host::tab::Wish;
use std::path::Path;

/// Return gives the usual answer. The window does not see to that itself while
/// nothing in the question has the focus.
pub fn has_usual(a: &adw::AlertDialog, answer: &str) {
    a.set_default_response(Some(answer));
    AdwDialogExt::set_focus(a, AdwDialogExt::default_widget(a).as_ref());
}
/// Something that a page wants to say or to know. It stands still until it has
/// its answer.
pub fn asks(window: &Window, view: &PageView, kind: &str, text: &str, value: &str) {
    let site = host(view.tab().trail.url()).to_string();
    let a = adw::AlertDialog::new(Some(&format!("{site} says")), Some(text));
    let field = gtk::Entry::builder()
        .text(value)
        .activates_default(true)
        .build();
    if kind != "alert" {
        a.add_response("cancel", "Cancel");
    }
    a.add_response("ok", "OK");
    has_usual(&a, "ok");
    if kind == "prompt" {
        a.set_extra_child(Some(&field));
        a.set_focus(Some(&field));
    }
    a.set_close_response(if kind == "alert" { "ok" } else { "cancel" });
    if kind == "alert" {
        return a.present(Some(window));
    }
    let (w, v, asked) = (window.clone(), view.clone(), view.tab().arrivals);
    glib::spawn_future_local(async move {
        let is_yes = a.choose_future(Some(&w)).await == "ok";
        if v.tab().arrivals == asked {
            v.tab().answers(is_yes, &field.text());
        }
    });
}
/// A letter or a call is for another program.
pub fn opens_elsewhere(window: &Window, url: &str) {
    let way = url.split(':').next().unwrap_or("");
    let Some(app) = gio::AppInfo::default_for_uri_scheme(way) else {
        return;
    };
    let short: String = url.chars().take(200).collect();
    let a = adw::AlertDialog::new(
        Some(&format!("Open this in {}?", app.display_name())),
        Some(&short),
    );
    a.add_responses(&[("cancel", "Cancel"), ("open", "Open")]);
    has_usual(&a, "open");
    a.set_close_response("cancel");
    let (w, url) = (window.clone(), url.to_string());
    glib::spawn_future_local(async move {
        if a.choose_future(Some(&w)).await == "open" {
            let _ = gtk::UriLauncher::new(&url).launch_future(Some(&w)).await;
        }
    });
}
pub fn shows_file(window: &Window, file: &Path) {
    let to = gtk::FileLauncher::new(Some(&gio::File::for_path(file)));
    to.open_containing_folder(Some(window), None::<&gio::Cancellable>, |_| ());
}
pub fn shows_folder(window: &Window, folder: &Path) {
    let to = gtk::FileLauncher::new(Some(&gio::File::for_path(folder)));
    to.launch(Some(window), None::<&gio::Cancellable>, |_| ());
}
pub fn copies_picture(window: &Window, wish: Wish) {
    let w = window.clone();
    glib::spawn_future_local(async move {
        let found = gio::spawn_blocking(move || fetch::held(&wish)).await;
        let Ok(Ok((body, _))) = found else { return };
        if let Ok(picture) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(body)) {
            w.clipboard().set_texture(&picture);
        }
    });
}

/// History or bookmarks, with a field to search them.
pub fn lists_pages(window: &Window, is_marks: bool) {
    let title = if is_marks { "Bookmarks" } else { "History" };
    let all: Vec<Entry> = {
        let library = window.profile().library.borrow();
        match is_marks {
            true => library.bookmarks.iter().rev().cloned().collect(),
            false => library.history.clone(),
        }
    };
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let objects: Vec<_> = all.into_iter().map(glib::BoxedAnyObject::new).collect();
    store.extend_from_slice(&objects);
    let find = gtk::SearchEntry::builder()
        .placeholder_text("Search")
        .build();
    let f = find.clone();
    let matches = gtk::CustomFilter::new(move |o| {
        let Some(o) = o.downcast_ref::<glib::BoxedAnyObject>() else {
            return false;
        };
        let e: std::cell::Ref<Entry> = o.borrow();
        let text = f.text().to_lowercase();
        let has = |w: &str| e.url.to_lowercase().contains(w) || e.title.to_lowercase().contains(w);
        text.split_whitespace().all(has)
    });
    let m = matches.clone();
    find.connect_search_changed(move |_| m.changed(gtk::FilterChange::Different));
    let seen = gtk::FilterListModel::new(Some(store.clone()), Some(matches));
    seen.set_incremental(true);
    let rows = gtk::SignalListItemFactory::new();
    rows.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::builder().orientation(gtk::Orientation::Vertical);
        let row = row
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        for class in ["", "dim-label"] {
            let line = gtk::Label::builder().xalign(0.0);
            let line = line.ellipsize(gtk::pango::EllipsizeMode::End).build();
            if !class.is_empty() {
                line.add_css_class(class);
                line.add_css_class("caption");
            }
            row.append(&line);
        }
        item.set_child(Some(&row));
    });
    rows.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(o) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let e: std::cell::Ref<Entry> = o.borrow();
        let first = item
            .child()
            .and_then(|r| r.first_child())
            .and_downcast::<gtk::Label>();
        let Some(first) = first else { return };
        first.set_text(if e.title.is_empty() {
            host(&e.url)
        } else {
            &e.title
        });
        let second = first.next_sibling().and_downcast::<gtk::Label>();
        second.iter().for_each(|l| l.set_text(&short(&e.url)));
    });
    let list = gtk::ListView::new(Some(gtk::SingleSelection::new(Some(seen))), Some(rows));
    list.set_single_click_activate(true);
    list.add_css_class("navigation-sidebar");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .vexpand(true)
        .build();
    let none = adw::StatusPage::builder()
        .title(if is_marks {
            "No Bookmarks"
        } else {
            "No History"
        })
        .icon_name(if is_marks {
            "starred-symbolic"
        } else {
            "document-open-recent-symbolic"
        })
        .build();
    let stack = gtk::Stack::new();
    stack.add_child(&scroll);
    stack.add_child(&none);
    if store.n_items() == 0 {
        stack.set_visible_child(&none);
    }
    let head = adw::HeaderBar::new();
    let bars = adw::ToolbarView::new();
    bars.add_top_bar(&head);
    let row = adw::Clamp::builder()
        .child(&find)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6);
    bars.add_top_bar(&row.build());
    bars.set_content(Some(&stack));
    let d = adw::Dialog::builder()
        .title(title)
        .content_width(560)
        .content_height(640);
    let d = d.child(&bars).build();
    if !is_marks && store.n_items() > 0 {
        let clear = gtk::Button::with_label("Clear");
        let (w, s, st, n) = (
            window.downgrade(),
            store.clone(),
            stack.clone(),
            none.clone(),
        );
        clear.connect_clicked(move |b| {
            if let Some(w) = w.upgrade() {
                w.profile().library.borrow_mut().forgets();
                w.profile().keeps_soon();
            }
            s.remove_all();
            st.set_visible_child(&n);
            b.set_visible(false);
        });
        head.pack_start(&clear);
    }
    let (w, dialog) = (window.downgrade(), d.downgrade());
    list.connect_activate(move |list, at| {
        let o = list
            .model()
            .and_then(|m| m.item(at))
            .and_downcast::<glib::BoxedAnyObject>();
        if let (Some(w), Some(o)) = (w.upgrade(), o) {
            let url = o.borrow::<Entry>().url.clone();
            if let Some(view) = w.view() {
                view.tab().goes(&url, "");
                view.grab_focus();
            }
        }
        dialog.upgrade().into_iter().for_each(|d| _ = d.close());
    });
    // The field keeps Escape for itself.
    let dialog = d.downgrade();
    find.connect_stop_search(move |_| {
        dialog.upgrade().into_iter().for_each(|d| _ = d.close());
    });
    d.set_focus(Some(&find));
    d.present(Some(window));
}

/// Shares a place with the page that is there, until it is left.
pub fn shares_location(window: &Window, view: &PageView) {
    let url = view.tab().trail.url().to_string();
    let site = url
        .strip_prefix("https://")
        .and_then(|r| r.split(['/', '?', '#']).next());
    let Some(site) = site.map(|s| format!("https://{s}")) else {
        return;
    };
    let is_ready = {
        let tab = view.tab();
        !tab.is_loading && !tab.is_article
    };
    if !is_ready {
        return;
    }
    let a = adw::AlertDialog::new(
        Some(&format!("Location for {site}")),
        Some("Share only with this page until it closes or reloads. Enter latitude, longitude and an optional radius in metres. The default radius is 10,000 metres."),
    );
    a.add_responses(&[
        ("cancel", "Cancel"),
        ("stop", "Stop Sharing"),
        ("share", "Share"),
    ]);
    a.set_response_appearance("share", adw::ResponseAppearance::Suggested);
    has_usual(&a, "share");
    a.set_close_response("cancel");
    let field = gtk::Entry::builder()
        .placeholder_text("51.5, -0.12, 5000")
        .activates_default(true)
        .build();
    let locate = gtk::Button::with_label("Use System Location…");
    let all = gtk::Box::new(gtk::Orientation::Vertical, 8);
    all.append(&field);
    all.append(&locate);
    a.set_extra_child(Some(&all));
    a.set_focus(Some(&field));
    let (dialog, f) = (a.downgrade(), field.clone());
    locate.connect_clicked(move |b| {
        b.set_sensitive(false);
        let (dialog, f, b, before) = (dialog.clone(), f.clone(), b.clone(), f.text());
        glib::spawn_future_local(async move {
            let place = city().await;
            b.set_sensitive(true);
            let Some(a) = dialog.upgrade().filter(|_| f.text() == before) else { return };
            match place {
                Some(place) => {
                    f.set_text(&place);
                    a.set_body("Approximate location. Check the coordinates and radius in metres before sharing.");
                }
                None => a.set_body("System location unavailable. Enter coordinates manually or try again."),
            }
        });
    });
    let (w, v, asked) = (window.clone(), view.clone(), view.tab().arrivals);
    glib::spawn_future_local(async move {
        let said = a.choose_future(Some(&w)).await;
        let place = field.text().trim().to_string();
        if v.tab().arrivals != asked {
            return;
        }
        match &*said {
            "stop" => _ = v.tab().shares_place(&site, ""),
            "share" if !place.is_empty() => _ = v.tab().shares_place(&site, &place),
            _ => {}
        }
    });
}
/// Saves what may help to find out what is wrong with a page. It goes nowhere.
pub fn reports(window: &Window, view: &PageView) {
    let about = {
        let tab = view.tab();
        let plan = tab.frame.plan.as_ref();
        serde_json::json!({
            "url": tab.trail.url(),
            "title": tab.title(),
            "window": [view.width(), view.height()],
            "scale": plan.map(|p| p.scale),
            "zoom": tab.zoom,
            "tiles": tab.frame.holds().0,
            "renderer": window.renderer().map(|r| r.type_().name()),
        })
    };
    let w = window.clone();
    glib::spawn_future_local(async move {
        let picker = gtk::FileDialog::builder()
            .title("Save Report")
            .initial_name("Smalt report.json")
            .build();
        let Ok(file) = picker.save_future(Some(&w)).await else {
            return;
        };
        let Some(path) = file.path() else { return };
        let text = serde_json::to_vec_pretty(&about).unwrap_or_default();
        if let Err(why) = std::fs::write(path, text) {
            let a = adw::AlertDialog::new(
                Some("The report could not be saved"),
                Some(&why.to_string()),
            );
            a.add_response("ok", "OK");
            a.present(Some(&w));
        }
    });
}
pub fn shows_keys(window: &Window) {
    let page = adw::PreferencesPage::new();
    for (name, all) in KEYS {
        let group = adw::PreferencesGroup::builder().title(*name).build();
        for (action, what) in *all {
            let row = adw::ActionRow::builder().title(*what).build();
            let keys = gtk::ShortcutLabel::new(key_of(action));
            keys.set_valign(gtk::Align::Center);
            row.add_suffix(&keys);
            group.add(&row);
        }
        page.add(&group);
    }
    let bars = adw::ToolbarView::new();
    bars.add_top_bar(&adw::HeaderBar::new());
    bars.set_content(Some(&page));
    let d = adw::Dialog::builder()
        .title("Keyboard Shortcuts")
        .content_width(520)
        .content_height(640);
    d.child(&bars).build().present(Some(window));
}
pub fn tells_about(window: &Window) {
    let d = adw::AboutDialog::builder()
        .application_name("Smalt")
        .application_icon(crate::NAME)
        .version(option_env!("SMALT_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")))
        .license_type(gtk::License::Agpl30Only)
        .build();
    d.present(Some(window));
}

//! What is chosen for a page: from a list, from a menu, or from what is on
//! this computer.

use crate::dialogs::has_usual;
use crate::page::PageView;
use crate::window::Window;
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use smalt_host::address::Search;
use smalt_host::menu::{self, Act, Under};
use smalt_host::tab::Choice;
use smalt_host::wire::MOST_FIELDS;
use std::rc::Rc;
use std::time::UNIX_EPOCH;

/// A page is handed no more than this at once, in bytes.
const MOST: u64 = 40 << 20;

/// Takes a popover away from its page once it is closed.
fn goes_when_closed(popover: &gtk::Popover, view: &PageView) {
    let view = view.downgrade();
    popover.connect_closed(move |p| {
        let (p, view) = (p.clone().upcast::<gtk::Widget>(), view.clone());
        // Not before it has done what was chosen in it.
        glib::idle_add_local_once(move || {
            p.unparent();
            if let Some(view) = view.upgrade() {
                view.grab_focus();
            }
        });
    });
}
pub fn chooses(view: &PageView, all: Vec<Choice>) {
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    for c in &all {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let tick = gtk::Image::from_icon_name("object-select-symbolic");
        tick.set_opacity(if c.is_chosen { 1.0 } else { 0.0 });
        let label = gtk::Label::builder().label(&c.label).xalign(0.0);
        let label = label
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(60);
        row.append(&tick);
        row.append(&label.build());
        list.append(&row);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(420)
        .build();
    let popover = gtk::Popover::builder()
        .child(&scroll)
        .has_arrow(false)
        .build();
    popover.add_css_class("menu");
    popover.set_parent(view);
    popover.set_pointing_to(Some(&view.pointer()));
    let (v, p) = (view.downgrade(), popover.downgrade());
    let nodes: Vec<String> = all.iter().map(|c| c.node.clone()).collect();
    list.connect_row_activated(move |_, row| {
        if let (Some(view), Some(node)) = (v.upgrade(), nodes.get(row.index() as usize)) {
            view.tab().chooses(node);
        }
        p.upgrade().into_iter().for_each(|p| p.popdown());
    });
    goes_when_closed(&popover, view);
    popover.popup();
    let on = all.iter().position(|c| c.is_chosen).unwrap_or(0);
    if let Some(row) = list.row_at_index(on as i32) {
        list.select_row(Some(&row));
        row.grab_focus();
    }
}

/// The menu of the right button.
pub fn offers(window: &Window, view: &PageView, under: Under) {
    let (url, is_article, back, on) = {
        let tab = view.tab();
        let (back, on) = (tab.trail.can_go_back(), tab.trail.can_go_on());
        (tab.trail.url().to_string(), tab.is_article, back, on)
    };
    let model = gio::Menu::new();
    let mut acts: Vec<Act> = Vec::new();
    for group in menu::of(under, &url, is_article, Search::default()) {
        let part = gio::Menu::new();
        for item in group {
            // An underscore would stand for a key.
            let one = gio::MenuItem::new(Some(&item.title.replace('_', "__")), None);
            let n = acts.len() as u32;
            let does = match item.act {
                Act::Back if !back => "page.cannot",
                Act::Forward if !on => "page.cannot",
                _ => "page.does",
            };
            one.set_action_and_target_value(Some(does), Some(&n.to_variant()));
            part.append_item(&one);
            acts.push(item.act);
        }
        model.append_section(None, &part);
    }
    let popover = gtk::PopoverMenu::from_model(Some(&model));
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    let does = gio::SimpleAction::new("does", Some(glib::VariantTy::UINT32));
    let (w, v, acts) = (window.downgrade(), view.downgrade(), Rc::new(acts));
    does.connect_activate(move |_, n| {
        let act = n
            .and_then(|n| n.get::<u32>())
            .and_then(|n| acts.get(n as usize));
        if let (Some(w), Some(v), Some(act)) = (w.upgrade(), v.upgrade(), act) {
            w.acts_on(&v, act.clone());
        }
    });
    let group = gio::SimpleActionGroup::new();
    group.add_action(&does);
    popover.insert_action_group("page", Some(&group));
    popover.set_parent(view);
    popover.set_pointing_to(Some(&view.pointer()));
    goes_when_closed(popover.upcast_ref(), view);
    popover.popup();
}

/// A file, a color, or a date. Nothing is told to a page that has come since.
pub fn picks(
    window: &Window,
    view: &PageView,
    node: &str,
    what: &str,
    value: &str,
    is_several: bool,
    label: &str,
) {
    let (w, v, node) = (window.clone(), view.clone(), node.to_string());
    let (what, value, label) = (what.to_string(), value.to_string(), label.to_string());
    let asked = view.tab().arrivals;
    glib::spawn_future_local(async move {
        match &*what {
            "file" => {
                let files = files(&w, is_several).await;
                if !files.is_empty() && v.tab().arrivals == asked {
                    v.tab().hands(&node, files);
                }
            }
            "color" => {
                let was = gdk::RGBA::parse(&*value).unwrap_or(gdk::RGBA::BLACK);
                let picker = gtk::ColorDialog::builder().with_alpha(false).build();
                let Ok(c) = picker.choose_rgba_future(Some(&w), Some(&was)).await else {
                    return;
                };
                let [r, g, b] = [c.red(), c.green(), c.blue()].map(|v| (v * 255.0).round() as u8);
                if v.tab().arrivals == asked {
                    v.tab().picks(&node, &format!("#{r:02x}{g:02x}{b:02x}"));
                }
            }
            _ => {
                let said = date(&w, &what, &value, &label).await;
                if let Some(said) = said.filter(|_| v.tab().arrivals == asked) {
                    v.tab().picks(&node, &said);
                }
            }
        }
    });
}
async fn files(window: &Window, is_several: bool) -> Vec<[Vec<u8>; 4]> {
    let picker = gtk::FileDialog::new();
    let picked: Vec<gio::File> = match is_several {
        false => picker.open_future(Some(window)).await.into_iter().collect(),
        true => match picker.open_multiple_future(Some(window)).await {
            Ok(all) => all.iter().flatten().collect(),
            Err(_) => return Vec::new(),
        },
    };
    let paths: Vec<_> = picked.iter().filter_map(FileExt::path).collect();
    // They are read while the window goes on.
    let read = gio::spawn_blocking(move || {
        let size = |p: &std::path::PathBuf| std::fs::metadata(p).map_or(0, |m| m.len());
        if paths.len() > (MOST_FIELDS - 1) / 4 || paths.iter().map(size).sum::<u64>() > MOST {
            return None;
        }
        let all = paths.iter().filter_map(|p| {
            let body = std::fs::read(p).ok()?;
            let changed = std::fs::metadata(p).and_then(|m| m.modified()).ok()?;
            let changed = changed
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let (kind, _) = gio::content_type_guess(Some(p), None::<&[u8]>);
            let kind = gio::content_type_get_mime_type(&kind).unwrap_or_default();
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some([
                name.into_bytes(),
                kind.as_bytes().to_vec(),
                changed.to_string().into_bytes(),
                body,
            ])
        });
        Some(all.collect::<Vec<_>>())
    });
    match read.await {
        Ok(Some(all)) => all,
        _ => {
            let a = adw::AlertDialog::new(
                Some("These files are too large"),
                Some("Smalt can hand a page up to 40 MB at once."),
            );
            a.add_response("ok", "OK");
            a.present(Some(window));
            Vec::new()
        }
    }
}
/// How each kind is written.
fn written(what: &str) -> &'static str {
    match what {
        "month" => "2027-01",
        "week" => "2027-W01",
        "time" => "09:30",
        "datetime" => "2027-01-31T09:30",
        _ => "2027-01-31",
    }
}
async fn date(window: &Window, what: &str, value: &str, label: &str) -> Option<String> {
    let title = if label.is_empty() {
        "Choose a Date"
    } else {
        label
    };
    let a = adw::AlertDialog::new(Some(title), None);
    a.add_responses(&[
        ("cancel", "Cancel"),
        ("clear", "Clear"),
        ("choose", "Choose"),
    ]);
    a.set_response_appearance("choose", adw::ResponseAppearance::Suggested);
    has_usual(&a, "choose");
    a.set_close_response("cancel");
    let (days, field) = (gtk::Calendar::new(), gtk::Entry::new());
    let is_day = what == "date";
    if is_day {
        let day = glib::DateTime::from_iso8601(
            &format!("{value}T00:00:00"),
            Some(&glib::TimeZone::local()),
        );
        day.iter().for_each(|d| days.select_day(d));
        a.set_extra_child(Some(&days));
    } else {
        field.set_text(value);
        field.set_placeholder_text(Some(written(what)));
        field.set_activates_default(true);
        a.set_body(&format!("Write it like {}.", written(what)));
        a.set_extra_child(Some(&field));
    }
    match &*a.choose_future(Some(window)).await {
        "choose" if is_day => days.date().format("%Y-%m-%d").ok().map(Into::into),
        "choose" => Some(field.text().trim().to_string()),
        "clear" => Some(String::new()),
        _ => None,
    }
}

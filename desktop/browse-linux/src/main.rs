//! Smalt for Linux: a window of GTK around the engine that all Smalts share.
//!
//! What a browser has to know is in `smalt-host`. Here is only what is seen and
//! touched.

mod browser;
mod city;
mod dialogs;
mod keys;
mod page;
mod picks;
#[cfg(test)]
mod seen;
mod window;

use adw::prelude::*;
use browser::Browser;
use gtk::{gio, glib};

pub const NAME: &str = "com.bandarlabs.smalt";

fn main() -> glib::ExitCode {
    glib::set_application_name("Smalt");
    // One that has a folder of its own has nothing to do with any other.
    let is_alone = std::env::var_os("SMALT_DATA").is_some();
    let alone = match is_alone {
        true => gio::ApplicationFlags::NON_UNIQUE,
        false => gio::ApplicationFlags::empty(),
    };
    let app = adw::Application::builder()
        .application_id(NAME)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE | alone)
        .build();
    let option = |name: &str, what, about: &str, value: Option<&str>| {
        let flags = glib::OptionFlags::NONE;
        app.add_main_option(name, 0.into(), flags, what, about, value);
    };
    option(
        "private",
        glib::OptionArg::None,
        "Open a private window",
        None,
    );
    let shot = "Save a picture of the window once the page is there, and leave";
    option("screenshot", glib::OptionArg::Filename, shot, Some("FILE"));

    app.connect_startup(|app| {
        gtk::Window::set_default_icon_name(NAME);
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        if let Some(display) = gtk::gdk::Display::default() {
            let first = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
            gtk::style_context_add_provider_for_display(&display, &css, first);
            // Where it is not installed, its picture lies beside it.
            if let Ok(program) = std::env::current_exe() {
                let pictures = gtk::IconTheme::for_display(&display);
                pictures.add_search_path(program.with_file_name("icons"));
            }
        }
        Browser::begins(app);
    });
    app.connect_command_line(|app, line| {
        let all = line.options_dict();
        let is_private = all.contains("private");
        let shot = all
            .lookup::<std::path::PathBuf>("screenshot")
            .ok()
            .flatten();
        let urls = line.arguments().into_iter().skip(1);
        let urls: Vec<String> = urls.map(|u| u.to_string_lossy().into_owned()).collect();
        Browser::get().opens(app, &urls, is_private, shot);
        glib::ExitCode::SUCCESS
    });
    app.connect_shutdown(|_| Browser::get().ends());
    app.run()
}

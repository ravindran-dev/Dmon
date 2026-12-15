#[allow(dead_code)]
#[path = "../../dmon-daemon/src/audio_levels.rs"]
mod audio_levels;
mod clock;
mod preferences;
mod theme;
mod ui;

use gtk::{gio, glib, prelude::*};
use std::cell::RefCell;

fn main() -> glib::ExitCode {
    glib::set_prgname(Some("org.dmon.Clock"));
    glib::set_application_name("Dmon Clock");
    let app = gtk::Application::new(Some("org.dmon.Clock"), gio::ApplicationFlags::empty());
    let window = RefCell::new(None);
    app.connect_activate(move |app| {
        let mut active = window.borrow_mut();
        let clock = active.get_or_insert_with(|| {
            app.set_accels_for_action("app.quit", &["<Primary>q"]);
            ui::ClockApp::new(app)
        });
        clock.present();
    });
    let open = gio::SimpleAction::new("open", None);
    let weak_app = app.downgrade();
    open.connect_activate(move |_, _| {
        if let Some(app) = weak_app.upgrade() {
            app.activate();
        }
    });
    app.add_action(&open);
    let quit = gio::SimpleAction::new("quit", None);
    let weak_app = app.downgrade();
    quit.connect_activate(move |_, _| {
        if let Some(app) = weak_app.upgrade() {
            app.quit();
        }
    });
    app.add_action(&quit);
    app.run()
}

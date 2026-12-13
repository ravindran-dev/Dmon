//! Dmon Camera: capture, record and scan.
// gtk3-rs 0.18 still documents the glib main-context channel used to reach the UI thread
#![allow(deprecated)]

mod app;
mod camera;
mod gallery;
mod icons;
mod imaging;
mod playback;
mod settings;
mod system;
mod theme;
mod tray;
mod v4l2;
mod view;
mod widgets;

use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

fn main() -> std::process::ExitCode {
    if std::env::args().skip(1).any(|a| a == "--version" || a == "-v") {
        println!("Dmon Camera {}", env!("CARGO_PKG_VERSION"));
        return std::process::ExitCode::SUCCESS;
    }
    // the Wayland app id comes from the program name
    glib::set_prgname(Some("org.dmon.Camera"));
    glib::set_application_name("Dmon Camera");
    if let Err(error) = gtk::init() {
        eprintln!("Dmon Camera needs a graphical session: {error}");
        return std::process::ExitCode::FAILURE;
    }
    let running: Rc<RefCell<Option<Rc<app::App>>>> = Default::default();
    let shown = running.clone();
    theme::install(move || {
        if let Some(app) = shown.borrow().as_ref() {
            app.theme_changed();
        }
    });
    let app = app::App::new();
    running.replace(Some(app.clone()));
    app.ui.window.connect_destroy(|_| gtk::main_quit());
    app.ui.window.show_all();
    app.apply_layout();
    gtk::main();
    // make sure no capture process outlives the window
    let _ = app.camera.borrow_mut().enable(false);
    std::process::ExitCode::SUCCESS
}

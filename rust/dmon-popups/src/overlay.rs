//! What the small one-shot windows (toasts and on-screen displays) share: a
//! transparent layer-shell surface that never takes the keyboard.
use crate::util;
use gtk::gio::{self, prelude::*};
use gtk::prelude::*;
use gtk_layer_shell::{KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::time::{Duration, Instant};

thread_local! {
    static STYLE: RefCell<Option<(gtk::CssProvider, &'static str)>> = const { RefCell::new(None) };
}

/// False when there is no Wayland session to draw on.
pub fn start() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some() && gtk::init().is_ok()
}

fn load_colours() {
    STYLE.with_borrow(|style| {
        if let Some((provider, css)) = style {
            let colours = util::config_home().join("dmon/theme/colors.css");
            let sheet = format!("@import url(\"{}\");\n{css}", gio::File::for_path(colours).uri());
            if let Err(error) = provider.load_from_data(sheet.as_bytes()) {
                eprintln!("styles failed to load: {error}");
            }
        }
    });
}

/// The stylesheet of this process, on top of the theme's colours.
pub fn style(window: &gtk::Window, css: &'static str) {
    if let Some(screen) = WidgetExt::screen(window).filter(|_| !css.is_empty()) {
        let provider = gtk::CssProvider::new();
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        STYLE.set(Some((provider, css)));
        load_colours();
    }
}

pub fn window(namespace: &str, css: &'static str) -> gtk::Window {
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_decorated(false);
    window.set_app_paintable(true);
    if let Some(screen) = WidgetExt::screen(&window) {
        window.set_visual(screen.rgba_visual().as_ref());
    }
    style(&window, css);
    window.init_layer_shell();
    window.set_namespace(namespace);
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_exclusive_zone(-1);
    window
}

/// Clicks go to whatever is below.
pub fn click_through(window: &gtk::Window) {
    window.connect_realize(|window| {
        if let Some(surface) = window.window() {
            surface.input_shape_combine_region(&gtk::cairo::Region::create(), 0, 0);
        }
    });
}

pub fn clear(cr: &gtk::cairo::Context) {
    cr.set_operator(gtk::cairo::Operator::Source);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
    let _ = cr.paint();
    cr.set_operator(gtk::cairo::Operator::Over);
}

/// Redraw with the new colours when the theme changes.
pub fn follow_theme() {
    let file = gio::File::for_path(util::config_home().join("dmon/theme/colors.css"));
    if let Ok(monitor) = file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
        monitor.connect_changed(|_, _, _, _| load_colours());
        // lives as long as the window does: until the process ends
        std::mem::forget(monitor);
    }
}

/// Take the place of the copy that is still on screen. Returns the lock, which
/// has to be kept until the end.
pub fn replace_previous(pid_file: &str, expected: &str) -> Option<std::fs::File> {
    let path = util::runtime_dir().join(pid_file);
    let deadline = Instant::now() + Duration::from_secs(2);
    let lock = loop {
        if let Some(lock) = util::single_instance(&path) {
            break lock;
        }
        let old: i32 = util::read_trim(&path).parse().unwrap_or(0);
        let command = std::fs::read(format!("/proc/{old}/cmdline")).unwrap_or_default();
        if old > 1 && String::from_utf8_lossy(&command).contains(expected) {
            // SAFETY: plain signal to a process verified to be ours.
            unsafe { libc::kill(old, libc::SIGTERM) };
        }
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let _ = lock.set_len(0);
    let _ = std::os::unix::fs::FileExt::write_all_at(&lock, std::process::id().to_string().as_bytes(), 0);
    Some(lock)
}

//! Session menu: lock, sleep, log out, reboot, shut down, auto-lock.
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, label};
use crate::{motion, util};
use gtk::gdk::keys::{Key, constants as key};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::Cell;
use std::rc::Rc;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const SLEEP_ACTION: usize = 1;

struct Action {
    icon: &'static str,
    label: &'static str,
    key: &'static str,
}

const ACTIONS: [Action; 5] = [
    Action { icon: "\u{F033E}", label: "Lock", key: "L" },
    Action { icon: "\u{F0904}", label: "Sleep", key: "S" },
    Action { icon: "\u{F0343}", label: "Logout", key: "E" },
    Action { icon: "\u{F0709}", label: "Reboot", key: "R" },
    Action { icon: "\u{F0425}", label: "Shutdown", key: "P" },
];

/// awww-daemon crashes when sway goes away under it, so it stops first.
pub const LOG_OUT: [&str; 3] = ["sh", "-c", "timeout 2 awww kill; exec swaymsg exit"];

fn command(index: usize) -> Vec<String> {
    let lock = util::config_home().join("sway/lock.sh").to_string_lossy().into_owned();
    let words: &[&str] = match index {
        0 => return vec![lock],
        SLEEP_ACTION => return vec![lock, "--sleep".into()],
        2 => &LOG_OUT,
        3 => &["systemctl", "reboot"],
        _ => &["systemctl", "poweroff"],
    };
    words.iter().map(|w| w.to_string()).collect()
}

fn run_action(index: usize, handle: Handle) {
    let words = command(index);
    ui::spawn(&words.iter().map(String::as_str).collect::<Vec<_>>());
    ui::close_later(handle);
}

fn autolock_enabled() -> bool {
    std::fs::read_to_string(util::config_home().join("dmon/config.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("lock")?.get("autolock")?.as_bool())
        .unwrap_or(true)
}

fn dmon() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|d| d.join("dmon"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| util::home().join(".local/bin/dmon"))
        .to_string_lossy()
        .into_owned()
}

fn uptime() -> String {
    let Some(secs) = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse::<f64>().ok())
    else {
        return String::new();
    };
    let secs = secs as u64;
    let (days, hours, mins) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (days, hours) {
        (0, 0) => format!("up {mins}m"),
        (0, _) => format!("up {hours}h {mins}m"),
        _ => format!("up {days}d {hours}h"),
    }
}

/// Arrow-key moves over a 3 + 2 grid.
fn moved(current: Option<usize>, pressed: Key) -> Option<usize> {
    let count = ACTIONS.len();
    Some(match pressed {
        key::Right | key::Tab => current.map_or(0, |i| (i + 1) % count),
        key::Left | key::ISO_Left_Tab => current.map_or(count - 1, |i| (i + count - 1) % count),
        key::Down => match current {
            None => 0,
            Some(i) if i < 3 => if i < 2 { 3 } else { 4 },
            Some(i) => if i == 3 { 0 } else { 2 },
        },
        key::Up => match current {
            None => count - 1,
            Some(i) if i >= 3 => if i == 3 { 0 } else { 2 },
            Some(i) => if i < 2 { 3 } else { 4 },
        },
        _ => return None,
    })
}

fn tile(index: usize, handle: Handle) -> gtk::Button {
    let action = &ACTIONS[index];
    let button = gtk::Button::new();
    button.set_can_focus(false);
    let wide = index >= 3;
    let style = button.style_context();
    if wide {
        style.add_class("power-action");
        style.add_class("danger");
        let row = boxed(gtk::Orientation::Horizontal, 8, &[]);
        row.set_valign(gtk::Align::Center);
        row.pack_start(&label(action.icon, &["action-icon"], 0.5), false, false, 0);
        let name = label(action.label, &["action-label"], 0.0);
        name.set_hexpand(true);
        row.pack_start(&name, true, true, 0);
        let hint = label(action.key, &["action-key"], 0.5);
        hint.set_valign(gtk::Align::Center);
        row.pack_end(&hint, false, false, 0);
        button.add(&row);
    } else {
        style.add_class("power-tile");
        let column = boxed(gtk::Orientation::Vertical, 4, &[]);
        column.set_valign(gtk::Align::Center);
        column.pack_start(&label(action.icon, &["tile-icon"], 0.5), false, false, 0);
        column.pack_start(&label(action.label, &["tile-label"], 0.5), false, false, 0);
        column.pack_start(&label(action.key, &["tile-key"], 0.5), false, false, 0);
        button.add(&column);
    }
    button.connect_clicked(move |_| run_action(index, handle));
    button
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "power", KeyboardMode::Exclusive);
    window.style_context().add_class("wifi-popup");

    let root = boxed(Vertical, 0, &["wifi-popup-panel", "power-panel"]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);

    let head = boxed(Horizontal, 8, &["power-header"]);
    head.pack_start(&label("Power", &["title"], 0.0), false, false, 0);
    let user = gtk::glib::user_name().to_string_lossy().into_owned();
    let up = uptime();
    let meta = if up.is_empty() { user } else { format!("{user} · {up}") };
    let subtitle = label(&meta, &["subtitle"], 1.0);
    subtitle.set_hexpand(true);
    head.pack_end(&subtitle, true, true, 0);
    root.pack_start(&head, false, false, 0);
    root.pack_start(&boxed(Horizontal, 0, &["wifi-separator"]), false, false, 0);

    let grid = boxed(Vertical, 8, &["power-grid"]);
    let buttons: Rc<Vec<gtk::Button>> = Rc::new((0..ACTIONS.len()).map(|i| tile(i, handle)).collect());
    for range in [0..3, 3..5] {
        let row = boxed(Horizontal, 8, &[]);
        row.set_homogeneous(true);
        for button in &buttons[range] {
            row.pack_start(button, true, true, 0);
        }
        grid.pack_start(&row, false, false, 0);
    }

    let toggle_row = boxed(Horizontal, 8, &["power-toggle-row"]);
    toggle_row.pack_start(&label("\u{F033E}", &["toggle-icon"], 0.5), false, false, 0);
    let name = label("Auto-lock", &["action-label"], 0.0);
    name.set_hexpand(true);
    toggle_row.pack_start(&name, true, true, 0);
    let hint = label("A", &["action-key"], 0.5);
    hint.set_valign(gtk::Align::Center);
    toggle_row.pack_start(&hint, false, false, 0);
    let switch = gtk::Switch::new();
    switch.set_can_focus(false);
    switch.set_valign(gtk::Align::Center);
    switch.set_active(autolock_enabled());
    switch.connect_state_set(|_, on| {
        ui::spawn(&[&dmon(), "autolock", if on { "on" } else { "off" }]);
        glib::Propagation::Proceed
    });
    toggle_row.pack_end(&switch, false, false, 0);
    grid.pack_start(&toggle_row, false, false, 0);
    root.pack_start(&grid, false, false, 0);

    ui::close_on_outside_click(&window, &root, handle);
    let selected: Cell<Option<usize>> = Cell::new(None);
    // The key that selects Sleep must be released before we arm wake-on-input.
    let sleep_key = Rc::new(Cell::new(None));
    let released = sleep_key.clone();
    window.connect_key_release_event(move |_, event| {
        if released.get() == Some(event.keyval()) {
            released.set(None);
            run_action(SLEEP_ACTION, handle);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.connect_key_press_event(move |_, event| {
        let pressed = event.keyval();
        let activate = |index| {
            if index == SLEEP_ACTION {
                sleep_key.set(Some(pressed));
            } else {
                run_action(index, handle);
            }
        };
        if pressed == key::Escape {
            ui::close_later(handle);
        } else if let Some(next) = moved(selected.get(), pressed) {
            if let Some(old) = selected.replace(Some(next)) {
                buttons[old].style_context().remove_class("kb-active");
            }
            buttons[next].style_context().add_class("kb-active");
        } else if matches!(pressed, key::Return | key::KP_Enter | key::space) {
            if let Some(index) = selected.get() {
                activate(index);
            }
        } else {
            let lower = pressed.to_lower().to_unicode().map(|c| c.to_ascii_uppercase().to_string());
            if lower.as_deref() == Some("A") {
                switch.set_active(!switch.is_active());
            } else if let Some(index) = ACTIONS.iter().position(|a| Some(a.key) == lower.as_deref()) {
                activate(index);
            } else {
                return glib::Propagation::Proceed;
            }
        }
        glib::Propagation::Stop
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || motion::show_at_button(&shown, &panel, "power", BAR_HEIGHT, GAP)),
        cleanup: Box::new(|| {}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The session actions cannot be clicked in a test: pin them down here.
    #[test]
    fn each_tile_runs_its_session_action() {
        assert!(command(0)[0].ends_with("/sway/lock.sh"));
        assert_eq!(command(1), [command(0)[0].as_str(), "--sleep"]);
        assert_eq!(command(2), LOG_OUT);
        assert!(LOG_OUT[2].ends_with("exec swaymsg exit"));
        assert_eq!(command(3), ["systemctl", "reboot"]);
        assert_eq!(command(4), ["systemctl", "poweroff"]);
        assert_eq!(ACTIONS.map(|a| a.key), ["L", "S", "E", "R", "P"]);
        assert_eq!(moved(Some(2), key::Down), Some(4));
        assert_eq!(moved(Some(4), key::Up), Some(2));
        assert_eq!(moved(None, key::Left), Some(4));
    }
}

//! Dmon Tools: one bar button for Shield, Focus, Text grab, the hotspot and exams.
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, text};
use crate::{exam, focus, motion, shield, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::rc::Rc;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const FIREWALL: usize = 0;

/// glyph, title, what it does, shortcut
const TOOLS: [(&str, &str, &str, &str); 4] = [
    ("\u{F0498}", "Dmon Shield", "Firewall, updates and open ports", "Super+Alt+S"),
    ("\u{F13AB}", "Focus mode", "Timer, muted alerts, blocked sites", "Super+Alt+F"),
    ("\u{F113A}", "Text grab", "Copy or translate text on screen", "Super+Alt+T"),
    ("\u{F0003}", "Hotspot doctor", "Phones, data used and Wi-Fi advice", "Super+Shift+H"),
];

/// Text grab must not catch this panel; the others replace it.
fn open(handle: Handle, tool: usize) {
    match tool {
        0 => ui::open_popup_from(handle, &["shield"]),
        1 => ui::open_popup_from(handle, &["focus"]),
        2 => {
            glib::idle_add_local_once(move || {
                handle.close_now();
                ui::spawn(&[&util::config_home().join("sway/text-grab.sh").to_string_lossy()]);
            });
        }
        _ => ui::open_popup_from(handle, &["hotspot"]),
    }
}

fn exam_row(handle: Handle) -> gtk::Box {
    let row = boxed(gtk::Orientation::Horizontal, 12, &["tools-exam"]);
    row.pack_start(&text("\u{F0474}", &["tools-icon"], 0.5, None), false, false, 0);
    let words = boxed(gtk::Orientation::Vertical, 1, &[]);
    words.pack_start(&text("Exam mode", &["tools-title"], 0.0, None), false, false, 0);
    let note = text("No interruptions, auto-lock off", &["tools-detail"], 0.0, Some(34));
    words.pack_start(&note, false, false, 0);
    row.pack_start(&words, true, true, 0);
    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_active(exam::active());
    ui::accessible_name(&toggle, "Exam mode");
    row.pack_end(&toggle, false, false, 0);
    toggle.connect_state_set(move |toggle, on| {
        if toggle.state() == on {
            return glib::Propagation::Proceed;
        }
        toggle.set_sensitive(false);
        let (toggle, note) = (toggle.clone(), note.clone());
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || exam::set(on)).await;
            if !handle.is_open() {
                return;
            }
            match result.unwrap_or_else(|_| Err("Exam mode could not be changed.".into())) {
                Ok(()) => toggle.set_state(on),
                Err(why) => {
                    note.set_text(&why);
                    toggle.set_active(toggle.state());
                }
            }
            toggle.set_sensitive(true);
        });
        glib::Propagation::Stop
    });
    row
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "tools", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 6, &["wifi-popup-panel", "tools-panel", motion::SLIDE_IN_RIGHT]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);
    root.pack_start(&text("Dmon Tools", &["title"], 0.0, None), false, false, 2);

    let left = focus::session().map_or(0, |s| s.left(focus::now())).div_ceil(60);
    let mut details = Vec::new();
    for (at, (glyph, title, detail, keys)) in TOOLS.iter().enumerate() {
        let button = gtk::Button::new();
        button.style_context().add_class("tools-row");
        button.set_tooltip_text(Some(keys));
        ui::accessible_name(&button, title);
        let line = boxed(Horizontal, 12, &[]);
        line.pack_start(&text(glyph, &["tools-icon"], 0.5, None), false, false, 0);
        let words = boxed(Vertical, 1, &[]);
        words.pack_start(&text(title, &["tools-title"], 0.0, None), false, false, 0);
        let detail = if at == 1 && left > 0 { format!("Running, {left} min left") } else { detail.to_string() };
        let detail = text(&detail, &["tools-detail"], 0.0, Some(34));
        words.pack_start(&detail, false, false, 0);
        line.pack_start(&words, true, true, 0);
        line.pack_end(&text("›", &["tools-detail"], 0.5, None), false, false, 0);
        button.add(&line);
        button.connect_clicked(move |_| open(handle, at));
        root.pack_start(&button, false, false, 0);
        details.push(detail);
    }
    root.pack_start(&exam_row(handle), false, false, 0);

    ui::close_on_outside_click(&window, &root, handle);
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::_1 => open(handle, 0),
            key::_2 => open(handle, 1),
            key::_3 => open(handle, 2),
            key::_4 => open(handle, 3),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });

    let details = Rc::new(details);
    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_at_button(&shown, &panel, "tools", BAR_HEIGHT, GAP);
            glib::spawn_future_local(async move {
                let Ok(firewall) = gio::spawn_blocking(shield::firewall).await else { return };
                if handle.is_open() {
                    let on = firewall.on || firewall.other.is_some();
                    details[FIREWALL].set_text(if on { "Firewall on · updates and ports" } else { "Firewall off · updates and ports" });
                }
            });
        }),
        cleanup: Box::new(|| {}),
    }
}

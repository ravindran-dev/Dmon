//! Power profile chooser, opened by the bar's power profile button.
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, set_class, text};
use crate::{motion, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;

/// id, glyph, title, what the Dmon power daemon does under it
const PROFILES: [(&str, &str, &str, &str); 3] = [
    ("performance", "\u{F04C5}", "Performance", "Full CPU speed · full refresh rate"),
    ("balanced", "\u{F0F85}", "Balanced", "Everyday use · full refresh rate"),
    ("power-saver", "\u{F032A}", "Power saver", "60 Hz · no blur · brightness ≤ 45%"),
];

#[derive(Clone, Debug, Default, PartialEq)]
struct Power {
    current: String,
    offered: Vec<String>,
    /// Why performance is limited right now, if it is.
    degraded: Option<String>,
    battery: String,
    call: bool,
}

/// Profile names and any performance limit from `powerprofilesctl list`.
fn parse_list(list: &str) -> (Vec<String>, Option<String>) {
    let mut offered = Vec::new();
    let mut degraded = None;
    for line in list.lines() {
        let line = line.trim();
        let name = line.strip_prefix('*').unwrap_or(line).trim();
        if let Some(id) = name.strip_suffix(':').filter(|id| PROFILES.iter().any(|p| p.0 == *id)) {
            offered.push(id.to_string());
        }
        if let Some(value) = line.strip_prefix("Degraded:").map(str::trim) {
            if !value.is_empty() && value != "no" {
                degraded = Some(value.to_string());
            }
        }
    }
    (offered, degraded)
}

fn describe_battery(status: &str, capacity: &str) -> String {
    let state = match status {
        "Charging" => "Charging",
        "Discharging" => "On battery",
        _ => "Plugged in",
    };
    format!("{state} · {capacity}%")
}

fn battery() -> String {
    let supplies = std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten();
    let mut cells: Vec<_> =
        supplies.filter(|e| e.file_name().to_string_lossy().starts_with("BAT")).map(|e| e.path()).collect();
    cells.sort();
    cells.first().map_or_else(String::new, |b| {
        describe_battery(&util::read_trim(b.join("status")), &util::read_trim(b.join("capacity")))
    })
}

fn read() -> Result<Power, String> {
    let ask = |what| util::run(&["powerprofilesctl", what], Duration::from_secs(3));
    let (got, current) = ask("get");
    let (listed, list) = ask("list");
    if !got || !listed {
        return Err("Power profiles are unavailable. Is power-profiles-daemon running?".into());
    }
    let (offered, degraded) = parse_list(&list);
    let call = util::runtime_dir().join("dmon-call-mode").exists();
    Ok(Power { current: current.trim().to_string(), offered, degraded, battery: battery(), call })
}

fn choose(profile: &str) -> Result<Power, String> {
    let (ok, out) = util::run(&["powerprofilesctl", "set", profile], Duration::from_secs(5));
    if !ok {
        let why = out.trim();
        return Err(if why.is_empty() { "The profile could not be changed.".into() } else { why.to_string() });
    }
    read()
}

struct View {
    handle: Handle,
    power: RefCell<Power>,
    busy: Cell<bool>,
    subtitle: gtk::Label,
    rows: Vec<(gtk::Button, gtk::Label, gtk::Label)>,
    note: gtk::Label,
    error: gtk::Label,
}

impl View {
    fn show_result(&self, result: Result<Power, String>) {
        match result {
            Ok(power) => {
                self.power.replace(power);
                self.render();
            }
            Err(message) => {
                self.error.set_text(&message);
                self.error.show();
            }
        }
    }

    fn render(&self) {
        let power = self.power.borrow();
        self.subtitle.set_text(&power.battery);
        for ((id, _, _, detail), (button, mark, line)) in PROFILES.iter().zip(&self.rows) {
            let selected = power.current == *id;
            button.set_visible(power.offered.iter().any(|p| p == id));
            set_class(button, "selected", selected);
            mark.set_text(if selected { "\u{F012C}" } else { "" });
            match &power.degraded {
                Some(why) if *id == "performance" => line.set_text(&format!("Limited right now: {why}")),
                _ => line.set_text(detail),
            }
        }
        self.note.set_text(if power.call {
            "Call mode is on: effects are paused."
        } else {
            "Plugging in or unplugging switches this automatically."
        });
        self.note.set_visible(power.call || !power.battery.is_empty());
    }

    fn refresh(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let view = self.clone();
        glib::spawn_future_local(async move {
            let Ok(result) = gio::spawn_blocking(read).await else { return };
            if view.handle.is_open() && !view.busy.get() {
                view.show_result(result);
            }
        });
    }

    fn set(self: &Rc<Self>, index: usize) {
        let id = PROFILES[index].0;
        let offered = self.power.borrow().offered.iter().any(|p| p == id);
        if !offered || self.power.borrow().current == id || self.busy.replace(true) {
            return;
        }
        self.error.hide();
        let view = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || choose(id)).await;
            view.busy.set(false);
            if view.handle.is_open() {
                view.show_result(result.unwrap_or_else(|_| Err("The profile could not be changed.".into())));
            }
        });
    }
}

pub fn build(handle: Handle) -> Popup {
    use gtk::Orientation::{Horizontal, Vertical};
    let window = ui::overlay("wifi-popup", "profile", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    let root = boxed(Vertical, 0, &["wifi-popup-panel", "profile-panel", motion::SLIDE_IN_RIGHT]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_margin_end(GAP);
    window.add(&root);

    let head = boxed(Horizontal, 8, &["profile-header"]);
    head.pack_start(&text("Power profile", &["title"], 0.0, None), false, false, 0);
    let subtitle = text("", &["subtitle"], 1.0, None);
    subtitle.set_hexpand(true);
    head.pack_end(&subtitle, true, true, 0);
    root.pack_start(&head, false, false, 0);
    root.pack_start(&boxed(Horizontal, 0, &["wifi-separator"]), false, false, 0);

    let body = boxed(Vertical, 6, &["profile-body"]);
    let mut rows = Vec::new();
    for (at, (_, glyph, title, detail)) in PROFILES.iter().enumerate() {
        let button = gtk::Button::new();
        button.set_can_focus(false);
        button.set_no_show_all(true);
        button.style_context().add_class("profile-row");
        button.set_tooltip_text(Some(&format!("Key {}", at + 1)));
        ui::accessible_name(&button, title);
        let line = boxed(Horizontal, 12, &[]);
        line.pack_start(&text(glyph, &["profile-icon"], 0.5, None), false, false, 0);
        let words = boxed(Vertical, 1, &[]);
        words.pack_start(&text(title, &["profile-title"], 0.0, None), false, false, 0);
        let description = text(detail, &["profile-detail"], 0.0, Some(36));
        words.pack_start(&description, false, false, 0);
        line.pack_start(&words, true, true, 0);
        let mark = text("", &["profile-check"], 0.5, None);
        line.pack_end(&mark, false, false, 0);
        line.show_all();
        button.add(&line);
        body.pack_start(&button, false, false, 0);
        rows.push((button, mark, description));
    }
    let note = text("", &["profile-note"], 0.0, Some(40));
    note.set_no_show_all(true);
    body.pack_start(&note, false, false, 0);
    let error = text("", &["profile-error"], 0.0, Some(40));
    error.set_no_show_all(true);
    body.pack_start(&error, false, false, 0);
    root.pack_start(&body, false, false, 0);

    let view = Rc::new(View { handle, power: RefCell::default(), busy: Cell::new(false), subtitle, rows, note, error });
    for (at, (button, _, _)) in view.rows.iter().enumerate() {
        let v = view.clone();
        button.connect_clicked(move |_| v.set(at));
    }
    ui::close_on_outside_click(&window, &root, handle);
    let v = view.clone();
    window.connect_key_press_event(move |_, event| {
        match event.keyval() {
            key::Escape => ui::close_later(handle),
            key::_1 => v.set(0),
            key::_2 => v.set(1),
            key::_3 => v.set(2),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    // filled before it is shown, so the panel opens at its full size
    view.show_result(read());
    let v = view.clone();
    let poll = glib::timeout_add_seconds_local(2, move || {
        v.refresh();
        glib::ControlFlow::Continue
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || motion::show_at_button(&shown, &panel, "profile", BAR_HEIGHT, GAP)),
        cleanup: Box::new(move || poll.remove()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_profile_list() {
        let list = "  performance:\n    CpuDriver:\tintel_pstate\n    Degraded:   no\n\n* balanced:\n    CpuDriver:\tintel_pstate\n\n  power-saver:\n";
        assert_eq!(parse_list(list), (vec!["performance".into(), "balanced".into(), "power-saver".into()], None));
        assert_eq!(parse_list("  performance:\n    Degraded:   yes (lap-detected)\n").1.unwrap(), "yes (lap-detected)");
    }

    #[test]
    fn names_the_power_source() {
        assert_eq!(describe_battery("Discharging", "62"), "On battery · 62%");
        assert_eq!(describe_battery("Full", "100"), "Plugged in · 100%");
    }
}

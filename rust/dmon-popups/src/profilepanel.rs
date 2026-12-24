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

const BAR_HEIGHT: i32 = 34 + 8 + 6;
const GAP: i32 = 10;
const POWER_PROFILES: &str = "net.hadess.PowerProfiles";
const POWER_PATH: &str = "/net/hadess/PowerProfiles";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// id, glyph, title, what the Dmon power daemon does under it
const PROFILES: [(&str, &str, &str, &str); 3] = [
    ("performance", "\u{F04C5}", "Performance", "Full CPU speed · full refresh rate"),
    ("balanced", "\u{F0F85}", "Balanced", "Everyday use · full refresh rate"),
    ("power-saver", "\u{F032A}", "Power saver", "lowest refresh rate · no animations · brightness ≤ 45%"),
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
    let unavailable = "Power profiles are unavailable. Is power-profiles-daemon running?";
    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).map_err(|_| unavailable)?;
    let reply = bus.call_sync(
        Some(POWER_PROFILES), POWER_PATH, PROPERTIES, "GetAll", Some(&(POWER_PROFILES,).to_variant()),
        None, gio::DBusCallFlags::NONE, 1_500, gio::Cancellable::NONE,
    ).map_err(|_| unavailable)?;
    let mut power = parse_properties(&reply.child_value(0)).ok_or(unavailable)?;
    power.battery = battery();
    power.call = util::runtime_dir().join("dmon-call-mode").exists();
    Ok(power)
}

fn parse_properties(properties: &glib::Variant) -> Option<Power> {
    let properties = glib::VariantDict::new(Some(properties));
    let current = properties.lookup::<String>("ActiveProfile").ok()??;
    let profiles = properties.lookup_value("Profiles", None)?;
    let offered = profiles.iter()
        .filter_map(|profile| glib::VariantDict::new(Some(&profile)).lookup::<String>("Profile").ok().flatten())
        .filter(|id| PROFILES.iter().any(|p| p.0 == id))
        .collect();
    let degraded = properties.lookup::<String>("PerformanceDegraded").ok().flatten().filter(|why| !why.is_empty());
    Some(Power { current, offered, degraded, ..Power::default() })
}

fn choose(profile: &str) -> Result<Power, String> {
    let bus = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).map_err(|error| error.to_string())?;
    let args = (POWER_PROFILES, "ActiveProfile", profile.to_variant()).to_variant();
    bus.call_sync(Some(POWER_PROFILES), POWER_PATH, PROPERTIES, "Set", Some(&args), None,
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION, 5_000, gio::Cancellable::NONE,
    ).map_err(|error| error.to_string())?;
    read()
}

struct View {
    handle: Handle,
    power: RefCell<Power>,
    busy: Cell<bool>,
    refreshing: Cell<bool>,
    selection: Cell<u64>,
    subtitle: gtk::Label,
    rows: Vec<(gtk::Button, gtk::Label, gtk::Label)>,
    note: gtk::Label,
    error: gtk::Label,
}

impl View {
    fn show_result(&self, result: Result<Power, String>) {
        match result {
            Ok(power) => {
                self.error.hide();
                self.power.replace(power);
                self.render();
            }
            Err(message) => {
                if self.power.borrow().current.is_empty() {
                    self.subtitle.set_text("");
                }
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
            button.set_sensitive(!self.busy.get());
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
        if self.busy.get() || self.refreshing.replace(true) {
            return;
        }
        let view = self.clone();
        let selection = self.selection.get();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(read).await;
            view.refreshing.set(false);
            if view.handle.is_open() && !view.busy.get() && view.selection.get() == selection {
                view.show_result(result.unwrap_or_else(|_| Err("The profiles could not be loaded.".into())));
            }
        });
    }

    fn set(self: &Rc<Self>, index: usize) {
        let id = PROFILES[index].0;
        let offered = self.power.borrow().offered.iter().any(|p| p == id);
        if !offered || self.power.borrow().current == id || self.busy.replace(true) {
            return;
        }
        self.selection.set(self.selection.get() + 1);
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
    let subtitle = text("Loading…", &["subtitle"], 1.0, None);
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
        button.set_sensitive(false);
        button.show();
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

    let view = Rc::new(View {
        handle, power: RefCell::default(), busy: Cell::new(false), refreshing: Cell::new(false),
        selection: Cell::new(0), subtitle, rows, note, error,
    });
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
    let v = view.clone();
    let poll = glib::timeout_add_seconds_local(2, move || {
        v.refresh();
        glib::ControlFlow::Continue
    });

    let (shown, panel) = (window.clone(), root.clone());
    Popup {
        window,
        show: Box::new(move || {
            motion::show_at_button(&shown, &panel, "profile", BAR_HEIGHT, GAP);
            view.refresh();
        }),
        cleanup: Box::new(move || poll.remove()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_available_and_active_profiles() {
        let profiles = ["performance", "balanced", "power-saver"].map(|id| {
            let profile = glib::VariantDict::new(None);
            profile.insert("Profile", id);
            profile.end()
        });
        let properties = glib::VariantDict::new(None);
        properties.insert("ActiveProfile", "balanced");
        properties.insert("PerformanceDegraded", "lap-detected");
        properties.insert_value("Profiles", &glib::Variant::array_from_iter_with_type(
            glib::VariantTy::VARDICT, profiles,
        ));
        let power = parse_properties(&properties.end()).unwrap();
        assert_eq!(power.current, "balanced");
        assert_eq!(power.offered, ["performance", "balanced", "power-saver"]);
        assert_eq!(power.degraded.as_deref(), Some("lap-detected"));
    }

    #[test]
    fn names_the_power_source() {
        assert_eq!(describe_battery("Discharging", "62"), "On battery · 62%");
        assert_eq!(describe_battery("Full", "100"), "Plugged in · 100%");
    }
}

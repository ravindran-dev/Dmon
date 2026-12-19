//! Live battery information for the Waybar battery button.
use crate::host::{Handle, Popup};
use crate::ui::{self, boxed, label};
use crate::{motion, util};
use gtk::Orientation::{Horizontal, Vertical};
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use std::fs;
use std::path::Path;
use std::rc::Rc;

#[derive(Default)]
struct Battery {
    charge: Option<f64>,
    state: String,
    source: &'static str,
    estimate: Option<(f64, &'static str)>,
    watts: Option<f64>,
    health: Option<f64>,
    cycles: Option<u32>,
}

fn read(supplies: &Path) -> Option<Battery> {
    let mut devices: Vec<_> = fs::read_dir(supplies).ok()?.flatten().map(|item| item.path()).collect();
    devices.sort();
    let battery = devices.iter().find(|path| {
        util::read_trim(path.join("type")) == "Battery" && util::read_trim(path.join("present")) != "0"
    })?;
    let number = |name| util::read_trim(battery.join(name)).parse::<f64>().ok()
        .filter(|value| value.is_finite() && *value >= 0.0);
    let state = util::read_trim(battery.join("status"));
    let adapters = devices.iter().filter(|path| util::read_trim(path.join("type")) != "Battery");
    let on_ac = adapters.filter_map(|path| util::read_trim(path.join("online")).parse::<u8>().ok()).any(|online| online != 0);
    let source = if on_ac || state == "Charging" { "Plugged in" }
        else if state == "Discharging" { "On battery" } else { "Power source unavailable" };
    let rate = number("power_now").filter(|value| *value > 0.0);
    let current = number("current_now").filter(|value| *value > 0.0);
    let (now, full, hourly) = if let (Some(now), Some(full), Some(rate)) =
        (number("energy_now"), number("energy_full"), rate)
    {
        (Some(now), Some(full), Some(rate))
    } else {
        (number("charge_now"), number("charge_full"), current)
    };
    let estimate = match (state.as_str(), now, full, hourly) {
        ("Charging", Some(now), Some(full), Some(rate)) if full > now => Some(((full - now) / rate, "to full")),
        ("Discharging", Some(now), _, Some(rate)) if now > 0.0 => Some((now / rate, "remaining")),
        _ => None,
    };
    let health = [("energy_full", "energy_full_design"), ("charge_full", "charge_full_design")].into_iter()
        .find_map(|(full, design)| Some(number(full)? / number(design).filter(|design| *design > 0.0)? * 100.0))
        .filter(|value| *value > 0.0);
    Some(Battery {
        charge: number("capacity").filter(|value| *value <= 100.0),
        state,
        source,
        estimate,
        watts: rate.map(|value| value / 1_000_000.0),
        health,
        cycles: util::read_trim(battery.join("cycle_count")).parse().ok(),
    })
}

fn estimate_text(hours: f64, suffix: &str) -> Option<String> {
    let minutes = (hours * 60.0).round() as u32;
    match minutes {
        0..=59 => Some(format!("About {} min {suffix}", minutes.max(1))),
        60..=2_880 => Some(format!("About {} h {:02} min {suffix}", minutes / 60, minutes % 60)),
        _ => None,
    }
}

struct View {
    level: gtk::Label,
    status: gtk::Label,
    progress: gtk::ProgressBar,
    estimate: gtk::Label,
    metrics: gtk::Box,
    rate: Metric,
    health: Metric,
    cycles: Metric,
}

struct Metric {
    row: gtk::Box,
    value: gtk::Label,
}

impl Metric {
    fn add(parent: &gtk::Box, title: &str) -> Self {
        let row = boxed(Horizontal, 10, &["battery-metric"]);
        row.set_no_show_all(true);
        let name = label(title, &[], 0.0);
        row.pack_start(&name, true, true, 0);
        let value = label("", &["battery-value"], 1.0);
        row.pack_end(&value, false, false, 0);
        parent.pack_start(&row, false, false, 0);
        name.show();
        value.show();
        Self { row, value }
    }

    fn set(&self, text: Option<String>) -> bool {
        if let Some(text) = &text {
            self.value.set_text(text);
            self.row.show();
        } else {
            self.row.hide();
        }
        text.is_some()
    }
}

impl View {
    fn render(&self, battery: Option<Battery>) {
        let Some(battery) = battery else {
            self.level.set_text("—");
            self.status.set_text("No battery detected");
            self.progress.hide();
            self.estimate.hide();
            self.metrics.hide();
            return;
        };
        self.level.set_text(&battery.charge.map_or_else(|| "—".into(), |percent| format!("{percent:.0}%")));
        let state = match battery.state.as_str() {
            "Charging" => "Charging",
            "Full" => "Fully charged",
            "Not charging" if battery.source == "Plugged in" => "Not charging",
            _ => battery.source,
        };
        self.status.set_text(state);
        if let Some(charge) = battery.charge {
            self.progress.set_fraction(charge / 100.0);
            self.progress.show();
        } else {
            self.progress.hide();
        }
        if let Some(text) = battery.estimate.and_then(|(hours, suffix)| estimate_text(hours, suffix)) {
            self.estimate.set_text(&text);
            self.estimate.show();
        } else {
            self.estimate.hide();
        }
        let rate = self.rate.set(battery.watts.map(|watts| format!("{watts:.1} W")));
        let health = self.health.set(battery.health.map(|health| format!("{health:.0}% of design capacity")));
        let cycles = self.cycles.set(battery.cycles.map(|cycles| cycles.to_string()));
        self.metrics.set_visible(rate || health || cycles);
    }
}

pub fn build(handle: Handle) -> Popup {
    let window = ui::overlay("wifi-popup", "battery", KeyboardMode::OnDemand);
    window.style_context().add_class("wifi-popup");
    window.set_resizable(false);
    let panel = boxed(Vertical, 12, &["wifi-popup-panel", "battery-panel"]);
    panel.set_halign(gtk::Align::End);
    panel.set_valign(gtk::Align::Start);
    window.add(&panel);

    let header = boxed(Horizontal, 8, &[]);
    let icon = gtk::Image::from_icon_name(Some("battery-symbolic"), gtk::IconSize::Menu);
    icon.set_pixel_size(18);
    header.pack_start(&icon, false, false, 0);
    header.pack_start(&label("Battery", &["battery-title"], 0.0), true, true, 0);
    panel.pack_start(&header, false, false, 0);

    let charge = boxed(Vertical, 7, &["battery-charge-card"]);
    let line = boxed(Horizontal, 10, &[]);
    let level = label("—", &["battery-level"], 0.0);
    let status = label("Reading battery…", &["battery-status"], 1.0);
    line.pack_start(&level, false, false, 0);
    line.pack_start(&status, true, true, 0);
    charge.pack_start(&line, false, false, 0);
    let progress = gtk::ProgressBar::new();
    progress.set_no_show_all(true);
    charge.pack_start(&progress, false, false, 0);
    let estimate = label("", &["battery-status"], 0.0);
    estimate.set_no_show_all(true);
    charge.pack_start(&estimate, false, false, 0);
    panel.pack_start(&charge, false, false, 0);

    let metrics = boxed(Vertical, 4, &["battery-metrics"]);
    let rate = Metric::add(&metrics, "Battery power");
    let health = Metric::add(&metrics, "Battery health");
    let cycles = Metric::add(&metrics, "Charge cycles");
    metrics.set_no_show_all(true);
    panel.pack_start(&metrics, false, false, 0);

    let profiles = gtk::Button::with_label("Power profiles  ›");
    profiles.style_context().add_class("battery-profile-link");
    profiles.connect_clicked(move |_| {
        let script = util::config_home().join("sway/waybar/scripts/popup.sh");
        ui::spawn(&[&script.to_string_lossy(), "profile"]);
    });
    panel.pack_start(&profiles, false, false, 0);
    ui::close_on_outside_click(&window, &panel, handle);
    window.connect_key_press_event(move |_, event| {
        if event.keyval() == gtk::gdk::keys::constants::Escape {
            ui::close_later(handle);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });

    let view = Rc::new(View { level, status, progress, estimate, metrics, rate, health, cycles });
    let refresh = move || {
        let view = view.clone();
        glib::spawn_future_local(async move {
            let Ok(battery) = gtk::gio::spawn_blocking(|| read(Path::new("/sys/class/power_supply"))).await else { return };
            if handle.is_open() {
                view.render(battery);
            }
        });
    };
    let shown = window.clone();
    let tick = Rc::new(std::cell::RefCell::new(None));
    let timer = tick.clone();
    Popup {
        window,
        show: Box::new(move || {
            motion::show_at_button(&shown, &panel, "battery", 48, 10);
            refresh();
            timer.replace(Some(glib::timeout_add_seconds_local(10, move || {
                refresh();
                glib::ControlFlow::Continue
            })));
        }),
        cleanup: Box::new(move || {
            if let Some(timer) = tick.take() {
                timer.remove();
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_health_and_remaining_time_from_battery_energy() {
        let root = tempfile::tempdir().unwrap();
        let battery = root.path().join("BAT0");
        fs::create_dir(&battery).unwrap();
        for (field, value) in [("type", "Battery"), ("status", "Discharging"), ("capacity", "50"),
            ("energy_now", "20000000"), ("energy_full", "40000000"), ("energy_full_design", "50000000"),
            ("power_now", "10000000"), ("cycle_count", "49")]
        {
            fs::write(battery.join(field), value).unwrap();
        }
        let data = read(root.path()).unwrap();
        assert_eq!(data.source, "On battery");
        assert_eq!(data.health, Some(80.0));
        assert_eq!(data.cycles, Some(49));
        assert_eq!(data.estimate, Some((2.0, "remaining")));
    }
}

//! Ambient desktop cards on Sway's bottom layer, above the wallpaper.
#[path = "desktop_date.rs"]
mod desktop_date;
#[path = "desktop_power.rs"]
mod desktop_power;

use desktop_power::{DisplayState, Power};

use crate::account::{format, now};
use crate::hub::{cpu_times, memory};
use crate::ui::{boxed, empty, label, set_class};
use crate::{calendar, overlay, theme, util};
use gtk::gdk;
use gtk::gio::{self, prelude::*};
use gtk::glib::{self, DateTime};
use gtk::prelude::*;
use gtk::Orientation::{Horizontal, Vertical};
use gtk_layer_shell::{Edge, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub enum Widget {
    Clock,
    Calendar,
    CalendarMonth,
    System,
}

impl Widget {
    pub fn key(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::Calendar => "calendar",
            Self::CalendarMonth => "calendar-month",
            Self::System => "system",
        }
    }

    fn enabled(self, settings: &BTreeSet<String>) -> bool {
        settings.contains(self.key())
    }
}

pub const CHOICES: [(Widget, &str, &str); 4] = [
    (Widget::Clock, "Clock", "Local time and date"),
    (Widget::Calendar, "Calendar", "Date and today's agenda"),
    (Widget::CalendarMonth, "Month calendar", "Month view with today highlighted"),
    (Widget::System, "System usage", "CPU and memory, sampled every 15 seconds"),
];

fn path() -> PathBuf {
    util::config_home().join("dmon/desktop-widgets.json")
}

pub fn enabled() -> BTreeSet<String> {
    std::fs::read(path()).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
}

pub fn set(widget: Widget, show: bool) -> io::Result<()> {
    let mut settings = enabled();
    if show {
        settings.insert(widget.key().into());
    } else {
        settings.remove(widget.key());
    }
    util::write_atomic(&path(), &serde_json::to_vec_pretty(&settings)?)?;
    DESKTOP.with_borrow(|desktop| {
        if let Some(desktop) = desktop {
            desktop.rebuild(&settings);
        }
    });
    Ok(())
}

fn card(classes: &[&str], spacing: i32) -> gtk::Box {
    let card = boxed(Vertical, spacing, classes);
    card.style_context().add_class("widget-card");
    card
}

struct Clock {
    card: gtk::Box,
    time: gtk::Label,
    period: gtk::Label,
    date: gtk::Label,
}

impl Clock {
    fn new() -> Self {
        let card = card(&["clock"], 3);
        let line = boxed(Horizontal, 8, &[]);
        line.set_baseline_position(gtk::BaselinePosition::Bottom);
        let time = label("", &["time"], 0.0);
        let period = label("", &["period"], 0.0);
        period.set_valign(gtk::Align::Baseline);
        time.set_valign(gtk::Align::Baseline);
        line.pack_start(&time, false, false, 0);
        line.pack_start(&period, false, false, 0);
        card.pack_start(&line, false, false, 0);
        let date = label("", &["muted", "date"], 0.0);
        card.pack_start(&date, false, false, 0);
        Self { card, time, period, date }
    }

    fn update(&self, now: &DateTime) {
        self.time.set_text(format(now, "%I:%M").trim_start_matches('0'));
        self.period.set_text(&format(now, "%p"));
        self.date.set_text(&format(now, "%A, %-d %B"));
    }
}

struct Calendar {
    card: gtk::Box,
    title: gtk::Label,
    grid: gtk::Grid,
    date: Cell<Option<(i32, i32, i32)>>,
}

impl Calendar {
    fn new() -> Self {
        let card = card(&["calendar"], 10);
        let title = label("", &["widget-heading"], 0.0);
        card.pack_start(&title, false, false, 0);
        let grid = gtk::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(2);
        grid.set_row_spacing(2);
        card.pack_start(&grid, false, false, 0);
        Self { card, title, grid, date: Cell::new(None) }
    }

    fn update(&self, now: &DateTime) {
        let today = (now.year(), now.month(), now.day_of_month());
        if self.date.replace(Some(today)) == Some(today) {
            return;
        }
        self.title.set_text(&format(now, "%B %Y"));
        empty(&self.grid);
        let weeks = calendar::weeks(now.year(), now.month());
        for (column, day) in weeks[0].iter().enumerate() {
            let short = format(day, "%a").chars().take(2).collect::<String>();
            self.grid.attach(&label(&short, &["day", "muted"], 0.5), column as i32, 0, 1, 1);
        }
        for (row, week) in weeks.iter().enumerate() {
            for (column, day) in week.iter().enumerate() {
                let number = label(&day.day_of_month().to_string(), &["day"], 0.5);
                set_class(&number, "outside-month", day.month() != now.month());
                set_class(&number, "today", (day.year(), day.month(), day.day_of_month()) == today);
                self.grid.attach(&number, column as i32, row as i32 + 1, 1, 1);
            }
        }
        self.grid.show_all();
    }
}

struct Meter {
    value: gtk::Label,
    bar: gtk::ProgressBar,
}

impl Meter {
    fn add(card: &gtk::Box, title: &str) -> Self {
        let block = boxed(Vertical, 6, &[]);
        let line = boxed(Horizontal, 6, &[]);
        line.pack_start(&label(title, &["muted"], 0.0), false, false, 0);
        let value = label("—", &["meter-value"], 1.0);
        line.pack_end(&value, false, false, 0);
        block.pack_start(&line, false, false, 0);
        let bar = gtk::ProgressBar::new();
        bar.set_hexpand(true);
        block.pack_start(&bar, false, false, 0);
        card.pack_start(&block, false, false, 0);
        Self { value, bar }
    }

    fn update(&self, fraction: f64, text: &str) {
        if self.value.text() != text {
            self.value.set_text(text);
        }
        let fraction = (fraction.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        if self.bar.fraction() != fraction {
            self.bar.set_fraction(fraction);
        }
    }
}

struct System {
    card: gtk::Box,
    cpu: Meter,
    ram: Meter,
}

impl System {
    fn new() -> Self {
        let card = card(&["system"], 11);
        card.pack_start(&label("System usage", &["widget-heading"], 0.0), false, false, 0);
        let cpu = Meter::add(&card, "CPU");
        let ram = Meter::add(&card, "Memory");
        Self { card, cpu, ram }
    }
}

struct Shelf {
    window: gtk::Window,
    clock: Option<Clock>,
    date: Option<desktop_date::DateCard>,
    calendar: Option<Calendar>,
    system: Option<System>,
}

impl Shelf {
    fn new(monitor: &gdk::Monitor, enabled: &BTreeSet<String>) -> Self {
        let window = overlay::window("dmon-desktop-widgets", "");
        set_class(&window, "dmon-desktop-widgets", true);
        window.set_resizable(false);
        window.set_layer(Layer::Bottom);
        window.set_monitor(monitor);
        window.set_exclusive_zone(0);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_layer_shell_margin(Edge::Top, 16);
        window.set_layer_shell_margin(Edge::Left, 16);
        overlay::click_through(&window);

        let column = boxed(Vertical, 12, &["widgets"]);
        column.set_width_request(242);
        let clock = Widget::Clock.enabled(enabled).then(Clock::new);
        let date = Widget::Calendar.enabled(enabled).then(desktop_date::DateCard::new);
        let calendar = Widget::CalendarMonth.enabled(enabled).then(Calendar::new);
        let system = Widget::System.enabled(enabled).then(System::new);
        for card in [
            clock.as_ref().map(|widget| &widget.card),
            date.as_ref().map(|widget| &widget.root),
            calendar.as_ref().map(|widget| &widget.card),
            system.as_ref().map(|widget| &widget.card),
        ].into_iter().flatten() {
            column.pack_start(card, false, false, 0);
        }
        window.add(&column);
        Self { window, clock, date, calendar, system }
    }
}

struct Desktop {
    display: gdk::Display,
    shelves: RefCell<Vec<Shelf>>,
    clock_timer: RefCell<Option<glib::SourceId>>,
    usage_timer: RefCell<Option<glib::SourceId>>,
    cpu: Cell<Option<(u64, u64)>>,
    power: Cell<Power>,
    watching_power: Cell<bool>,
    power_proxy: RefCell<Option<gio::DBusProxy>>,
    _theme_monitor: Option<gio::FileMonitor>,
}

impl Desktop {
    fn rebuild(self: &Rc<Self>, enabled: &BTreeSet<String>) {
        for shelf in self.shelves.take() {
            shelf.window.close();
        }
        if CHOICES.iter().any(|(widget, _, _)| widget.enabled(enabled)) {
            self.shelves.replace((0..self.display.n_monitors())
                .filter_map(|index| self.display.monitor(index))
                .map(|monitor| Shelf::new(&monitor, enabled))
                .collect());
        }
        for shelf in self.shelves.borrow().iter() {
            shelf.window.show_all();
        }
        if !self.shelves.borrow().is_empty() && !self.watching_power.replace(true) {
            self.watch_power();
        }
        self.schedule(true);
    }

    fn schedule(self: &Rc<Self>, refresh: bool) {
        for timer in [&self.clock_timer, &self.usage_timer] {
            if let Some(timer) = timer.take() {
                timer.remove();
            }
        }
        if self.power.get().display == DisplayState::Off {
            self.cpu.set(None);
            return;
        }
        let shelves = self.shelves.borrow();
        let clock = shelves.iter().any(|s| s.clock.is_some() || s.date.is_some() || s.calendar.is_some());
        let system = shelves.iter().any(|s| s.system.is_some());
        drop(shelves);
        if clock {
            self.tick_clock();
        }
        if system {
            self.schedule_usage(refresh);
        }
    }

    fn schedule_usage(self: &Rc<Self>, refresh: bool) {
        let seed = self.cpu.get().is_none();
        if refresh {
            self.sample_usage();
        }
        let desktop = Rc::downgrade(self);
        let interval = if seed { 2 } else { self.power.get().usage_seconds(false) };
        self.usage_timer.replace(Some(glib::timeout_add_seconds_local_once(interval, move || {
            if let Some(desktop) = desktop.upgrade() {
                desktop.usage_timer.take();
                desktop.schedule_usage(true);
            }
        })));
    }

    fn watch_power(self: &Rc<Self>) {
        let desktop = Rc::downgrade(self);
        desktop_power::watch_displays(move |display| {
            let Some(desktop) = desktop.upgrade() else { return };
            let old = desktop.power.get();
            if old.display != display {
                desktop.power.set(Power { display, ..old });
                desktop.schedule(display == DisplayState::Visible || old.display == DisplayState::Off);
            }
        });
        let desktop = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Some(proxy) = desktop_power::battery_proxy().await else { return };
            let Some(view) = desktop.upgrade() else { return };
            view.set_battery(proxy.cached_property("OnBattery").and_then(|value| value.get()).unwrap_or(false));
            proxy.connect_local("g-properties-changed", false, move |args| {
                let view = desktop.upgrade()?;
                let proxy = args.first()?.get::<gio::DBusProxy>().ok()?;
                let on_battery = proxy.cached_property("OnBattery")?.get::<bool>()?;
                view.set_battery(on_battery);
                None
            });
            view.power_proxy.replace(Some(proxy));
        });
    }

    fn set_battery(self: &Rc<Self>, on_battery: bool) {
        let old = self.power.get();
        if old.on_battery != on_battery {
            self.power.set(Power { on_battery, ..old });
            self.schedule(false);
        }
    }

    fn tick_clock(self: &Rc<Self>) {
        let now = now();
        for shelf in self.shelves.borrow().iter() {
            if let Some(clock) = &shelf.clock {
                clock.update(&now);
            }
            if let Some(date) = &shelf.date {
                date.update(&now);
            }
            if let Some(calendar) = &shelf.calendar {
                calendar.update(&now);
            }
        }
        let desktop = Rc::downgrade(self);
        let seconds = (60 - now.second()) as u32;
        self.clock_timer.replace(Some(glib::timeout_add_seconds_local_once(seconds, move || {
            if let Some(desktop) = desktop.upgrade() {
                desktop.clock_timer.take();
                desktop.tick_clock();
            }
        })));
    }

    fn sample_usage(&self) {
        let current = cpu_times(&util::read_trim("/proc/stat"));
        let cpu = self.cpu.replace(current).zip(current).map(|(before, after)| {
            after.0.saturating_sub(before.0) as f64 / after.1.saturating_sub(before.1).max(1) as f64
        });
        let ram = memory(&util::read_trim("/proc/meminfo"));
        for system in self.shelves.borrow().iter().filter_map(|shelf| shelf.system.as_ref()) {
            if let Some(cpu) = cpu {
                system.cpu.update(cpu, &format!("{:.0}%", cpu * 100.0));
            }
            if let Some((used, total)) = ram {
                let gib = |bytes| bytes as f64 / (1u64 << 30) as f64;
                system.ram.update(used as f64 / total.max(1) as f64, &format!("{:.1} / {:.1} GiB", gib(used), gib(total)));
            }
        }
    }
}

thread_local!(static DESKTOP: RefCell<Option<Rc<Desktop>>> = const { RefCell::new(None) });

pub fn start() {
    if !gtk_layer_shell::is_supported() {
        return;
    }
    let (Some(display), Some(screen)) = (gdk::Display::default(), gdk::Screen::default()) else { return };
    let provider = gtk::CssProvider::new();
    gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let load_style = move || {
        let css = theme::resolve_colors(concat!(include_str!("desktop-widgets.css"), "\n", include_str!("desktop-date.css")), &theme::tokens());
        if let Err(error) = provider.load_from_data(css.as_bytes()) {
            eprintln!("Dmon desktop widgets: {error}");
        }
    };
    load_style();
    let monitor = gio::File::for_path(theme::tokens_path())
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .ok();
    if let Some(monitor) = &monitor {
        monitor.connect_changed(move |_, _, _, _| load_style());
    }
    let desktop = Rc::new(Desktop {
        display,
        shelves: RefCell::default(),
        clock_timer: RefCell::default(),
        usage_timer: RefCell::default(),
        cpu: Cell::default(),
        power: Cell::default(),
        watching_power: Cell::default(),
        power_proxy: RefCell::default(),
        _theme_monitor: monitor,
    });
    let added = Rc::downgrade(&desktop);
    desktop.display.connect_monitor_added(move |_, _| {
        if let Some(desktop) = added.upgrade() {
            desktop.rebuild(&enabled());
        }
    });
    let removed = Rc::downgrade(&desktop);
    desktop.display.connect_monitor_removed(move |_, _| {
        if let Some(desktop) = removed.upgrade() {
            desktop.rebuild(&enabled());
        }
    });
    desktop.rebuild(&enabled());
    DESKTOP.replace(Some(desktop));
}

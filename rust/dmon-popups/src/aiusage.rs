//! AI usage: what is left of the Claude Code, Codex and Antigravity limits.
//! The numbers come from the monitor (`dmon-daemon ai-usage daemon`).
use crate::host::{self, Handle, Popup};
use crate::ui::{self, boxed, label, set_class};
use crate::{aiconf, motion, util};
use gtk::gdk::keys::constants as key;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk_layer_shell::KeyboardMode;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const BAR_HEIGHT: i32 = 48;
const WIDTH: i32 = 424;
const RING: f64 = 92.0;
const DOT: &str = "●";
use gtk::Orientation::{Horizontal, Vertical};

type Rgb = (f64, f64, f64);

/// Outer and inner ring.
fn accent(provider: &str) -> [Rgb; 2] {
    match provider {
        "claude" => [(0.851, 0.541, 0.373), (0.949, 0.733, 0.612)],
        "codex" => [(0.420, 0.608, 0.910), (0.651, 0.765, 0.957)],
        _ => [(0.659, 0.333, 0.969), (0.220, 0.741, 0.973)],
    }
}

// ---- wording

fn tokens(n: &Value) -> String {
    let Some(n) = n.as_f64() else { return "—".into() };
    for (unit, size) in [("B", 1e9), ("M", 1e6), ("k", 1e3)] {
        if n >= size {
            return format!("{:.1}{unit}", n / size).replace(".0", "");
        }
    }
    (n as i64).to_string()
}

fn time_left(at: Option<f64>) -> String {
    let Some(at) = at.filter(|t| *t != 0.0) else { return "reset time unknown".into() };
    let left = at - util::now();
    if left <= 0.0 {
        return "resetting…".into();
    }
    let s = left as i64;
    let (days, hours, minutes) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    match (days, hours) {
        (1.., _) => format!("resets in {days}d {hours}h"),
        (_, 1..) => format!("resets in {hours}h {minutes:02}m"),
        _ => format!("resets in {minutes}m {:02}s", s % 60),
    }
}

fn when(at: Option<f64>) -> String {
    at.filter(|t| *t != 0.0).map_or("unknown".into(), |t| aiconf::when(t, "%H:%M", "%b %d, %H:%M"))
}

fn ago(at: f64) -> String {
    match util::now() - at {
        d if d < 10.0 => "just now".into(),
        d if d < 90.0 => format!("{}s ago", d as i64),
        d if d < 5400.0 => format!("{} min ago", d as i64 / 60),
        d => format!("{} h ago", d as i64 / 3600),
    }
}

/// "claude-opus-5-5" -> "Opus 5.5"
fn model_name(id: &str) -> String {
    let name: Vec<char> = id.replace("claude-", "").chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| name.get(i)).is_some_and(char::is_ascii_digit);
    let dotted: String = name
        .iter()
        .enumerate()
        .map(|(i, &c)| if c == '-' && digit(i.checked_sub(1)) && digit(Some(i + 1)) { '.' } else { c })
        .collect();
    if dotted.contains('-') { aiconf::title_case(&dotted.replace('-', " ")) } else { dotted }
}

fn percent(left: f64) -> String {
    format!("{left:.0}%")
}

fn ellipsized(text: &str, classes: &[&str], xalign: f32) -> gtk::Label {
    let l = ui::text(text, classes, xalign, None);
    l.set_max_width_chars(36);
    l
}

fn dot(classes: &[&str]) -> gtk::Label {
    let l = label(DOT, classes, 0.0);
    l.set_valign(gtk::Align::Center);
    l
}

fn button(text: &str, classes: &[&str], work: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    for class in classes {
        b.style_context().add_class(class);
    }
    b.connect_clicked(move |_| work());
    b
}

// ---- rings and bars

#[derive(Default)]
struct RingState {
    values: Cell<[f64; 2]>,
    targets: Cell<[Option<f64>; 2]>,
    expired: Cell<[bool; 2]>,
}

/// Two concentric rings that ease to their new values.
struct Rings {
    area: gtk::DrawingArea,
    state: Rc<RingState>,
    moving: RefCell<Option<gtk::TickCallbackId>>,
}

impl Rings {
    fn new(provider: &str, light: bool) -> Rings {
        let area = gtk::DrawingArea::new();
        area.set_size_request(RING as i32, RING as i32);
        area.set_valign(gtk::Align::Center);
        let state = Rc::new(RingState::default());
        let (colors, shown) = (accent(provider), state.clone());
        area.connect_draw(move |_, cr| {
            let _ = draw_rings(cr, &shown, colors, light);
            glib::Propagation::Proceed
        });
        Rings { area, state, moving: RefCell::default() }
    }

    fn set(&self, targets: [Option<f64>; 2], expired: [bool; 2]) {
        self.state.targets.set(targets);
        self.state.expired.set(expired);
        if let Some(running) = self.moving.take() {
            running.remove();
        }
        let (state, from, begin) = (self.state.clone(), self.state.values.get(), Instant::now());
        let id = self.area.add_tick_callback(move |area, _| {
            let t = (begin.elapsed().as_secs_f64() / 0.55).min(1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            state.values.set(std::array::from_fn(|i| from[i] + (targets[i].unwrap_or(0.0) - from[i]) * eased));
            area.queue_draw();
            if t < 1.0 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
        self.moving.replace(Some(id));
    }
}

fn draw_rings(cr: &gtk::cairo::Context, state: &RingState, colors: [Rgb; 2], light: bool) -> Result<(), gtk::cairo::Error> {
    const LINE: f64 = 8.5;
    let center = RING / 2.0;
    for (i, radius) in [center - LINE / 2.0 - 2.0, center - LINE * 1.5 - 6.0].into_iter().enumerate() {
        let expired = state.expired.get()[i];
        if state.targets.get()[i].is_none() && !expired {
            continue;
        }
        let (r, g, b) = colors[i];
        cr.set_line_width(LINE);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_source_rgba(r, g, b, if light { 0.20 } else { 0.16 });
        if expired {
            cr.set_dash(&[2.0, 5.0], 0.0);
        }
        cr.new_path();
        cr.arc(center, center, radius, 0.0, 2.0 * PI);
        cr.stroke()?;
        cr.set_dash(&[], 0.0);
        let part = (state.values.get()[i] / 100.0).clamp(0.0, 1.0);
        if part > 0.001 && !expired {
            cr.set_source_rgba(r, g, b, 1.0);
            cr.arc(center, center, radius, -PI / 2.0, -PI / 2.0 + 2.0 * PI * part);
            cr.stroke()?;
        }
    }
    Ok(())
}

/// The slim bar of one window.
fn bar((r, g, b): Rgb, part: f64, light: bool) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(-1, 5);
    area.connect_draw(move |area, cr| {
        let (width, height) = (area.allocated_width() as f64, area.allocated_height() as f64);
        let fill = |length: f64, alpha: f64| {
            let (length, radius) = (length.max(height).min(width), height / 2.0);
            cr.set_source_rgba(r, g, b, alpha);
            cr.new_sub_path();
            cr.arc(length - radius, radius, radius, -PI / 2.0, PI / 2.0);
            cr.arc(radius, radius, radius, PI / 2.0, 3.0 * PI / 2.0);
            cr.close_path();
            let _ = cr.fill();
        };
        if width > 0.0 && height > 0.0 {
            fill(width, if light { 0.20 } else { 0.16 });
            if part > 0.005 {
                fill(width * part, 0.95);
            }
        }
        glib::Propagation::Proceed
    });
    area
}

// ---- one provider

struct Card {
    provider: &'static str,
    light: bool,
    root: gtk::Box,
    plan: gtk::Label,
    as_of: gtk::Label,
    rings: Rings,
    big: gtk::Label,
    big_sub: gtk::Label,
    legend: gtk::Box,
    facts: gtk::Box,
    error: gtk::Label,
    folder: Rc<RefCell<String>>,
    countdowns: RefCell<Vec<(gtk::Label, Option<f64>)>>,
}

impl Card {
    fn new(provider: &'static str, light: bool, open: impl Fn(&str) + 'static) -> Card {
        let root = boxed(Vertical, 12, &["au-card", &format!("au-{provider}")]);

        let head = boxed(Horizontal, 7, &[]);
        head.pack_start(&label(DOT, &["au-dot"], 0.0), false, false, 0);
        head.pack_start(&label(aiconf::title(provider), &["au-card-title"], 0.0), false, false, 0);
        let plan = label("", &["au-badge"], 0.0);
        plan.set_no_show_all(true);
        head.pack_start(&plan, false, false, 0);
        head.pack_start(&boxed(Horizontal, 0, &[]), true, true, 0);
        let as_of = label("", &["au-asof"], 0.0);
        head.pack_start(&as_of, false, false, 0);
        root.pack_start(&head, false, false, 0);

        let hero = boxed(Horizontal, 16, &[]);
        let rings = Rings::new(provider, light);
        hero.pack_start(&rings.area, false, false, 0);
        let right = boxed(Vertical, 8, &[]);
        right.set_valign(gtk::Align::Center);
        let row = boxed(Horizontal, 8, &[]);
        let big = label("—", &["au-big"], 0.0);
        let big_sub = label("", &["au-meta"], 0.0);
        big_sub.set_valign(gtk::Align::End);
        big_sub.set_margin_bottom(5);
        row.pack_start(&big, false, false, 0);
        row.pack_start(&big_sub, false, false, 0);
        right.pack_start(&row, false, false, 0);
        let legend = boxed(Vertical, 8, &[]);
        right.pack_start(&legend, false, false, 0);
        hero.pack_start(&right, true, true, 0);
        root.pack_start(&hero, false, false, 0);

        let line = gtk::Separator::new(Horizontal);
        line.style_context().add_class("au-sep");
        root.pack_start(&line, false, false, 0);
        let facts = boxed(Vertical, 5, &["au-facts"]);
        root.pack_start(&facts, false, false, 0);

        let foot = boxed(Horizontal, 8, &[]);
        let error = ui::text("", &["au-error"], 0.0, Some(30));
        error.set_no_show_all(true);
        foot.pack_start(&error, true, true, 0);
        let folder = Rc::new(RefCell::new(String::new()));
        let path = folder.clone();
        let data = button("\u{F024B}  Data folder", &["au-link"], move || {
            let path = path.borrow().clone();
            open(&path);
        });
        foot.pack_end(&data, false, false, 0);
        root.pack_start(&foot, false, false, 0);
        Card { provider, light, root, plan, as_of, rings, big, big_sub, legend, facts, error, folder, countdowns: RefCell::default() }
    }

    fn update(&self, p: &Value, stale_after: f64) {
        self.folder.replace(p["data_dir"].as_str().unwrap_or("").into());
        let plan = p["plan"].as_str().unwrap_or("");
        self.plan.set_text(&aiconf::title_case(plan));
        self.plan.set_visible(!plan.is_empty());

        let fetched = p["fetched_at"].as_f64().filter(|t| *t != 0.0);
        let stale = fetched.is_some_and(|t| util::now() - t > stale_after);
        let prefix = match p["source"].as_str() {
            Some("live") => "live · ",
            Some("cache") if self.provider == "claude" => "cached · ",
            _ => "as of ",
        };
        self.as_of.set_text(&fetched.map_or("no data".into(), |t| format!("{prefix}{}", when(Some(t)))));
        set_class(&self.as_of, "au-stale", stale);
        self.as_of.set_tooltip_text(Some(&if stale {
            format!("Older than {} min — shown as last reported", (stale_after / 60.0) as i64)
        } else {
            "When the provider last reported these numbers".into()
        }));

        let empty = vec![];
        let windows = p["windows"].as_array().unwrap_or(&empty);
        self.rings.set(
            std::array::from_fn(|i| windows.get(i).and_then(|w| w["remaining"].as_f64())),
            std::array::from_fn(|i| windows.get(i).is_some_and(|w| w["expired"] == true)),
        );
        let (big, sub) = match aiconf::tightest(&p["windows"]) {
            Some((w, left)) => (percent(left), format!("left · {} limit", w["label"].as_str().unwrap_or(""))),
            None => ("—".into(), "no active limit data".into()),
        };
        self.big.set_text(&big);
        self.big_sub.set_text(&sub);

        ui::empty(&self.legend);
        let countdowns = windows.iter().enumerate().map(|(i, w)| self.add_window(i.min(1), w)).collect();
        self.countdowns.replace(countdowns);
        ui::empty(&self.facts);
        self.add_facts(p);

        let error = self.problem(p);
        self.error.set_text(error.as_deref().unwrap_or(""));
        self.error.set_visible(error.is_some());
        self.root.show_all();
    }

    fn add_window(&self, i: usize, w: &Value) -> (gtk::Label, Option<f64>) {
        let expired = w["expired"] == true;
        let left = w["remaining"].as_f64();
        let root = boxed(Vertical, 3, &[]);
        let top = boxed(Horizontal, 6, &[]);
        top.pack_start(&dot(&["au-swatch", &format!("au-swatch-{i}")]), false, false, 0);
        top.pack_start(&label(w["label"].as_str().unwrap_or(""), &["au-win-name"], 0.0), false, false, 0);
        let value = match left {
            _ if expired => "resetting".into(),
            None => "unavailable".into(),
            Some(left) => format!("{} left", percent(left)),
        };
        top.pack_end(&label(&value, &["au-win-val"], 1.0), false, false, 0);
        root.pack_start(&top, false, false, 0);

        let part = left.filter(|_| !expired).map_or(0.0, |l| (l / 100.0).clamp(0.0, 1.0));
        root.pack_start(&bar(accent(self.provider)[i], part, self.light), false, false, 0);

        let bottom = boxed(Horizontal, 6, &[]);
        let resets = w["resets_at"].as_f64();
        let countdown = label(&time_left(resets), &["au-meta"], 0.0);
        bottom.pack_start(&countdown, false, false, 0);
        if let Some(used) = w["used"].as_f64().filter(|_| !expired) {
            bottom.pack_end(&label(&format!("{} used", percent(used)), &["au-meta"], 1.0), false, false, 0);
        }
        root.pack_start(&bottom, false, false, 0);
        self.legend.pack_start(&root, false, false, 0);
        (countdown, resets)
    }

    fn add_facts(&self, p: &Value) {
        let used = &p["tokens_today"];
        if used.is_object() {
            let cache = if self.provider == "claude" {
                let sum = used["cache_read"].as_i64().unwrap_or(0) + used["cache_write"].as_i64().unwrap_or(0);
                format!("cache {}", tokens(&sum.into()))
            } else {
                format!("cached {}", tokens(&used["cached_input"]))
            };
            let detail = format!("out {} · in {} · {cache}", tokens(&used["output"]), tokens(&used["input"]));
            self.fact("Tokens today", &tokens(&used["total"]), &detail, false);
        }
        let session = &p["session"];
        if session.is_object() {
            let mut about = vec![];
            if let Some(model) = session["model"].as_str().filter(|m| !m.is_empty()) {
                about.push(model_name(model));
            }
            if let Some(cwd) = session["cwd"].as_str().filter(|c| !c.is_empty()) {
                about.push(Path::new(cwd).file_name().map_or(cwd.into(), |n| n.to_string_lossy().into_owned()));
            }
            if let Some(n) = session["messages"].as_i64().filter(|n| *n > 0) {
                about.push(format!("{n} msgs"));
            }
            let active = session["active"] == true;
            let state =
                if active { "active now".into() } else { format!("last active {}", when(session["last_activity"].as_f64())) };
            self.fact("Session", &state, &about.join(" · "), active);
        } else if !used.is_object() {
            self.fact("Session", "no activity today", "", false);
        }
    }

    fn fact(&self, name: &str, value: &str, detail: &str, active: bool) {
        let row = boxed(Horizontal, 8, &[]);
        row.pack_start(&label(name, &["au-fact-key"], 0.0), false, false, 0);
        row.pack_start(&boxed(Horizontal, 0, &[]), true, true, 0);
        let column = boxed(Vertical, 1, &[]);
        let top = boxed(Horizontal, 5, &[]);
        top.set_halign(gtk::Align::End);
        if active {
            top.pack_start(&dot(&["au-active-dot"]), false, false, 0);
        }
        top.pack_start(&label(value, &["au-fact-val"], 1.0), false, false, 0);
        column.pack_start(&top, false, false, 0);
        if !detail.is_empty() {
            column.pack_start(&ellipsized(detail, &["au-meta"], 1.0), false, false, 0);
        }
        row.pack_start(&column, false, false, 0);
        self.facts.pack_start(&row, false, false, 0);
    }

    fn problem(&self, p: &Value) -> Option<String> {
        let claude = self.provider == "claude";
        if let Some(error) = p["error"].as_str() {
            return Some(format!("Last refresh failed: {error}"));
        }
        match p["live_error"].as_str()? {
            "rate_limited" => {
                let at = p["live_retry_at"].as_f64().map_or("soon".into(), |t| aiconf::when(t, "%H:%M", "%H:%M"));
                let shown = match p["source"].as_str() {
                    _ if !claude => "",
                    Some("live") => " (last live numbers)",
                    _ => " (Claude Code's cache)",
                };
                Some(format!("Live paused (rate limit) · resumes {at}{shown}"))
            }
            error if claude => Some(format!("Live unavailable ({error}) · showing cache")),
            error => Some(format!("Live unavailable ({error})")),
        }
    }

    fn tick(&self) {
        for (label, resets) in self.countdowns.borrow().iter() {
            label.set_text(&time_left(*resets));
        }
    }
}

// ---- the popup

const SWITCHES: [(&str, &str); 6] = [
    ("show_claude", "Show Claude Code"),
    ("show_codex", "Show Codex"),
    ("show_antigravity", "Show Antigravity"),
    ("claude_live", "Live Claude data (Claude Code login)"),
    ("antigravity_live", "Live Antigravity data (agy login)"),
    ("notifications", "Low-usage alerts (20% / 5%)"),
];

struct Empty {
    card: gtk::Box,
    text: gtk::Label,
    sub: gtk::Label,
    folder: gtk::Button,
    path: RefCell<String>,
}

struct Panel {
    handle: Handle,
    light: bool,
    provider: Cell<Option<&'static str>>,
    pinned: Rc<Cell<bool>>,
    state: RefCell<Value>,
    updated: gtk::Label,
    live_dot: gtk::Label,
    pin: gtk::Button,
    gear: gtk::Button,
    tabs: Vec<(Option<&'static str>, gtk::Button, gtk::Label)>,
    settings: gtk::Revealer,
    switches: Vec<(&'static str, gtk::Switch)>,
    loading: Cell<bool>,
    scroll: gtk::ScrolledWindow,
    list: gtk::Box,
    cards: RefCell<HashMap<&'static str, Card>>,
    empty: Empty,
}

/// The monitor's PID, only if that process really is the monitor.
fn monitor_pid() -> Option<i32> {
    let pid: i32 = util::read_trim(aiconf::pid_file()).parse().ok().filter(|p| *p > 1)?;
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args: Vec<&[u8]> = cmdline.split(|&b| b == 0).collect();
    (args.first()?.ends_with(b"dmon-daemon") && args.contains(&b"ai-usage".as_slice())).then_some(pid)
}

fn ask_monitor() -> bool {
    // SAFETY: a signal to a process verified to be the monitor.
    monitor_pid().is_some_and(|pid| unsafe { libc::kill(pid, libc::SIGUSR1) } == 0)
}

fn light_scheme() -> bool {
    let schema = "org.gnome.desktop.interface";
    let known = gio::SettingsSchemaSource::default().and_then(|s| s.lookup(schema, true));
    known.is_some_and(|s| s.has_key("color-scheme") && gio::Settings::new(schema).string("color-scheme").contains("light"))
}

impl Panel {
    fn select(self: &Rc<Self>, provider: Option<&'static str>) {
        self.provider.set(provider);
        host::set_args(provider.map(String::from).into_iter().collect());
        self.reload();
    }

    fn reload(self: &Rc<Self>) {
        let state = aiconf::read_json(aiconf::state_file()).unwrap_or_default();
        let config = aiconf::load();
        self.loading.set(true);
        for (key, switch) in &self.switches {
            switch.set_active(config[*key] == true);
        }
        self.loading.set(false);
        for (provider, tab, left) in &self.tabs {
            set_class(tab, "au-tab-active", *provider == self.provider.get());
            let tightest = provider.and_then(|p| aiconf::tightest(&state["providers"][p]["windows"]));
            left.set_text(&tightest.map(|w| percent(w.1)).unwrap_or_default());
            left.set_visible(tightest.is_some());
        }
        let stale_after = aiconf::number(&config, "stale_after_minutes", 180.0) * 60.0;
        let mut cards = self.cards.borrow_mut();
        let mut shown = 0;
        for provider in aiconf::PROVIDERS {
            let p = &state["providers"][provider];
            let wanted = self.provider.get().is_none_or(|only| only == provider);
            if wanted && aiconf::is_on(&config, &format!("show_{provider}")) && p["available"] == true {
                let card = cards.entry(provider).or_insert_with(|| {
                    let panel = Rc::downgrade(self);
                    let card = Card::new(provider, self.light, move |path| {
                        if let Some(panel) = panel.upgrade() {
                            panel.open(path);
                        }
                    });
                    self.list.pack_start(&card.root, false, false, 0);
                    card
                });
                card.update(p, stale_after);
                shown += 1;
            } else if let Some(card) = cards.get(provider) {
                card.root.hide();
            }
        }
        drop(cards);
        self.scroll.set_visible(shown > 0);
        self.empty.card.set_visible(shown == 0);
        if shown == 0 {
            self.explain_empty(&state);
        }
        self.state.replace(state);
        self.tick();
    }

    fn explain_empty(&self, state: &Value) {
        let (title, sub, folder) = match self.provider.get() {
            Some(provider) => {
                let p = &state["providers"][provider];
                let error = p["live_error"].as_str().or(p["error"].as_str());
                (format!("{} has no usage data yet.", aiconf::title(provider)), error, p["data_dir"].as_str().unwrap_or(""))
            }
            None => ("No Claude Code, Codex, or Antigravity usage data yet.".into(), None, ""),
        };
        self.empty.text.set_text(&title);
        self.empty.sub.set_text(sub.unwrap_or("Start a session and it appears here."));
        self.empty.path.replace(folder.into());
        self.empty.card.foreach(|child| child.show_all());
        self.empty.folder.set_visible(!folder.is_empty());
    }

    fn tick(&self) {
        let updated = self.state.borrow()["updated"].as_f64();
        let (text, stale) = match updated {
            Some(_) if monitor_pid().is_none() => ("Monitor offline — last saved data".into(), true),
            None if monitor_pid().is_none() => ("Monitor offline".into(), true),
            Some(at) if util::now() - at <= 60.0 => (format!("Updated {}", ago(at)), false),
            _ => ("Refresh delayed — data may be stale".into(), true),
        };
        self.updated.set_text(&text);
        set_class(&self.updated, "au-stale", stale);
        set_class(&self.live_dot, "au-stale", stale);
        for card in self.cards.borrow().values() {
            card.tick();
        }
    }

    fn refresh(&self) {
        self.updated.set_text(if ask_monitor() {
            "Refreshing…"
        } else {
            "Monitor not running — systemctl --user start ai-usage"
        });
    }

    fn toggle_pin(&self) {
        let pinned = !self.pinned.get();
        self.pinned.set(pinned);
        set_class(&self.pin, "au-on", pinned);
        let tip = if pinned { "Pinned - click outside won't close (P)" } else { "Keep open (P)" };
        self.pin.set_tooltip_text(Some(tip));
    }

    fn toggle_settings(&self) {
        let open = !self.settings.reveals_child();
        self.settings.set_reveal_child(open);
        set_class(&self.gear, "au-on", open);
    }

    fn change_setting(&self, key: &str, on: bool) {
        if self.loading.get() {
            return;
        }
        let mut config = aiconf::load();
        config[key] = on.into();
        if let Err(e) = aiconf::save(&config) {
            eprintln!("{}: {e}", aiconf::config_file().display());
        }
        self.refresh();
    }

    fn open(&self, path: &str) {
        if path.is_empty() {
            return;
        }
        ui::spawn(&["xdg-open", path]);
        if !self.pinned.get() {
            ui::close_later(self.handle);
        }
    }

    fn key(self: &Rc<Self>, pressed: gtk::gdk::keys::Key) -> bool {
        match pressed {
            key::Escape => ui::close_later(self.handle),
            key::r | key::R => self.refresh(),
            key::p | key::P => self.toggle_pin(),
            key::s | key::S => self.toggle_settings(),
            key::_1 => self.select(None),
            key::_2 => self.select(Some("claude")),
            key::_3 => self.select(Some("codex")),
            key::_4 => self.select(Some("antigravity")),
            _ => return false,
        }
        true
    }
}

pub fn build(handle: Handle) -> Popup {
    let provider = aiconf::PROVIDERS.into_iter().find(|p| host::has_arg(p));
    let light = light_scheme();
    let window = ui::overlay("ai-usage-popup", "ai-usage", KeyboardMode::OnDemand);
    window.style_context().add_class("au-window");
    let root = boxed(Vertical, 10, &["au-panel", if light { "au-light" } else { "au-dark" }]);
    root.set_halign(gtk::Align::End);
    root.set_valign(gtk::Align::Start);
    root.set_size_request(WIDTH, -1);
    window.add(&root);

    let panel = Rc::new_cyclic(|weak: &std::rc::Weak<Panel>| {
        let call = |work: fn(&Rc<Panel>)| {
            let weak = weak.clone();
            move || {
                if let Some(panel) = weak.upgrade() {
                    work(&panel);
                }
            }
        };

        // title, freshness and the four buttons
        let head = boxed(Horizontal, 6, &["au-head"]);
        let titles = boxed(Vertical, 2, &[]);
        titles.pack_start(&label("AI Usage", &["au-title"], 0.0), false, false, 0);
        let sub = boxed(Horizontal, 5, &[]);
        let live_dot = dot(&["au-live-dot"]);
        let updated = label("", &["au-meta"], 0.0);
        sub.pack_start(&live_dot, false, false, 0);
        sub.pack_start(&updated, false, false, 0);
        titles.pack_start(&sub, false, false, 0);
        head.pack_start(&titles, true, true, 0);
        let actions = boxed(Horizontal, 2, &["au-actions-pill"]);
        actions.set_valign(gtk::Align::Center);
        let icon = |glyph: &str, tip: &str, class: &str, work: fn(&Rc<Panel>)| {
            let b = button(glyph, &["au-icon-btn"], call(work));
            if !class.is_empty() {
                b.style_context().add_class(class);
            }
            b.set_tooltip_text(Some(tip));
            actions.pack_start(&b, false, false, 0);
            b
        };
        icon("\u{F0450}", "Refresh (R)", "", |p| p.refresh());
        let pin = icon("\u{F0403}", "Keep open (P)", "", |p| p.toggle_pin());
        let gear = icon("\u{F0493}", "Settings (S)", "", |p| p.toggle_settings());
        icon("\u{F0156}", "Close (Esc)", "au-close-btn", |p| ui::close_later(p.handle));
        head.pack_start(&actions, false, false, 0);
        root.pack_start(&head, false, false, 0);

        // provider tabs
        let bar = boxed(Horizontal, 3, &["au-tabs"]);
        let names = [(None, "All"), (Some("claude"), "Claude"), (Some("codex"), "Codex"), (Some("antigravity"), "Antigravity")];
        let tabs = names.map(|(provider, name)| {
            let tab = gtk::Button::new();
            tab.style_context().add_class("au-tab");
            let inner = boxed(Horizontal, 5, &[]);
            inner.set_halign(gtk::Align::Center);
            let left = label("", &["au-tab-pct"], 0.0);
            left.set_no_show_all(true);
            if let Some(provider) = provider {
                inner.pack_start(&dot(&["au-tab-dot", &format!("au-{provider}")]), false, false, 0);
            }
            inner.pack_start(&gtk::Label::new(Some(name)), false, false, 0);
            if provider.is_some() {
                inner.pack_start(&left, false, false, 0);
            }
            tab.add(&inner);
            let weak = weak.clone();
            tab.connect_clicked(move |_| {
                if let Some(panel) = weak.upgrade() {
                    panel.select(provider);
                }
            });
            bar.pack_start(&tab, provider.is_some(), provider.is_some(), 0);
            (provider, tab, left)
        });
        root.pack_start(&bar, false, false, 0);

        // settings drawer
        let settings = gtk::Revealer::new();
        settings.set_transition_type(gtk::RevealerTransitionType::SlideDown);
        let drawer = boxed(Vertical, 8, &["au-card", "au-settings"]);
        let switches = SWITCHES.map(|(key, text)| {
            let row = boxed(Horizontal, 8, &[]);
            row.pack_start(&label(text, &["au-win-name"], 0.0), true, true, 0);
            let switch = gtk::Switch::new();
            switch.set_valign(gtk::Align::Center);
            let weak = weak.clone();
            switch.connect_active_notify(move |s| {
                if let Some(panel) = weak.upgrade() {
                    panel.change_setting(key, s.is_active());
                }
            });
            row.pack_end(&switch, false, false, 0);
            drawer.pack_start(&row, false, false, 0);
            (key, switch)
        });
        let links = boxed(Horizontal, 6, &[]);
        let home = util::home();
        for (text, path) in [
            ("~/.claude", home.join(".claude")),
            ("~/.codex", home.join(".codex")),
            ("~/.gemini", home.join(".gemini/antigravity-cli")),
            ("config.json", aiconf::config_file()),
        ] {
            let weak = weak.clone();
            let link = button(text, &["au-link"], move || {
                if let Some(panel) = weak.upgrade() {
                    panel.open(&path.to_string_lossy());
                }
            });
            links.pack_start(&link, false, false, 0);
        }
        drawer.pack_start(&links, false, false, 0);
        settings.add(&drawer);
        root.pack_start(&settings, false, false, 0);

        // the cards; three of them may need to scroll
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(600);
        let list = boxed(Vertical, 10, &[]);
        scroll.add(&list);
        root.pack_start(&scroll, false, false, 0);

        let card = boxed(Vertical, 8, &["au-card"]);
        card.set_no_show_all(true);
        let text = ui::text("No usage data yet.", &["au-win-name"], 0.0, Some(36));
        let sub = ui::text("", &["au-meta"], 0.0, Some(36));
        let buttons = boxed(Horizontal, 6, &[]);
        buttons.pack_start(&button("\u{F0450}  Retry", &["au-link"], call(|p| p.refresh())), false, false, 0);
        let folder = button("\u{F024B}  Data folder", &["au-link"], call(|p| {
            let path = p.empty.path.borrow().clone();
            p.open(&path);
        }));
        buttons.pack_end(&folder, false, false, 0);
        card.pack_start(&text, false, false, 0);
        card.pack_start(&sub, false, false, 0);
        card.pack_start(&buttons, false, false, 0);
        root.pack_start(&card, false, false, 0);

        Panel {
            handle,
            light,
            provider: Cell::new(provider),
            pinned: Rc::default(),
            state: RefCell::default(),
            updated,
            live_dot,
            pin,
            gear,
            tabs: tabs.into(),
            settings,
            switches: switches.into(),
            loading: Cell::new(false),
            scroll,
            list,
            cards: RefCell::default(),
            empty: Empty { card, text, sub, folder, path: RefCell::default() },
        }
    });

    ui::close_on_outside_click_unless(&window, &root, handle, panel.pinned.clone());
    let keys = panel.clone();
    window.connect_key_press_event(move |_, event| {
        if keys.key(event.keyval()) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
    });

    // the monitor replaces the file: several events, one reload
    let queued = Rc::new(Cell::new(false));
    let watch = gio::File::for_path(aiconf::state_file()).monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE).ok();
    if let Some(watch) = &watch {
        let weak = Rc::downgrade(&panel);
        watch.connect_changed(move |_, _, _, _| {
            if queued.replace(true) {
                return;
            }
            let (weak, queued) = (weak.clone(), queued.clone());
            glib::timeout_add_local_once(Duration::from_millis(30), move || {
                queued.set(false);
                if let Some(panel) = weak.upgrade().filter(|p| p.handle.is_open()) {
                    panel.reload();
                }
            });
        });
    }
    let ticking = Rc::downgrade(&panel);
    let timer = glib::timeout_add_seconds_local(1, move || {
        if let Some(panel) = ticking.upgrade() {
            panel.tick();
        }
        glib::ControlFlow::Continue
    });

    let shown = window.clone();
    let panel_for_cleanup = panel.clone();
    Popup {
        window,
        show: Box::new(move || {
            let button = match provider {
                Some("claude") => "ai-claude",
                Some("codex") => "ai-codex",
                Some(_) => "ai-antigravity",
                None => "ai-all",
            };
            panel.reload();
            motion::show_at_button(&shown, &root, button, BAR_HEIGHT, 10);
            panel.reload(); // showing the panel shows every part of it
            ask_monitor();
        }),
        cleanup: Box::new(move || {
            timer.remove();
            if let Some(watch) = watch {
                watch.cancel();
            }
            drop(panel_for_cleanup);
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wording() {
        assert_eq!(tokens(&126_173_268.into()), "126.2M");
        assert_eq!(tokens(&10_000_000.into()), "10M");
        assert_eq!(tokens(&999.into()), "999");
        assert_eq!(tokens(&Value::Null), "—");
        assert_eq!(model_name("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_name("gemini-3-pro"), "Gemini 3 Pro");
        assert_eq!(model_name("gpt5"), "gpt5");
        assert_eq!(time_left(Some(util::now() + 90061.5)), "resets in 1d 1h");
        assert_eq!(time_left(Some(util::now() + 125.5)), "resets in 2m 05s");
        assert_eq!(ago(util::now() - 120.0), "2 min ago");
    }
}

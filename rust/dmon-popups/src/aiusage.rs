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
const WIDTH: i32 = 446;
const RING: f64 = 104.0;
const DOT: &str = "●";
use gtk::Orientation::{Horizontal, Vertical};

type Rgb = (f64, f64, f64);

/// Start and end gradient stops for [outer/primary, inner/secondary].
fn accent(provider: &str) -> [(Rgb, Rgb); 2] {
    match provider {
        "claude" => [((0.957, 0.604, 0.384), (0.851, 0.541, 0.373)), ((0.949, 0.733, 0.612), (0.851, 0.541, 0.373))],
        "codex" => [((0.322, 0.545, 1.000), (0.208, 0.776, 0.910)), ((0.208, 0.776, 0.910), (0.322, 0.545, 1.000))],
        _ => [((0.659, 0.333, 0.969), (0.486, 0.227, 0.929)), ((0.208, 0.776, 0.910), (0.322, 0.545, 1.000))],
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
    if left <= -120.0 {
        return format!("reset {}", when(Some(at)));
    }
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

fn pace_badge(w: &Value) -> Option<(String, &'static str)> {
    if w["expired"] == true {
        return None;
    }
    let used = w["used"].as_f64()?;
    let elapsed = w["elapsed_percent"].as_f64().filter(|e| *e >= 5.0)?;
    let delta = used - elapsed;
    if delta > 10.0 {
        Some((format!("+{delta:.0}% ahead"), "au-warn"))
    } else if delta < -10.0 {
        Some(("under pace".into(), "au-ok"))
    } else {
        Some(("on pace".into(), "au-ok"))
    }
}

fn ellipsized(text: &str, classes: &[&str], xalign: f32) -> gtk::Label {
    let l = ui::text(text, classes, xalign, None);
    l.set_max_width_chars(34);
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

/// Two concentric rings that ease to their new values, with centered text.
struct Rings {
    root: gtk::Overlay,
    pct: gtk::Label,
    sub: gtk::Label,
    state: Rc<RingState>,
    moving: RefCell<Option<gtk::TickCallbackId>>,
}

impl Rings {
    fn new(provider: &str, light: bool) -> Rings {
        let area = gtk::DrawingArea::new();
        area.set_size_request(RING as i32, RING as i32);
        let state = Rc::new(RingState::default());
        let (colors, shown) = (accent(provider), state.clone());
        area.connect_draw(move |_, cr| {
            let _ = draw_rings(cr, &shown, colors, light);
            glib::Propagation::Proceed
        });
        let root = gtk::Overlay::new();
        root.set_size_request(RING as i32, RING as i32);
        root.set_valign(gtk::Align::Center);
        root.add(&area);
        let center = boxed(Vertical, 0, &[]);
        center.set_halign(gtk::Align::Center);
        center.set_valign(gtk::Align::Center);
        let pct = label("—", &["au-ring-pct"], 0.5);
        let sub = label("left", &["au-ring-sub"], 0.5);
        center.pack_start(&pct, false, false, 0);
        center.pack_start(&sub, false, false, 0);
        root.add_overlay(&center);
        Rings { root, pct, sub, state, moving: RefCell::default() }
    }

    fn set(&self, targets: [Option<f64>; 2], expired: [bool; 2], center_pct: &str) {
        self.pct.set_text(center_pct);
        self.sub.set_visible(center_pct != "—");
        self.state.targets.set(targets);
        self.state.expired.set(expired);
        if let Some(running) = self.moving.take() {
            running.remove();
        }
        let (state, from, begin) = (self.state.clone(), self.state.values.get(), Instant::now());
        let area = self.root.child().and_then(|c| c.downcast::<gtk::DrawingArea>().ok());
        let id = self.root.add_tick_callback(move |overlay, _| {
            let t = (begin.elapsed().as_secs_f64() / 0.55).min(1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            state.values.set(std::array::from_fn(|i| from[i] + (targets[i].unwrap_or(0.0) - from[i]) * eased));
            if let Some(a) = &area {
                a.queue_draw();
            } else {
                overlay.queue_draw();
            }
            if t < 1.0 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
        self.moving.replace(Some(id));
    }
}

fn draw_rings(cr: &gtk::cairo::Context, state: &RingState, colors: [(Rgb, Rgb); 2], light: bool) -> Result<(), gtk::cairo::Error> {
    const LINE: f64 = 7.5;
    let center = RING / 2.0;
    for (i, radius) in [center - LINE / 2.0 - 2.0, center - LINE * 1.5 - 6.0].into_iter().enumerate() {
        let expired = state.expired.get()[i];
        if state.targets.get()[i].is_none() && !expired {
            continue;
        }
        let ((r1, g1, b1), (r2, g2, b2)) = colors[i];
        cr.set_line_width(LINE);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_source_rgba(r1, g1, b1, if light { 0.20 } else { 0.16 });
        if expired {
            cr.set_dash(&[2.0, 5.0], 0.0);
        }
        cr.new_path();
        cr.arc(center, center, radius, 0.0, 2.0 * PI);
        cr.stroke()?;
        cr.set_dash(&[], 0.0);
        let part = (state.values.get()[i] / 100.0).clamp(0.0, 1.0);
        if part > 0.001 && !expired {
            let grad = gtk::cairo::LinearGradient::new(0.0, 0.0, RING, RING);
            grad.add_color_stop_rgba(0.0, r1, g1, b1, 1.0);
            grad.add_color_stop_rgba(1.0, r2, g2, b2, 1.0);
            let _ = cr.set_source(&grad);
            cr.arc(center, center, radius, -PI / 2.0, -PI / 2.0 + 2.0 * PI * part);
            cr.stroke()?;
        }
    }
    Ok(())
}

/// Full-width rounded meter bar with gradient fill and an optional elapsed-time pace tick.
fn bar(((r1, g1, b1), (r2, g2, b2)): (Rgb, Rgb), part: f64, elapsed_pct: Option<f64>, light: bool) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(-1, 8);
    area.connect_draw(move |area, cr| {
        let (width, height) = (area.allocated_width() as f64, area.allocated_height() as f64);
        let path = |length: f64| {
            let (length, radius) = (length.max(height).min(width), height / 2.0);
            cr.new_sub_path();
            cr.arc(length - radius, radius, radius, -PI / 2.0, PI / 2.0);
            cr.arc(radius, radius, radius, PI / 2.0, 3.0 * PI / 2.0);
            cr.close_path();
        };
        if width > 0.0 && height > 0.0 {
            cr.set_source_rgba(r1, g1, b1, if light { 0.18 } else { 0.14 });
            path(width);
            let _ = cr.fill();
            if part > 0.005 {
                let grad = gtk::cairo::LinearGradient::new(0.0, 0.0, width * part, 0.0);
                grad.add_color_stop_rgba(0.0, r1, g1, b1, 0.96);
                grad.add_color_stop_rgba(1.0, r2, g2, b2, 0.96);
                let _ = cr.set_source(&grad);
                path(width * part);
                let _ = cr.fill();
            }
            if let Some(elapsed) = elapsed_pct.filter(|e| *e > 2.0 && *e < 98.0) {
                let x = (width * (1.0 - elapsed / 100.0)).clamp(2.0, width - 2.0);
                cr.set_source_rgba(
                    if light { 0.15 } else { 0.95 },
                    if light { 0.15 } else { 0.95 },
                    if light { 0.15 } else { 0.95 },
                    0.55,
                );
                cr.set_line_width(1.5);
                cr.move_to(x, 0.0);
                cr.line_to(x, height);
                let _ = cr.stroke();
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
    hero: gtk::Box,
    rings: Rings,
    big: gtk::Label,
    big_sub: gtk::Label,
    pace: gtk::Label,
    legend: gtk::Box,
    fallback: gtk::Box,
    facts: gtk::Box,
    alert: gtk::Box,
    error: gtk::Label,
    folder: Rc<RefCell<String>>,
    countdowns: RefCell<Vec<(gtk::Label, Option<f64>)>>,
}

impl Card {
    fn new(provider: &'static str, light: bool, open: impl Fn(&str) + 'static, refresh: impl Fn() + 'static) -> Card {
        let root = boxed(Vertical, 10, &["au-card", &format!("au-{provider}")]);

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

        // Hero section: concentric rings with centered % on left, limit summary + window sub-cards on right
        let hero = boxed(Horizontal, 14, &[]);
        let rings = Rings::new(provider, light);
        hero.pack_start(&rings.root, false, false, 0);
        let right = boxed(Vertical, 7, &[]);
        right.set_valign(gtk::Align::Center);
        let title_block = boxed(Vertical, 2, &[]);
        let hero_row = boxed(Horizontal, 8, &[]);
        let big = label("—", &["au-limit-title"], 0.0);
        let pace = label("", &["au-pace"], 0.0);
        pace.set_valign(gtk::Align::Center);
        pace.set_no_show_all(true);
        hero_row.pack_start(&big, false, false, 0);
        hero_row.pack_start(&pace, false, false, 0);
        let big_sub = label("", &["au-meta"], 0.0);
        title_block.pack_start(&hero_row, false, false, 0);
        title_block.pack_start(&big_sub, false, false, 0);
        right.pack_start(&title_block, false, false, 0);
        let legend = boxed(Vertical, 6, &[]);
        right.pack_start(&legend, false, false, 0);
        hero.pack_start(&right, true, true, 0);
        root.pack_start(&hero, false, false, 0);

        // Sign-in / last-cache fallback (shown when no active limits exist)
        let fallback = boxed(Vertical, 8, &["au-fallback"]);
        fallback.set_no_show_all(true);
        root.pack_start(&fallback, false, false, 0);

        // Facts box
        let facts_box = boxed(Horizontal, 10, &["au-facts-box"]);
        let term = label("\u{F018D}", &["au-term-icon"], 0.5);
        term.set_valign(gtk::Align::Center);
        facts_box.pack_start(&term, false, false, 0);
        let facts = boxed(Vertical, 4, &[]);
        facts_box.pack_start(&facts, true, true, 0);
        root.pack_start(&facts_box, false, false, 0);

        // Inline alert (for errors when active limits are still shown)
        let alert = boxed(Horizontal, 6, &["au-alert"]);
        alert.set_no_show_all(true);
        let error = ui::text("", &["au-error"], 0.0, Some(42));
        alert.pack_start(&error, true, true, 0);
        root.pack_start(&alert, false, false, 0);

        // Equal-width footer actions
        let foot = boxed(Horizontal, 8, &[]);
        foot.set_homogeneous(true);
        let folder = Rc::new(RefCell::new(String::new()));
        let path = folder.clone();
        let data = button("\u{F024B}  Data folder", &["au-link", "au-btn-accent"], move || {
            let path = path.borrow().clone();
            open(&path);
        });
        foot.pack_start(&data, true, true, 0);
        let sync = button("\u{F0450}  Refresh data", &["au-link"], refresh);
        foot.pack_start(&sync, true, true, 0);
        root.pack_start(&foot, false, false, 0);

        Card {
            provider,
            light,
            root,
            plan,
            as_of,
            hero,
            rings,
            big,
            big_sub,
            pace,
            legend,
            fallback,
            facts,
            alert,
            error,
            folder,
            countdowns: RefCell::default(),
        }
    }

    fn update(&self, p: &Value, stale_after: f64) {
        self.folder.replace(p["data_dir"].as_str().unwrap_or("").into());
        let plan = p["plan"].as_str().unwrap_or("");
        self.plan.set_text(&aiconf::title_case(plan));

        let fetched = p["fetched_at"].as_f64().filter(|t| *t != 0.0);
        let stale = fetched.is_some_and(|t| util::now() - t > stale_after);
        let live = p["source"].as_str() == Some("live");
        let refreshing = p["refreshing"] == true;
        let prefix = match p["source"].as_str() {
            _ if refreshing => "refreshing · ",
            Some("live") => "live · ",
            Some("cache") if self.provider == "claude" => "cached · ",
            Some("logs") => "logs · ",
            _ => "as of ",
        };
        self.as_of.set_text(&fetched.map_or_else(
            || if refreshing { "refreshing…".into() } else { "sign in required".into() },
            |t| format!("{prefix}{}", when(Some(t))),
        ));
        set_class(&self.as_of, "au-live", live && !stale);
        set_class(&self.as_of, "au-stale", stale || fetched.is_none());
        self.as_of.set_tooltip_text(Some(&if stale {
            format!("Older than {} min — shown as last reported", (stale_after / 60.0) as i64)
        } else {
            "When the provider last reported these numbers".into()
        }));

        let empty = vec![];
        let windows = p["windows"].as_array().unwrap_or(&empty);
        let tightest = aiconf::tightest(&p["windows"]);
        let has_active = tightest.is_some();

        ui::empty(&self.legend);
        ui::empty(&self.fallback);
        let mut countdowns = vec![];

        if let Some((w, left)) = tightest {
            let center_pct = percent(left);
            self.rings.set(
                std::array::from_fn(|i| windows.get(i).and_then(|w| w["remaining"].as_f64())),
                std::array::from_fn(|i| windows.get(i).is_some_and(|w| w["expired"] == true)),
                &center_pct,
            );
            let win_label = w["label"].as_str().unwrap_or("Quota");
            self.big.set_text(&format!("\u{F140B} {win_label} limit"));
            let used = w["used"].as_f64().unwrap_or((100.0 - left).max(0.0));
            self.big_sub.set_text(&format!("{} used · {} remaining", percent(used), percent(left)));
            if let Some((text, cls)) = pace_badge(w) {
                self.pace.set_text(&format!("● {text}"));
                set_class(&self.pace, "au-warn", cls == "au-warn");
                set_class(&self.pace, "au-ok", cls == "au-ok");
            }
            countdowns = windows.iter().enumerate().map(|(i, w)| self.add_window(i.min(1), w)).collect();
        } else {
            self.rings.set([None, None], [false, false], "—");
            self.build_fallback(p, windows, fetched);
        }
        self.countdowns.replace(countdowns);

        ui::empty(&self.facts);
        self.add_facts(p);

        let error = if has_active { self.problem(p) } else { None };
        self.error.set_text(error.as_deref().unwrap_or(""));

        self.root.show_all();
        self.plan.set_visible(!plan.is_empty());
        self.hero.set_visible(has_active);
        self.fallback.set_visible(!has_active);
        self.pace.set_visible(has_active && tightest.and_then(|(w, _)| pace_badge(w)).is_some());
        self.alert.set_visible(error.is_some());
    }

    fn build_fallback(&self, p: &Value, windows: &[Value], fetched: Option<f64>) {
        let live_err = p["live_error"].as_str().or(p["error"].as_str());
        let (headline, sub) = match live_err {
            Some(e) if e.contains("expired") => (
                "Session expired — sign in to reveal live limits",
                match self.provider {
                    "claude" => "Open Claude Code to renew your login, then refresh.",
                    "antigravity" => "Run agy login to renew your session, then refresh.",
                    _ => "Sign in to your account to reveal live limits.",
                },
            ),
            Some(e) if e.contains("not signed in") => (
                "Sign in to reveal live limits",
                match self.provider {
                    "claude" => "Run claude in a terminal to connect your account.",
                    "antigravity" => "Run agy login to connect your Antigravity account.",
                    _ => "Connect your account to reveal live limits.",
                },
            ),
            Some("rate_limited") => (
                "Live quota paused (rate limited)",
                "Showing last cached data until the rate limit clears.",
            ),
            Some(e) => ("Live quota unavailable", e),
            None => ("No active limit window", "Start a session to populate current quota limits."),
        };

        let top = boxed(Horizontal, 8, &[]);
        top.pack_start(&label("\u{F033E}", &["au-fallback-icon"], 0.0), false, false, 0);
        let text_col = boxed(Vertical, 2, &[]);
        text_col.pack_start(&ui::text(headline, &["au-fallback-title"], 0.0, Some(38)), false, false, 0);
        text_col.pack_start(&ui::text(sub, &["au-fallback-sub"], 0.0, Some(42)), false, false, 0);
        top.pack_start(&text_col, true, true, 0);
        self.fallback.pack_start(&top, false, false, 0);

        // Show last cached snapshot if any windows have cached values
        let cached: Vec<&Value> = windows
            .iter()
            .filter(|w| w["last_remaining"].as_f64().is_some() || w["remaining"].as_f64().is_some())
            .collect();
        if !cached.is_empty() {
            let cache_box = boxed(Vertical, 5, &["au-cache-box"]);
            let head = match fetched {
                Some(t) => format!("Last cache · {}", when(Some(t))),
                None => "Last cache".into(),
            };
            cache_box.pack_start(&label(&head, &["au-cache-head"], 0.0), false, false, 0);
            for w in cached {
                let row = boxed(Horizontal, 6, &[]);
                let name = w["label"].as_str().unwrap_or("Limit");
                let left = w["last_remaining"].as_f64().or_else(|| w["remaining"].as_f64()).unwrap_or(0.0);
                let reset = w["resets_at"].as_f64().map(|t| format!(" · reset {}", when(Some(t)))).unwrap_or_default();
                row.pack_start(&label(name, &["au-cache-val"], 0.0), false, false, 0);
                row.pack_end(&label(&format!("{} left{reset}", percent(left)), &["au-meta"], 1.0), false, false, 0);
                cache_box.pack_start(&row, false, false, 0);
            }
            self.fallback.pack_start(&cache_box, false, false, 0);
        }
        self.fallback.foreach(|c| c.show_all());
    }

    fn add_window(&self, i: usize, w: &Value) -> (gtk::Label, Option<f64>) {
        let expired = w["expired"] == true;
        let left = w["remaining"].as_f64();
        let row = boxed(Vertical, 4, &["au-win-row"]);
        let top = boxed(Horizontal, 6, &[]);
        top.pack_start(&dot(&["au-swatch", &format!("au-swatch-{i}")]), false, false, 0);
        top.pack_start(&label(w["label"].as_str().unwrap_or(""), &["au-win-name"], 0.0), false, false, 0);
        let value = match left {
            _ if expired => "reset".into(),
            None => "unavailable".into(),
            Some(left) => format!("{} left", percent(left)),
        };
        top.pack_end(&label(&value, &["au-win-val"], 1.0), false, false, 0);
        row.pack_start(&top, false, false, 0);

        let part = left.filter(|_| !expired).map_or(0.0, |l| (l / 100.0).clamp(0.0, 1.0));
        let elapsed = w["elapsed_percent"].as_f64().filter(|_| !expired);
        row.pack_start(&bar(accent(self.provider)[i], part, elapsed, self.light), false, false, 0);

        let bottom = boxed(Horizontal, 6, &[]);
        let resets = w["resets_at"].as_f64();
        let countdown = label(&time_left(resets), &["au-meta"], 0.0);
        bottom.pack_start(&countdown, false, false, 0);
        if let Some(used) = w["used"].as_f64().filter(|_| !expired) {
            let mut right = format!("{} used", percent(used));
            if let Some(proj) = w["projected_used"].as_f64() {
                right.push_str(&format!(" · proj {proj:.0}%"));
            }
            bottom.pack_end(&label(&right, &["au-meta"], 1.0), false, false, 0);
        }
        row.pack_start(&bottom, false, false, 0);
        self.legend.pack_start(&row, false, false, 0);
        (countdown, resets)
    }

    fn add_facts(&self, p: &Value) {
        let used = &p["tokens_today"];
        if used.is_object() {
            let extra = if self.provider == "claude" {
                let sum = used["cache_read"].as_i64().unwrap_or(0) + used["cache_write"].as_i64().unwrap_or(0);
                format!("cache {}", tokens(&sum.into()))
            } else if used["reasoning"].as_i64().unwrap_or(0) > 0 {
                format!("cached {} · reason {}", tokens(&used["cached_input"]), tokens(&used["reasoning"]))
            } else {
                format!("cached {}", tokens(&used["cached_input"]))
            };
            let detail = format!("out {} · in {} · {extra}", tokens(&used["output"]), tokens(&used["input"]));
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
            if let Some(count) = p["sessions_today"].as_u64().filter(|c| *c > 1) {
                about.push(format!("{count} sessions today"));
            }
            let active = session["active"] == true;
            let state =
                if active { "active now".into() } else { format!("last active {}", when(session["last_activity"].as_f64())) };
            self.fact("Session", &state, &about.join(" · "), active);
        } else if !used.is_object() {
            self.fact("Session", "no activity today", "", false);
        }
        let credits = &p["credits"];
        if credits.is_object() && credits["has_credits"] == true {
            let value = if credits["unlimited"] == true {
                "Unlimited".into()
            } else if let Some(bal) = credits["balance"].as_str().filter(|b| !b.is_empty()) {
                bal.to_string()
            } else if let Some(bal) = credits["balance"].as_f64() {
                format!("${bal:.2}")
            } else {
                "Available".into()
            };
            self.fact("Credits", &value, "", false);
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
        if active {
            top.pack_start(&label("\u{F1479}", &["au-active-bars"], 0.0), false, false, 0);
        }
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
    window: gtk::Window,
    light: bool,
    provider: Cell<Option<&'static str>>,
    pinned: Rc<Cell<bool>>,
    state: RefCell<Value>,
    updated: gtk::Label,
    live_dot: gtk::Label,
    pin: gtk::Button,
    gear: gtk::Button,
    tabs: Vec<(Option<&'static str>, gtk::Button, gtk::Label)>,
    summary: gtk::Box,
    summary_left: gtk::Label,
    summary_right: gtk::Label,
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
        let warn_pct = aiconf::number(&config, "warn_percent", 20.0);
        let crit_pct = aiconf::number(&config, "critical_percent", 5.0);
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
            let pct = tightest.map(|w| w.1);
            set_class(left, "au-crit", pct.is_some_and(|v| v <= crit_pct));
            set_class(left, "au-warn", pct.is_some_and(|v| v > crit_pct && v <= warn_pct));
        }
        let stale_after = aiconf::number(&config, "stale_after_minutes", 180.0) * 60.0;
        let mut cards = self.cards.borrow_mut();
        let mut shown = 0;
        let mut tightest_overall: Option<(&'static str, f64)> = None;
        let mut total_tokens: i64 = 0;
        let mut active_count: u32 = 0;

        for provider in aiconf::PROVIDERS {
            let p = &state["providers"][provider];
            let wanted = self.provider.get().is_none_or(|only| only == provider);
            if wanted && aiconf::is_on(&config, &format!("show_{provider}")) && p["available"] == true {
                if let Some((_, pct)) = aiconf::tightest(&p["windows"]) {
                    if tightest_overall.is_none_or(|(_, best)| pct < best) {
                        tightest_overall = Some((provider, pct));
                    }
                }
                total_tokens += p["tokens_today"]["total"].as_i64().unwrap_or(0);
                if p["session"]["active"] == true {
                    active_count += 1;
                }
                let card = cards.entry(provider).or_insert_with(|| {
                    let panel = Rc::downgrade(self);
                    let panel_for_refresh = Rc::downgrade(self);
                    let card = Card::new(
                        provider,
                        self.light,
                        move |path| {
                            if let Some(panel) = panel.upgrade() {
                                panel.open(path);
                            }
                        },
                        move || {
                            if let Some(panel) = panel_for_refresh.upgrade() {
                                panel.refresh();
                            }
                        },
                    );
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
        let show_summary = self.provider.get().is_none() && shown > 1;
        if show_summary {
            let left = tightest_overall
                .map(|(p, pct)| format!("Tightest: {} {} left", aiconf::title(p), percent(pct)))
                .unwrap_or_else(|| format!("{shown} providers active"));
            let mut right_parts = vec![];
            if total_tokens > 0 {
                right_parts.push(format!("{} tokens today", tokens(&total_tokens.into())));
            }
            if active_count > 0 {
                right_parts.push(format!("{active_count} active now"));
            }
            self.summary_left.set_text(&left);
            self.summary_right.set_text(&right_parts.join(" · "));
        }
        self.summary.set_visible(show_summary);
        self.scroll.set_visible(shown > 0);
        self.empty.card.set_visible(shown == 0);
        if shown == 0 {
            self.explain_empty(&state);
        }
        self.state.replace(state);
        self.tick();
        if self.handle.is_open() {
            self.window.resize(1, 1);
        }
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
        let state = self.state.borrow();
        let updated = state["updated"].as_f64();
        let refreshing = aiconf::PROVIDERS.iter().any(|p| state["providers"][p]["refreshing"] == true);
        let (text, stale) = match updated {
            _ if refreshing => ("Refreshing live quotas…".into(), false),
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

    fn refresh(self: &Rc<Self>) {
        if ask_monitor() {
            self.updated.set_text("Refreshing…");
        } else {
            self.updated.set_text("Collecting snapshot…");
            let daemon = util::home().join(".local/lib/dmon/dmon-daemon");
            let bin = if daemon.is_file() { daemon.to_string_lossy().into_owned() } else { "dmon-daemon".into() };
            ui::spawn(&[&bin, "ai-usage", "once"]);
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(2), move || {
            if let Some(panel) = weak.upgrade().filter(|p| p.handle.is_open()) {
                panel.reload();
            }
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
        if self.handle.is_open() {
            self.window.resize(1, 1);
        }
    }

    fn change_setting(self: &Rc<Self>, key: &str, on: bool) {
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
        let actions = boxed(Horizontal, 4, &[]);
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

        // overview summary strip (All tab)
        let summary = boxed(Horizontal, 8, &["au-summary"]);
        summary.set_no_show_all(true);
        let summary_left = label("", &["au-summary-text"], 0.0);
        let summary_right = label("", &["au-meta"], 1.0);
        summary.pack_start(&summary_left, true, true, 0);
        summary.pack_end(&summary_right, false, false, 0);
        root.pack_start(&summary, false, false, 0);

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

        // the cards; height adapts to content and available monitor space
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_height(true);
        let max_h = gtk::gdk::Display::default()
            .and_then(|d| d.primary_monitor().or_else(|| d.monitor(0)))
            .map(|m| (m.geometry().height() - BAR_HEIGHT - 160).clamp(400, 760))
            .unwrap_or(620);
        scroll.set_max_content_height(max_h);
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
            window: window.clone(),
            light,
            provider: Cell::new(provider),
            pinned: Rc::default(),
            state: RefCell::default(),
            updated,
            live_dot,
            pin,
            gear,
            tabs: tabs.into(),
            summary,
            summary_left,
            summary_right,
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
    use serde_json::json;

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
        assert_eq!(time_left(Some(util::now() - 3600.0)), format!("reset {}", when(Some(util::now() - 3600.0))));
        assert_eq!(ago(util::now() - 120.0), "2 min ago");
        assert_eq!(pace_badge(&json!({"used": 50.0, "elapsed_percent": 30.0})), Some(("+20% ahead".into(), "au-warn")));
        assert_eq!(pace_badge(&json!({"used": 25.0, "elapsed_percent": 30.0})), Some(("on pace".into(), "au-ok")));
        assert_eq!(pace_badge(&json!({"used": 10.0, "elapsed_percent": 40.0})), Some(("under pace".into(), "au-ok")));
    }
}

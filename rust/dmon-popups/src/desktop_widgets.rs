//! Ambient bento desktop widgets on Sway's bottom layer, above the wallpaper.
#[path = "desktop_date.rs"]
mod desktop_date;
#[path = "desktop_power.rs"]
mod desktop_power;

use desktop_power::{DisplayState, Power};

use crate::account::{format, now};
use crate::hub::{cpu_times, memory};
use crate::media::{self, Art, Player};
use crate::theme::{self, rgb};
use crate::ui::{boxed, empty, label, set_class};
use crate::{calendar, overlay, symbols, util};
use gtk::cairo::{Context, LineCap, LineJoin, LinearGradient, RectangleInt, Region};
use gtk::gdk;
use gtk::gio::{self, prelude::*};
use gtk::glib::{self, DateTime};
use gtk::pango::{self, Alignment, FontDescription};
use gtk::prelude::*;
use gtk::Orientation::{Horizontal, Vertical};
use gtk_layer_shell::{Edge, Layer, LayerShell};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::PI;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

const CELL: i32 = 160;
const GAP: i32 = 14;
const COLS: usize = 4;
const HISTORY_LEN: usize = 36;
const WEATHER_TTL_SECS: i64 = 20 * 60;
const ACTIVITY_DAYS: usize = 50;

impl Power {
    pub fn media_seconds(self, playing: bool) -> u32 {
        match (self.display, self.on_battery, playing) {
            (DisplayState::Fullscreen, _, _) => 30,
            (_, true, true) => 5,
            (_, true, false) => 30,
            (_, false, true) => 2,
            (_, false, false) => 15,
        }
    }

    pub fn weather_seconds(self) -> u32 {
        if self.on_battery || self.display == DisplayState::Fullscreen { 1_800 } else { 600 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Widget {
    Media,
    Weather,
    System,
    Activity,
    Calendar,
    Clock,
    Telemetry,
    CalendarMonth,
}

impl Widget {
    pub fn key(self) -> &'static str {
        match self {
            Self::Media => "media",
            Self::Weather => "weather",
            Self::System => "system",
            Self::Activity => "activity",
            Self::Calendar => "calendar",
            Self::Clock => "clock",
            Self::Telemetry => "telemetry",
            Self::CalendarMonth => "calendar-month",
        }
    }

    pub fn span(self) -> usize {
        match self {
            Self::Media | Self::Activity | Self::Telemetry => 2,
            Self::Weather | Self::System | Self::Calendar | Self::Clock | Self::CalendarMonth => 1,
        }
    }

    fn enabled(self, settings: &BTreeSet<String>) -> bool {
        settings.contains(self.key())
    }
}

pub const CHOICES: [(Widget, &str, &str, &str); 8] = [
    (Widget::Media, "Media player", "Album art, progress and playback controls", "2×1"),
    (Widget::Weather, "Weather", "Temperature, sky condition and city forecast", "1×1"),
    (Widget::System, "System rings", "CPU, temperature, memory and disk rings", "1×1 Arch"),
    (Widget::Activity, "Activity & uptime", "Session uptime, 50-day heatmap and top apps", "2×1"),
    (Widget::Calendar, "Calendar", "Date and today's agenda", "1×1"),
    (Widget::Clock, "Clock", "Styled time card with weekday and timezone", "1×1 Organic"),
    (Widget::Telemetry, "Memory & CPU graph", "Live usage ring and history sparkline", "2×1"),
    (Widget::CalendarMonth, "Month calendar", "Compact month grid with today highlighted", "1×1"),
];

pub const RECOMMENDED: [Widget; 6] = [
    Widget::Media,
    Widget::Weather,
    Widget::System,
    Widget::Activity,
    Widget::Calendar,
    Widget::Clock,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Position {
    #[default]
    TopCenter,
    TopLeft,
    TopRight,
}

impl Position {
    pub const ALL: [(Position, &str); 3] = [
        (Position::TopCenter, "Top center"),
        (Position::TopLeft, "Top left"),
        (Position::TopRight, "Top right"),
    ];

    fn key(self) -> &'static str {
        match self {
            Self::TopCenter => "top-center",
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
        }
    }

    fn from_key(s: &str) -> Self {
        match s {
            "top-left" => Self::TopLeft,
            "top-right" => Self::TopRight,
            _ => Self::TopCenter,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ClockShape {
    #[default]
    Organic,
    Cookie,
    Arch,
    Circle,
    Card,
}

impl ClockShape {
    pub const ALL: [(ClockShape, &str); 5] = [
        (ClockShape::Organic, "Organic"),
        (ClockShape::Cookie, "Cookie"),
        (ClockShape::Arch, "Arch"),
        (ClockShape::Circle, "Circle"),
        (ClockShape::Card, "Card"),
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Organic => "organic",
            Self::Cookie => "cookie",
            Self::Arch => "arch",
            Self::Circle => "circle",
            Self::Card => "card",
        }
    }

    fn from_key(s: &str, default: Self) -> Self {
        match s {
            "organic" => Self::Organic,
            "cookie" => Self::Cookie,
            "arch" => Self::Arch,
            "circle" => Self::Circle,
            "card" => Self::Card,
            _ => default,
        }
    }

    fn card_shape(self) -> CardShape {
        match self {
            Self::Organic => CardShape::Organic,
            Self::Cookie => CardShape::Cookie,
            Self::Arch => CardShape::Arch,
            Self::Circle => CardShape::Circle,
            Self::Card => CardShape::RoundedRect(26.0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub enabled: BTreeSet<String>,
    pub position: Position,
    pub clock_shape: ClockShape,
    pub system_shape: ClockShape,
    pub calendar_shape: ClockShape,
    pub twelve_hour: bool,
    pub weather_city: String,
    pub edit_mode: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: BTreeSet::new(),
            position: Position::default(),
            clock_shape: ClockShape::Organic,
            system_shape: ClockShape::Arch,
            calendar_shape: ClockShape::Card,
            twelve_hour: false,
            weather_city: String::new(),
            edit_mode: false,
        }
    }
}

impl Config {
    fn to_json(&self) -> Value {
        let enabled: Vec<&str> = self.enabled.iter().map(String::as_str).collect();
        json!({
            "enabled": enabled,
            "position": self.position.key(),
            "clock_shape": self.clock_shape.key(),
            "system_shape": self.system_shape.key(),
            "calendar_shape": self.calendar_shape.key(),
            "twelve_hour": self.twelve_hour,
            "weather_city": self.weather_city,
            "edit_mode": self.edit_mode,
        })
    }
}

fn config_path() -> PathBuf {
    util::config_home().join("dmon/desktop-widgets.json")
}

fn parse_config(data: &[u8]) -> Config {
    let Ok(val) = serde_json::from_slice::<Value>(data) else {
        return Config::default();
    };
    if let Some(arr) = val.as_array() {
        let enabled = arr.iter().filter_map(Value::as_str).map(String::from).collect();
        return Config { enabled, ..Config::default() };
    }
    let enabled = val["enabled"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    Config {
        enabled,
        position: Position::from_key(val["position"].as_str().unwrap_or("")),
        clock_shape: ClockShape::from_key(val["clock_shape"].as_str().unwrap_or(""), ClockShape::Organic),
        system_shape: ClockShape::from_key(val["system_shape"].as_str().unwrap_or(""), ClockShape::Arch),
        calendar_shape: ClockShape::from_key(val["calendar_shape"].as_str().unwrap_or(""), ClockShape::Card),
        twelve_hour: val["twelve_hour"] == true,
        weather_city: val["weather_city"].as_str().unwrap_or("").to_string(),
        edit_mode: val["edit_mode"] == true,
    }
}

pub fn load_config() -> Config {
    std::fs::read(config_path()).map(|data| parse_config(&data)).unwrap_or_default()
}

fn apply_config(config: &Config) -> io::Result<()> {
    util::write_atomic(&config_path(), &serde_json::to_vec_pretty(&config.to_json())?)?;
    DESKTOP.with_borrow(|desktop| {
        if let Some(desktop) = desktop {
            desktop.rebuild(config);
        }
    });
    Ok(())
}

pub fn update_config(edit: impl FnOnce(&mut Config)) -> io::Result<()> {
    let mut config = load_config();
    edit(&mut config);
    apply_config(&config)
}

pub fn set(widget: Widget, show: bool) -> io::Result<()> {
    update_config(|config| {
        if show {
            config.enabled.insert(widget.key().into());
        } else {
            config.enabled.remove(widget.key());
        }
    })
}

pub fn enable_preset(widgets: &[Widget]) -> io::Result<()> {
    update_config(|config| {
        config.enabled.clear();
        for widget in widgets {
            config.enabled.insert(widget.key().into());
        }
    })
}

// ---- Geometry & Cairo glass rendering --------------------------------------

#[derive(Clone, Copy)]
enum CardShape {
    RoundedRect(f64),
    Circle,
    Organic,
    Cookie,
    Arch,
}

fn mix_rgb(a: (f64, f64, f64), b: (f64, f64, f64), t: f64) -> (f64, f64, f64) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

fn is_dark_theme(colors: &BTreeMap<String, String>) -> bool {
    let (r, g, b) = rgb(colors, "bg1");
    0.2126 * r + 0.7152 * g + 0.0722 * b < 0.5
}

fn trace_shape(cr: &Context, x: f64, y: f64, w: f64, h: f64, shape: CardShape) {
    cr.new_sub_path();
    match shape {
        CardShape::RoundedRect(r) => theme::rounded_rect(cr, x, y, w, h, r),
        CardShape::Circle => {
            let cx = x + w / 2.0;
            let cy = y + h / 2.0;
            let r = w.min(h) / 2.0;
            cr.arc(cx, cy, r, 0.0, 2.0 * PI);
            cr.close_path();
        }
        CardShape::Organic => {
            let cx = x + w / 2.0;
            let cy = y + h / 2.0;
            let pw = w * 0.92;
            let ph = h * 0.78;
            let _ = cr.save();
            cr.translate(cx, cy);
            cr.rotate(-0.18);
            theme::rounded_rect(cr, -pw / 2.0, -ph / 2.0, pw, ph, ph * 0.42);
            let _ = cr.restore();
        }
        CardShape::Cookie => {
            let cx = x + w / 2.0;
            let cy = y + h / 2.0;
            let base = w.min(h) * 0.452;
            let amp = w.min(h) * 0.036;
            let lobes = 10.0;
            let steps = 120;
            for i in 0..=steps {
                let a = (i as f64 / steps as f64) * 2.0 * PI;
                let r = base + amp * (lobes * a).cos();
                let px = cx + r * a.cos();
                let py = cy + r * a.sin();
                if i == 0 { cr.move_to(px, py); } else { cr.line_to(px, py); }
            }
            cr.close_path();
        }
        CardShape::Arch => {
            let r_top = w / 2.0;
            let r_bot = 26.0_f64.min(w / 3.0);
            cr.arc(x + r_top, y + r_top, r_top, PI, 2.0 * PI);
            cr.arc(x + w - r_bot, y + h - r_bot, r_bot, 0.0, PI / 2.0);
            cr.arc(x + r_bot, y + h - r_bot, r_bot, PI / 2.0, PI);
            cr.close_path();
        }
    }
}

fn draw_glass_card(cr: &Context, w: f64, h: f64, shape: CardShape, colors: &BTreeMap<String, String>) {
    let inset = 3.0;
    let (x, y, cw, ch) = (inset, inset, (w - inset * 2.0).max(8.0), (h - inset * 2.0).max(8.0));
    let dark = is_dark_theme(colors);

    // Subtle soft drop shadow hugging the exact card shape
    for (expand, alpha) in [(2.5, 0.09), (1.2, 0.14)] {
        trace_shape(cr, x - expand, y - expand + 1.5, cw + expand * 2.0, ch + expand * 2.0, shape);
        cr.set_source_rgba(0.0, 0.0, 0.0, if dark { alpha } else { alpha * 0.45 });
        let _ = cr.fill();
    }

    trace_shape(cr, x, y, cw, ch, shape);
    let grad = LinearGradient::new(x, y, x + cw, y + ch);
    let surface = rgb(colors, "surface");
    let bg1 = rgb(colors, "bg1");
    let cyan = rgb(colors, "cyan");
    let accent = rgb(colors, "accent");
    let fg = rgb(colors, "fg");
    let border = rgb(colors, "border");

    if dark {
        let top = mix_rgb(mix_rgb(surface, cyan, 0.18), accent, 0.04);
        let bot = mix_rgb(bg1, cyan, 0.10);
        grad.add_color_stop_rgba(0.0, top.0, top.1, top.2, 0.78);
        grad.add_color_stop_rgba(1.0, bot.0, bot.1, bot.2, 0.85);
    } else {
        let top = mix_rgb(surface, fg, 0.01);
        let bot = mix_rgb(bg1, cyan, 0.03);
        grad.add_color_stop_rgba(0.0, top.0, top.1, top.2, 0.88);
        grad.add_color_stop_rgba(1.0, bot.0, bot.1, bot.2, 0.92);
    }
    let _ = cr.set_source(&grad);
    let _ = cr.fill_preserve();

    let rim = LinearGradient::new(x, y, x + cw, y + ch);
    let hi = mix_rgb(border, fg, if dark { 0.34 } else { 0.16 });
    let lo = mix_rgb(border, bg1, 0.25);
    rim.add_color_stop_rgba(0.0, hi.0, hi.1, hi.2, if dark { 0.42 } else { 0.50 });
    rim.add_color_stop_rgba(1.0, lo.0, lo.1, lo.2, if dark { 0.26 } else { 0.35 });
    let _ = cr.set_source(&rim);
    cr.set_line_width(1.1);
    let _ = cr.stroke();
}

fn glass_canvas(w: i32, h: i32, shape: CardShape, colors: Rc<RefCell<BTreeMap<String, String>>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_size_request(w, h);
    area.connect_draw(move |area, cr| {
        let alloc = area.allocation();
        draw_glass_card(cr, f64::from(alloc.width()), f64::from(alloc.height()), shape, &colors.borrow());
        glib::Propagation::Proceed
    });
    area
}

fn make_text_attrs(tracking_pt: f64, tabular: bool) -> pango::AttrList {
    let attrs = pango::AttrList::new();
    if tracking_pt.abs() > 0.01 {
        attrs.insert(pango::AttrInt::new_letter_spacing((tracking_pt * f64::from(pango::SCALE)) as i32));
    }
    if tabular {
        attrs.insert(pango::AttrFontFeatures::new("tnum 1"));
    }
    attrs
}

fn draw_pango_middle_styled(
    cr: &Context,
    text: &str,
    font: &str,
    cx: f64,
    cy: f64,
    max_w: f64,
    color: (f64, f64, f64),
    alpha: f64,
    tracking_pt: f64,
    tabular: bool,
) {
    let layout = pangocairo::functions::create_layout(cr);
    let desc = FontDescription::from_string(font);
    layout.set_font_description(Some(&desc));
    layout.set_attributes(Some(&make_text_attrs(tracking_pt, tabular)));
    layout.set_alignment(Alignment::Center);
    layout.set_width((max_w * f64::from(pango::SCALE)) as i32);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    layout.set_text(text);
    let (_tw, th) = layout.pixel_size();
    cr.set_source_rgba(color.0, color.1, color.2, alpha);
    cr.move_to(cx - max_w / 2.0, cy - f64::from(th) / 2.0);
    pangocairo::functions::show_layout(cr, &layout);
}

fn draw_pango_middle(
    cr: &Context,
    text: &str,
    font: &str,
    cx: f64,
    cy: f64,
    max_w: f64,
    color: (f64, f64, f64),
    alpha: f64,
) {
    draw_pango_middle_styled(cr, text, font, cx, cy, max_w, color, alpha, 0.0, false);
}

fn draw_pill_centered(
    cr: &Context,
    text: &str,
    font: &str,
    cx: f64,
    cy: f64,
    max_w: f64,
    pill_h: f64,
    bg_color: (f64, f64, f64),
    bg_alpha: f64,
    fg_color: (f64, f64, f64),
    fg_alpha: f64,
) {
    let layout = pangocairo::functions::create_layout(cr);
    let desc = FontDescription::from_string(font);
    layout.set_font_description(Some(&desc));
    layout.set_attributes(Some(&make_text_attrs(0.3, true)));
    layout.set_text(text);
    let (tw, th) = layout.pixel_size();
    let pw = (f64::from(tw) + 18.0).clamp(52.0, max_w);
    let px = cx - pw / 2.0;
    let py = cy - pill_h / 2.0;
    theme::rounded_rect(cr, px, py, pw, pill_h, pill_h / 2.0);
    cr.set_source_rgba(bg_color.0, bg_color.1, bg_color.2, bg_alpha);
    let _ = cr.fill();

    let inner_w = pw - 10.0;
    layout.set_alignment(Alignment::Center);
    layout.set_width((inner_w * f64::from(pango::SCALE)) as i32);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    cr.set_source_rgba(fg_color.0, fg_color.1, fg_color.2, fg_alpha);
    cr.move_to(cx - inner_w / 2.0, cy - f64::from(th) / 2.0);
    pangocairo::functions::show_layout(cr, &layout);
}

fn draw_arc_ring(
    cr: &Context,
    cx: f64,
    cy: f64,
    radius: f64,
    thickness: f64,
    fraction: f64,
    track: (f64, f64, f64),
    fill: (f64, f64, f64),
) {
    let start = -PI * 0.5;
    let sweep = 2.0 * PI;
    cr.set_line_cap(LineCap::Round);
    cr.set_line_width(thickness);

    cr.new_sub_path();
    cr.arc(cx, cy, radius, start, start + sweep);
    cr.set_source_rgba(track.0, track.1, track.2, 0.14);
    let _ = cr.stroke();

    let frac = fraction.clamp(0.02, 1.0);
    cr.new_sub_path();
    cr.arc(cx, cy, radius, start, start + sweep * frac);
    cr.set_source_rgba(fill.0, fill.1, fill.2, 0.96);
    let _ = cr.stroke();
}

// ---- Live system, weather, media & activity data ---------------------------

fn read_cpu_temp() -> Option<i32> {
    let mut sensors: Vec<_> = std::fs::read_dir("/sys/class/hwmon")
        .into_iter().flatten().flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let priority = match util::read_trim(dir.join("name")).as_str() {
                "coretemp" | "k10temp" | "zenpower" => 0,
                "acpitz" | "thinkpad" | "dell_smm" => 1,
                _ => return None,
            };
            Some((priority, dir))
        }).collect();
    sensors.sort_unstable();
    for (_, dir) in sensors {
        // The first channel is the package sensor for coretemp and Tctl for k10temp.
        if let Some(temp) = read_temperature(&dir.join("temp1_input")) {
            return Some(temp);
        }
    }
    if let Ok(entries) = std::fs::read_dir("/sys/class/thermal") {
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = util::read_trim(path.join("type"));
            if !matches!(kind.as_str(), "x86_pkg_temp" | "cpu-thermal" | "cpu_thermal" | "acpitz") {
                continue;
            }
            if let Some(temp) = read_temperature(&path.join("temp")) {
                return Some(temp);
            }
        }
    }
    None
}

fn read_temperature(path: &std::path::Path) -> Option<i32> {
    let degrees = util::read_trim(path).parse::<i32>().ok()? / 1000;
    (5..=120).contains(&degrees).then_some(degrees)
}

fn read_disk_root() -> Option<f64> {
    let path = std::ffi::CString::new("/").ok()?;
    // SAFETY: statvfs fills the zeroed struct we pass for "/".
    let info = unsafe {
        let mut info: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut info) == 0).then_some(info)?
    };
    let total = info.f_blocks;
    if total == 0 {
        return None;
    }
    Some(info.f_blocks.saturating_sub(info.f_bfree) as f64 / total as f64)
}

fn format_uptime(seconds: u64) -> String {
    let mins = seconds / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days > 0 {
        format!("{days}d {}h", hours % 24)
    } else if hours > 0 {
        format!("{hours}h {}m", mins % 60)
    } else {
        format!("{}m", mins.max(1))
    }
}

fn read_uptime() -> String {
    let secs = util::read_trim("/proc/uptime")
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    format_uptime(secs)
}

fn format_utc_offset(now: &DateTime) -> String {
    let total_mins = (now.utc_offset().0 / 60_000_000) as i32;
    let sign = if total_mins >= 0 { "+" } else { "-" };
    let abs = total_mins.abs();
    let (h, m) = (abs / 60, abs % 60);
    if m == 0 { format!("UTC{sign}{h}") } else { format!("UTC{sign}{h}:{m:02}") }
}

#[derive(Clone, Debug, Default)]
struct WeatherData {
    city: String,
    temp: String,
    condition: String,
    fetched_at: i64,
    query_city: String,
}

fn weather_cache_path() -> PathBuf {
    let base = util::env_path("XDG_CACHE_HOME").unwrap_or_else(|| util::home().join(".cache"));
    base.join("dmon/desktop-weather.json")
}

fn load_weather_cache(query_city: &str) -> Option<WeatherData> {
    let raw = std::fs::read(weather_cache_path()).ok()?;
    let val: Value = serde_json::from_slice(&raw).ok()?;
    let data = WeatherData {
        city: val["city"].as_str().unwrap_or("").to_string(),
        temp: val["temp"].as_str().unwrap_or("").to_string(),
        condition: val["condition"].as_str().unwrap_or("").to_string(),
        fetched_at: val["fetched_at"].as_i64().unwrap_or(0),
        query_city: val["query_city"].as_str().unwrap_or("").to_string(),
    };
    (data.query_city == query_city && !data.temp.is_empty()).then_some(data)
}

fn save_weather_cache(data: &WeatherData) {
    let val = json!({
        "city": data.city,
        "temp": data.temp,
        "condition": data.condition,
        "fetched_at": data.fetched_at,
        "query_city": data.query_city,
    });
    let _ = util::write_atomic(&weather_cache_path(), &serde_json::to_vec_pretty(&val).unwrap_or_default());
}

fn clean_wttr_city(raw: &str) -> String {
    raw.split(',').next().unwrap_or(raw).trim().to_string()
}

fn clean_wttr_temp(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('+');
    trimmed.strip_suffix('C').or_else(|| trimmed.strip_suffix('F')).unwrap_or(trimmed).trim().to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WeatherKind {
    ClearDay,
    ClearNight,
    PartlyCloudy,
    Cloudy,
    Rain,
    Storm,
    Snow,
    Fog,
}

fn classify_weather(condition: &str, hour: i32) -> WeatherKind {
    let c = condition.to_ascii_lowercase();
    let night = !(6..19).contains(&hour);
    if c.contains("thunder") || c.contains("storm") {
        WeatherKind::Storm
    } else if c.contains("snow") || c.contains("sleet") || c.contains("blizzard") || c.contains("ice") {
        WeatherKind::Snow
    } else if c.contains("rain") || c.contains("drizzle") || c.contains("shower") {
        WeatherKind::Rain
    } else if c.contains("fog") || c.contains("mist") || c.contains("haze") {
        WeatherKind::Fog
    } else if c.contains("partly") || c.contains("scattered") || c.contains("few clouds") {
        WeatherKind::PartlyCloudy
    } else if c.contains("cloud") || c.contains("overcast") {
        WeatherKind::Cloudy
    } else if night {
        WeatherKind::ClearNight
    } else {
        WeatherKind::ClearDay
    }
}

fn draw_weather_icon(cr: &Context, cx: f64, cy: f64, kind: WeatherKind, colors: &BTreeMap<String, String>) {
    let accent = rgb(colors, "cyan");
    let warm = rgb(colors, "warning");
    let fg = rgb(colors, "fg");
    let fg2 = rgb(colors, "fg2");
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);

    match kind {
        WeatherKind::ClearDay => {
            cr.set_source_rgba(warm.0, warm.1, warm.2, 0.95);
            cr.set_line_width(1.7);
            cr.new_sub_path();
            cr.arc(cx, cy, 6.2, 0.0, 2.0 * PI);
            let _ = cr.stroke();
            for i in 0..8 {
                let a = i as f64 * (PI / 4.0);
                cr.move_to(cx + 9.2 * a.cos(), cy + 9.2 * a.sin());
                cr.line_to(cx + 11.6 * a.cos(), cy + 11.6 * a.sin());
            }
            let _ = cr.stroke();
        }
        WeatherKind::ClearNight => {
            cr.set_source_rgba(accent.0, accent.1, accent.2, 0.95);
            cr.set_line_width(1.7);
            cr.new_sub_path();
            cr.arc(cx, cy, 8.8, -0.45 * PI, 1.05 * PI);
            cr.arc_negative(cx + 3.6, cy - 3.2, 7.2, 0.95 * PI, -0.35 * PI);
            let _ = cr.stroke();
        }
        WeatherKind::PartlyCloudy => {
            cr.set_source_rgba(warm.0, warm.1, warm.2, 0.9);
            cr.set_line_width(1.6);
            cr.new_sub_path();
            cr.arc(cx - 4.0, cy - 3.5, 4.6, PI * 0.75, PI * 2.05);
            let _ = cr.stroke();
            draw_cloud_outline(cr, cx + 1.5, cy + 2.5, fg, 0.92);
        }
        WeatherKind::Cloudy => {
            draw_cloud_outline(cr, cx, cy + 1.0, fg, 0.92);
        }
        WeatherKind::Rain => {
            draw_cloud_outline(cr, cx, cy - 2.0, fg, 0.92);
            cr.set_source_rgba(accent.0, accent.1, accent.2, 0.95);
            cr.set_line_width(1.6);
            for dx in [-4.5, 0.0, 4.5] {
                cr.move_to(cx + dx, cy + 5.5);
                cr.line_to(cx + dx - 1.4, cy + 9.2);
            }
            let _ = cr.stroke();
        }
        WeatherKind::Storm => {
            draw_cloud_outline(cr, cx, cy - 2.5, fg, 0.92);
            cr.set_source_rgba(warm.0, warm.1, warm.2, 0.98);
            cr.set_line_width(1.7);
            cr.move_to(cx + 1.0, cy + 3.8);
            cr.line_to(cx - 2.0, cy + 7.5);
            cr.line_to(cx + 1.2, cy + 7.5);
            cr.line_to(cx - 1.5, cy + 11.4);
            let _ = cr.stroke();
        }
        WeatherKind::Snow => {
            draw_cloud_outline(cr, cx, cy - 2.0, fg, 0.92);
            cr.set_source_rgba(fg.0, fg.1, fg.2, 0.9);
            for (dx, dy) in [(-4.2, 7.2), (0.0, 8.6), (4.2, 7.2)] {
                cr.new_sub_path();
                cr.arc(cx + dx, cy + dy, 1.2, 0.0, 2.0 * PI);
                let _ = cr.fill();
            }
        }
        WeatherKind::Fog => {
            cr.set_source_rgba(fg2.0, fg2.1, fg2.2, 0.9);
            cr.set_line_width(1.6);
            for (y, w) in [(-4.0, 9.0), (0.0, 11.0), (4.0, 8.0)] {
                cr.move_to(cx - w, cy + y);
                cr.line_to(cx + w, cy + y);
            }
            let _ = cr.stroke();
        }
    }
}

fn draw_cloud_outline(cr: &Context, cx: f64, cy: f64, color: (f64, f64, f64), alpha: f64) {
    cr.set_source_rgba(color.0, color.1, color.2, alpha);
    cr.set_line_width(1.6);
    cr.new_sub_path();
    cr.arc(cx - 3.6, cy + 1.4, 3.6, PI * 0.5, PI * 1.65);
    cr.arc(cx + 0.5, cy - 1.8, 4.6, PI * 1.08, PI * 1.98);
    cr.arc(cx + 5.0, cy + 1.4, 3.2, PI * 1.5, PI * 0.5);
    cr.close_path();
    let _ = cr.stroke();
}

#[derive(Clone, Debug, Default)]
struct ActivityState {
    daily_minutes: BTreeMap<String, u32>,
    today_date: String,
    today_apps: BTreeMap<String, u64>,
    /// Not yet a whole minute.
    spare_seconds: u64,
}

impl ActivityState {
    fn add(&mut self, today: &str, app: Option<&str>, seconds: u64) {
        if self.today_date != today {
            self.today_date = today.into();
            self.today_apps.clear();
            self.spare_seconds = 0;
        }
        self.spare_seconds += seconds;
        let minutes = self.daily_minutes.entry(today.into()).or_insert(0);
        *minutes = minutes.saturating_add((self.spare_seconds / 60) as u32);
        self.spare_seconds %= 60;
        while self.daily_minutes.len() > ACTIVITY_DAYS {
            self.daily_minutes.pop_first();
        }
        if let Some(app) = app {
            *self.today_apps.entry(app.into()).or_insert(0) += seconds;
        }
    }
}

fn activity_state_path() -> PathBuf {
    let base = util::env_path("XDG_STATE_HOME").unwrap_or_else(|| util::home().join(".local/state"));
    base.join("dmon/desktop-activity.json")
}

fn load_activity_state() -> ActivityState {
    let Ok(bytes) = std::fs::read(activity_state_path()) else {
        return ActivityState::default();
    };
    let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
        return ActivityState::default();
    };
    let daily_minutes = val["daily_minutes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_u64()? as u32)))
        .collect();
    let today_apps = val["today_apps"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.clone(), v.as_u64()?)))
        .collect();
    ActivityState {
        daily_minutes,
        today_date: val["today_date"].as_str().unwrap_or("").to_string(),
        today_apps,
        spare_seconds: 0,
    }
}

fn save_activity_state(state: &ActivityState) {
    let val = json!({
        "daily_minutes": state.daily_minutes,
        "today_date": state.today_date,
        "today_apps": state.today_apps,
    });
    let _ = util::write_atomic(&activity_state_path(), &serde_json::to_vec_pretty(&val).unwrap_or_default());
}

fn find_focused_app(node: &Value) -> Option<String> {
    if node["focused"] == true {
        let app = node["app_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| node["window_properties"]["class"].as_str())
            .or_else(|| node["name"].as_str())
            .unwrap_or("");
        if !app.is_empty() {
            return Some(app.to_string());
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(children) = node[key].as_array() {
            for child in children {
                if let Some(found) = find_focused_app(child) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn pretty_app_name(raw: &str) -> String {
    let tail = raw.rsplit('.').next().unwrap_or(raw);
    match tail.to_ascii_lowercase().as_str() {
        "firefox" => "Firefox".into(),
        "chromium" | "google-chrome" => "Chrome".into(),
        "microsoft-edge" => "Microsoft Edge".into(),
        "code" | "code-oss" => "VS Code".into(),
        "kitty" => "Kitty".into(),
        "alacritty" => "Alacritty".into(),
        "thunar" => "Files".into(),
        "obsidian" => "Obsidian".into(),
        "antigravity" => "Antigravity".into(),
        _ => {
            let mut chars = tail.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => raw.to_string(),
            }
        }
    }
}

fn format_duration_short(seconds: u64) -> String {
    let mins = (seconds / 60).max(1);
    if mins >= 60 {
        format!("{}h {}m", mins / 60, mins % 60)
    } else {
        format!("{mins}m")
    }
}

fn resolve_app_icon(app_id: &str, size: i32, scale: i32) -> gtk::Image {
    let theme = gtk::IconTheme::default();
    let lower = app_id.to_ascii_lowercase();
    let tail = lower.rsplit('.').next().unwrap_or(&lower);
    if let Some(theme) = theme {
        for candidate in [app_id, lower.as_str(), tail] {
            if let Ok(Some(pixbuf)) = theme.load_icon_for_scale(candidate, size, scale, gtk::IconLookupFlags::FORCE_SIZE) {
                if let Some(surface) = pixbuf.create_surface(scale, None::<&gdk::Window>) {
                    return gtk::Image::from_surface(Some(&surface));
                }
            }
        }
    }
    symbols::image("dmon-screen", size, &theme::tokens(), "fg2", scale)
}

// ---- Widget implementations ------------------------------------------------

struct ClockWidget {
    root: gtk::Overlay,
    canvas: gtk::DrawingArea,
    now: RefCell<DateTime>,
    shape: Cell<ClockShape>,
    twelve_hour: Cell<bool>,
    colors: Rc<RefCell<BTreeMap<String, String>>>,
}

impl ClockWidget {
    fn new(shape: ClockShape, twelve_hour: bool, colors: Rc<RefCell<BTreeMap<String, String>>>) -> Rc<Self> {
        let root = gtk::Overlay::new();
        root.set_size_request(CELL, CELL);
        let canvas = gtk::DrawingArea::new();
        canvas.set_size_request(CELL, CELL);
        root.add(&canvas);
        let widget = Rc::new(Self {
            root,
            canvas: canvas.clone(),
            now: RefCell::new(now()),
            shape: Cell::new(shape),
            twelve_hour: Cell::new(twelve_hour),
            colors,
        });
        let weak = Rc::downgrade(&widget);
        canvas.connect_draw(move |area, cr| {
            if let Some(w) = weak.upgrade() {
                w.draw(area, cr);
            }
            glib::Propagation::Proceed
        });
        widget
    }

    fn update(&self, now: &DateTime) {
        self.now.replace(now.clone());
        self.canvas.queue_draw();
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &Context) {
        let alloc = area.allocation();
        let (w, h) = (f64::from(alloc.width()), f64::from(alloc.height()));
        let colors = self.colors.borrow();
        let shape = self.shape.get().card_shape();
        draw_glass_card(cr, w, h, shape, &colors);

        let now = self.now.borrow();
        let weekday = format(&now, "%a").to_uppercase();
        let time_str = if self.twelve_hour.get() {
            format(&now, "%I:%M").trim_start_matches('0').to_string()
        } else {
            format(&now, "%H:%M")
        };
        let badge_text = if self.twelve_hour.get() {
            format!("{} · {}", format(&now, "%p"), format_utc_offset(&now))
        } else {
            format_utc_offset(&now)
        };

        let cx = w / 2.0;
        let cy = h / 2.0;
        let accent = rgb(&colors, "cyan");
        let fg = rgb(&colors, "fg");
        let fg2 = rgb(&colors, "fg2");

        draw_pango_middle_styled(cr, &weekday, "Adwaita Sans Bold 9", cx, cy - 31.0, w - 40.0, accent, 0.92, 1.5, false);
        draw_pango_middle_styled(cr, &time_str, "Adwaita Sans ExtraBold 25", cx, cy - 1.0, w - 28.0, fg, 0.98, -0.6, true);
        draw_pill_centered(cr, &badge_text, "JetBrainsMono Nerd Font Medium 7.6", cx, cy + 30.0, w - 44.0, 20.0, fg, 0.09, fg2, 0.94);
    }
}

struct CalendarCircleWidget {
    root: gtk::Overlay,
    canvas: gtk::DrawingArea,
    now: RefCell<DateTime>,
    summary: RefCell<String>,
    shape: Cell<ClockShape>,
    colors: Rc<RefCell<BTreeMap<String, String>>>,
}

impl CalendarCircleWidget {
    fn new(shape: ClockShape, colors: Rc<RefCell<BTreeMap<String, String>>>) -> Rc<Self> {
        let root = gtk::Overlay::new();
        root.set_size_request(CELL, CELL);
        let canvas = gtk::DrawingArea::new();
        canvas.set_size_request(CELL, CELL);
        root.add(&canvas);
        let widget = Rc::new(Self {
            root,
            canvas: canvas.clone(),
            now: RefCell::new(now()),
            summary: RefCell::new("No events".into()),
            shape: Cell::new(shape),
            colors,
        });
        let weak = Rc::downgrade(&widget);
        canvas.connect_draw(move |area, cr| {
            if let Some(w) = weak.upgrade() {
                w.draw(area, cr);
            }
            glib::Propagation::Proceed
        });
        widget
    }

    fn update(&self, now: &DateTime) {
        let previous_day = crate::account::date_of(&self.now.replace(now.clone()));
        let (summary, _) = desktop_date::event_summary(now);
        if previous_day != crate::account::date_of(now) || *self.summary.borrow() != summary {
            self.summary.replace(summary);
            self.canvas.queue_draw();
        }
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &Context) {
        let alloc = area.allocation();
        let (w, h) = (f64::from(alloc.width()), f64::from(alloc.height()));
        let colors = self.colors.borrow();
        draw_glass_card(cr, w, h, self.shape.get().card_shape(), &colors);

        let now = self.now.borrow();
        let ym = format!("{}/{:02}", now.year(), now.month());
        let day = now.day_of_month().to_string();
        let weekday = format(&now, "%a");
        let summary = self.summary.borrow();

        let cx = w / 2.0;
        let cy = h / 2.0;
        let accent = rgb(&colors, "cyan");
        let fg = rgb(&colors, "fg");
        let fg2 = rgb(&colors, "fg2");

        draw_pango_middle_styled(cr, &ym, "Adwaita Sans SemiBold 9.5", cx, cy - 39.0, w - 54.0, accent, 0.92, 0.7, true);
        draw_pango_middle_styled(cr, &day, "Adwaita Sans ExtraBold 29", cx, cy - 4.0, w - 40.0, fg, 0.98, -0.8, true);
        draw_pango_middle_styled(cr, &weekday, "Adwaita Sans SemiBold 10", cx, cy + 22.0, w - 52.0, accent, 0.90, 0.4, false);
        draw_pango_middle(cr, &summary, "Adwaita Sans Medium 8.5", cx, cy + 40.0, w - 62.0, fg2, 0.86);
    }
}

struct CalendarMonthWidget {
    root: gtk::Overlay,
    title: gtk::Label,
    grid: gtk::Grid,
    date: Cell<Option<(i32, i32, i32)>>,
}

impl CalendarMonthWidget {
    fn new(colors: Rc<RefCell<BTreeMap<String, String>>>) -> Self {
        let root = gtk::Overlay::new();
        root.set_size_request(CELL, CELL);
        root.add(&glass_canvas(CELL, CELL, CardShape::RoundedRect(26.0), colors));
        let body = boxed(Vertical, 4, &[]);
        body.set_margin_top(12);
        body.set_margin_bottom(10);
        body.set_margin_start(11);
        body.set_margin_end(11);
        let title = label("", &["cal-month-title"], 0.5);
        body.pack_start(&title, false, false, 0);
        let grid = gtk::Grid::new();
        grid.set_column_homogeneous(true);
        grid.set_column_spacing(1);
        grid.set_row_spacing(1);
        body.pack_start(&grid, true, true, 0);
        root.add_overlay(&body);
        Self { root, title, grid, date: Cell::new(None) }
    }

    fn update(&self, now: &DateTime) {
        let today = (now.year(), now.month(), now.day_of_month());
        if self.date.replace(Some(today)) == Some(today) {
            return;
        }
        self.title.set_text(&format(now, "%b %Y"));
        empty(&self.grid);
        let weeks = calendar::weeks(now.year(), now.month());
        for (column, day) in weeks[0].iter().enumerate() {
            let short = format(day, "%a").chars().take(1).collect::<String>();
            self.grid.attach(&label(&short, &["cal-month-day", "header"], 0.5), column as i32, 0, 1, 1);
        }
        for (row, week) in weeks.iter().enumerate() {
            for (column, day) in week.iter().enumerate() {
                let number = label(&day.day_of_month().to_string(), &["cal-month-day"], 0.5);
                set_class(&number, "outside-month", day.month() != now.month());
                set_class(&number, "today", (day.year(), day.month(), day.day_of_month()) == today);
                self.grid.attach(&number, column as i32, row as i32 + 1, 1, 1);
            }
        }
        self.grid.show_all();
    }
}

struct SystemMetrics {
    cpu: f64,
    ram: f64,
    disk: f64,
    temp_c: Option<i32>,
}

struct SystemRingsWidget {
    root: gtk::Overlay,
    canvas: gtk::DrawingArea,
    metrics: Cell<(f64, f64, f64, Option<i32>)>,
    shape: Cell<ClockShape>,
    colors: Rc<RefCell<BTreeMap<String, String>>>,
}

impl SystemRingsWidget {
    fn new(shape: ClockShape, colors: Rc<RefCell<BTreeMap<String, String>>>) -> Rc<Self> {
        let root = gtk::Overlay::new();
        root.set_size_request(CELL, CELL);
        let canvas = gtk::DrawingArea::new();
        canvas.set_size_request(CELL, CELL);
        root.add(&canvas);
        let widget = Rc::new(Self {
            root,
            canvas: canvas.clone(),
            metrics: Cell::new((0.0, 0.0, 0.0, None)),
            shape: Cell::new(shape),
            colors,
        });
        let weak = Rc::downgrade(&widget);
        canvas.connect_draw(move |area, cr| {
            if let Some(w) = weak.upgrade() {
                w.draw(area, cr);
            }
            glib::Propagation::Proceed
        });
        widget
    }

    fn update(&self, metrics: &SystemMetrics) {
        let rounded = |value: f64| (value * 100.0).round() / 100.0;
        let metrics = (rounded(metrics.cpu), rounded(metrics.ram), rounded(metrics.disk), metrics.temp_c);
        if self.metrics.replace(metrics) != metrics {
            self.canvas.queue_draw();
        }
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &Context) {
        let alloc = area.allocation();
        let (w, h) = (f64::from(alloc.width()), f64::from(alloc.height()));
        let colors = self.colors.borrow();
        draw_glass_card(cr, w, h, self.shape.get().card_shape(), &colors);

        let (cpu, ram, disk, temp_c) = self.metrics.get();
        let cx = w / 2.0;
        let cy = h / 2.0 - 18.0;
        let fg = rgb(&colors, "fg");
        let fg2 = rgb(&colors, "fg2");
        let c1 = rgb(&colors, "cyan");
        let c2 = rgb(&colors, "info");
        let c3 = rgb(&colors, "accent");

        draw_arc_ring(cr, cx, cy, 31.0, 5.5, cpu, fg, c1);
        draw_arc_ring(cr, cx, cy, 22.0, 5.5, ram, fg, c2);
        draw_arc_ring(cr, cx, cy, 13.0, 5.5, disk, fg, c3);

        let top_line = match temp_c {
            Some(t) => format!("CPU {:.0}% · {}°", cpu * 100.0, t),
            None => format!("CPU {:.0}%", cpu * 100.0),
        };
        let bot_line = format!("Mem {:.0}% · Disk {:.0}%", ram * 100.0, disk * 100.0);
        let max_w = if self.shape.get() == ClockShape::Circle || self.shape.get() == ClockShape::Cookie {
            w - 50.0
        } else {
            w - 30.0
        };
        draw_pango_middle_styled(cr, &top_line, "Adwaita Sans SemiBold 9", cx, h - 48.0, max_w, fg, 0.94, 0.1, true);
        draw_pango_middle_styled(cr, &bot_line, "Adwaita Sans Medium 8", cx, h - 32.0, max_w, fg2, 0.86, 0.0, true);
    }
}

struct TelemetryWidget {
    root: gtk::Overlay,
    canvas: gtk::DrawingArea,
    ram_frac: Cell<f64>,
    cpu_frac: Cell<f64>,
    history: RefCell<VecDeque<f64>>,
    colors: Rc<RefCell<BTreeMap<String, String>>>,
}

impl TelemetryWidget {
    fn new(colors: Rc<RefCell<BTreeMap<String, String>>>) -> Rc<Self> {
        let w = CELL * 2 + GAP;
        let root = gtk::Overlay::new();
        root.set_size_request(w, CELL);
        let canvas = gtk::DrawingArea::new();
        canvas.set_size_request(w, CELL);
        root.add(&canvas);
        let widget = Rc::new(Self {
            root,
            canvas: canvas.clone(),
            ram_frac: Cell::new(0.0),
            cpu_frac: Cell::new(0.0),
            history: RefCell::new(VecDeque::with_capacity(HISTORY_LEN)),
            colors,
        });
        let weak = Rc::downgrade(&widget);
        canvas.connect_draw(move |area, cr| {
            if let Some(w) = weak.upgrade() {
                w.draw(area, cr);
            }
            glib::Propagation::Proceed
        });
        widget
    }

    fn update(&self, metrics: &SystemMetrics) {
        self.ram_frac.set(metrics.ram);
        self.cpu_frac.set(metrics.cpu);
        let mut hist = self.history.borrow_mut();
        if hist.len() >= HISTORY_LEN {
            hist.pop_front();
        }
        hist.push_back(metrics.cpu);
        self.canvas.queue_draw();
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &Context) {
        let alloc = area.allocation();
        let (w, h) = (f64::from(alloc.width()), f64::from(alloc.height()));
        let colors = self.colors.borrow();
        draw_glass_card(cr, w, h, CardShape::RoundedRect(26.0), &colors);

        let fg = rgb(&colors, "fg");
        let fg2 = rgb(&colors, "fg2");
        let cyan = rgb(&colors, "cyan");
        let accent = rgb(&colors, "accent");

        let rx = 74.0;
        let ry = h / 2.0 + 10.0;
        let title = format!("Memory  {:.0}%", self.ram_frac.get() * 100.0);
        draw_pango_middle_styled(cr, &title, "Adwaita Sans SemiBold 11", rx, 24.0, 124.0, fg, 0.94, 0.0, true);

        draw_arc_ring(cr, rx, ry, 34.0, 7.5, self.ram_frac.get(), fg, cyan);
        draw_arc_ring(cr, rx, ry, 23.0, 6.5, self.cpu_frac.get(), fg, accent);

        let gx = 138.0;
        let gy = 40.0;
        let gw = (w - gx - 20.0).max(60.0);
        let gh = h - 62.0;

        // Subtle horizontal baseline guides
        cr.set_source_rgba(fg.0, fg.1, fg.2, 0.08);
        cr.set_line_width(1.0);
        for frac in [0.25, 0.5, 0.75, 1.0] {
            let line_y = gy + gh * frac;
            cr.move_to(gx, line_y);
            cr.line_to(gx + gw, line_y);
        }
        let _ = cr.stroke();

        let sub = format!("CPU load  {:.0}%", self.cpu_frac.get() * 100.0);
        draw_pango_middle_styled(cr, &sub, "Adwaita Sans Medium 9", gx + gw / 2.0, 24.0, gw, fg2, 0.85, 0.0, true);

        let hist = self.history.borrow();
        if hist.len() >= 2 {
            let n = hist.len();
            let points: Vec<(f64, f64)> = hist
                .iter()
                .enumerate()
                .map(|(i, val)| {
                    let px = gx + (i as f64 / (n - 1) as f64) * gw;
                    let py = gy + gh - (val.clamp(0.0, 1.0) * (gh - 6.0)) - 2.0;
                    (px, py)
                })
                .collect();

            cr.new_sub_path();
            cr.move_to(points[0].0, gy + gh);
            for (px, py) in &points {
                cr.line_to(*px, *py);
            }
            cr.line_to(points.last().unwrap().0, gy + gh);
            cr.close_path();
            let fill = LinearGradient::new(0.0, gy, 0.0, gy + gh);
            fill.add_color_stop_rgba(0.0, cyan.0, cyan.1, cyan.2, 0.30);
            fill.add_color_stop_rgba(1.0, cyan.0, cyan.1, cyan.2, 0.02);
            let _ = cr.set_source(&fill);
            let _ = cr.fill();

            cr.new_sub_path();
            for (i, (px, py)) in points.iter().enumerate() {
                if i == 0 { cr.move_to(*px, *py); } else { cr.line_to(*px, *py); }
            }
            cr.set_source_rgba(cyan.0, cyan.1, cyan.2, 0.95);
            cr.set_line_width(2.0);
            cr.set_line_cap(LineCap::Round);
            cr.set_line_join(LineJoin::Round);
            let _ = cr.stroke();
        }
    }
}

struct WeatherWidget {
    root: gtk::Overlay,
    canvas: gtk::DrawingArea,
    tap: gtk::Button,
    data: RefCell<Option<WeatherData>>,
    query_city: RefCell<String>,
    fetching: Cell<bool>,
    colors: Rc<RefCell<BTreeMap<String, String>>>,
}

impl WeatherWidget {
    fn new(city: &str, colors: Rc<RefCell<BTreeMap<String, String>>>) -> Rc<Self> {
        let root = gtk::Overlay::new();
        root.set_size_request(CELL, CELL);
        let canvas = gtk::DrawingArea::new();
        canvas.set_size_request(CELL, CELL);
        root.add(&canvas);

        let tap = gtk::Button::new();
        tap.style_context().add_class("weather-tap");
        tap.set_tooltip_text(Some("Refresh weather"));
        root.add_overlay(&tap);

        let widget = Rc::new(Self {
            root,
            canvas: canvas.clone(),
            tap: tap.clone(),
            data: RefCell::new(load_weather_cache(city)),
            query_city: RefCell::new(city.to_string()),
            fetching: Cell::new(false),
            colors,
        });
        let weak = Rc::downgrade(&widget);
        canvas.connect_draw(move |area, cr| {
            if let Some(w) = weak.upgrade() {
                w.draw(area, cr);
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&widget);
        tap.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.refresh(true);
            }
        });
        widget
    }

    fn refresh(self: &Rc<Self>, force: bool) {
        let city = self.query_city.borrow().clone();
        let now_unix = now().to_unix();
        if !force
            && let Some(cached) = self.data.borrow().as_ref()
            && now_unix - cached.fetched_at < WEATHER_TTL_SECS
        {
            self.canvas.queue_draw();
            return;
        }
        if self.fetching.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let escaped = glib::uri_escape_string(city.trim(), None::<&str>, false);
            let url = if city.trim().is_empty() {
                "https://wttr.in/?format=%l%0A%t%0A%C".to_string()
            } else {
                format!("https://wttr.in/{escaped}?format=%l%0A%t%0A%C")
            };
            let cmd = gio::Subprocess::newv(
                &["curl", "-fsS", "--max-time", "8", &url].map(std::ffi::OsStr::new),
                gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
            );
            let mut fetched = None;
            if let Ok(cmd) = cmd
                && let Ok((Some(out), _)) = cmd.communicate_utf8_future(None).await
                && cmd.is_successful()
            {
                let lines: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
                if lines.len() >= 3 && lines[1].contains('°') {
                    fetched = Some(WeatherData {
                        city: clean_wttr_city(lines[0]),
                        temp: clean_wttr_temp(lines[1]),
                        condition: lines[2].to_string(),
                        fetched_at: now().to_unix(),
                        query_city: city.clone(),
                    });
                }
            }
            if let Some(widget) = weak.upgrade() {
                widget.fetching.set(false);
                if let Some(data) = fetched {
                    save_weather_cache(&data);
                    widget.data.replace(Some(data));
                    widget.canvas.queue_draw();
                }
            }
        });
    }

    fn draw(&self, area: &gtk::DrawingArea, cr: &Context) {
        let alloc = area.allocation();
        let (w, h) = (f64::from(alloc.width()), f64::from(alloc.height()));
        let colors = self.colors.borrow();
        draw_glass_card(cr, w, h, CardShape::RoundedRect(26.0), &colors);

        let fg = rgb(&colors, "fg");
        let fg2 = rgb(&colors, "fg2");
        let cx = w / 2.0;

        if let Some(data) = self.data.borrow().as_ref() {
            let kind = classify_weather(&data.condition, now().hour());
            draw_weather_icon(cr, cx, 36.0, kind, &colors);
            draw_pango_middle_styled(cr, &data.temp, "Adwaita Sans ExtraBold 25", cx, 75.0, w - 24.0, fg, 0.98, -0.6, true);
            draw_pango_middle(cr, &data.city, "Adwaita Sans SemiBold 10.5", cx, 108.0, w - 24.0, fg, 0.92);
            draw_pango_middle(cr, &data.condition, "Adwaita Sans Medium 8.8", cx, 126.0, w - 24.0, fg2, 0.85);
        } else {
            draw_weather_icon(cr, cx, 40.0, WeatherKind::ClearNight, &colors);
            draw_pango_middle_styled(cr, "—°", "Adwaita Sans ExtraBold 24", cx, 78.0, w - 24.0, fg, 0.90, -0.4, true);
            draw_pango_middle(cr, "Weather", "Adwaita Sans SemiBold 10.5", cx, 109.0, w - 24.0, fg, 0.88);
            draw_pango_middle(cr, "Tap to refresh", "Adwaita Sans Medium 8.8", cx, 127.0, w - 24.0, fg2, 0.78);
        }
    }
}

struct MediaWidget {
    root: gtk::Overlay,
    art: Rc<Art>,
    title: gtk::Label,
    artist: gtk::Label,
    progress: gtk::ProgressBar,
    prev: gtk::Button,
    play: gtk::Button,
    next: gtk::Button,
    state: RefCell<Option<Player>>,
    querying: Cell<bool>,
}

impl MediaWidget {
    fn new(colors: Rc<RefCell<BTreeMap<String, String>>>) -> Rc<Self> {
        let w = CELL * 2 + GAP;
        let root = gtk::Overlay::new();
        root.set_size_request(w, CELL);
        root.add(&glass_canvas(w, CELL, CardShape::RoundedRect(26.0), colors));

        let row = boxed(Horizontal, 14, &[]);
        row.set_margin_top(18);
        row.set_margin_bottom(18);
        row.set_margin_start(18);
        row.set_margin_end(18);

        let art = Art::new(112);
        art.area.set_valign(gtk::Align::Center);
        row.pack_start(&art.area, false, false, 0);

        let info = boxed(Vertical, 4, &[]);
        info.set_hexpand(true);
        info.set_valign(gtk::Align::Center);

        let title = label("Nothing playing", &["media-title"], 0.0);
        title.set_ellipsize(pango::EllipsizeMode::End);
        title.set_max_width_chars(1);
        let artist = label("Open a music player", &["media-artist"], 0.0);
        artist.set_ellipsize(pango::EllipsizeMode::End);
        artist.set_max_width_chars(1);

        let progress = gtk::ProgressBar::new();
        progress.style_context().add_class("media-progress");
        progress.set_margin_top(8);
        progress.set_margin_bottom(6);

        let controls = boxed(Horizontal, 8, &[]);
        controls.set_halign(gtk::Align::Center);
        let prev = gtk::Button::with_label("⏮");
        prev.style_context().add_class("media-btn");
        let play = gtk::Button::with_label("▶");
        play.style_context().add_class("media-btn");
        play.style_context().add_class("primary");
        let next = gtk::Button::with_label("⏭");
        next.style_context().add_class("media-btn");
        controls.pack_start(&prev, false, false, 0);
        controls.pack_start(&play, false, false, 0);
        controls.pack_start(&next, false, false, 0);

        info.pack_start(&title, false, false, 0);
        info.pack_start(&artist, false, false, 0);
        info.pack_start(&progress, false, false, 0);
        info.pack_start(&controls, false, false, 0);
        row.pack_start(&info, true, true, 0);
        root.add_overlay(&row);

        let widget = Rc::new(Self {
            root,
            art,
            title,
            artist,
            progress,
            prev: prev.clone(),
            play: play.clone(),
            next: next.clone(),
            state: RefCell::default(),
            querying: Cell::new(false),
        });
        for (btn, cmd) in [(prev, "previous"), (play, "play-pause"), (next, "next")] {
            let weak = Rc::downgrade(&widget);
            btn.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.act(cmd);
                }
            });
        }
        widget
    }

    fn interactive_widgets(&self) -> Vec<gtk::Widget> {
        vec![
            self.prev.clone().upcast(),
            self.play.clone().upcast(),
            self.next.clone().upcast(),
        ]
    }

    fn act(self: &Rc<Self>, command: &str) {
        let instance = self.state.borrow().as_ref().map(|p| p.instance.clone());
        if let Some(instance) = instance {
            media::run_playerctl(&instance, &[command]);
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(160), move || {
                if let Some(w) = weak.upgrade() {
                    w.refresh();
                }
            });
        }
    }

    fn refresh(self: &Rc<Self>) {
        if self.querying.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(|| media::query(None)).await.ok().flatten();
            let Some(widget) = weak.upgrade() else { return };
            widget.querying.set(false);
            widget.apply(found);
        });
    }

    fn apply(&self, player: Option<Player>) {
        if let Some(p) = &player {
            self.title.set_text(&p.title);
            self.artist.set_text(&p.artist);
            self.play.set_label(if p.playing() { "⏸" } else { "▶" });
            self.play.set_sensitive(p.can_play);
            self.prev.set_sensitive(p.can_previous);
            self.next.set_sensitive(p.can_next);
            let frac = match (p.position, p.length) {
                (Some(pos), Some(len)) if len > 0.0 => (pos / len).clamp(0.0, 1.0),
                _ => 0.0,
            };
            self.progress.set_fraction(frac);
            self.art.set_state(&p.art_url, p.playing());
        } else {
            self.title.set_text("Nothing playing");
            self.artist.set_text("Open a music player");
            self.play.set_label("▶");
            self.play.set_sensitive(false);
            self.prev.set_sensitive(false);
            self.next.set_sensitive(false);
            self.progress.set_fraction(0.0);
            self.art.set_state("", false);
        }
        self.state.replace(player);
    }
}

struct ActivityWidget {
    root: gtk::Overlay,
    uptime: gtk::Label,
    heatmap: gtk::DrawingArea,
    apps_box: gtk::Box,
    state: RefCell<ActivityState>,
    colors: Rc<RefCell<BTreeMap<String, String>>>,
}

impl ActivityWidget {
    fn new(colors: Rc<RefCell<BTreeMap<String, String>>>) -> Rc<Self> {
        let w = CELL * 2 + GAP;
        let root = gtk::Overlay::new();
        root.set_size_request(w, CELL);
        root.add(&glass_canvas(w, CELL, CardShape::RoundedRect(26.0), colors.clone()));

        let content = boxed(Horizontal, 14, &[]);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(18);
        content.set_margin_end(18);

        let left = boxed(Vertical, 10, &[]);
        let uptime = label(&format!("Uptime: {}", read_uptime()), &["activity-heading"], 0.0);
        let heatmap = gtk::DrawingArea::new();
        heatmap.set_size_request(132, 74);
        left.pack_start(&uptime, false, false, 0);
        left.pack_start(&heatmap, true, true, 0);

        let apps_box = boxed(Vertical, 5, &[]);
        apps_box.set_hexpand(true);
        apps_box.set_valign(gtk::Align::Center);

        content.pack_start(&left, false, false, 0);
        content.pack_start(&apps_box, true, true, 0);
        root.add_overlay(&content);

        let widget = Rc::new(Self {
            root,
            uptime,
            heatmap: heatmap.clone(),
            apps_box,
            state: RefCell::new(load_activity_state()),
            colors,
        });
        let weak = Rc::downgrade(&widget);
        heatmap.connect_draw(move |area, cr| {
            if let Some(w) = weak.upgrade() {
                w.draw_heatmap(area, cr);
            }
            glib::Propagation::Proceed
        });
        widget.render_apps();
        widget
    }

    fn tick(self: &Rc<Self>, sample_seconds: u64) {
        self.uptime.set_text(&format!("Uptime: {}", read_uptime()));
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let focused = gio::spawn_blocking(|| crate::sway::tree().as_ref().and_then(find_focused_app))
                .await.ok().flatten();
            let Some(widget) = weak.upgrade() else { return };
            widget.record_sample(focused.as_deref(), sample_seconds);
        });
    }

    fn record_sample(&self, app: Option<&str>, seconds: u64) {
        let today = format(&now(), "%Y-%m-%d");
        {
            let mut state = self.state.borrow_mut();
            state.add(&today, app, seconds);
            save_activity_state(&state);
        }
        self.heatmap.queue_draw();
        self.render_apps();
    }

    fn render_apps(&self) {
        empty(&self.apps_box);
        let state = self.state.borrow();
        let mut items: Vec<(&String, &u64)> = state.today_apps.iter().collect();
        items.sort_by(|a, b| b.1.cmp(a.1));
        if items.is_empty() {
            let empty_lbl = label("Tracking active apps…", &["widget-muted", "activity-app-name"], 0.0);
            self.apps_box.pack_start(&empty_lbl, false, false, 0);
        } else {
            let scale = self.apps_box.scale_factor().max(1);
            for (app_id, secs) in items.into_iter().take(5) {
                let row = boxed(Horizontal, 6, &[]);
                row.pack_start(&resolve_app_icon(app_id, 13, scale), false, false, 0);
                let name = label(&pretty_app_name(app_id), &["activity-app-name"], 0.0);
                name.set_ellipsize(pango::EllipsizeMode::End);
                name.set_max_width_chars(1);
                name.set_hexpand(true);
                let dur = label(&format_duration_short(*secs), &["activity-app-time"], 1.0);
                row.pack_start(&name, true, true, 0);
                row.pack_end(&dur, false, false, 0);
                self.apps_box.pack_start(&row, false, false, 0);
            }
        }
        self.apps_box.show_all();
    }

    fn draw_heatmap(&self, area: &gtk::DrawingArea, cr: &Context) {
        let alloc = area.allocation();
        let (w, h) = (f64::from(alloc.width()), f64::from(alloc.height()));
        let colors = self.colors.borrow();
        let accent = rgb(&colors, "cyan");
        let fg = rgb(&colors, "fg");
        let state = self.state.borrow();

        let (cols, rows) = (10usize, 5usize);
        let gap = 3.0;
        let cell_w = ((w - gap * (cols - 1) as f64) / cols as f64).floor();
        let cell_h = ((h - gap * (rows - 1) as f64) / rows as f64).floor();
        let cell = cell_w.min(cell_h).max(6.0);
        let today = now();

        for col in 0..cols {
            for row in 0..rows {
                let idx = col * rows + row;
                let days_ago = (ACTIVITY_DAYS - 1 - idx) as i32;
                let key = today
                    .add_days(-days_ago)
                    .map(|d| format(&d, "%Y-%m-%d"))
                    .unwrap_or_default();
                let mins = state.daily_minutes.get(&key).copied().unwrap_or(0);
                let (rgb_col, alpha) = match mins {
                    0 => (fg, 0.10),
                    1..=45 => (accent, 0.34),
                    46..=150 => (accent, 0.56),
                    151..=300 => (accent, 0.78),
                    _ => (accent, 0.96),
                };
                let cx = col as f64 * (cell + gap);
                let cy = row as f64 * (cell + gap);
                theme::rounded_rect(cr, cx, cy, cell, cell, 2.5);
                cr.set_source_rgba(rgb_col.0, rgb_col.1, rgb_col.2, alpha);
                let _ = cr.fill();
            }
        }
    }
}

// ---- Bento Shelf & Lifecycle -----------------------------------------------

fn pack_bento_rows(widgets: &[Widget]) -> Vec<(Widget, i32, i32, i32)> {
    let mut placed = Vec::new();
    let (mut col, mut row) = (0usize, 0usize);
    for &widget in widgets {
        let span = widget.span();
        if col + span > COLS {
            row += 1;
            col = 0;
        }
        placed.push((widget, col as i32, row as i32, span as i32));
        col += span;
        if col >= COLS {
            row += 1;
            col = 0;
        }
    }
    placed
}

struct Shelf {
    window: gtk::Window,
    interactive: Vec<gtk::Widget>,
    clock: Option<Rc<ClockWidget>>,
    calendar: Option<desktop_date::DateCard>,
    shaped_calendar: Option<Rc<CalendarCircleWidget>>,
    calendar_month: Option<CalendarMonthWidget>,
    system: Option<Rc<SystemRingsWidget>>,
    telemetry: Option<Rc<TelemetryWidget>>,
    weather: Option<Rc<WeatherWidget>>,
    media: Option<Rc<MediaWidget>>,
    activity: Option<Rc<ActivityWidget>>,
}

impl Shelf {
    fn new(monitor: &gdk::Monitor, config: &Config, colors: Rc<RefCell<BTreeMap<String, String>>>) -> Self {
        let window = overlay::window("dmon-desktop-widgets", "");
        set_class(&window, "dmon-desktop-widgets", true);
        window.set_resizable(false);
        window.set_layer(Layer::Bottom);
        window.set_monitor(monitor);
        window.set_exclusive_zone(0);
        window.set_anchor(Edge::Top, true);
        window.set_layer_shell_margin(Edge::Top, 22);
        match config.position {
            Position::TopCenter => {}
            Position::TopLeft => {
                window.set_anchor(Edge::Left, true);
                window.set_layer_shell_margin(Edge::Left, 20);
            }
            Position::TopRight => {
                window.set_anchor(Edge::Right, true);
                window.set_layer_shell_margin(Edge::Right, 20);
            }
        }

        let root_box = boxed(Vertical, 10, &[]);
        let grid = gtk::Grid::new();
        grid.style_context().add_class("widgets-grid");
        grid.set_column_spacing(GAP as u32);
        grid.set_row_spacing(GAP as u32);
        root_box.pack_start(&grid, false, false, 0);

        let enabled_widgets: Vec<Widget> = CHOICES
            .iter()
            .filter_map(|(w, _, _, _)| w.enabled(&config.enabled).then_some(*w))
            .collect();

        let mut interactive = Vec::new();
        let mut clock = None;
        let mut calendar = None;
        let mut shaped_calendar = None;
        let mut calendar_month = None;
        let mut system = None;
        let mut telemetry = None;
        let mut weather = None;
        let mut media = None;
        let mut activity = None;

        for (widget, col, row, span) in pack_bento_rows(&enabled_widgets) {
            let slot: gtk::Overlay = match widget {
                Widget::Clock => {
                    let w = ClockWidget::new(config.clock_shape, config.twelve_hour, colors.clone());
                    let overlay = w.root.clone();
                    clock = Some(w);
                    overlay
                }
                Widget::Calendar if config.calendar_shape == ClockShape::Card => {
                    let card = desktop_date::DateCard::new();
                    let slot = gtk::Overlay::new();
                    slot.set_size_request(CELL, CELL);
                    slot.add(&card.root);
                    calendar = Some(card);
                    slot
                }
                Widget::Calendar => {
                    let w = CalendarCircleWidget::new(config.calendar_shape, colors.clone());
                    let slot = w.root.clone();
                    shaped_calendar = Some(w);
                    slot
                }
                Widget::CalendarMonth => {
                    let w = CalendarMonthWidget::new(colors.clone());
                    let overlay = w.root.clone();
                    calendar_month = Some(w);
                    overlay
                }
                Widget::System => {
                    let w = SystemRingsWidget::new(config.system_shape, colors.clone());
                    let overlay = w.root.clone();
                    system = Some(w);
                    overlay
                }
                Widget::Telemetry => {
                    let w = TelemetryWidget::new(colors.clone());
                    let overlay = w.root.clone();
                    telemetry = Some(w);
                    overlay
                }
                Widget::Weather => {
                    let w = WeatherWidget::new(&config.weather_city, colors.clone());
                    interactive.push(w.tap.clone().upcast());
                    let overlay = w.root.clone();
                    weather = Some(w);
                    overlay
                }
                Widget::Media => {
                    let w = MediaWidget::new(colors.clone());
                    interactive.extend(w.interactive_widgets());
                    let overlay = w.root.clone();
                    media = Some(w);
                    overlay
                }
                Widget::Activity => {
                    let w = ActivityWidget::new(colors.clone());
                    let overlay = w.root.clone();
                    activity = Some(w);
                    overlay
                }
            };

            if config.edit_mode {
                let remove = gtk::Button::with_label("−");
                remove.style_context().add_class("widget-remove-btn");
                remove.set_halign(gtk::Align::Start);
                remove.set_valign(gtk::Align::Start);
                remove.set_margin_top(2);
                remove.set_margin_start(2);
                remove.connect_clicked(move |_| {
                    let _ = set(widget, false);
                });
                slot.add_overlay(&remove);
                interactive.push(remove.upcast());
            }

            grid.attach(&slot, col, row, span, 1);
        }

        if config.edit_mode {
            let done = gtk::Button::with_label("Done");
            done.style_context().add_class("widget-done-btn");
            done.set_halign(gtk::Align::Center);
            done.connect_clicked(|_| {
                let _ = update_config(|c| c.edit_mode = false);
            });
            root_box.pack_start(&done, false, false, 0);
            interactive.push(done.upcast());
        }

        window.add(&root_box);
        let region_widgets = interactive.clone();
        let win_weak = window.downgrade();
        root_box.connect_size_allocate(move |_, _| {
            if let Some(window) = win_weak.upgrade() {
                apply_input_region(&window, &region_widgets);
            }
        });
        window.connect_realize({
            let region_widgets = interactive.clone();
            move |window| apply_input_region(window, &region_widgets)
        });

        Self {
            window,
            interactive,
            clock,
            calendar,
            shaped_calendar,
            calendar_month,
            system,
            telemetry,
            weather,
            media,
            activity,
        }
    }
}

fn apply_input_region(window: &gtk::Window, targets: &[gtk::Widget]) {
    let Some(surface) = window.window() else { return };
    let region = Region::create();
    for target in targets {
        if !target.is_visible() {
            continue;
        }
        let alloc = target.allocation();
        if alloc.width() <= 0 || alloc.height() <= 0 {
            continue;
        }
        if let Some((x, y)) = target.translate_coordinates(window, 0, 0) {
            let rect = RectangleInt::new(x, y, alloc.width(), alloc.height());
            let _ = region.union_rectangle(&rect);
        }
    }
    surface.input_shape_combine_region(&region, 0, 0);
}

struct MediaWatch {
    bus: gio::DBusConnection,
    subscriptions: Option<[gio::SignalSubscriptionId; 2]>,
}

impl Drop for MediaWatch {
    fn drop(&mut self) {
        if let Some(subscriptions) = self.subscriptions.take() {
            for id in subscriptions {
                self.bus.signal_unsubscribe(id);
            }
        }
    }
}

struct Desktop {
    display: gdk::Display,
    colors: Rc<RefCell<BTreeMap<String, String>>>,
    shelves: RefCell<Vec<Shelf>>,
    clock_timer: RefCell<Option<glib::SourceId>>,
    usage_timer: RefCell<Option<glib::SourceId>>,
    media_timer: RefCell<Option<glib::SourceId>>,
    weather_timer: RefCell<Option<glib::SourceId>>,
    activity_timer: RefCell<Option<glib::SourceId>>,
    cpu: Cell<Option<(u64, u64)>>,
    power: Cell<Power>,
    watching_power: Cell<bool>,
    media_watch: RefCell<Option<MediaWatch>>,
    power_proxy: RefCell<Option<gio::DBusProxy>>,
    _theme_monitor: Option<gio::FileMonitor>,
}

impl Desktop {
    fn rebuild(self: &Rc<Self>, config: &Config) {
        for shelf in self.shelves.take() {
            shelf.window.close();
        }
        if CHOICES.iter().any(|(widget, _, _, _)| widget.enabled(&config.enabled)) {
            self.shelves.replace(
                (0..self.display.n_monitors())
                    .filter_map(|index| self.display.monitor(index))
                    .map(|monitor| Shelf::new(&monitor, config, self.colors.clone()))
                    .collect(),
            );
        }
        for shelf in self.shelves.borrow().iter() {
            shelf.window.show_all();
            apply_input_region(&shelf.window, &shelf.interactive);
        }
        if !self.shelves.borrow().is_empty() && !self.watching_power.replace(true) {
            self.watch_power();
        }
        self.schedule(true);
    }

    fn schedule(self: &Rc<Self>, refresh: bool) {
        for timer in [
            &self.clock_timer, &self.usage_timer, &self.media_timer, &self.weather_timer, &self.activity_timer,
        ] {
            if let Some(timer) = timer.take() {
                timer.remove();
            }
        }
        let power = self.power.get();
        if power.display == DisplayState::Off {
            self.media_watch.take();
            self.cpu.set(None);
            return;
        }
        let shelves = self.shelves.borrow();
        let clock = shelves.iter().any(|s| s.clock.is_some() || s.calendar.is_some()
            || s.shaped_calendar.is_some() || s.calendar_month.is_some());
        let system = shelves.iter().any(|s| s.system.is_some());
        let graph = shelves.iter().any(|s| s.telemetry.is_some());
        let media = shelves.iter().any(|s| s.media.is_some());
        let weather = shelves.iter().any(|s| s.weather.is_some());
        let activity = shelves.iter().any(|s| s.activity.is_some());
        drop(shelves);
        if clock {
            self.tick_clock();
        }
        if system || graph {
            self.schedule_usage(system, refresh);
        }
        if media {
            if self.media_watch.borrow().is_none() {
                self.watch_media();
            }
            self.schedule_media(refresh);
        } else {
            self.media_watch.take();
        }
        if weather {
            if refresh {
                self.refresh_weather(false);
            }
            let desktop = Rc::downgrade(self);
            self.weather_timer.replace(Some(glib::timeout_add_seconds_local(power.weather_seconds(), move || {
                let Some(desktop) = desktop.upgrade() else { return glib::ControlFlow::Break };
                desktop.refresh_weather(false);
                glib::ControlFlow::Continue
            })));
        }
        if activity {
            let desktop = Rc::downgrade(self);
            self.activity_timer.replace(Some(glib::timeout_add_seconds_local(30, move || {
                let Some(desktop) = desktop.upgrade() else { return glib::ControlFlow::Break };
                desktop.tick_activity(30);
                glib::ControlFlow::Continue
            })));
        }
    }

    fn schedule_usage(self: &Rc<Self>, system: bool, refresh: bool) {
        let seed = self.cpu.get().is_none();
        if refresh {
            self.sample_usage(system);
        }
        let desktop = Rc::downgrade(self);
        let interval = if seed { 1 } else { self.power.get().usage_seconds() };
        self.usage_timer.replace(Some(glib::timeout_add_seconds_local_once(interval, move || {
            if let Some(desktop) = desktop.upgrade() {
                desktop.usage_timer.take();
                desktop.schedule_usage(system, true);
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
            if let Some(calendar) = &shelf.calendar {
                calendar.update(&now);
            }
            if let Some(calendar) = &shelf.shaped_calendar {
                calendar.update(&now);
            }
            if let Some(month) = &shelf.calendar_month {
                month.update(&now);
            }
        }
        let desktop = Rc::downgrade(self);
        let seconds = (60 - now.second()).max(1) as u32;
        self.clock_timer.replace(Some(glib::timeout_add_seconds_local_once(seconds, move || {
            if let Some(desktop) = desktop.upgrade() {
                desktop.clock_timer.take();
                desktop.tick_clock();
            }
        })));
    }

    fn sample_usage(&self, system: bool) {
        let current = cpu_times(&util::read_trim("/proc/stat"));
        let cpu = self
            .cpu
            .replace(current)
            .zip(current)
            .map(|(before, after)| {
                after.0.saturating_sub(before.0) as f64 / after.1.saturating_sub(before.1).max(1) as f64
            })
            .unwrap_or(0.0);
        let ram = memory(&util::read_trim("/proc/meminfo"))
            .map(|(used, total)| used as f64 / total.max(1) as f64)
            .unwrap_or(0.0);
        let disk = if system { read_disk_root().unwrap_or(0.0) } else { 0.0 };
        let temp_c = if system { read_cpu_temp() } else { None };
        let metrics = SystemMetrics { cpu, ram, disk, temp_c };
        for shelf in self.shelves.borrow().iter() {
            if let Some(system) = &shelf.system {
                system.update(&metrics);
            }
            if let Some(telemetry) = &shelf.telemetry {
                telemetry.update(&metrics);
            }
        }
    }

    fn watch_media(self: &Rc<Self>) {
        let desktop = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else { return };
            let Some(view) = desktop.upgrade() else { return };
            if view.media_watch.borrow().is_some() || view.power.get().display == DisplayState::Off
                || !view.shelves.borrow().iter().any(|shelf| shelf.media.is_some())
            {
                return;
            }
            let changes = desktop.clone();
            let properties = bus.signal_subscribe(
                None, Some("org.freedesktop.DBus.Properties"), Some("PropertiesChanged"),
                Some("/org/mpris/MediaPlayer2"), Some("org.mpris.MediaPlayer2.Player"),
                gio::DBusSignalFlags::NONE, move |_, _, _, _, _, values| {
                    let properties = glib::VariantDict::new(Some(&values.child_value(1)));
                    if ["PlaybackStatus", "Metadata", "CanControl"].iter().any(|key| properties.contains(key)) {
                        if let Some(view) = changes.upgrade() {
                            view.refresh_media();
                        }
                    }
                },
            );
            let players = bus.signal_subscribe(
                Some("org.freedesktop.DBus"), Some("org.freedesktop.DBus"), Some("NameOwnerChanged"),
                Some("/org/freedesktop/DBus"), Some("org.mpris.MediaPlayer2"),
                gio::DBusSignalFlags::MATCH_ARG0_NAMESPACE, move |_, _, _, _, _, _| {
                    if let Some(view) = desktop.upgrade() {
                        view.refresh_media();
                    }
                },
            );
            view.media_watch.replace(Some(MediaWatch { bus, subscriptions: Some([properties, players]) }));
        });
    }

    fn refresh_media(self: &Rc<Self>) {
        if self.power.get().display != DisplayState::Off
            && self.shelves.borrow().iter().any(|shelf| shelf.media.is_some())
        {
            if let Some(timer) = self.media_timer.take() {
                timer.remove();
            }
            self.schedule_media(true);
        }
    }

    fn schedule_media(self: &Rc<Self>, refresh: bool) {
        let shelves = self.shelves.borrow();
        let playing = shelves.iter().filter_map(|shelf| shelf.media.as_ref())
            .any(|media| media.state.borrow().as_ref().is_some_and(Player::playing));
        if refresh {
            for media in shelves.iter().filter_map(|shelf| shelf.media.as_ref()) {
                media.refresh();
            }
        }
        let desktop = Rc::downgrade(self);
        let interval = self.power.get().media_seconds(playing);
        self.media_timer.replace(Some(glib::timeout_add_seconds_local_once(interval, move || {
            if let Some(desktop) = desktop.upgrade() {
                desktop.media_timer.take();
                desktop.schedule_media(true);
            }
        })));
    }

    fn refresh_weather(&self, force: bool) {
        for shelf in self.shelves.borrow().iter() {
            if let Some(weather) = &shelf.weather {
                weather.refresh(force);
            }
        }
    }

    fn tick_activity(&self, seconds: u64) {
        for shelf in self.shelves.borrow().iter() {
            if let Some(activity) = &shelf.activity {
                activity.tick(seconds);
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
    let colors = Rc::new(RefCell::new(theme::tokens()));
    let load_style = {
        let colors = colors.clone();
        move || {
            let tokens = theme::tokens();
            let css = theme::resolve_colors(concat!(include_str!("desktop-widgets.css"), "\n", include_str!("desktop-date.css")), &tokens);
            colors.replace(tokens);
            if let Err(error) = provider.load_from_data(css.as_bytes()) {
                eprintln!("Dmon desktop widgets: {error}");
            }
        }
    };
    load_style();
    let monitor = gio::File::for_path(theme::tokens_path())
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .ok();
    let desktop = Rc::new(Desktop {
        display,
        colors,
        shelves: RefCell::default(),
        clock_timer: RefCell::default(),
        usage_timer: RefCell::default(),
        media_timer: RefCell::default(),
        weather_timer: RefCell::default(),
        activity_timer: RefCell::default(),
        cpu: Cell::default(),
        power: Cell::default(),
        watching_power: Cell::default(),
        media_watch: RefCell::default(),
        power_proxy: RefCell::default(),
        _theme_monitor: monitor,
    });
    if let Some(monitor) = &desktop._theme_monitor {
        let weak = Rc::downgrade(&desktop);
        monitor.connect_changed(move |_, _, _, _| {
            load_style();
            if let Some(desktop) = weak.upgrade() {
                for shelf in desktop.shelves.borrow().iter() {
                    if let Some(media) = &shelf.media {
                        media.art.recolor(&desktop.colors.borrow());
                    }
                    shelf.window.queue_draw();
                }
            }
        });
    }
    let added = Rc::downgrade(&desktop);
    desktop.display.connect_monitor_added(move |_, _| {
        if let Some(desktop) = added.upgrade() {
            desktop.rebuild(&load_config());
        }
    });
    let removed = Rc::downgrade(&desktop);
    desktop.display.connect_monitor_removed(move |_, _| {
        if let Some(desktop) = removed.upgrade() {
            desktop.rebuild(&load_config());
        }
    });
    desktop.rebuild(&load_config());
    DESKTOP.replace(Some(desktop));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_array_config_upgrades_cleanly() {
        let parsed = parse_config(br#"["clock", "calendar", "system"]"#);
        assert!(parsed.enabled.contains("clock"));
        assert!(parsed.enabled.contains("calendar"));
        assert!(parsed.enabled.contains("system"));
        assert_eq!(parsed.position, Position::TopCenter);
        assert_eq!(parsed.clock_shape, ClockShape::Organic);
        assert_eq!(parsed.system_shape, ClockShape::Arch);
        assert_eq!(parsed.calendar_shape, ClockShape::Card);
    }

    #[test]
    fn half_minute_samples_add_up_to_real_minutes() {
        let mut state = ActivityState::default();
        for _ in 0..120 {
            state.add("2026-12-25", Some("kitty"), 30);
        }
        assert_eq!((state.daily_minutes["2026-12-25"], state.today_apps["kitty"]), (60, 3600));
        state.add("2026-12-26", None, 30);
        assert_eq!(state.daily_minutes["2026-12-26"], 0);
        assert!(state.today_apps.is_empty());
    }

    #[test]
    fn bento_packer_wraps_rows_without_overflow() {
        let placed = pack_bento_rows(&RECOMMENDED);
        for &(_, col, _, span) in &placed {
            assert!(col + span <= COLS as i32);
        }
        assert_eq!(placed[0], (Widget::Media, 0, 0, 2));
        assert_eq!(placed[1], (Widget::Weather, 2, 0, 1));
        assert_eq!(placed[2], (Widget::System, 3, 0, 1));
        assert_eq!(placed[3], (Widget::Activity, 0, 1, 2));
        assert_eq!(placed[4], (Widget::Calendar, 2, 1, 1));
        assert_eq!(placed[5], (Widget::Clock, 3, 1, 1));
    }

    #[test]
    fn formatting_and_weather_classification() {
        assert_eq!(format_uptime(45_180), "12h 33m");
        assert_eq!(format_uptime(90_000), "1d 1h");
        assert_eq!(clean_wttr_city("Tokushima, Japan"), "Tokushima");
        assert_eq!(clean_wttr_temp("+14°C"), "14°");
        assert!(classify_weather("Clear sky", 22) == WeatherKind::ClearNight);
        assert!(classify_weather("Clear sky", 13) == WeatherKind::ClearDay);
        assert!(classify_weather("Light rain shower", 14) == WeatherKind::Rain);
    }

    #[test]
    fn volume_symbols_render_valid_svgs() {
        for name in [
            "audio-volume-high-symbolic",
            "audio-volume-medium-symbolic",
            "audio-volume-low-symbolic",
            "audio-volume-muted-symbolic",
        ] {
            assert!(symbols::exists(name), "missing symbol {name}");
            let svg = symbols::volume_svg(name, "#F4F6F8").expect("volume svg");
            assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>"));
            assert!(svg.contains("viewBox=\"0 0 16 16\""));
        }
    }
}

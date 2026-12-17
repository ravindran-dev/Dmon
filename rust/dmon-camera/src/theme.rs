//! The active Dmon theme: tokens, fonts, motion and the stylesheet built from them.
use crate::settings::{config_home, home, xdg};
use gtk::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Default)]
pub struct Theme {
    colors: BTreeMap<String, String>,
    pub light: bool,
    pub radius: f64,
    speed: f64,
    reduced: bool,
    glass: f64,
    family: String,
    size: f64,
    pub name: String,
}

thread_local! {
    static THEME: RefCell<Theme> = RefCell::new(load());
}

pub fn current<T>(read: impl FnOnce(&Theme) -> T) -> T {
    THEME.with(|t| read(&t.borrow()))
}

pub type Rgb = (f64, f64, f64);

fn parse(hex: &str) -> Option<Rgb> {
    let hex = hex.strip_prefix('#')?;
    let part = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok().map(|v| v as f64 / 255.0);
    Some((part(0)?, part(2)?, part(4)?))
}

impl Theme {
    pub fn color(&self, token: &str) -> Rgb {
        let fallback = match token {
            "secondary_accent" => "cyan",
            "selection" => "accent",
            "hover" => "elevated",
            other => other,
        };
        self.colors
            .get(token)
            .or_else(|| self.colors.get(fallback))
            .and_then(|v| parse(v))
            .unwrap_or((0.5, 0.5, 0.5))
    }
}

pub fn color(token: &str) -> Rgb {
    current(|t| t.color(token))
}

pub fn radius() -> f64 {
    current(|t| t.radius)
}

/// Milliseconds scaled by the desktop's animation speed; 0 under reduced motion.
pub fn animation(duration: u32) -> u32 {
    current(|t| if t.reduced { 0 } else { (duration as f64 * t.speed.clamp(0.0, 4.0)).round() as u32 })
}

pub fn set(cr: &gtk::cairo::Context, token: &str, alpha: f64) {
    let (r, g, b) = color(token);
    cr.set_source_rgba(r, g, b, alpha);
}

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("DMON_DATA").map(PathBuf::from).into_iter().collect();
    dirs.push(xdg("XDG_DATA_HOME", ".local/share").join("dmon"));
    dirs.push("/usr/share/dmon".into());
    dirs
}

fn json(path: &std::path::Path) -> Option<serde_json::Value> {
    let data = std::fs::read(path).ok().filter(|d| d.len() <= 1024 * 1024)?;
    serde_json::from_slice(&data).ok()
}

fn void() -> BTreeMap<String, String> {
    [
        ("bg0", "#090B0E"), ("bg1", "#101419"), ("surface", "#181D24"), ("elevated", "#222831"),
        ("border", "#2A323C"), ("faint", "#46505C"), ("fg", "#F4F6F8"), ("fg2", "#A4ADB8"),
        ("fg3", "#9AA1AA"), ("accent", "#B8F53D"), ("accent_hover", "#CCFF65"), ("on_accent", "#0B1003"),
        ("success", "#48D597"), ("warning", "#F5C451"), ("error", "#F87171"), ("cyan", "#5FD7E6"),
        ("overlay", "#FFFFFF"), ("shadow", "#000000"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

fn load() -> Theme {
    let data = json(&config_home().join("dmon/theme/tokens.json"))
        .or_else(|| data_dirs().iter().find_map(|d| json(&d.join("branding/themes/void.json"))));
    let mut colors = void();
    let empty = serde_json::Value::Null;
    let data = data.as_ref().unwrap_or(&empty);
    for (k, v) in data["colors"].as_object().into_iter().flatten() {
        if let Some(v) = v.as_str() {
            colors.insert(k.clone(), v.to_string());
        }
    }
    let appearance = &data["appearance"];
    let gtk3 = std::fs::read_to_string(config_home().join("gtk-3.0/settings.ini")).unwrap_or_default();
    let motion = std::fs::read_to_string(config_home().join("dmon/config.toml")).unwrap_or_default();
    let still = motion
        .split_once("[appearance]")
        .map(|(_, rest)| rest.split("\n[").next().unwrap_or_default())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| k.trim() == "motion" && ["reduced", "off"].contains(&v.trim().trim_matches(['"', '\''])));
    let desktop_still = gtk3.lines().any(|l| l.replace(' ', "") == "gtk-enable-animations=0" || l.replace(' ', "") == "gtk-enable-animations=false");
    // Qt's default 9 pt unless the theme names a size, as the camera has always looked
    let mut family = "JetBrainsMono Nerd Font".to_string();
    let mut size = 9.0;
    if let Some(description) = appearance["font_family"].as_str() {
        match description.rsplit_once(' ').and_then(|(name, points)| Some((name, points.parse::<f64>().ok()?))) {
            Some((name, points)) => (family, size) = (name.trim_end_matches(',').trim().to_string(), points),
            None => family = description.to_string(),
        }
    }
    let size = appearance["font_size"].as_f64().unwrap_or(size).clamp(6.0, 42.0);
    Theme {
        light: data["mode"].as_str() == Some("light"),
        radius: appearance["corner_radius"].as_f64().unwrap_or(12.0).clamp(0.0, 40.0),
        speed: appearance["animation_speed"].as_f64().unwrap_or(1.0),
        reduced: appearance["reduced_motion"].as_bool().unwrap_or(false) || desktop_still || still,
        glass: data["glass"].as_f64().unwrap_or(1.0).clamp(0.6, 1.0),
        family,
        size,
        name: data["name"].as_str().unwrap_or("System appearance").to_string(),
        colors,
    }
}

fn mix(base: Rgb, tint: Rgb, part: f64) -> String {
    let blend = |a: f64, b: f64| ((a * (1.0 - part) + b * part) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", blend(base.0, tint.0), blend(base.1, tint.1), blend(base.2, tint.2))
}

impl Theme {
    /// The stylesheet, mirroring the palette mixes the Qt camera used.
    pub fn css(&self) -> String {
        let c = |t: &str| self.color(t);
        let hex = |t: &str| mix(c(t), c(t), 0.0);
        let points = |scale: f64| format!("{:.1}", self.size * scale);
        let glass = c("bg1");
        let values = [
            ("family", format!("\"{}\"", self.family.replace('"', ""))),
            ("size", points(1.0)), ("small", points(0.92)), ("tiny", points(0.82)), ("title", points(1.25)),
            ("pageTitle", points(1.8)), ("brand", points(1.15)), ("standbyTitle", points(1.9)), ("sectionSize", points(1.08)),
            ("radius", format!("{}", self.radius)),
            ("cardRadius", format!("{}", (self.radius * 1.5).round())),
            ("controlRadius", format!("{}", self.radius.min(12.0))),
            ("bg0", hex("bg0")), ("bg1", hex("bg1")), ("surface", hex("surface")), ("elevated", hex("elevated")),
            ("border", hex("border")), ("faint", hex("faint")), ("text", hex("fg")), ("muted", hex("fg2")),
            ("accent", hex("accent")), ("accentHover", hex("accent_hover")), ("onAccent", hex("on_accent")),
            ("hover", hex("hover")), ("error", hex("error")),
            ("hairline", mix(c("bg1"), c("overlay"), 0.09)),
            ("card", mix(c("bg1"), c("surface"), 0.6)),
            ("raised", mix(c("surface"), c("elevated"), 0.6)),
            ("panel", mix(c("bg1"), c("accent"), 0.025)),
            ("line", mix(c("bg1"), c("border"), 0.75)),
            ("tint", mix(c("surface"), c("accent"), 0.14)),
            ("wash", mix(c("bg0"), c("accent"), 0.045)),
            ("active", mix(c("surface"), c("accent"), 0.12)),
            ("glass", format!("rgba({:.0},{:.0},{:.0},{:.2})", glass.0 * 255.0, glass.1 * 255.0, glass.2 * 255.0, self.glass)),
        ];
        let mut sheet = STYLE.to_string();
        for (key, value) in values {
            sheet = sheet.replace(&format!("@{key}@"), &value);
        }
        sheet
    }
}

const STYLE: &str = include_str!("style.css");

fn stamps() -> Vec<Option<SystemTime>> {
    [config_home().join("dmon/theme/tokens.json"), config_home().join("dmon/config.toml"), home().join(".config/gtk-3.0/settings.ini")]
        .iter()
        .map(|p| p.metadata().and_then(|m| m.modified()).ok())
        .collect()
}

/// Apply the stylesheet now and whenever the desktop theme changes.
pub fn install(changed: impl Fn() + 'static) {
    let provider = gtk::CssProvider::new();
    let apply = |provider: &gtk::CssProvider| {
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(!current(|t| t.light));
        }
        if let Err(error) = provider.load_from_data(current(|t| t.css()).as_bytes()) {
            eprintln!("camera styles failed to load: {error}");
        }
    };
    apply(&provider);
    if let Some(screen) = gtk::gdk::Screen::default() {
        // above the user's gtk.css so the app looks the same everywhere
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, gtk::STYLE_PROVIDER_PRIORITY_USER + 1);
    }
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_theme_name(Some("Adwaita"));
    }
    let seen = RefCell::new(stamps());
    glib::timeout_add_local(std::time::Duration::from_millis(700), move || {
        let now = stamps();
        if *seen.borrow() != now {
            *seen.borrow_mut() = now;
            THEME.with(|t| *t.borrow_mut() = load());
            apply(&provider);
            changed();
            for window in gtk::Window::list_toplevels() {
                window.queue_draw();
            }
        }
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gtk_accepts_the_stylesheet() {
        // SAFETY: parsing CSS needs no display, and only this test touches GTK.
        unsafe { gtk::set_initialized() };
        let sheet = load().css();
        assert!(!sheet.contains("@accent@") && !sheet.contains('@'), "unreplaced placeholder");
        let provider = gtk::CssProvider::new();
        provider.connect_parsing_error(|_, section, error| panic!("line {}: {error}", section.start_line() + 1));
        provider.load_from_data(sheet.as_bytes()).unwrap();
    }
}

//! Themes: loading them, rendering every app's colours, and applying them live.
use crate::conf::{self, data, theme_out};
use crate::out::{self, dmon_run, fail, have, info, line, ok, paint, quoted, run, swatch, warn, write_changed};
use crate::{apptheme, cursor, gamingicon, util};
use regex::{Captures, Regex};
use serde_json::{Map, Value, json};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Theme {
    pub id: String,
    pub name: String,
    pub mode: String,
    pub colors: Vec<(String, String)>,
    raw: Value,
}

impl Theme {
    pub fn color(&self, name: &str) -> &str {
        self.find(name).unwrap_or("#FF00FF")
    }

    pub fn find(&self, name: &str) -> Option<&str> {
        self.colors.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn light(&self) -> bool {
        self.mode == "light"
    }

    fn glass(&self) -> Value {
        self.raw.get("glass").cloned().unwrap_or(json!(0.8))
    }

    fn description(&self) -> &str {
        self.raw["description"].as_str().unwrap_or("")
    }
}

fn valid_id(id: &str) -> bool {
    Regex::new(r"^[a-z][a-z0-9-]{1,31}$").expect("static regex").is_match(id)
}

fn user_themes() -> PathBuf {
    conf::conf_dir().join("themes")
}

/// File names without their extension, sorted.
fn stems(dir: &Path, extension: &str) -> Vec<String> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut found: Vec<String> = files
        .filter(|p| p.extension().is_some_and(|e| e == extension))
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_string()))
        .collect();
    found.sort();
    found
}

pub fn ids() -> Vec<String> {
    let mut ids = stems(&data().join("branding/themes"), "json");
    ids.extend(stems(&user_themes(), "json").into_iter().filter(|id| valid_id(id)));
    ids.sort();
    ids.dedup();
    ids
}

pub fn load(id: &str) -> Theme {
    if !valid_id(id) {
        fail(format!("invalid theme id {}", quoted(id)), 2);
    }
    let name = format!("{id}.json");
    let Some(path) = [data().join("branding/themes"), user_themes()].iter().map(|d| d.join(&name)).find(|p| p.exists())
    else {
        fail(format!("unknown theme {}; available: {}", quoted(id), ids().join(", ")), 2)
    };
    read(&path).unwrap_or_else(|why| fail(format!("{}: {why}", path.display()), 1))
}

fn read(path: &Path) -> Result<Theme, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let raw: Value = serde_json::from_str(&text).map_err(|e| format!("invalid JSON ({e})"))?;
    let field = |name: &str| raw[name].as_str().map(String::from).ok_or(format!("{name:?} is missing"));
    let hex = Regex::new("^#[0-9A-F]{6}$").expect("static regex");
    let mut colors = Vec::new();
    for (key, value) in raw["colors"].as_object().ok_or("\"colors\" is missing")? {
        let value = value.as_str().unwrap_or("").to_uppercase();
        if !hex.is_match(&value) {
            return Err(format!("{key} is not a #RRGGBB colour"));
        }
        colors.push((key.clone(), value));
    }
    let theme = Theme { id: field("id")?, name: field("name")?, mode: field("mode")?, colors, raw };
    match REQUIRED.iter().find(|name| theme.find(name).is_none()) {
        Some(name) => Err(format!("the colour {name} is missing")),
        None => Ok(theme),
    }
}

/// Colours the code below draws with; the templates report any other by name.
const REQUIRED: [&str; 16] = [
    "bg0", "bg1", "surface", "elevated", "border", "faint", "fg", "fg2", "fg3", "accent", "success", "warning",
    "error", "info", "magenta", "cyan",
];

pub fn rgb(hex: &str) -> (u8, u8, u8) {
    let hex = hex.trim_start_matches('#');
    let part = |i: usize| hex.get(i..i + 2).and_then(|p| u8::from_str_radix(p, 16).ok()).unwrap_or(0);
    (part(0), part(2), part(4))
}

pub fn mix(a: &str, b: &str, t: f64) -> String {
    let (a, b) = (rgb(a), rgb(b));
    let part = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round_ties_even() as u8;
    format!("#{:02X}{:02X}{:02X}", part(a.0, b.0), part(a.1, b.1), part(a.2, b.2))
}

/// WCAG contrast of two colours, from 1 to 21.
fn contrast(a: &str, b: &str) -> f64 {
    let light = |hex: &str| {
        let (r, g, b) = rgb(hex);
        let part = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b) + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

/// The least contrast text may have (WCAG AA).
const READABLE: f64 = 4.5;

/// `from`, moved towards `to` only as far as `good` asks for.
fn nudge(from: &str, to: &str, good: impl Fn(&str) -> bool) -> String {
    (0..20).map(|step| mix(from, to, f64::from(step) * 0.05)).find(|c| good(c)).unwrap_or_else(|| to.to_string())
}

/// The strongest wash of a colour that text in the same colour is written on.
const WASH: f64 = 0.20;

/// Colours that also write on a wash of themselves: a badge, a chosen button.
const INKS: [(&str, &str); 4] =
    [("accent_ink", "accent"), ("success_ink", "success"), ("warning_ink", "warning"), ("error_ink", "error")];

/// The colour itself where it can be read on its own wash, else nearer to the text colour.
fn ink(t: &Theme, name: &str) -> String {
    let washes = ["bg1", "surface", "elevated"].map(|base| mix(t.color(base), t.color(name), WASH));
    nudge(t.color(name), t.color("fg"), |c| washes.iter().all(|wash| contrast(c, wash) >= READABLE))
}

pub fn ansi(t: &Theme) -> Vec<String> {
    let c = |name: &str| t.color(name).to_string();
    let hues: Vec<String> = ["error", "success", "warning", "info", "magenta", "cyan"].map(c).into();
    let bright = hues.iter().map(|h| mix(h, t.color("fg"), 0.25));
    // "black" must stay readable on a white page; "bright black" writes comments
    // and the shell's suggestions, so it is quiet but readable everywhere
    let black = if t.light() { "fg" } else { "elevated" };
    let bright_black = if t.light() {
        c("fg3")
    } else {
        nudge(t.color("faint"), t.color("fg3"), |c| contrast(c, t.color("bg0")) >= READABLE)
    };
    let mut all = vec![c(black)];
    all.extend(hues.iter().cloned());
    all.extend([c("fg2"), bright_black]);
    all.extend(bright);
    all.push(c("fg"));
    all
}

/// Fill `{{name}}`, `{{name|bare}}`, `{{name|bare,AA}}` and `{{name|rgb}}`.
pub fn render(text: &str, t: &Theme, extra: &[(&str, String)]) -> Result<String, String> {
    let pattern = Regex::new(r"\{\{(\w+)(?:\|(\w+)(?:,([0-9A-Fa-f]+))?)?\}\}").expect("static regex");
    let ansi = ansi(t);
    let mut missing = None;
    let done = pattern.replace_all(text, |m: &Captures| {
        let name = &m[1];
        let numbered = name.strip_prefix("ansi").and_then(|n| ansi.get(n.parse::<usize>().ok()?)).map(String::as_str);
        if let Some(color) = numbered.or_else(|| t.find(name)) {
            return match m.get(2).map(|f| f.as_str()) {
                Some("bare") => format!("{}{}", color.trim_start_matches('#'), m.get(3).map_or("", |a| a.as_str())),
                Some("rgb") => {
                    let (r, g, b) = rgb(color);
                    format!("{r}, {g}, {b}")
                }
                _ => color.to_string(),
            };
        }
        match extra.iter().find(|(key, _)| *key == name) {
            Some((_, value)) => value.clone(),
            None => {
                missing.get_or_insert(format!("template variable {} is unknown", quoted(name)));
                String::new()
            }
        }
    });
    missing.map_or(Ok(done.into_owned()), Err)
}

/// (template, output, the command that must exist)
fn targets(t: &Theme) -> Vec<(&'static str, PathBuf, &'static str)> {
    let cfg = util::config_home();
    let sway = cfg.join("sway");
    let out = theme_out();
    let gtk = util::data_home().join("themes").join(apptheme::icon_theme(t));
    vec![
        ("gtk-colors.css", out.join("colors.css"), ""),
        ("gtk-apps.css", gtk.join("gtk-3.0/dmon-apps.css"), ""),
        ("gtk-3-theme.css", gtk.join("gtk-3.0/gtk.css"), ""),
        ("gtk-apps.css", gtk.join("gtk-4.0/dmon-apps.css"), ""),
        ("gtk-4-theme.css", gtk.join("gtk-4.0/gtk.css"), ""),
        ("gtk-adwaita.css", cfg.join("gtk-4.0/dmon-adwaita.css"), ""),
        ("gtk-dialogs.css", gtk.join("gtk-3.0/dmon-dialogs.css"), ""),
        ("gtk-nautilus.css", cfg.join("gtk-4.0/dmon-nautilus.css"), ""),
        ("sway-theme.conf", sway.join("dmon-theme.conf"), "sway"),
        ("swayfx-theme.conf", sway.join("dmon-theme-fx.conf"), "sway"),
        ("polkit-quick.conf", out.join("polkit-quick.conf"), ""),
        ("polkit-kdeglobals", out.join("polkit-kde/kdeglobals"), ""),
        ("kde.colors", util::data_home().join("color-schemes/Dmon.colors"), "plasma-apply-colorscheme"),
        ("mako.conf", cfg.join("mako/config"), "mako"),
        ("kitty-theme.conf", cfg.join("kitty/dmon-theme.conf"), "kitty"),
        ("foot-theme.ini", cfg.join("foot/dmon-theme.ini"), "foot"),
        ("btop.theme", cfg.join("btop/themes/dmon.theme"), "btop"),
        ("hyprlock-colors.conf", sway.join("graphite/dmon-colors.conf"), "hyprlock"),
        ("swaylock.conf", cfg.join("swaylock/config"), "swaylock"),
        ("rofi-hotspot.rasi", sway.join("waybar/hotspot.rasi"), "rofi"),
        ("fastfetch.jsonc", cfg.join("fastfetch/dmon.jsonc"), "fastfetch"),
        ("chrome-theme.json", data().join("browser/chrome-theme/manifest.json"), ""),
    ]
}

pub fn is_swayfx() -> bool {
    have("sway") && run(&["sway", "--version"]).out.to_lowercase().contains("swayfx")
}

fn extras(t: &Theme) -> Vec<(&'static str, String)> {
    let light = t.light();
    let pick = |on_light: &str, on_dark: &str| if light { on_light.to_string() } else { on_dark.to_string() };
    let accent = t.color("accent");
    let void = t.id == "void";
    let icon = |plain: &str| t.color(if t.raw["icons"] == "accent" { "accent" } else { plain }).to_string();
    vec![
        ("theme_name", t.name.clone()),
        ("theme_id", t.id.clone()),
        ("glass", t.glass().to_string()),
        ("home", util::home().display().to_string()),
        ("data", data().display().to_string()),
        ("version", conf::VERSION.into()),
        ("lockscreen", util::config_home().join("sway/graphite/lockscreen.png").display().to_string()),
        ("qt_theme", pick("Light", "Dark")),
        ("qt_icon_theme", apptheme::icon_theme(t)),
        ("gtk_variant", pick("", "-dark")),
        ("gtk4_variant", pick("light", "dark")),
        // Light terminals stay see-through but a bit less, so dark wallpaper areas do
        // not grey them out. The contrast floor rescues programs that draw pale text.
        ("wave_opacity", if t.id == "clay" { "0.92" } else { "0.14" }.into()),
        ("term_opacity", pick("0.88", "0.90")),
        ("foot_alpha", pick("0.90", "0.92")),
        ("term_contrast", pick("4.5 ratio", "0")),
        // Every theme frames the focused window in its accent; on light ones the glow is
        // a soft shadow.
        ("win_border", accent.into()),
        ("win_glow", pick("00000080", &format!("{}40", accent.trim_start_matches('#')))),
        ("icon_main", icon("fg")),
        ("icon_quiet", icon("fg2")),
        // The bar's button groups: dark themes lift them off the bar, light ones stay quiet.
        ("pill_bg", pick(t.color("surface"), t.color("elevated"))),
        ("pill_border", pick(&format!("alpha({}, 0.8)", t.color("border")), &mix(t.color("border"), t.color("faint"), 0.45))),
        ("chip_bg", pick("alpha(@overlay, 0.035)", t.color("elevated"))),
        ("chip_border", pick("alpha(@overlay, 0.05)", &mix(t.color("border"), t.color("faint"), 0.45))),
        ("hub_bg", if void { "#13171C".into() } else { mix(t.color("bg1"), t.color("surface"), 0.35) }),
        ("hub_border", if void { "#303740".into() } else { mix(t.color("border"), t.color("faint"), 0.18) }),
        ("chrome_button_lum", pick("0.2", "0.8")),
    ]
    .into_iter()
    .chain(INKS.map(|(name, color)| (name, ink(t, color))))
    .collect()
}

fn template(name: &str) -> Result<String, String> {
    let path = data().join("branding/templates").join(name);
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn put(path: &Path, text: &str) -> Result<(), String> {
    write_changed(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// On a fresh install plain `fastfetch` shows the Dmon lion too. Anyone who already
/// has a config, even a broken link to one, keeps it.
fn fastfetch_default(layout: &Path) -> Result<(), String> {
    let taken = |name: &str| layout.with_file_name(name).symlink_metadata().is_ok();
    if taken("config.jsonc") || taken("config.json") {
        return Ok(());
    }
    let config = layout.with_file_name("config.jsonc");
    match std::os::unix::fs::symlink("dmon.jsonc", &config) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(format!("{}: {e}", config.display())),
        _ => Ok(()),
    }
}

/// Write every app's colours for a theme. Returns the files.
pub fn render_all(id: &str, dry: bool) -> Vec<PathBuf> {
    let t = load(id);
    render_files(&t, dry, || ()).unwrap_or_else(|why| fail(why, 1))
}

/// `coloured` runs once every colour is written, before the slower drawing.
fn render_files(t: &Theme, dry: bool, coloured: impl FnOnce()) -> Result<Vec<PathBuf>, String> {
    let extra = extras(t);
    let out = theme_out();
    let mut written = Vec::new();
    for (name, path, needs) in targets(t) {
        if !needs.is_empty() && !have(needs) {
            continue;
        }
        if name == "swayfx-theme.conf" && !is_swayfx() {
            if !dry {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        let text = render(&template(name)?, t, &extra).map_err(|why| format!("{name}: {why}"))?;
        if dry {
            info(format!("would write {}", path.display()));
        } else {
            put(&path, &text)?;
        }
        if name == "fastfetch.jsonc" && !dry {
            fastfetch_default(&path)?;
        }
        if name == "chrome-theme.json" && !dry {
            let _ = std::fs::remove_file(path.with_file_name("Cached Theme.pak"));
        }
        written.push(path);
    }
    let marks = [out.join("panel-mark.svg"), out.join("panel-mark-active.svg")];
    if dry {
        for path in marks.iter().chain([&out.join("tokens.json")]) {
            info(format!("would write {}", path.display()));
        }
        written.extend(marks);
        return Ok(written);
    }
    panel_marks(&marks, t)?;
    codex_icon(t)?;
    gaming_icon();
    firefox_styles(t, &extra)?;
    written.extend(marks);
    let colors: Map<String, Value> = t.colors.iter().map(|(k, v)| (k.clone(), json!(v)))
        .chain(INKS.map(|(name, color)| (name.to_string(), json!(ink(t, color)))))
        .collect();
    let mut tokens = json!({
        "id": t.id, "name": t.name, "mode": t.mode, "glass": t.glass(), "colors": colors,
        "ansi": ansi(t), "wallpaper": t.raw["wallpaper"], "icon_theme": apptheme::icon_theme(t),
        "portal_accent": apptheme::portal_accent(t),
    });
    if t.raw["icons"] == "accent" {
        tokens["icons"] = json!("accent");
    }
    if let Some(appearance) = t.raw.get("appearance").filter(|value| value.is_object()) {
        tokens["appearance"] = appearance.clone();
    }
    apptheme::render(&util::config_home(), t).map_err(|e| e.to_string())?;
    apptheme::render_icons(&util::data_home(), t).map_err(|e| format!("app icons: {e}"))?;
    put(&out.join("tokens.json"), &format!("{}\n", out::pretty(&tokens)))?;
    drop_old_dialogs(&util::config_home().join("gtk-3.0")).map_err(|e| format!("GTK dialogs: {e}"))?;
    install_gtk_import("gtk-4.0/gtk.css", "@import url(\"dmon-nautilus.css\");")?;
    install_gtk_import("gtk-4.0/gtk.css", "@import url(\"dmon-adwaita.css\");")?;
    link_gtk_colors().map_err(|e| format!("GTK colours: {e}"))?;
    coloured();
    // the cursor is cosmetic: never fail a theme switch on it
    if let Err(why) = cursor::build(t, &util::data_home().join("icons").join(CURSOR_THEME), CURSOR_THEME) {
        info(format!("cursor theme not rebuilt: {why}"));
    }
    Ok(written)
}

/// The dialog styles used to be imported by the user's gtk.css, which GTK reads
/// once per app: open windows kept the old theme. They are in the theme now.
fn drop_old_dialogs(dir: &Path) -> std::io::Result<()> {
    let sheet = dir.join("gtk.css");
    if let Ok(css) = std::fs::read_to_string(&sheet) {
        let kept: String = css.split_inclusive('\n').filter(|l| l.trim() != "@import url(\"dmon-dialogs.css\");").collect();
        if kept != css {
            write_changed(&sheet.canonicalize()?, &kept)?;
        }
    }
    match std::fs::remove_file(dir.join("dmon-dialogs.css")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn install_gtk_import(rel_path: &str, import_line: &str) -> Result<(), String> {
    let path = util::config_home().join(rel_path);
    let path = if path.is_symlink() {
        path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?
    } else {
        path
    };
    let css = match std::fs::read_to_string(&path) {
        Ok(css) => css,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !css.lines().any(|line| line.trim() == import_line) {
        // Keep the import above the existing rules and retain their precedence.
        put(&path, &format!("{import_line}\n{css}"))?;
    }
    Ok(())
}

/// The Codex logo is one flat colour: draw it in the theme's text colour.
fn codex_icon(t: &Theme) -> Result<(), String> {
    let Ok(master) = std::fs::read_to_string(util::data_home().join("ai-usage/icons/codex.svg")) else { return Ok(()) };
    let fill = Regex::new(r##"fill="#[0-9A-Fa-f]{6}""##).expect("static regex");
    let svg = fill.replace_all(&master, format!("fill=\"{}\"", t.color("fg")));
    put(&theme_out().join("codex.svg"), &svg)
}

/// The Dmon lion for the panel button: keep its silver/black artwork and tint
/// the lime border lines to match the active theme's accent colour.
fn panel_marks([mark, active]: &[PathBuf; 2], t: &Theme) -> Result<(), String> {
    let path = data().join("assets/brand/svg/dmon-mark-small.svg");
    let master = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let accent = t.color("accent");
    let tinted = Regex::new(r"(?i)#B7F907").expect("static regex").replace_all(&master, accent);
    put(mark, &tinted)?;
    put(active, &tinted)
}

/// The lime of the Gaming Hub artwork: like every app icon, it stays the same on every theme.
const GAMING_LIME: (u8, u8, u8) = (0xB8, 0xF5, 0x3D);

fn gaming_icon() {
    let source = data().join("assets/gaming/gamepad-master.png");
    if !source.is_file() {
        return;
    }
    let icons = util::data_home().join("icons/hicolor");
    match gamingicon::render(&source, &icons.join("256x256/apps/dmon-gaming.png"), GAMING_LIME) {
        Ok(true) if have("gtk-update-icon-cache") => {
            run(&["gtk-update-icon-cache", "-fqt", &icons.to_string_lossy()]);
        }
        Ok(_) => {}
        Err(why) => info(format!("Gaming Hub icon not rebuilt: {why}")),
    }
}

const CURSOR_THEME: &str = "Dmon";
const GNOME: &str = "org.gnome.desktop.interface";

/// Replace the value of `key=` lines in a GTK settings.ini.
fn ini_value(text: &str, key: &str, value: impl Fn(&str) -> String) -> String {
    let pattern = Regex::new(&format!("(?m)^({key}=)(.*)$")).expect("static regex");
    pattern.replace_all(text, |m: &Captures| format!("{}{}", &m[1], value(&m[2]))).into_owned()
}

fn gtk_settings() -> Vec<(PathBuf, String)> {
    ["gtk-3.0", "gtk-4.0"]
        .iter()
        .map(|version| util::config_home().join(version).join("settings.ini"))
        .filter_map(|path| Some((path.clone(), std::fs::read_to_string(path).ok()?)))
        .collect()
}

fn update(path: &Path, text: &str) {
    if let Err(e) = write_changed(path, text) {
        warn(format!("{}: {e}", path.display()));
    }
}

/// The size chosen in Dmon Tools, Accessibility.
fn cursor_size() -> String {
    let size = run(&["gsettings", "get", GNOME, "cursor-size"]).out.trim().to_string();
    if size.parse().is_ok_and(|s: u32| (16..=256).contains(&s)) { size } else { "24".into() }
}

/// Make sway and GTK use the (re)drawn cursor now; running apps keep the old
/// pointer until they restart.
fn apply_cursor() -> &'static str {
    if !util::data_home().join("icons").join(CURSOR_THEME).join("cursors/left_ptr").exists() {
        return "not built";
    }
    let size = cursor_size();
    if sway_running() {
        // sway keeps the loaded images while the theme name is unchanged, so
        // switch away first to make it re-read the freshly drawn files
        for name in ["Adwaita", CURSOR_THEME] {
            run(&["swaymsg", "seat", "*", "xcursor_theme", name, &size]);
        }
    }
    for (path, text) in gtk_settings() {
        update(&path, &ini_value(&text, "gtk-cursor-theme-name", |_| CURSOR_THEME.into()));
    }
    if have("gsettings") {
        run(&["gsettings", "set", GNOME, "cursor-theme", CURSOR_THEME]);
        run(&["gsettings", "set", GNOME, "cursor-size", &size]);
    }
    "reloaded"
}

fn firefox_profiles() -> Vec<PathBuf> {
    let roots = [util::home().join(".mozilla/firefox"), util::config_home().join("mozilla/firefox")];
    let folders = roots.iter().filter_map(|r| std::fs::read_dir(r).ok()).flatten().flatten().map(|e| e.path());
    folders.filter(|p| p.join("prefs.js").exists()).collect()
}

/// Dmon styling for Firefox itself (toolbar, tabs, URL bar, menus, about: pages
/// and the built-in new tab) in every profile.
fn firefox_styles(t: &Theme, extra: &[(&str, String)]) -> Result<(), String> {
    let profiles = firefox_profiles();
    if profiles.is_empty() {
        return Ok(());
    }
    for name in ["userChrome.css", "userContent.css"] {
        let source = format!("firefox-{name}");
        let css = render(&template(&source)?, t, extra).map_err(|why| format!("{source}: {why}"))?;
        for profile in &profiles {
            put(&profile.join("chrome").join(name), &css)?;
        }
    }
    Ok(())
}

/// Every directory holding a stylesheet that imports dmon-colors.css.
pub fn gtk_style_dirs() -> Vec<PathBuf> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&path, found);
            } else if path.extension().is_some_and(|e| e == "css")
                && std::fs::read(&path).is_ok_and(|css| String::from_utf8_lossy(&css).contains("dmon-colors.css"))
            {
                found.push(dir.to_path_buf());
            }
        }
    }
    let mut dirs = Vec::new();
    let cfg = util::config_home();
    for base in [cfg.join("sway/waybar"), cfg.join("wofi"), util::data_home().join("ai-usage")] {
        walk(&base, &mut dirs);
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

fn link_gtk_colors() -> std::io::Result<()> {
    let colors = theme_out().join("colors.css");
    for dir in gtk_style_dirs() {
        let link = dir.join("dmon-colors.css");
        if std::fs::read_link(&link).is_ok_and(|to| to == colors) {
            continue;
        }
        if link.symlink_metadata().is_ok() {
            std::fs::remove_file(&link)?;
        }
        symlink(&colors, &link)?;
    }
    Ok(())
}

// ---- the running session -------------------------------------------------

pub fn sway_running() -> bool {
    util::env_path("SWAYSOCK").is_some() && run(&["swaymsg", "-t", "get_version"]).ok
}

pub fn sway_config_errors() -> Vec<String> {
    let file = util::config_home().join("sway/config");
    let checked = run(&["sway", "--validate", "-c", &file.to_string_lossy()]);
    format!("{}{}", checked.out, checked.err).lines().filter(|l| l.contains("ERROR")).map(String::from).collect()
}

/// Reload everything that shows the theme. (component, result) in order.
pub fn reload_components(quiet: bool) -> Map<String, Value> {
    let mut results: Vec<(&str, &str)> = Vec::new();
    let sway = if !sway_running() {
        "not running"
    } else if !sway_config_errors().is_empty() {
        "config invalid - not reloaded"
    } else if run(&["swaymsg", "reload"]).ok {
        "reloaded"
    } else {
        "reload failed"
    };
    results.push(("sway", sway));
    let signal = |args: &[&str]| if run(&[&["pkill"], args].concat()).ok { "reloaded" } else { "not running" };
    // sway's exec_always restarts waybar on reload; sending SIGUSR2 right after
    // can hit the new process before its signal handler is ready and kill it.
    results.push(("waybar", if sway == "reloaded" { "restarted" } else { signal(&["-USR2", "-x", "waybar"]) }));
    if have("makoctl") {
        results.push(("mako", if run(&["makoctl", "reload"]).ok { "reloaded" } else { "not running" }));
    }
    results.push(("kitty", signal(&["-USR1", "-x", "kitty"])));
    results.push(("cursor", apply_cursor()));
    if !quiet {
        for (name, result) in &results {
            let text = format!("{name}: {result}");
            if matches!(*result, "reloaded" | "restarted") { ok(text) } else { info(text) }
        }
    }
    results.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
}

fn apply_live(t: &Theme) {
    if !sway_running() {
        return;
    }
    // Apply theme directives through IPC so theme switches do not run exec_always.
    let cfg = util::config_home();
    let mut files = vec!["sway/dmon-theme.conf"];
    if is_swayfx() {
        files.push("sway/dmon-theme-fx.conf");
    }
    let text: String =
        files.iter().map(|f| std::fs::read_to_string(cfg.join(f)).unwrap_or_default() + "\n").collect();
    let commands: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    if !run(&["swaymsg", &commands.join("; ")]).ok {
        warn("sway: some theme directives could not be applied");
    }
    let agent = cfg.join("sway/polkit-agent.sh");
    if agent.is_file() {
        run(&["swaymsg", &format!("exec {}", crate::gaming::shell_quoted(&agent.to_string_lossy()))]);
    }
    recolour_bar(&cfg.join("sway/waybar/style.css"));
    let uid = util::uid().to_string();
    run(&["makoctl", "reload"]);
    run(&["pkill", "-u", &uid, "-USR1", "-x", "kitty"]);
    run(&["pkill", "-u", &uid, "-USR2", "-x", "btop"]);
    apptheme::update_foot(t);
}

/// waybar reloads when its own stylesheet changes, but not when the colours that
/// it imports from another folder do. Write the first byte again: the content
/// stays the same, and the bar reads both files.
fn recolour_bar(style: &Path) {
    use std::io::{Read, Seek, Write};
    let nudge = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new().read(true).write(true).open(style)?;
        let mut first = [0];
        file.read_exact(&mut first)?;
        file.rewind()?;
        file.write_all(&first)
    };
    if style.is_file() && nudge().is_err() {
        warn("bar: keeps the old colours until the next sign-in");
    }
}

/// Redraw a theme-matched wallpaper in the new theme's colours.
fn retint_wallpaper(covered: bool) {
    if !sway_running() {
        return;
    }
    let command = dmon_run(&["wallpaper", "retheme", "--still"]);
    if run(&command[..command.len() - usize::from(!covered)]).ok {
        ok("wallpaper: matched to the theme");
    } else {
        warn("wallpaper: could not be redrawn");
    }
}

/// "solarized dark" in light mode -> "solarized light". None when nothing changes.
fn flipped_scheme(current: &str, mode: &str) -> Option<String> {
    let current = current.trim();
    let (family, shade) = current.rsplit_once(' ').unwrap_or(("", current));
    let low = shade.to_lowercase();
    if !matches!(low.as_str(), "light" | "dark") || low == mode {
        return None;
    }
    let new = match shade.starts_with(char::is_uppercase) {
        true => format!("{}{}", mode[..1].to_uppercase(), &mode[1..]),
        false => mode.to_string(),
    };
    Some(format!("{family} {new}").trim().to_string())
}

/// Antigravity CLI paints its own backgrounds: flip its scheme with the theme,
/// keeping the family the user chose.
pub fn match_cli_schemes(mode: &str, quiet: bool) {
    let path = util::home().join(".gemini/antigravity-cli/settings.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let Ok(mut settings) = serde_json::from_str::<Value>(&text) else { return };
    let Some(scheme) = settings["colorScheme"].as_str().and_then(|now| flipped_scheme(now, mode)) else { return };
    settings["colorScheme"] = json!(scheme);
    update(&path, &format!("{}\n", out::pretty(&settings)));
    if !quiet {
        ok(format!("antigravity: {scheme} (restart active agy sessions or run /theme to refresh in-place)"));
    }
}

/// Select the rendered desktop palette and make apps follow the desktop.
pub fn match_apps(t: &Theme, quiet: bool) {
    if !sway_running() {
        return;
    }
    let mode = &t.mode;
    let dark = !t.light();
    let icon_theme = apptheme::icon_theme(t);
    if have("gsettings") {
        run(&["gsettings", "set", GNOME, "color-scheme", &format!("prefer-{mode}")]);
        run(&["gsettings", "set", GNOME, "icon-theme", &icon_theme]);
        run(&["gsettings", "set", GNOME, "gtk-theme", &icon_theme]);
        if run(&["gsettings", "range", GNOME, "accent-color"]).ok {
            run(&["gsettings", "set", GNOME, "accent-color", apptheme::portal_accent(t)]);
        }
    }
    for (path, text) in gtk_settings() {
        let text = ini_value(&text, "gtk-application-prefer-dark-theme", |_| dark.to_string());
        let text = ini_value(&text, "gtk-theme-name", |_| icon_theme.clone());
        update(&path, &ini_value(&text, "gtk-icon-theme-name", |_| icon_theme.clone()));
    }
    if let Err(why) = apptheme::match_qt(&util::config_home(), &util::data_home(), t) {
        warn(format!("Qt appearance: {why}"));
    }
    apptheme::follow_system_in_browsers(&util::config_home());
    match_firefox();
    run(&["swaymsg", "[app_id=\"firefox\"] opacity 1"]);
    if !quiet {
        ok(format!("apps: {mode}"));
    }
}

const FIREFOX_MARK: &str = "// set by dmon";
const FIREFOX_FORCED: &str = "user_pref(\"ui.systemUsesDarkTheme\",";
const FIREFOX_PREFS: [(&str, &str); 8] = [
    ("layout.css.prefers-color-scheme.content-override", "2"),
    ("toolkit.legacyUserProfileCustomizations.stylesheets", "true"),
    ("widget.transparent-windows", "true"),
    ("browser.tabs.allow_transparent_browser", "true"),
    ("browser.newtabpage.activity-stream.feeds.section.topstories", "false"),
    ("browser.newtabpage.activity-stream.feeds.system.topstories", "false"),
    ("browser.newtabpage.activity-stream.showSponsored", "false"),
    ("browser.newtabpage.activity-stream.showSponsoredTopSites", "false"),
];

/// The user's own user.js lines, followed by Dmon's.
fn firefox_user_js(current: &str) -> String {
    let own = current.lines().filter(|l| !l.ends_with(FIREFOX_MARK) && !l.starts_with(FIREFOX_FORCED));
    let ours = FIREFOX_PREFS.iter().map(|(key, value)| format!("user_pref(\"{key}\", {value}); {FIREFOX_MARK}"));
    own.map(String::from).chain(ours).map(|l| l + "\n").collect()
}

/// Use the desktop's live light/dark signal for website appearance.
fn match_firefox() {
    let running = out::pgrep(&["-u", &util::uid().to_string(), "-x", "firefox"]);
    let profiles = firefox_profiles();
    for profile in &profiles {
        let path = profile.join("prefs.js");
        let prefs = std::fs::read_to_string(&path).unwrap_or_default();
        if prefs.lines().any(|l| l.starts_with(FIREFOX_FORCED)) {
            if running {
                warn("firefox: reset ui.systemUsesDarkTheme in about:config to follow the desktop live");
            } else {
                let kept = prefs.lines().filter(|l| !l.starts_with(FIREFOX_FORCED)).map(|l| format!("{l}\n"));
                update(&path, &kept.collect::<String>());
            }
        }
        let path = profile.join("user.js");
        match std::fs::read_to_string(&path) {
            Ok(text) => update(&path, &firefox_user_js(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => update(&path, &firefox_user_js("")),
            Err(e) => warn(format!("{}: {e}", path.display())),
        }
    }
    if running && !profiles.is_empty() {
        let installed = Path::new("/usr/lib/firefox/browser/extensions/dmon-newtab@dmon.local.xpi");
        if !crate::browser::same_extension(installed, &util::data_home().join("dmon/browser/dmon-newtab.xpi")) {
            warn("firefox: restart Firefox for toolbar theme (or install updated dmon-newtab.xpi via browser/install.sh for live switching)");
        }
    }
}

pub fn apply_motion(level: &str) -> String {
    if !sway_running() || !is_swayfx() {
        return "saved (applies to swayfx only)".into();
    }
    // written by `dmon-daemon power-mode`, which applies the level when power-saver ends
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_default();
    if runtime.join("graphite-saver").exists() {
        return "saved (animations stay off in power-saver)".into();
    }
    let ms = conf::MOTION.iter().find(|(name, _)| *name == level).map_or(0, |(_, ms)| *ms);
    if run(&["swaymsg", &format!("animation_duration_ms {ms}")]).ok {
        format!("swayfx animation_duration_ms {ms}")
    } else {
        "swayfx refused animation_duration_ms".into()
    }
}

pub fn apply_autolock() -> &'static str {
    if !sway_running() {
        return "saved (sway not running)";
    }
    let idle = util::config_home().join("sway/idle.sh");
    if !idle.is_file() {
        return "saved (idle.sh missing)";
    }
    run(&["pkill", "-x", "swayidle"]);
    out::detach(&mut Command::new(idle));
    "swayidle restarted"
}

// ---- dmon theme / reload / motion ----------------------------------------

pub fn active(cfg: &toml::Table) -> &str {
    conf::text(cfg, "appearance", "theme")
}

pub fn show_current(as_json: bool) -> i32 {
    let t = load(active(&conf::load()));
    if as_json {
        out::json(&json!({"id": t.id, "name": t.name, "mode": t.mode}));
    } else {
        line(format!("{} ({}, {})", t.name, t.id, t.mode));
    }
    0
}

pub fn list(as_json: bool) -> i32 {
    let cfg = conf::load();
    let now = active(&cfg);
    let themes: Vec<Theme> = ids().iter().map(|id| load(id)).collect();
    if as_json {
        let rows = themes.iter().map(|t| {
            json!({"id": t.id, "name": t.name, "mode": t.mode, "description": t.description(), "active": t.id == now})
        });
        out::json(&rows.collect());
        return 0;
    }
    for t in &themes {
        let mark = if t.id == now { paint(out::GREEN, "●") } else { " ".into() };
        let colors: String = ["bg0", "surface", "fg2", "fg", "accent"].iter().map(|c| swatch(t.color(c))).collect();
        line(format!(" {mark} {:<7} {colors}  {:<12} {}", t.id, t.name, paint("2", t.description())));
    }
    0
}

pub fn preview(name: Option<&str>) -> i32 {
    let cfg = conf::load();
    let t = load(name.unwrap_or(active(&cfg)));
    line(paint("1", &t.name));
    for (key, value) in &t.colors {
        line(format!("  {0}{0} {key:<13} {value}", swatch(value)));
    }
    line(format!("  ansi {}", ansi(&t).iter().map(|c| swatch(c)).collect::<String>()));
    0
}

/// The animation of a theme change (dmon-popups, sweep.rs): it holds a picture of
/// the old desktop on the screen, and uncovers the new one when this is dropped.
struct Sweep(std::process::Child);

impl Sweep {
    fn start() -> Option<Sweep> {
        use std::io::BufRead;
        use std::process::{Command, Stdio};
        if !sway_running() {
            return None;
        }
        let words = dmon_run(&["theme-sweep"]);
        let mut command = Command::new(&words[0]);
        command.args(&words[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // it goes on after this command has ended
        let mut child = out::own_session(&mut command).spawn().ok()?;
        let answer = child.stdout.take()?;
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = std::io::BufReader::new(answer).read_line(&mut line);
            let _ = tell.send(line == "ready\n");
        });
        // no picture (motion off, a turned display): the change goes on without
        if told.recv_timeout(std::time::Duration::from_millis(1500)).unwrap_or(false) {
            return Some(Sweep(child));
        }
        let _ = child.kill();
        None
    }
}

impl Drop for Sweep {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
    }
}

pub fn set(name: &str, dry: bool, no_reload: bool) -> i32 {
    let t = load(name);
    if dry {
        out::head(format!("dry run: theme → {}", t.name));
        render_all(&t.id, true);
        return 0;
    }
    let _lock = lock();
    let sweep = if no_reload { None } else { Sweep::start() };
    let covered = sweep.is_some();
    // everything one sees first; the cursors are drawn after it
    let coloured = || {
        choose(&t);
        if !no_reload {
            std::thread::scope(|work| {
                work.spawn(|| retint_wallpaper(covered));
                apply_live(&t);
                match_cli_schemes(&t.mode, false);
                match_apps(&t, false);
            });
        }
        drop(sweep);
    };
    let files = render_files(&t, false, coloured).unwrap_or_else(|why| fail(why, 1));
    if !no_reload && sway_running() {
        apply_cursor();
    }
    out::head(format!("theme → {}", t.name));
    ok(format!("rendered {} files + tokens.json", files.len()));
    0
}

fn choose(t: &Theme) {
    let _editing = conf::editing();
    let mut cfg = conf::load();
    conf::set(&mut cfg, "appearance", "theme", t.id.clone().into());
    conf::save(&cfg);
}

/// Two theme switches at once would mix their files: wait for the other one.
fn lock() -> std::fs::File {
    util::lock_within(&conf::conf_dir().join("theme.lock"), std::time::Duration::from_secs(60))
        .unwrap_or_else(|| fail("another theme switch is still running; try again", 1))
}

pub fn reload(as_json: bool) -> i32 {
    let cfg = conf::load();
    let problems = conf::problems(&cfg);
    if !problems.is_empty() {
        problems.iter().for_each(warn);
        return 1;
    }
    let t = load(active(&cfg));
    render_all(&t.id, false);
    let results = reload_components(as_json);
    match_cli_schemes(&t.mode, as_json);
    match_apps(&t, as_json);
    if as_json {
        out::json(&Value::Object(results));
    }
    0
}

pub fn motion(level: Option<&str>) -> i32 {
    let Some(level) = level else {
        line(conf::text(&conf::load(), "appearance", "motion"));
        return 0;
    };
    let editing = conf::editing();
    let mut cfg = conf::load();
    conf::set(&mut cfg, "appearance", "motion", level.into());
    conf::save(&cfg);
    drop(editing);
    ok(format!("motion → {level}: {}", apply_motion(level)));
    0
}

#[cfg(test)]
pub fn repo_theme(id: &str) -> Theme {
    read(&Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../branding/themes/{id}.json"))).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_is_nudged_without_changing_its_stylesheet() {
        let dir = tempfile::tempdir().unwrap();
        let style = dir.path().join("style.css");
        std::fs::write(&style, "@import url(\"x\");\n* { border: none; }\n").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().write(true).open(&style).unwrap().set_modified(old).unwrap();
        recolour_bar(&style);
        assert_eq!(std::fs::read_to_string(&style).unwrap(), "@import url(\"x\");\n* { border: none; }\n");
        assert!(std::fs::metadata(&style).unwrap().modified().unwrap() > old);
        recolour_bar(&dir.path().join("missing.css"));
        assert!(!dir.path().join("missing.css").exists());
    }

    #[test]
    fn fresh_installs_get_the_lion_and_existing_configs_stay() {
        let dir = tempfile::tempdir().unwrap();
        let (layout, config) = (dir.path().join("dmon.jsonc"), dir.path().join("config.jsonc"));
        std::fs::write(&layout, "{}").unwrap();
        fastfetch_default(&layout).unwrap();
        fastfetch_default(&layout).unwrap();
        assert_eq!(std::fs::read_link(&config).unwrap(), Path::new("dmon.jsonc"));
        std::fs::remove_file(&config).unwrap();
        std::fs::write(&config, "mine").unwrap();
        fastfetch_default(&layout).unwrap();
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "mine");
        std::fs::remove_file(&config).unwrap();
        std::fs::write(dir.path().join("config.json"), "mine").unwrap();
        fastfetch_default(&layout).unwrap();
        assert!(!config.exists());
    }

    #[test]
    fn templates_fill_colours_filters_and_extras() {
        let t = repo_theme("void");
        let extra = [("home", "/h".to_string())];
        let fill = |text: &str| render(text, &t, &extra);
        assert_eq!(fill("{{accent}} {{accent|bare}} {{accent|bare,80}} {{accent|rgb}} {{home}}").unwrap(),
                   "#B8F53D B8F53D B8F53D80 184, 245, 61 /h");
        assert_eq!(fill("{{ansi0}} {{ansi15}}").unwrap(), format!("{} {}", t.color("elevated"), t.color("fg")));
        assert!(fill("{{nope}}").unwrap_err().contains("'nope'"));
        assert_eq!(ansi(&t).len(), 16);
    }

    #[test]
    fn inks_and_quiet_terminal_text_are_readable_in_every_theme() {
        for file in stems(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../branding/themes"), "json") {
            let t = repo_theme(&file);
            for (name, color) in INKS {
                let ink = ink(&t, color);
                for base in ["bg1", "surface", "elevated"] {
                    for wash in [0.0, 0.10, 0.14, WASH] {
                        let paper = mix(t.color(base), t.color(color), wash);
                        let ratio = contrast(&ink, &paper);
                        assert!(ratio >= READABLE, "{file}: {name} on {wash} of {color} over {base} is {ratio:.2}:1");
                    }
                }
            }
            let quiet = contrast(&ansi(&t)[8], t.color("bg0"));
            assert!(quiet >= READABLE, "{file}: bright black is {quiet:.2}:1");
        }
        // a colour that can be read already stays as the theme has it
        assert_eq!(ink(&repo_theme("void"), "accent"), "#B8F53D");
    }

    #[test]
    fn nautilus_uses_each_themes_foreground_and_surfaces() {
        let template = include_str!("../../../branding/templates/gtk-nautilus.css");
        for id in ["mono", "frost"] {
            let theme = repo_theme(id);
            let css = render(template, &theme, &extras(&theme)).unwrap();
            assert!(css.contains(&format!("--window-fg-color: {};", theme.color("fg"))));
            assert!(css.contains(&format!("--sidebar-bg-color: {};", theme.color("bg1"))));
            assert!(css.contains(&format!("--popover-bg-color: {};", theme.color("surface"))));
            assert!(css.contains(&format!("--active-toggle-bg-color: {};", theme.color("elevated"))));
        }
    }

    #[test]
    fn schemes_flip_and_keep_their_family() {
        assert_eq!(flipped_scheme("solarized dark", "light").as_deref(), Some("solarized light"));
        assert_eq!(flipped_scheme("Dark", "light").as_deref(), Some("Light"));
        assert_eq!(flipped_scheme("solarized dark", "dark"), None);
        assert_eq!(flipped_scheme("monokai", "dark"), None);
    }

    #[test]
    fn gtk_settings_keep_other_lines() {
        let ini = "[Settings]\ngtk-theme-name=Adwaita\nother=1\n";
        assert_eq!(ini_value(ini, "gtk-theme-name", |_| "Dmon-mono".into()),
                   "[Settings]\ngtk-theme-name=Dmon-mono\nother=1\n");
    }

    #[test]
    fn firefox_keeps_the_users_own_lines() {
        let once = firefox_user_js("user_pref(\"mine\", 1);\nuser_pref(\"ui.systemUsesDarkTheme\", 1);\n");
        assert!(once.starts_with("user_pref(\"mine\", 1);\n") && !once.contains("systemUsesDarkTheme"));
        assert_eq!(firefox_user_js(&once), once);
    }
}

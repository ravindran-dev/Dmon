//! Design tokens of the active Dmon theme.
use crate::{host, util};
use gtk::prelude::*;
use regex::{Captures, Regex};
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub fn void() -> BTreeMap<String, String> {
    [
        ("bg0", "#090B0E"), ("bg1", "#101419"), ("surface", "#181D24"), ("elevated", "#222831"),
        ("border", "#2A323C"), ("faint", "#46505C"), ("fg", "#F4F6F8"), ("fg2", "#A4ADB8"),
        ("fg3", "#9AA1AA"), ("accent", "#B8F53D"), ("accent_hover", "#CCFF65"), ("on_accent", "#0B1003"),
        ("success", "#48D597"), ("warning", "#F5C451"), ("error", "#F87171"), ("info", "#79AAFF"),
        ("magenta", "#C49BFF"), ("cyan", "#5FD7E6"), ("overlay", "#FFFFFF"), ("shadow", "#000000"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

pub fn tokens_path() -> std::path::PathBuf {
    util::config_home().join("dmon/theme/tokens.json")
}

/// The active theme's colours, falling back to Dmon Void.
pub fn tokens() -> BTreeMap<String, String> {
    let mut colors = void();
    let data = std::fs::read_to_string(tokens_path())
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    if let Some(map) = data.as_ref().and_then(|d| d["colors"].as_object()) {
        for (k, v) in map {
            if let Some(v) = v.as_str() {
                colors.insert(k.clone(), v.to_string());
            }
        }
    }
    if let Some(data) = &data {
        light_icons(&mut colors, data);
    }
    colors
}

/// A theme with `"icons": "accent"` draws its icons in the accent.
pub fn light_icons(colors: &mut BTreeMap<String, String>, theme: &serde_json::Value) {
    if theme["icons"] == "accent" {
        let accent = colors["accent"].clone();
        colors.insert("icon_main".into(), accent.clone());
        colors.insert("icon_quiet".into(), accent);
    }
}

/// A colour by name. Icons follow the text of the same palette unless the theme lights
/// them, and an ink is its plain colour where the palette has none.
pub fn color<'a>(colors: &'a BTreeMap<String, String>, name: &str) -> Option<&'a String> {
    colors.get(name).or_else(|| match name {
        "icon_main" => colors.get("fg"),
        "icon_quiet" => colors.get("fg2"),
        _ => colors.get(name.strip_suffix("_ink")?),
    })
}

pub fn rgb(colors: &BTreeMap<String, String>, name: &str) -> (f64, f64, f64) {
    let hex = colors.get(name).map_or("#808080", String::as_str).trim_start_matches('#');
    let part = |i| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(128) as f64 / 255.0;
    (part(0), part(2), part(4))
}

/// A stylesheet written against the palette itself instead of popup.css.
pub fn css(name: &str, extra: &str, colors: &BTreeMap<String, String>) -> String {
    let sheet = std::fs::read_to_string(host::popup_dir(name).join("styles.css")).unwrap_or_default();
    let sheet = extra.to_owned() + &sheet.replace("@import url(\"dmon-colors.css\");\n", "");
    resolve_colors(&sheet, colors)
}

pub(crate) fn resolve_colors(sheet: &str, colors: &BTreeMap<String, String>) -> String {
    // GTK's user stylesheet can keep an earlier palette loaded in the warm
    // popup host. Resolve these names here so it cannot override the colors.
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@([\w-]+)").unwrap());
    TOKEN.replace_all(sheet, |matched: &Captures<'_>| {
        color(colors, &matched[1]).map(String::as_str).unwrap_or(&matched[0]).to_owned()
    }).into_owned()
}

pub fn install_sheet(name: &str, extra: &str, colors: &BTreeMap<String, String>) {
    let provider = gtk::CssProvider::new();
    if let Err(e) = provider.load_from_data(css(name, extra, colors).as_bytes()) {
        eprintln!("{name} styles failed to load: {e}");
    }
    host::install_css(provider);
}

pub fn rounded_rect(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}

/// Stroke the current path with the accent-to-violet edge of Dmon's cards.
pub fn stroke_edge(cr: &gtk::cairo::Context, colors: &BTreeMap<String, String>, (w, h): (f64, f64), alphas: [f64; 3]) {
    let edge = gtk::cairo::LinearGradient::new(0.0, 0.0, w, h);
    for ((stop, name), alpha) in [(0.0, "accent"), (0.5, "border"), (1.0, "magenta")].into_iter().zip(alphas) {
        let (red, green, blue) = rgb(colors, name);
        edge.add_color_stop_rgba(stop, red, green, blue, alpha);
    }
    let _ = cr.set_source(&edge);
    cr.set_line_width(1.5);
    let _ = cr.stroke();
}

/// The 24 px rounded card behind the launcher and the clipboard.
pub fn draw_card(colors: &BTreeMap<String, String>, alpha: f64, widget: &gtk::Box, cr: &gtk::cairo::Context) {
    let (w, h) = (widget.allocated_width() as f64, widget.allocated_height() as f64);
    rounded_rect(cr, 1.0, 1.0, w - 2.0, h - 2.0, 23.0);
    let (red, green, blue) = rgb(colors, "bg0");
    cr.set_source_rgba(red, green, blue, alpha);
    let _ = cr.fill_preserve();
    stroke_edge(cr, colors, (w, h), [0.8, 0.9, 0.65]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn active_colors_are_independent_of_gtk_named_colors() {
        let frost = BTreeMap::from([("fg".into(), "#141414".into()), ("fg2".into(), "#2E2E2E".into())]);
        assert_eq!(resolve_colors("@define-color local @fg; label { color: mix(@fg2, @local, 0.5); }", &frost),
                   "@define-color local #141414; label { color: mix(#2E2E2E, @local, 0.5); }");
    }

    #[test]
    fn icons_follow_the_palette_they_are_drawn_with() {
        // The Hub kept Void's pale icons on a light theme.
        let mut frost = BTreeMap::from([("fg", "#141414"), ("fg2", "#2E2E2E"), ("accent", "#1A1A1A")].map(|(k, v)| (k.into(), v.into())));
        assert_eq!(color(&frost, "icon_quiet").unwrap(), "#2E2E2E");
        assert!(!void().contains_key("icon_quiet") && !void().contains_key("icon_main"));
        assert_eq!(color(&frost, "accent_ink").unwrap(), "#1A1A1A");
        assert!(color(&frost, "nope").is_none() && color(&frost, "nope_ink").is_none());
        light_icons(&mut frost, &serde_json::json!({"icons": "accent"}));
        assert_eq!(color(&frost, "icon_main").unwrap(), "#1A1A1A");
    }

    fn sheets(dir: &Path, found: &mut Vec<PathBuf>) {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if path.is_dir() && !path.ends_with("target") {
                sheets(&path, found);
            } else if path.extension().is_some_and(|e| e == "css") {
                found.push(path);
            }
        }
    }

    #[test]
    fn gtk_accepts_every_stylesheet() {
        // SAFETY: parsing CSS needs no display, and GTK is used by this test only.
        unsafe { gtk::set_initialized() };
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let definitions: String = void().iter().map(|(k, v)| format!("@define-color {k} {v};\n@define-color {k}_ink {v};\n")).collect();
        let mut found = Vec::new();
        for dir in ["waybar", "ai-usage"] {
            sheets(&repo.join(dir), &mut found);
        }
        let mut checked = 0;
        for path in found {
            let css = std::fs::read_to_string(&path).unwrap();
            let Some(import) = css.lines().find(|l| l.starts_with("@import") && l.contains("colors.css")) else { continue };
            let provider = gtk::CssProvider::new();
            let name = path.display().to_string();
            provider.connect_parsing_error(move |_, _, e| panic!("{name}: {e}"));
            let result = provider.load_from_data((definitions.clone() + &css.replace(import, "")).as_bytes());
            assert!(result.is_ok(), "{}: {result:?}", path.display());
            checked += 1;
        }
        assert!(checked >= 8, "only {checked} stylesheets found");

        let widgets_css = resolve_colors(include_str!("desktop-widgets.css"), &void());
        let widgets_provider = gtk::CssProvider::new();
        widgets_provider.connect_parsing_error(|_, _, e| panic!("desktop-widgets.css: {e}"));
        assert!(widgets_provider.load_from_data(widgets_css.as_bytes()).is_ok());
    }
}

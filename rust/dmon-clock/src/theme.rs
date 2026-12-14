use crate::clock;
use gtk::{gdk, glib, prelude::*};
use serde_json::Value;
use std::cell::RefCell;
use std::fs;
use std::time::Duration;

pub fn install() {
    let provider = gtk::CssProvider::new();
    let screen = gdk::Screen::default().expect("display available");
    gtk::StyleContext::add_provider_for_screen(
        &screen,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let path = clock::config_home().join("dmon/theme/tokens.json");
    let base: Value = serde_json::from_str(include_str!("../../../branding/themes/void.json"))
        .expect("Dmon base theme");
    let previous = RefCell::new(None);
    let apply = move || {
        let current = fs::read_to_string(&path).unwrap_or_default();
        let motion =
            fs::read_to_string(clock::config_home().join("dmon/config.toml")).unwrap_or_default();
        if previous.borrow().as_ref() == Some(&(current.clone(), motion.clone())) {
            return;
        }
        let tokens = serde_json::from_str::<Value>(&current).unwrap_or_default();
        let mut css = String::new();
        for (name, fallback) in base["colors"].as_object().unwrap() {
            let color = tokens["colors"][name]
                .as_str()
                .filter(|hex| {
                    hex.len() == 7
                        && hex.starts_with('#')
                        && hex[1..].bytes().all(|c| c.is_ascii_hexdigit())
                })
                .unwrap_or_else(|| fallback.as_str().unwrap());
            css.push_str(&format!("@define-color dmon_{name} {color};\n"));
        }
        for (name, key) in [
            ("secondary_accent", "cyan"),
            ("clock_face", "surface"),
            ("clock_hands", "fg"),
            ("clock_markers", "fg2"),
            ("selection", "accent"),
        ] {
            if let Some(c) = tokens["colors"][name].as_str().filter(|v| {
                v.len() == 7 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit())
            }) {
                css.push_str(&format!("@define-color dmon_{name} {c};\n"));
            } else {
                css.push_str(&format!("@define-color dmon_{name} @dmon_{key};\n"));
            }
        }
        let appearance = &tokens["appearance"];
        let radius = appearance["corner_radius"]
            .as_f64()
            .unwrap_or(14.)
            .clamp(0., 40.);
        let glass = tokens["glass"].as_f64().unwrap_or(1.).clamp(0.5, 1.);
        let reduced = appearance["reduced_motion"].as_bool().unwrap_or(false)
            || motion.lines().any(|l| {
                matches!(
                    l.replace(' ', "").as_str(),
                    "motion=\"reduced\"" | "motion=\"off\""
                )
            });
        let speed = appearance["animation_speed"]
            .as_f64()
            .unwrap_or(1.)
            .clamp(0., 4.);
        if let Some(g) = gtk::Settings::default() {
            g.set_gtk_application_prefer_dark_theme(tokens["mode"].as_str() == Some("dark"));
            g.set_gtk_enable_animations(!reduced && speed > 0.);
        }
        css.push_str(include_str!("style.css"));
        css.push_str(&format!(".dmon-clock .clock-card {{border-radius:{radius}px;background-color:alpha(@dmon_surface,{glass});box-shadow:0 2px 6px alpha(@dmon_shadow,0.08);}} .dmon-clock button {{transition-duration:{}ms;}}",if reduced{0.}else{100.*speed}));
        if let Some(font) = appearance["font_family"].as_str() {
            let family = font
                .trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ')
                .replace(['"', ';', '{', '}'], "");
            css.push_str(&format!(".dmon-clock {{font-family:\"{family}\";}}"));
        }

        if let Err(error) = provider.load_from_data(css.as_bytes()) {
            eprintln!("Dmon Clock theme: {error}");
        }
        previous.replace(Some((current, motion)));
    };
    apply();
    glib::timeout_add_local(Duration::from_secs(2), move || {
        apply();
        glib::ControlFlow::Continue
    });
}

//! The design system's files: theme colours, stylesheets, brand and boot artwork.
mod common;
use common::{files, read, repo, themes};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

fn colors(id: &str) -> Map<String, Value> {
    let theme: Value = serde_json::from_str(&read(repo().join(format!("branding/themes/{id}.json")))).unwrap();
    theme["colors"].as_object().unwrap().clone()
}

/// WCAG relative luminance.
fn luminance(hex: &str) -> f64 {
    let part = |i: usize| {
        let x = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
}

fn contrast(c: &Map<String, Value>, ink: &str, paper: &str) -> f64 {
    let [a, b] = [ink, paper].map(|k| luminance(c[k].as_str().unwrap()) + 0.05);
    a.max(b) / a.min(b)
}

#[test]
fn official_themes_are_complete() {
    assert_eq!(themes(), ["amoled", "aurora", "carbon", "clay", "cyberpunk", "dune", "dusk", "ember", "frost", "minimal", "mono", "void"]);
    let wanted: BTreeSet<&str> = "bg0 bg1 surface elevated border faint fg fg2 fg3 accent accent_hover on_accent success \
        warning error info magenta cyan overlay shadow".split_whitespace().collect();
    let hex = Regex::new("^#[0-9A-Fa-f]{6}$").unwrap();
    for id in themes() {
        let c = colors(&id);
        assert_eq!(c.keys().map(String::as_str).collect::<BTreeSet<_>>(), wanted, "{id}");
        assert!(c.values().all(|v| hex.is_match(v.as_str().unwrap())), "{id}");
    }
}

#[test]
fn text_is_readable_in_every_theme() {
    for id in themes() {
        let c = colors(&id);
        for ink in ["fg", "fg2", "fg3", "accent", "success", "warning", "error", "info", "magenta", "cyan"] {
            for paper in ["bg0", "bg1", "surface", "elevated"] {
                let ratio = contrast(&c, ink, paper);
                assert!(ratio >= 4.5, "{id}: {ink} on {paper} is {ratio:.2}:1");
            }
        }
        for paper in ["accent", "accent_hover"] {
            let ratio = contrast(&c, "on_accent", paper);
            assert!(ratio >= 4.5, "{id}: on_accent on {paper} is {ratio:.2}:1");
        }
    }
}

#[test]
fn void_matches_the_brand() {
    let c = colors("void");
    for (key, value) in [("bg0", "#090B0E"), ("bg1", "#101419"), ("surface", "#181D24"), ("elevated", "#222831"),
                         ("accent", "#B8F53D"), ("accent_hover", "#CCFF65"), ("fg", "#F4F6F8"), ("fg2", "#A4ADB8"),
                         ("fg3", "#9AA1AA"), ("border", "#2A323C"), ("success", "#48D597"), ("warning", "#F5C451"),
                         ("error", "#F87171"), ("info", "#79AAFF")] {
        assert_eq!(c[key].as_str().unwrap().to_uppercase(), value, "{key}");
    }
}

#[test]
fn stylesheets_take_their_colours_from_the_theme() {
    // Claude provider brand colours (ai-usage)
    let allowed = ["d98a5f", "c4673c", "a4481c", "f0a27a", "f2bb9c"];
    let hex = Regex::new(r"#([0-9a-fA-F]{6})\b").unwrap();
    for dir in ["waybar", "wofi", "applications", "ai-usage", "sway", "assets", "rust/dmon-popups/assets", "rust/dmon-popups/src"] {
        for sheet in files(&repo().join(dir)).into_iter().filter(|p| p.extension().is_some_and(|e| e == "css")) {
            let css = read(&sheet);
            // the desktop widgets get the palette from dmon-popups instead of an import
            if css.contains("colors.css") || sheet.starts_with(repo().join("rust/dmon-popups/src")) {
                for m in hex.captures_iter(&css) {
                    assert!(allowed.contains(&m[1].to_lowercase().as_str()), "{}: #{}", sheet.display(), &m[1]);
                }
            }
        }
    }
    // wofi loads CSS from memory: a relative @import resolves against the
    // working directory and silently drops every colour
    for sheet in ["wofi/style.css", "applications/wofi/style.css", "waybar/network-popup.css"] {
        let css = read(repo().join(sheet));
        assert!(css.contains("@import url(\"file:///") && !css.contains("@import url(\"dmon-colors.css\")"), "{sheet}");
    }
}

/// Every rule of a stylesheet: (selectors, declarations).
fn rules(css: &str) -> Vec<(String, String)> {
    let css = Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(css, "").into_owned();
    let rule = Regex::new(r"([^{};]+)\{([^{}]*)\}").unwrap();
    rule.captures_iter(&css).map(|m| (m[1].split_whitespace().collect::<Vec<_>>().join(" "), m[2].to_string())).collect()
}

#[test]
fn text_on_a_wash_of_its_own_colour_uses_the_ink() {
    let ink = Regex::new(r"(?:^|[;\s])color:\s*@(accent|success|warning|error)\s*(?:;|$)").unwrap();
    let mut checked = 0;
    for dir in ["waybar", "ai-usage", "assets", "rust/dmon-popups/assets", "rust/dmon-popups/src"] {
        for sheet in files(&repo().join(dir)).into_iter().filter(|p| p.extension().is_some_and(|e| e == "css")) {
            for (selector, body) in rules(&read(&sheet)) {
                checked += 1;
                let Some(color) = ink.captures(&body) else { continue };
                let wash = Regex::new(&format!(r"background[a-z-]*:[^;]*alpha\(@{}\b", &color[1])).unwrap();
                assert!(!wash.is_match(&body), "{}: {selector}: use @{}_ink", sheet.display(), &color[1]);
            }
        }
    }
    assert!(checked > 500, "{checked}");
}

#[test]
fn filled_buttons_set_the_colour_of_their_label() {
    // ".hub label" and ".gaming-window label" beat a colour inherited from the button
    for (sheet, filled) in [("waybar/hub-popup/styles.css", ["button.primary", "button.acct-pill.busy"].as_slice()),
                            ("assets/gaming/dashboard.css", ["button.primary"].as_slice())] {
        let rules = rules(&read(repo().join(sheet)));
        for button in filled {
            let label = format!("{button} label");
            assert!(rules.iter().any(|(s, body)| s.contains(&label) && body.contains("color: @on_accent")), "{sheet}: {label}");
        }
    }
    // a switch that is on: the knob must stand out from the accent
    for sheet in ["ai-usage/popup/styles.css", "assets/gaming/dashboard.css"] {
        let rules = rules(&read(repo().join(sheet)));
        assert!(rules.iter().any(|(s, body)| s.ends_with("switch:checked slider") && body.contains("@on_accent")), "{sheet}");
    }
}

#[test]
fn panel_icons_follow_the_theme_and_keep_their_spacing() {
    let config = read(repo().join("waybar/config"));
    assert!(!config.contains("#cfcfd2"));
    // every icon span carries its own gap: "<glyph> </span>", never "</span> "
    assert!(!Regex::new("Nerd Font' fgalpha='78%'>[^<]*[^ ]</span> ").unwrap().is_match(&config));
}

#[test]
fn wifi_button_stays_on_the_bar_when_wifi_is_off() {
    // waybar falls back to "{ifname}", which is empty then, and hides the module
    let config = read(repo().join("waybar/config"));
    for state in ["wifi", "ethernet", "disconnected", "disabled"] {
        assert!(Regex::new(&format!("\"format-{state}\": \"[^\"]+\"")).unwrap().is_match(&config), "{state}");
    }
}

#[test]
fn boot_splash_has_its_images_and_shows_no_invented_progress() {
    let theme = repo().join("boot/plymouth/dmon");
    let script = read(theme.join("dmon.script"));
    let code = Regex::new("#.*").unwrap().replace_all(&script, "").into_owned();
    assert!(!code.contains('@'));
    let images: Vec<String> =
        files(&theme).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    for prefix in ["reveal", "sweep", "lines", "tile"] {
        assert!(images.iter().any(|n| n.starts_with(prefix) && n.ends_with(".png")), "{prefix}");
    }
    for m in Regex::new(r#"img\("([a-z0-9-]+)"\)"#).unwrap().captures_iter(&script) {
        for name in [format!("{}.png", &m[1]), format!("x2-{}.png", &m[1])] {
            assert!(images.contains(&name), "{name}");
        }
    }
    assert!(!script.contains("SetBootProgressFunction"));
    assert!(!Regex::new(r#"%\s*"|percent"#).unwrap().is_match(&code));
}

#[test]
fn fast_boot_keeps_a_rescue_image() {
    let script = read(repo().join("boot/install-boot-splash.sh"));
    // the working image is copied and its GRUB entry written before the rebuild
    let copied = script.find("do_ install -Dm644 \"$src\" \"$rescue_uki\"").unwrap();
    assert!(copied < script.rfind("rebuild_initramfs\nif ((fast").unwrap());
    assert!(script.contains("restored the previous image"));
    assert!(std::fs::read(repo().join("boot/plymouth/dmon/dmon-stub.bmp")).unwrap().starts_with(b"BM"));
    assert!(read(repo().join("boot/plymouth/dmon/dmon.script")).contains("\nstub = 0;"));
}

#[test]
fn brand_artwork_is_complete() {
    let brand = repo().join("assets/brand");
    for name in ["dmon-mark", "dmon-mark-light", "dmon-mark-white", "dmon-mark-black", "dmon-mark-accent", "dmon-symbolic",
                 "dmon-app-icon", "dmon-lockup-horizontal", "dmon-lockup-vertical", "dmon-wordmark", "dmon-awakening", "favicon"] {
        assert!(brand.join(format!("svg/{name}.svg")).exists(), "{name}");
    }
    for size in [16, 24, 32, 48, 64, 128, 256, 512, 1024] {
        assert!(brand.join(format!("png/app-icon/dmon-{size}.png")).exists(), "{size}");
    }
    let symbolic = read(brand.join("svg/dmon-symbolic.svg"));
    let paints = Regex::new("(?:fill|stroke)=\"([^\"]+)\"").unwrap();
    let used: BTreeSet<&str> = paints.captures_iter(&symbolic).map(|m| m.get(1).unwrap().as_str()).filter(|p| *p != "none").collect();
    assert_eq!(used, ["currentColor"].into());
}

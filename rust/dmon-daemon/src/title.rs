//! Waybar window title with a smooth activity loader.
use crate::{sway, util};
use gio::prelude::*;
use serde_json::{Value, json};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MAX_LEN: usize = 26;
const FPS: f64 = 14.0;
const SAVER_FPS: f64 = 7.0;
const SPINNER_STALE_AFTER: f64 = 8.0;
const SPINNER: &str = "◐◑◒◓◴◵◶◷✢✳✶✻✽·⋅∙●○◌◍◎⣾⣽⣻⢿⡿⣟⣯⣷⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏|/-\\";
const DEFAULT_ICON: &str = "\u{F05AF}";

/// Verified against JetBrainsMono Nerd Font; matched by normalized app_id/class.
const ICON_RULES: &[(&[&str], &str)] = &[
    (&["firefox", "firefox-esr", "firefoxdeveloperedition", "firefox-developer-edition", "nightly"], "\u{F0239}"),
    (&["google-chrome", "chromium", "chromium-browser", "chrome", "ungoogled-chromium"], "\u{F02AF}"),
    (&["brave", "brave-browser", "zen", "zen-browser", "zen-alpha", "librewolf", "waterfox", "vivaldi",
       "vivaldi-stable", "opera", "microsoft-edge", "edge", "epiphany", "falkon", "qutebrowser", "tor-browser"], "\u{F059F}"),
    (&["kitty", "foot", "footclient", "alacritty", "wezterm", "ghostty", "konsole", "gnome-terminal",
       "xfce4-terminal", "terminator", "tilix", "st", "urxvt", "rio"], "\u{F018D}"),
    (&["neovim", "nvim", "neovide", "goneovim"], "\u{E6AE}"),
    (&["vim", "gvim"], "\u{E62B}"),
    (&["code", "code-oss", "vscodium", "codium", "code-url-handler", "cursor", "windsurf", "zed",
       "sublime_text", "gedit", "kate", "mousepad", "helix"], "\u{F0A1E}"),
    (&["antigravity", "claude", "claude-desktop", "chatgpt", "ollama"], "\u{F06A9}"),
    (&["thunar", "nautilus", "dolphin", "nemo", "pcmanfm", "pcmanfm-qt", "ranger", "yazi", "arkfm"], "\u{F024B}"),
    (&["discord", "vesktop", "webcord", "armcord", "legcord"], "\u{F066F}"),
    (&["slack"], "\u{F04B1}"),
    (&["telegram", "telegram-desktop", "telegramdesktop", "ayugram"], "\u{F2C6}"),
    (&["thunderbird", "betterbird", "geary", "evolution"], "\u{F01EE}"),
    (&["spotify"], "\u{F04C7}"),
    (&["hertix", "rhythmbox", "amberol", "elisa", "audacious", "clementine", "lollypop", "cmus"], "\u{F075A}"),
    (&["vlc"], "\u{F057C}"),
    (&["mpv", "celluloid", "totem", "haruna", "obs", "obs-studio"], "\u{F0567}"),
    (&["imv", "feh", "loupe", "eog", "gwenview", "ristretto", "swappy", "gimp", "inkscape", "krita"], "\u{F02E9}"),
    (&["zathura", "evince", "okular", "papers", "mupdf"], "\u{F0226}"),
    (&["steam", "heroic", "lutris", "prismlauncher"], "\u{F04D3}"),
    (&["pavucontrol", "easyeffects", "blueman-manager", "nm-connection-editor", "gnome-control-center",
       "nwg-look", "qt6ct", "qt5ct", "dmon"], "\u{F0493}"),
];

fn normalize_app(raw: &str) -> String {
    let mut token = raw.trim().to_lowercase();
    if let Some(stripped) = token.strip_suffix(".desktop") {
        token = stripped.to_string();
    }
    if token.matches('.').count() >= 2 {
        let last = token
            .split('.')
            .filter(|p| !p.is_empty() && !["org", "com", "net", "io", "app", "desktop"].contains(p))
            .next_back();
        if let Some(last) = last {
            return last.to_string();
        }
    }
    token
}

fn substring_icon(haystack: &str) -> Option<&'static str> {
    for (names, icon) in ICON_RULES {
        let mut sorted: Vec<&str> = names.to_vec();
        sorted.sort_by_key(|n| std::cmp::Reverse(n.len()));
        if sorted.iter().any(|n| n.len() >= 3 && haystack.contains(n)) {
            return Some(icon);
        }
    }
    None
}

fn window_icon(app_id: &str, title: &str) -> &'static str {
    let raw = app_id.trim().to_lowercase();
    let norm = normalize_app(app_id);
    let candidates = [norm.as_str(), raw.as_str()];
    for c in candidates {
        if let Some((_, icon)) = ICON_RULES.iter().find(|(names, _)| names.contains(&c)) {
            return icon;
        }
    }
    for c in candidates {
        if let Some(icon) = substring_icon(c).filter(|_| !c.is_empty()) {
            return icon;
        }
    }
    // Fallback to the title only when sway did not expose an app_id/class.
    if raw.is_empty() && !title.is_empty() {
        if let Some(icon) = substring_icon(&title.to_lowercase()) {
            return icon;
        }
    }
    DEFAULT_ICON
}

fn con_app_id(con: &Value) -> String {
    let wp = &con["window_properties"];
    [&con["app_id"], &wp["class"], &wp["instance"]]
        .iter()
        .filter_map(|v| v.as_str())
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Match native app IDs first and XWayland's StartupWMClass second.
fn desktop_icon(app_id: &str) -> Option<String> {
    if app_id.is_empty() {
        return None;
    }
    let app = gio::DesktopAppInfo::new(&format!("{}.desktop", app_id.trim_end_matches(".desktop")))
        .or_else(|| {
            gio::AppInfo::all().into_iter().filter_map(|app| app.downcast::<gio::DesktopAppInfo>().ok()).find(|app| {
                app.startup_wm_class().is_some_and(|class| class.eq_ignore_ascii_case(app_id))
                    || app.id().is_some_and(|id| id.trim_end_matches(".desktop").eq_ignore_ascii_case(app_id))
            })
        })?;
    let icon = app.icon()?;
    let name = if let Some(file) = icon.downcast_ref::<gio::FileIcon>() {
        let path = file.file().path()?;
        if !path.is_file() {
            return None;
        }
        path.to_str()?.to_owned()
    } else {
        icon.downcast_ref::<gio::ThemedIcon>()?.names().first()?.to_string()
    };
    (!name.is_empty() && !name.contains(['<', '>', '&', '\r', '\n', '\\'])).then_some(name)
}

/// (true, rest) if the title starts with a spinner frame, else (false, title).
fn split_spinner(title: &str) -> (bool, &str) {
    let t = title.trim_start();
    let mut chars = t.char_indices();
    if let (Some((_, first)), Some((i, ' '))) = (chars.next(), chars.next()) {
        if SPINNER.contains(first) || ('\u{2800}'..='\u{28FF}').contains(&first) {
            return (true, &t[i + 1..]);
        }
    }
    (false, title)
}

/// 28 moon-phase frames, U+E3C8..U+E3E3: a seamless loop with a fixed advance.
fn loader(phase: f64) -> String {
    const FRAMES: u32 = 28;
    let i = (phase * FRAMES as f64) as u32 % FRAMES;
    let glyph = char::from_u32(0xE3C8 + i).expect("private use area");
    format!("<span font_family='JetBrainsMono Nerd Font' size='11264'>{glyph}</span>")
}

fn render(rest: &str, app_id: &str, icon: Option<&str>, phase: Option<f64>) -> Value {
    if rest.is_empty() && phase.is_none() {
        return json!({
            "text": "<span font_family='JetBrainsMono Nerd Font'>\u{F009A}</span>",
            "class": "empty",
            "tooltip": "Notifications &amp; Active Window",
        });
    }
    let text = util::html_escape(&util::clip(rest, MAX_LEN)).replace('\\', "&#92;");
    let class = match (phase, icon) {
        (Some(_), _) => "busy",
        (None, Some(_)) => "app-icon",
        (None, None) => "idle",
    };
    let text = match (phase, icon) {
        (Some(p), _) => format!("{}  {text}", loader(p)),
        (None, Some(icon)) => {
            // Waybar's AIconLabel reads an icon name or path from this prefix.
            format!(r"\0icon\1f{icon}\n{text}")
        }
        (None, None) => format!("<span font_family='JetBrainsMono Nerd Font'>{} </span>{text}", window_icon(app_id, rest)),
    };
    json!({"text": text, "class": class, "tooltip": util::html_escape(rest)})
}

/// (text, animation phase, how long to wait before redrawing)
fn spinner_frame(title: &str, updated: f64, now: f64, saver: bool) -> (&str, Option<f64>, f64) {
    let (busy, rest) = split_spinner(title);
    let fps = if saver { SAVER_FPS } else { FPS };
    if busy && now - updated < SPINNER_STALE_AFTER {
        let frame = (now * fps) as u64 % (2.0 * fps) as u64;
        return (rest, Some(frame as f64 / (2.0 * fps)), 1.0 / fps);
    }
    (rest, None, 5.0)
}

type Window = (String, String);

fn focused_window() -> Option<Window> {
    let tree = sway::tree()?;
    let mut found = None;
    sway::walk(&tree, |n, _| {
        if found.is_none() && n["focused"] == true {
            match n["type"].as_str() {
                Some("con" | "floating_con") => {
                    found = Some((con_app_id(n), n["name"].as_str().unwrap_or("").to_string()))
                }
                Some("workspace") => found = Some(Default::default()),
                _ => {}
            }
        }
    });
    // None: a layer-shell popup has keyboard focus, keep the current title.
    found
}

/// Some(x): the event settles it (x = None means ignore). None: ask the tree.
fn event_window(event: &Value) -> Option<Option<Window>> {
    let con = &event["container"];
    if con.is_object() && matches!(event["change"].as_str(), Some("focus" | "title")) {
        return Some((con["focused"] == true)
            .then(|| (con_app_id(con), con["name"].as_str().unwrap_or("").to_string())));
    }
    None
}

fn watch(tx: mpsc::Sender<Window>) {
    loop {
        if let Ok(mut events) = sway::Events::subscribe(r#"["window","workspace"]"#) {
            if let Some(win) = focused_window() {
                let _ = tx.send(win);
            }
            while let Ok(event) = events.next_event() {
                if let Some(win) = event_window(&event).unwrap_or_else(focused_window) {
                    if tx.send(win).is_err() {
                        return;
                    }
                }
            }
        }
        if sway::session_gone() {
            std::process::exit(0);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

pub fn main() -> i32 {
    let start = Instant::now();
    let saver_flag = util::runtime_dir().join("graphite-saver");
    let (tx, rx) = mpsc::channel();
    let (mut app_id, mut title) = focused_window().unwrap_or_default();
    let mut icon = desktop_icon(&app_id);
    let mut updated = 0.0;
    std::thread::spawn(move || watch(tx));
    let mut last: Option<(String, String, Option<f64>)> = None;
    loop {
        let (rest, phase, wait) = spinner_frame(&title, updated, start.elapsed().as_secs_f64(), saver_flag.exists());
        let shown = (rest.to_string(), app_id.clone(), phase);
        if last.as_ref() != Some(&shown) {
            util::emit(&render(rest, &app_id, icon.as_deref(), phase));
            last = Some(shown);
        }
        match rx.recv_timeout(Duration::from_secs_f64(wait)) {
            Ok(win) => {
                for (a, t) in std::iter::once(win).chain(rx.try_iter()) {
                    if a != app_id || t != title {
                        if a != app_id {
                            icon = desktop_icon(&a);
                        }
                        (app_id, title) = (a, t);
                        updated = start.elapsed().as_secs_f64();
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_apps_map_to_nerd_icons() {
        for (app, icon) in [
            ("firefox", "\u{F0239}"), ("org.mozilla.firefox", "\u{F0239}"), ("kitty", "\u{F018D}"),
            ("Google-chrome", "\u{F02AF}"), ("zen-browser", "\u{F059F}"), ("code-oss", "\u{F0A1E}"),
            ("nvim", "\u{E6AE}"), ("thunar", "\u{F024B}"), ("spotify", "\u{F04C7}"),
            ("discord", "\u{F066F}"), ("Antigravity", "\u{F06A9}"),
        ] {
            assert_eq!(window_icon(app, ""), icon, "{app}");
        }
        assert_eq!(window_icon("some-custom-app", "Mozilla Firefox"), DEFAULT_ICON);
        assert_eq!(window_icon("", "Home — Mozilla Firefox"), "\u{F0239}");
        assert_eq!(window_icon("", "Untitled"), DEFAULT_ICON);
    }

    #[test]
    fn power_saver_animates_then_clears_a_stale_spinner() {
        let t = "⠹ Removing temporary files";
        let (rest, first, wait) = spinner_frame(t, 100.0, 100.0, true);
        assert_eq!(rest, "Removing temporary files");
        assert_ne!(first, spinner_frame(t, 100.0, 100.2, true).1);
        assert_eq!(wait, 1.0 / SAVER_FPS);
        assert_eq!(spinner_frame(t, 100.0, 108.0, true), (rest, None, 5.0));
    }
}

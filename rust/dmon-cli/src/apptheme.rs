//! Theme adapters for apps with their own configuration formats.
use crate::out::{have, pgrep, run, write_changed};
use crate::theme::{Theme, ansi, rgb};
use crate::util;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub fn icon_theme(t: &Theme) -> String {
    format!("Dmon-{}", t.id)
}

/// The portal exposes a fixed set of accent names, independent of GTK CSS.
pub fn portal_accent(t: &Theme) -> &'static str {
    let (r, g, b) = rgb(t.color("accent"));
    [
        ("blue", (53, 132, 228)), ("teal", (33, 144, 164)), ("green", (58, 148, 74)),
        ("yellow", (200, 136, 0)), ("orange", (237, 91, 0)), ("red", (230, 45, 66)),
        ("pink", (213, 97, 153)), ("purple", (145, 65, 172)), ("slate", (111, 131, 150)),
    ]
    .into_iter()
    .min_by_key(|(_, (x, y, z))| {
        let chroma = |a: i32, b: i32, x: i32, y: i32| (a - b - x + y).pow(2);
        chroma(r.into(), g.into(), *x, *y) + chroma(g.into(), b.into(), *y, *z) + chroma(b.into(), r.into(), *z, *x)
    })
    .map_or("slate", |(name, _)| name)
}

/// Collect the app icons in the theme's own icon set. They keep their original
/// colours on every theme; WhiteSur provides controls, folders and status
/// symbols through normal icon theme inheritance.
pub fn render_icons(data: &Path, t: &Theme) -> io::Result<()> {
    let theme = data.join("icons").join(icon_theme(t));
    let output = theme.join("scalable/apps");
    let base = if t.light() { "WhiteSur-light" } else { "WhiteSur-dark" };
    let system_dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let roots: Vec<_> = [
        data.to_path_buf(), data.join("flatpak/exports/share"), PathBuf::from("/var/lib/flatpak/exports/share"),
    ]
    .into_iter()
    .chain(std::env::split_paths(&system_dirs))
    .collect();
    let sources: Vec<_> = roots.iter().flat_map(|root| [
        root.join("icons").join(base).join("apps/scalable"),
        root.join("icons/hicolor/scalable/apps"),
    ]).collect();
    fs::create_dir_all(&output)?;
    let mut names = BTreeSet::from([
        "preferences-desktop-theme".to_owned(), "utilities-system-monitor".to_owned(),
    ]);
    for entry in roots.iter().flat_map(|root| fs::read_dir(root.join("applications")).into_iter().flatten().flatten()) {
        if entry.path().extension().is_none_or(|ext| ext != "desktop") {
            continue;
        }
        let Ok(desktop) = fs::read_to_string(entry.path()) else { continue };
        let Some(name) = desktop.lines().find_map(|line| line.strip_prefix("Icon=")).map(str::trim) else { continue };
        if !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) {
            names.insert(name.to_owned());
        }
    }
    let mut changed = false;
    for name in names {
        let file = format!("{name}.svg");
        let Some(svg) = sources.iter().find_map(|source| fs::read_to_string(source.join(&file)).ok()) else { continue };
        let path = output.join(file);
        changed |= fs::read_to_string(&path).ok().as_ref() != Some(&svg);
        write_changed(&path, &svg)?;
    }
    let index = format!(
        "[Icon Theme]\nName={} Apps\nInherits={base},Adwaita,hicolor\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=48\nMinSize=16\nMaxSize=512\nType=Scalable\nContext=Applications\n",
        t.name
    );
    let index_path = theme.join("index.theme");
    changed |= fs::read_to_string(&index_path).ok().as_deref() != Some(index.as_str());
    write_changed(&index_path, &index)?;
    if changed && have("gtk-update-icon-cache") {
        run(&["gtk-update-icon-cache", "-fq", &theme.to_string_lossy()]);
    }
    Ok(())
}

fn qt_palette(t: &Theme, disabled: bool) -> String {
    let text = if disabled { "fg3" } else { "fg" };
    let (highlight, selected) = if disabled { ("elevated", "fg3") } else { ("accent", "on_accent") };
    // QPalette::ColorRole order, with Accent last for Qt 6.6 and newer.
    [
        text, "elevated", "fg3", "faint", "bg0", "border", text, "error", text,
        "bg1", "surface", "shadow", highlight, selected, "info", "magenta", "bg0",
        "bg0", "elevated", text, "fg3", highlight,
    ]
    .map(|name| t.color(name))
    .join(",")
}

/// Merge the controlled keys into one INI group and keep unrelated settings.
fn ini_section(input: &str, group: &str, values: &[(&str, &str)]) -> String {
    let header = format!("[{group}]");
    let mut output = String::new();
    let mut in_group = false;
    let mut found = false;
    let mut append = |line: &str| {
        output.push_str(line);
        output.push('\n');
    };
    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_group = trimmed == header;
            if in_group {
                found = true;
                append(line);
                for (key, value) in values {
                    append(&format!("{key}={value}"));
                }
                continue;
            }
        }
        if !in_group || !trimmed.split_once('=').is_some_and(|(key, _)| values.iter().any(|(name, _)| *name == key.trim())) {
            append(line);
        }
    }
    if !found {
        if !input.is_empty() {
            append("");
        }
        append(&header);
        for (key, value) in values {
            append(&format!("{key}={value}"));
        }
    }
    output
}

pub fn match_qt(config: &Path, data: &Path, t: &Theme) -> io::Result<()> {
    let icons = icon_theme(t);
    let palette = qt_palette(t, false);
    let disabled = qt_palette(t, true);
    for version in ["qt5ct", "qt6ct"].into_iter().filter(|version| have(version)) {
        let dir = config.join(version);
        let colors = dir.join("colors/Dmon.conf");
        write_changed(&colors, &format!("[ColorScheme]\nactive_colors={palette}\ninactive_colors={palette}\ndisabled_colors={disabled}\n"))?;
        let path = dir.join(format!("{version}.conf"));
        let current = read_settings(&path)?;
        let values = [
            ("color_scheme_path", colors.to_str().unwrap_or_default()),
            ("custom_palette", "true"), ("icon_theme", icons.as_str()), ("style", "Fusion"),
        ];
        write_changed(&path, &ini_section(&current, "Appearance", &values))?;
    }
    let scheme = data.join("color-schemes/Dmon.colors");
    if scheme.is_file() && have("plasma-apply-colorscheme") {
        let path = config.join("kdeglobals");
        let current = read_settings(&path)?;
        let mut updated = ini_section(&current, "Icons", &[("Theme", &icons)]);
        updated = ini_section(&updated, "General", &[("ColorScheme", "Dmon")]);
        let text = fs::read_to_string(&scheme)?;
        for section in text.split("\n[").map(|s| s.trim_start_matches('[')) {
            let Some((group, body)) = section.split_once("]\n") else { continue };
            if group.starts_with("Colors:") || group.starts_with("ColorEffects:") || group == "WM" {
                let values: Vec<_> = body.lines().filter_map(|line| line.split_once('=')).collect();
                updated = ini_section(&updated, group, &values);
            }
        }
        if updated != current {
            write_changed(&path, &updated)?;
            run(&["dbus-send", "--session", "--type=signal", "/KGlobalSettings", "org.kde.KGlobalSettings.notifyChange", "int32:0", "int32:0"]);
        }
    }
    if have("qt5ct") || have("qt6ct") {
        run(&["dbus-update-activation-environment", "--systemd", "QT_QPA_PLATFORMTHEME=qt6ct:qt5ct:gtk3"]);
    }
    Ok(())
}

fn read_settings(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

pub fn render(config: &Path, t: &Theme) -> io::Result<()> {
    let mut lines = format!("id = \"{}\"\n", t.id);
    for (name, color) in &t.colors {
        lines += &format!("{name} = \"{color}\"\n");
    }
    write_changed(&config.join("dmon/theme/arkfm.toml"), &lines)?;

    let rofi = config.join("rofi");
    let Ok(settings) = std::fs::read_to_string(rofi.join("config.rasi")) else { return Ok(()) };
    let mut palette: Vec<(String, &str)> = [
        ("background", "bg1"), ("foreground", "fg"), ("background-color", "bg1"), ("border-color", "border"),
        ("normal-background", "bg1"), ("normal-foreground", "fg"), ("color0", "surface"),
        ("color11", "accent_hover"), ("color12", "accent"), ("color13", "warning"),
    ]
    .map(|(key, color)| (key.to_string(), t.color(color)))
    .into();
    let ansi = ansi(t);
    for (i, color) in ansi.iter().enumerate() {
        let key = format!("color{i}");
        if !palette.iter().any(|(k, _)| *k == key) {
            palette.push((key, color));
        }
    }
    let body: String = palette.iter().map(|(key, color)| format!("    {key}: {color};\n")).collect();
    let palette_path = rofi.join("dmon-colors.rasi");
    write_changed(&palette_path, &format!("* {{\n{body}}}\n"))?;

    // Follow the selected layout. Wallust can continue writing its own palette.
    let selected = Regex::new(r#"(?m)^@theme\s+"([^"]+)""#).expect("static regex");
    let Some(chosen) = selected.captures(&settings) else { return Ok(()) };
    let layout = rofi.join(chosen[1].strip_prefix("~/.config/rofi/").unwrap_or(&chosen[1]));
    if layout.parent() != Some(&rofi.join("themes")) || !layout.is_file() || layout.is_symlink() {
        return Ok(());
    }
    let style = std::fs::read_to_string(&layout)?;
    let old = "@theme \"~/.config/rofi/wallust/colors-rofi.rasi\"";
    if style.contains(old) {
        write_changed(&layout, &style.replacen(old, &format!("@theme \"{}\"", palette_path.display()), 1))?;
    }
    Ok(())
}

pub fn follow_system_in_browsers(config: &Path) {
    let uid = util::uid().to_string();
    for (folder, process) in [
        ("google-chrome", "chrome"),
        ("BraveSoftware/Brave-Browser", "brave"),
        ("chromium", "chromium"),
        ("microsoft-edge", "msedge"),
    ] {
        let root = config.join(folder);
        // a running browser would write its own copy back over ours
        if !root.is_dir() || pgrep(&["-u", &uid, "-x", process]) || root.join("SingletonLock").is_symlink() {
            continue;
        }
        for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            follow_system(&entry.path().join("Preferences"));
        }
    }
}

/// Use Chromium's native GTK theme for profiles with no installed theme.
fn follow_system(path: &Path) {
    if path.is_symlink() {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(mut prefs) = serde_json::from_str::<Value>(&text) else { return };
    let Some(root) = prefs.as_object_mut() else { return };
    let mut changed = false;
    if let Some(scheme) = root.get_mut("browser").and_then(|b| b.pointer_mut("/theme/color_scheme2"))
        && (*scheme == 1 || *scheme == 2)
    {
        *scheme = 0.into(); // Chromium BrowserColorScheme::kSystem
        changed = true;
    }
    if let Some(extensions) = root.entry("extensions").or_insert_with(|| serde_json::json!({})).as_object_mut()
        && let Some(theme) = extensions.entry("theme").or_insert_with(|| serde_json::json!({})).as_object_mut()
        && theme.get("id").and_then(Value::as_str).is_none_or(str::is_empty)
        && theme.get("system_theme") != Some(&1.into())
    {
        theme.insert("system_theme".into(), 1.into()); // Chromium SystemTheme::kGtk
        changed = true;
    }
    if changed {
        let _ = write_changed(path, &prefs.to_string());
    }
}

/// Foot accepts palette updates as terminal output. Only send them to PTYs
/// owned by a Foot process from this user, including its server mode.
pub fn update_foot(t: &Theme) {
    let mut output: String =
        ansi(t).iter().enumerate().map(|(i, color)| format!("\x1b]4;{i};{color}\x1b\\")).collect();
    for (code, name) in [(10, "fg"), (11, "bg0"), (12, "accent"), (17, "accent"), (19, "on_accent")] {
        output += &format!("\x1b]{code};{}\x1b\\", t.color(name));
    }
    let uid = util::uid();
    let index = Regex::new(r"(?m)^tty-index:\s*(\d+)$").expect("static regex");
    let mut terminals = BTreeSet::new();
    for pid in run(&["pgrep", "-u", &uid.to_string(), "-x", "foot"]).out.split_whitespace() {
        for info in std::fs::read_dir(format!("/proc/{pid}/fdinfo")).into_iter().flatten().flatten() {
            let text = std::fs::read_to_string(info.path()).unwrap_or_default();
            if let Some(found) = index.captures(&text) {
                terminals.insert(PathBuf::from(format!("/dev/pts/{}", &found[1])));
            }
        }
    }
    for path in terminals {
        let flags = libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_NOFOLLOW;
        let Ok(mut tty) = std::fs::File::options().write(true).custom_flags(flags).open(path) else { continue };
        // SAFETY: isatty on a descriptor we own.
        if tty.metadata().is_ok_and(|m| m.uid() == uid) && unsafe { libc::isatty(tty.as_raw_fd()) } == 1 {
            let _ = tty.write_all(output.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn chromium_profiles_follow_the_system_and_stay_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Preferences");
        std::fs::write(&path, r#"{"z":1,"browser":{"theme":{"color_scheme2":2}},"name":"é"}"#).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        follow_system(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(),
                   r#"{"z":1,"browser":{"theme":{"color_scheme2":0}},"name":"é","extensions":{"theme":{"system_theme":1}}}"#);
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn app_icons_keep_their_colours_on_every_theme() {
        let dir = tempfile::tempdir().unwrap();
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><path fill="#ff7139" d="M0 0h9v9z"/></svg>"##;
        for (path, text) in [
            ("applications/dmon-test-app.desktop", "[Desktop Entry]\nIcon=dmon-test-app\n"),
            ("icons/hicolor/scalable/apps/dmon-test-app.svg", svg),
        ] {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        for id in ["mono", "void", "frost"] {
            let theme = crate::theme::repo_theme(id);
            let icon = dir.path().join("icons").join(icon_theme(&theme)).join("scalable/apps/dmon-test-app.svg");
            // left behind by the version that tinted icons
            fs::create_dir_all(icon.parent().unwrap()).unwrap();
            fs::write(&icon, svg.replace("#ff7139", "#808080")).unwrap();
            render_icons(dir.path(), &theme).unwrap();
            assert_eq!(fs::read_to_string(icon).unwrap(), svg, "{id}");
        }
    }

    #[test]
    fn rofi_uses_the_palette_in_the_selected_layout() {
        let dir = tempfile::tempdir().unwrap();
        let rofi = dir.path().join("rofi");
        std::fs::create_dir_all(rofi.join("themes")).unwrap();
        std::fs::write(rofi.join("config.rasi"), "@theme \"~/.config/rofi/themes/a.rasi\"\n").unwrap();
        std::fs::write(rofi.join("themes/a.rasi"), "@theme \"~/.config/rofi/wallust/colors-rofi.rasi\"\nx\n").unwrap();
        render(dir.path(), &crate::theme::repo_theme("void")).unwrap();
        let layout = std::fs::read_to_string(rofi.join("themes/a.rasi")).unwrap();
        assert!(layout.contains("rofi/dmon-colors.rasi") && layout.ends_with("\nx\n"));
        let palette = std::fs::read_to_string(rofi.join("dmon-colors.rasi")).unwrap();
        assert_eq!(palette.matches("color12:").count(), 1);
    }
}
